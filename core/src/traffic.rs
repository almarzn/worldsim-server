//! What drives the rides of a zone. A universe may bring its own.

use std::collections::BTreeSet;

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

    /// Another map of the zones counts, and `owner` says whose ground a point is by it. The zone drives nothing where it
    /// has just got to before [`Traffic::settle`], and [`Traffic::let_go`] gives away whoever is where it no longer drives.
    fn redraw(&mut self, _owner: &dyn Fn(Vec3) -> ZoneId) {}

    /// The zones that can have rides where this one does not drive yet, or next to it. Empty once it drives everywhere.
    fn unsettled(&self) -> Vec<ZoneId> {
        Vec::new()
    }

    /// Every ride that was there has come, and [`Traffic::see`] has told of those next to it.
    fn settle(&mut self) {}

    /// Takes in a ride that another zone gave away, after all others. False if it makes no sense here.
    fn take_in(&mut self, _universe: &dyn Universe, _saved: &Record) -> bool {
        false
    }

    /// The zones that share lanes with this one.
    fn zones(&self) -> Vec<ZoneId> {
        Vec::new()
    }

    /// The rides on the lanes that come from other zones, each with its place in [`Traffic::states`].
    fn show(&self) -> Vec<(usize, OnLane)> {
        Vec::new()
    }

    /// The zone whose rides come up behind a ride at this place, if it is on a lane that comes from another part.
    fn behind(&self, _at: &OnLane) -> Option<ZoneId> {
        None
    }

    /// The zone that has this place.
    fn owner(&self, _at: &OnLane) -> Option<ZoneId> {
        None
    }

    /// The rides that this zone does not drive, on the lanes that lead away from it, until the next call. Rides leave only
    /// for a zone that is `open`, and before the first call none is.
    fn see(&mut self, _open: &BTreeSet<ZoneId>, _rides: Vec<OnLane>) {}
}

/// A ride that goes on in another zone.
#[derive(Clone, Debug, PartialEq)]
pub struct LetGo {
    pub number: usize,
    pub to: ZoneId,
    pub saved: Record,
    /// Where it is: in the way of those behind it until the other zone shows it.
    pub at: OnLane,
    /// Whether it has just got to where the other zone drives, so that it is behind all others there.
    pub crosses: bool,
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
