//! What an inhabitant has lived through, to go on elsewhere.

use worldsim_core::ai::{Ai, Saved, Trace};
use worldsim_core::{EntityId, Record, Tick, kept};

use crate::mind::{Blade, Inhabitant};

kept!(Blade {
    1: distance,
    2: place
});

impl Inhabitant {
    pub(crate) fn remember(&self, now: Tick) -> Record {
        Record::default()
            .with(1, &self.blades.traces(now))
            .with(2, &self.world.tree.save(&self.run))
    }

    /// `None` for a record that makes no sense.
    pub(crate) fn recall(mut self, saved: &Record) -> Option<Self> {
        for blade in saved.get::<Vec<Trace<EntityId, Blade>>>(1)? {
            self.blades.learn(blade);
        }
        let run: Saved = saved.get(2)?;
        // An AI that has changed starts from the top, with what it remembers.
        self.run = self.world.tree.restore(&run).unwrap_or_default();
        Some(self)
    }
}
