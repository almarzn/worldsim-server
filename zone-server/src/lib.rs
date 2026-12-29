//! The simulation of one zone: players and characters walk, and nothing here knows about clocks or
//! sockets. The same inputs in the same order give the same states, on any number of threads.
//! [`Server`] puts the messages of the gateways around a [`Kernel`], which is [`Simulation`] in the program.

mod border;
mod contacts;
mod crash;
mod crew;
mod errands;
mod figures;
mod harm;
mod hits;
mod inhabitants;
mod judge;
mod keeper;
mod kernel;
mod link;
mod notice;
mod open_ground;
mod others;
mod pace;
mod passer;
mod passers;
mod places;
mod player;
mod random;
mod rides;
mod room;
mod server;
mod shots;
mod simulation;
mod slides;
mod steer;
mod traffic;
mod traveller;
mod walk;
mod world;

pub use border::Border;
pub use contacts::Push;
pub use crash::{Boxes, Crashes, Ghosts, Placed};
pub use errands::Errands;
pub use figures::{Figures, Report};
pub use harm::{Blow, Harm};
pub use hits::Taken;
pub use inhabitants::{FIRST_CHARACTER, SEARCHES_PER_TICK, Said};
pub use judge::{Judge, Leap, Limits, Speeds};
pub use kernel::{Kernel, Wanted};
pub use link::{Link, asked_since};
pub use open_ground::OpenGround;
pub use pace::Pace;
pub use passer::Passer;
pub use rides::{Drives, FIRST_PARKED, RideRecord};
pub use server::Server;
pub use simulation::{Controlled, Input, Simulation, Walker};
pub use traffic::{Blocks, Cuts, FIRST_RIDE, Following, Part};
pub use traveller::Traveller;
pub use walk::{Body, walk};
pub use world::{LoadError, World, load_world, test_geometry};
