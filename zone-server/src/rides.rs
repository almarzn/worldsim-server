//! The rides with nobody of the traffic at the wheel. They stand beside the lanes until a player gets in, and the zone
//! owns who is aboard each and the last place of each that it accepted.

use std::{collections::BTreeMap, sync::Arc};

use worldsim_core::{
    Board, EntityId, Lean, Motion, Ride, RideState, TICKS_PER_SECOND, Tick, Universe, Vec3,
};
use worldsim_navigation::Lane;

use crate::{
    Body, Judge, Limits, Owns, Push, World,
    contacts::Met,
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
    /// How many ticks went by since the last motion that `pace` counts. The next one covers them all.
    quiet: u16,
    /// The tick of its last motion, or else of boarding.
    heard: Tick,
    leap: Leap,
}

struct Parked {
    at: Placed,
    /// What the universe made it from.
    seed: u64,
    /// Where others see it. Shots and characters go by it, motions and crashes do not.
    shown: RideState,
    /// A crash pushed it or it was left in the air, and its driver has not moved it since.
    slides: bool,
    /// Where it was before the motion of this tick, if it made one.
    from: Option<Vec3>,
    /// Where it stood when its first server started. It keeps this from zone to zone.
    home: Option<RideState>,
    /// Whether that place is in this zone, and still its own.
    goes_home: bool,
    /// When its zone last said where it is, whatever its driver did. States from before that are wrong.
    knocked: Tick,
    /// Whether someone has ever driven it. A crash of the server loses the others, and the next one stands new ones.
    used: bool,
    /// Since when nobody is aboard.
    left: Tick,
    seat: Option<Seat>,
}

/// A ride that changes zone with its driver, and all that the next zone must know of it.
#[derive(Clone, Debug)]
pub struct Drives {
    pub(crate) id: EntityId,
    /// Every zone has the same universe, which makes the same ride from it.
    pub(crate) seed: u64,
    pub(crate) state: RideState,
    pub(crate) home: Option<RideState>,
    pub(crate) slides: bool,
    /// The last tick of the zone before.
    pub(crate) at: Tick,
    /// Its driver wants to get out, once it is slow enough.
    pub(crate) leaves: bool,
    pub(crate) placed: Tick,
    pub(crate) bank: f32,
    pub(crate) velocity: Vec3,
    pub(crate) pace: Vec3,
    pub(crate) quiet: u16,
    pub(crate) leap: Leap,
    /// Whoever it harmed and still touches.
    pub(crate) touches: Vec<EntityId>,
    pub(crate) met: Met,
}

/// What the store has of a ride, to bring it back after a crash. It then stands there, with nobody aboard.
#[derive(Clone, Debug, PartialEq)]
pub struct RideRecord {
    /// What the universe made it from.
    pub seed: u64,
    pub position: Vec3,
    pub heading: f32,
    pub lean: Lean,
    /// Where it stood when its first server started.
    pub home: Option<RideState>,
}

impl From<&Drives> for RideRecord {
    fn from(drives: &Drives) -> Self {
        Self::new(drives.seed, &drives.state, drives.home)
    }
}

impl RideRecord {
    pub(crate) fn stands_at_home(&self) -> bool {
        self.home.is_some_and(|home| {
            (home.position, home.heading, home.lean) == (self.position, self.heading, self.lean)
        })
    }

    fn new(seed: u64, at: &RideState, home: Option<RideState>) -> Self {
        Self {
            seed,
            position: at.position,
            heading: at.heading,
            lean: at.lean,
            home,
        }
    }
}

/// A place whose ride went to another zone.
struct Empty {
    since: Tick,
    seed: u64,
    ride: Ride,
    home: RideState,
}

impl Parked {
    fn standing(ride: Ride, seed: u64, home: RideState) -> Self {
        Self {
            at: Placed { ride, state: home },
            seed,
            shown: home,
            slides: false,
            from: None,
            home: Some(home),
            goes_home: true,
            knocked: Tick(0),
            used: false,
            left: Tick(0),
            seat: None,
        }
    }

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
    all: BTreeMap<EntityId, Parked>,
    /// The ride of each player aboard.
    drivers: BTreeMap<EntityId, EntityId>,
    /// The places to fill again.
    empty: Vec<Empty>,
    pub(crate) judge: Box<dyn Judge>,
    /// The ground of the zone.
    pub(crate) owns: Owns,
    /// The ID of its next ride. No ID is given twice: a ride can still be in another zone.
    pub(crate) next: u64,
}

impl Default for Rides {
    fn default() -> Self {
        Self {
            all: BTreeMap::new(),
            drivers: BTreeMap::new(),
            empty: Vec::new(),
            judge: Box::new(Limits),
            owns: Arc::new(|_| true),
            next: FIRST_PARKED,
        }
    }
}

fn flat_speed(state: &RideState) -> f32 {
    state.velocity.x.hypot(state.velocity.y)
}

/// The pace after a tick, from the last one. `went` is the velocity over the last `ticks`: those before this one counted as
/// standing until now.
fn toward(pace: Vec3, went: Vec3, ticks: u16) -> Vec3 {
    let share = 1.0 - (1.0 - PACE).powi(ticks.into());
    let mix = |pace: f32, went: f32| pace * (1.0 - PACE) + went * share;
    Vec3::new(
        mix(pace.x, went.x),
        mix(pace.y, went.y),
        mix(pace.z, went.z),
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
    /// of the way of every lane, on the ground of the zone. One for which no place is found is left out.
    pub(crate) fn place(&mut self, universe: &dyn Universe, world: &World, count: usize) {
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
        for number in 0..count as u64 {
            let seed = Random::new(PARKED, number).next();
            let ride = universe.ride(seed);
            let Some(ride) = ride.filter(makes_sense) else {
                continue;
            };
            let found = spots.find_map(|(lane, along, side)| {
                self.park(world, &segments, &ride, lane, along, side)
                    .filter(|state| (self.owns)(state.position))
            });
            if let Some(state) = found {
                self.add(Parked::standing(ride, seed, state));
            }
        }
    }

    fn add(&mut self, parked: Parked) {
        self.all.insert(EntityId(self.next), parked);
        self.next += 1;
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
            .values()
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

    pub(crate) fn has(&self, ride: EntityId) -> bool {
        self.all.contains_key(&ride)
    }

    /// Every ride as others see it at `tick`. One whose motions are late goes on for a moment.
    pub(crate) fn states(&self) -> impl Iterator<Item = (EntityId, RideState)> {
        self.all.iter().map(|(&id, parked)| (id, parked.shown))
    }

    pub(crate) fn aboard(&self, player: EntityId) -> Option<Aboard> {
        let &ride = self.drivers.get(&player)?;
        let parked = &self.all[&ride];
        parked.seat.as_ref().map(|seat| Aboard {
            ride,
            placed: seat.placed,
            height: parked.at.ride.height,
        })
    }

    /// Where a ride was before the motion of this tick.
    pub(crate) fn from(&self, ride: EntityId) -> Vec3 {
        let parked = &self.all[&ride];
        parked.from.unwrap_or(parked.at.state.position)
    }

    /// Each ride where it is, in the order of the IDs.
    pub(crate) fn boxes(&self) -> impl Iterator<Item = (EntityId, &Placed)> {
        self.all.iter().map(|(&id, parked)| (id, &parked.at))
    }

    pub(crate) fn at(&self, ride: EntityId) -> Placed {
        self.all[&ride].at
    }

    /// Those with someone at the wheel, where each was before the motion of this tick, and how fast it runs into
    /// someone, in meters per second. That is what its driver claims, but no more than what the ride really did.
    pub(crate) fn driven(&self) -> impl Iterator<Item = (EntityId, Placed, Vec3, f32)> {
        self.drivers.iter().map(|(&driver, &ride)| {
            let (placed, was) = (self.at(ride), self.from(ride));
            let now = placed.state.position;
            let went = (now.x - was.x).hypot(now.y - was.y) / TICK;
            let pace = self.all[&ride]
                .seat
                .as_ref()
                .map_or(0.0, |seat| seat.pace.x.hypot(seat.pace.y));
            let speed = flat_speed(&placed.state).min(went.max(pace));
            (driver, placed, was, speed)
        })
    }

    /// What a crash did to a ride. Its driver starts again from there, as after a correction.
    pub(crate) fn knock(&mut self, world: &World, ride: EntityId, after: RideState, tick: Tick) {
        let Some(parked) = self.all.get_mut(&ride) else {
            return;
        };
        // One that was left already goes home when it was due, however often it is pushed.
        if Some(parked.at.state) == parked.home {
            parked.left = tick;
        }
        knock(world, &mut parked.at, after);
        parked.slides = true;
        parked.from = None;
        parked.knocked = tick;
        if let Some(seat) = &mut parked.seat {
            seat.placed = tick;
            seat.velocity = after.velocity;
            seat.pace = after.velocity;
            seat.quiet = 0;
            // In the air it has nothing to push off from, or two rides could throw each other up without end.
            if flies(world.collisions.as_ref(), &parked.at) {
                seat.leap.crashes();
            } else {
                seat.leap = Leap::thrown(&after);
            }
        }
    }

    /// Another zone worked out this crash a few ticks ago. The ride is now where it would be if this zone had: what it
    /// did since then does not count, as for a motion from before a crash. If something else pushed it that the other
    /// zone did not see, it takes both.
    pub(crate) fn push(&mut self, world: &World, push: &Push, tick: Tick) {
        let Some(parked) = self.all.get(&push.target) else {
            return;
        };
        let now = parked.at.state;
        if parked.knocked > push.seen {
            let both = push.on(&now);
            self.knock(world, push.target, both, tick);
            return;
        }
        let after = RideState {
            kind: now.kind,
            ..push.after
        };
        self.knock(world, push.target, after, tick);
        let from = self.all[&push.target].at.state.position;
        for _ in push.decided.0..tick.0 {
            self.slide(world, push.target);
        }
        if let Some(parked) = self.all.get_mut(&push.target) {
            // It may have met others on this way.
            parked.from = Some(from);
        }
    }

    /// One tick of a ride that was hit, or left in the air.
    fn slide(&mut self, world: &World, ride: EntityId) {
        let Some(parked) = self.all.get_mut(&ride).filter(|parked| parked.slides) else {
            return;
        };
        parked.slides = slide(world, &mut parked.at);
        if let Some(seat) = &mut parked.seat {
            seat.velocity = parked.at.state.velocity;
            seat.pace = seat.velocity;
            seat.quiet = 0;
        }
    }

    /// Settles where others see each ride at the end of a tick, and takes the drivers along.
    pub(crate) fn carry(
        &mut self,
        world: &World,
        players: &mut BTreeMap<EntityId, Player>,
        tick: Tick,
    ) {
        for parked in self.all.values_mut() {
            parked.go_on(world, tick);
        }
        for (driver, ride) in &self.drivers {
            if let Some(player) = players.get_mut(driver) {
                let state = self.all[ride].shown;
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
        for parked in self.all.values_mut() {
            parked.from = None;
        }
        for (driver, ride) in self.drivers.clone() {
            let Some(player) = players.get_mut(&driver) else {
                // It left the zone.
                self.release(ride, tick);
                continue;
            };
            if !player.life.is_up() {
                self.get_out(world, body, ride, player, tick);
                continue;
            }
            self.drive(world, ride, player.motion.take(), tick);
            let parked = &self.all[&ride];
            if player.board != Some(Board::In(ride))
                && flat_speed(&parked.at.state) < parked.at.ride.driving.leaves_below
                && !flies(world.collisions.as_ref(), &parked.at)
            {
                self.get_out(world, body, ride, player, tick);
            }
        }
        for ride in self.all.keys().copied().collect::<Vec<_>>() {
            self.slide(world, ride);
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
            let Some(parked) = self.all.get_mut(&wanted) else {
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
                    quiet: 0,
                    heard: tick,
                    leap: Leap::new(&parked.at.state),
                });
                parked.used = true;
                parked.at.state.velocity = Vec3::default();
                self.drivers.insert(player_id, wanted);
                player.pose = Pose::new(parked.at.state.position, parked.at.state.heading);
                player.aims_anew(tick);
            }
        }
        self.go_home(tick);
    }

    /// The ride of `driver` leaves the zone with it.
    pub(crate) fn leave(&mut self, driver: EntityId, leaves: bool, tick: Tick) -> Option<Drives> {
        let &id = self.drivers.get(&driver)?;
        let parked = self.take_out(id, tick)?;
        let seat = parked.seat?;
        Some(Drives {
            id,
            seed: parked.seed,
            state: parked.at.state,
            home: parked.home,
            slides: parked.slides,
            at: tick,
            leaves,
            placed: seat.placed,
            bank: seat.bank,
            velocity: seat.velocity,
            pace: seat.pace,
            quiet: seat.quiet,
            leap: seat.leap,
            touches: Vec::new(),
            met: Met::default(),
        })
    }

    /// Takes a ride out of the zone. A new one stands at its place later, see [`Self::go_home`].
    fn take_out(&mut self, id: EntityId, tick: Tick) -> Option<Parked> {
        let parked = self.all.remove(&id)?;
        if let Some(seat) = &parked.seat {
            self.drivers.remove(&seat.driver);
        }
        if let Some(home) = parked.home
            && parked.goes_home
        {
            self.empty.push(Empty {
                since: tick,
                seed: parked.seed,
                ride: parked.at.ride,
                home,
            });
        }
        Some(parked)
    }

    /// Another zone has this ride now, and its driver is on foot.
    pub(crate) fn remove(&mut self, ride: EntityId, tick: Tick) {
        self.take_out(ride, tick);
    }

    /// This player is gone, and its ride stays.
    pub(crate) fn is_left(&mut self, driver: EntityId, tick: Tick) {
        if let Some(&ride) = self.drivers.get(&driver) {
            self.release(ride, tick);
        }
    }

    /// Those that someone has driven.
    pub(crate) fn used(&self) -> Vec<EntityId> {
        let used = self.all.iter().filter(|(_, parked)| parked.used);
        used.map(|(&id, _)| id).collect()
    }

    pub(crate) fn record(&self, ride: EntityId) -> Option<RideRecord> {
        let parked = self.all.get(&ride)?;
        Some(RideRecord::new(parked.seed, &parked.at.state, parked.home))
    }

    /// The zone has other ground from now on. The place of a ride that is away goes to another zone with a new ride: that
    /// zone does not know that anything stood there.
    pub(crate) fn redraw(&mut self, owns: Owns, tick: Tick) {
        self.owns = owns;
        for parked in self.all.values_mut() {
            if let Some(home) = parked.home
                && parked.goes_home
                && home != parked.at.state
                && !(self.owns)(home.position)
            {
                parked.goes_home = false;
                self.empty.push(Empty {
                    since: tick,
                    seed: parked.seed,
                    ride: parked.at.ride,
                    home,
                });
            }
        }
    }

    /// Those in their own places, on the ground of another zone.
    pub(crate) fn strays(&self) -> Vec<EntityId> {
        let all = self.all.iter();
        let strays = all.filter(|(_, parked)| self.is_stray(parked));
        strays.map(|(&id, _)| id).collect()
    }

    fn is_stray(&self, parked: &Parked) -> bool {
        parked.goes_home
            && parked.seat.is_none()
            && parked
                .home
                .is_some_and(|home| home == parked.at.state && !(self.owns)(home.position))
    }

    /// It goes to another zone, and its place too.
    pub(crate) fn part(&mut self, ride: EntityId) -> Option<RideRecord> {
        let record = self.record(ride)?;
        self.is_stray(&self.all[&ride]).then(|| {
            self.all.remove(&ride);
            record
        })
    }

    /// Gives a ride its place in this zone again: one that waits to be filled, or that of the ride that a new server
    /// stood there and that nobody has driven. That one goes. Or else one that no ride of the zone has, if the ride
    /// `brings` it from the zone that had it, or if it is on the ground of this one. False for any other.
    fn claim(&mut self, home: Option<RideState>, brings: bool) -> bool {
        let Some(home) = home else {
            return false;
        };
        if let Some(at) = self.empty.iter().position(|empty| empty.home == home) {
            self.empty.remove(at);
            return true;
        }
        let mut all = self.all.iter();
        let instead = all.find(|(_, other)| !other.used && other.home == Some(home));
        let instead = instead.map(|(&id, _)| id);
        if let Some(id) = instead {
            self.all.remove(&id);
            return true;
        }
        let mut all = self.all.values();
        let taken = all.any(|other| other.goes_home && other.home == Some(home));
        !taken && (brings || (self.owns)(home.position))
    }

    /// Puts a ride back where it was, with nobody aboard, and false if the universe knows no such ride. Any other that
    /// nobody drove and that is in the way goes, until its place is free.
    pub(crate) fn stand(
        &mut self,
        universe: &dyn Universe,
        id: EntityId,
        (record, brings_place): (&RideRecord, bool),
        tick: Tick,
    ) -> bool {
        let Some(ride) = universe.ride(record.seed).filter(makes_sense) else {
            return false;
        };
        let home = of_kind(&ride, record.home);
        let goes_home = self.claim(home, brings_place);
        let in_the_way: Vec<EntityId> = self
            .all
            .iter()
            .filter(|(_, other)| !other.used && other.near(record.position, ride.length))
            .map(|(&other, _)| other)
            .collect();
        for other in in_the_way {
            self.take_out(other, tick);
        }
        let state = RideState {
            kind: ride.kind,
            position: record.position,
            velocity: Vec3::default(),
            heading: record.heading,
            lean: record.lean,
        };
        let parked = Parked {
            at: Placed { ride, state },
            seed: record.seed,
            shown: state,
            // It may have been in the air.
            slides: home != Some(state),
            from: None,
            home,
            goes_home,
            knocked: tick,
            used: true,
            left: tick,
            seat: None,
        };
        self.all.insert(id, parked);
        true
    }

    /// A ride comes from another zone with its driver, after the tick `last` of this one. The time on the way counts as
    /// driving time, but not as silence. One that comes back to its own zone has its place again, unless someone drives the one that stood there since. If the universe knows no such ride, the driver is on foot.
    pub(crate) fn come(
        &mut self,
        universe: &dyn Universe,
        player: EntityId,
        drives: &Drives,
        last: Tick,
    ) -> bool {
        let Some(ride) = universe.ride(drives.seed).filter(makes_sense) else {
            return false;
        };
        let ticks = u16::try_from(last.0.saturating_sub(drives.at.0)).unwrap_or(u16::MAX);
        let away = f32::from(ticks);
        // As in each tick without a motion.
        let slower = (1.0 - PACE).powf(away);
        let pace = Vec3::new(
            drives.pace.x * slower,
            drives.pace.y * slower,
            drives.pace.z * slower,
        );
        let home = of_kind(&ride, drives.home);
        let goes_home = self.claim(home, false);
        let mut leap = drives.leap;
        leap.lasts(away * TICK);
        let state = RideState {
            kind: ride.kind,
            ..drives.state
        };
        let parked = Parked {
            at: Placed { ride, state },
            seed: drives.seed,
            shown: state,
            slides: drives.slides,
            from: None,
            home,
            goes_home,
            knocked: drives.placed,
            used: true,
            left: last,
            seat: Some(Seat {
                driver: player,
                placed: drives.placed,
                bank: (drives.bank + away).min(MOST_BANKED),
                velocity: drives.velocity,
                pace,
                quiet: drives.quiet.saturating_add(ticks),
                heard: last,
                leap,
            }),
        };
        self.all.insert(drives.id, parked);
        self.drivers.insert(player, drives.id);
        true
    }

    /// Takes the motion of the driver, or keeps the ride where it was and says so with a new `placed`.
    fn drive(&mut self, world: &World, ride: EntityId, motion: Option<Motion>, tick: Tick) {
        let Some(parked) = self.all.get_mut(&ride) else {
            return;
        };
        let Some(seat) = &mut parked.seat else {
            return;
        };
        seat.bank = (seat.bank + 1.0).min(MOST_BANKED);
        seat.leap.lasts(TICK);
        seat.quiet = seat.quiet.saturating_add(1);
        let Some(mut motion) = motion.filter(|motion| motion.placed == seat.placed) else {
            seat.pace = toward(seat.pace, Vec3::default(), 1);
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
            let over = f32::from(seat.quiet);
            let average = Vec3::new(went.x / over, went.y / over, went.z / over);
            seat.pace = toward(seat.pace, average, seat.quiet);
            seat.quiet = 0;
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
            seat.quiet = 0;
            seat.placed = tick;
        }
    }

    /// The ride stands, with nobody aboard.
    fn release(&mut self, ride: EntityId, tick: Tick) {
        let Some(parked) = self.all.get_mut(&ride) else {
            return;
        };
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
        ride: EntityId,
        player: &mut Player,
        tick: Tick,
    ) {
        self.release(ride, tick);
        let parked = &self.all[&ride];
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
    /// stand in each other's places go together. One from another zone is no more, and a new one stands where one went to
    /// another zone long ago.
    fn go_home(&mut self, tick: Tick) {
        let long_ago = |since: Tick| tick.0 - since.0 >= GOES_HOME_AFTER;
        self.all.retain(|_, parked| {
            parked.goes_home || parked.seat.is_some() || !long_ago(parked.left)
        });
        let mut going: BTreeMap<EntityId, RideState> = self
            .all
            .iter()
            .filter(|(_, parked)| {
                parked.goes_home && parked.seat.is_none() && long_ago(parked.left)
            })
            .filter_map(|(&id, parked)| Some((id, parked.home?)))
            .filter(|(id, home)| self.all[id].at.state != *home)
            .collect();
        loop {
            let stays = |home: &RideState, length: f32| {
                let mut others = self.all.iter().filter(|(id, _)| !going.contains_key(id));
                others.all(|(_, other)| !other.near(home.position, length))
            };
            let free = |(id, home): (&EntityId, &RideState)| {
                stays(home, self.all[id].at.ride.length).then_some((*id, *home))
            };
            let still: BTreeMap<EntityId, RideState> = going.iter().filter_map(free).collect();
            if still.len() == going.len() {
                break;
            }
            going = still;
        }
        for (id, home) in going {
            if let Some(parked) = self.all.get_mut(&id) {
                parked.at.state = home;
            }
        }
        let free = |all: &BTreeMap<EntityId, Parked>, empty: &Empty| {
            let mut all = all.values();
            all.all(|other| !other.near(empty.home.position, empty.ride.length))
        };
        let mut at = 0;
        while at < self.empty.len() {
            let moves = !(self.owns)(self.empty[at].home.position);
            if (moves || long_ago(self.empty[at].since)) && free(&self.all, &self.empty[at]) {
                let Empty {
                    ride, seed, home, ..
                } = self.empty.remove(at);
                self.add(Parked::standing(ride, seed, home));
            } else {
                at += 1;
            }
        }
    }
}

/// Bytes do not say the kind: the universe does, from the seed.
fn of_kind(ride: &Ride, home: Option<RideState>) -> Option<RideState> {
    home.map(|home| RideState {
        kind: ride.kind,
        ..home
    })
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
