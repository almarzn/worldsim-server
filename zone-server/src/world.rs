//! The world that does not move.

use std::fmt;

use worldsim_core::Vec3;
use worldsim_navigation::{
    Agent, Collisions, Geometry, Mesh, Navmesh, Paths, RapierCollisions, Solid,
};

use crate::Body;

pub struct World {
    pub collisions: Box<dyn Collisions>,
    pub paths: Box<dyn Paths>,
    /// Entities appear near here.
    pub start: Vec3,
}

#[derive(Debug)]
pub enum LoadError {
    /// Only the made-up `test` world can be loaded for now.
    NotSupported(String),
    /// The made-up world is wrong.
    Test(String),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSupported(name) => write!(f, "cannot load {name}: only `test` for now"),
            Self::Test(error) => write!(f, "cannot make the test world: {error}"),
        }
    }
}

impl std::error::Error for LoadError {}

/// The world called `name`, for walkers of the size of `body`.
///
/// The one place that reads worlds: prepared world files plug in here.
pub fn load_world(name: &str, body: Body) -> Result<World, LoadError> {
    if name != "test" {
        return Err(LoadError::NotSupported(name.to_owned()));
    }
    let geometry = test_geometry().map_err(LoadError::Test)?;
    let agent = Agent {
        radius: body.radius(),
        height: body.height(),
        step: 0.4,
        slope: std::f32::consts::FRAC_PI_4,
    };
    let paths =
        Navmesh::new(&geometry, &agent).map_err(|error| LoadError::Test(error.to_string()))?;
    Ok(World {
        collisions: Box::new(RapierCollisions::new(&geometry)),
        paths: Box::new(paths),
        start: Vec3::default(),
    })
}

/// A flat square of 200 m, with a block every 30 m, clear around the start.
fn test_geometry() -> Result<Geometry, String> {
    const HALF: f32 = 100.0;
    let corners = [(-HALF, -HALF), (HALF, -HALF), (HALF, HALF), (-HALF, HALF)];
    let ground = Mesh::new(
        corners.map(|(x, y)| Vec3::new(x, y, 0.0)).to_vec(),
        vec![[0, 1, 2], [0, 2, 3]],
    )
    .map_err(|error| format!("{error:?}"))?;
    let mut obstacles = Vec::new();
    for column in -3_i16..3 {
        for row in -3_i16..3 {
            let west = f32::from(column) * 30.0 + 8.0;
            let south = f32::from(row) * 30.0 + 8.0;
            obstacles.push(block([west, south], [west + 14.0, south + 12.0], 9.0)?);
        }
    }
    Ok(Geometry { ground, obstacles })
}

fn block([west, south]: [f32; 2], [east, north]: [f32; 2], top: f32) -> Result<Solid, String> {
    let vertices = [0.0, top]
        .into_iter()
        .flat_map(|z| {
            [(west, south), (east, south), (east, north), (west, north)]
                .map(|(x, y)| Vec3::new(x, y, z))
        })
        .collect();
    let faces = [
        [0, 3, 2, 1],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [1, 2, 6, 5],
        [2, 3, 7, 6],
        [3, 0, 4, 7],
    ];
    let triangles = faces
        .iter()
        .flat_map(|&[a, b, c, d]| [[a, b, c], [a, c, d]])
        .collect();
    Mesh::new(vertices, triangles)
        .and_then(Solid::new)
        .map_err(|error| format!("{error:?}"))
}
