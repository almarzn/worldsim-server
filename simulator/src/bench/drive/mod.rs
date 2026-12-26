//! Players who drive with the physics engine of a game, against the real zone server and gateway.
//!
//! The engine runs in each client, and only there: the zone has its limits and its boxes. So this measures what two
//! programs that work out a ride in two ways make of it.

mod course;
mod driver;
mod vehicle;

use std::{
    collections::BTreeMap,
    fmt,
    net::SocketAddr,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use worldsim_core::{Board, EntityId, Lean, Motion, Ride, RideState, Shots, Tick, Vec3, Wish};
use worldsim_gateway::{Config, Gateway};
use worldsim_navigation::Geometry;
use worldsim_network::{Client, Datagrams, Faults, MemoryNetwork, MemorySocket};
use worldsim_urban_rules::Urban;
use worldsim_zone_server::{
    Body, FIRST_PARKED, Figures, Input, Judge as Judges, Leap, Limits, Pace, Report as Times,
    Server, Simulation, Speeds, Walker, World,
};

pub use course::Course;
use driver::{Driver, Style, far};

use crate::bench::{
    Judge, Link, Quality, Report, Spread, Truth, random::Random, screen::milliseconds,
    screen::world_time,
};

const STEPS_PER_SECOND: u64 = 240;
const STEPS_PER_MOVE: u64 = 2;
const STEPS_PER_PICTURE: u64 = 4;
const STEPS_PER_TICK: u64 = 12;
const EPOCH: Duration = Duration::from_secs(1_000_000);
const AFTERWARDS: u64 = 2;
/// Before this, players connect and get in.
const SETTLES: u64 = 3;
/// Slower than this, in meters per second, where a ride was a moment ago says nothing of how late the zone is.
const MOVES: f32 = 2.0;
/// Others this near are compared, in meters.
const NEAR: f32 = 60.0;
const PICTURES: f64 = 60.0;
/// A ride that goes further than this between two pictures, in meters, was put elsewhere.
const PUT_BACK: f32 = 0.7;

/// Why a zone does not take a motion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Refusal {
    /// It says that it goes faster than the ride can.
    Speed,
    /// It gains more speed than the ride can.
    Gain,
    /// It went further than the ride can in the time that it had.
    Way,
    /// There is no ground, or it is above the ride.
    Height,
    /// It is higher than it can leap.
    Leap,
    /// A wall, or a step in the ground.
    Wall,
}

/// Drivers who go round a [`Course`]. Same scene, same report (rule 23).
#[derive(Clone, Copy, Debug)]
pub struct Drive {
    pub course: Course,
    pub quality: Quality,
    pub drivers: u16,
    /// Rides of the zone on the same course.
    pub traffic: usize,
    pub seconds: u64,
    pub seed: u64,
}

/// What came of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Driven {
    /// At the wheel, all drivers together, in seconds.
    pub driven: f64,
    /// Of that, with no wheel on the ground.
    pub flown: f64,
    /// Meters per second.
    pub speed: Spread,
    /// Motions that the zone did not take, by why.
    pub refusals: BTreeMap<Refusal, u64>,
    /// Crashes that a client felt, and those that the zone decided for the ride of a driver.
    pub felt: usize,
    pub crashes: u64,
    /// Crashes that a client felt and the zone never saw, and those that only the zone saw.
    pub unanswered: usize,
    pub unfelt: u64,
    /// From when a client feels a crash to when it has the decision of the zone, in milliseconds.
    pub answers: Spread,
    /// How far a client moves its own ride, in meters, when the zone refuses, and when it decides a crash.
    pub refused_by: Spread,
    pub crashed_by: Spread,
    /// From where the zone has a ride to the way that it went in its own client, in meters, and since when it was there,
    /// in milliseconds.
    pub gap: Spread,
    pub late: Spread,
    /// From where a driver sees the ride of another one to where that one has it at the same instant, in meters: on the
    /// ground, and up or down.
    pub seen: Spread,
    pub height: Spread,
    /// How far the speed of a ride on the screen of another driver is from the one that it has in its own client at the
    /// same instant, in meters per second. This is what makes it shake.
    pub shake: Spread,
    /// How far a ride leans in its own client, in degrees, and how far from that the newest state of another driver is.
    pub leans: Spread,
    pub leans_off: Spread,
    /// The screens of the drivers, with the rides of the others only.
    pub screens: Report,
}

impl Driven {
    /// Times that the zone put a driver back, for each minute at the wheel.
    pub fn refusals_per_minute(&self) -> f64 {
        let count: u64 = self.refusals.values().sum();
        #[expect(clippy::cast_precision_loss, reason = "a figure to read")]
        let count = count as f64;
        count * 60.0 / self.driven.max(1.0)
    }
}

impl fmt::Display for Driven {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let three = |spread: &Spread, digits: usize| {
            format!(
                "{:.digits$}/{:.digits$}/{:.digits$}",
                spread.percentile(50),
                spread.percentile(99),
                spread.most()
            )
        };
        writeln!(
            f,
            "  {:.0} s at the wheel, {:.1} s in the air, at {} m/s (50%/99%/max, as below)",
            self.driven,
            self.flown,
            three(&self.speed, 1),
        )?;
        writeln!(
            f,
            "  put back {:.2} times per minute {:?}, by {} m",
            self.refusals_per_minute(),
            self.refusals,
            three(&self.refused_by, 2)
        )?;
        writeln!(
            f,
            "  crashes: {} felt, {} of them not decided, {} decided, {} of them not felt, answer after {} ms, moved by {} m",
            self.felt,
            self.unanswered,
            self.crashes,
            self.unfelt,
            three(&self.answers, 0),
            three(&self.crashed_by, 2)
        )?;
        writeln!(
            f,
            "  the zone has the ride {} m off its way, {} ms late",
            three(&self.gap, 3),
            three(&self.late, 0)
        )?;
        writeln!(
            f,
            "  others see it {} m away, {} m too high or low, and it shakes by {} m/s; it leans by {} degrees, {} degrees off for others",
            three(&self.seen, 2),
            three(&self.height, 2),
            three(&self.shake, 2),
            three(&self.leans, 1),
            three(&self.leans_off, 1)
        )?;
        write!(f, "{}", self.screens)
    }
}

type Refused = Arc<Mutex<Vec<(Vec3, Refusal)>>>;

/// The limits of the zone, and a note of each motion that breaks them.
struct Noted(Refused);

impl Judges for Noted {
    fn judge(
        &self,
        world: &World,
        ride: &Ride,
        from: &RideState,
        leap: &mut Leap,
        motion: &mut Motion,
        time: f32,
    ) -> Option<f32> {
        let said = *motion;
        let taken = Limits.judge(world, ride, from, leap, motion, time);
        if taken.is_none() {
            let why = why(world, ride, from, said, time);
            let mut refused = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            refused.push((from.position, why));
        }
        taken
    }
}

fn why(world: &World, ride: &Ride, from: &RideState, said: Motion, time: f32) -> Refusal {
    // Long enough for any way and any gain: what is left is the speed itself.
    const LONG: f32 = 1e6;
    let takes = |motion: Motion, time| {
        Speeds.judge(
            world,
            ride,
            from,
            &mut Leap::new(from),
            &mut { motion },
            time,
        )
    };
    if takes(said, LONG).is_none() {
        return Refusal::Speed;
    }
    if takes(said, time).is_none() {
        let still = Motion {
            velocity: Vec3::default(),
            ..said
        };
        return if takes(still, time).is_none() {
            Refusal::Way
        } else {
            Refusal::Gain
        };
    }
    let at = said.position;
    let hits = |up: f32, down: f32| {
        let point = |up: f32| Vec3 { z: at.z + up, ..at };
        world
            .collisions
            .first_hit(point(up), point(-down))
            .is_some()
    };
    if hits(1.0, 0.5) {
        Refusal::Wall
    } else if hits(0.0, 100.0) {
        Refusal::Leap
    } else {
        Refusal::Height
    }
}

/// The angle between two ways to lean, in degrees.
fn off_by(one: Lean, other: Lean) -> f64 {
    let up = |lean: Lean| {
        let (sin, cos) = lean.pitch.sin_cos();
        let (side, top) = lean.roll.sin_cos();
        Vec3::new(-sin * top, -side, cos * top)
    };
    let (a, b) = (up(one), up(other));
    let cos = a.x * b.x + a.y * b.y + a.z * b.z;
    f64::from(cos.clamp(-1.0, 1.0).acos().to_degrees())
}

struct Run {
    server: Server,
    drivers: Vec<Driver<MemorySocket>>,
    refused: Refused,
    /// The last decision of the zone about each driver.
    placed: BTreeMap<EntityId, Tick>,
    /// Every decision that counts, and whether it was a crash. A driver can hear of one after the next one is made.
    decisions: BTreeMap<(EntityId, Tick), bool>,
    truth: Truth,
    judge: Judge,
    /// For each driver, where the rides of the others were on its screen in the last picture, and where they really were.
    last: BTreeMap<EntityId, BTreeMap<EntityId, ([f64; 2], Vec3)>>,
    driven: Driven,
}

impl Drive {
    /// `clock` times the ticks of the zone. It changes nothing in the report.
    pub fn run(
        &self,
        mut clock: impl FnMut() -> Duration,
    ) -> Result<(Driven, Option<Times>), String> {
        let geometry = self.course.geometry()?;
        let network = MemoryNetwork::new(self.seed, Faults::NONE);
        let [zone_at, gateway_at, inside_at] =
            [1, 2, 3].map(|port| SocketAddr::from(([10, 0, 0, 1], port)));
        let mut zone_socket = network.socket(zone_at);
        let mut players_socket = network.socket(gateway_at);
        let mut inside_socket = network.socket(inside_at);
        let pace = Pace::new(EPOCH);
        let refused = Refused::default();
        let world = self.course.world(&geometry)?;
        let lanes = world.lanes.clone();
        let body = Body::new(0.4, 1.8, 4.0).ok_or("no such body")?;
        let urban = Urban::new().map_err(|error| format!("{error:?}"))?;
        let mut simulation = Simulation::new(world, body, pace.tick(Duration::ZERO))
            .inhabited(Box::new(urban), 0)
            .with_traffic(lanes, self.traffic)
            .with_rides(usize::from(self.drivers))
            .judged_by(Box::new(Noted(Arc::clone(&refused))));
        if simulation.parked() < usize::from(self.drivers) {
            return Err(format!(
                "there is only room for {} drivers",
                simulation.parked()
            ));
        }
        let drivers = (0..self.drivers)
            .map(|number| {
                let socket = network.socket(SocketAddr::from(([11, 0, 0, 1], number + 1)));
                self.driver(number, &mut simulation, gateway_at, socket)
            })
            .collect::<Result<_, _>>()?;
        let mut random = Random(self.seed);
        let config = Config {
            zones: vec![zone_at],
            most_players: usize::MAX,
            threads: 1,
        };
        let mut gateway = Gateway::new(config, || random.next());
        let mut run = Run {
            server: Server::new(simulation),
            drivers,
            refused,
            placed: BTreeMap::new(),
            decisions: BTreeMap::new(),
            truth: Truth::default(),
            judge: Judge::new(crate::bench::Limits::default().visible),
            last: BTreeMap::new(),
            driven: Driven::default(),
        };
        let mut figures = Figures::default();
        for step in 0..(self.seconds + AFTERWARDS) * STEPS_PER_SECOND {
            let since = Duration::from_nanos(step * 1_000_000_000 / STEPS_PER_SECOND);
            let now = EPOCH + since;
            network.advance(now);
            while let Some((from, payload)) = zone_socket.receive() {
                run.server.receive(now, from, &payload);
            }
            let settled =
                step > SETTLES * STEPS_PER_SECOND && step < self.seconds * STEPS_PER_SECOND;
            if step > 0 && step.is_multiple_of(STEPS_PER_TICK) {
                let before = clock();
                run.server.tick(now, pace.tick(since), &mut zone_socket);
                figures.add(clock().saturating_sub(before));
                run.after_tick(now, settled);
            }
            network.advance(now);
            gateway.step(now, &mut players_socket, &mut inside_socket);
            network.advance(now);
            run.hear(now, &geometry, settled);
            if step.is_multiple_of(STEPS_PER_MOVE) {
                for driver in &mut run.drivers {
                    driver.step(now);
                }
            }
            if settled && step.is_multiple_of(STEPS_PER_PICTURE) {
                run.draw(now);
            }
        }
        let measured =
            EPOCH + Duration::from_secs(SETTLES)..EPOCH + Duration::from_secs(self.seconds);
        for driver in &run.drivers {
            let count = |felt: &[Duration]| felt.iter().filter(|&at| measured.contains(at)).count();
            run.driven.felt += count(&driver.crashes);
            run.driven.unanswered += count(&driver.unanswered);
        }
        run.driven.screens = run.judge.report(&run.truth);
        Ok((run.driven, figures.take()))
    }

    /// Stands beside its ride at first.
    fn driver(
        &self,
        number: u16,
        simulation: &mut Simulation,
        gateway: SocketAddr,
        socket: MemorySocket,
    ) -> Result<Driver<MemorySocket>, String> {
        let id = EntityId(u64::from(number) + 1);
        let ride = EntityId(FIRST_PARKED + u64::from(number));
        let state = simulation
            .walkers()
            .find(|walker| walker.state.id == ride)
            .ok_or("no such ride")?
            .state;
        let input = Input {
            entity: id,
            connection: 0,
            sequence: 0,
            seen: Tick(0),
            wish: Wish::STAY,
            shots: Shots::NONE,
            board: Some(Board::OnFoot),
            motion: None,
        };
        let (sin, cos) = state.heading.sin_cos();
        let at = state.position;
        let beside = Vec3::new(at.x - sin * 1.6, at.y + cos * 1.6, at.z);
        simulation.enter(&input, beside);
        let mut random = Random(self.seed ^ (u64::from(number) << 32));
        let style = Style {
            course: self.course,
            // The rides stand beside lanes that go this way.
            backward: self.course != Course::Crashes || number % 2 == 0,
            aside: match self.course {
                // One side after the other.
                Course::Walls => {
                    if number % 2 == 0 {
                        5.5
                    } else {
                        -5.5
                    }
                }
                Course::Flat
                | Course::Hills
                | Course::Bumps
                | Course::Jumps
                | Course::Swerves
                | Course::Crashes => 0.0,
            },
            speed: 18.0 + 11.0 * random.share(),
        };
        let seed = random.next();
        let client = Client::new(id, vec![gateway], seed);
        // The urban rides all have this size.
        Ok(Driver::new(
            id,
            ride,
            [4.3, 1.8],
            style,
            client,
            Link::new(socket, self.quality, !seed),
        ))
    }
}

impl Run {
    /// Every client hears what came by `now`.
    fn hear(&mut self, now: Duration, geometry: &Geometry, settled: bool) {
        for driver in &mut self.drivers {
            let newest = driver.newest();
            let correction = driver.hear(now, geometry);
            if settled && driver.newest() > newest {
                self.judge
                    .state(now, driver.ride, world_time(driver.newest().0));
            }
            if let Some(correction) = correction
                && let Some(&crash) = self.decisions.get(&(driver.id, correction.placed))
            {
                let moved = f64::from(correction.moved);
                if crash {
                    self.driven.crashed_by.add(moved);
                    match correction.answers {
                        Some(answers) => self.driven.answers.add(milliseconds(answers)),
                        None => self.driven.unfelt += 1,
                    }
                } else {
                    self.driven.refused_by.add(moved);
                }
            }
        }
    }

    fn after_tick(&mut self, now: Duration, settled: bool) {
        let tick = self.server.simulation().tick();
        let walkers: BTreeMap<EntityId, Walker> = self
            .server
            .simulation()
            .walkers()
            .map(|walker| (walker.state.id, walker))
            .collect();
        let refused =
            std::mem::take(&mut *self.refused.lock().unwrap_or_else(PoisonError::into_inner));
        for driver in &self.drivers {
            let (Some(player), Some(ride)) = (walkers.get(&driver.id), walkers.get(&driver.ride))
            else {
                continue;
            };
            self.truth.note(tick, &ride.state);
            let at = ride.state.position;
            if let Some(placed) = player.controlled.and_then(|controlled| controlled.placed)
                && let last = self.placed.insert(driver.id, placed)
                && last != Some(placed)
            {
                let refusal = refused.iter().find(|(from, _)| *from == at);
                // The first one is that the player got in.
                if settled && last.is_some() {
                    match refusal {
                        Some(&(_, why)) => *self.driven.refusals.entry(why).or_default() += 1,
                        None => self.driven.crashes += 1,
                    }
                    self.decisions
                        .insert((driver.id, placed), refusal.is_none());
                }
            }
            let moves = ride.state.velocity;
            if settled && moves.x.hypot(moves.y) > MOVES {
                let nearest = driver
                    .way()
                    .iter()
                    .map(|&(when, place)| (when, far(place, at)))
                    .min_by(|a, b| a.1.total_cmp(&b.1));
                if let Some((when, gap)) = nearest {
                    self.driven.gap.add(f64::from(gap));
                    self.driven.late.add(milliseconds(now.saturating_sub(when)));
                }
            }
        }
        self.judge.settle(now, &self.truth);
        self.truth.forget(tick);
    }

    /// Every driver looks at the rides of the others.
    fn draw(&mut self, now: Duration) {
        let there: BTreeMap<EntityId, (Vec3, Lean)> = self
            .drivers
            .iter()
            .filter_map(|driver| {
                let vehicle = driver.vehicle()?;
                let stance = vehicle.stance();
                let speed = far(stance.velocity, Vec3::default());
                let seconds = 1.0 / PICTURES;
                self.driven.driven += seconds;
                self.driven.flown += if vehicle.flies() { seconds } else { 0.0 };
                self.driven.speed.add(f64::from(speed));
                self.driven.leans.add(f64::from(vehicle.leans()));
                Some((driver.ride, (stance.position, stance.lean)))
            })
            .collect();
        for driver in &self.drivers {
            let (Some(at), Some((own, _))) = (driver.screen.shows(now), there.get(&driver.ride))
            else {
                continue;
            };
            let mut shown = Vec::new();
            let mut last = BTreeMap::new();
            for (id, [x, y, z]) in driver.screen.picture(now, at) {
                let Some((place, leaned)) = there.get(&id).filter(|_| id != driver.ride) else {
                    continue;
                };
                shown.push((id, [x, y]));
                if far(*own, *place) < NEAR {
                    let off = (x - f64::from(place.x)).hypot(y - f64::from(place.y));
                    self.driven.seen.add(off);
                    let before = self.last.get(&driver.id).and_then(|last| last.get(&id));
                    if let Some(&([was_x, was_y], was)) = before
                        && far(was, *place) < PUT_BACK
                    {
                        let east = (x - was_x) - f64::from(place.x - was.x);
                        let north = (y - was_y) - f64::from(place.y - was.y);
                        self.driven.shake.add(east.hypot(north) * PICTURES);
                    }
                    last.insert(id, ([x, y], *place));
                    self.driven.height.add((z - f64::from(place.z)).abs());
                    if let Some(lean) = driver.lean(id) {
                        self.driven.leans_off.add(off_by(*leaned, lean));
                    }
                }
            }
            self.last.insert(driver.id, last);
            self.judge.picture(now, driver.ride, at, shown);
        }
    }
}
