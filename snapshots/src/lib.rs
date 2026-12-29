//! The snapshot store brings entities back when a server dies, and says which server has a zone.
//!
//! One record per entity: the zone that has it, an [`Epoch`], and its state, which the store does not read. Every
//! write compares and writes in one step, as in `proofs/handover`. [`Lease`] is `proofs/lease`.
//!
//! No call waits, so the zone server can make any of them between two ticks (rule 20).

mod drawn;
mod lease;
mod memory;
mod nats;

pub use drawn::{Drawn, MAP_COUNTS_AFTER};
pub use lease::{Lease, RENEW_EVERY, STOP_AFTER};
pub use memory::{MemorySnapshots, MemoryStore};
pub use nats::{NatsStore, NatsStoreError, NatsStoreOptions};

use std::time::Duration;

use worldsim_core::{EntityId, ZoneId};

/// How long the store keeps a lease that nobody renews.
pub const LEASE_LASTS: Duration = Duration::from_secs(5);

/// How many times an entity has changed hands. 0 is no record.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Epoch(pub u64);

impl Epoch {
    /// Of an entity that enters the world.
    pub const FIRST: Self = Self(1);

    #[must_use]
    pub fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

/// What the store holds of one entity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub zone: ZoneId,
    pub epoch: Epoch,
    pub state: Vec<u8>,
}

/// The snapshot store, as one zone server sees it.
///
/// Whoever asks about an entity waits for the answer before it asks about the same one again, but for
/// [`Question::Find`]. Every question but
/// [`Question::Hold`] gets an answer in the end, however long the store is gone.
pub trait Store {
    fn ask(&mut self, question: Question);

    /// The next answer, if one has come.
    fn answer(&mut self) -> Option<Answer>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Question {
    /// Takes the lease of a zone if nobody has it, or renews it. Asked once: the answer can be lost.
    Hold { zone: ZoneId, number: u64 },
    /// Writes the record of an entity that arrives. Refused unless the epoch is higher than the stored one.
    Take { entity: EntityId, record: Record },
    /// Writes a new state. Refused unless the record has this zone and this epoch.
    Save { entity: EntityId, record: Record },
    /// Gives the entity a new epoch, if its record has this zone, and reads it.
    Load { entity: EntityId, zone: ZoneId },
    /// Only reads which zone has an entity.
    Find { entity: EntityId },
    /// The same as [`Question::Load`] for all those of the zone.
    LoadAll { zone: ZoneId },
    /// Draws the map that comes after the one of number `after`, for all servers. Refused if that is not the last one, or
    /// if it does not count yet at `now`, a time that the clock of the store has reached.
    Draw {
        after: u64,
        map: Vec<u8>,
        now: Duration,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Held {
        number: u64,
        /// The time on the clock of the store, which all zones share, since the Unix epoch.
        at: Duration,
        /// The last map, read after the question was asked. `None` if nobody drew one yet.
        drawn: Option<Drawn>,
    },
    /// Another server has the zone.
    NotHeld { number: u64 },
    /// The answer to a [`Question::Take`].
    Taken { entity: EntityId },
    /// The other one. It says what the record has.
    Refused {
        entity: EntityId,
        zone: ZoneId,
        epoch: Epoch,
    },
    /// The answer to a [`Question::Save`]. `false` if another zone has the entity.
    Saved { entity: EntityId, done: bool },
    /// The record as it is now, with its new epoch.
    Loaded { entity: EntityId, record: Record },
    /// The record has another zone, or there is none.
    NotLoaded { entity: EntityId },
    /// `None` if the entity has no record.
    Found {
        entity: EntityId,
        zone: Option<ZoneId>,
    },
    /// Every [`Answer::Loaded`] of a [`Question::LoadAll`] has come.
    AllLoaded,
    /// The answer to a [`Question::Draw`]. The next [`Answer::Held`] says which map there is.
    Drawn { done: bool },
}

/// What a question does to the record of an entity.
enum Verdict {
    Write(Record),
    /// The record already has a higher epoch, or is not that of the zone.
    Refuse,
    /// The record is older than what the zone knows of it: a copy of the store is behind. Read it again.
    Behind,
}

fn take(stored: Option<&Record>, new: &Record) -> Verdict {
    if stored.is_none_or(|stored| new.epoch > stored.epoch) {
        Verdict::Write(new.clone())
    } else {
        Verdict::Refuse
    }
}

fn save(stored: Option<&Record>, new: &Record) -> Verdict {
    match stored {
        Some(stored) if stored.epoch > new.epoch => Verdict::Refuse,
        Some(stored) if stored.epoch == new.epoch => {
            if stored.zone == new.zone {
                Verdict::Write(new.clone())
            } else {
                Verdict::Refuse
            }
        }
        Some(_) | None => Verdict::Behind,
    }
}

fn load(stored: Option<&Record>, zone: ZoneId) -> Verdict {
    match stored {
        Some(stored) if stored.zone == zone => Verdict::Write(Record {
            epoch: stored.epoch.next(),
            ..stored.clone()
        }),
        Some(_) | None => Verdict::Refuse,
    }
}
