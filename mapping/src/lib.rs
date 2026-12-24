//! Loads a universe's game mapping: how long actions take and where they end.
//!
//! Only the actions part, which zone servers and clients share. The looks part belongs to clients.

mod load;

use std::{collections::BTreeMap, num::NonZeroU32, time::Duration};

pub use load::LoadError;

/// The actions part of a game mapping. It only comes from a file that passed every check.
#[derive(Clone, Debug)]
pub struct ActionSheet {
    version: NonZeroU32,
    ids: BTreeMap<String, ActionId>,
    actions: Vec<Action>,
    interactions: BTreeMap<String, Interaction>,
}

impl ActionSheet {
    /// The universe raises it with every change to the sheet. A server and a client with the same
    /// version have the same actions under the same IDs.
    pub fn version(&self) -> NonZeroU32 {
        self.version
    }

    pub fn action_id(&self, name: &str) -> Option<ActionId> {
        self.ids.get(name).copied()
    }

    /// `id` must come from this sheet.
    pub fn action(&self, id: ActionId) -> &Action {
        &self.actions[id.0]
    }

    pub fn interaction(&self, name: &str) -> Option<&Interaction> {
        self.interactions.get(name)
    }
}

/// An action of one sheet. IDs follow the order of the action names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ActionId(usize);

/// A gesture that always lasts the same time and always ends at the same place.
#[derive(Clone, Debug)]
pub struct Action {
    duration: Duration,
    ends_at: Offset,
    moments: BTreeMap<String, Duration>,
}

impl Action {
    /// Never zero.
    pub fn duration(&self) -> Duration {
        self.duration
    }

    pub fn ends_at(&self) -> Offset {
        self.ends_at
    }

    /// Time from the start of the action, never after its end.
    pub fn moment(&self, name: &str) -> Option<Duration> {
        self.moments.get(name).copied()
    }
}

/// Where an action ends, on the ground, in meters from where it started.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Offset {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Debug)]
pub struct Interaction {
    phases: Vec<Phase>,
}

impl Interaction {
    /// In the order they happen. Never empty.
    pub fn phases(&self) -> &[Phase] {
        &self.phases
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Takes as long as it takes, up to a limit.
    Movement {
        /// The place to reach, which the universe's rules know how to find.
        to: String,
        give_up_after: Duration,
    },
    Action(ActionId),
}
