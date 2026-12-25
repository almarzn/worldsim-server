//! Health, and what takes it away.

use worldsim_core::{EntityId, Health, Tick, Vec3};

/// Harm to be done to one entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blow {
    /// Who does it. It need not be an entity of this zone.
    pub by: EntityId,
    pub target: EntityId,
    /// In percent of a whole health.
    pub harm: u8,
}

/// A blow that counted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Harm {
    pub by: EntityId,
    pub target: EntityId,
    pub harm: u8,
    /// Whether the target is out since.
    pub out: bool,
    /// Where the target stands.
    pub position: Vec3,
}

/// Whether an entity can still act.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Life {
    Up(Health),
    Out { since: Tick },
}

impl Life {
    pub(crate) const FULL: Self = Self::Up(Health::FULL);

    pub(crate) fn health(self) -> Health {
        match self {
            Self::Up(health) => health,
            Self::Out { .. } => Health::NONE,
        }
    }

    pub(crate) fn is_up(self) -> bool {
        matches!(self, Self::Up(_))
    }

    /// Lowers the health. `false` if it was out already. One left with no health is only out after
    /// [`Life::fall`], so that the other blows of the same instant still count.
    pub(crate) fn hurt(&mut self, harm: u8) -> bool {
        match self {
            Self::Up(health) => {
                *health = health.less(harm);
                true
            }
            Self::Out { .. } => false,
        }
    }

    /// Goes out if no health is left. `true` the one time that it does.
    pub(crate) fn fall(&mut self, now: Tick) -> bool {
        let falls = *self == Self::Up(Health::NONE);
        if falls {
            *self = Self::Out { since: now };
        }
        falls
    }
}
