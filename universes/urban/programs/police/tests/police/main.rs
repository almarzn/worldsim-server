//! The police module on a bus in memory, with a town that plays witnesses, officers and the zone server.

#![expect(
    clippy::panic,
    clippy::unwrap_used,
    reason = "a test stops at the first surprise"
)]

mod property;
mod scenarios;
mod town;
