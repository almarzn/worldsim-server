//! Slow and direct, so that tests can trust it.

use std::{cmp::Reverse, collections::BinaryHeap};

use rapier3d::math::Vector;
use worldsim_core::Vec3;

use super::{Agent, BuildError, NoPath, Paths, REACH};
use crate::{
    Geometry, Solid,
    collisions::{OVERLAP, crossing, inside, nearest_point, normal},
    convert::{float, floor, is_finite, vec3, vector},
};

/// [`Paths`] on a square grid: the shortest way from cell to cell, then straightened.
///
/// Building it costs one test per cell and per triangle, so keep the geometry small.
pub struct GridPaths {
    cell: f32,
    step: f32,
    /// The south-west corner, in cells.
    corner: (i32, i32),
    columns: i32,
    /// For each cell, row by row, the heights where an agent can stand on its center.
    floors: Vec<Vec<f32>>,
}

/// A cell, and one of its floors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Node {
    cell: usize,
    floor: usize,
}

impl GridPaths {
    pub fn new(geometry: &Geometry, agent: &Agent) -> Result<Self, BuildError> {
        agent.check()?;
        let cell = agent.radius / 2.0;
        let ground: Vec<_> = geometry.ground.iter_corners().collect();
        let obstacles: Vec<_> = geometry
            .obstacles
            .iter()
            .map(|solid| (solid, solid.mesh().bounds()))
            .collect();
        let (low, high) = geometry.ground.bounds();
        if ground.is_empty() {
            return Ok(Self {
                cell,
                step: agent.step,
                corner: (0, 0),
                columns: 0,
                floors: Vec::new(),
            });
        }
        let corner = (floor(low.x / cell), floor(low.y / cell));
        let columns = floor(high.x / cell) - corner.0 + 1;
        let rows = floor(high.y / cell) - corner.1 + 1;
        let floors = (0..rows)
            .flat_map(|row| (0..columns).map(move |column| (column, row)))
            .map(|(column, row)| {
                let x = (float(corner.0 + column) + 0.5) * cell;
                let y = (float(corner.1 + row) + 0.5) * cell;
                floors_at(&obstacles, &ground, agent, x, y)
            })
            .collect();
        Ok(Self {
            cell,
            step: agent.step,
            corner,
            columns,
            floors,
        })
    }

    fn cell_at(&self, x: f32, y: f32) -> Option<usize> {
        let column = floor(x / self.cell).saturating_sub(self.corner.0);
        let row = floor(y / self.cell).saturating_sub(self.corner.1);
        self.cell_number(column, row)
    }

    fn cell_number(&self, column: i32, row: i32) -> Option<usize> {
        let inside = (0..self.columns).contains(&column) && row >= 0;
        let number = usize::try_from(row.checked_mul(self.columns)? + column).ok()?;
        (inside && number < self.floors.len()).then_some(number)
    }

    fn position(&self, node: Node) -> Vector {
        let number = i32::try_from(node.cell).unwrap_or(i32::MAX);
        let (column, row) = (number % self.columns, number / self.columns);
        Vector::new(
            (float(self.corner.0 + column) + 0.5) * self.cell,
            (float(self.corner.1 + row) + 0.5) * self.cell,
            self.floors[node.cell][node.floor],
        )
    }

    /// The floor of `cell` that a walker at height `z` steps on.
    fn floor_near(&self, cell: usize, z: f32) -> Option<Node> {
        let floors = &self.floors[cell];
        (0..floors.len())
            .min_by(|&a, &b| (floors[a] - z).abs().total_cmp(&(floors[b] - z).abs()))
            .filter(|&floor| (floors[floor] - z).abs() <= self.step)
            .map(|floor| Node { cell, floor })
    }

    fn nearest(&self, point: Vec3) -> Option<Node> {
        if !is_finite(point) {
            return None;
        }
        let point = vector(point);
        (0..self.floors.len())
            .flat_map(|cell| (0..self.floors[cell].len()).map(move |floor| Node { cell, floor }))
            .map(|node| (node, self.position(node) - point))
            .filter(|(_, gap)| gap.truncate().length() <= REACH && gap.z.abs() <= REACH)
            .min_by(|a, b| a.1.length().total_cmp(&b.1.length()))
            .map(|(node, _)| node)
    }

    fn neighbors(&self, node: Node) -> impl Iterator<Item = Node> + '_ {
        let here = self.position(node);
        let at = move |east: i32, north: i32| {
            let cell = self.cell_at(
                here.x + float(east) * self.cell,
                here.y + float(north) * self.cell,
            )?;
            self.floor_near(cell, here.z)
        };
        [
            (1, 0),
            (1, 1),
            (0, 1),
            (-1, 1),
            (-1, 0),
            (-1, -1),
            (0, -1),
            (1, -1),
        ]
        .into_iter()
        .filter_map(move |(east, north)| {
            // A diagonal move cuts no corner.
            at(east, 0).and(at(0, north)).and(at(east, north))
        })
    }

    /// Whether a walker can go straight from one node to the other.
    fn straight(&self, from: Node, to: Node) -> bool {
        let (start, end) = (self.position(from), self.position(to));
        let way = end - start;
        let samples = floor(way.truncate().length() / self.cell * 4.0) + 1;
        let mut z = start.z;
        for sample in 1..=samples {
            let point = start + way * (float(sample) / float(samples));
            let Some(node) = self
                .cell_at(point.x, point.y)
                .and_then(|cell| self.floor_near(cell, z))
            else {
                return false;
            };
            z = self.floors[node.cell][node.floor];
        }
        (z - end.z).abs() <= self.step
    }

    /// Dijkstra's algorithm.
    fn shortest(&self, start: Node, end: Node) -> Option<Vec<Node>> {
        let mut best: Vec<Vec<(f32, Option<Node>)>> = self
            .floors
            .iter()
            .map(|floors| vec![(f32::INFINITY, None); floors.len()])
            .collect();
        best[start.cell][start.floor] = (0.0, None);
        let mut open = BinaryHeap::from([Reverse((Cost(0.0), start))]);
        while let Some(Reverse((Cost(cost), node))) = open.pop() {
            if node == end {
                let mut nodes = vec![end];
                let mut last = end;
                while let (_, Some(previous)) = best[last.cell][last.floor] {
                    nodes.push(previous);
                    last = previous;
                }
                nodes.reverse();
                return Some(nodes);
            }
            if cost > best[node.cell][node.floor].0 {
                continue;
            }
            for next in self.neighbors(node) {
                let cost = cost + self.position(node).distance(self.position(next));
                let known = &mut best[next.cell][next.floor];
                if cost < known.0 {
                    *known = (cost, Some(node));
                    open.push(Reverse((Cost(cost), next)));
                }
            }
        }
        None
    }
}

impl Paths for GridPaths {
    fn path(&self, from: Vec3, to: Vec3) -> Result<Vec<Vec3>, NoPath> {
        let start = self.nearest(from).ok_or(NoPath::StartOffGround)?;
        let end = self.nearest(to).ok_or(NoPath::EndOffGround)?;
        let nodes = self.shortest(start, end).ok_or(NoPath::Unreachable)?;
        let mut turns = vec![start];
        let mut here = 0;
        while here + 1 < nodes.len() {
            here = (here + 1..nodes.len())
                .rev()
                .find(|&next| self.straight(nodes[here], nodes[next]))
                .unwrap_or(here + 1);
            turns.push(nodes[here]);
        }
        Ok(turns
            .into_iter()
            .map(|node| vec3(self.position(node)))
            .collect())
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Cost(f32);

impl Eq for Cost {}

impl PartialOrd for Cost {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Cost {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

/// The heights where `agent` can stand at `x`, `y`.
fn floors_at(
    obstacles: &[(&Solid, (Vector, Vector))],
    ground: &[[Vector; 3]],
    agent: &Agent,
    x: f32,
    y: f32,
) -> Vec<f32> {
    let up = Vector::Z;
    let below = Vector::new(x, y, 0.0);
    let near: Vec<&Solid> = obstacles
        .iter()
        .filter(|(_, (low, high))| {
            (low.x - agent.radius..high.x + agent.radius).contains(&x)
                && (low.y - agent.radius..high.y + agent.radius).contains(&y)
        })
        .map(|(solid, _)| *solid)
        .collect();
    // Heights of the ground here, and whether it is flat enough to stand.
    let mut surfaces: Vec<(f32, bool)> = ground
        .iter()
        .filter_map(|&corners| {
            let normal = normal(corners);
            let z = height_on(corners, x, y)?;
            Some((z, normal.dot(up).abs() >= agent.slope.cos()))
        })
        .collect();
    surfaces.sort_by(|a, b| a.0.total_cmp(&b.0));
    surfaces.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-3 && a.1 == b.1);
    surfaces
        .iter()
        .filter(|(z, gentle)| {
            let (feet, head) = (z + agent.step, z + agent.height);
            let headroom = !surfaces
                .iter()
                .any(|(other, _)| (z + 1e-3..head).contains(other));
            *gentle
                && headroom
                && !near
                    .iter()
                    .any(|solid| blocks(solid, below, agent.radius, feet, head))
        })
        .map(|(z, _)| *z)
        .collect()
}

/// The height of a triangle above `x`, `y`.
fn height_on(corners: [Vector; 3], x: f32, y: f32) -> Option<f32> {
    let low = corners
        .iter()
        .map(|corner| corner.z)
        .fold(f32::INFINITY, f32::min)
        - 1.0;
    let high = corners
        .iter()
        .map(|corner| corner.z)
        .fold(f32::NEG_INFINITY, f32::max)
        + 1.0;
    let share = crossing(
        corners,
        Vector::new(x, y, low),
        Vector::new(0.0, 0.0, high - low),
        OVERLAP,
    )?;
    Some(low + share * (high - low))
}

/// Whether `solid` enters a vertical cylinder, between two heights.
fn blocks(solid: &Solid, axis: Vector, radius: f32, feet: f32, head: f32) -> bool {
    let near = solid.mesh().iter_corners().any(|corners| {
        let slice = above(&above(&corners, feet, 1.0), -head, -1.0);
        let flat: Vec<Vector> = slice.iter().map(|corner| corner.with_z(0.0)).collect();
        let flat_axis = axis.with_z(0.0);
        (1..flat.len().max(1)).any(|i| {
            let triangle = [flat[0], flat[i], flat[(i + 1) % flat.len()]];
            nearest_point(triangle, flat_axis).distance(flat_axis) < radius
        })
    });
    near || inside(solid, axis.with_z(f32::midpoint(feet, head)))
}

/// The part of a convex polygon where `side * z >= limit`.
fn above(polygon: &[Vector], limit: f32, side: f32) -> Vec<Vector> {
    let height = |corner: Vector| corner.z * side - limit;
    let mut kept = Vec::new();
    for (i, &corner) in polygon.iter().enumerate() {
        let next = polygon[(i + 1) % polygon.len()];
        if height(corner) >= 0.0 {
            kept.push(corner);
        }
        if (height(corner) >= 0.0) != (height(next) >= 0.0) {
            let share = height(corner) / (height(corner) - height(next));
            kept.push(corner.lerp(next, share));
        }
    }
    kept
}
