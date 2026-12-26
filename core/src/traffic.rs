//! What drives the rides of a zone. A universe may bring its own.

use crate::{KindId, Vec3};

/// The rides of one zone. The zone server gives them their IDs. The same calls give the same states (rule 23).
pub trait Traffic: Send {
    /// Every ride, always as many and in the same order: a ride is known by its place here.
    fn states(&self) -> &[RideState];

    /// Moves every ride by one tick. `on_foot` is where everyone else stood at the end of the last one.
    fn step(&mut self, on_foot: &[Vec3]);
}

/// Where a ride is, and how it moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RideState {
    pub kind: KindId,
    /// Its middle.
    pub position: Vec3,
    /// Meters per second.
    pub velocity: Vec3,
    /// Where its front points, in radians from east, counterclockwise.
    pub heading: f32,
}
