//! What a zone and the coordinator tell each other.

use std::{collections::BTreeMap, iter};

use prost::Message;
use worldsim_core::{Vec3, ZoneId};
use worldsim_zones::CellMap;

mod proto {
    include!(concat!(env!("OUT_DIR"), "/worldsim.control.v1.rs"));
}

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
        let number = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
        let (west, south) = self.cells.corner();
        let stretches = self.cells.owners().chunk_by(|a, b| a == b);
        let map = proto::WorldMap {
            west,
            south,
            columns: number(self.cells.columns()),
            stretches: stretches
                .map(|stretch| proto::Stretch {
                    cells: number(stretch.len()),
                    zone: stretch[0].0,
                })
                .collect(),
            characters: self.characters.clone(),
        };
        map.encode_to_vec()
    }

    /// `None` if the bytes are not a map that makes sense.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let map = proto::WorldMap::decode(bytes).ok()?;
        let columns = usize::try_from(map.columns).ok()?;
        let mut count = 0_usize;
        for stretch in &map.stretches {
            count = count.checked_add(usize::try_from(stretch.cells).ok()?)?;
        }
        if columns == 0 || !count.is_multiple_of(columns) {
            return None;
        }
        let mut owners = map.stretches.iter().flat_map(|stretch| {
            let cells = usize::try_from(stretch.cells).unwrap_or(0);
            iter::repeat_n(ZoneId(stretch.zone), cells)
        });
        // It asks for the cells in their order, and refuses a zone that does not exist.
        let cells = CellMap::new(
            (map.west, map.south),
            (columns, count / columns),
            u32::try_from(map.characters.len()).ok()?,
            |_, _| owners.next().unwrap_or(ZoneId(u32::MAX)),
        )?;
        Some(Self {
            cells,
            characters: map.characters,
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
        let load = proto::Load {
            tick: self.tick,
            people: people
                .map(|(&cell, people)| proto::People {
                    cell,
                    players: people.players,
                    characters: people.characters,
                })
                .collect(),
        };
        load.encode_to_vec()
    }

    /// `None` if the bytes are not a load.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let load = proto::Load::decode(bytes).ok()?;
        let people = load.people.into_iter().map(|here| {
            let people = People {
                players: here.players,
                characters: here.characters,
            };
            (here.cell, people)
        });
        Some(Self {
            tick: load.tick,
            people: people.collect(),
        })
    }
}
