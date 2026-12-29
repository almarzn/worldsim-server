use std::collections::BTreeMap;

use worldsim_core::{Vec3, ZoneId};

use crate::CellMap;

/// The first number of the bytes of a map. Another format has another one.
const FORMAT: u32 = 1;

/// One version of the map, as the store has it.
#[derive(Clone, Debug, PartialEq)]
pub struct WorldMap {
    pub cells: CellMap,
    /// How many characters live in each zone. They are given along with the cells, so that a new map neither makes nor
    /// removes any.
    characters: Vec<u32>,
}

impl WorldMap {
    /// `characters` says how many live in a zone.
    pub fn new(cells: CellMap, characters: impl FnMut(ZoneId) -> u32) -> Self {
        let characters = cells.zones().map(characters).collect();
        Self { cells, characters }
    }

    pub fn characters(&self, zone: ZoneId) -> u32 {
        let count = usize::try_from(zone.0)
            .ok()
            .and_then(|at| self.characters.get(at));
        count.copied().unwrap_or(0)
    }

    /// Gives a cell to a zone, and up to `characters` of the zone that had it.
    pub fn give(&mut self, cell: usize, zone: ZoneId, characters: u32) {
        let Some(from) = self.cells.owner_of(cell) else {
            return;
        };
        self.cells.give(cell, zone);
        if self.cells.owner_of(cell) == Some(zone) {
            let moved = characters.min(self.characters(from));
            self.characters[from.0 as usize] -= moved;
            self.characters[zone.0 as usize] += moved;
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let count = u32::try_from(self.characters.len()).unwrap_or(u32::MAX);
        let mut bytes: Vec<u8> = [FORMAT, count]
            .iter()
            .chain(&self.characters)
            .flat_map(|number| number.to_le_bytes())
            .collect();
        bytes.extend(self.cells.encode());
        bytes
    }

    /// `None` if the bytes are not a map that this version can read.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (format, bytes) = number(bytes)?;
        let (count, bytes) = number(bytes)?;
        let length = usize::try_from(count).ok()?.checked_mul(4)?;
        let (characters, cells) = bytes.split_at_checked(length)?;
        let (characters, _) = characters.as_chunks();
        let cells = CellMap::decode(cells)?;
        let sound = format == FORMAT && cells.zones().len() == characters.len();
        sound.then(|| Self {
            cells,
            characters: characters.iter().copied().map(u32::from_le_bytes).collect(),
        })
    }
}

/// How much work one zone had in the last second, and where.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Load {
    /// How long a tick took on average, in microseconds.
    pub tick: u32,
    /// In each cell with someone of the zone, by its number.
    pub people: BTreeMap<u32, People>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct People {
    pub players: u32,
    pub characters: u32,
}

impl Load {
    /// `players` and `characters` are where each one is.
    pub fn new(
        tick: u32,
        cells: &CellMap,
        players: impl Iterator<Item = Vec3>,
        characters: impl Iterator<Item = Vec3>,
    ) -> Self {
        let mut people: BTreeMap<u32, People> = BTreeMap::new();
        // A map has far fewer cells than this.
        let cell = |at| u32::try_from(cells.cell(at)).unwrap_or(u32::MAX);
        for at in players {
            people.entry(cell(at)).or_default().players += 1;
        }
        for at in characters {
            people.entry(cell(at)).or_default().characters += 1;
        }
        Self { tick, people }
    }

    pub fn encode(&self) -> Vec<u8> {
        let people = self.people.iter();
        let people = people.flat_map(|(&cell, people)| [cell, people.players, people.characters]);
        [FORMAT, self.tick]
            .into_iter()
            .chain(people)
            .flat_map(u32::to_le_bytes)
            .collect()
    }

    /// `None` if the bytes are not a load that this version can read.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (format, bytes) = number(bytes)?;
        let (tick, bytes) = number(bytes)?;
        let (numbers, []) = bytes.as_chunks::<4>() else {
            return None;
        };
        let (cells, []) = numbers.as_chunks::<3>() else {
            return None;
        };
        let people = cells.iter().map(|&cell| {
            let [cell, players, characters] = cell.map(u32::from_le_bytes);
            let people = People {
                players,
                characters,
            };
            (cell, people)
        });
        (format == FORMAT).then(|| Self {
            tick,
            people: people.collect(),
        })
    }
}

fn number(bytes: &[u8]) -> Option<(u32, &[u8])> {
    let (number, rest) = bytes.split_first_chunk()?;
    Some((u32::from_le_bytes(*number), rest))
}
