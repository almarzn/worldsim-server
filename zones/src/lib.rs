//! Zones split the world between servers.
//! The rest of the server asks [`ZoneLayout`] and never learns how.

mod grid;
mod single;

pub use grid::{FixedGrid, GridError, MAX_COORDINATE, MIN_ZONE_SIDE};
pub use single::SingleZone;
use worldsim_core::{Vec3, ZoneId};

/// The width of the shared band on each side of a line, in meters.
pub const BAND: f32 = 300.0;

/// Says which zone owns each position. One value is one version of the map.
pub trait ZoneLayout {
    /// Every position has one owner, a non-finite one included.
    /// Refusing bad positions is the job of whoever receives them.
    fn owner(&self, position: Vec3) -> ZoneId;

    /// The other zones that own a position within [`BAND`] of one that `zone` owns,
    /// in ascending order. Empty for a zone that the layout does not have.
    fn neighbors(&self, zone: ZoneId) -> Vec<ZoneId>;
}
