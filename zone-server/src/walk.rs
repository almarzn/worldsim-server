//! How a walker moves: a position is only taken once it is known to be clear, so a walker never
//! ends inside an obstacle or off the ground.

use worldsim_core::Vec3;
use worldsim_navigation::{Ball, Collisions, Contact};

/// The highest step a walker climbs or drops, in meters.
const STEP: f32 = 0.4;
/// The overlap that still counts as touching, in meters.
const TOUCH: f32 = 1e-3;
/// How far from a surface a walker is pushed, in meters. More than `TOUCH`, so it stays clear.
const GAP: f32 = 2e-3;
/// The most moves in one call. Past it, a walker goes less far than asked.
const MOST_MOVES: u16 = 200;
/// The lowest share of a normal that points up for ground to be walked on: 45 degrees.
const FLATTEST: f32 = 0.7;

/// The size and the speed of a walker: an upright cylinder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    radius: f32,
    height: f32,
    top_speed: f32,
}

impl Body {
    /// Meters and meters per second. `None` unless the radius is 0.1 to 10, the height at least
    /// twice the radius and at most 20, and the speed 0 to 100.
    pub fn new(radius: f32, height: f32, top_speed: f32) -> Option<Self> {
        let fits = (0.1..=10.0).contains(&radius)
            && (2.0 * radius..=20.0).contains(&height)
            && (0.0..=100.0).contains(&top_speed);
        fits.then_some(Self {
            radius,
            height,
            top_speed,
        })
    }

    pub fn radius(self) -> f32 {
        self.radius
    }

    pub fn height(self) -> f32 {
        self.height
    }

    pub fn top_speed(self) -> f32 {
        self.top_speed
    }

    /// The center of a ball around the whole body, and its radius.
    fn around(self, feet: Vec3, reach: f32) -> Ball {
        let half = self.height / 2.0;
        Ball {
            center: raise(feet, half),
            radius: half.hypot(self.radius) + reach,
        }
    }

    /// Whether the body stands there without overlapping an obstacle, over ground.
    pub(crate) fn fits(self, world: &dyn Collisions, feet: Vec3) -> Option<Vec3> {
        let feet = on_ground(world, feet)?;
        let clear = world.contacts(self.around(feet, 0.0)).is_empty()
            || self.deepest(world, feet).is_none();
        clear.then_some(feet)
    }

    /// The overlap that is the worst, if any is more than a touch.
    fn deepest(self, world: &dyn Collisions, feet: Vec3) -> Option<Contact> {
        // Balls of the body's radius from the feet to the head, at most a radius apart.
        let span = self.height - 2.0 * self.radius;
        let mut deepest: Option<Contact> = None;
        let mut above = 0.0;
        loop {
            let ball = Ball {
                center: raise(feet, self.radius + above),
                radius: self.radius,
            };
            for contact in world.contacts(ball) {
                if contact.depth > TOUCH && deepest.is_none_or(|worst| contact.depth > worst.depth)
                {
                    deepest = Some(contact);
                }
            }
            if above >= span {
                return deepest;
            }
            above = (above + self.radius).min(span);
        }
    }
}

fn raise(point: Vec3, by: f32) -> Vec3 {
    Vec3::new(point.x, point.y, point.z + by)
}

fn on_ground(world: &dyn Collisions, feet: Vec3) -> Option<Vec3> {
    // A ray can slip between two triangles that share an edge. A second one next to it does not.
    [(0.0, 0.0), (1.3e-3, 0.7e-3)]
        .iter()
        .find_map(|&(east, north)| {
            let point = Vec3::new(feet.x + east, feet.y + north, feet.z);
            let hit = world.first_hit(raise(point, STEP), raise(point, -STEP))?;
            (hit.normal.z.abs() >= FLATTEST).then(|| Vec3::new(feet.x, feet.y, hit.point.z))
        })
}

/// Where a walker at `from` gets to when it wants to move by `east` and `north` meters.
///
/// It slides along what is in the way. `from` must be a place where the body fits.
pub fn walk(world: &dyn Collisions, body: Body, from: Vec3, east: f32, north: f32) -> Vec3 {
    let length = east.hypot(north);
    if !(length > 0.0 && length.is_finite()) {
        return from;
    }
    // Half a radius at a time: a walker cannot jump over a wall, or over a hole that wide.
    let stride = body.radius / 2.0;
    let mut moves = 0;
    while moves < MOST_MOVES && f32::from(moves) * stride < length {
        moves += 1;
    }
    let share = (stride / length).min(1.0 / f32::from(moves));
    let (east, north) = (east * share, north * share);
    // Most walkers have nothing near them: one question then covers the whole way.
    let open = world
        .contacts(body.around(from, length.min(f32::from(moves) * stride) + GAP))
        .is_empty();
    let mut at = from;
    for _ in 0..moves {
        let next = advance(world, body, at, (east, north), open);
        if next == at {
            break;
        }
        at = next;
    }
    at
}

/// One short move, or as much of it as there is room for.
fn advance(
    world: &dyn Collisions,
    body: Body,
    at: Vec3,
    (east, north): (f32, f32),
    open: bool,
) -> Vec3 {
    if let Some(reached) = settle(world, body, at, (east, north), open) {
        return reached;
    }
    // The ground stops it, or two walls at once. Try along each axis of what is left, then less far.
    let turned = [(east, 0.0), (0.0, north), (east / 4.0, north / 4.0)];
    let mut slides: Vec<(f32, f32)> = turned
        .into_iter()
        .filter(|&(e, n)| e != 0.0 || n != 0.0)
        .collect();
    // The longest first.
    slides.sort_by(|a, b| b.0.hypot(b.1).total_cmp(&a.0.hypot(a.1)));
    slides
        .into_iter()
        .find_map(|slide| settle(world, body, at, slide, open))
        .unwrap_or(at)
}

/// Where the move ends once the walker is pushed out of what it ran into, if that place is clear.
fn settle(
    world: &dyn Collisions,
    body: Body,
    from: Vec3,
    (east, north): (f32, f32),
    open: bool,
) -> Option<Vec3> {
    let mut to = Vec3::new(from.x + east, from.y + north, from.z);
    if !open {
        for _ in 0..4 {
            let Some(contact) = body.deepest(world, to) else {
                break;
            };
            let flat = contact.normal.x.hypot(contact.normal.y);
            if flat < 0.1 {
                return None;
            }
            let push = (contact.depth + GAP) / flat / flat;
            to.x += contact.normal.x * push;
            to.y += contact.normal.y * push;
        }
        // Never thrown further than it walks, nor backwards.
        let (moved_east, moved_north) = (to.x - from.x, to.y - from.y);
        let asked = east.hypot(north);
        let forward = (moved_east * east + moved_north * north) / asked;
        if moved_east.hypot(moved_north) > asked + GAP || forward < -GAP {
            return None;
        }
        if body.deepest(world, to).is_some() {
            return None;
        }
    }
    let to = on_ground(world, to)?;
    // The center never goes through a surface, however thin.
    let half = body.height / 2.0;
    if !open
        && world
            .first_hit(raise(from, half), raise(to, half))
            .is_some()
    {
        return None;
    }
    Some(to)
}
