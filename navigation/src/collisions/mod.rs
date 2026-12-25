mod brute_force;
mod rapier;

use worldsim_core::Vec3;

pub use brute_force::BruteForceCollisions;
pub(crate) use brute_force::{OVERLAP, crossing, inside, nearest_point, normal};
pub use rapier::RapierCollisions;
pub(crate) use rapier::holds;

/// Where a ray stops.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub point: Vec3,
    /// Of length 1, on the side that the ray comes from.
    pub normal: Vec3,
    /// From the start of the ray, in meters.
    pub distance: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ball {
    pub center: Vec3,
    /// Meters.
    pub radius: f32,
}

/// Where a body and an obstacle overlap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    /// Its place in [`Geometry::obstacles`](crate::Geometry::obstacles).
    pub obstacle: usize,
    /// The point of its surface nearest to the center of the body.
    pub point: Vec3,
    /// Of length 1, the way out of the obstacle.
    pub normal: Vec3,
    /// How far to move along `normal` to end the overlap, in meters.
    pub depth: f32,
}

/// Says what a ray or a body runs into, in the part of the world that does not move.
pub trait Collisions: Send + Sync {
    /// The first ground or obstacle on the way from `from` to `to`, `to` included.
    ///
    /// Both sides of a surface stop a ray. A ray without a finite length above zero hits nothing.
    fn first_hit(&self, from: Vec3, to: Vec3) -> Option<Hit>;

    /// The obstacles that `ball` overlaps, one contact each, in the order of the geometry.
    ///
    /// The ground is not one of them. A ball that is not finite touches nothing.
    fn contacts(&self, ball: Ball) -> Vec<Contact>;

    /// The part of the world in the box between two corners, to ask many questions about one place.
    ///
    /// It answers as the whole does about the rays and the balls that stay inside the box. What it
    /// says about the others is of no use.
    fn part(&self, low: Vec3, high: Vec3) -> Box<dyn Collisions + '_>;
}

impl<T: Collisions + ?Sized> Collisions for &T {
    fn first_hit(&self, from: Vec3, to: Vec3) -> Option<Hit> {
        (**self).first_hit(from, to)
    }

    fn contacts(&self, ball: Ball) -> Vec<Contact> {
        (**self).contacts(ball)
    }

    fn part(&self, low: Vec3, high: Vec3) -> Box<dyn Collisions + '_> {
        (**self).part(low, high)
    }
}
