//! How an order becomes a move.

use worldsim_core::{Go, Order, Places, TICKS_PER_SECOND, Vec3};

use crate::{Body, World, random::Random, simulation::Pose};

/// The farthest that one search goes, in meters. A goal beyond is walked toward, a part at a time.
const FARTHEST: f32 = 80.0;
/// How near and how far a wanderer picks its next point, in meters.
const WANDER: (f32, f32) = (20.0, 80.0);
/// How far a character that gets away wants to get, in meters.
const FLEES: f32 = 40.0;
/// The ways it tries, in radians from straight away.
const ANGLES: [f32; 7] = [0.0, 0.8, -0.8, 1.6, -1.6, 2.4, -2.4];
/// A way out may come this much closer to the threat than where it starts, as a share of the distance. Else a dead end
/// would send whoever is in it past the threat.
const CLOSER: f32 = 0.7;
/// A goal that moved less than this from where the way leads needs no new way.
const SAME_GOAL: f32 = 2.0;
/// A turn of the way is reached this close to it. The way goes closer to walls than a body can.
const TURN: f32 = 0.35;
/// The closest a character gets to a goal that it was told to reach.
const ARRIVED: f32 = 0.2;
/// A walker that hardly moved for this long is stuck: 1 s.
const STUCK: u64 = TICKS_PER_SECOND;
/// Far enough from where it was 1 s ago not to be stuck, in meters.
const PROGRESS: f32 = 0.5;

/// What the way was asked for.
#[derive(Clone, Copy, Default)]
enum Aim {
    #[default]
    Nowhere,
    Wander,
    To(Vec3),
    Away(Places),
}

/// What one character remembers in order to get where it wants.
pub(crate) struct Steering {
    aim: Aim,
    /// The turns still to reach, the next one last.
    way: Vec<Vec3>,
    /// Whether another search is due once the way is used up.
    goes_on: bool,
    /// Whether it waits for its turn to search.
    pub(crate) waits: bool,
    /// The angles of getting away that have led nowhere.
    tried: usize,
    /// Without a way, the direction in which it gets away, and since when, in ticks lived through. It
    /// holds for 1 s, unless the threats move: between two of them, each step would turn it around.
    straight: Option<(f32, u64)>,
    /// Where it last made progress, and when, in ticks lived through.
    mark: (Vec3, u64),
    random: Random,
}

fn flat(from: Vec3, to: Vec3) -> f32 {
    (to.x - from.x).hypot(to.y - from.y)
}

/// The point `far` meters from `from`, `angle` radians from the east.
fn toward(from: Vec3, angle: f32, far: f32) -> Vec3 {
    let (sin, cos) = angle.sin_cos();
    Vec3::new(from.x + cos * far, from.y + sin * far, from.z)
}

/// `point` moved up or down to the first thing below it, which on a slope is not at its height.
pub(crate) fn on_surface(world: &World, point: Vec3, reach: f32) -> Option<Vec3> {
    let above = Vec3::new(point.x, point.y, point.z + reach);
    let below = Vec3::new(point.x, point.y, point.z - reach);
    let hit = world.collisions.first_hit(above, below)?;
    Some(Vec3::new(point.x, point.y, hit.point.z))
}

/// How near the way from `from` through the points of `way` comes to `threat`.
fn nearest<'a>(from: Vec3, way: impl IntoIterator<Item = &'a Vec3>, threat: Vec3) -> f32 {
    let mut start = from;
    let mut least = flat(from, threat);
    for &end in way {
        let (east, north) = (end.x - start.x, end.y - start.y);
        let along = (threat.x - start.x) * east + (threat.y - start.y) * north;
        let length = east * east + north * north;
        let share = if length > 0.0 {
            (along / length).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let point = Vec3::new(start.x + east * share, start.y + north * share, start.z);
        least = least.min(flat(point, threat));
        start = end;
    }
    least
}

fn avoids<'a>(
    from: Vec3,
    way: &(impl IntoIterator<Item = &'a Vec3> + Clone),
    threats: &Places,
) -> bool {
    threats
        .as_slice()
        .iter()
        .all(|&threat| nearest(from, way.clone(), threat) >= CLOSER * flat(from, threat))
}

/// The way straight out, in radians from the east. The nearer a threat, the more it counts.
fn away(at: Vec3, threats: &Places, heading: f32) -> f32 {
    let (mut east, mut north) = (0.0, 0.0);
    for threat in threats.as_slice() {
        let (x, y) = (at.x - threat.x, at.y - threat.y);
        let square = x * x + y * y;
        if square > 0.0 {
            east += x / square;
            north += y / square;
        }
    }
    if east == 0.0 && north == 0.0 {
        heading
    } else {
        north.atan2(east)
    }
}

/// Meters per second, within what the body can do.
fn pace(order: &Order, body: Body) -> f32 {
    if order.speed > 0.0 {
        order.speed.min(body.top_speed())
    } else {
        0.0
    }
}

impl Steering {
    pub(crate) fn new(random: Random, at: Vec3) -> Self {
        Self {
            aim: Aim::Nowhere,
            way: Vec::new(),
            goes_on: false,
            waits: false,
            tried: 0,
            straight: None,
            mark: (at, 0),
            random,
        }
    }

    /// Takes the order of this tick. Whether a search is now due.
    pub(crate) fn heed(&mut self, lived: u64, pose: &Pose, order: &Order, body: Body) -> bool {
        let (at, heading) = (pose.position, pose.heading);
        let aim = match order.go {
            Go::Stay => Aim::Nowhere,
            Go::Wander => Aim::Wander,
            Go::To { goal, near } if flat(at, goal) <= near.max(ARRIVED) => Aim::Nowhere,
            Go::To { goal, .. } => Aim::To(goal),
            Go::AwayFrom(threats) => Aim::Away(threats),
        };
        self.straight = match (self.straight, aim) {
            (Some((_, since)), Aim::Away(threats))
                if lived - since < STUCK
                    && matches!(self.aim, Aim::Away(old) if old == threats) =>
            {
                self.straight
            }
            (_, Aim::Away(threats)) => Some((away(at, &threats, heading), lived)),
            _ => None,
        };
        let unchanged = match (self.aim, aim) {
            (Aim::Nowhere, Aim::Nowhere) | (Aim::Wander, Aim::Wander) => true,
            (Aim::To(old), Aim::To(new)) => flat(old, new) <= SAME_GOAL,
            // What it gets away from moves all the time. It only turns when its way has become wrong.
            (Aim::Away(_), Aim::Away(new)) => {
                self.aim = aim;
                self.way.is_empty() || avoids(at, &self.way.iter().rev(), &new)
            }
            _ => false,
        };
        if !unchanged {
            // A way to where the goal was is better than none. Any other old way may lead anywhere.
            if !matches!((self.aim, aim), (Aim::To(_), Aim::To(_))) {
                self.way.clear();
                self.mark = (at, lived);
            }
            self.aim = aim;
            self.goes_on = false;
            self.tried = 0;
            return !matches!(aim, Aim::Nowhere);
        }
        let pace = pace(order, body);
        let stands = matches!(self.aim, Aim::Nowhere)
            || (matches!(self.aim, Aim::Wander) && self.way.is_empty())
            || pace <= 0.0;
        if stands || flat(self.mark.0, at) > PROGRESS.min(pace / 4.0) {
            self.mark = (at, lived);
        } else if lived - self.mark.1 >= STUCK {
            self.mark = (at, lived);
            self.way.clear();
            if matches!(self.aim, Aim::Away(_)) {
                self.tried = (self.tried + 1) % ANGLES.len();
            }
            return true;
        }
        let used_up = self.way.is_empty() && self.goes_on;
        self.goes_on &= !used_up;
        used_up
    }

    /// Looks for a way, once. `None` if nothing asks for one any more, or else whether it wants
    /// another turn.
    pub(crate) fn search(&mut self, world: &World, pose: &Pose) -> Option<bool> {
        let at = pose.position;
        let (target, goes_on) = match self.aim {
            Aim::Nowhere => return None,
            Aim::Wander => {
                let angle = self.random.between(0.0, std::f32::consts::TAU);
                let far = self.random.between(WANDER.0, WANDER.1);
                (on_surface(world, toward(at, angle, far), 20.0), true)
            }
            Aim::To(goal) if flat(at, goal) > FARTHEST => {
                let angle = (goal.y - at.y).atan2(goal.x - at.x);
                (on_surface(world, toward(at, angle, FARTHEST), 20.0), true)
            }
            Aim::To(goal) => (Some(goal), false),
            Aim::Away(threats) => {
                let angle = away(at, &threats, pose.heading) + ANGLES[self.tried];
                (on_surface(world, toward(at, angle, FLEES), 20.0), true)
            }
        };
        let way = target
            .and_then(|target| world.paths.path(at, target).ok())
            .filter(|way| match self.aim {
                Aim::Away(threats) => avoids(at, &way.as_slice(), &threats),
                Aim::Nowhere | Aim::Wander | Aim::To(_) => true,
            });
        let Some(way) = way else {
            return Some(match self.aim {
                Aim::Wander => true,
                Aim::Away(_) => {
                    self.tried = (self.tried + 1) % ANGLES.len();
                    self.tried != 0
                }
                // It walks straight on, and asks again if that gets it stuck.
                Aim::Nowhere | Aim::To(_) => false,
            });
        };
        // The first point is where it stands.
        self.way = way.into_iter().skip(1).rev().collect();
        self.goes_on = goes_on;
        self.tried = 0;
        Some(false)
    }

    /// How far to move in this tick, east and north, in meters. Turns the body that way.
    pub(crate) fn stride(&mut self, pose: &mut Pose, order: &Order, body: Body) -> (f32, f32) {
        let at = pose.position;
        while self.way.last().is_some_and(|&turn| flat(at, turn) <= TURN) {
            self.way.pop();
        }
        #[expect(clippy::cast_precision_loss, reason = "20 is exact")]
        let stride = pace(order, body) / TICKS_PER_SECOND as f32;
        let next = self.way.last().copied();
        let (target, stride) = match order.go {
            Go::Stay => return (0.0, 0.0),
            Go::To { goal, near } => {
                if flat(at, goal) <= near.max(ARRIVED) {
                    self.way.clear();
                    pose.face(goal.x - at.x, goal.y - at.y);
                    return (0.0, 0.0);
                }
                let target = next.unwrap_or(goal);
                (target, stride.min(flat(at, target)))
            }
            Go::Wander => match next {
                Some(target) => (target, stride.min(flat(at, target))),
                None => return (0.0, 0.0),
            },
            Go::AwayFrom(threats) => {
                // With no way yet, straight away: the walk slides along what is in the way.
                let angle = self
                    .straight
                    .map_or_else(|| away(at, &threats, pose.heading), |(angle, _)| angle);
                (next.unwrap_or(toward(at, angle, FLEES)), stride)
            }
        };
        let (east, north) = (target.x - at.x, target.y - at.y);
        let length = east.hypot(north);
        if !(stride > 0.0 && length > 0.0 && length.is_finite()) {
            return (0.0, 0.0);
        }
        pose.face(east, north);
        (east / length * stride, north / length * stride)
    }
}
