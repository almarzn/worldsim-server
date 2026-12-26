//! Events, intentions and outcomes: what zone servers and slow modules say to each other.
//!
//! This is all that a slow module may depend on (rule 10): the messages, [`WorldBus`] to exchange them, and
//! [`OpenIntentions`] to end up with one outcome for each intention.

mod body;
mod bus;
mod filter;
mod message;
mod name;
mod open_intentions;
mod quantity;
pub mod schema;

pub use body::{Errand, Report, Sighting};
pub use bus::{CaughtUp, Delivery, MAX_MESSAGE, Ticket, TooLarge, WorldBus, WorldNews};
pub use filter::Filter;
pub use message::{
    CharacterId, Duty, Ending, Event, EventId, EventType, Intention, IntentionId, IntentionType,
    Invalid, Outcome, WorldMessage,
};
pub use name::{InvalidName, Name};
pub use open_intentions::OpenIntentions;
pub use quantity::{CLOCK_GAP, InvalidLifetime, Lifetime, MARGIN, NotFinite, Position, Timestamp};
