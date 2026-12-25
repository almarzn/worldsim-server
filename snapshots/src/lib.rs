//! The snapshot store brings entities back when a server dies.
//!
//! [`SnapshotStore`] keeps small records, and refuses a write that is based on an old version of one. [`Record`] says
//! what they hold, and [`Lease`] keeps two servers from running the same zone.
//!
//! No call waits, so the tick can make any of them (rule 20).

mod lease;
mod memory;
mod nats;
mod record;

use std::time::Duration;

use worldsim_core::{EntityId, ZoneId};

pub use lease::{Lease, STOP_AFTER, TAKE_AFTER};
pub use memory::{Faults, MemoryClient, MemoryStore};
pub use nats::{NatsError, NatsStore};
pub use record::{Connection, Entity, Epoch, Group, Record, Saved};

/// A question without an answer after this long gets [`Answer::Silence`].
pub const ANSWER_WITHIN: Duration = Duration::from_millis(300);

/// Entities that interact, always simulated by the same server. An entity alone is a group of one, with its own number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GroupId(pub u64);

/// The version of a record. It goes up with each write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Version(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Key {
    Lease(ZoneId),
    Group(GroupId),
    Entity(EntityId),
    /// The last connection of the player of this entity.
    Connection(EntityId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Question {
    Read(Key),
    /// Refused if the record is not at the version `over` any more. `None` is for a record that does not exist yet.
    Write {
        key: Key,
        over: Option<Version>,
        value: Vec<u8>,
    },
    /// The record of every entity.
    Entities,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Found(Option<Stored>),
    Written(Version),
    Refused,
    Entities(Vec<(EntityId, Stored)>),
    /// Nobody knows whether the store did it, or will do it later.
    Silence,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stored {
    pub version: Version,
    pub value: Vec<u8>,
}

/// Names a question, so that its answer can be told from the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Ticket(pub u64);

/// One program's access to the store. The store never forgets a write that it has accepted.
pub trait SnapshotStore {
    fn ask(&mut self, question: Question) -> Ticket;

    /// The next answer. Each question gets one, in any order.
    fn answer(&mut self) -> Option<(Ticket, Answer)>;
}
