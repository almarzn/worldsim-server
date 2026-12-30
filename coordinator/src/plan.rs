//! Which cells change hands, from what each zone has to do.

use std::collections::BTreeMap;

use worldsim_core::ZoneId;
use worldsim_zones::{Load, People, WorldMap};

/// What a character costs a zone server, when a player costs 1. Measured: 0.8 µs per tick, against 2.4 µs.
const CHARACTER: f32 = 0.33;
/// What a border costs for each person in the 100 m cells along it, per cell of border. The two zones show each other
/// whoever is less than 150 m from it, and the prototype of the split counts 0.25 for each one shown.
const SHOWN: f32 = 0.75;
/// What a cell of border costs where nobody is, so that borders are short.
const BORDER: f32 = 0.01;

/// When a new map is worth it, and how much it changes. All in players.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// The busiest zone has this many times its share.
    pub above: f32,
    /// It has at least this much to do. A server with less has time to spare.
    pub least: f32,
    /// What one zone gives away in one map, so that all have left it before the next one.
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
}

impl Shares {
    fn new(loads: &BTreeMap<ZoneId, Load>) -> Self {
        let zones: BTreeMap<_, _> = loads
            .iter()
            .map(|(&zone, load)| (zone, cost_of(load)))
            .collect();
        #[expect(clippy::cast_precision_loss, reason = "a few hundred zones")]
        let share = zones.values().sum::<f32>() / zones.len().max(1) as f32;
        Self { zones, share }
    }

    fn busiest(&self) -> f32 {
        self.zones.values().copied().fold(0.0, f32::max)
    }

    fn idlest(&self) -> Option<ZoneId> {
        let zones = self.zones.iter();
        let (&zone, _) = zones.min_by(|a, b| a.1.total_cmp(b.1))?;
        Some(zone)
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

/// The map after `map`. One cell at a time goes to a zone beside it, or to the one with the least to do, as long as that
/// lowers the total cost: the best one first. `None` if it would not help the busiest zone.
///
/// So a zone can get a place far from its ground, such as a part of a crowd that no other zone touches. The cost of
/// borders makes it grow from there.
pub fn plan(map: &WorldMap, loads: &BTreeMap<ZoneId, Load>, limits: Limits) -> Option<WorldMap> {
    let mut map = map.clone();
    let mut shares = Shares::new(loads);
    let busiest = shares.busiest();
    let mut people = vec![People::default(); map.cells.len()];
    for (&zone, load) in loads {
        for (&cell, &here) in &load.people {
            // Those less than 75 m past a line stay with their zone, whoever has the ground.
            let cell = usize::try_from(cell).ok()?;
            if map.cells.owner_of(cell) == Some(zone) {
                people[cell] = here;
            }
        }
    }
    let mut given: BTreeMap<ZoneId, f32> = BTreeMap::new();
    // Each step lowers the cost, so this ends anyway.
    for _ in 0..map.cells.len() {
        let idlest = shares.idlest()?;
        let gifts = (0..map.cells.len()).filter_map(|cell| {
            let from = map.cells.owner_of(cell)?;
            let here = cost(people[cell]);
            let left = limits.most - given.get(&from).copied().unwrap_or(0.0);
            if here > left {
                return None;
            }
            best(&map, &shares, &people, (cell, from), idlest)
        });
        let Some(Gift { cell, to, .. }) = gifts.max_by(|a, b| a.gain.total_cmp(&b.gain)) else {
            break;
        };
        let from = map.cells.owner_of(cell)?;
        let here = cost(people[cell]);
        *given.entry(from).or_default() += here;
        *shares.zones.entry(from).or_default() -= here;
        *shares.zones.entry(to).or_default() += here;
        map.give(cell, to, people[cell].characters);
    }
    let worth = (shares.share * 0.05).min(limits.most / 2.0);
    (busiest - shares.busiest() >= worth).then_some(map)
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
