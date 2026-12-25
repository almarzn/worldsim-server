//! The real map, from OpenStreetMap.
//!
//! [`import`] reads an extract and turns it into shapes: here, and nowhere in the core, a
//! building becomes an obstacle and a river a hole in the ground. The map is flat, since
//! OpenStreetMap has no heights for the ground.

mod extract;
mod shape;
mod tags;

use std::{
    error, fmt,
    io::{self, Write},
    path::Path,
};

use serde::{Deserialize, Serialize};
use worldsim_core::Vec3;
use worldsim_navigation::{BadMesh, Geometry, Mesh, Solid};

/// Latitude and longitude of the origin of the map, in degrees: the Place de la Comédie.
pub const ORIGIN: (f64, f64) = (43.6085, 3.8797);

/// Starts every map file. A map made from OpenStreetMap keeps its credit and its license.
pub const NOTICE: &str = "\
Map data from OpenStreetMap, © OpenStreetMap contributors.
https://www.openstreetmap.org/copyright
This file is a derived database. It is available under the Open Database License (ODbL) 1.0.
https://opendatacommons.org/licenses/odbl/1-0/

";

/// A rectangle, in meters from [`ORIGIN`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub west: f64,
    pub south: f64,
    pub east: f64,
    pub north: f64,
}

/// The city and its surroundings: the center, the countryside, the A9 and the airport. It stops
/// north of the coast.
pub const MONTPELLIER: Area = Area {
    west: -8_000.0,
    south: -6_500.0,
    east: 7_500.0,
    north: 9_000.0,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Import {
    pub geometry: Geometry,
    pub buildings: usize,
    pub walls: usize,
    pub water: usize,
    pub bridges: usize,
    /// Buildings and walls that are left out, because their outline makes no sense.
    pub broken: usize,
}

#[derive(Debug)]
pub enum MapError {
    Extract(osmpbf::Error),
    /// The area holds a part of the coast. OpenStreetMap draws the line of the coast and not
    /// the sea, so the importer would take the sea for land.
    Coast,
    Io(io::Error),
    /// The file does not start with [`NOTICE`].
    NotAMap,
    Damaged(postcard::Error),
    Mesh(BadMesh),
}

impl fmt::Display for MapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Extract(error) => write!(f, "cannot read the extract: {error}"),
            Self::Coast => write!(
                f,
                "the area holds a part of the coast, choose a smaller one"
            ),
            Self::Io(error) => write!(f, "{error}"),
            Self::NotAMap => write!(f, "this file is not a map"),
            Self::Damaged(error) => write!(f, "the map is damaged: {error}"),
            Self::Mesh(error) => write!(f, "the map holds a shape that makes no sense: {error:?}"),
        }
    }
}

impl error::Error for MapError {}

/// Reads the part of an `.osm.pbf` extract inside `area`.
pub fn import(extract: &Path, area: Area) -> Result<Import, MapError> {
    let features = extract::read(extract, area)?;
    shape::shape(&features, area)
}

#[derive(Serialize, Deserialize)]
struct StoredMesh {
    vertices: Vec<[f32; 3]>,
    triangles: Vec<[u32; 3]>,
}

/// The ground, then the obstacles.
type StoredMap = (StoredMesh, Vec<StoredMesh>);

impl StoredMesh {
    fn new(mesh: &Mesh) -> Self {
        Self {
            vertices: mesh.vertices().iter().map(|v| [v.x, v.y, v.z]).collect(),
            triangles: mesh.triangles().to_vec(),
        }
    }

    fn mesh(self) -> Result<Mesh, BadMesh> {
        let vertices = self.vertices.iter().map(|&[x, y, z]| Vec3::new(x, y, z));
        Mesh::new(vertices.collect(), self.triangles)
    }
}

pub fn save(geometry: &Geometry, mut out: impl Write) -> Result<(), MapError> {
    let stored: StoredMap = (
        StoredMesh::new(&geometry.ground),
        geometry
            .obstacles
            .iter()
            .map(|solid| StoredMesh::new(solid.mesh()))
            .collect(),
    );
    out.write_all(NOTICE.as_bytes()).map_err(MapError::Io)?;
    postcard::to_io(&stored, out).map_err(MapError::Damaged)?;
    Ok(())
}

pub fn load(file: &[u8]) -> Result<Geometry, MapError> {
    let stored = file
        .strip_prefix(NOTICE.as_bytes())
        .ok_or(MapError::NotAMap)?;
    let (ground, obstacles): StoredMap = postcard::from_bytes(stored).map_err(MapError::Damaged)?;
    Ok(Geometry {
        ground: ground.mesh().map_err(MapError::Mesh)?,
        obstacles: obstacles
            .into_iter()
            .map(|mesh| Solid::new(mesh.mesh()?))
            .collect::<Result<_, _>>()
            .map_err(MapError::Mesh)?,
    })
}
