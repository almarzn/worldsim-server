//! Loads a universe's game mapping: how long actions take and where they end.
//!
//! Only the actions part, which zone servers and clients share. The looks part belongs to clients.
//! Every length of time is a number of simulation ticks.

mod load;

use std::{collections::BTreeMap, num::NonZeroU32};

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
    duration: NonZeroU32,
    ends_at: Offset,
    moments: BTreeMap<String, u32>,
}

impl Action {
    /// In ticks.
    pub fn duration(&self) -> NonZeroU32 {
        self.duration
    }

    pub fn ends_at(&self) -> Offset {
        self.ends_at
    }

    /// Ticks from the start of the action, never after its end.
    pub fn moment(&self, name: &str) -> Option<u32> {
        self.moments.get(name).copied()
    }
}

/// Where an action ends, on the ground, in meters from where it started.
///
/// The axes turn with what the action is done to, such as a door.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Offset {
    /// Away from it.
    pub x: f32,
    /// To the left, with one's back to it.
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
        /// In ticks.
        give_up_after: NonZeroU32,
    },
    Action(ActionId),
}
