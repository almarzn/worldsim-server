//! One tile, through Recast.
//!
//! Recast counts in cells and wants y up. Here x goes east, y goes up and z goes south, from
//! the north-west corner of the tile. That is a rotation, so triangles keep their orientation.

use rapier3d::{glamx::glam::Vec3A, math::Vector};
use rerecast::{
    Aabb3d, AreaType, BuildContoursFlags, Heightfield, HeightfieldBuilder, PolygonNavmesh,
    RegionId, TriMesh,
};

use crate::{
    Agent, BuildError,
    convert::{float, floor},
};

/// Cells on the side of a tile. With an agent of 0.4 m, that is 64 m.
pub(super) const CELLS: u16 = 320;

/// How far the outline of a polygon can stray from the cells, in cells.
const MAX_ERROR: f32 = 1.0;

/// Smaller areas, in cells, that touch no other are dropped.
const MIN_REGION: u16 = 16;

/// Smaller areas, in cells, are merged with a neighbor.
const MERGED_REGION: u16 = 400;

/// The most corners that Recast gives to a polygon.
const CORNERS: u16 = 6;

/// An [`Agent`] in cells.
#[derive(Clone, Copy)]
pub(super) struct Scale {
    /// Side of a cell on the map, in meters.
    pub cell: f32,
    /// Height of a cell, in meters.
    pub cell_height: f32,
    radius: u16,
    height: u16,
    step: u16,
    /// Cells around a tile, so that it matches its neighbors.
    border: u16,
}

impl Scale {
    pub(super) fn new(agent: &Agent) -> Result<Self, BuildError> {
        let cell = agent.radius / 2.0;
        let cell_height = cell / 2.0;
        // Rounding must not turn a whole number of cells into the one before or after.
        let slack = 1e-3;
        let cells = |value: f32| u16::try_from(floor(value)).map_err(|_| BuildError::Agent);
        let radius = 2;
        Ok(Self {
            cell,
            cell_height,
            radius,
            height: cells((agent.height / cell_height - slack).ceil())?.max(3),
            step: cells(agent.step / cell_height + slack)?,
            border: radius + 3,
        })
    }

    /// Width of the border, in meters.
    pub(super) fn margin(self) -> f32 {
        f32::from(self.border) * self.cell
    }
}

/// Where a tile is, in tiles from the origin of the map.
#[derive(Clone, Copy)]
pub(super) struct Place {
    pub east: i32,
    pub north: i32,
    /// Height of the bottom, in cells.
    pub bottom: i32,
}

impl Place {
    fn to_recast(self, scale: Scale, v: Vector) -> Vec3A {
        let side = f32::from(CELLS) * scale.cell;
        Vec3A::new(
            v.x - float(self.east) * side,
            v.z - float(self.bottom) * scale.cell_height,
            float(self.north + 1) * side - v.y,
        )
    }

    /// Cells are counted from the origin of the map, so two tiles agree on their border.
    pub(super) fn to_world(self, scale: Scale, [x, y, z]: [u16; 3]) -> Vector {
        let cells = i32::from(CELLS);
        Vector::new(
            float(self.east * cells + i32::from(x)) * scale.cell,
            float((self.north + 1) * cells - i32::from(z)) * scale.cell,
            float(self.bottom + i32::from(y)) * scale.cell_height,
        )
    }
}

/// A side of a tile, as Recast numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    West,
    South,
    East,
    North,
}

/// What an edge of a polygon leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Beyond {
    Nothing,
    /// Another polygon of the tile.
    Polygon(u16),
    /// The border of the tile.
    Border(Side),
}

pub(super) struct TilePolygon {
    pub corners: Vec<[u16; 3]>,
    /// For each corner, what lies past the edge that starts there.
    pub beyond: Vec<Beyond>,
}

/// `ground` and `obstacles` are the triangles that touch the tile or its border.
pub(super) fn polygons(
    scale: Scale,
    place: Place,
    slope: f32,
    ground: &[[Vector; 3]],
    obstacles: &[[Vector; 3]],
    top: f32,
) -> Result<Vec<TilePolygon>, BuildError> {
    let failed = |error: &dyn std::fmt::Display| BuildError::Recast(error.to_string());
    let border = scale.margin();
    let side = f32::from(CELLS) * scale.cell + border;
    let bottom = float(place.bottom) * scale.cell_height;
    let mut cells = HeightfieldBuilder {
        aabb: Aabb3d {
            min: Vector::new(-border, 0.0, -border),
            max: Vector::new(side, top - bottom, side),
        },
        cell_size: scale.cell,
        cell_height: scale.cell_height,
    }
    .build()
    .map_err(|error| failed(&error))?;

    let mesh = |triangles: &[[Vector; 3]], area: &dyn Fn([Vector; 3]) -> AreaType| {
        let mut mesh = TriMesh::default();
        for &corners in triangles {
            let first = u32::try_from(mesh.vertices.len()).unwrap_or(u32::MAX);
            mesh.vertices
                .extend(corners.map(|corner| place.to_recast(scale, corner)));
            mesh.indices.push([first, first + 1, first + 2].into());
            mesh.area_types.push(area(corners));
        }
        mesh
    };
    let ground = mesh(ground, &|[a, b, c]| {
        let normal = (b - a).cross(c - a).normalize_or_zero();
        if normal.z.abs() >= slope.cos() {
            AreaType::DEFAULT_WALKABLE
        } else {
            AreaType::NOT_WALKABLE
        }
    });
    let obstacles = mesh(obstacles, &|_| AreaType::NOT_WALKABLE);
    cells
        .rasterize_triangles(&ground, scale.step)
        .map_err(|error| failed(&error))?;
    if obstacles.indices.is_empty() && is_plain(&cells) {
        return Ok(vec![whole_tile(&cells)]);
    }
    // After the ground, and without merging: an obstacle that shares a cell with it wins.
    cells
        .rasterize_triangles(&obstacles, 0)
        .map_err(|error| failed(&error))?;
    cells.filter_ledge_spans(scale.height, scale.step);
    cells.filter_walkable_low_height_spans(scale.height);

    let mut open = cells
        .into_compact(scale.height, scale.step)
        .map_err(|error| failed(&error))?;
    open.erode_walkable_area(scale.radius);
    open.build_distance_field();
    open.build_regions(scale.border, MIN_REGION, MERGED_REGION)
        .map_err(|error| failed(&error))?;
    let mesh = open
        .build_contours(MAX_ERROR, 0, BuildContoursFlags::default())
        .into_polygon_mesh(CORNERS)
        .map_err(|error| failed(&error))?;
    Ok(read(&mesh))
}

/// Whether the ground covers all the cells, at one height.
fn is_plain(cells: &Heightfield) -> bool {
    let mut heights = cells.allocated_spans.values().map(|span| span.max);
    let first = heights.next();
    cells.allocated_spans.len() == cells.spans.len()
        && cells.spans.iter().all(Option::is_some)
        && cells
            .allocated_spans
            .values()
            .all(|span| span.area.is_walkable())
        && heights.all(|height| Some(height) == first)
}

/// What Recast finds on a plain, without its work. Most of the countryside is like this.
fn whole_tile(cells: &Heightfield) -> TilePolygon {
    let height = cells.span_at(0, 0).map_or(0, |span| span.max);
    TilePolygon {
        corners: vec![
            [0, height, 0],
            [0, height, CELLS],
            [CELLS, height, CELLS],
            [CELLS, height, 0],
        ],
        beyond: [Side::West, Side::South, Side::East, Side::North]
            .map(Beyond::Border)
            .to_vec(),
    }
}

fn read(mesh: &PolygonNavmesh) -> Vec<TilePolygon> {
    let neighbors = mesh
        .polygon_neighbors
        .chunks_exact(usize::from(mesh.max_vertices_per_polygon));
    mesh.polygons()
        .zip(neighbors)
        .map(|(corners, neighbors)| {
            let corners: Vec<_> = corners
                .map(|corner| mesh.vertices[usize::from(corner)].to_array())
                .collect();
            let beyond = neighbors[..corners.len()]
                .iter()
                .map(|&neighbor| beyond(neighbor))
                .collect();
            TilePolygon { corners, beyond }
        })
        .collect()
}

fn beyond(neighbor: u16) -> Beyond {
    if neighbor == PolygonNavmesh::NO_CONNECTION {
        return Beyond::Nothing;
    }
    let border = RegionId::BORDER_REGION.bits();
    if neighbor & border == 0 {
        return Beyond::Polygon(neighbor);
    }
    Beyond::Border(match neighbor & !border {
        0 => Side::West,
        1 => Side::South,
        2 => Side::East,
        _ => Side::North,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCALE: Scale = Scale {
        cell: 0.2,
        cell_height: 0.1,
        radius: 2,
        height: 18,
        step: 4,
        border: 5,
    };

    const PLACE: Place = Place {
        east: -1,
        north: 2,
        bottom: -10,
    };

    #[test]
    fn recast_sees_the_map_from_the_north_west_corner_with_y_up() {
        // The tile goes from 64 m west to the origin, and from 128 m to 192 m north.
        let corner = PLACE.to_recast(SCALE, Vector::new(-64.0, 192.0, -1.0));
        assert!(corner.abs().max_element() < 1e-4, "{corner}");
        // 1 m east, 2 m south, 3 m up.
        let moved = PLACE.to_recast(SCALE, Vector::new(-63.0, 190.0, 2.0));
        let expected = Vec3A::new(1.0, 3.0, 2.0);
        assert!((moved - expected).abs().max_element() < 1e-4, "{moved}");
    }

    #[test]
    fn a_triangle_that_faces_up_still_does_for_recast() {
        let corners = [
            Vector::new(-10.0, 130.0, 0.0),
            Vector::new(-9.0, 130.0, 0.0),
            Vector::new(-10.0, 131.0, 0.0),
        ];
        let [a, b, c] = corners.map(|corner| PLACE.to_recast(SCALE, corner));
        assert!((b - a).cross(c - a).y > 0.0);
    }

    #[test]
    fn a_cell_goes_back_where_it_came_from() {
        for point in [
            Vector::new(-64.0, 192.0, -1.0),
            Vector::new(-13.4, 141.8, 2.7),
            Vector::new(0.0, 128.0, 5.0),
        ] {
            let there = PLACE.to_recast(SCALE, point) / Vec3A::new(0.2, 0.1, 0.2);
            let cell = there.round().as_u16vec3().to_array();
            let back = PLACE.to_world(SCALE, cell);
            assert!(back.distance(point) < 1e-3, "{back} is not {point}");
        }
    }
}
