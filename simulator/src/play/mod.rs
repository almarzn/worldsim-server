//! One player, seen and driven from a web page: a browser cannot use UDP, so this program is the relay.

mod outline;
mod relay;
pub mod server;

pub use outline::{Outline, outline};
pub use relay::{Drive, FromPage, Link, Relay, ToPage};
