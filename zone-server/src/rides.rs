//! The rides with nobody of the traffic at the wheel. They stand beside the lanes until a player gets in, and the zone
//! owns who is aboard each and the last place of each that it accepted.

use std::collections::BTreeMap;

use worldsim_core::{
    Board, EntityId, Lean, Motion, Ride, RideState, TICKS_PER_SECOND, Tick, Universe, Vec3,
};
use worldsim_navigation::Lane;

use crate::{
    Body, Judge, Limits, World,
    crash::{Placed, falls, knock, slide, stands},
    judge::{Leap, clear, down, flies},
    player::Player,
    random::Random,
    simulation::Pose,
    traffic::{FIRST_RIDE, makes_sense},
    walk::on_ground_within,
};

/// The first ID of a ride that stands, and the others follow. Those of the traffic come before.
pub const FIRST_PARKED: u64 = FIRST_RIDE + (1 << 50);

/// Without a motion for this long, a ride with a driver stands: 500 ms.
const STOPS_AFTER: u64 = TICKS_PER_SECOND / 2;
/// Without a motion for up to this many ticks, others see a ride go on as it went. Motions leave at an even pace, but
/// some ticks get none and others two: shown as they come, the ride would shake. Past that, it stands on screen.
const GOES_ON: u64 = 4;
/// A silent ride this far above the ground comes down onto it, in meters.
const OFF_ITS_SPRINGS: f32 = 0.01;
/// The most ticks that a driver can have in the bank.
const MOST_BANKED: f32 = 10.0;
/// A ride with nobody aboard for this long goes back to its place: 2 min.
const GOES_HOME_AFTER: u64 = 120 * TICKS_PER_SECOND;
/// Room kept between a ride in its place and the middle of every lane, past its own half width, in meters.
const OFF_THE_LANES: f32 = 1.0;
/// Added to it, in meters, so that no rounding puts a ride just too close.
const SPARE: f32 = 0.01;
/// Room between a ride and one who gets out of it, past the radius of the body, in meters.
const BESIDE: f32 = 0.2;
/// In seconds.
#[expect(clippy::cast_precision_loss, reason = "20 is exact")]
const TICK: f32 = 1.0 / TICKS_PER_SECOND as f32;
/// How much of the way to the speed of this tick the pace goes in each. It averages over about 5 ticks.
const PACE: f32 = 0.2;
/// How far the velocity that a driver claims may be from its pace: this much, and a share of the pace, in meters per
/// second. Packets come late and together, and one brakes, speeds up and turns.
const CLAIM_SLACK: f32 = 4.0;
const CLAIM_SHARE: f32 = 0.35;
/// What the random numbers are for.
const PARKED: u64 = 7 << 32;

/// The one at the wheel.
struct Seat {
    driver: EntityId,
    /// The tick at which the zone last decided where the ride is. A tick rather than a count: a new zone server starts
    /// at a later one, so it never gives an old number again.
    placed: Tick,
    /// Ticks of driving that it has not used.
    bank: f32,
    /// How fast the ride went by the last motion taken. A driver whose packets come late was never slower than that.
    velocity: Vec3,
    /// How fast the ride really goes, over the last few ticks, by where its motions led.
    pace: Vec3,
    /// The tick of its last motion, or else of boarding.
    heard: Tick,
    leap: Leap,
}

struct Parked {
    at: Placed,
    /// Where others see it. Shots and characters go by it, motions and crashes do not.
    shown: RideState,
    /// A crash pushed it or it was left in the air, and its driver has not moved it since.
    slides: bool,
    /// Where it was before the motion of this tick, if it made one.
    from: Option<Vec3>,
    /// Where it was at the start.
    home: RideState,
    /// Since when nobody is aboard.
    left: Tick,
    seat: Option<Seat>,
}

impl Parked {
    /// Whether a ride of `length` with its middle at `at` could touch this one, whichever way they point.
    fn near(&self, at: Vec3, length: f32) -> bool {
        let own = self.at.state.position;
        (own.x - at.x).hypot(own.y - at.y) <= f32::midpoint(length, self.at.ride.length)
    }
}

impl Parked {
    /// Shows the ride where it is, or where it gets to while the motions of its driver are late. It goes on along the
    /// ground or through the air, up to the next wall.
    fn go_on(&mut self, world: &World, tick: Tick) {
        let late = self
            .seat
            .as_ref()
            .filter(|_| !self.slides)
            .map_or(0, |seat| tick.0.saturating_sub(seat.heard.0));
        let velocity = self.at.state.velocity;
        if late == 0 || velocity == Vec3::default() {
            self.shown = self.at.state;
            return;
        }
        let at = self.shown.position;
        let next = Vec3 {
            x: at.x + velocity.x * TICK,
            y: at.y + velocity.y * TICK,
            ..at
        };
        let mut shown = Placed {
            state: self.shown,
            ..self.at
        };
        let mut goes_up = shown;
        goes_up.state.position = Vec3 {
            z: at.z + shown.state.velocity.z.max(0.0) * TICK,
            ..next
        };
        let in_the_air = |placed: &Placed| flies(world.collisions.as_ref(), placed);
        if late <= GOES_ON && (in_the_air(&shown) || in_the_air(&goes_up)) {
            falls(world, &mut shown);
            self.shown = shown.state;
            return;
        }
        self.shown.velocity = velocity;
        if late <= GOES_ON && stands(world, &mut shown, next) {
            self.shown.position = shown.state.position;
        } else {
            self.shown.velocity = Vec3::default();
        }
    }
}

/// What a player aboard shares with its ride.
pub(crate) struct Aboard {
    pub(crate) ride: EntityId,
    pub(crate) placed: Tick,
    pub(crate) height: f32,
}

pub(crate) struct Rides {
    all: Vec<Parked>,
    /// The number of the ride of each player aboard.
    drivers: BTreeMap<EntityId, usize>,
    pub(crate) judge: Box<dyn Judge>,
    /// The ID of its first ride.
    pub(crate) first: u64,
}

impl Default for Rides {
    fn default() -> Self {
        Self {
            all: Vec::new(),
            drivers: BTreeMap::new(),
            judge: Box::new(Limits),
            first: FIRST_PARKED,
        }
    }
}

fn flat_speed(state: &RideState) -> f32 {
    state.velocity.x.hypot(state.velocity.y)
}

fn toward(pace: Vec3, went: Vec3) -> Vec3 {
    Vec3::new(
        pace.x + (went.x - pace.x) * PACE,
        pace.y + (went.y - pace.y) * PACE,
        pace.z + (went.z - pace.z) * PACE,
    )
}

/// The velocity that a driver claims, or else its pace: a crash and the harm it does go by it, so a driver must not
/// make it up.
fn believed(claimed: Vec3, pace: Vec3, top: f32) -> Vec3 {
    let speed = pace.x.hypot(pace.y);
    let off = (claimed.x - pace.x).hypot(claimed.y - pace.y);
    if off <= CLAIM_SLACK + CLAIM_SHARE * speed {
        return claimed;
    }
    let share = (top / speed.max(top)).min(1.0);
    Vec3::new(pace.x * share, pace.y * share, 0.0)
}

impl Rides {
    /// Up to `count` rides of `universe`, beside the lanes nearest the start, on the ground, clear of the walls and out
    /// of the way of every lane. One for which no place is found is left out.
    pub(crate) fn placed(universe: &dyn Universe, world: &World, count: usize) -> Self {
        let start = world.start;
        let mut lanes: Vec<&Lane> = world.lanes.iter().filter(|lane| !lane.is_turn()).collect();
        // Stable: lanes as near stay in the order of their IDs.
        let away = |lane: &Lane| {
            let middle = lane.at(lane.length() / 2.0);
            (middle.x - start.x).hypot(middle.y - start.y)
        };
        lanes.sort_by(|a, b| away(a).total_cmp(&away(b)));
        let segments: Vec<(Vec3, Vec3)> = world
            .lanes
            .iter()
            .flat_map(|lane| lane.shape().line.windows(2))
            .map(|ends| (ends[0], ends[1]))
            .collect();
        // Beside the middle of each lane first, then beside its ends. On the right, then on the left.
        let mut spots = [0.5, 0.2, 0.8].iter().flat_map(|&share| {
            lanes
                .iter()
                .flat_map(move |&lane| [-1.0, 1.0].map(|side| (lane, share * lane.length(), side)))
        });
        let mut rides = Self::default();
        for number in 0..count as u64 {
            let ride = universe.ride(Random::new(PARKED, number).next());
            let Some(ride) = ride.filter(makes_sense) else {
                continue;
            };
            let found = spots.find_map(|(lane, along, side)| {
                rides.park(world, &segments, &ride, lane, along, side)
            });
            if let Some(state) = found {
                rides.all.push(Parked {
                    at: Placed { ride, state },
                    shown: state,
                    slides: false,
                    from: None,
                    home: state,
                    left: Tick(0),
                    seat: None,
                });
            }
        }
        rides
    }

    /// The state of `ride` standing on one side of `lane`, `along` meters from its start, if it can stand there.
    fn park(
        &self,
        world: &World,
        segments: &[(Vec3, Vec3)],
        ride: &Ride,
        lane: &Lane,
        along: f32,
        side: f32,
    ) -> Option<RideState> {
        let (back, fore) = (lane.at(along - 0.5), lane.at(along + 0.5));
        let heading = (fore.y - back.y).atan2(fore.x - back.x);
        let clearance = ride.width / 2.0 + OFF_THE_LANES;
        let on_lane = RideState {
            kind: ride.kind,
            position: lane.at(along),
            velocity: Vec3::default(),
            heading,
            lean: Lean::default(),
        };
        let mut position = Placed {
            ride: *ride,
            state: on_lane,
        }
        .point(0.0, side * (ride.width / 2.0 + clearance + SPARE));
        position.z = on_ground_within(world.collisions.as_ref(), position, 1.0, 1.0)?;
        let state = RideState {
            position,
            ..on_lane
        };
        let crowded = self
            .all
            .iter()
            .any(|other| other.near(position, ride.length));
        if crowded || !clear(world, ride, position, heading) {
            return None;
        }
        // The outline of the box, a point every half meter or less.
        let (long, wide) = (ride.length / 2.0, ride.width / 2.0);
        let reach = long.hypot(wide) + clearance;
        let near: Vec<&(Vec3, Vec3)> = segments
            .iter()
            .filter(|&&(from, to)| distance(position, from, to) <= reach)
            .collect();
        let steps = |length: f32| {
            let count = (2.0 * length / 0.5).ceil().max(1.0);
            std::iter::successors(Some(-length), move |&at| {
                (at < length).then(|| (at + 2.0 * length / count).min(length))
            })
        };
        let sides = steps(long).flat_map(|ahead| [(ahead, -wide), (ahead, wide)]);
        let ends = steps(wide).flat_map(|left| [(-long, left), (long, left)]);
        let placed = Placed { ride: *ride, state };
        let outside = sides.chain(ends).all(|(ahead, left)| {
            let point = placed.point(ahead, left);
            near.iter()
                .all(|&&(from, to)| distance(point, from, to) >= clearance)
        });
        outside.then_some(state)
    }

    pub(crate) fn len(&self) -> usize {
        self.all.len()
    }

    /// Every ride as others see it at `tick`. One whose motions are late goes on for a moment.
    pub(crate) fn states(&self) -> impl Iterator<Item = (EntityId, RideState)> {
        self.all
            .iter()
            .enumerate()
            .map(|(number, parked)| (EntityId(self.first + number as u64), parked.shown))
    }

    pub(crate) fn aboard(&self, player: EntityId) -> Option<Aboard> {
        let &number = self.drivers.get(&player)?;
        let parked = &self.all[number];
        parked.seat.as_ref().map(|seat| Aboard {
            ride: EntityId(self.first + number as u64),
            placed: seat.placed,
            height: parked.at.ride.height,
        })
    }

    /// Where a ride was before the motion of this tick.
    pub(crate) fn from(&self, number: usize) -> Vec3 {
        let parked = &self.all[number];
        parked.from.unwrap_or(parked.at.state.position)
    }

    /// Each ride where it is, in the order of the numbers that [`Self::knock`] takes.
    pub(crate) fn boxes(&self) -> impl Iterator<Item = &Placed> {
        self.all.iter().map(|parked| &parked.at)
    }

    pub(crate) fn at(&self, number: usize) -> Placed {
        self.all[number].at
    }

    /// Those with someone at the wheel, where each was before the motion of this tick, and how fast it runs into
    /// someone, in meters per second. That is what its driver claims, but no more than what the ride really did.
    pub(crate) fn driven(&self) -> impl Iterator<Item = (EntityId, Placed, Vec3, f32)> {
        self.drivers.iter().map(|(&driver, &number)| {
            let (placed, was) = (self.at(number), self.from(number));
            let now = placed.state.position;
            let went = (now.x - was.x).hypot(now.y - was.y) / TICK;
            let pace = self.all[number]
                .seat
                .as_ref()
                .map_or(0.0, |seat| seat.pace.x.hypot(seat.pace.y));
            let speed = flat_speed(&placed.state).min(went.max(pace));
            (driver, placed, was, speed)
        })
    }

    /// What a crash did to a ride. Its driver starts again from there, as after a correction.
    pub(crate) fn knock(&mut self, world: &World, number: usize, after: RideState, tick: Tick) {
        let parked = &mut self.all[number];
        // One that was left already goes home when it was due, however often it is pushed.
        if parked.at.state == parked.home {
            parked.left = tick;
        }
        knock(world, &mut parked.at, after);
        parked.slides = true;
        parked.from = None;
        if let Some(seat) = &mut parked.seat {
            seat.placed = tick;
            seat.velocity = after.velocity;
            seat.pace = after.velocity;
            // In the air it has nothing to push off from, or two rides could throw each other up without end.
            if flies(world.collisions.as_ref(), &parked.at) {
                seat.leap.crashes();
            } else {
                seat.leap = Leap::thrown(&after);
            }
        }
    }

    /// Settles where others see each ride at the end of a tick, and takes the drivers along.
    pub(crate) fn carry(
        &mut self,
        world: &World,
        players: &mut BTreeMap<EntityId, Player>,
        tick: Tick,
    ) {
        for parked in &mut self.all {
            parked.go_on(world, tick);
        }
        for (driver, number) in &self.drivers {
            if let Some(player) = players.get_mut(driver) {
                let state = self.all[*number].shown;
                player.pose = Pose {
                    position: state.position,
                    velocity: state.velocity,
                    heading: state.heading,
                };
            }
        }
    }

    /// One tick: the motions of the drivers, then who gets out, then who gets in. It takes the motion of each player.
    pub(crate) fn step(
        &mut self,
        world: &World,
        body: Body,
        players: &mut BTreeMap<EntityId, Player>,
        tick: Tick,
    ) {
        let drivers: Vec<(EntityId, usize)> = self
            .drivers
            .iter()
            .map(|(&player, &number)| (player, number))
            .collect();
        for (driver, number) in drivers {
            let Some(player) = players.get_mut(&driver) else {
                // It left the zone.
                self.release(number, tick);
                continue;
            };
            if !player.life.is_up() {
                self.get_out(world, body, number, player, tick);
                continue;
            }
            self.drive(world, number, player.motion.take(), tick);
            let parked = &self.all[number];
            if player.board != Some(Board::In(EntityId(self.first + number as u64)))
                && flat_speed(&parked.at.state) < parked.at.ride.driving.leaves_below
                && !flies(world.collisions.as_ref(), &parked.at)
            {
                self.get_out(world, body, number, player, tick);
            }
        }
        for parked in self.all.iter_mut().filter(|parked| parked.slides) {
            parked.slides = slide(world, &mut parked.at);
            if let Some(seat) = &mut parked.seat {
                seat.velocity = parked.at.state.velocity;
                seat.pace = seat.velocity;
            }
        }
        // In the order of their IDs: the lowest one gets a ride that two ask for.
        for (&player_id, player) in players.iter_mut() {
            player.motion = None;
            if !player.life.is_up() || self.drivers.contains_key(&player_id) {
                continue;
            }
            let Some(Board::In(wanted)) = player.board else {
                continue;
            };
            let number = wanted.0.checked_sub(self.first);
            let Some(number) = number.and_then(|number| usize::try_from(number).ok()) else {
                continue;
            };
            let Some(parked) = self.all.get_mut(number) else {
                continue;
            };
            let at = player.pose.position;
            let rules = parked.at.ride.driving;
            let near = parked.at.away(at) <= rules.boards_from
                && (at.z - parked.at.state.position.z).abs() <= rules.boards_from;
            if parked.seat.is_none()
                && near
                && flat_speed(&parked.at.state) < rules.boards_below
                && !flies(world.collisions.as_ref(), &parked.at)
                && in_reach(world, body, at, parked.at.state.position)
            {
                parked.seat = Some(Seat {
                    driver: player_id,
                    placed: tick,
                    bank: 0.0,
                    velocity: Vec3::default(),
                    pace: Vec3::default(),
                    heard: tick,
                    leap: Leap::new(&parked.at.state),
                });
                parked.at.state.velocity = Vec3::default();
                self.drivers.insert(player_id, number);
                player.pose = Pose::new(parked.at.state.position, parked.at.state.heading);
                player.aims_anew(tick);
            }
        }
        self.go_home(tick);
    }

    /// Takes the motion of the driver, or keeps the ride where it was and says so with a new `placed`.
    fn drive(&mut self, world: &World, number: usize, motion: Option<Motion>, tick: Tick) {
        let parked = &mut self.all[number];
        let Some(seat) = &mut parked.seat else {
            return;
        };
        seat.bank = (seat.bank + 1.0).min(MOST_BANKED);
        seat.leap.lasts(TICK);
        parked.from = None;
        let Some(mut motion) = motion.filter(|motion| motion.placed == seat.placed) else {
            seat.pace = toward(seat.pace, Vec3::default());
            if tick.0 - seat.heard.0 >= STOPS_AFTER && !parked.slides {
                parked.at.state.velocity = Vec3::default();
            }
            if tick.0 - seat.heard.0 == STOPS_AFTER {
                let mut rests = parked.at;
                let at = rests.state.position;
                if flies(world.collisions.as_ref(), &rests) {
                    parked.slides = true;
                } else if stands(world, &mut rests, at)
                    && rests.state.position.z < at.z - OFF_ITS_SPRINGS
                {
                    parked.at = rests;
                }
            }
            return;
        };
        seat.heard = tick;
        parked.slides = false;
        let time = seat.bank * TICK;
        let from = RideState {
            velocity: seat.velocity,
            ..parked.at.state
        };
        let cost = self.judge.judge(
            world,
            &parked.at.ride,
            &from,
            &mut seat.leap,
            &mut motion,
            time,
        );
        if let Some(cost) = cost {
            seat.bank = (seat.bank - cost / TICK).max(0.0);
            let was = parked.at.state.position;
            parked.from = Some(was);
            let to = motion.position;
            let went = Vec3::new(
                (to.x - was.x) / TICK,
                (to.y - was.y) / TICK,
                (to.z - was.z) / TICK,
            );
            seat.pace = toward(seat.pace, went);
            parked.at.state.position = to;
            parked.at.state.velocity =
                believed(motion.velocity, seat.pace, parked.at.ride.top_speed);
            parked.at.state.heading = motion.heading;
            parked.at.state.lean = motion.lean;
            seat.velocity = motion.velocity;
        } else {
            // The leap goes on as before: a refusal must not give it new height.
            parked.slides = flies(world.collisions.as_ref(), &parked.at);
            parked.at.state.velocity = Vec3 {
                z: if parked.slides {
                    parked.at.state.velocity.z.min(0.0)
                } else {
                    0.0
                },
                ..Vec3::default()
            };
            if !parked.slides {
                // On its wheels again. With the lean of a moment ago, the client could start inside the ground.
                parked.at.state.lean = Lean::default();
            }
            seat.velocity = parked.at.state.velocity;
            seat.pace = Vec3::default();
            seat.placed = tick;
        }
    }

    /// The ride stands, with nobody aboard.
    fn release(&mut self, number: usize, tick: Tick) {
        let parked = &mut self.all[number];
        parked.at.state.velocity = Vec3::default();
        parked.left = tick;
        // It falls, or comes to rest on its springs.
        parked.slides = true;
        if let Some(seat) = parked.seat.take() {
            self.drivers.remove(&seat.driver);
        }
    }

    /// Puts the driver beside the ride, on the left first, or else leaves it where the ride is.
    fn get_out(
        &mut self,
        world: &World,
        body: Body,
        number: usize,
        player: &mut Player,
        tick: Tick,
    ) {
        self.release(number, tick);
        let parked = &self.all[number];
        let aside = parked.at.ride.width / 2.0 + body.radius() + BESIDE;
        let past = parked.at.ride.length / 2.0 + body.radius() + BESIDE;
        // Who is out in the air does not fall with the ride.
        let mut on = parked.at;
        if flies(world.collisions.as_ref(), &on) {
            on.state.position = down(world.collisions.as_ref(), on.state.position);
        }
        let middle = on.state.position;
        let spot = [(0.0, aside), (0.0, -aside), (-past, 0.0), (past, 0.0)]
            .into_iter()
            .find_map(|(ahead, left)| {
                let spot = on.point(ahead, left);
                let spot = body.fits(world.collisions.as_ref(), spot)?;
                in_reach(world, body, middle, spot).then_some(spot)
            });
        player.pose = Pose::new(spot.unwrap_or(middle), parked.at.state.heading);
        player.aims_anew(tick);
    }

    /// Takes the rides that were left long ago back to their places, once nothing that stays stands there. Those that
    /// stand in each other's places go together.
    fn go_home(&mut self, tick: Tick) {
        let mut going: Vec<usize> = (0..self.all.len())
            .filter(|&number| {
                let parked = &self.all[number];
                parked.seat.is_none()
                    && tick.0 - parked.left.0 >= GOES_HOME_AFTER
                    && parked.at.state != parked.home
            })
            .collect();
        loop {
            let free = |&number: &usize| {
                let (home, length) = (
                    self.all[number].home.position,
                    self.all[number].at.ride.length,
                );
                (0..self.all.len())
                    .filter(|other| !going.contains(other))
                    .all(|other| !self.all[other].near(home, length))
            };
            let still: Vec<usize> = going.iter().copied().filter(free).collect();
            if still.len() == going.len() {
                break;
            }
            going = still;
        }
        for number in going {
            self.all[number].at.state = self.all[number].home;
        }
    }
}

/// Whether no wall stands between two places, at the height of the chest.
fn in_reach(world: &World, body: Body, from: Vec3, to: Vec3) -> bool {
    let chest = |at: Vec3| Vec3::new(at.x, at.y, at.z + body.height() / 2.0);
    let wall = world.collisions.first_hit(chest(from), chest(to));
    wall.is_none()
}

/// From a point to a segment, seen from above.
fn distance(point: Vec3, from: Vec3, to: Vec3) -> f32 {
    let (east, north) = (to.x - from.x, to.y - from.y);
    let square = east * east + north * north;
    let share = if square > 0.0 {
        (((point.x - from.x) * east + (point.y - from.y) * north) / square).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (from.x + east * share - point.x).hypot(from.y + north * share - point.y)
}
