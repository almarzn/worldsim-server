//! Traffic whose rides go from one zone to another.

use std::collections::BTreeSet;

use worldsim_core::{Obstacle, Record, Ride, RideState, Traffic, Universe, Vec3, ZoneId};

/// Traffic that shares the lanes of the world with that of other zones. [`Traffic`] knows nothing of zones, so that a
/// universe can bring its own (rule 5).
pub trait SharedTraffic: Traffic {
    /// Gives away the rides that go on in another zone, with what [`SharedTraffic::take_in`] needs there. The places are those
    /// before the call, the lowest first. Those that come after one move up.
    fn let_go(&mut self) -> Vec<LetGo>;

    /// Another map of the zones counts, and `owner` says whose ground a point is by it. The zone drives nothing where it
    /// has just got to before [`SharedTraffic::settle`], and [`SharedTraffic::let_go`] gives away whoever is where it no longer drives.
    fn redraw(&mut self, owner: &dyn Fn(Vec3) -> ZoneId);

    /// The zones that can have rides where this one does not drive yet, or next to it. Empty once it drives everywhere.
    fn unsettled(&self) -> Vec<ZoneId>;

    /// Every ride that was there has come, and [`SharedTraffic::see`] has told of those next to it.
    fn settle(&mut self);

    /// Takes in a ride that another zone gave away, after all others. False if it makes no sense here.
    fn take_in(&mut self, universe: &dyn Universe, saved: &Record) -> bool;

    /// The zones that share lanes with this one.
    fn zones(&self) -> Vec<ZoneId>;

    /// The rides on the lanes that come from other zones, each with its place in [`Traffic::states`].
    fn show(&self) -> Vec<(usize, OnLane)>;

    /// The zone whose rides come up behind a ride at this place, if it is on a lane that comes from another part.
    fn behind(&self, at: &OnLane) -> Option<ZoneId>;

    /// The zone that has this place.
    fn owner(&self, at: &OnLane) -> Option<ZoneId>;

    /// The rides that this zone does not drive, on the lanes that lead away from it, until the next call. Rides leave only
    /// for a zone that is `open`, and before the first call none is.
    fn see(&mut self, open: &BTreeSet<ZoneId>, rides: Vec<OnLane>);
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

/// Rides that all stay in their zone, whatever drives them.
pub(crate) struct Alone(pub(crate) Box<dyn Traffic>);

impl Traffic for Alone {
    fn states(&self) -> &[RideState] {
        self.0.states()
    }

    fn step(&mut self, in_the_way: &[Obstacle]) {
        self.0.step(in_the_way);
    }

    fn ride(&self, number: usize) -> &Ride {
        self.0.ride(number)
    }

    fn hold(&mut self, number: usize, held: bool) {
        self.0.hold(number, held);
    }
}

impl SharedTraffic for Alone {
    fn let_go(&mut self) -> Vec<LetGo> {
        Vec::new()
    }

    fn redraw(&mut self, _: &dyn Fn(Vec3) -> ZoneId) {}

    fn unsettled(&self) -> Vec<ZoneId> {
        Vec::new()
    }

    fn settle(&mut self) {}

    fn take_in(&mut self, _: &dyn Universe, _: &Record) -> bool {
        false
    }

    fn zones(&self) -> Vec<ZoneId> {
        Vec::new()
    }

    fn show(&self) -> Vec<(usize, OnLane)> {
        Vec::new()
    }

    fn behind(&self, _: &OnLane) -> Option<ZoneId> {
        None
    }

    fn owner(&self, _: &OnLane) -> Option<ZoneId> {
        None
    }

    fn see(&mut self, _: &BTreeSet<ZoneId>, _: Vec<OnLane>) {}
}
