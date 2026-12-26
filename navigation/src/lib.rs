//! Navigation and collisions: paths, rays, contacts.
//!
//! The world comes in as a [`Geometry`]: ground to walk on, and solids in the way. What they
//! stand for is up to the caller.
//!
//! Building a navigation mesh takes minutes on a city, so a [`World`] file keeps it.

mod collisions;
mod convert;
mod geometry;
mod lanes;
mod navmesh;
mod paths;
mod ways;
mod world;

pub use collisions::{Ball, BruteForceCollisions, Collisions, Contact, Hit, RapierCollisions};
pub use geometry::{BadMesh, Geometry, MAX_COORDINATE, Mesh, Solid};
pub use lanes::{BadLane, Lane, LaneId, LaneShape, Lanes};
pub use navmesh::Navmesh;
pub use paths::{Agent, BuildError, GridPaths, NoPath, Paths, REACH};
pub use ways::Way;
pub use world::{ReadError, World, WriteError};
