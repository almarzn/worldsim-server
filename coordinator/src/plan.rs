//! Which cells change hands, from what each zone has to do.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BinaryHeap},
};

use worldsim_core::ZoneId;
use worldsim_zone_messages::{Load, People, WorldMap};

/// What a character costs a zone server, when a player costs 1. Measured: 0.8 µs per tick, against 2.4 µs.
const CHARACTER: f32 = 0.33;
/// What a border costs for each person in the 100 m cells along it, per cell of border. The two zones show each other
/// whoever is less than 150 m from it, and the prototype of the split counts 0.25 for each one shown.
const SHOWN: f32 = 0.75;
/// What a cell of border costs where nobody is, so that borders are short.
const BORDER: f32 = 0.01;

/// How much less overload makes a new map worth it, in shares of one zone. A zone with 1.25 times its share has 1 of it.
const WORTH: f32 = 0.25;
/// How often the plan starts over, for the few cells that others made worth more. The first round moves nearly all.
const ROUNDS: usize = 8;

/// When a new map is worth it, and how much it changes. All in players.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// The busiest zone has this many times its share.
    pub above: f32,
    /// It has at least this much to do. A server with less has time to spare.
    pub least: f32,
    /// What one zone gives away in one map, so that all have left it before the next one. More if a single cell has more.
    pub most: f32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            above: 1.25,
            least: 300.0,
            most: 500.0,
        }
    }
}

#[expect(clippy::cast_precision_loss, reason = "a few thousand people")]
fn cost(people: People) -> f32 {
    people.players as f32 + people.characters as f32 * CHARACTER
}

pub fn cost_of(load: &Load) -> f32 {
    load.people
        .values()
        .copied()
        .map(cost)
        .fold(0.0, |sum, cost| sum + cost)
}

/// What each zone has to do, and its share if all had the same. Only of the zones with a server: the others neither give
/// nor take ground.
struct Shares {
    zones: BTreeMap<ZoneId, f32>,
    share: f32,
    /// The one with the least to do. `None` without any zone.
    idlest: Option<ZoneId>,
}

impl Shares {
    fn new(loads: &BTreeMap<ZoneId, Load>) -> Self {
        let zones: BTreeMap<_, _> = loads
            .iter()
            .map(|(&zone, load)| (zone, cost_of(load)))
            .collect();
        #[expect(clippy::cast_precision_loss, reason = "a few hundred zones")]
        let share = zones.values().sum::<f32>() / zones.len().max(1) as f32;
        let mut shares = Self {
            zones,
            share,
            idlest: None,
        };
        shares.find_idlest();
        shares
    }

    fn busiest(&self) -> f32 {
        self.zones.values().copied().fold(0.0, f32::max)
    }

    fn total(&self) -> f32 {
        self.zones.values().map(|&load| self.overload(load)).sum()
    }

    fn find_idlest(&mut self) {
        let zones = self.zones.iter();
        let idlest = zones.min_by(|a, b| a.1.total_cmp(b.1));
        self.idlest = idlest.map(|(&zone, _)| zone);
    }

    fn give(&mut self, from: ZoneId, to: ZoneId, cost: f32) {
        *self.zones.entry(from).or_default() -= cost;
        *self.zones.entry(to).or_default() += cost;
        self.find_idlest();
    }

    /// How bad it is that one zone has this much to do. Twice as far above its share is four times as bad, so the
    /// busiest one is helped first.
    fn overload(&self, load: f32) -> f32 {
        let above = (load / self.share - 1.0).max(0.0);
        (above * 4.0).powi(2) * self.share
    }

    /// How much worse it gets if `from` gives this to `to`.
    fn change(&self, from: ZoneId, to: ZoneId, cost: f32) -> Option<f32> {
        let (giver, taker) = (*self.zones.get(&from)?, *self.zones.get(&to)?);
        let before = self.overload(giver) + self.overload(taker);
        Some(self.overload(giver - cost) + self.overload(taker + cost) - before)
    }
}

/// Whether one zone has so much more to do than the others that a new map may be worth it.
pub fn is_uneven(loads: &BTreeMap<ZoneId, Load>, limits: Limits) -> bool {
    let shares = Shares::new(loads);
    shares.busiest() >= limits.least && shares.busiest() > shares.share * limits.above
}

/// A cell that changes hands, and how much better that is for each player who does with it. This makes fewer islands in
/// a crowd than to give the fullest cells first.
struct Gift {
    cell: usize,
    to: ZoneId,
    gain: f32,
}

impl Ord for Gift {
    fn cmp(&self, other: &Self) -> Ordering {
        // The same plan for the same loads: the cell decides between equals.
        let gain = self.gain.total_cmp(&other.gain);
        gain.then(other.cell.cmp(&self.cell))
            .then(other.to.cmp(&self.to))
    }
}

impl PartialOrd for Gift {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Gift {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Gift {}

/// The map after `map`. One cell at a time goes to a zone beside it, or to the one with the least to do, as long as that
/// lowers the total cost: about the best one first. `None` if it would hardly help.
///
/// So a zone can get a place far from its ground, such as a part of a crowd that no other zone touches. The cost of
/// borders makes it grow from there.
pub fn plan(map: &WorldMap, loads: &BTreeMap<ZoneId, Load>, limits: Limits) -> Option<WorldMap> {
    let mut map = map.clone();
    let mut loads = loads.clone();
    // A server of another world may be on the same bus.
    let known = map.cells.zones().len();
    loads.retain(|zone, _| usize::try_from(zone.0).is_ok_and(|zone| zone < known));
    let mut shares = Shares::new(&loads);
    let before = shares.total();
    let mut people = vec![People::default(); map.cells.len()];
    for (&zone, load) in &loads {
        for (&cell, &here) in &load.people {
            // Those less than 75 m past a line stay with their zone, whoever has the ground.
            let cell = usize::try_from(cell).ok()?;
            if map.cells.owner_of(cell) == Some(zone) {
                people[cell] = here;
            }
        }
    }
    let mut given: BTreeMap<ZoneId, f32> = BTreeMap::new();
    for _ in 0..ROUNDS {
        let gift = |cell: usize, map: &WorldMap, shares: &Shares, given: &BTreeMap<ZoneId, f32>| {
            let from = map.cells.owner_of(cell)?;
            let already = given.get(&from).copied().unwrap_or(0.0);
            // A cell with more than that goes alone: it can never go in smaller parts.
            if already > 0.0 && already + cost(people[cell]) > limits.most {
                return None;
            }
            best(map, shares, &people, (cell, from), shares.idlest?)
        };
        let all = (0..map.cells.len()).filter_map(|cell| gift(cell, &map, &shares, &given));
        let mut gifts: BinaryHeap<Gift> = all.collect();
        if gifts.is_empty() {
            break;
        }
        while let Some(old) = gifts.pop() {
            // Each gift makes most of the others worth less, so the first one that is still worth as much is the best.
            let Some(now) = gift(old.cell, &map, &shares, &given) else {
                continue;
            };
            if now.gain < old.gain {
                gifts.push(now);
                continue;
            }
            let Gift { cell, to, .. } = now;
            let from = map.cells.owner_of(cell)?;
            let here = cost(people[cell]);
            *given.entry(from).or_default() += here;
            shares.give(from, to, here);
            map.give(cell, to, people[cell].characters);
            // Those beside it may be worth more now.
            let beside = map.cells.beside(cell);
            gifts.extend(beside.filter_map(|cell| gift(cell, &map, &shares, &given)));
        }
    }
    (before - shares.total() >= shares.share * WORTH).then_some(map)
}

/// The best zone to give this cell to, if that is better than to keep it.
fn best(
    map: &WorldMap,
    shares: &Shares,
    people: &[People],
    (cell, from): (usize, ZoneId),
    idlest: ZoneId,
) -> Option<Gift> {
    let border = |other: usize| BORDER + SHOWN * (cost(people[cell]) + cost(people[other])) / 2.0;
    // The borders that the cell has with the cells that are not of this zone.
    let borders = |zone: ZoneId| -> f32 {
        map.cells
            .beside(cell)
            .filter(|&other| map.cells.owner_of(other) != Some(zone))
            .map(border)
            .sum()
    };
    let now = borders(from);
    let around = map
        .cells
        .beside(cell)
        .filter_map(|other| map.cells.owner_of(other));
    around
        .chain([idlest])
        .filter(|&to| to != from)
        .filter_map(|to| {
            let change = shares.change(from, to, cost(people[cell]))?;
            let gain = now - borders(to) - change;
            (gain > BORDER / 2.0).then_some(Gift {
                cell,
                to,
                gain: gain / (1.0 + cost(people[cell])),
            })
        })
        .max_by(|a, b| a.gain.total_cmp(&b.gain))
}
