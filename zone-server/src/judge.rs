//! Whether a ride can have gone where its driver says. The client moves the ride at once, and the zone takes each
//! motion or keeps its own state.

use worldsim_core::{Motion, Ride, RideState, Vec3};
use worldsim_navigation::{Ball, Collisions};

use crate::{
    World,
    crash::{Placed, TICK},
    walk::on_ground_within,
};

/// How much over its top speed a ride may go, and how much over what it gains a driver may push it: the client and the
/// zone do not count the same ticks.
const SPEED_SLACK: f32 = 1.1;
const GAIN_SLACK: f32 = 1.25;
/// In meters per second, per second.
pub(crate) const GRAVITY: f32 = 9.81;
/// How far below the ground a motion may say that the ride is, in meters.
const BELOW: f32 = 1.0;
/// Up to here above the ground a ride counts as on it, on its springs, in meters.
pub(crate) const STANDS: f32 = 0.5;
/// What its springs can throw a ride up with, on top of the slope that it goes up, in meters per second.
const SPRINGS: f32 = 2.0;
/// What a crash can throw a ride up with, in meters per second.
const THROWS: f32 = 4.0;
/// For how long, in seconds: the two can climb each other for a moment.
const THROWN_FOR: f32 = 1.5;
/// How far above its leap a motion may say that the ride is, in meters.
const LEAP_SLACK: f32 = 0.3;
/// The motions of a ride in the air may come this much later than the one that it left the ground with, in seconds.
const LATE: f32 = 0.5;
/// A slope throws a ride up if it is this long, in meters. The ground this far back tells, so a kerb throws little.
const RUN_UP: [f32; 2] = [1.0, 2.0];
/// How long a ride must go at a speed until it counts whole, in seconds.
const PACE_OVER: f32 = 0.2;
/// How fast a ride can lose speed, in meters per second, per second: one whose motion is late did not stop.
const SLOWS: f32 = 10.0;
/// The overlap with a wall that still counts as touching, in meters: what is on the wire is rounded.
const SCRAPE: f32 = 0.05;
/// How much higher or lower than its middle a corner of a ride can stand at the top of a ledge, in meters.
pub(crate) const CREST: f32 = 0.25;
/// How far the ground may go up and down from one place on the way to the next, in meters. They are a quarter of the
/// width of the ride apart, so it climbs any ground flat enough to stand on, but not onto a low wall.
pub(crate) const CLIMBS: f32 = 0.5;
const DROPS: f32 = 1000.0;

/// How high a ride can be: thrown up from where it last touched the ground, and pulled down by gravity since.
#[derive(Clone, Copy, Debug)]
pub struct Leap {
    pub(crate) from: f32,
    /// Meters per second.
    pub(crate) up: f32,
    /// Seconds.
    pub(crate) since: f32,
    /// How fast the ride really goes, by how far its motions led, in meters per second.
    pub(crate) pace: f32,
    /// Seconds since its last motion.
    pub(crate) quiet: f32,
    /// Seconds left in which a crash can still throw it up.
    pub(crate) thrown: f32,
}

impl Leap {
    /// From where `state` has the ride.
    pub fn new(state: &RideState) -> Self {
        Self {
            from: state.position.z,
            up: SPRINGS,
            since: 0.0,
            pace: 0.0,
            quiet: 0.0,
            thrown: 0.0,
        }
    }

    /// The same after a crash, which throws a ride up as well: the zone only works out how it is thrown aside.
    pub(crate) fn thrown(state: &RideState) -> Self {
        let leap = Self::new(state);
        Self {
            up: leap.up + THROWS,
            thrown: THROWN_FOR,
            ..leap
        }
    }

    /// It crashed in the air: this throws it up once it touches the ground.
    pub(crate) fn crashes(&mut self) {
        self.thrown = THROWN_FOR;
    }

    pub(crate) fn lasts(&mut self, time: f32) {
        self.since += time;
        self.quiet += time;
        self.thrown = (self.thrown - time).max(0.0);
    }

    /// Notes a motion that leads `far`, and claims a speed. One long motion does not make a ride fast.
    fn goes(&mut self, far: f32, claims: f32) {
        let time = self.quiet.max(TICK);
        let share = (time / PACE_OVER).min(1.0);
        let real = self.pace + (far / time - self.pace) * share;
        self.pace = real.max(self.pace - SLOWS * self.quiet).min(claims);
        self.quiet = 0.0;
    }

    /// It is on ground at the height `at`, which goes up by `slope` meters for each meter on. What threw it up before
    /// still does, less what gravity took: it does not stop at the top of a ramp.
    fn touches(&mut self, at: f32, slope: f32, quiet: f32) {
        let throws = if self.thrown > 0.0 { THROWS } else { 0.0 };
        let still = self.up - GRAVITY * self.since;
        self.up = still.max(slope * self.pace + SPRINGS + throws);
        // The way between two motions is a straight line, and a ride that flew was over it by this much at most. On flat
        // ground it did not fly.
        let sags = GRAVITY / 8.0 * quiet * quiet;
        self.from = at + sags.min((self.up - SPRINGS).max(0.0));
        self.since = 0.0;
    }

    fn highest(&self) -> f32 {
        let time = (self.since - LATE).max(self.up / GRAVITY);
        self.from + self.up * time - GRAVITY / 2.0 * time * time + LEAP_SLACK
    }
}

/// Judges one motion of a ride. The same calls give the same answers (rule 23).
pub trait Judge: Send {
    /// The seconds that the ride needs to get from `from` to where `motion` says, at most `time`. `None` if it breaks a
    /// limit, or needs longer. It may set `motion` right where the client only rounds, as by lifting the ride onto the
    /// ground: what is left in it is what the zone takes. `leap` is how high the ride can be if it is in the air, and
    /// counts from here on if the motion is taken.
    fn judge(
        &self,
        world: &World,
        ride: &Ride,
        from: &RideState,
        leap: &mut Leap,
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
        _: &mut Leap,
        motion: &mut Motion,
        time: f32,
    ) -> Option<f32> {
        let length = |v: Vec3| (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
        let (at, was) = (motion.position, from.position);
        // Gravity makes it fall, not its engine.
        let climbs = |v: Vec3| {
            length(Vec3 {
                z: v.z.max(0.0),
                ..v
            })
        };
        let falls = |v: Vec3| (-v.z).max(0.0);
        let went = Vec3::new(at.x - was.x, at.y - was.y, at.z - was.z);
        let far = climbs(went);
        let top = SPEED_SLACK * ride.top_speed;
        let speed = climbs(motion.velocity);
        let down = SPEED_SLACK * ride.top_speed.max(falls(motion.velocity));
        // What is not a number passes no comparison, but `max` would drop it.
        if !(length(went).is_finite()
            && length(motion.velocity).is_finite()
            && speed.is_finite()
            && motion.heading.is_finite())
            || speed > top
        {
            return None;
        }
        let gained = climbs(motion.velocity) - climbs(from.velocity);
        let fell = falls(motion.velocity) - falls(from.velocity);
        let needed = (far / top)
            .max(falls(went) / down)
            .max(gained / (GAIN_SLACK * ride.most_gains))
            .max(fell / (GAIN_SLACK * ride.most_gains.max(GRAVITY)));
        (needed <= time).then_some(needed)
    }
}

/// [`Speeds`], then walls, ground and gravity, for what rolls.
#[derive(Clone, Copy, Debug, Default)]
pub struct Limits;

impl Judge for Limits {
    fn judge(
        &self,
        world: &World,
        ride: &Ride,
        from: &RideState,
        leap: &mut Leap,
        motion: &mut Motion,
        time: f32,
    ) -> Option<f32> {
        // How fast it goes up is for the slope and the leap to say.
        let flat = |velocity: Vec3| Vec3 {
            z: velocity.z.min(0.0),
            ..velocity
        };
        let was = RideState {
            velocity: flat(from.velocity),
            ..*from
        };
        let mut goes = Motion {
            velocity: flat(motion.velocity),
            ..*motion
        };
        let needed = Speeds.judge(world, ride, &was, leap, &mut goes, time)?;
        (motion.position.z, *leap) = leads_to(world, ride, from, *leap, motion)?;
        motion.velocity.z = motion.velocity.z.min(leap.up);
        Some(needed)
    }
}

/// How high the ride is where `motion` leads, if it can go there, and how high it can leap from there.
fn leads_to(
    world: &World,
    ride: &Ride,
    from: &RideState,
    mut leap: Leap,
    motion: &Motion,
) -> Option<(f32, Leap)> {
    let collisions = world.collisions.as_ref();
    let (was, end) = (from.position, motion.position);
    let (east, north) = (end.x - was.x, end.y - was.y);
    let far = east.hypot(north);
    let steps = (far / (ride.width / 4.0)).ceil().max(1.0);
    let claims = [from.velocity, motion.velocity]
        .map(|velocity| velocity.x.hypot(velocity.y))
        .into_iter()
        .fold(0.0, f32::max);
    // The time since the last motion went by on the way, not before it.
    let quiet = leap.quiet;
    leap.goes(far, claims);
    leap.since -= quiet;
    let slope = |at: Vec3| {
        if far > 0.0 {
            slope(collisions, at, (east / far, north / far))
        } else {
            0.0
        }
    };
    // Straight from one motion to the next, though the ride may have taken a corner in between. So what goes the way
    // is half as wide as the ride.
    let thin = Ride {
        width: ride.width / 2.0,
        length: ride.width / 2.0,
        ..*ride
    };
    // Where its wheels are when it stands, and where it is itself, on its springs or in the air.
    let mut last = Vec3 {
        z: foot(collisions, was),
        ..was
    };
    let (mut high, mut ground, mut flies) = (was.z, was.z, false);
    let mut step = 1.0;
    while step <= steps {
        let share = step / steps;
        leap.since += quiet / steps;
        let next = Vec3::new(was.x + east * share, was.y + north * share, last.z);
        // Over a ledge, it can go back up onto the edge.
        let over_a_ledge =
            !has_ground(collisions, last) && ends(collisions, ride, last, motion.heading).is_some();
        let edge = last.z + if over_a_ledge { CREST } else { 0.0 };
        ground = ground_on_the_way(collisions, last, next, edge)?;
        let below = Vec3 { z: ground, ..next };
        let stands = hangs(collisions, ride, below, motion.heading, last.z);
        let says = was.z + (end.z - was.z) * share;
        flies = says > stands + STANDS;
        let z = if flies {
            says
        } else {
            leap.touches(stands, slope(Vec3 { z: stands, ..next }), quiet);
            stands
        };
        // Along the ground, not straight from start to end: a ride goes over the top of a ramp, not through it.
        let over = high.max(says).max(z) + ride.width / 2.0;
        let over = |at: Vec3| Vec3 { z: over, ..at };
        if collisions.first_hit(over(last), over(next)).is_some() {
            return None;
        }
        // Nor does it go up through what is over it.
        let top = |at: Vec3, z: f32| Vec3 {
            z: z + ride.height,
            ..at
        };
        let rises = says.max(z);
        if flies
            && rises > high
            && collisions
                .first_hit(top(last, high), top(next, rises))
                .is_some()
        {
            return None;
        }
        last = Vec3 { z, ..next };
        high = rises;
        if !clear(world, &thin, last, motion.heading) {
            return None;
        }
        step += 1.0;
    }
    // Not another level, above the one that it is on, and no higher than it can leap.
    if ground > end.z + BELOW + SCRAPE || (flies && high > leap.highest()) {
        return None;
    }
    clear(world, ride, last, motion.heading).then_some((high, leap))
}

/// How much the ground went up on the last meters of the way to `at`, for each meter.
fn slope(collisions: &dyn Collisions, at: Vec3, way: (f32, f32)) -> f32 {
    RUN_UP
        .map(|back| {
            let behind = |up: f32| Vec3::new(at.x - way.0 * back, at.y - way.1 * back, at.z + up);
            let hit = collisions.first_hit(behind(CLIMBS), behind(-back));
            hit.map_or(0.0, |hit| (at.z - hit.point.z).max(0.0) / back)
        })
        .into_iter()
        .fold(1.0, f32::min)
}

/// The place straight down from `at`, for what does not fall by itself.
pub(crate) fn down(collisions: &dyn Collisions, at: Vec3) -> Vec3 {
    let below = Vec3 {
        z: at.z - DROPS,
        ..at
    };
    let hit = collisions.first_hit(at, below);
    hit.map_or(at, |hit| Vec3 {
        z: hit.point.z,
        ..at
    })
}

/// How high the wheels of a ride at `at` are: on the ground right under it, or else as high as the ride.
fn foot(collisions: &dyn Collisions, at: Vec3) -> f32 {
    on_ground_within(collisions, at, SCRAPE, STANDS + SCRAPE).unwrap_or(at.z)
}

/// Whether the ride falls from where it is: nothing holds it up, neither under its middle nor under a corner, but there
/// is something further down.
pub(crate) fn flies(collisions: &dyn Collisions, placed: &Placed) -> bool {
    let Placed { ride, state } = placed;
    let at = state.position;
    let under = |up: f32| Vec3 { z: at.z + up, ..at };
    let hits = |down: f32| collisions.first_hit(under(CLIMBS), under(-down)).is_some();
    !hits(STANDS + SCRAPE) && hits(DROPS) && ends(collisions, ride, at, state.heading).is_none()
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
pub(crate) fn ends(
    collisions: &dyn Collisions,
    ride: &Ride,
    middle: Vec3,
    heading: f32,
) -> Option<f32> {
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
