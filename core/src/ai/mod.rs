//! The AI part of the core.

mod facts;
mod names;
mod score;

pub use facts::{FactId, Facts};
pub use names::{FactTable, Id, NameError, Table};
pub use score::{Consideration, Curve, Score, Utility};
