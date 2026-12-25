//! The simulation of one zone: players walk, and nothing here knows about clocks or sockets. The
//! same inputs in the same order give the same states, on any number of threads. [`Server`] puts
//! the messages of the gateways around [`Simulation`], and [`Keeper`] keeps the entities in the store.

mod crew;
mod figures;
mod keeper;
mod pace;
mod places;
mod server;
mod simulation;
mod walk;
mod world;

pub use figures::{Figures, Report};
pub use keeper::{Keeper, SAVE_EVERY};
pub use pace::Pace;
pub use server::Server;
pub use simulation::{Input, Simulation, Walker};
pub use walk::{Body, walk};
pub use world::{LoadError, World, load_world, test_geometry};
