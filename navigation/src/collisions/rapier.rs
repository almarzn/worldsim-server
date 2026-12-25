use rapier3d::{
    geometry::{PointQuery, Ray, RayCast, TriMesh, Triangle},
    math::Vector,
    parry::partitioning::BvhNode,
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

    fn is_ground(&self, triangle: u32) -> bool {
        triangle < self.first_triangles[0]
    }

    fn owner(&self, triangle: u32) -> Option<usize> {
        self.first_triangles
            .partition_point(|&first| first <= triangle)
            .checked_sub(1)
    }

    fn triangles_of(&self, obstacle: usize) -> std::ops::Range<u32> {
        self.first_triangles[obstacle]..self.first_triangles[obstacle + 1]
    }

    /// The contacts of a ball, from the triangles near it and those right above its center.
    fn contacts_among(
        &self,
        triangles: impl Iterator<Item = Near>,
        world: &TriMesh,
        ball: Ball,
        reach: &Reach,
    ) -> Vec<Contact> {
        let center = reach.center;
        // In the order of the geometry. Most balls have nothing around them.
        let mut around: Vec<Around> = Vec::new();
        for near in triangles {
            if self.is_ground(near.triangle) {
                continue;
            }
            let nearest = reach
                .is_near(near.low, near.high)
                .then(|| Nearest::on(near.shape, center))
                .filter(|nearest| nearest.distance < ball.radius);
            let crossing = if reach.is_below(near.low, near.high) {
                Crossing::above(&near.shape, center)
            } else {
                Crossing::None
            };
            if nearest.is_none() && crossing == Crossing::None {
                continue;
            }
            let Some(obstacle) = self.owner(near.triangle) else {
                continue;
            };
            let at = around
                .binary_search_by_key(&obstacle, |a| a.obstacle)
                .unwrap_or_else(|at| {
                    around.insert(at, Around::new(obstacle));
                    at
                });
            around[at].add(nearest, crossing);
        }

        around
            .into_iter()
            .filter_map(|around| {
                let triangles = || {
                    self.triangles_of(around.obstacle)
                        .map(|triangle| world.triangle(triangle))
                };
                let inside = around
                    .holds_center()
                    .unwrap_or_else(|| holds(triangles().map(|t| corners(&t)), center));
                let nearest = if inside {
                    triangles()
                        .map(|triangle| Nearest::on(triangle, center))
                        .fold(around.nearest, |best, next| {
                            Some(Nearest::closest(best, next))
                        })
                } else {
                    around.nearest
                };
                Some(nearest?.contact(around.obstacle, ball, inside))
            })
            .collect()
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
        let (Some(world), Some(reach)) = (&self.world, Reach::new(ball)) else {
            return Vec::new();
        };
        let triangles = world
            .bvh()
            .leaves(|node: &BvhNode| {
                let (low, high) = (node.mins(), node.maxs());
                reach.is_near(low, high) || reach.is_below(low, high)
            })
            .map(|triangle| Near::new(world, triangle));
        self.contacts_among(triangles, world, ball, &reach)
    }

    fn part(&self, low: Vec3, high: Vec3) -> Box<dyn Collisions + '_> {
        let Some(world) = &self.world else {
            return Box::new(self);
        };
        let (low, high) = (vector(low), vector(high));
        // Also what is above the box: it tells whether a solid holds a point inside.
        let is_wanted = |node: &BvhNode| {
            let (from, to) = (node.mins(), node.maxs());
            from.x <= high.x && low.x <= to.x && from.y <= high.y && low.y <= to.y && low.z <= to.z
        };
        // Room for what is around most walkers, so that it is not copied while it grows.
        let mut triangles = Vec::with_capacity(32);
        triangles.extend(
            world
                .bvh()
                .leaves(is_wanted)
                .map(|triangle| Near::new(world, triangle)),
        );
        Box::new(Part {
            whole: self,
            world,
            triangles,
        })
    }
}

/// The triangles in a box, and those above it.
struct Part<'a> {
    whole: &'a RapierCollisions,
    world: &'a TriMesh,
    triangles: Vec<Near>,
}

/// A triangle, and the corners of the box around it.
#[derive(Clone, Copy)]
struct Near {
    triangle: u32,
    shape: Triangle,
    low: Vector,
    high: Vector,
}

impl Near {
    fn new(world: &TriMesh, triangle: u32) -> Self {
        let shape = world.triangle(triangle);
        Self {
            triangle,
            shape,
            low: shape.a.min(shape.b).min(shape.c),
            high: shape.a.max(shape.b).max(shape.c),
        }
    }
}

impl Collisions for Part<'_> {
    fn first_hit(&self, from: Vec3, to: Vec3) -> Option<Hit> {
        let (origin, way) = (vector(from), vector(to) - vector(from));
        let length = way.length();
        if !(length > 0.0 && length.is_finite()) {
            return None;
        }
        let ray = Ray::new(origin, way);
        let (low, high) = (origin.min(origin + way), origin.max(origin + way));
        self.triangles
            .iter()
            .filter(|near| near.low.cmple(high).all() && low.cmple(near.high).all())
            .filter_map(|near| near.shape.cast_local_ray_and_get_normal(&ray, 1.0, false))
            // As the search in the whole does.
            .filter(|hit| hit.time_of_impact < 1.0)
            .min_by(|a, b| a.time_of_impact.total_cmp(&b.time_of_impact))
            .map(|hit| Hit {
                point: vec3(origin + way * hit.time_of_impact),
                normal: vec3(hit.normal),
                distance: length * hit.time_of_impact,
            })
    }

    fn contacts(&self, ball: Ball) -> Vec<Contact> {
        let Some(reach) = Reach::new(ball) else {
            return Vec::new();
        };
        let triangles = self.triangles.iter().copied();
        self.whole
            .contacts_among(triangles, self.world, ball, &reach)
    }

    fn part(&self, _: Vec3, _: Vec3) -> Box<dyn Collisions + '_> {
        Box::new(self)
    }
}

/// Which boxes matter to a ball.
struct Reach {
    center: Vector,
    low: Vector,
    high: Vector,
}

impl Reach {
    /// `None` for a ball that makes no sense.
    fn new(ball: Ball) -> Option<Self> {
        let sound = is_finite(ball.center) && ball.radius > 0.0 && ball.radius.is_finite();
        let center = vector(ball.center);
        let radius = Vector::splat(ball.radius);
        sound.then(|| Self {
            center,
            low: center - radius,
            high: center + radius,
        })
    }

    fn is_near(&self, low: Vector, high: Vector) -> bool {
        low.cmple(self.high).all() && self.low.cmple(high).all()
    }

    /// Whether the center is right below the box, or in it. A solid that holds the center has a
    /// triangle there.
    fn is_below(&self, low: Vector, high: Vector) -> bool {
        low.x <= self.center.x
            && self.center.x <= high.x
            && low.y <= self.center.y
            && self.center.y <= high.y
            && self.center.z <= high.z
    }
}

/// What a walk down the tree finds of one obstacle.
struct Around {
    obstacle: usize,
    /// Closer than the radius of the ball.
    nearest: Option<Nearest>,
    /// How many of its surfaces above the center face up, less those that face down.
    leaves: i32,
    /// Whether an edge right above the center, or a surface at the center, hides the count.
    unsure: bool,
}

impl Around {
    fn new(obstacle: usize) -> Self {
        Self {
            obstacle,
            nearest: None,
            leaves: 0,
            unsure: false,
        }
    }

    fn add(&mut self, nearest: Option<Nearest>, crossing: Crossing) {
        if let Some(nearest) = nearest {
            self.nearest = Some(Nearest::closest(self.nearest, nearest));
        }
        match crossing {
            Crossing::None => {}
            Crossing::Out => self.leaves += 1,
            Crossing::In => self.leaves -= 1,
            Crossing::Unsure => self.unsure = true,
        }
    }

    /// Going up from inside a closed surface leaves it once more than it enters it. `None` if
    /// the way up says nothing.
    fn holds_center(&self) -> Option<bool> {
        (!self.unsure).then_some(self.leaves > 0)
    }
}

/// What the way straight up from a point does at a triangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Crossing {
    None,
    /// It goes out of the solid, through a triangle that faces up.
    Out,
    In,
    /// Rounding decides whether it goes through.
    Unsure,
}

impl Crossing {
    /// Closer to the point than this, in meters, a surface is neither above nor below.
    const TOUCH: f64 = 1e-4;

    fn above(triangle: &Triangle, point: Vector) -> Self {
        // In `f64`, where the difference of two `f32` loses next to nothing.
        let [a, b, c] = corners(triangle).map(|corner| {
            [
                f64::from(corner.x) - f64::from(point.x),
                f64::from(corner.y) - f64::from(point.y),
                f64::from(corner.z) - f64::from(point.z),
            ]
        });
        // On which side of each edge the point is, seen from above. Zero if rounding could decide.
        let side = |from: [f64; 3], to: [f64; 3]| {
            let (left, right) = (from[0] * to[1], from[1] * to[0]);
            let side = left - right;
            let sure = side.abs() > 1e-15 * (left.abs() + right.abs());
            if sure { side } else { 0.0 }
        };
        let sides = [side(b, c), side(c, a), side(a, b)];
        let (left, right) = (
            sides.iter().any(|&side| side > 0.0),
            sides.iter().any(|&side| side < 0.0),
        );
        if left && right {
            return Self::None;
        }
        if sides.contains(&0.0) {
            return Self::Unsure;
        }
        let height =
            (sides[0] * a[2] + sides[1] * b[2] + sides[2] * c[2]) / sides.iter().sum::<f64>();
        if height.abs() < Self::TOUCH {
            Self::Unsure
        } else if height < 0.0 {
            Self::None
        } else if left {
            Self::Out
        } else {
            Self::In
        }
    }
}

/// The point of a surface nearest to the center of a ball.
#[derive(Clone, Copy)]
struct Nearest {
    point: Vector,
    distance: f32,
    surface: Triangle,
}

impl Nearest {
    fn on(surface: Triangle, center: Vector) -> Self {
        let point = surface.project_local_point(center, false).point;
        Self {
            point,
            distance: point.distance(center),
            surface,
        }
    }

    /// The one of the two that is closer, the first if they are as close.
    fn closest(first: Option<Self>, second: Self) -> Self {
        first
            .filter(|first| first.distance.total_cmp(&second.distance).is_le())
            .unwrap_or(second)
    }

    fn contact(self, obstacle: usize, ball: Ball, inside: bool) -> Contact {
        let from_surface = vector(ball.center) - self.point;
        let (way_out, depth) = if inside {
            (-from_surface, ball.radius + self.distance)
        } else {
            (from_surface, ball.radius - self.distance)
        };
        Contact {
            obstacle,
            point: vec3(self.point),
            // From a center on the surface, no way is shorter than the one the surface faces.
            normal: vec3(
                way_out
                    .try_normalize()
                    .unwrap_or_else(|| super::normal(corners(&self.surface))),
            ),
            depth,
        }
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
