use std::{error::Error, fmt, num::NonZeroU16};

use worldsim_core::{Vec3, ZoneId};

use crate::{BAND, ZoneLayout};

/// The side of the smallest useful zone, in meters: a narrower one is nothing but band.
pub const MIN_ZONE_SIDE: f32 = 2.0 * BAND;

/// How far from the origin a grid may reach, in meters.
/// Further out, an `f32` position is coarser than a few centimeters.
pub const MAX_COORDINATE: f32 = 1_000_000.0;

/// Equal square zones in rows and columns.
///
/// Zones are numbered from 0, west to east, then south to north.
/// A position on a line belongs to the zone east or north of it.
/// The outer zones also own everything beyond the grid, at any height.
/// A NaN coordinate counts as far west or far south.
#[derive(Clone, Debug)]
pub struct FixedGrid {
    /// The `x` of each line between two columns, ascending.
    column_lines: Vec<f32>,
    /// The `y` of each line between two rows, ascending.
    row_lines: Vec<f32>,
}

/// Why a grid cannot be built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridError {
    /// The side is under [`MIN_ZONE_SIDE`] or is not a number.
    ZoneTooSmall,
    /// An edge is beyond [`MAX_COORDINATE`] or is not a number.
    OutOfRange,
}

impl fmt::Display for GridError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZoneTooSmall => write!(f, "a zone must be at least {MIN_ZONE_SIDE} m wide"),
            Self::OutOfRange => write!(
                f,
                "the grid must stay within {MAX_COORDINATE} m of the origin"
            ),
        }
    }
}

impl Error for GridError {}

impl FixedGrid {
    /// `west` and `south` are the outer edges of the first column and row, in meters.
    pub fn new(
        west: f32,
        south: f32,
        zone_side: f32,
        columns: NonZeroU16,
        rows: NonZeroU16,
    ) -> Result<Self, GridError> {
        if zone_side.is_nan() || zone_side < MIN_ZONE_SIDE {
            return Err(GridError::ZoneTooSmall);
        }
        Ok(Self {
            column_lines: inner_lines(west, zone_side, columns)?,
            row_lines: inner_lines(south, zone_side, rows)?,
        })
    }

    fn columns(&self) -> usize {
        self.column_lines.len() + 1
    }

    fn rows(&self) -> usize {
        self.row_lines.len() + 1
    }

    fn zone(&self, column: usize, row: usize) -> ZoneId {
        // Both counts fit in a `u16`, so the number fits in a `u32`.
        #[expect(clippy::cast_possible_truncation, reason = "below 65 535 squared")]
        ZoneId((row * self.columns() + column) as u32)
    }
}

fn inner_lines(edge: f32, side: f32, count: NonZeroU16) -> Result<Vec<f32>, GridError> {
    let line = |index: u16| edge + f32::from(index) * side;
    let range = -MAX_COORDINATE..=MAX_COORDINATE;
    if !range.contains(&edge) || !range.contains(&line(count.get())) {
        return Err(GridError::OutOfRange);
    }
    Ok((1..count.get()).map(line).collect())
}

/// Which column or row holds `coordinate`. NaN is not past any line.
fn index(lines: &[f32], coordinate: f32) -> usize {
    lines.partition_point(|&line| coordinate >= line)
}

impl ZoneLayout for FixedGrid {
    fn owner(&self, position: Vec3) -> ZoneId {
        self.zone(
            index(&self.column_lines, position.x),
            index(&self.row_lines, position.y),
        )
    }

    /// The zones that touch `zone`, corners included: near a corner, the diagonal zone is in the band.
    fn neighbors(&self, zone: ZoneId) -> Vec<ZoneId> {
        let number = zone.0 as usize;
        if number >= self.columns() * self.rows() {
            return Vec::new();
        }
        let (column, row) = (number % self.columns(), number / self.columns());
        let around = |at: usize, count: usize| at.saturating_sub(1)..=(at + 1).min(count - 1);
        around(row, self.rows())
            .flat_map(|r| around(column, self.columns()).map(move |c| (c, r)))
            .filter(|&at| at != (column, row))
            .map(|(c, r)| self.zone(c, r))
            .collect()
    }
}
