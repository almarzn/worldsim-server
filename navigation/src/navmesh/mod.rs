//! [`Paths`] on a navigation mesh.
//!
//! The ground is cut into square tiles, aligned on the origin of the map. Recast turns each
//! one into convex polygons, and [`build`] links them across the borders. A search then goes
//! from polygon to polygon.

mod build;
mod search;
mod store;
mod tile;

use rapier3d::math::Vector;
use worldsim_core::Vec3;

use crate::{Agent, BuildError, Geometry, NoPath, Paths, REACH, convert, convert::vector};

/// The ground that one kind of [`Agent`] can walk on.
pub struct Navmesh {
    agent: Agent,
    grid: Grid,
    /// The first polygon of each tile, then the number of polygons.
    first_polygons: Vec<u32>,
    polygons: Vec<Polygon>,
    corners: Vec<Vector>,
    links: Vec<Link>,
    ground: Vec<[Vector; 3]>,
    /// For each tile, its triangles in `ground`.
    ground_in: Vec<Vec<u32>>,
}

/// The tiles, row by row from the south-west.
#[derive(Clone, Copy, Debug, Default)]
struct Grid {
    /// Meters.
    tile: f32,
    west: i32,
    south: i32,
    columns: i32,
    rows: i32,
}

/// Convex, and with nothing in the way: two of its points can see each other.
struct Polygon {
    /// Where its corners and its links start in the [`Navmesh`]. They end where the next ones start.
    first_corner: u32,
    first_link: u32,
    /// Two polygons have the same island when a path joins them.
    island: u32,
}

/// The part of an edge that leads to another polygon.
#[derive(Clone, Copy)]
struct Link {
    to: u32,
    left: Vector,
    right: Vector,
}

impl Grid {
    fn tile_at(&self, x: f32, y: f32) -> (i32, i32) {
        (
            convert::floor(x / self.tile).saturating_sub(self.west),
            convert::floor(y / self.tile).saturating_sub(self.south),
        )
    }

    fn number(&self, column: i32, row: i32) -> Option<usize> {
        let inside = (0..self.columns).contains(&column) && (0..self.rows).contains(&row);
        inside.then(|| usize::try_from(row * self.columns + column).ok())?
    }

    fn len(&self) -> i32 {
        self.columns * self.rows
    }

    /// The tiles that a rectangle touches.
    fn touched(&self, low: Vector, high: Vector) -> impl Iterator<Item = usize> + use<> {
        let grid = *self;
        let (west, south) = self.tile_at(low.x, low.y);
        let (east, north) = self.tile_at(high.x, high.y);
        (south.max(0)..=north.min(self.rows - 1)).flat_map(move |row| {
            (west.max(0)..=east.min(grid.columns - 1))
                .filter_map(move |column| grid.number(column, row))
        })
    }
}

impl Navmesh {
    pub fn new(geometry: &Geometry, agent: &Agent) -> Result<Self, BuildError> {
        build::build(geometry, agent)
    }

    /// Who it was built for.
    pub fn agent(&self) -> Agent {
        self.agent
    }

    pub fn polygon_count(&self) -> usize {
        self.polygons.len()
    }

    pub fn tile_count(&self) -> usize {
        self.ground_in.len()
    }

    /// Bytes on the heap.
    pub fn memory(&self) -> usize {
        size_of_val(&*self.first_polygons)
            + size_of_val(&*self.polygons)
            + size_of_val(&*self.corners)
            + size_of_val(&*self.links)
            + size_of_val(&*self.ground)
            + size_of_val(&*self.ground_in)
            + self
                .ground_in
                .iter()
                .map(|triangles| size_of_val(&**triangles))
                .sum::<usize>()
    }

    fn corners_of(&self, polygon: u32) -> &[Vector] {
        let polygon = polygon as usize;
        let end = self
            .polygons
            .get(polygon + 1)
            .map_or(self.corners.len(), |next| next.first_corner as usize);
        &self.corners[self.polygons[polygon].first_corner as usize..end]
    }

    fn links_of(&self, polygon: u32) -> &[Link] {
        let polygon = polygon as usize;
        let end = self
            .polygons
            .get(polygon + 1)
            .map_or(self.links.len(), |next| next.first_link as usize);
        &self.links[self.polygons[polygon].first_link as usize..end]
    }

    /// The walkable point nearest to `point`, and its polygon.
    fn locate(&self, point: Vec3) -> Option<(u32, Vector)> {
        if !convert::is_finite(point) {
            return None;
        }
        let point = vector(point);
        let reach = Vector::splat(REACH);
        self.grid
            .touched(point - reach, point + reach)
            .flat_map(|tile| self.first_polygons[tile]..self.first_polygons[tile + 1])
            .map(|polygon| (polygon, nearest_in(self.corners_of(polygon), point)))
            .filter(|(_, nearest)| nearest.truncate().distance(point.truncate()) <= REACH)
            .map(|(polygon, nearest)| (polygon, self.on_ground(nearest)))
            .filter(|(_, nearest)| (nearest.z - point.z).abs() <= REACH)
            .min_by(|a, b| a.1.distance(point).total_cmp(&b.1.distance(point)))
    }

    /// `point`, moved up or down to the ground.
    ///
    /// The polygons only follow the ground roughly.
    fn on_ground(&self, point: Vector) -> Vector {
        let (column, row) = self.grid.tile_at(point.x, point.y);
        let Some(tile) = self.grid.number(column, row) else {
            return point;
        };
        self.ground_in[tile]
            .iter()
            .filter_map(|&triangle| height_on(&self.ground[triangle as usize], point))
            .min_by(|a, b| (a - point.z).abs().total_cmp(&(b - point.z).abs()))
            .map_or(point, |z| point.with_z(z))
    }
}

impl Paths for Navmesh {
    fn path(&self, from: Vec3, to: Vec3) -> Result<Vec<Vec3>, NoPath> {
        let start = self.locate(from).ok_or(NoPath::StartOffGround)?;
        let end = self.locate(to).ok_or(NoPath::EndOffGround)?;
        let portals = self.corridor(start, end).ok_or(NoPath::Unreachable)?;
        Ok(search::pull(start.1, &portals, end.1)
            .into_iter()
            .map(|turn| convert::vec3(self.on_ground(turn)))
            .collect())
    }

    fn end(&self, from: Vec3, to: Vec3) -> Result<Vec3, NoPath> {
        let start = self.locate(from).ok_or(NoPath::StartOffGround)?;
        let end = self.locate(to).ok_or(NoPath::EndOffGround)?;
        let island = |polygon: u32| self.polygons[polygon as usize].island;
        if island(start.0) == island(end.0) {
            Ok(convert::vec3(self.on_ground(end.1)))
        } else {
            Err(NoPath::Unreachable)
        }
    }
}

/// The height of a triangle above `point`, if it is above or below it.
fn height_on(&[a, b, c]: &[Vector; 3], point: Vector) -> Option<f32> {
    let area = search::turn(a, b, c);
    if area == 0.0 {
        return None;
    }
    let shares = [
        search::turn(b, c, point) / area,
        search::turn(c, a, point) / area,
        search::turn(a, b, point) / area,
    ];
    // Slightly wider, so that no point falls between two triangles.
    shares
        .iter()
        .all(|share| *share >= -1e-4)
        .then(|| a.z * shares[0] + b.z * shares[1] + c.z * shares[2])
}

/// The point of a convex polygon nearest to `point` on the map. The corners turn clockwise or
/// counterclockwise.
fn nearest_in(corners: &[Vector], point: Vector) -> Vector {
    let mut fan = (2..corners.len()).map(|i| [corners[0], corners[i - 1], corners[i]]);
    if let Some(z) = fan.find_map(|triangle| height_on(&triangle, point)) {
        return point.with_z(z);
    }
    let mut nearest = corners[0];
    for (i, &start) in corners.iter().enumerate() {
        let end = corners[(i + 1) % corners.len()];
        let candidate = search::nearest_on(start, end, point);
        let gap = |p: Vector| p.truncate().distance_squared(point.truncate());
        if gap(candidate) < gap(nearest) {
            nearest = candidate;
        }
    }
    nearest
}
