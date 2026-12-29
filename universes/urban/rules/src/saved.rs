//! What a character has lived through, to go on elsewhere.

use std::collections::BTreeMap;

use worldsim_core::ai::{Ai, Run, Saved, Trace, Tree};
use worldsim_core::{LookId, Record, Tick, Vec3, kept, kept_as_inside};

use crate::mind::{Dice, Seen, Townsperson};
use crate::officer::{Glimpsed, Officer, Search};
use crate::{Someone, Threat};

// The fields of a character's record. It has one of them, for what the character is.
pub(crate) const TOWNSPERSON: u32 = 1;
pub(crate) const OFFICER: u32 = 2;

kept_as_inside!(Someone, Dice);
kept!(Threat {
    1: danger,
    2: distance,
    3: place
});
kept!(Seen {
    1: sight,
    2: reported
});
kept!(Glimpsed {
    1: armed,
    2: distance,
    3: sight
});
kept!(Search {
    1: errand,
    2: dice,
    3: goal,
    4: counted,
    5: spent
});

/// An AI that has changed starts from the top, with what the character remembers.
fn run_of(tree: &Tree, saved: &Saved) -> Run {
    tree.restore(saved).unwrap_or_default()
}

impl Townsperson {
    pub(crate) fn remember(&self, now: Tick) -> Record {
        let lived = Record::default()
            .with(1, &self.person.memory.traces(now))
            .with(2, &self.person.rumors.traces(now))
            .with(3, &self.screams.as_slice().to_vec())
            .with(4, &self.witness.seen)
            .with(5, &self.witness.last_weapon)
            .with(6, &self.witness.calling_since)
            .with(7, &self.confronting)
            .with(8, &self.world.tree.save(&self.run));
        Record::default().with(TOWNSPERSON, &lived)
    }

    /// `None` for a record that makes no sense.
    pub(crate) fn recall(mut self, lived: &Record) -> Option<Self> {
        for (memory, field) in [(&mut self.person.memory, 1), (&mut self.person.rumors, 2)] {
            for threat in lived.get::<Vec<Trace<Someone, Threat>>>(field)? {
                memory.learn(threat);
            }
        }
        self.screams = lived.get::<Vec<Vec3>>(3)?.into_iter().collect();
        self.witness.seen = lived.get::<BTreeMap<Someone, Seen>>(4)?;
        self.witness.last_weapon = lived.get(5)?;
        self.witness.calling_since = lived.get(6)?;
        self.confronting = lived.get(7)?;
        self.run = run_of(&self.world.tree, &lived.get(8)?);
        Some(self)
    }
}

impl Officer {
    pub(crate) fn remember(&self, now: Tick) -> Record {
        let lived = Record::default()
            .with(1, &self.memory.traces(now))
            .with(2, &self.chasing)
            .with(3, &self.held_since)
            .with(4, &self.caught)
            .with(5, &self.hurt_by)
            .with(6, &self.search)
            .with(7, &self.asked)
            .with(8, &self.thought)
            .with(9, &self.patrol_news)
            .with(10, &self.suspect_news)
            .with(11, &self.force.tree.save(&self.run));
        Record::default().with(OFFICER, &lived)
    }

    /// `None` for a record that makes no sense.
    pub(crate) fn recall(mut self, lived: &Record) -> Option<Self> {
        for glimpse in lived.get::<Vec<Trace<LookId, Glimpsed>>>(1)? {
            self.memory.learn(glimpse);
        }
        self.chasing = lived.get(2)?;
        self.held_since = lived.get(3)?;
        self.caught = lived.get(4)?;
        self.hurt_by = lived.get(5)?;
        self.search = lived.get(6)?;
        self.asked = lived.get(7)?;
        self.thought = lived.get(8)?;
        self.patrol_news = lived.get(9)?;
        self.suspect_news = lived.get(10)?;
        self.run = run_of(&self.force.tree, &lived.get(11)?);
        Some(self)
    }
}
