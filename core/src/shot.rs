use crate::{Tick, Vec3};

/// The number of a shot of one entity. Each one is one more than the last, whatever the connection. 0 is no shot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShotNumber(pub u32);

/// What a player asks for once. The client repeats it until a state answers its number.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shot {
    pub number: ShotNumber,
    /// The tick of the picture that the player aimed at.
    pub seen: Tick,
    /// The point aimed at. A shot goes on past it, as far as it can.
    pub at: Vec3,
}

/// The shots of one packet, oldest first, at most [`Shots::MOST`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shots {
    shots: [Shot; Self::MOST],
    count: usize,
}

impl Shots {
    pub const MOST: usize = 8;
    pub const NONE: Self = Self {
        shots: [Shot {
            number: ShotNumber(0),
            seen: Tick(0),
            at: Vec3::new(0.0, 0.0, 0.0),
        }; Self::MOST],
        count: 0,
    };

    /// `None` if there are too many, or if their numbers do not go up from 1.
    pub fn new(shots: impl IntoIterator<Item = Shot>) -> Option<Self> {
        let mut all = Self::NONE;
        let mut last = ShotNumber(0);
        for shot in shots {
            if shot.number <= last {
                return None;
            }
            last = shot.number;
            *all.shots.get_mut(all.count)? = shot;
            all.count += 1;
        }
        Some(all)
    }

    pub fn as_slice(&self) -> &[Shot] {
        &self.shots[..self.count]
    }
}
