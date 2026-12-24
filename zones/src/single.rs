use worldsim_core::{Vec3, ZoneId};

use crate::ZoneLayout;

/// One zone that owns the whole world.
#[derive(Clone, Copy, Debug, Default)]
pub struct SingleZone;

impl ZoneLayout for SingleZone {
    fn owner(&self, _position: Vec3) -> ZoneId {
        ZoneId(0)
    }

    fn neighbors(&self, _zone: ZoneId) -> Vec<ZoneId> {
        Vec::new()
    }
}
