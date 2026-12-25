//! From outlines to ground and obstacles.

use geo::{
    Area as _, BooleanOps, BoundingRect, Buffer, Coord, Intersects, LineString, MultiPolygon,
    Polygon, Rect, TriangulateEarcut,
    algorithm::buffer::{BufferStyle, LineJoin},
    unary_union,
};
use worldsim_core::Vec3;
use worldsim_navigation::{BadMesh, Geometry, Lanes, Mesh, Solid};

use super::{
    Area, Import, MapError,
    extract::{Features, Wall},
};

/// Side of a piece of ground, in meters.
const PIECE: f64 = 500.0;

/// Thickness of a wall on its own, in meters.
const THICKNESS: f64 = 0.3;

pub(super) fn shape(features: &Features, area: Area) -> Result<Import, MapError> {
    let buildings: Vec<Vec<Solid>> = features
        .buildings
        .iter()
        .map(|building| extrude_all(&building.outline, building.bottom, building.top))
        .collect();
    let walls: Vec<Vec<Solid>> = features
        .walls
        .iter()
        .map(|wall| extrude_all(&footprint(wall), -1.0, wall.height))
        .collect();
    let broken = |shapes: &[Vec<Solid>]| shapes.iter().filter(|solids| solids.is_empty()).count();
    Ok(Import {
        lanes: Lanes::along(&features.streets).map_err(MapError::Lanes)?,
        broken: broken(&buildings) + broken(&walls),
        buildings: buildings.len(),
        walls: walls.len(),
        water: features.water.len(),
        bridges: features.bridges.len(),
        geometry: Geometry {
            ground: ground(features, area).map_err(MapError::Mesh)?,
            obstacles: buildings.into_iter().chain(walls).flatten().collect(),
        },
    })
}

fn footprint(wall: &Wall) -> Polygon {
    let way = wall.to - wall.from;
    let side = Coord {
        x: -way.y,
        y: way.x,
    } * (THICKNESS / 2.0 / way.x.hypot(way.y));
    let corners = vec![
        wall.from - side,
        wall.to - side,
        wall.to + side,
        wall.from + side,
    ];
    Polygon::new(LineString::new(corners), Vec::new())
}

/// The solids that rise from an outline, which can touch itself, as around a courtyard that
/// reaches the street at one corner.
fn extrude_all(outline: &Polygon, bottom: f64, top: f64) -> Vec<Solid> {
    /// In meters. Enough to part the sides that touch.
    const SHRINK: f64 = 0.01;
    if let Ok(solid) = extrude(outline, bottom, top) {
        return vec![solid];
    }
    let style = BufferStyle::new(-SHRINK).line_join(LineJoin::Miter(1.0));
    outline
        .buffer_with_style(style)
        .iter()
        .filter_map(|part| extrude(part, bottom, top).ok())
        .collect()
}

/// A solid that rises straight up from an outline.
fn extrude(outline: &Polygon, bottom: f64, top: f64) -> Result<Solid, BadMesh> {
    let flat = outline.earcut_triangulation();
    let count = number(flat.vertices.len());
    let vertices = [bottom, top]
        .iter()
        .flat_map(|&z| flat.vertices.iter().map(move |&[x, y]| point(x, y, z)))
        .collect();
    let mut triangles = Vec::new();
    for &corners in flat.triangle_indices.as_chunks().0 {
        let [a, b, c] = upwards(&flat.vertices, corners);
        triangles.push([a, c, b]);
        triangles.push([a + count, b + count, c + count]);
    }
    // The vertices follow the rings, each without its last point, which repeats the first.
    let mut first = 0;
    for ring in std::iter::once(outline.exterior()).chain(outline.interiors()) {
        let length = number(ring.0.len()) - 1;
        for i in 0..length {
            let (here, next) = (first + i, first + (i + 1) % length);
            triangles.push([here, next, next + count]);
            triangles.push([here, next + count, here + count]);
        }
        first += length;
    }
    Solid::new(Mesh::new(vertices, triangles)?)
}

/// Everything but the water, and the bridges over it.
fn ground(features: &Features, area: Area) -> Result<Mesh, BadMesh> {
    let bridges: Vec<MultiPolygon> = features
        .bridges
        .iter()
        .map(|bridge| bridge.line.buffer(bridge.width / 2.0))
        .collect();
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for piece in pieces(area) {
        let near = |bounds: Option<Rect>| bounds.is_some_and(|bounds| bounds.intersects(&piece));
        let water = unary_union(
            features
                .water
                .iter()
                .filter(|water| near(water.bounding_rect())),
        );
        let bridges = unary_union(bridges.iter().filter(|bridge| near(bridge.bounding_rect())));
        let land = piece.to_polygon().difference(&water.difference(&bridges));
        for polygon in land.iter().filter(|polygon| polygon.unsigned_area() > 0.0) {
            let flat = polygon.earcut_triangulation();
            let first = number(vertices.len());
            vertices.extend(flat.vertices.iter().map(|&[x, y]| point(x, y, 0.0)));
            triangles.extend(
                flat.triangle_indices
                    .as_chunks()
                    .0
                    .iter()
                    .map(|&corners| upwards(&flat.vertices, corners).map(|corner| corner + first)),
            );
        }
    }
    Mesh::new(vertices, triangles)
}

/// Cuts the area into squares, so that no triangle is kilometers long.
fn pieces(area: Area) -> impl Iterator<Item = Rect> {
    let steps = |from: f64, to: f64| {
        std::iter::successors(Some(from), |start| Some(start + PIECE))
            .take_while(move |&start| start < to)
            .map(move |start| (start, (start + PIECE).min(to)))
    };
    steps(area.south, area.north).flat_map(move |(south, north)| {
        steps(area.west, area.east).map(move |(west, east)| Rect::new((west, south), (east, north)))
    })
}

/// The corners of a triangle, counterclockwise when seen from above.
fn upwards(vertices: &[[f64; 2]], [a, b, c]: [usize; 3]) -> [u32; 3] {
    let [ax, ay] = vertices[a];
    let ([bx, by], [cx, cy]) = (vertices[b], vertices[c]);
    let left = (bx - ax) * (cy - ay) >= (by - ay) * (cx - ax);
    if left { [a, b, c] } else { [a, c, b] }.map(number)
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the core counts in f32, and `Mesh::new` checks the range"
)]
pub(super) fn point(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x as f32, y as f32, z as f32)
}

fn number(length: usize) -> u32 {
    // More vertices than this do not fit in memory.
    u32::try_from(length).unwrap_or(u32::MAX)
}
