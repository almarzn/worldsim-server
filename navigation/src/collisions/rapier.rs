use std::collections::{BTreeMap, BTreeSet};

use rapier3d::{
    geometry::{PointQuery, Ray, RayCast, TriMesh, Triangle},
    math::Vector,
    parry::bounding_volume::Aabb,
};
use worldsim_core::Vec3;

use super::{Ball, Collisions, Contact, Hit};
use crate::{
    Geometry, Solid,
    convert::{is_finite, vec3, vector},
};

/// [`Collisions`] on the shapes and the tree of Rapier.
pub struct RapierCollisions {
    /// The triangles of the ground, then those of each obstacle.
    world: Option<TriMesh>,
    /// The first triangle of each obstacle in `world`, then the number of triangles.
    first_triangles: Vec<u32>,
}

impl RapierCollisions {
    pub fn new(geometry: &Geometry) -> Self {
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        let mut first_triangles = Vec::with_capacity(geometry.obstacles.len() + 1);
        let meshes =
            std::iter::once(&geometry.ground).chain(geometry.obstacles.iter().map(Solid::mesh));
        for mesh in meshes {
            let first_vertex = index(vertices.len());
            vertices.extend(mesh.vertices().iter().copied().map(vector));
            triangles.extend(
                mesh.triangles()
                    .iter()
                    .map(|triangle| triangle.map(|vertex| first_vertex + vertex)),
            );
            first_triangles.push(index(triangles.len()));
        }
        Self {
            // It only refuses a mesh without triangles.
            world: TriMesh::new(vertices, triangles).ok(),
            first_triangles,
        }
    }

    /// Bytes on the heap.
    pub fn memory(&self) -> usize {
        self.world.as_ref().map_or(0, TriMesh::heap_memory_size)
            + self.first_triangles.capacity() * size_of::<u32>()
    }

    fn owner(&self, triangle: u32) -> Option<usize> {
        self.first_triangles
            .partition_point(|&first| first <= triangle)
            .checked_sub(1)
    }

    fn triangles_of(&self, obstacle: usize) -> std::ops::Range<u32> {
        self.first_triangles[obstacle]..self.first_triangles[obstacle + 1]
    }
}

impl Collisions for RapierCollisions {
    fn first_hit(&self, from: Vec3, to: Vec3) -> Option<Hit> {
        let (origin, way) = (vector(from), vector(to) - vector(from));
        let length = way.length();
        if !(length > 0.0 && length.is_finite()) {
            return None;
        }
        let hit = self.world.as_ref()?.cast_local_ray_and_get_normal(
            &Ray::new(origin, way),
            1.0,
            false,
        )?;
        Some(Hit {
            point: vec3(origin + way * hit.time_of_impact),
            normal: vec3(hit.normal),
            distance: length * hit.time_of_impact,
        })
    }

    fn contacts(&self, ball: Ball) -> Vec<Contact> {
        let Some(world) = &self.world else {
            return Vec::new();
        };
        if !(is_finite(ball.center) && ball.radius > 0.0 && ball.radius.is_finite()) {
            return Vec::new();
        }
        let center = vector(ball.center);

        let mut nearest: BTreeMap<usize, Nearest> = BTreeMap::new();
        let mut consider = |obstacle, triangle| {
            let candidate = Nearest::on(&world.triangle(triangle), center);
            let best = nearest.entry(obstacle).or_insert(candidate);
            if candidate.distance < best.distance {
                *best = candidate;
            }
        };
        let around = Aabb::from_half_extents(center, Vector::splat(ball.radius));
        for triangle in world.bvh().intersect_aabb(&around) {
            if let Some(obstacle) = self.owner(triangle) {
                consider(obstacle, triangle);
            }
        }

        // A solid that holds the center has a triangle right above it.
        let above = Aabb::new(
            center,
            center.with_z(world.local_aabb().maxs.z.max(center.z)),
        );
        let holding: BTreeSet<usize> = world
            .bvh()
            .intersect_aabb(&above)
            .filter_map(|triangle| self.owner(triangle))
            .filter(|&obstacle| {
                let triangles = self.triangles_of(obstacle);
                holds(triangles.map(|t| corners(&world.triangle(t))), center)
            })
            .collect();
        for &obstacle in &holding {
            for triangle in self.triangles_of(obstacle) {
                consider(obstacle, triangle);
            }
        }

        nearest
            .into_iter()
            .filter_map(|(obstacle, nearest)| {
                nearest.contact(obstacle, ball, holding.contains(&obstacle))
            })
            .collect()
    }
}

/// The point of a surface nearest to the center of a ball.
#[derive(Clone, Copy)]
struct Nearest {
    point: Vector,
    distance: f32,
    /// The normal of the surface there.
    outward: Vector,
}

impl Nearest {
    fn on(triangle: &Triangle, center: Vector) -> Self {
        let point = triangle.project_local_point(center, false).point;
        Self {
            point,
            distance: point.distance(center),
            outward: (triangle.b - triangle.a)
                .cross(triangle.c - triangle.a)
                .normalize_or_zero(),
        }
    }

    fn contact(self, obstacle: usize, ball: Ball, inside: bool) -> Option<Contact> {
        if !inside && self.distance >= ball.radius {
            return None;
        }
        let from_surface = vector(ball.center) - self.point;
        let (way_out, depth) = if inside {
            (-from_surface, ball.radius + self.distance)
        } else {
            (from_surface, ball.radius - self.distance)
        };
        Some(Contact {
            obstacle,
            point: vec3(self.point),
            normal: vec3(way_out.normalize_or(self.outward)),
            depth,
        })
    }
}

fn corners(triangle: &Triangle) -> [Vector; 3] {
    [triangle.a, triangle.b, triangle.c]
}

/// Whether a closed surface goes around `point`: seen from there, it covers the whole sphere.
pub(crate) fn holds(surface: impl Iterator<Item = [Vector; 3]>, point: Vector) -> bool {
    let covered: f32 = surface
        .map(|corners| {
            let [a, b, c] = corners.map(|corner| corner - point);
            let (la, lb, lc) = (a.length(), b.length(), c.length());
            let volume = a.dot(b.cross(c));
            let spread = la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb;
            2.0 * volume.atan2(spread)
        })
        .sum();
    covered > std::f32::consts::TAU
}

fn index(length: usize) -> u32 {
    // More triangles than this do not fit in memory.
    u32::try_from(length).unwrap_or(u32::MAX)
}
