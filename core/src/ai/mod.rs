//! The AI part of the core.

mod facts;
mod names;
mod score;
mod tree;

pub use facts::{FactId, Facts};
pub use names::{FactTable, Id, NameError, Table};
pub use score::{Consideration, Curve, Score, Utility};
pub use tree::{
    Condition, EventId, EventTable, Pick, StateDef, StateId, TaskId, TaskTable, Tree, TreeBuilder,
    TreeError, Vocabulary,
};
