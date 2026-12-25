use std::thread;

use rapier3d::math::Vector;

use super::{
    Grid, Link, Navmesh, Polygon,
    search::turn,
    tile::{self, Beyond, CELLS, Place, Scale, Side, TilePolygon},
};
use crate::{Agent, BuildError, Geometry, collisions::holds, convert::floor};

/// A tile that is built, but not linked to the others.
struct Tile {
    place: Place,
    /// `None` for the ground inside an obstacle, which Recast finds because it only sees surfaces.
    polygons: Vec<Option<TilePolygon>>,
}

pub(super) fn build(geometry: &Geometry, agent: &Agent) -> Result<Navmesh, BuildError> {
    agent.check()?;
    let scale = Scale::new(agent)?;
    let ground: Vec<[Vector; 3]> = geometry.ground.iter_corners().collect();
    let grid = grid_over(&ground, scale)?;
    let ground_in = sort_into_tiles(grid, 0.0, ground.iter().map(|corners| bounds(corners)));
    let solid_bounds: Vec<_> = geometry
        .obstacles
        .iter()
        .map(|solid| solid.mesh().bounds())
        .collect();
    let site = Site {
        geometry,
        agent,
        scale,
        grid,
        ground_near: sort_into_tiles(
            grid,
            scale.margin(),
            ground.iter().map(|corners| bounds(corners)),
        ),
        obstacles_near: sort_into_tiles(grid, scale.margin(), solid_bounds.iter().copied()),
        bounds: solid_bounds,
        ground: &ground,
    };
    let tiles = site.tiles()?;
    let mut navmesh = assemble(grid, scale, &tiles, *agent);
    navmesh.ground = ground;
    navmesh.ground_in = ground_in;
    Ok(navmesh)
}

fn bounds(points: &[Vector]) -> (Vector, Vector) {
    points.iter().fold(
        (Vector::INFINITY, Vector::NEG_INFINITY),
        |(low, high), &point| (low.min(point), high.max(point)),
    )
}

fn grid_over(ground: &[[Vector; 3]], scale: Scale) -> Result<Grid, BuildError> {
    let tile = f32::from(CELLS) * scale.cell;
    if ground.is_empty() {
        return Ok(Grid {
            tile,
            ..Grid::default()
        });
    }
    let (low, high) = bounds(ground.as_flattened());
    let (west, south) = (floor(low.x / tile), floor(low.y / tile));
    let columns = floor(high.x / tile) - west + 1;
    let rows = floor(high.y / tile) - south + 1;
    columns.checked_mul(rows).ok_or(BuildError::TooManyTiles)?;
    Ok(Grid {
        tile,
        west,
        south,
        columns,
        rows,
    })
}

/// For each tile, the numbers of the shapes within `margin` of it.
fn sort_into_tiles(
    grid: Grid,
    margin: f32,
    shapes: impl Iterator<Item = (Vector, Vector)>,
) -> Vec<Vec<u32>> {
    let mut tiles = vec![Vec::new(); usize::try_from(grid.len()).unwrap_or(0)];
    let margin = Vector::splat(margin);
    for ((low, high), number) in shapes.zip(0..) {
        for tile in grid.touched(low - margin, high + margin) {
            tiles[tile].push(number);
        }
    }
    tiles
}

/// What it takes to build any tile.
struct Site<'a> {
    geometry: &'a Geometry,
    agent: &'a Agent,
    scale: Scale,
    grid: Grid,
    ground: &'a [[Vector; 3]],
    ground_near: Vec<Vec<u32>>,
    obstacles_near: Vec<Vec<u32>>,
    /// The lowest and highest coordinates of each obstacle.
    bounds: Vec<(Vector, Vector)>,
}

impl Site<'_> {
    /// Every tile, in the order of the grid, whatever the number of threads.
    fn tiles(&self) -> Result<Vec<Tile>, BuildError> {
        let numbers = 0..self.grid.len();
        let threads = thread::available_parallelism().map_or(1, usize::from);
        let mut shares: Vec<_> = thread::scope(|scope| {
            let workers: Vec<_> = (0..threads)
                .map(|worker| {
                    let share = numbers.clone().skip(worker).step_by(threads);
                    scope.spawn(move || share.map(|number| self.tile(number)).collect::<Vec<_>>())
                })
                .collect();
            workers
                .into_iter()
                .map(|worker| match worker.join() {
                    Ok(tiles) => tiles.into_iter(),
                    Err(panic) => std::panic::resume_unwind(panic),
                })
                .collect()
        });
        numbers
            .zip((0..threads).cycle())
            .filter_map(|(_, worker)| shares[worker].next())
            .collect()
    }

    fn tile(&self, number: i32) -> Result<Tile, BuildError> {
        let tile = usize::try_from(number).unwrap_or(0);
        let ground: Vec<_> = self.ground_near[tile]
            .iter()
            .map(|&triangle| self.ground[triangle as usize])
            .collect();
        let mut place = Place {
            east: self.grid.west + number % self.grid.columns,
            north: self.grid.south + number / self.grid.columns,
            bottom: 0,
        };
        if ground.is_empty() {
            return Ok(Tile {
                place,
                polygons: Vec::new(),
            });
        }
        let (low, high) = bounds(ground.as_flattened());
        place.bottom = floor(low.z / self.scale.cell_height) - 2;
        let top = high.z + self.agent.height + 2.0 * self.scale.cell_height;
        let near = &self.obstacles_near[tile];
        let obstacles: Vec<_> = near
            .iter()
            .flat_map(|&obstacle| {
                self.geometry.obstacles[obstacle as usize]
                    .mesh()
                    .iter_corners()
            })
            .collect();
        let polygons = tile::polygons(
            self.scale,
            place,
            self.agent.slope,
            &ground,
            &obstacles,
            top,
        )?
        .into_iter()
        .map(|polygon| (!self.blocked(place, near, &polygon)).then_some(polygon))
        .collect();
        Ok(Tile { place, polygons })
    }

    /// Whether a polygon is inside an obstacle.
    fn blocked(&self, place: Place, near: &[u32], polygon: &TilePolygon) -> bool {
        let corners: Vec<_> = polygon
            .corners
            .iter()
            .map(|&corner| place.to_world(self.scale, corner))
            .collect();
        let above_step = f32::midpoint(self.agent.step, self.agent.height);
        let body = middle(&corners) + Vector::Z * above_step;
        near.iter().any(|&obstacle| {
            let (low, high) = self.bounds[obstacle as usize];
            low.cmple(body).all()
                && body.cmple(high).all()
                && holds(
                    self.geometry.obstacles[obstacle as usize]
                        .mesh()
                        .iter_corners(),
                    body,
                )
        })
    }
}

fn middle(corners: &[Vector]) -> Vector {
    let count = u16::try_from(corners.len()).unwrap_or(u16::MAX);
    corners.iter().copied().sum::<Vector>() / f32::from(count)
}

/// An edge on the border of a tile.
struct Doorstep {
    polygon: u32,
    side: Side,
    /// Where it starts and ends along the border, in cells from the west or from the south.
    from: u16,
    to: u16,
    /// Heights at both ends.
    from_z: f32,
    to_z: f32,
}

impl Doorstep {
    fn new(place: Place, scale: Scale, polygon: u32, side: Side, ends: [[u16; 3]; 2]) -> Self {
        let mut ends = ends.map(|corner| {
            let along = match side {
                Side::West | Side::East => CELLS - corner[2],
                Side::South | Side::North => corner[0],
            };
            (along, place.to_world(scale, corner).z)
        });
        ends.sort_by_key(|&(along, _)| along);
        let [(from, from_z), (to, to_z)] = ends;
        Self {
            polygon,
            side,
            from,
            to,
            from_z,
            to_z,
        }
    }

    fn height_at(&self, along: u16) -> f32 {
        let share = f32::from(along - self.from) / f32::from(self.to - self.from);
        self.from_z + (self.to_z - self.from_z) * share
    }
}

/// Numbers the polygons of all the tiles and links them.
fn assemble(grid: Grid, scale: Scale, tiles: &[Tile], agent: Agent) -> Navmesh {
    let mut navmesh = Navmesh {
        agent,
        grid,
        first_polygons: vec![0],
        polygons: Vec::new(),
        corners: Vec::new(),
        links: Vec::new(),
        ground: Vec::new(),
        ground_in: Vec::new(),
    };
    // Each link with the polygon that it leaves.
    let mut links: Vec<(u32, Link)> = Vec::new();
    let mut doorsteps: Vec<Vec<Doorstep>> = Vec::with_capacity(tiles.len());
    for tile in tiles {
        let mut next = number(navmesh.polygons.len());
        let numbers: Vec<Option<u32>> = tile
            .polygons
            .iter()
            .map(|polygon| {
                let kept = polygon.as_ref().map(|_| next);
                next += u32::from(kept.is_some());
                kept
            })
            .collect();
        let mut on_border = Vec::new();
        for (polygon, here) in tile.polygons.iter().flatten().zip(numbers.iter().flatten()) {
            let corners: Vec<_> = polygon
                .corners
                .iter()
                .map(|&corner| tile.place.to_world(scale, corner))
                .collect();
            let middle = middle(&corners);
            for (i, &beyond) in polygon.beyond.iter().enumerate() {
                let after = (i + 1) % corners.len();
                match beyond {
                    Beyond::Nothing => {}
                    Beyond::Polygon(other) => {
                        if let Some(to) = numbers[usize::from(other)] {
                            links.push((*here, link(middle, to, corners[i], corners[after])));
                        }
                    }
                    Beyond::Border(side) => on_border.push(Doorstep::new(
                        tile.place,
                        scale,
                        *here,
                        side,
                        [polygon.corners[i], polygon.corners[after]],
                    )),
                }
            }
            navmesh.polygons.push(Polygon {
                first_corner: number(navmesh.corners.len()),
                first_link: 0,
                island: 0,
            });
            navmesh.corners.extend(corners);
        }
        navmesh.first_polygons.push(number(navmesh.polygons.len()));
        doorsteps.push(on_border);
    }

    let tolerance = agent.step + scale.cell_height;
    let columns = usize::try_from(grid.columns).unwrap_or(0);
    for (here, tile) in tiles.iter().enumerate() {
        if (here + 1) % columns != 0 {
            let sides = (Side::East, Side::West);
            join(
                scale,
                tile.place,
                sides,
                &doorsteps[here],
                &doorsteps[here + 1],
                tolerance,
                &mut links,
            );
        }
        if let Some(north) = doorsteps.get(here + columns) {
            let sides = (Side::North, Side::South);
            join(
                scale,
                tile.place,
                sides,
                &doorsteps[here],
                north,
                tolerance,
                &mut links,
            );
        }
    }

    links.sort_by_key(|&(from, _)| from);
    let mut islands = Islands::new(navmesh.polygons.len());
    for (from, link) in &links {
        islands.merge(*from, link.to);
    }
    let mut first_link = 0;
    for (polygon, here) in navmesh.polygons.iter_mut().zip(0..) {
        first_link += links[first_link..].partition_point(|&(from, _)| from < here);
        polygon.first_link = number(first_link);
        polygon.island = islands.root(here);
    }
    navmesh.links = links.into_iter().map(|(_, link)| link).collect();
    navmesh
}

/// The link out of the polygon around `middle`, through the edge from `a` to `b`.
fn link(middle: Vector, to: u32, a: Vector, b: Vector) -> Link {
    let (left, right) = if turn(a, b, middle) > 0.0 {
        (b, a)
    } else {
        (a, b)
    };
    Link { to, left, right }
}

/// Links the polygons on both sides of a border, where their edges overlap at the same height.
fn join(
    scale: Scale,
    place: Place,
    sides: (Side, Side),
    here: &[Doorstep],
    there: &[Doorstep],
    tolerance: f32,
    links: &mut Vec<(u32, Link)>,
) {
    for ours in here.iter().filter(|doorstep| doorstep.side == sides.0) {
        for theirs in there.iter().filter(|doorstep| doorstep.side == sides.1) {
            let (from, to) = (ours.from.max(theirs.from), ours.to.min(theirs.to));
            if from >= to {
                continue;
            }
            let level =
                |along| (ours.height_at(along) - theirs.height_at(along)).abs() <= tolerance;
            if !(level(from) && level(to)) {
                continue;
            }
            let point = |along| {
                let corner = match sides.0 {
                    Side::West | Side::East => [CELLS, 0, CELLS - along],
                    Side::South | Side::North => [along, 0, 0],
                };
                place.to_world(scale, corner).with_z(ours.height_at(along))
            };
            let (start, end) = (point(from), point(to));
            // From south to north, east is on the right. From west to east, north is on the left.
            let (left, right) = if sides.0 == Side::East {
                (end, start)
            } else {
                (start, end)
            };
            links.push((
                ours.polygon,
                Link {
                    to: theirs.polygon,
                    left,
                    right,
                },
            ));
            links.push((
                theirs.polygon,
                Link {
                    to: ours.polygon,
                    left: right,
                    right: left,
                },
            ));
        }
    }
}

/// Which polygons can reach each other.
struct Islands(Vec<u32>);

impl Islands {
    fn new(count: usize) -> Self {
        Self((0..number(count)).collect())
    }

    fn root(&mut self, mut polygon: u32) -> u32 {
        while self.0[polygon as usize] != polygon {
            let parent = self.0[polygon as usize];
            self.0[polygon as usize] = self.0[parent as usize];
            polygon = parent;
        }
        polygon
    }

    fn merge(&mut self, a: u32, b: u32) {
        let (a, b) = (self.root(a), self.root(b));
        self.0[a.max(b) as usize] = a.min(b);
    }
}

fn number(length: usize) -> u32 {
    // More polygons than this do not fit in memory.
    u32::try_from(length).unwrap_or(u32::MAX)
}
