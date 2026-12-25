//! What a user of the AI observes: tasks entered and left, states active, errors returned.
#![expect(
    clippy::unwrap_used,
    reason = "clippy only allows it inside a test, and these helpers serve tests"
)]

mod ai_contract;
mod choices;
mod common;
mod determinism;
mod exhaustive;
mod memory;
mod oracle;
mod progress;
mod random_trees;
mod reaction;
mod restore;
mod scores;
mod settles;
mod step;
mod traps;
mod tree;
