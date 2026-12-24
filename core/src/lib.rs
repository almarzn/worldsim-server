//! The core only knows entities, zones, paths, events and intentions.

pub mod ai;

/// The simulation's tick counter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Tick(pub u64);
