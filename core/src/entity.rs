use crate::{Lean, Vec3};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntityId(pub u64);

/// What an entity is. The universe gives each number its meaning, and 0 is a kind that it did not name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KindId(pub u16);

/// How an entity holds itself, for as long as it does. The universe gives each number its meaning, and 0 is the usual
/// stance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StanceId(pub u16);

/// What is left of an entity, in percent. At 0, it is out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Health(u8);

impl Health {
    pub const FULL: Self = Self(100);
    pub const NONE: Self = Self(0);

    /// `None` above 100.
    pub fn new(percent: u8) -> Option<Self> {
        (percent <= Self::FULL.0).then_some(Self(percent))
    }

    pub fn percent(self) -> u8 {
        self.0
    }

    /// What is left once `harm` percent of a whole one are taken.
    #[must_use]
    pub fn less(self, harm: u8) -> Self {
        Self(self.0.saturating_sub(harm))
    }
}

impl Default for Health {
    fn default() -> Self {
        Self::FULL
    }
}

/// How an entity stands and moves at the end of a tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EntityState {
    pub id: EntityId,
    pub kind: KindId,
    pub stance: StanceId,
    pub health: Health,
    /// Where it touches the ground, or would if it was not in the air.
    pub position: Vec3,
    /// Meters per second.
    pub velocity: Vec3,
    /// Where it looks: radians from the east, counterclockwise.
    pub heading: f32,
    /// How a ride leans. 0 for the others, who stand upright.
    pub lean: Lean,
    /// The ride that it is in. It then moves as the ride does.
    pub aboard: Option<EntityId>,
}

/// Where a player wants to go, and how. The next one replaces it, so losing one does no harm.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wish {
    east: f32,
    north: f32,
    stance: StanceId,
}

impl Wish {
    pub const STAY: Self = Self {
        east: 0.0,
        north: 0.0,
        stance: StanceId(0),
    };

    /// In the usual stance. Length 0 stays and length 1 goes as fast as the entity can. A longer one counts as 1, so that nobody asks for
    /// more. `None` if a number is not finite.
    pub fn new(east: f32, north: f32) -> Option<Self> {
        if !(east.is_finite() && north.is_finite()) {
            return None;
        }
        let length = east.hypot(north);
        if length <= 1.0 {
            return Some(Self {
                east,
                north,
                ..Self::STAY
            });
        }
        // `length` overflows for the largest numbers.
        let largest = east.abs().max(north.abs());
        let (east, north) = (east / largest, north / largest);
        let length = east.hypot(north);
        Some(Self {
            east: east / length,
            north: north / length,
            ..Self::STAY
        })
    }

    /// The same way, in another stance. The universe has the last word on it.
    #[must_use]
    pub fn with_stance(self, stance: StanceId) -> Self {
        Self { stance, ..self }
    }

    pub fn stance(self) -> StanceId {
        self.stance
    }

    pub fn east(self) -> f32 {
        self.east
    }

    pub fn north(self) -> f32 {
        self.north
    }
}
