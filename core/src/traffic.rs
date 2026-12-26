//! What drives the rides of a zone. A universe may bring its own.

use crate::{KindId, Lean, Ride, Vec3};

/// The rides of one zone. The zone server gives them their IDs. The same calls give the same states (rule 23).
pub trait Traffic: Send {
    /// Every ride, always as many and in the same order: a ride is known by its place here.
    fn states(&self) -> &[RideState];

    /// Moves every ride by one tick. `in_the_way` is where everything else that they must not run into stood at the end
    /// of the last one. A ride stops short of each, and never gets past one that does not give way.
    fn step(&mut self, in_the_way: &[Obstacle]);

    /// The box of the ride at a place in [`Traffic::states`], and how it moves.
    fn ride(&self, number: usize) -> &Ride;

    /// Stops a ride at once, or lets it go on. One that is held stays where it is and keeps its place on its lane: after
    /// a crash, the zone shows it elsewhere until it is back there.
    fn hold(&mut self, number: usize, held: bool);
}

/// A point that the rides brake for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Obstacle {
    pub at: Vec3,
    /// Whoever walks can step aside. A ride with no driver of the traffic cannot.
    pub gives_way: bool,
}

/// Where a ride is, and how it moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RideState {
    pub kind: KindId,
    /// Its middle, where it touches the ground when it stands on its wheels.
    pub position: Vec3,
    /// Meters per second.
    pub velocity: Vec3,
    /// Where its front points, in radians from east, counterclockwise.
    pub heading: f32,
    /// Its driver says it, and nobody checks it: nothing of the game goes by it. 0 for a ride that nobody drove: a client
    /// lays it on the ground.
    pub lean: Lean,
}
