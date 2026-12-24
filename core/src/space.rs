/// A point or a displacement in the world, in meters.
///
/// `x` goes east, `y` goes north, `z` goes up. The map sets the origin.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }
}

/// One part of the world, simulated by one server at a time.
///
/// It never appears in a gameplay event (rule 6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ZoneId(pub u32);
