//! Whether a ride can have gone where its driver says. The client moves the ride at once, and the zone takes each
//! motion or keeps its own state.

use worldsim_core::{Motion, Ride, RideState, Vec3};
use worldsim_navigation::{Ball, Collisions};

use crate::{World, walk::on_ground_within};

/// How much over its top speed a ride may go, and how much over what it gains a driver may push it: the client and the
/// zone do not count the same ticks.
const SPEED_SLACK: f32 = 1.1;
const GAIN_SLACK: f32 = 1.25;
/// In meters per second, per second.
const GRAVITY: f32 = 9.81;
/// How far above the ground a motion may say that the ride is, and how far below, in meters.
const ABOVE: f32 = 3.0;
const BELOW: f32 = 1.0;
/// The overlap with a wall that still counts as touching, in meters: what is on the wire is rounded.
const SCRAPE: f32 = 0.05;
/// How much higher or lower than its middle a corner of a ride can stand at the top of a ledge, in meters.
const CREST: f32 = 0.25;
/// How far the ground may go up and down from one place on the way to the next, in meters. They are a quarter of the
/// width of the ride apart, so it climbs any ground flat enough to stand on, but not onto a low wall.
pub(crate) const CLIMBS: f32 = 0.5;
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
        // Gravity makes it fall, not its engine.
        let climbs = |v: Vec3| {
            length(Vec3 {
                z: v.z.max(0.0),
                ..v
            })
        };
        let falls = |v: Vec3| (-v.z).max(0.0);
        let gained = climbs(motion.velocity) - climbs(from.velocity);
        let fell = falls(motion.velocity) - falls(from.velocity);
        let needed = (far / top)
            .max(gained / (GAIN_SLACK * ride.most_gains))
            .max(fell / (GAIN_SLACK * ride.most_gains.max(GRAVITY)));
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
        motion.position.z = leads_to(world, ride, from.position, motion)?;
        Some(needed)
    }
}

/// How high the ride stands where `motion` leads, if it can go there from `was`.
fn leads_to(world: &World, ride: &Ride, was: Vec3, motion: &Motion) -> Option<f32> {
    let collisions = world.collisions.as_ref();
    let end = motion.position;
    let (east, north) = (end.x - was.x, end.y - was.y);
    let steps = (east.hypot(north) / (ride.width / 4.0)).ceil().max(1.0);
    // Straight from one motion to the next, though the ride may have taken a corner in between. So what goes the way
    // is half as wide as the ride.
    let thin = Ride {
        width: ride.width / 2.0,
        length: ride.width / 2.0,
        ..*ride
    };
    let (mut last, mut ground) = (was, was.z);
    let mut step = 1.0;
    while step <= steps {
        let share = step / steps;
        let next = Vec3::new(was.x + east * share, was.y + north * share, last.z);
        // Over a ledge, it can go back up onto the edge.
        let over_a_ledge =
            !has_ground(collisions, last) && ends(collisions, ride, last, motion.heading).is_some();
        let edge = last.z + if over_a_ledge { CREST } else { 0.0 };
        ground = ground_on_the_way(collisions, last, next, edge)?;
        let below = Vec3 { z: ground, ..next };
        let z = hangs(collisions, ride, below, motion.heading, last.z);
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
    if !(end.z - ABOVE - SCRAPE..=end.z + BELOW + SCRAPE).contains(&ground) {
        return None;
    }
    clear(world, ride, last, motion.heading).then_some(last.z)
}

/// How high a ride that comes from the height `was` is with its middle over `ground`.
///
/// Past a ledge, it hangs on the top until all of it is over. On the ground below, a part of it would be inside
/// the ledge, and the engine of the client would push it out again and again.
pub(crate) fn hangs(
    collisions: &dyn Collisions,
    ride: &Ride,
    ground: Vec3,
    heading: f32,
    was: f32,
) -> f32 {
    let steep = !has_ground(collisions, ground);
    if !steep && was - ground.z <= CLIMBS - CREST {
        return ground.z;
    }
    ends(collisions, ride, Vec3 { z: was, ..ground }, heading)
        .filter(|top| steep || top - ground.z > CLIMBS)
        .map_or(ground.z, |top| top.max(ground.z))
}

/// The highest ground that a corner of a ride stands on, if it is about as high as `middle`.
fn ends(collisions: &dyn Collisions, ride: &Ride, middle: Vec3, heading: f32) -> Option<f32> {
    let (sin, cos) = heading.sin_cos();
    let (long, wide) = (ride.length / 2.0, ride.width / 2.0);
    [(-long, -wide), (-long, wide), (long, -wide), (long, wide)]
        .into_iter()
        .filter_map(|(ahead, left)| {
            let corner = Vec3::new(
                middle.x + cos * ahead - sin * left,
                middle.y + sin * ahead + cos * left,
                middle.z,
            );
            on_ground_within(collisions, corner, CREST, CREST)
        })
        .reduce(f32::max)
}

/// Whether there is ground to stand on right at `point`.
fn has_ground(collisions: &dyn Collisions, point: Vec3) -> bool {
    on_ground_within(collisions, point, SCRAPE, SCRAPE).is_some()
}

/// The ground under `next`, a step away from `last`. A ride does not stand on steep ground, but it falls past it: off a
/// ledge, or down a slope. Up to `edge` it can also go the other way.
fn ground_on_the_way(
    collisions: &dyn Collisions,
    last: Vec3,
    next: Vec3,
    edge: f32,
) -> Option<f32> {
    on_ground_within(collisions, next, CLIMBS, DROPS).or_else(|| {
        let at = |up: f32| Vec3 {
            z: last.z + up,
            ..next
        };
        let steep = collisions.first_hit(at(CLIMBS), at(-DROPS))?;
        let goes_down =
            steep.normal.x * (next.x - last.x) + steep.normal.y * (next.y - last.y) > 0.0;
        (goes_down || steep.point.z <= edge).then_some(steep.point.z)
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
