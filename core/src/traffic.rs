//! What drives the rides of a zone. A universe may bring its own.

use crate::{KindId, Lean, Record, Ride, Universe, Vec3, ZoneId};

/// The rides of one zone. The zone server gives them their IDs. The same calls give the same states (rule 23).
pub trait Traffic: Send {
    /// Every ride. One is known by its place here, which changes only when [`Traffic::let_go`] gives others away.
    fn states(&self) -> &[RideState];

    /// Moves every ride by one tick. `in_the_way` is where everything else that they must not run into stood at the end
    /// of the last one. A ride stops short of each, and never gets past one that does not give way.
    fn step(&mut self, in_the_way: &[Obstacle]);

    /// The box of the ride at a place in [`Traffic::states`], and how it moves.
    fn ride(&self, number: usize) -> &Ride;

    /// Stops a ride at once, or lets it go on. One that is held stays where it is and keeps its place on its lane: after
    /// a crash, the zone shows it elsewhere until it is back there.
    fn hold(&mut self, number: usize, held: bool);

    /// Gives away the rides that go on in another zone, with what [`Traffic::take_in`] needs there. The places are those
    /// before the call, the lowest first. Those that come after one move up.
    fn let_go(&mut self) -> Vec<LetGo> {
        Vec::new()
    }

    /// Takes in a ride that another zone gave away, after all others. False if it makes no sense here.
    fn take_in(&mut self, _universe: &dyn Universe, _saved: &Record) -> bool {
        false
    }

    /// The zones that share lanes with this one.
    fn zones(&self) -> Vec<ZoneId> {
        Vec::new()
    }

    /// The rides on the lanes that come here from `zone`, for [`Traffic::see`] there.
    fn show(&self, _zone: ZoneId) -> Vec<OnLane> {
        Vec::new()
    }

    /// What the other `zone` shows of the lanes that lead there, until the next call. Rides go there only if it is `open`,
    /// and before the first call it is not.
    fn see(&mut self, _zone: ZoneId, _open: bool, _rides: Vec<OnLane>) {}
}

/// A ride that goes on in another zone.
#[derive(Clone, Debug, PartialEq)]
pub struct LetGo {
    pub number: usize,
    pub to: ZoneId,
    pub saved: Record,
    /// Where it is: in the way of those behind it until the other zone shows it.
    pub at: OnLane,
}

/// A ride on a lane, in meters from the start of the lane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OnLane {
    pub lane: u32,
    pub rear: f32,
    pub front: f32,
    /// In meters per second.
    pub speed: f32,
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
