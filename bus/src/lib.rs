//! The bus carries events, intentions and the traffic between zones.
//!
//! | Branch | Trait | Guarantee |
//! | --- | --- | --- |
//! | `world` | [`WorldBus`] | Kept: sent until the bus has it, given to each reader until it acknowledges |
//! | `edge` | [`ZoneBus`] | [`MustArrive`]: sent until the other zone acknowledges. [`Passing`]: may be lost |
//! | `control` | [`ZoneBus`] | [`Passing`]: may be lost |
//!
//! No call waits, so the tick can make any of them (rule 9). What must not be lost can come twice, late, or after a
//! newer message (rule 11).

mod memory;
mod nats;
mod zone;

pub use memory::{Faults, MemoryNetwork, MemoryWorldBus, MemoryZoneBus};
pub use nats::{Nats, NatsError, NatsOptions, NatsWorldBus, NatsZoneBus};
pub use worldsim_world_messages::WorldBus;
pub use zone::{Edge, MustArrive, Passing, Place, ZoneBus, ZoneNews};

use std::time::Duration;

use worldsim_world_messages::{MAX_MESSAGE, Name, Timestamp, TooLarge};

/// How long the bus recognizes a message that it has stored. A copy that comes later is stored again.
const KNOWS_COPIES_FOR: Duration = Duration::from_mins(2);

/// Where a reader of the `world` branch starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reader {
    /// Where the last reader of this name stopped, or at the oldest message kept. For a module. One at a time.
    Resume(Name),
    /// At the first message stored since then, whoever read it before. For a zone server, which has to read the recent
    /// intentions again after a crash (`proofs/intention`).
    Since(Timestamp),
}

impl Reader {
    /// How many messages can wait for an acknowledgment before the bus holds back the next ones.
    fn most_unanswered(&self) -> usize {
        match self {
            // A module takes a few milliseconds for each: one database transaction.
            Self::Resume(_) => 100,
            // A new zone server has 10 minutes of intentions to read, and takes what came once per tick.
            Self::Since(_) => 1000,
        }
    }
}

fn check_size(payload: &[u8]) -> Result<(), TooLarge> {
    if payload.len() > MAX_MESSAGE {
        return Err(TooLarge(payload.len()));
    }
    Ok(())
}
