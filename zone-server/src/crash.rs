//! What happens when two rides touch. The zone alone decides it, for both at once, so everyone sees the same crash. The
//! client of a driver works out the same thing ahead, to show it at once.

use std::f32::consts::FRAC_PI_4;

use worldsim_core::{Lean, Ride, RideState, TICKS_PER_SECOND, Vec3};

use crate::{
    World,
    judge::{CLIMBS, CREST, GRAVITY, clear, ends, flies, hangs},
    walk::on_ground_within,
};

/// How much of the speed at which they meet two rides keep to part again.
const BOUNCE: f32 = 0.2;
/// The overlap that nothing is done about, in meters: a driver sees the others a little late.
const BRUSH: f32 = 0.1;
/// Two rides that close in on each other slower than this only touch, in meters per second.
const GENTLE: f32 = 1.5;
/// Two rides that only touch are left to their drivers up to this overlap, in meters, and what the slower one covers in a
/// tick toward the other: the motions of two drivers did not leave at the same instant. So those who drive bumper to
/// bumper are not corrected at every tick.
const STUCK: f32 = 0.3;
/// How often to look for a crash on the way of a ride, in meters.
const STRIDE: f32 = 0.7;
/// How fast a ride that was hit loses speed, in meters per second, per second.
const SLIDES: f32 = 6.0;
/// How far the ground may go down in one tick under a ride that slides, in meters.
const DROPS: f32 = 1.0;
/// How far apart to look for a place for a ride that landed on an edge, in meters.
const SETTLES: f32 = 0.4;
/// In seconds.
#[expect(clippy::cast_precision_loss, reason = "20 is exact")]
pub(crate) const TICK: f32 = 1.0 / TICKS_PER_SECOND as f32;

/// The box of a ride, somewhere.
#[derive(Clone, Copy, Debug)]
pub struct Placed {
    pub ride: Ride,
    pub state: RideState,
}

/// Says when two rides crash and what it does to them. The same calls give the same answers (rule 23).
pub trait Crashes: Send {
    /// Where the two are after they crashed, and how fast they go. `None` if nothing happens to them. The order of the
    /// two changes nothing.
    fn crash(&self, one: &Placed, other: &Placed) -> Option<[RideState; 2]>;
}

/// Boxes that overlap share the speed at which they meet, and part. Each weighs as much as it covers ground.
#[derive(Clone, Copy, Debug, Default)]
pub struct Boxes;

/// Rides go through each other, as the ghosts of a race do.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ghosts;

impl Crashes for Ghosts {
    fn crash(&self, _: &Placed, _: &Placed) -> Option<[RideState; 2]> {
        None
    }
}

impl Placed {
    /// The point `ahead` of the middle and `left` of it.
    pub(crate) fn point(&self, ahead: f32, left: f32) -> Vec3 {
        let (sin, cos) = self.state.heading.sin_cos();
        let at = self.state.position;
        Vec3::new(
            at.x + cos * ahead - sin * left,
            at.y + sin * ahead + cos * left,
            at.z,
        )
    }

    /// The corners, and the middles of the long sides.
    pub(crate) fn outline(&self) -> [Vec3; 6] {
        let (long, wide) = (self.ride.length / 2.0, self.ride.width / 2.0);
        [
            (-long, -wide),
            (-long, wide),
            (0.0, -wide),
            (0.0, wide),
            (long, -wide),
            (long, wide),
        ]
        .map(|(ahead, left)| self.point(ahead, left))
    }

    /// From the middle to a corner, in meters.
    pub(crate) fn reach(&self) -> f32 {
        self.ride.length.hypot(self.ride.width) / 2.0
    }

    /// How far a point is from the box, seen from above.
    pub(crate) fn away(&self, point: Vec3) -> f32 {
        let (sin, cos) = self.state.heading.sin_cos();
        let at = self.state.position;
        let (east, north) = (point.x - at.x, point.y - at.y);
        let ahead = (east * cos + north * sin).abs() - self.ride.length / 2.0;
        let aside = (north * cos - east * sin).abs() - self.ride.width / 2.0;
        ahead.max(0.0).hypot(aside.max(0.0))
    }

    /// Whether what stands at the height `foot` and is `height` high is neither above nor below the box.
    pub(crate) fn level(&self, foot: f32, height: f32) -> bool {
        let own = self.state.position.z;
        foot < own + self.ride.height && own < foot + height
    }

    /// The way to push `other` out of this box, and how far. `None` if they are apart.
    fn overlap(&self, other: &Self) -> Option<((f32, f32), f32)> {
        let (own, its) = (self.state.position, other.state.position);
        let (east, north) = (its.x - own.x, its.y - own.y);
        if east.hypot(north) > self.reach() + other.reach() || !self.level(its.z, other.ride.height)
        {
            return None;
        }
        let axes = |heading: f32| {
            let (sin, cos) = heading.sin_cos();
            [(cos, sin), (-sin, cos)]
        };
        let (mine, theirs) = (axes(self.state.heading), axes(other.state.heading));
        let reach = |ride: &Ride, [long, wide]: [(f32, f32); 2], (x, y): (f32, f32)| {
            (long.0 * x + long.1 * y).abs() * ride.length / 2.0
                + (wide.0 * x + wide.1 * y).abs() * ride.width / 2.0
        };
        let mut least: Option<((f32, f32), f32)> = None;
        for (x, y) in mine.into_iter().chain(theirs) {
            let apart = east * x + north * y;
            let depth =
                reach(&self.ride, mine, (x, y)) + reach(&other.ride, theirs, (x, y)) - apart.abs();
            if depth <= 0.0 {
                return None;
            }
            if least.is_none_or(|(_, best)| depth < best) {
                let way = if apart < 0.0 { (-x, -y) } else { (x, y) };
                least = Some((way, depth));
            }
        }
        least
    }

    /// How far the middle is from a point, seen from above.
    pub(crate) fn gone(&self, was: Vec3) -> f32 {
        let at = self.state.position;
        (at.x - was.x).hypot(at.y - was.y)
    }

    /// The same ride, `share` of the way from `was` to here.
    pub(crate) fn on_the_way(&self, was: Vec3, share: f32) -> Self {
        let at = self.state.position;
        let mut placed = *self;
        if share < 1.0 {
            placed.state.position = Vec3::new(
                was.x + (at.x - was.x) * share,
                was.y + (at.y - was.y) * share,
                was.z + (at.z - was.z) * share,
            );
        }
        placed
    }

    pub(crate) fn touches(&self, other: &Self) -> bool {
        self.overlap(other).is_some_and(|(_, depth)| depth > BRUSH)
    }
}

impl Crashes for Boxes {
    fn crash(&self, one: &Placed, other: &Placed) -> Option<[RideState; 2]> {
        let ((x, y), depth) = one.overlap(other)?;
        let (was, its) = (one.state.velocity, other.state.velocity);
        let closing = (was.x - its.x) * x + (was.y - its.y) * y;
        let toward = |velocity: Vec3| (velocity.x * x + velocity.y * y).abs();
        let slower = toward(was).min(toward(its));
        // At most half of a ride, so that they never pass through each other.
        let half = one.ride.width.min(other.ride.width) / 2.0;
        let stuck = (STUCK + slower * TICK).min(half);
        if depth <= BRUSH || (closing <= GENTLE && depth <= stuck) {
            return None;
        }
        let weight = |placed: &Placed| placed.ride.length * placed.ride.width;
        let share = weight(other) / (weight(one) + weight(other));
        let push = (1.0 + BOUNCE) * closing.max(0.0);
        let moved = |state: &RideState, by: f32| RideState {
            position: Vec3 {
                x: state.position.x + x * by * depth,
                y: state.position.y + y * by * depth,
                ..state.position
            },
            velocity: Vec3 {
                x: state.velocity.x + x * by * push,
                y: state.velocity.y + y * by * push,
                ..state.velocity
            },
            ..*state
        };
        Some([moved(&one.state, -share), moved(&other.state, 1.0 - share)])
    }
}

/// The first crash on the way of two rides, each going straight from where it was, or else where they are now. A motion
/// can be longer than a ride, so its end alone does not show what it went through.
pub(crate) fn meet(
    crashes: &dyn Crashes,
    one: &Placed,
    was: Vec3,
    other: &Placed,
    its: Vec3,
) -> Option<[RideState; 2]> {
    if one.reach() + other.reach() + one.gone(was) + other.gone(its)
        < one.gone(other.state.position)
    {
        return None;
    }
    let steps = steps(one.gone(was).max(other.gone(its)));
    (1..=steps).find_map(|step| {
        let share = share(step, steps);
        crashes.crash(&one.on_the_way(was, share), &other.on_the_way(its, share))
    })
}

/// How many times to look on a way of `far` meters, so that nothing as wide as a person is missed.
pub(crate) fn steps(far: f32) -> u16 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a motion is a few meters long, and one that is not saturates"
    )]
    let steps = (far / STRIDE).ceil() as u16;
    steps.max(1)
}

pub(crate) fn share(step: u16, steps: u16) -> f32 {
    f32::from(step) / f32::from(steps)
}

/// Gives a ride the state that a crash left it in. It does not go into a wall for it.
pub(crate) fn knock(world: &World, placed: &mut Placed, after: RideState) {
    let from = placed.state.position;
    placed.state = after;
    let free = if flies(world.collisions.as_ref(), placed) {
        clear(world, &placed.ride, after.position, after.heading)
    } else {
        stands(world, placed, after.position)
    };
    if !free {
        placed.state.position = from;
    }
}

/// One tick of a ride in the air. A wall stops it, but it still falls.
pub(crate) fn falls(world: &World, placed: &mut Placed) {
    let collisions = world.collisions.as_ref();
    let Placed { ride, state } = placed;
    let at = state.position;
    let velocity = &mut state.velocity;
    velocity.z -= GRAVITY * TICK;
    let on = |height: f32| {
        Vec3::new(
            at.x + velocity.x * TICK,
            at.y + velocity.y * TICK,
            at.z + height,
        )
    };
    let middle = ride.height / 2.0;
    let from = Vec3 {
        z: at.z + middle,
        ..at
    };
    let walled = collisions.first_hit(from, on(middle)).is_some();
    let over = if walled || !clear(world, ride, on(0.0), state.heading) {
        (velocity.x, velocity.y) = (0.0, 0.0);
        at
    } else {
        on(0.0)
    };
    let next = Vec3 {
        z: at.z + velocity.z * TICK,
        ..over
    };
    let ground = collisions.first_hit(over, next).map(|hit| hit.point.z);
    // All the way down: a fast fall must not miss the top of what its corners land on.
    let edge = || {
        let mut z = at.z;
        loop {
            z = (z - 2.0 * CREST).max(next.z);
            let found = ends(collisions, ride, Vec3 { z, ..next }, state.heading);
            if found.is_some() || z <= next.z {
                return found;
            }
        }
    };
    let lands = if velocity.z <= 0.0 {
        [ground, edge()].into_iter().flatten().reduce(f32::max)
    } else {
        None
    };
    state.position = next;
    if let Some(z) = lands {
        state.position.z = z;
        velocity.z = 0.0;
        state.lean = Lean::default();
        settle(world, placed);
    }
}

/// Moves a ride that landed on the edge of something to the nearest place where it can stand. It never ends up inside a
/// wall, which its driver could not leave.
fn settle(world: &World, placed: &mut Placed) {
    let at = placed.state.position;
    if clear(world, &placed.ride, at, placed.state.heading) {
        return;
    }
    let collisions = world.collisions.as_ref();
    let middle = |at: Vec3| Vec3 {
        z: at.z + CLIMBS,
        ..at
    };
    let around = (1_u8..=10).flat_map(|far| (0_u8..8).map(move |way| (far, way)));
    for (far, way) in around {
        let (sin, cos) = (f32::from(way) * FRAC_PI_4).sin_cos();
        let far = f32::from(far) * SETTLES;
        let there = Vec3::new(at.x + cos * far, at.y + sin * far, at.z);
        let walled = collisions.first_hit(middle(at), middle(there)).is_some();
        if !walled && stands(world, placed, there) {
            placed.state.velocity = Vec3::default();
            return;
        }
    }
}

/// One tick of a ride that was hit, or left in the air: it falls, then slides, slower and slower, up to the next wall.
/// `false` once it stands.
pub(crate) fn slide(world: &World, placed: &mut Placed) -> bool {
    if flies(world.collisions.as_ref(), placed) {
        falls(world, placed);
        return true;
    }
    let velocity = placed.state.velocity;
    let speed = velocity.x.hypot(velocity.y);
    let left = speed - SLIDES * TICK;
    placed.state.velocity = Vec3::default();
    let at = placed.state.position;
    if left <= 0.0 {
        // Off its springs.
        if !stands(world, placed, at) {
            settle(world, placed);
        }
        return false;
    }
    let (east, north) = (velocity.x * left / speed, velocity.y * left / speed);
    let next = Vec3::new(at.x + east * TICK, at.y + north * TICK, at.z);
    if !stands(world, placed, next) {
        return false;
    }
    placed.state.velocity = Vec3::new(east, north, 0.0);
    true
}

/// Puts a ride at `position`, on the ground there, if it can stand there.
pub(crate) fn stands(world: &World, placed: &mut Placed, position: Vec3) -> bool {
    let Some(z) = on_ground_within(world.collisions.as_ref(), position, CLIMBS, DROPS) else {
        return false;
    };
    let ground = Vec3 { z, ..position };
    let (heading, was) = (placed.state.heading, placed.state.position.z);
    let z = hangs(
        world.collisions.as_ref(),
        &placed.ride,
        ground,
        heading,
        was,
    );
    let position = Vec3 { z, ..position };
    let free = clear(world, &placed.ride, position, heading);
    if free {
        placed.state.position = position;
    }
    free
}

#[cfg(test)]
pub(crate) mod tests {
    use worldsim_core::{Driving, KindId};

    use super::*;

    pub(crate) fn at(x: f32, y: f32, east: f32, heading: f32) -> Placed {
        Placed {
            ride: Ride {
                kind: KindId::default(),
                length: 4.0,
                width: 2.0,
                height: 1.5,
                top_speed: 30.0,
                gains: 2.0,
                most_gains: 5.0,
                driving: Driving {
                    boards_from: 3.0,
                    boards_below: 1.0,
                    leaves_below: 3.0,
                    harms_from: 3.0,
                    kills_from: 15.0,
                },
                brakes: 3.0,
            },
            state: RideState {
                kind: KindId::default(),
                position: Vec3::new(x, y, 0.0),
                velocity: Vec3::new(east, 0.0, 0.0),
                heading,
                lean: Lean::default(),
            },
        }
    }

    #[test]
    fn a_ride_gives_its_speed_to_one_that_stands() {
        let [behind, ahead] = Boxes
            .crash(&at(0.0, 0.0, 10.0, 0.0), &at(3.8, 0.0, 0.0, 0.0))
            .unwrap_or_else(|| panic!());
        assert!((behind.velocity.x - 4.0).abs() < 1e-3);
        assert!((ahead.velocity.x - 6.0).abs() < 1e-3);
        assert!((ahead.position.x - behind.position.x - 4.0).abs() < 1e-3);
    }

    #[test]
    fn the_order_of_the_two_changes_nothing() {
        let (one, other) = (at(0.0, 0.0, 10.0, 0.4), at(2.0, 1.5, -3.0, 2.0));
        let [a, b] = Boxes.crash(&one, &other).unwrap_or_else(|| panic!());
        let [d, c] = Boxes.crash(&other, &one).unwrap_or_else(|| panic!());
        for (left, right) in [(a, c), (b, d)] {
            assert!((left.velocity.x - right.velocity.x).abs() < 1e-3);
            assert!((left.velocity.y - right.velocity.y).abs() < 1e-3);
            assert!((left.position.x - right.position.x).abs() < 1e-3);
        }
    }

    #[test]
    fn rides_side_by_side_or_on_two_levels_do_not_touch() {
        assert!(
            Boxes
                .crash(&at(0.0, 0.0, 10.0, 0.0), &at(0.0, 2.05, 0.0, 0.0))
                .is_none()
        );
        // The corner of a box that stands across points past the other.
        assert!(
            Boxes
                .crash(&at(0.0, 0.0, 0.0, 0.0), &at(3.3, 2.3, 0.0, 0.785))
                .is_none()
        );
        let mut above = at(1.0, 0.0, 0.0, 0.0);
        above.state.position.z = 5.0;
        assert!(Boxes.crash(&at(0.0, 0.0, 10.0, 0.0), &above).is_none());
    }
}
