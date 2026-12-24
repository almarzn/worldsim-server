//! The map from above, as the page draws it.

use std::collections::BTreeMap;

use worldsim_core::Vec3;
use worldsim_navigation::{Geometry, Mesh};

/// Closed loops of points, in meters. A point is inside a shape if the loops of its layer turn around it
/// (the nonzero rule), so a hole is a loop that turns the other way.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outline {
    pub ground: Vec<Vec<[f32; 2]>>,
    pub obstacles: Vec<Vec<[f32; 2]>>,
}

/// The walkable ground and the top of each obstacle. The rest of the map is water, or outside.
pub fn outline(geometry: &Geometry) -> Outline {
    let mut obstacles = Vec::new();
    for solid in &geometry.obstacles {
        // Seen from above, the top of a closed solid turns counterclockwise and its bottom clockwise.
        obstacles.extend(loops(solid.mesh(), false));
    }
    Outline {
        ground: loops(&geometry.ground, true),
        obstacles,
    }
}

/// In whole centimeters.
type Point = (i32, i32);

/// The borders of the triangles that turn counterclockwise, or of all of them turned that way.
///
/// Loops rather than triangles: neighbors drawn one by one leave hair lines between them.
fn loops(mesh: &Mesh, either_side: bool) -> Vec<Vec<[f32; 2]>> {
    // Points by the centimeter, so that triangles that do not share their vertices still meet.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a coordinate of a mesh is below 100 km"
    )]
    let key = |point: Vec3| {
        (
            (point.x * 100.0).round() as i32,
            (point.y * 100.0).round() as i32,
        )
    };
    // How often each edge is walked, less how often it is walked back.
    let mut edges: BTreeMap<(Point, Point), i32> = BTreeMap::new();
    for triangle in mesh.triangles() {
        let mut corners = triangle.map(|index| key(mesh.vertices()[index as usize]));
        let [a, b, c] = corners.map(|(x, y)| (i64::from(x), i64::from(y)));
        let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
        if area == 0 || (area < 0 && !either_side) {
            continue;
        }
        if area < 0 {
            corners.swap(1, 2);
        }
        let [a, b, c] = corners;
        for (from, to) in [(a, b), (b, c), (c, a)] {
            if from < to {
                *edges.entry((from, to)).or_default() += 1;
            } else {
                *edges.entry((to, from)).or_default() -= 1;
            }
        }
    }
    let mut onward: BTreeMap<Point, Vec<Point>> = BTreeMap::new();
    for ((low, high), count) in edges {
        let (from, to) = if count > 0 { (low, high) } else { (high, low) };
        for _ in 0..count.unsigned_abs() {
            onward.entry(from).or_default().push(to);
        }
    }
    // As many edges leave each point as reach it, so a walk can only end where it started.
    let mut loops = Vec::new();
    while let Some((&start, _)) = onward.first_key_value() {
        let mut walk = Vec::new();
        let mut at = start;
        while let Some(next) = onward.get_mut(&at) {
            let Some(to) = next.pop() else {
                break;
            };
            if next.is_empty() {
                onward.remove(&at);
            }
            walk.push(at);
            at = to;
            if at == start {
                break;
            }
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "below 100 km, a centimeter is kept well enough"
        )]
        let meters = |(x, y): Point| [x as f32 / 100.0, y as f32 / 100.0];
        loops.push(walk.into_iter().map(meters).collect());
    }
    loops
}

impl Outline {
    /// For the page: for each layer, ground then obstacles, the number of loops, then each loop as its number of
    /// points and their coordinates. All little-endian, `u32` for numbers and `f32` for coordinates.
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        let number = |n: usize| u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes();
        for layer in [&self.ground, &self.obstacles] {
            bytes.extend(number(layer.len()));
            for points in layer {
                bytes.extend(number(points.len()));
                for coordinate in points.iter().flatten() {
                    bytes.extend(coordinate.to_le_bytes());
                }
            }
        }
        bytes
    }
}
