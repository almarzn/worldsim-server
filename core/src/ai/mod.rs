//! The AI part of the core.

mod facts;
mod memory;
mod names;
mod run;
mod score;
mod script;
mod traps;
mod tree;

pub use facts::{FactId, Facts};
pub use memory::{Memory, Retention, RetentionTooLong, Trace};
pub use names::{FactTable, Id, NameError, Table};
pub use run::{
    Place, Position, RestoreError, Run, Saved, SavedCondition, SavedErrand, SavedState, Status,
    Tasks,
};
pub use score::{Consideration, Curve, Score, Utility};
pub use script::Script;
pub use tree::{
    Condition, EventId, EventTable, Pick, StateDef, StateId, TaskId, TaskTable, Tree, TreeBuilder,
    TreeError, Vocabulary,
};

use crate::Tick;

/// The AI part of the core.
pub trait Ai {
    /// Advances one character to this tick, however long since the last one, with at most one change of state.
    fn step(&self, run: &mut Run, input: &Input, tasks: &mut dyn Tasks);

    fn save(&self, run: &Run) -> Saved;

    /// Refuses a record that this AI cannot resume, such as one whose active states have other
    /// tasks by now. The caller then starts from a new `Run`, which drops the old tasks.
    ///
    /// The first step of a restored run resumes its active tasks, without entering them.
    fn restore(&self, saved: &Saved) -> Result<Run, RestoreError>;
}

/// What one step is given.
pub struct Input<'a> {
    pub now: Tick,
    pub facts: &'a dyn Facts,
    pub events: &'a [EventId],
}
