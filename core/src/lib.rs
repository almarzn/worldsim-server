//! The core only knows entities, zones, paths, events and intentions.

pub mod ai;
mod entity;
mod space;

pub use entity::{EntityId, EntityState, Wish};
pub use space::{Vec3, ZoneId};

pub const TICKS_PER_SECOND: u64 = 20;

/// The simulation's tick counter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Tick(pub u64);
