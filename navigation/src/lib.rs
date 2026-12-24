//! Navigation and collisions: paths, rays, contacts.
//!
//! The world comes in as a [`Geometry`]: ground to walk on, and solids in the way. What they
//! stand for is up to the caller.

mod collisions;
mod convert;
mod geometry;
mod navmesh;
mod paths;

pub use collisions::{Ball, BruteForceCollisions, Collisions, Contact, Hit, RapierCollisions};
pub use geometry::{BadMesh, Geometry, MAX_COORDINATE, Mesh, Solid};
pub use navmesh::Navmesh;
pub use paths::{Agent, BuildError, GridPaths, NoPath, Paths, REACH};
