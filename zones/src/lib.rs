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

/// How far past the line an entity goes before it changes zone, in meters. Without it, whoever walks along a line would
/// change at every step.
pub const MARGIN: f32 = 75.0;

/// The zone to hand an entity of `zone` to: the owner of its position, once nothing within [`MARGIN`] of it is `zone`'s,
/// looking in the eight main directions.
pub fn crosses_to(layout: &dyn ZoneLayout, zone: ZoneId, position: Vec3) -> Option<ZoneId> {
    let owner = layout.owner(position);
    if owner == zone {
        return None;
    }
    let slant = MARGIN * std::f32::consts::FRAC_1_SQRT_2;
    let around = [
        (MARGIN, 0.0),
        (slant, slant),
        (0.0, MARGIN),
        (-slant, slant),
        (-MARGIN, 0.0),
        (-slant, -slant),
        (0.0, -MARGIN),
        (slant, -slant),
    ];
    let near = |(east, north)| {
        let there = Vec3::new(position.x + east, position.y + north, position.z);
        layout.owner(there) == zone
    };
    (!around.into_iter().any(near)).then_some(owner)
}
