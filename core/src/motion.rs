//! Which ride a player wants to be in, and where a driver says that its ride went. The client moves the ride at once, and the zone checks it afterwards.

use crate::{EntityId, Tick, Vec3};

/// Where a player wants to be. It holds until the next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Board {
    OnFoot,
    In(EntityId),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    /// The tick at which the zone last decided where the ride is, as the driver knows it. A motion that starts from
    /// another one is of no use.
    pub placed: Tick,
    /// The middle of the ride.
    pub position: Vec3,
    /// Meters per second.
    pub velocity: Vec3,
    /// Where its front points, in radians from east, counterclockwise.
    pub heading: f32,
}

impl Motion {
    /// `None` if a number is not finite.
    pub fn new(placed: Tick, position: Vec3, velocity: Vec3, heading: f32) -> Option<Self> {
        let numbers = [
            position.x, position.y, position.z, velocity.x, velocity.y, velocity.z, heading,
        ];
        numbers
            .iter()
            .all(|number| number.is_finite())
            .then_some(Self {
                placed,
                position,
                velocity,
                heading,
            })
    }
}
