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

    fn rows(&self) -> usize {
        self.owners.len() / self.columns
    }

    /// A few bytes for each stretch of cells of one zone.
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(self.west.to_le_bytes());
        bytes.extend(self.south.to_le_bytes());
        // Both fit: a map has at most `MOST_CELLS`.
        let number = |count: usize| u32::try_from(count).unwrap_or(u32::MAX).to_le_bytes();
        bytes.extend(number(self.columns));
        bytes.extend(self.zones.to_le_bytes());
        for stretch in self.owners.chunk_by(|a, b| a == b) {
            bytes.extend(number(stretch.len()));
            bytes.extend(stretch[0].0.to_le_bytes());
        }
        bytes
    }

    /// `None` if the bytes are not a map.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (words, []) = bytes.as_chunks::<4>() else {
            return None;
        };
        let (&[west, south, columns, zones], stretches) = words.split_first_chunk()?;
        let (stretches, []) = stretches.as_chunks::<2>() else {
            return None;
        };
        let count = |word| usize::try_from(u32::from_le_bytes(word)).ok();
        let mut owners = Vec::new();
        for &[length, zone] in stretches {
            let length = count(length)?;
            if length > MOST_CELLS - owners.len() {
                return None;
            }
            owners.resize(owners.len() + length, ZoneId(u32::from_le_bytes(zone)));
        }
        let map = Self {
            west: f32::from_le_bytes(west),
            south: f32::from_le_bytes(south),
            columns: count(columns)?,
            zones: u32::from_le_bytes(zones),
            owners,
        };
        let whole = map.columns > 0
            && !map.owners.is_empty()
            && map.owners.len().is_multiple_of(map.columns);
        (whole && map.is_sound()).then_some(map)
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
