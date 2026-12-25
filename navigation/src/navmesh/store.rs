//! A [`Navmesh`] in a world file.
//!
//! The triangles of the ground are not stored: they are those of the geometry in the same file.
//! What is read is checked for all that a search relies on.

use rapier3d::math::Vector;

use super::{Grid, Link, Navmesh, Polygon};
use crate::{
    Agent, MAX_COORDINATE, Mesh, ReadError, WriteError,
    world::codec::{POINT, Reader, Writer, point, word},
};

const POLYGON: usize = 3 * 4;
const LINK: usize = 4 + 2 * POINT;

impl Navmesh {
    /// Whether it was built over this ground.
    pub(crate) fn covers(&self, ground: &Mesh) -> bool {
        self.ground.len() == ground.triangles().len()
            && ground.iter_corners().eq(self.ground.iter().copied())
    }

    pub(crate) fn write(&self, out: &mut Writer) -> Result<(), WriteError> {
        let Agent {
            radius,
            height,
            step,
            slope,
        } = self.agent;
        for size in [radius, height, step, slope, self.grid.tile] {
            out.f32(size);
        }
        let Grid {
            west,
            south,
            columns,
            rows,
            ..
        } = self.grid;
        for number in [west, south, columns, rows] {
            out.i32(number);
        }
        out.length(self.first_polygons.len())?;
        for &first in &self.first_polygons {
            out.u32(first);
        }
        out.length(self.polygons.len())?;
        for polygon in &self.polygons {
            out.u32(polygon.first_corner);
            out.u32(polygon.first_link);
            out.u32(polygon.island);
        }
        out.length(self.corners.len())?;
        for &corner in &self.corners {
            out.point(corner);
        }
        out.length(self.links.len())?;
        for link in &self.links {
            out.u32(link.to);
            out.point(link.left);
            out.point(link.right);
        }
        out.length(self.ground_in.len())?;
        for triangles in &self.ground_in {
            out.length(triangles.len())?;
            for &triangle in triangles {
                out.u32(triangle);
            }
        }
        Ok(())
    }

    pub(crate) fn read(input: &mut Reader, ground: &Mesh) -> Result<Self, ReadError> {
        let agent = Agent {
            radius: input.f32()?,
            height: input.f32()?,
            step: input.f32()?,
            slope: input.f32()?,
        };
        agent
            .check()
            .map_err(|_| ReadError::Invalid("the size of the walker makes no sense"))?;
        let grid = read_grid(input)?;
        let tiles = usize::try_from(grid.len()).unwrap_or(0);

        let first_polygons: Vec<u32> = input
            .records()?
            .iter()
            .map(|&first| u32::from_le_bytes(first))
            .collect();
        let polygons: Vec<Polygon> = input
            .records::<POLYGON>()?
            .iter()
            .map(|record| Polygon {
                first_corner: u32::from_le_bytes(word(record, 0)),
                first_link: u32::from_le_bytes(word(record, 1)),
                island: u32::from_le_bytes(word(record, 2)),
            })
            .collect();
        let corners: Vec<Vector> = input
            .records::<POINT>()?
            .iter()
            .map(|record| point(record, 0))
            .collect();
        let links: Vec<Link> = input
            .records::<LINK>()?
            .iter()
            .map(|record| Link {
                to: u32::from_le_bytes(word(record, 0)),
                left: point(record, 1),
                right: point(record, 4),
            })
            .collect();
        // Each list of triangles takes 4 bytes at least.
        if input.length(4)? != tiles {
            return Err(ReadError::Invalid("a tile has no list of ground"));
        }
        let mut ground_in = Vec::with_capacity(tiles);
        for _ in 0..tiles {
            let triangles: Vec<u32> = input
                .records()?
                .iter()
                .map(|&triangle| u32::from_le_bytes(triangle))
                .collect();
            if triangles
                .iter()
                .any(|&triangle| triangle as usize >= ground.triangles().len())
            {
                return Err(ReadError::Invalid("a tile uses ground that does not exist"));
            }
            ground_in.push(triangles);
        }

        let navmesh = Self {
            agent,
            grid,
            first_polygons,
            polygons,
            corners,
            links,
            ground: ground.iter_corners().collect(),
            ground_in,
        };
        navmesh.check(tiles)?;
        Ok(navmesh)
    }

    /// Everything that a search takes for granted about the numbers.
    fn check(&self, tiles: usize) -> Result<(), ReadError> {
        let refuse = |sound: bool, what| {
            if sound {
                Ok(())
            } else {
                Err(ReadError::Invalid(what))
            }
        };
        let count = self.polygons.len();
        let firsts = &self.first_polygons;
        refuse(
            firsts.len() == tiles + 1
                && firsts.first() == Some(&0)
                && firsts.last().is_some_and(|&last| last as usize == count)
                && firsts.is_sorted(),
            "the tiles do not split the polygons",
        )?;
        // A polygon ends where the next one starts, and has 3 corners or more.
        let corner_ends = self
            .polygons
            .iter()
            .skip(1)
            .map(|next| next.first_corner)
            .chain(u32::try_from(self.corners.len()).ok());
        refuse(
            self.polygons.iter().zip(corner_ends).all(|(polygon, end)| {
                end.checked_sub(polygon.first_corner)
                    .is_some_and(|c| c >= 3)
                    && end as usize <= self.corners.len()
            }),
            "a polygon has no shape",
        )?;
        refuse(
            self.polygons.is_sorted_by_key(|polygon| polygon.first_link)
                && self
                    .polygons
                    .last()
                    .is_none_or(|last| last.first_link as usize <= self.links.len()),
            "the links are not shared out between the polygons",
        )?;
        refuse(
            self.links.iter().all(|link| (link.to as usize) < count),
            "a link leads to a polygon that does not exist",
        )?;
        // The tiles reach a little past the ground, which stops at `MAX_COORDINATE`.
        // A coordinate that is not a number fails this. A search would never end on one.
        let reach = Vector::splat(2.0 * MAX_COORDINATE);
        let near = |point: &Vector| point.abs().cmple(reach).all();
        refuse(
            self.corners.iter().all(near)
                && self
                    .links
                    .iter()
                    .all(|link| near(&link.left) && near(&link.right)),
            "a point is out of range",
        )
    }
}

fn read_grid(input: &mut Reader) -> Result<Grid, ReadError> {
    let grid = Grid {
        tile: input.f32()?,
        west: input.i32()?,
        south: input.i32()?,
        columns: input.i32()?,
        rows: input.i32()?,
    };
    // With columns and no rows, or the reverse, a search would go over all of them for nothing.
    let sound = grid.tile.is_finite()
        && grid.tile > 0.0
        && grid.columns >= 0
        && grid.rows >= 0
        && (grid.columns == 0) == (grid.rows == 0)
        && grid.columns.checked_mul(grid.rows).is_some();
    if sound {
        Ok(grid)
    } else {
        Err(ReadError::Invalid("the grid of tiles makes no sense"))
    }
}
