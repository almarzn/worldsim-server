//! What the zone owns, by the map of now and the one before it.

use worldsim_core::{TICKS_PER_SECOND, Tick, Vec3, ZoneId};
use worldsim_zones::{ZoneLayout, crosses_to, shown_to};

/// For how long after a new map the entities of a cell that the zone gave away go to their next zone: 10 s.
pub(crate) const CEDES_FOR: u64 = 10 * TICKS_PER_SECOND;
/// The most players that leave in one tick, and the most characters. A crowd on ground that the zone gave away goes in
/// small batches, so that neither zone has a long tick.
pub(crate) const MOST_LEAVING: usize = 16;

pub(crate) struct Ground {
    zone: ZoneId,
    layout: Box<dyn ZoneLayout>,
    /// The map before, until this tick.
    before: Option<(Box<dyn ZoneLayout>, Tick)>,
}

impl Ground {
    pub(crate) fn new(zone: ZoneId, layout: Box<dyn ZoneLayout>) -> Self {
        Self {
            zone,
            layout,
            before: None,
        }
    }

    pub(crate) fn redraw(&mut self, layout: Box<dyn ZoneLayout>, now: Tick) {
        let before = std::mem::replace(&mut self.layout, layout);
        self.before = Some((before, Tick(now.0 + CEDES_FOR)));
    }

    pub(crate) fn owns(&self, position: Vec3) -> bool {
        self.layout.owner(position) == self.zone
    }

    pub(crate) fn owner(&self, position: Vec3) -> ZoneId {
        self.layout.owner(position)
    }

    /// The other zones that must hear of an entity here.
    pub(crate) fn shown_to(&self, position: Vec3) -> Vec<ZoneId> {
        shown_to(self.layout.as_ref(), self.zone, position)
    }

    /// The zone to hand an entity of this zone to. One that walked over the line goes on for a while first. One whose
    /// ground has just gone to another zone goes with it: the middle of a lone cell is never far from the line.
    pub(crate) fn goes_to(&self, position: Vec3, now: Tick) -> Option<ZoneId> {
        let layout = self.layout.as_ref();
        let given_away = self.before.as_ref().is_some_and(|(before, until)| {
            now < *until && !self.owns(position) && before.owner(position) == self.zone
        });
        if given_away {
            Some(layout.owner(position))
        } else {
            crosses_to(layout, self.zone, position)
        }
    }
}
