//! What goes along the lanes, driven by nobody. [`Following`] drives as on a road, [`Blocks`] as trains do.
//!
//! Lanes that join must join through the turns of a junction: nothing else keeps two rides apart there.

mod blocks;
mod cuts;
mod driving;
mod following;
mod grants;
mod people;
mod place;
mod rider;
mod road;
mod shared;

use worldsim_core::TICKS_PER_SECOND;

use crate::inhabitants::FIRST_CHARACTER;

pub use blocks::Blocks;
pub use cuts::{Cuts, Part};
pub use following::Following;
pub(crate) use place::makes_sense;
pub(crate) use shared::Alone;
pub use shared::{LetGo, OnLane, SharedTraffic};

/// The first ID of a ride, and the others follow. No player can have these, and JavaScript holds them exactly.
pub const FIRST_RIDE: u64 = FIRST_CHARACTER + (1 << 51);
/// The gap between two that stand, in meters.
const STANDSTILL: f32 = 2.0;
/// In seconds.
#[expect(clippy::cast_precision_loss, reason = "20 is exact")]
const TICK: f32 = 1.0 / TICKS_PER_SECOND as f32;

#[expect(
    clippy::cast_possible_truncation,
    reason = "the ticks of a second are a few"
)]
const fn seconds(count: u64) -> u32 {
    (count * TICKS_PER_SECOND) as u32
}
