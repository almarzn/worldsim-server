//! What the zone server asks of whatever moves its entities.

use std::{collections::BTreeSet, sync::Arc};

use worldsim_core::{
    EntityId, EntityState, Errand, LetGo, OnLane, Record, Tick, Universe, Vec3, ZoneId,
};

use crate::{Blow, Drives, Input, Passer, Push, RideRecord, Said, Traveller, Walker};

/// A ride that a player on foot wants to get in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    Here,
    /// Another zone has it.
    Elsewhere(EntityId),
}

/// Whether a position is on the ground of a zone.
pub type Owns = Arc<dyn Fn(Vec3) -> bool + Send + Sync>;

/// The zone on whose ground a position is.
pub type Owner = Arc<dyn Fn(Vec3) -> ZoneId + Send + Sync>;

/// What a zone has of the world, from one map to the next.
pub struct Area {
    pub zone: ZoneId,
    pub owner: Owner,
    /// Where entities appear. `None` if there is no place for it, and then no character does.
    pub start: Option<Vec3>,
    /// How many characters live in it.
    pub characters: usize,
}

impl Area {
    pub(crate) fn owns(&self) -> Owns {
        let (zone, owner) = (self.zone, self.owner.clone());
        Arc::new(move |position| owner(position) == zone)
    }
}

/// The entities of a zone, one tick at a time. [`crate::Server`] tells the gateways about them, and [`crate::Link`] the
/// slow modules. The same calls give the same answers (rule 23).
pub trait Kernel {
    /// Applies `inputs` in order, then moves everyone by one tick. The new tick is `now`, or the one after the last if
    /// `now` is not later.
    ///
    /// An entity belongs to the highest connection that sent for it, until it says nothing for 10 s. An input from
    /// before the kernel loaded counts for nobody.
    fn step(&mut self, now: Tick, inputs: &[Input]);

    fn tick(&self) -> Tick;

    /// Everyone, each once.
    fn walkers(&self) -> impl ExactSizeIterator<Item = Walker> + '_;

    /// From the next tick on, the zone has this area. Whoever is elsewhere stays until another zone takes it.
    fn redraw(&mut self, area: Area);

    /// Whose characters live here, if any do.
    fn universe(&self) -> Option<&dyn Universe>;

    /// Whether it is here, and up.
    fn has_character(&self, character: EntityId) -> bool;

    /// Takes a character that is up out, to hand it to another zone. `None` if it is not here.
    fn let_go(&mut self, character: EntityId) -> Option<Passer>;

    /// Puts a character where it was, from the next tick on, on top of those that live here.
    fn take_in(&mut self, character: EntityId, passer: Passer);

    /// Whether this ride of the traffic is here.
    fn has_in_traffic(&self, ride: EntityId) -> bool;

    /// The zones that share lanes with this one.
    fn lane_zones(&self) -> Vec<ZoneId>;

    /// [`worldsim_core::Traffic::unsettled`].
    fn unsettled_lanes(&self) -> Vec<ZoneId>;

    /// [`worldsim_core::Traffic::settle`].
    fn settle_lanes(&mut self);

    /// [`worldsim_core::Traffic::show`].
    fn show_lanes(&self) -> Vec<(EntityId, OnLane)>;

    /// [`worldsim_core::Traffic::behind`].
    fn behind_on_lane(&self, at: &OnLane) -> Option<ZoneId>;

    /// [`worldsim_core::Traffic::owner`].
    fn owner_on_lane(&self, at: &OnLane) -> Option<ZoneId>;

    /// [`worldsim_core::Traffic::see`]. Those that are here do not count.
    fn see_lanes(&mut self, open: &BTreeSet<ZoneId>, rides: Vec<(EntityId, OnLane)>);

    /// Takes out the rides of the traffic that go on in another zone.
    fn leave_lanes(&mut self) -> Vec<(EntityId, LetGo)>;

    /// Puts one that left another zone on its lane, from the next tick on. One that makes no sense here does not come.
    fn take_ride_in(&mut self, ride: EntityId, saved: &Record);

    /// Sends a character on an errand. False if there is no such character, or if it refuses.
    fn ask(&mut self, character: EntityId, errand: &Errand) -> bool;

    /// What the characters said since the last call, one character after another, and in the order in which each one said
    /// it. Only the last tick is kept: the next one drops what nobody took.
    fn take_words(&mut self) -> Vec<Said>;

    /// Whether this player is in the world of this kernel now.
    fn has_player(&self, player: EntityId) -> bool;

    /// All that it knows of a player, to save it: one that comes back from its record is on foot. `None` for one that is
    /// not here.
    fn traveller(&self, player: EntityId) -> Option<Traveller>;

    /// Takes a player out, to hand it to another zone, together with the ride that it drives. `None` if it is not here.
    fn release(&mut self, player: EntityId) -> Option<(Traveller, Option<Drives>)>;

    /// Puts a player where it was, from the next tick on, at the wheel of what it drove.
    fn admit(&mut self, player: EntityId, traveller: Traveller, drives: Option<Drives>);

    /// The rides that someone has driven, here or before they came, in the order of their IDs. Only these are saved.
    fn used_rides(&self) -> Vec<EntityId>;

    /// What to save of a ride. `None` if it is not here.
    fn ride(&self, ride: EntityId) -> Option<RideRecord>;

    /// The rides that stand in their places with nobody aboard, on the ground of another zone.
    fn strays(&self) -> Vec<EntityId>;

    /// Takes such a ride out, to hand it to another zone with its place. `None` if it is no longer one.
    fn part(&mut self, ride: EntityId) -> Option<RideRecord>;

    /// Puts a ride back, with nobody aboard. It takes its place again from the one that a new server stood there. With `brings_place`,
    /// the zone before gave its place away with it. False if the universe knows no such ride.
    fn stand(&mut self, ride: EntityId, record: &RideRecord, brings_place: bool) -> bool;

    /// Takes an entity out: another zone has it. The ride of a player stays, and the driver of a ride is on
    /// foot.
    fn remove(&mut self, entity: EntityId);

    /// The ride that this player wants to get in, and is beside.
    fn wants(&self, player: EntityId) -> Option<Wanted>;

    /// Those that left in the last tick because they said nothing, each as it was. The next tick drops what nobody took.
    fn take_left(&mut self) -> Vec<(EntityId, Traveller)>;

    /// Entities that others have, as they were at `tick`. They can be seen and hit here, and nothing else.
    fn show(&mut self, tick: Tick, others: &[EntityState]);

    /// The blows of the last tick to those that are not here. The next tick drops what nobody took.
    fn take_blows(&mut self) -> Vec<Blow>;

    /// Takes health away in the next tick. A blow to one that is not here then does nothing.
    fn hurt(&mut self, blow: Blow);

    /// What crashes did to the rides of others in the last tick, and what those that came since still wait for. Each
    /// is given once, and kept until [`Self::answered`].
    fn take_pushes(&mut self) -> Vec<Push>;

    /// Pushes a ride in the next tick. False if it is not here, and then it is not dealt with.
    fn push(&mut self, push: Push) -> bool;

    /// The zone of the target has dealt with this push, or the target is gone. `now` is what the clock says.
    fn answered(&mut self, push: &Push, now: Tick);
}
