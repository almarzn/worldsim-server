//! Many players in one process, and what they see of the server.

mod figures;
mod swarm;
mod walker;

pub use figures::Figures;
pub use swarm::{Settings, Swarm};
pub use walker::Walker;
