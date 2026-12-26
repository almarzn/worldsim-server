//! The real map, from OpenStreetMap.
//!
//! [`import`] reads an extract and turns it into shapes: here, and nowhere in the core, a
//! building becomes an obstacle, a river a hole in the ground and a street
//! lanes. The map is flat, since
//! OpenStreetMap has no heights for the ground.

mod extract;
mod shape;
mod tags;

use std::{error, fmt, path::Path};

use shape::point;
use worldsim_navigation::{BadLane, BadMesh, Geometry, Lanes};

/// Latitude and longitude of the origin of the map, in degrees: the Place de la Comédie.
pub const ORIGIN: (f64, f64) = (43.6085, 3.8797);

/// Starts every world file. A map made from OpenStreetMap keeps its credit and its license.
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
    /// Where cars go.
    pub lanes: Lanes,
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
    Mesh(BadMesh),
    Lanes(BadLane),
}

impl fmt::Display for MapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Extract(error) => write!(f, "cannot read the extract: {error}"),
            Self::Coast => write!(
                f,
                "the area holds a part of the coast, choose a smaller one"
            ),
            Self::Mesh(error) => write!(f, "the map holds a shape that makes no sense: {error:?}"),
            Self::Lanes(error) => {
                write!(f, "the map holds a street that makes no sense: {error:?}")
            }
        }
    }
}

impl error::Error for MapError {}

/// Reads the part of an `.osm.pbf` extract inside `area`.
pub fn import(extract: &Path, area: Area) -> Result<Import, MapError> {
    let features = extract::read(extract, area)?;
    shape::shape(&features, area)
}
