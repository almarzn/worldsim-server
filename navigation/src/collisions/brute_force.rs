//! Slow and direct, so that tests can trust it.

use rapier3d::math::Vector;
use worldsim_core::Vec3;

use super::{Ball, Collisions, Contact, Hit};
use crate::{
    Geometry, Solid,
    convert::{is_finite, vec3, vector},
};

/// [`Collisions`] that try every triangle.
pub struct BruteForceCollisions {
    geometry: Geometry,
}

impl BruteForceCollisions {
    pub fn new(geometry: Geometry) -> Self {
        Self { geometry }
    }
}

impl Collisions for BruteForceCollisions {
    fn first_hit(&self, from: Vec3, to: Vec3) -> Option<Hit> {
        let (origin, way) = (vector(from), vector(to) - vector(from));
        let length = way.length();
        if !(length > 0.0 && length.is_finite()) {
            return None;
        }
        let obstacles = self
            .geometry
            .obstacles
            .iter()
            .flat_map(|solid| solid.mesh().iter_corners());
        self.geometry
            .ground
            .iter_corners()
            .chain(obstacles)
            .filter_map(|corners| Some((crossing(corners, origin, way, OVERLAP)?, normal(corners))))
            .filter(|(share, _)| *share <= 1.0)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(share, normal)| Hit {
                point: vec3(origin + way * share),
                normal: vec3(normal * -normal.dot(way).signum()),
                distance: length * share,
            })
    }

    fn contacts(&self, ball: Ball) -> Vec<Contact> {
        if !(is_finite(ball.center) && ball.radius > 0.0 && ball.radius.is_finite()) {
            return Vec::new();
        }
        let center = vector(ball.center);
        self.geometry
            .obstacles
            .iter()
            .enumerate()
            .filter_map(|(obstacle, solid)| {
                let (point, outward) = solid
                    .mesh()
                    .iter_corners()
                    .map(|corners| (nearest_point(corners, center), normal(corners)))
                    .min_by(|a, b| a.0.distance(center).total_cmp(&b.0.distance(center)))?;
                let distance = point.distance(center);
                let (way_out, depth) = if inside(solid, center) {
                    (point - center, ball.radius + distance)
                } else {
                    (center - point, ball.radius - distance)
                };
                (depth > 0.0).then(|| Contact {
                    obstacle,
                    point: vec3(point),
                    normal: vec3(way_out.normalize_or(outward)),
                    depth,
                })
            })
            .collect()
    }

    fn part(&self, _: Vec3, _: Vec3) -> Box<dyn Collisions + '_> {
        Box::new(self)
    }
}

pub(crate) fn normal([a, b, c]: [Vector; 3]) -> Vector {
    (b - a).cross(c - a).normalize_or_zero()
}

/// Added around each triangle, in meters, so that no ray slips between two of them.
pub(crate) const OVERLAP: f32 = 1e-3;

/// How far along `way` the ray crosses the triangle, as a share of `way`.
pub(crate) fn crossing(
    corners: [Vector; 3],
    origin: Vector,
    way: Vector,
    overlap: f32,
) -> Option<f32> {
    let [a, b, c] = corners;
    let normal = normal(corners);
    let share = normal.dot(a - origin) / normal.dot(way);
    if !(share.is_finite() && share >= 0.0) {
        return None;
    }
    let point = origin + way * share;
    [(a, b), (b, c), (c, a)]
        .iter()
        .all(|(start, end)| {
            let inwards = normal.cross(end - start).normalize_or_zero();
            inwards.dot(point - start) >= -overlap
        })
        .then_some(share)
}

/// Whether a ray to the outside crosses the surface an odd number of times.
pub(crate) fn inside(solid: &Solid, point: Vector) -> bool {
    // Along no axis and no usual diagonal, so it misses the edges of ordinary shapes.
    let way = Vector::new(0.2718, 0.5873, 0.7623);
    let crossings = solid
        .mesh()
        .iter_corners()
        .filter(|&corners| crossing(corners, point, way, 0.0).is_some())
        .count();
    crossings % 2 == 1
}

pub(crate) fn nearest_point([a, b, c]: [Vector; 3], point: Vector) -> Vector {
    let on_edge = |start: Vector, end: Vector| {
        let edge = end - start;
        let share = (point - start).dot(edge) / edge.length_squared().max(f32::MIN_POSITIVE);
        start + edge * share.clamp(0.0, 1.0)
    };
    let normal = normal([a, b, c]);
    let on_plane = point - normal * normal.dot(point - a);
    let over_face = [(a, b), (b, c), (c, a)]
        .iter()
        .all(|(start, end)| normal.cross(end - start).dot(point - start) >= 0.0);
    let candidates = [on_edge(a, b), on_edge(b, c), on_edge(c, a)];
    if over_face && normal != Vector::ZERO {
        return on_plane;
    }
    candidates.into_iter().fold(candidates[0], |best, other| {
        if other.distance(point) < best.distance(point) {
            other
        } else {
            best
        }
    })
}
