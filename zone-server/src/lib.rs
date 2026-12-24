//! The simulation of one zone: players walk, and nothing here knows about clocks, sockets or
//! threads. The same inputs in the same order give the same states.

mod pace;
mod places;
mod simulation;
mod walk;
mod world;

pub use pace::Pace;
pub use simulation::{Input, Simulation, Walker};
pub use walk::{Body, walk};
pub use world::{LoadError, World, load_world};
