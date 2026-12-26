//! The world that does not move.

use std::{fmt, fs, io, path::Path};

use worldsim_core::{Vec3, ZoneId};
use worldsim_navigation::{
    Agent, Collisions, Geometry, Lane, Lanes, Mesh, Navmesh, Paths, RapierCollisions, ReadError,
    Solid, Way, World as Prepared,
};
use worldsim_zones::ZoneLayout;

use crate::Body;

pub struct World {
    /// Who the data is from, and under which license. Empty for the made-up world.
    pub notice: String,
    pub collisions: Box<dyn Collisions>,
    pub paths: Box<dyn Paths>,
    /// Where what cannot go everywhere goes.
    pub lanes: Lanes,
    /// Entities appear near here.
    pub start: Vec3,
}

impl World {
    /// Where entities appear in `zone`: near the start if it owns it, or else on its lane nearest to there. `None` if it
    /// has no lane, and then nobody appears.
    #[must_use]
    pub fn start_in(&self, layout: &dyn ZoneLayout, zone: ZoneId) -> Option<Vec3> {
        let start = self.start;
        if layout.owner(start) == zone {
            return Some(start);
        }
        let away = |at: &Vec3| (at.x - start.x).hypot(at.y - start.y);
        self.lanes
            .iter()
            .flat_map(lane_points)
            .filter(|&point| layout.owner(point) == zone)
            .min_by(|a, b| away(a).total_cmp(&away(b)))
    }
}

/// One each 10 m, both ends included.
fn lane_points(lane: &Lane) -> impl Iterator<Item = Vec3> {
    let length = lane.length();
    let along = std::iter::successors(Some(0.0), |&at| Some(at + 10.0_f32));
    along
        .take_while(move |&at| at < length)
        .chain([length])
        .map(|at| lane.at(at))
}

#[derive(Debug)]
pub enum LoadError {
    File(io::Error),
    World(ReadError),
    /// The file has no navigation mesh: `map prepare` adds it.
    NoMesh,
    /// The made-up world is wrong.
    Test(String),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(error) => write!(f, "cannot read the world file: {error}"),
            Self::World(error) => write!(f, "{error}"),
            Self::NoMesh => write!(
                f,
                "the world file has no navigation mesh: run `map prepare` on it"
            ),
            Self::Test(error) => write!(f, "cannot make the test world: {error}"),
        }
    }
}

impl std::error::Error for LoadError {}

/// The made-up world for `test`, or else the world file at the path `name`.
///
/// The navigation mesh of a file is the one it was prepared with, for a pedestrian. `body` sizes
/// the mesh of the made-up world only.
pub fn load_world(name: &str, body: Body) -> Result<World, LoadError> {
    if name == "test" {
        return test_world(body);
    }
    let file = fs::read(Path::new(name)).map_err(LoadError::File)?;
    let prepared = Prepared::read(&file).map_err(LoadError::World)?;
    Ok(World {
        notice: prepared.notice,
        collisions: Box::new(prepared.collisions),
        lanes: prepared.lanes,
        paths: Box::new(prepared.navmesh.ok_or(LoadError::NoMesh)?),
        // The origin of a map is the middle of its city.
        start: Vec3::default(),
    })
}

fn test_world(body: Body) -> Result<World, LoadError> {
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
        notice: String::new(),
        collisions: Box::new(RapierCollisions::new(&geometry)),
        paths: Box::new(paths),
        lanes: test_lanes().map_err(LoadError::Test)?,
        start: Vec3::default(),
    })
}

/// The geometry of the made-up world: a flat square of 200 m, with a block every 30 m, clear around the start.
pub fn test_geometry() -> Result<Geometry, String> {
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

/// The lanes of the made-up world, between the blocks of [`test_geometry`]: a grid with lines 30 m apart, both
/// ways.
fn test_lanes() -> Result<Lanes, String> {
    // Junctions are numbered by column and row, from 0 to 6.
    let name = |column: u8, row: u8| u64::from(column) * 7 + u64::from(row);
    let at = |column: u8, row: u8| {
        let x = f32::from(column) * 30.0 - 90.0;
        Vec3::new(x, f32::from(row) * 30.0 - 91.0, 0.0)
    };
    let way = |from: (u8, u8), to: (u8, u8)| Way {
        line: vec![at(from.0, from.1), at(to.0, to.1)],
        ends: [name(from.0, from.1), name(to.0, to.1)],
        speed: 8.0,
        both_ways: true,
    };
    let ways: Vec<Way> = (0..7)
        .flat_map(|line| {
            (0..6).flat_map(move |step| {
                [
                    way((step, line), (step + 1, line)),
                    way((line, step), (line, step + 1)),
                ]
            })
        })
        .collect();
    Lanes::along(&ways).map_err(|error| format!("{error:?}"))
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
