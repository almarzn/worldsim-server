use std::{error::Error, fmt};

use crate::{Invalid, Timestamp, WorldMessage};

/// The largest message that a bus takes, in bytes. NATS stops at 1 MiB, headers included.
pub const MAX_MESSAGE: usize = 1024 * 1024 - 1024;

/// One reader and writer of the `world` branch: a slow module, or a zone server.
///
/// No call waits (rule 9). A message is never lost, but it can come twice, late, or after a newer one (rule 11).
pub trait WorldBus {
    /// Sends the message again and again until the bus has stored it. [`WorldNews::Stored`] then gives the ticket back.
    ///
    /// The bus soon forgets which messages it has. A copy published minutes later reaches the readers a second time.
    fn publish(&mut self, message: &WorldMessage) -> Result<Ticket, TooLarge>;

    /// What happened since the last call, one thing at a time.
    fn receive(&mut self) -> Option<WorldNews>;

    /// The message comes again until this call. Record its effects first.
    ///
    /// The bus holds back the next messages when too many wait for this call.
    fn acknowledge(&mut self, delivery: Delivery);

    /// Asks for [`WorldNews::CaughtUp`] once this reader has acknowledged everything the bus holds for it now.
    ///
    /// A program can ask on each turn. While one question waits, the bus only keeps the newest of the next ones.
    fn catch_up(&mut self, now: Timestamp);
}

#[derive(Clone, Debug, PartialEq)]
pub enum WorldNews {
    Message {
        delivery: Delivery,
        message: WorldMessage,
    },
    Stored(Ticket),
    CaughtUp(CaughtUp),
    /// A message that breaks the format. It does not come again.
    Refused {
        subject: String,
        reason: Invalid,
    },
}

/// Names one sending, for the bus that returned it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Ticket(pub u64);

/// Names one arrival of a message, for the bus that gave it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Delivery(pub u64);

/// This reader has dealt with everything that the bus held at `asked_at`. Only a [`WorldBus`] makes one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaughtUp {
    pub asked_at: Timestamp,
}

/// The size of a message above [`MAX_MESSAGE`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooLarge(pub usize);

impl fmt::Display for TooLarge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "a message of {} bytes does not fit in {MAX_MESSAGE}",
            self.0
        )
    }
}

impl Error for TooLarge {}
