//! Zones split the world between servers.
//! The rest of the server asks [`ZoneLayout`] and never learns how.

mod cells;
mod grid;
mod map;
mod single;

pub use cells::{CELL, CellMap};
pub use grid::{FixedGrid, GridError, MAX_COORDINATE, MIN_ZONE_SIDE};
pub use map::{Load, People, WorldMap};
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

/// The owners of what is `far` meters from a position in the four main directions, and `slant` meters on each axis
/// between them.
fn around(layout: &dyn ZoneLayout, position: Vec3, far: f32, slant: f32) -> [ZoneId; 8] {
    [
        (far, 0.0),
        (slant, slant),
        (0.0, far),
        (-slant, slant),
        (-far, 0.0),
        (-slant, -slant),
        (0.0, -far),
        (slant, -slant),
    ]
    .map(|(east, north)| layout.owner(Vec3::new(position.x + east, position.y + north, position.z)))
}

/// How far on each side of a line the two zones show each other their entities, in meters. Whoever crosses stays with its
/// zone for [`MARGIN`] more, and must see from there as far as a shot goes.
pub const SHOWN: f32 = 150.0;

/// From one side of a square to the other, [`SHOWN`] from its middle, with no more than a [`CELL`] between two.
const EACH_CELL: [f32; 4] = [-SHOWN, -SHOWN + CELL, SHOWN - CELL, SHOWN];
const _: () = assert!(2.0 * (SHOWN - CELL) <= CELL);

/// The zones that must hear of an entity at `position`, other than `zone` that has it, in ascending order.
pub fn shown_to(layout: &dyn ZoneLayout, zone: ZoneId, position: Vec3) -> Vec<ZoneId> {
    // Points of a square, one each 100 m: no zone is narrower than a cell, so none lies between them.
    let mut zones = Vec::with_capacity(16);
    for east in EACH_CELL {
        for north in EACH_CELL {
            let near = Vec3::new(position.x + east, position.y + north, position.z);
            zones.push(layout.owner(near));
        }
    }
    zones.retain(|&other| other != zone);
    zones.sort_unstable();
    zones.dedup();
    zones
}

/// The zone to hand an entity of `zone` to: the owner of its position, once nothing within [`MARGIN`] of it is `zone`'s,
/// looking in the eight main directions.
pub fn crosses_to(layout: &dyn ZoneLayout, zone: ZoneId, position: Vec3) -> Option<ZoneId> {
    let owner = layout.owner(position);
    if owner == zone {
        return None;
    }
    let slant = MARGIN * std::f32::consts::FRAC_1_SQRT_2;
    (!around(layout, position, MARGIN, slant).contains(&zone)).then_some(owner)
}
