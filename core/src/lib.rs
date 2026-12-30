//! The core only knows entities, zones, paths, events and intentions.

pub mod ai;
mod entity;
mod lean;
mod motion;
mod record;
mod shot;
mod space;
mod traffic;
mod universe;

pub use entity::{EntityId, EntityState, Health, KindId, StanceId, Wish};
pub use lean::Lean;
pub use motion::{Board, Motion};
pub use record::{Keep, Record, Value};
pub use shot::{Shot, ShotNumber, Shots};
pub use space::{Vec3, ZoneId};
pub use traffic::{LetGo, Obstacle, OnLane, RideState, Traffic};
pub use universe::{
    Ability, Character, Description, Driving, Errand, ErrandId, ErrandKind, Go, LookId, Order,
    Places, Ride, Sense, Sight, Signs, TopicId, Universe, Word,
};

pub const TICKS_PER_SECOND: u64 = 20;

/// The simulation's tick counter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Tick(pub u64);
