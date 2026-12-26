//! Whether a ride can have gone where its driver says. The client moves the ride at once, and the zone takes each
//! motion or keeps its own state.

use worldsim_core::{Motion, Ride, RideState, Vec3};
use worldsim_navigation::{Ball, Collisions};

use crate::{World, walk::on_ground_within};

/// How much over its top speed a ride may go, and how much over what it gains a driver may push it: the client and the
/// zone do not count the same ticks.
const SPEED_SLACK: f32 = 1.1;
const GAIN_SLACK: f32 = 1.25;
/// How far above the ground a motion may say that the ride is, and how far below, in meters.
const ABOVE: f32 = 3.0;
const BELOW: f32 = 1.0;
/// The overlap with a wall that still counts as touching, in meters: what is on the wire is rounded.
const SCRAPE: f32 = 0.05;
/// How far the ground may go up and down from one place on the way to the next, in meters. They are half the width of
/// the ride apart.
const CLIMBS: f32 = 1.0;
const DROPS: f32 = 3.0;

/// Judges one motion of a ride. The same calls give the same answers (rule 23).
pub trait Judge: Send {
    /// The seconds that the ride needs to get from `from` to where `motion` says, at most `time`. `None` if it breaks a
    /// limit, or needs longer. It may set `motion` right where the client only rounds, as by putting the ride on the
    /// ground: what is left in it is what the zone takes.
    fn judge(
        &self,
        world: &World,
        ride: &Ride,
        from: &RideState,
        motion: &mut Motion,
        time: f32,
    ) -> Option<f32>;
}

/// Speed and gain of speed only, for what flies.
#[derive(Clone, Copy, Debug, Default)]
pub struct Speeds;

impl Judge for Speeds {
    fn judge(
        &self,
        _: &World,
        ride: &Ride,
        from: &RideState,
        motion: &mut Motion,
        time: f32,
    ) -> Option<f32> {
        let length = |v: Vec3| (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
        let (at, was) = (motion.position, from.position);
        let far = length(Vec3::new(at.x - was.x, at.y - was.y, at.z - was.z));
        let top = SPEED_SLACK * ride.top_speed;
        let speed = length(motion.velocity);
        // What is not a number passes no comparison, but `max` would drop it.
        if !(far.is_finite() && speed.is_finite() && motion.heading.is_finite()) || speed > top {
            return None;
        }
        let gained = (speed - length(from.velocity)).max(0.0);
        let needed = (far / top).max(gained / (GAIN_SLACK * ride.most_gains));
        (needed <= time).then_some(needed)
    }
}

/// [`Speeds`], then walls and ground, for what rolls.
#[derive(Clone, Copy, Debug, Default)]
pub struct Limits;

impl Judge for Limits {
    fn judge(
        &self,
        world: &World,
        ride: &Ride,
        from: &RideState,
        motion: &mut Motion,
        time: f32,
    ) -> Option<f32> {
        let needed = Speeds.judge(world, ride, from, motion, time)?;
        let collisions = world.collisions.as_ref();
        let (was, end) = (from.position, motion.position);
        let ground = ground_under(collisions, end, BELOW, ABOVE, was.z)?;
        let (east, north) = (end.x - was.x, end.y - was.y);
        let steps = (east.hypot(north) / (ride.width / 2.0)).ceil().max(1.0);
        // Straight from one motion to the next, though the ride may have taken a corner in between. So what goes the way
        // is half as wide as the ride.
        let thin = Ride {
            width: ride.width / 2.0,
            length: ride.width / 2.0,
            ..*ride
        };
        let mut last = was;
        let mut step = 1.0;
        while step <= steps {
            let share = step / steps;
            let next = Vec3::new(was.x + east * share, was.y + north * share, last.z);
            let z = ground_under(collisions, next, CLIMBS, DROPS, last.z)?;
            // Along the ground, not straight from start to end: a ride goes over the top of a ramp, not through it.
            let high = last.z.max(z) + ride.width / 2.0;
            let over = |at: Vec3| Vec3 { z: high, ..at };
            if collisions.first_hit(over(last), over(next)).is_some() {
                return None;
            }
            last = Vec3 { z, ..next };
            if !clear(world, &thin, last, motion.heading) {
                return None;
            }
            step += 1.0;
        }
        // Not another level, above or below the one that the ride is on.
        if (last.z - ground).abs() > SCRAPE {
            return None;
        }
        motion.position.z = ground;
        clear(world, ride, motion.position, motion.heading).then_some(needed)
    }
}

/// Ground to stand on, from `up` above a point to `down` below it. Too steep to stand on is right too for a ride that
/// comes from `above` it: off a ledge, it falls past such ground.
fn ground_under(
    collisions: &dyn Collisions,
    point: Vec3,
    up: f32,
    down: f32,
    above: f32,
) -> Option<f32> {
    on_ground_within(collisions, point, up, down).or_else(|| {
        let top = Vec3 {
            z: point.z + up,
            ..point
        };
        let bottom = Vec3 {
            z: point.z - down,
            ..point
        };
        let steep = collisions.first_hit(top, bottom)?.point.z;
        (steep <= above).then_some(steep)
    })
}

/// Whether the box of a ride stands in no wall. Balls as wide as it is, from its back to its front, stand for it.
pub(crate) fn clear(world: &World, ride: &Ride, middle: Vec3, heading: f32) -> bool {
    let radius = ride.width / 2.0;
    let reach = (ride.length / 2.0 - radius).max(0.0);
    let (sin, cos) = heading.sin_cos();
    let mut along = -reach;
    loop {
        let ball = Ball {
            center: Vec3::new(
                middle.x + cos * along,
                middle.y + sin * along,
                middle.z + radius,
            ),
            radius,
        };
        let contacts = world.collisions.contacts(ball);
        if contacts.iter().any(|contact| contact.depth > SCRAPE) {
            return false;
        }
        if along >= reach {
            return true;
        }
        along = (along + radius).min(reach);
    }
}
