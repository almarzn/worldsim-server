//! The player network: gateways, states out, input in.
//!
//! Everything that crosses UDP, and nothing about what the world does. A player talks to a gateway with
//! [`FromClient`] and [`ToClient`], a gateway to a zone server with [`ToZone`] and [`FromZone`]. Programs send and
//! receive through [`Datagrams`], so that tests can run them on a network that goes wrong.

mod client;
mod codec;
mod datagrams;
mod memory;
mod message;
mod random;

/// The generated protobuf types.
#[expect(clippy::pedantic, reason = "generated code")]
mod proto {
    include!(concat!(env!("OUT_DIR"), "/worldsim.network.v1.rs"));
}

pub use client::{Client, Connection, Driving, Sighting, View};
pub use codec::{
    DecodeError, EncodedEntity, HELLO_SIZE, MAX_COORDINATE, MAX_ENTITY_BYTES, MAX_SPEED, MAX_TICK,
    encode_state,
};
pub use datagrams::{Datagrams, SmallBuffers, Udp, ask_for_room, send_at_once};
pub use memory::{Faults, MemoryNetwork, MemorySocket};
pub use message::{
    ConnectionId, Controlled, FromClient, FromZone, Refusal, Sequence, Session, ToClient, ToZone,
    VERSION, ZoneEntity, ZoneInput,
};

/// No datagram is longer. It fits in one packet on any network that we expect.
pub const MAX_DATAGRAM: usize = 1200;
