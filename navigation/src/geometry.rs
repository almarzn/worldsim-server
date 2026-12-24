use std::collections::BTreeSet;

use rapier3d::math::Vector;
use worldsim_core::Vec3;

use crate::convert::vector;

/// The largest coordinate of a mesh, in meters. Further out, `f32` steps by more than 7 mm.
pub const MAX_COORDINATE: f32 = 100_000.0;

/// Triangles that share their vertices.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    vertices: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadMesh {
    /// A coordinate is not finite, or beyond [`MAX_COORDINATE`].
    OutOfRange { vertex: usize },
    /// A triangle uses a vertex that does not exist.
    NoSuchVertex { triangle: usize },
    /// Two neighbor triangles do not share exactly one edge, in opposite directions.
    NotClosed { triangle: usize },
    /// The triangles face inwards, or hold no volume.
    InsideOut,
}

impl Mesh {
    pub fn new(vertices: Vec<Vec3>, triangles: Vec<[u32; 3]>) -> Result<Self, BadMesh> {
        let in_range = |v: &Vec3| {
            [v.x, v.y, v.z]
                .iter()
                .all(|coordinate| coordinate.abs() <= MAX_COORDINATE)
        };
        if let Some(vertex) = vertices.iter().position(|v| !in_range(v)) {
            return Err(BadMesh::OutOfRange { vertex });
        }
        let exists = |&index: &u32| (index as usize) < vertices.len();
        if let Some(triangle) = triangles.iter().position(|t| !t.iter().all(exists)) {
            return Err(BadMesh::NoSuchVertex { triangle });
        }
        Ok(Self {
            vertices,
            triangles,
        })
    }

    pub fn vertices(&self) -> &[Vec3] {
        &self.vertices
    }

    pub fn triangles(&self) -> &[[u32; 3]] {
        &self.triangles
    }

    pub(crate) fn iter_corners(&self) -> impl Iterator<Item = [Vector; 3]> + '_ {
        self.triangles
            .iter()
            .map(|triangle| triangle.map(|index| vector(self.vertices[index as usize])))
    }

    /// The lowest and the highest coordinates.
    pub(crate) fn bounds(&self) -> (Vector, Vector) {
        self.vertices.iter().copied().map(vector).fold(
            (Vector::INFINITY, Vector::NEG_INFINITY),
            |(low, high), vertex| (low.min(vertex), high.max(vertex)),
        )
    }
}

/// A volume that nothing goes through.
///
/// Its mesh is closed, and its triangles turn counterclockwise when seen from outside.
#[derive(Clone, Debug, PartialEq)]
pub struct Solid(Mesh);

impl Solid {
    pub fn new(mesh: Mesh) -> Result<Self, BadMesh> {
        let mut edges = BTreeSet::new();
        for (triangle, &[a, b, c]) in mesh.triangles.iter().enumerate() {
            for edge in [(a, b), (b, c), (c, a)] {
                if edge.0 == edge.1 || !edges.insert(edge) {
                    return Err(BadMesh::NotClosed { triangle });
                }
            }
        }
        for (triangle, &[a, b, c]) in mesh.triangles.iter().enumerate() {
            if [(b, a), (c, b), (a, c)]
                .iter()
                .any(|back| !edges.contains(back))
            {
                return Err(BadMesh::NotClosed { triangle });
            }
        }
        let volume: f32 = mesh.vertices.first().map_or(0.0, |&first| {
            let origin = vector(first);
            mesh.iter_corners()
                .map(|corners| {
                    let [a, b, c] = corners.map(|corner| corner - origin);
                    a.dot(b.cross(c))
                })
                .sum()
        });
        if volume > 0.0 {
            Ok(Self(mesh))
        } else {
            Err(BadMesh::InsideOut)
        }
    }

    pub fn mesh(&self) -> &Mesh {
        &self.0
    }
}

/// The part of the world that does not move.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Geometry {
    /// Where entities can walk, unless an obstacle is in the way. Either side can face up.
    pub ground: Mesh,
    /// They stop walkers, rays and bodies. Nobody walks on top of them.
    pub obstacles: Vec<Solid>,
}
