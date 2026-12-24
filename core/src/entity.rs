use crate::Vec3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntityId(pub u64);

/// How an entity stands and moves at the end of a tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EntityState {
    pub id: EntityId,
    /// Where it touches the ground.
    pub position: Vec3,
    /// Meters per second.
    pub velocity: Vec3,
    /// Where it looks: radians from the east, counterclockwise.
    pub heading: f32,
}

/// Where a player wants to go. The next one replaces it, so losing one does no harm.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wish {
    east: f32,
    north: f32,
}

impl Wish {
    pub const STAY: Self = Self {
        east: 0.0,
        north: 0.0,
    };

    /// Length 0 stays and length 1 goes as fast as the entity can. A longer one counts as 1, so that nobody asks for
    /// more. `None` if a number is not finite.
    pub fn new(east: f32, north: f32) -> Option<Self> {
        if !(east.is_finite() && north.is_finite()) {
            return None;
        }
        let length = east.hypot(north);
        if length <= 1.0 {
            return Some(Self { east, north });
        }
        // `length` overflows for the largest numbers.
        let largest = east.abs().max(north.abs());
        let (east, north) = (east / largest, north / largest);
        let length = east.hypot(north);
        Some(Self {
            east: east / length,
            north: north / length,
        })
    }

    pub fn east(self) -> f32 {
        self.east
    }

    pub fn north(self) -> f32 {
        self.north
    }
}
