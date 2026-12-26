//! One player at the wheel: its client, its connection, its own physics, and what it does with the wheel.

use std::{
    collections::{BTreeSet, VecDeque},
    net::SocketAddr,
    time::Duration,
};

use worldsim_core::{EntityId, Lean, Motion, Tick, Vec3};
use worldsim_navigation::Geometry;
use worldsim_network::{Client, Datagrams, FromClient, Sequence};

use super::{
    course::Course,
    vehicle::{Controls, STEP, Stance, Vehicle},
};
use crate::bench::{Link, Screen};

/// After a crash, the client says nothing new before the zone answers. The answer takes as long as any other, plus this.
const WAITS: Duration = Duration::from_millis(150);
/// A physics engine never lets two bodies overlap, and the zone looks for boxes that do. So the client says that its ride
/// went this much further into the other one, in meters.
const LEANS: f32 = 0.5;
/// And what it covers in this many seconds: the zone compares two motions that did not leave at the same instant.
const SAMPLES: f32 = 0.025;
/// A touch that changes the speed of the ride by less is no crash, in meters per second. The zone leaves two rides that
/// close in at up to 1.5 m/s to their drivers, and each takes a little more than half of it.
const SCRAPES: f32 = 0.9;
/// The others exist in the physics of a client this near, in meters.
const NEAR: f64 = 40.0;
/// Inputs sent whose answer is still awaited, at most: 5 s of them.
const AWAITED: usize = 100;
/// The client goes on by itself for this long at most from an old state.
const MOST_OWED: Duration = Duration::from_millis(200);
/// How long the way that it went is kept.
const REMEMBERS: Duration = Duration::from_millis(1500);
/// A driver who does not get on for this long goes backward for as long.
const STUCK: Duration = Duration::from_millis(1500);
/// Sideways, in meters per second, per second: how hard a driver takes a bend.
const DARES: f32 = 7.0;

/// Further than this from the line, in meters, a driver goes no faster than that, in meters per second.
const LOST: f32 = 6.0;
const RETURNS: f32 = 8.0;

/// How a driver goes round.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Style {
    pub(crate) course: Course,
    /// The other way round.
    pub(crate) backward: bool,
    /// How far to the left of the line, in meters.
    pub(crate) aside: f32,
    /// In meters per second.
    pub(crate) speed: f32,
}

/// The zone decided where the ride of a client is, and the client starts again from there.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Correction {
    pub(crate) placed: Tick,
    /// How far the client moves its ride for it, in meters.
    pub(crate) moved: f32,
    /// Since the client felt a crash that it waited for.
    pub(crate) answers: Option<Duration>,
}

/// At the wheel.
struct Wheel {
    vehicle: Vehicle,
    placed: Tick,
    /// When it last felt a crash, while it waits for the zone.
    crashed: Option<Duration>,
    /// Whom it touched in the last step.
    touches: BTreeSet<EntityId>,
    /// How far round it is.
    along: f32,
    slow: Duration,
    backs_until: Duration,
}

pub(crate) struct Driver<D> {
    pub(crate) id: EntityId,
    pub(crate) ride: EntityId,
    pub(crate) screen: Screen,
    client: Client,
    net: Link<D>,
    style: Style,
    size: [f32; 2],
    wheel: Option<Wheel>,
    sent: VecDeque<(Sequence, Duration)>,
    /// When the newest input that the zone applied left, and how old it was when the newest state came.
    applied: Option<Duration>,
    age: Duration,
    /// Where its ride went, since the last correction.
    way: VecDeque<(Duration, Vec3)>,
    /// When it felt each crash.
    pub(crate) crashes: Vec<Duration>,
    /// When it felt each of those that the zone did not decide in time.
    pub(crate) unanswered: Vec<Duration>,
}

/// Notes when each input leaves.
struct Tap<'a, D> {
    net: &'a mut D,
    now: Duration,
    sent: &'a mut VecDeque<(Sequence, Duration)>,
}

impl<D: Datagrams> Datagrams for Tap<'_, D> {
    fn send(&mut self, to: SocketAddr, payload: &[u8]) {
        if let Ok(FromClient::Input { sequence, .. }) = FromClient::decode(payload) {
            if self.sent.len() == AWAITED {
                self.sent.pop_front();
            }
            self.sent.push_back((sequence, self.now));
        }
        self.net.send(to, payload);
    }

    fn receive(&mut self) -> Option<(SocketAddr, Vec<u8>)> {
        self.net.receive()
    }
}

impl<D: Datagrams> Driver<D> {
    pub(crate) fn new(
        id: EntityId,
        ride: EntityId,
        size: [f32; 2],
        style: Style,
        mut client: Client,
        net: Link<D>,
    ) -> Self {
        client.board(Some(ride));
        Self {
            id,
            ride,
            screen: Screen::default(),
            client,
            net,
            style,
            size,
            wheel: None,
            sent: VecDeque::new(),
            applied: None,
            age: Duration::ZERO,
            way: VecDeque::new(),
            crashes: Vec::new(),
            unanswered: Vec::new(),
        }
    }

    pub(crate) fn newest(&self) -> Tick {
        self.client.view().tick()
    }

    pub(crate) fn vehicle(&self) -> Option<&Vehicle> {
        self.wheel.as_ref().map(|wheel| &wheel.vehicle)
    }

    pub(crate) fn way(&self) -> &VecDeque<(Duration, Vec3)> {
        &self.way
    }

    /// How another ride leans in the newest state.
    pub(crate) fn lean(&self, other: EntityId) -> Option<Lean> {
        let sighting = self
            .client
            .view()
            .others()
            .find(|one| one.state.id == other);
        sighting.map(|sighting| sighting.state.lean)
    }

    /// Hears what came by `now`, and starts again from the last decision of the zone if there is a new one.
    pub(crate) fn hear(&mut self, now: Duration, geometry: &Geometry) -> Option<Correction> {
        self.net.advance(now);
        let mut tap = Tap {
            net: &mut self.net,
            now,
            sent: &mut self.sent,
        };
        let newest = self.client.view().tick();
        self.client.update(now, &mut tap);
        let view = self.client.view();
        while let Some(&(sequence, left)) = self.sent.front()
            && view.applied().is_some_and(|applied| sequence <= applied)
        {
            self.applied = Some(left);
            self.sent.pop_front();
        }
        if let Some(left) = self.applied.filter(|_| view.tick() > newest) {
            self.age = now.saturating_sub(left);
        }
        self.screen.hear(now, view);
        let driving = view.driving()?;
        let state = driving.ride.state;
        let stance = Stance {
            position: state.position,
            velocity: state.velocity,
            heading: state.heading,
            lean: state.lean,
        };
        let placed = driving.placed;
        let owed = self.age.min(MOST_OWED);
        let Some(wheel) = &mut self.wheel else {
            self.wheel = Some(Wheel {
                vehicle: Vehicle::new(geometry, self.size, &stance),
                placed,
                crashed: None,
                touches: BTreeSet::new(),
                along: self.style.start(state.position),
                slow: Duration::ZERO,
                backs_until: Duration::ZERO,
            });
            return None;
        };
        if wheel.placed == placed {
            return None;
        }
        let was = wheel.vehicle.stance().position;
        wheel.vehicle.place(&stance);
        // The state is from a moment ago.
        let mut goes_on = Duration::ZERO;
        while goes_on < owed {
            wheel.vehicle.step(Controls::default());
            goes_on += Duration::from_secs_f32(STEP);
        }
        let is = wheel.vehicle.stance().position;
        wheel.placed = placed;
        let answers = wheel.crashed.take().map(|at| now.saturating_sub(at));
        self.way.clear();
        Some(Correction {
            placed,
            moved: far(was, is),
            answers,
        })
    }

    /// One step of the physics.
    pub(crate) fn step(&mut self, now: Duration) {
        let age = self.age;
        let Some(wheel) = &mut self.wheel else {
            return;
        };
        let passed = Duration::from_secs_f32(STEP);
        self.screen.drive(passed, age);
        // While it waits for the zone, the crash goes on by the physics alone.
        let waits = wheel.crashed.is_some_and(|at| now < at + age + WAITS);
        if !waits {
            self.unanswered.extend(wheel.crashed.take());
            see(wheel, &self.screen, &self.client, self.ride, now);
        }
        let speeds: Vec<(EntityId, Vec3)> = wheel.vehicle.speeds().collect();
        let controls = self.style.steer(wheel, now);
        let before = wheel.vehicle.stance();
        wheel.vehicle.step(controls);
        let after = wheel.vehicle.stance();
        let touches: BTreeSet<EntityId> = wheel.vehicle.touches().collect();
        let pushed = far(before.velocity, after.velocity);
        let hit = speeds
            .iter()
            .find(|(id, _)| touches.contains(id) && !wheel.touches.contains(id))
            .filter(|_| !waits && pushed > SCRAPES);
        wheel.touches = touches;
        if let Some(&(_, other)) = hit {
            self.crashes.push(now);
            wheel.crashed = Some(now);
            let (was, moves) = (before.position, before.velocity);
            let closing = far(moves, other).max(SCRAPES);
            let lean = LEANS + far(moves, Vec3::default()) * SAMPLES;
            let leans = |own: f32, other: f32| (own - other) / closing * lean;
            let position = Vec3::new(
                was.x + leans(moves.x, other.x),
                was.y + leans(moves.y, other.y),
                was.z,
            );
            tell(
                &mut self.client,
                wheel.placed,
                &Stance { position, ..before },
            );
        } else if !waits {
            tell(&mut self.client, wheel.placed, &after);
        }
        self.way.push_back((now, after.position));
        while self
            .way
            .front()
            .is_some_and(|&(at, _)| at + REMEMBERS < now)
        {
            self.way.pop_front();
        }
    }
}

fn tell(client: &mut Client, placed: Tick, stance: &Stance) {
    let motion = Motion::new(
        placed,
        stance.position,
        stance.velocity,
        stance.heading,
        stance.lean,
    );
    if let Some(motion) = motion {
        client.drive(motion);
    }
}

/// Puts the others into the physics where the screen shows them.
fn see(wheel: &mut Wheel, screen: &Screen, client: &Client, own: EntityId, now: Duration) {
    let Some(at) = screen.shows(now) else {
        return;
    };
    let here = wheel.vehicle.stance().position;
    let mut seen = BTreeSet::new();
    for (id, [x, y, z]) in screen.picture(now, at) {
        let near = (x - f64::from(here.x)).hypot(y - f64::from(here.y)) < NEAR;
        // Those who are aboard are where their rides are.
        let sighting = client.view().others().find(|other| other.state.id == id);
        let Some(state) = sighting.map(|sighting| sighting.state) else {
            continue;
        };
        if near && id != own && id.0 >= worldsim_zone_server::FIRST_RIDE {
            #[expect(clippy::cast_possible_truncation, reason = "a place in the world")]
            let position = Vec3::new(x as f32, y as f32, z as f32);
            wheel.vehicle.see(
                id,
                &Stance {
                    position,
                    velocity: state.velocity,
                    heading: state.heading,
                    lean: state.lean,
                },
            );
            seen.insert(id);
        }
    }
    wheel.vehicle.keep(|id| seen.contains(&id));
}

impl Style {
    /// How far round the course a ride at `at` is.
    fn start(&self, at: Vec3) -> f32 {
        let around = Course::around();
        let away = |along: f32| {
            let ([x, y], _) = self.course.line(along, 0.0);
            (x - at.x).hypot(y - at.y)
        };
        (0_u16..700)
            .map(|step| f32::from(step) / 700.0 * around)
            .min_by(|&a, &b| away(a).total_cmp(&away(b)))
            .unwrap_or(0.0)
    }

    fn steer(&self, wheel: &mut Wheel, now: Duration) -> Controls {
        let stance = wheel.vehicle.stance();
        let (at, moves) = (stance.position, stance.velocity);
        let (sin, cos) = stance.heading.sin_cos();
        let goes = moves.x * cos + moves.y * sin;
        wheel.along = self.course.nearest([at.x, at.y], wheel.along);
        if now < wheel.backs_until {
            return Controls {
                steer: -0.4,
                push: -4.0,
                brakes: false,
            };
        }
        wheel.slow = if goes.abs() < 1.0 {
            wheel.slow + Duration::from_secs_f32(STEP)
        } else {
            Duration::ZERO
        };
        if wheel.slow > STUCK {
            wheel.slow = Duration::ZERO;
            wheel.backs_until = now + STUCK;
        }
        // Toward a point of the line further on, the faster the further.
        let way = if self.backward { -1.0 } else { 1.0 };
        let ahead = 5.0 + 0.5 * goes.max(0.0);
        let ([x, y], _) = self.course.line(wheel.along + way * ahead, self.aside);
        let (east, north) = (x - at.x, y - at.y);
        let left = -sin * east + cos * north;
        let front = cos * east + sin * north;
        let steer = (2.0 * 2.6 * left).atan2(east * east + north * north);
        let steer = if front < 0.0 { left.signum() } else { steer };
        // Whoever lost the line comes back to it slowly.
        let ([x, y], _) = self.course.line(wheel.along, self.aside);
        let lost = front < 0.0 || (x - at.x).hypot(y - at.y) > LOST;
        // Slow enough for the bend by the time that it comes.
        let bend = (0..8_u8).any(|part| {
            let further = f32::from(part) / 7.0 * (5.0 + goes.max(0.0) * goes.max(0.0) / 12.0);
            Course::bends(wheel.along + way * further)
        });
        let most = if lost {
            RETURNS
        } else if bend {
            self.speed.min((DARES * (40.0 - self.aside)).sqrt())
        } else {
            self.speed
        };
        Controls {
            steer,
            push: if goes < most { 5.0 } else { 0.0 },
            brakes: goes > most + 1.0,
        }
    }
}

pub(crate) fn far(from: Vec3, to: Vec3) -> f32 {
    let (east, north, up) = (to.x - from.x, to.y - from.y, to.z - from.z);
    (east * east + north * north + up * up).sqrt()
}
