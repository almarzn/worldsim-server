use worldsim_core::{Vec3, ZoneId};

use crate::{BAND, MAX_COORDINATE, ZoneLayout};

/// The side of a cell, in meters.
pub const CELL: f32 = 100.0;
/// The most cells of a map, for about 400 km².
const MOST_CELLS: usize = 40_000;
/// How many cells away a position within [`BAND`] can be.
const BAND_CELLS: usize = 3;
const _: () = assert!(CELL * 3.0 >= BAND);

/// Square cells of [`CELL`] meters in rows and columns, each one given to a zone. A zone can have any cells, or none.
///
/// A position on a line belongs to the cell east or north of it. The outer cells also own everything beyond them, at any
/// height. A NaN coordinate counts as far west or far south.
#[derive(Clone, Debug, PartialEq)]
pub struct CellMap {
    west: f32,
    south: f32,
    columns: usize,
    /// How many zones there are.
    zones: u32,
    /// West to east, then south to north. Each one is below `zones`.
    owners: Vec<ZoneId>,
}

impl CellMap {
    /// `west` and `south` are the outer edges of the first column and row, in meters. `owner` says which zone has the
    /// cell of a column and a row. `None` if there is no cell, or too many, or if a cell has none of the `zones`.
    pub fn new(
        (west, south): (f32, f32),
        (columns, rows): (usize, usize),
        zones: u32,
        mut owner: impl FnMut(usize, usize) -> ZoneId,
    ) -> Option<Self> {
        let cells = columns.checked_mul(rows)?;
        if cells == 0 || cells > MOST_CELLS {
            return None;
        }
        let owners = (0..cells).map(|cell| owner(cell % columns, cell / columns));
        let map = Self {
            west,
            south,
            columns,
            zones,
            owners: owners.collect(),
        };
        map.is_sound().then_some(map)
    }

    fn is_sound(&self) -> bool {
        let range = -MAX_COORDINATE..=MAX_COORDINATE;
        [self.west, self.south].iter().all(|at| range.contains(at))
            && self.owners.iter().all(|owner| owner.0 < self.zones)
    }

    pub fn zones(&self) -> impl ExactSizeIterator<Item = ZoneId> + use<> {
        (0..self.zones).map(ZoneId)
    }

    /// How many cells there are, from the one furthest south-west, west to east, then south to north.
    pub fn len(&self) -> usize {
        self.owners.len()
    }

    /// Never: a map has at least one cell.
    pub fn is_empty(&self) -> bool {
        self.owners.is_empty()
    }

    /// The number of the cell of this position.
    pub fn cell(&self, position: Vec3) -> usize {
        let along = |coordinate: f32, edge: f32, count: usize| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "what is west or south of the map, or NaN, becomes 0"
            )]
            let index = ((f64::from(coordinate) - f64::from(edge)) / f64::from(CELL)) as usize;
            index.min(count - 1)
        };
        let column = along(position.x, self.west, self.columns);
        along(position.y, self.south, self.rows()) * self.columns + column
    }

    /// Of a cell by its number.
    pub fn owner_of(&self, cell: usize) -> Option<ZoneId> {
        self.owners.get(cell).copied()
    }

    /// The cells with a side in common with this one.
    pub fn beside(&self, cell: usize) -> impl Iterator<Item = usize> + use<> {
        let (column, row) = (cell % self.columns, cell / self.columns);
        let (columns, rows) = (self.columns, self.rows());
        [
            (row > 0).then(|| cell - columns),
            (column > 0).then(|| cell - 1),
            (column + 1 < columns).then(|| cell + 1),
            (row + 1 < rows).then(|| cell + columns),
        ]
        .into_iter()
        .flatten()
    }

    /// Gives a cell to a zone. Nothing happens if the map does not have one of them.
    pub fn give(&mut self, cell: usize, zone: ZoneId) {
        if zone.0 < self.zones
            && let Some(owner) = self.owners.get_mut(cell)
        {
            *owner = zone;
        }
    }

    /// The south-west corner, in meters.
    pub fn corner(&self) -> (f32, f32) {
        (self.west, self.south)
    }

    pub fn columns(&self) -> usize {
        self.columns
    }

    /// The owner of each cell, by its number.
    pub fn owners(&self) -> &[ZoneId] {
        &self.owners
    }

    fn rows(&self) -> usize {
        self.owners.len() / self.columns
    }
}

impl ZoneLayout for CellMap {
    fn owner(&self, position: Vec3) -> ZoneId {
        self.owners[self.cell(position)]
    }

    fn neighbors(&self, zone: ZoneId) -> Vec<ZoneId> {
        let around = |at: usize, count: usize| {
            at.saturating_sub(BAND_CELLS)..=(at + BAND_CELLS).min(count - 1)
        };
        let mut near = vec![false; self.zones as usize];
        for cell in (0..self.len()).filter(|&cell| self.owners[cell] == zone) {
            for row in around(cell / self.columns, self.rows()) {
                for column in around(cell % self.columns, self.columns) {
                    near[self.owners[row * self.columns + column].0 as usize] = true;
                }
            }
        }
        self.zones()
            .filter(|&other| other != zone && near[other.0 as usize])
            .collect()
    }
}
