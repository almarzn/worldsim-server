//! What a user of the AI observes: tasks entered and left, states active, errors returned.
#![expect(
    clippy::unwrap_used,
    reason = "clippy only allows it inside a test, and these helpers serve tests"
)]

mod ai_contract;
mod common;
mod determinism;
mod exhaustive;
mod memory;
mod restore;
mod scores;
mod step;
mod tree;
