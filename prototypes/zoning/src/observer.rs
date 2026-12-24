use crate::layouts::{CELL, CELLS, COLUMNS, Census, Layout, ROWS, cell};
use crate::map::{Point, SOUTH, WEST, distance};
use crate::world::{ALONE, Link, PLAYERS, Player, STEP, World};

/// Width of the shared band in meters, from docs/architecture.md.
const BAND: f32 = 300.0;
/// No border runs within this distance of the middle of a fight.
pub const GROUND: f32 = 100.0;
const BOUNCE: f32 = 5.0;
const COOLDOWN: f32 = 30.0;
const HOT_FOR: f32 = 10.0;
const NOTICE: f32 = 3.0;
/// The first minute only lets crowds and averages settle. The first maps are drawn at its end.
pub const WARM_UP: f32 = 60.0;
pub const GHOST_COSTS: [f32; 4] = [0.0, 0.25, 0.5, 1.0];

/// Who changes server when a player crosses a border.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Rule {
    /// The player, alone.
    Alone,
    /// The whole group, once every member has left. A fight also keeps the ground around it.
    Together,
}

pub const RULES: [Rule; 2] = [Rule::Alone, Rule::Together];

/// Averages the world for the coordinator.
pub struct Counter {
    pub census: Census,
    before: Vec<usize>,
    moves: Vec<[f32; 2]>,
}

impl Counter {
    pub fn new(players: &[Player]) -> Self {
        let mut counter = Self {
            census: Census {
                people: vec![0.0; CELLS],
                flow: vec![[0.0; 2]; CELLS],
            },
            before: players.iter().map(|p| cell(p.at)).collect(),
            moves: vec![[0.0; 2]; CELLS],
        };
        counter.second(players, 1.0, 1.0);
        counter
    }

    pub fn step(&mut self, players: &[Player]) {
        for (player, before) in players.iter().zip(&mut self.before) {
            let now = cell(player.at);
            let was = std::mem::replace(before, now);
            if now != was {
                let (low, high) = (now.min(was), now.max(was));
                self.moves[low][(high - low >= COLUMNS) as usize] += 1.0;
            }
        }
    }

    pub fn second(&mut self, players: &[Player], people_share: f32, flow_share: f32) {
        self.census
            .people
            .iter_mut()
            .for_each(|p| *p *= 1.0 - people_share);
        for (flow, moves) in self.census.flow.iter_mut().zip(&mut self.moves) {
            for side in 0..2 {
                flow[side] += flow_share * (moves[side] - flow[side]);
                moves[side] = 0.0;
            }
        }
        for player in players {
            self.census.people[cell(player.at)] += people_share;
        }
    }
}

#[derive(Default, Clone)]
pub struct Totals {
    pub moved: u64,
    pub migrated: u64,
    pub bounced: u64,
    pub ghosts: u64,
    pub samples: u64,
    pub rebalances: u64,
    /// Interactions of each `Link`, then those between two servers.
    pub links: [[u64; 2]; 3],
    /// For each ghost cost, the busiest server over the ideal share, one value per sample.
    pub peaks: [Vec<f32>; 4],
}

/// The place of a fight and the server that keeps it.
#[derive(Clone, Copy)]
pub struct Ground {
    fight: (usize, Point),
    pub server: u8,
}

impl Ground {
    pub fn place(&self) -> Point {
        self.fight.1
    }
}

pub struct Observer {
    pub layout: Layout,
    rule: Rule,
    /// How far past the line an entity must be before it is handed over, in meters.
    margin: f32,
    pub owners: Vec<u8>,
    pub ghosted: Vec<bool>,
    pub grounds: Vec<Ground>,
    /// Grounds that reach into each cell.
    reached: Vec<Vec<u16>>,
    pub totals: Totals,
    pub ghosts_now: u32,
    pub peak_now: f32,
    left: Vec<(u8, f32)>,
    smooth: Vec<f32>,
    hot_since: Option<f32>,
    changed: f32,
    pending: Option<(f32, Layout)>,
    probes: [Point; 24],
}

fn cells_around(at: Point, reach: f32) -> impl Iterator<Item = usize> {
    let index = |v: f32, count: usize| ((v / CELL).max(0.0) as usize).min(count - 1);
    let (x, y) = (at.0 - WEST, at.1 - SOUTH);
    let (left, right) = (index(x - reach, COLUMNS), index(x + reach, COLUMNS));
    (index(y - reach, ROWS)..=index(y + reach, ROWS))
        .flat_map(move |row| (left..=right).map(move |column| row * COLUMNS + column))
}

impl Observer {
    pub fn new(layout: Layout, rule: Rule, margin: f32, world: &World) -> Self {
        let probe = |i: usize| {
            let (count, first, radius) = if i < 8 {
                (8, 0, BAND / 2.0)
            } else {
                (16, 8, BAND)
            };
            let angle = (i - first) as f32 / count as f32 * std::f32::consts::TAU;
            (angle.cos() * radius, angle.sin() * radius)
        };
        let zones = layout.zones;
        let mut observer = Self {
            layout,
            rule,
            margin,
            owners: vec![0; PLAYERS],
            ghosted: vec![false; PLAYERS],
            grounds: Vec::new(),
            reached: vec![Vec::new(); CELLS],
            totals: Totals::default(),
            ghosts_now: 0,
            peak_now: 0.0,
            left: vec![(u8::MAX, 0.0); PLAYERS],
            smooth: vec![0.0; zones],
            hot_since: None,
            changed: 0.0,
            pending: None,
            probes: std::array::from_fn(probe),
        };
        observer.hold_grounds(world, true);
        observer.owners = world.players.iter().map(|p| observer.zone(p.at)).collect();
        observer.hand_over(world);
        observer.totals = Totals::default();
        observer.left.fill((u8::MAX, 0.0));
        observer
            .owners
            .iter()
            .for_each(|o| observer.smooth[*o as usize] += 1.0);
        observer
    }

    /// The server that holds a point: the one of the fight there, else the one of the map.
    pub fn zone(&self, at: Point) -> u8 {
        let near = self.reached[cell(at)]
            .iter()
            .map(|i| &self.grounds[*i as usize]);
        match near.into_iter().find(|g| distance(g.fight.1, at) < GROUND) {
            Some(ground) => ground.server,
            None => self.layout.owner(at),
        }
    }

    /// A fight keeps one server. Fights whose grounds overlap share it. Only a new map moves them.
    fn hold_grounds(&mut self, world: &World, new_map: bool) {
        let known = self.grounds.iter().map(|g| &g.fight).eq(&world.fights);
        if self.rule == Rule::Alone || known && !new_map {
            return;
        }
        for ground in &self.grounds {
            cells_around(ground.fight.1, GROUND).for_each(|c| self.reached[c].clear());
        }
        let mut old = std::mem::take(&mut self.grounds);
        old.retain(|g| {
            !new_map
                && world
                    .fights
                    .binary_search_by_key(&g.fight.0, |f| f.0)
                    .is_ok_and(|i| world.fights[i] == g.fight)
        });
        for &fight in &world.fights {
            let own = old.iter().find(|g| g.fight == fight);
            let mut others = old.iter().chain(&self.grounds);
            let near = || others.find(|g| distance(g.fight.1, fight.1) < 2.0 * GROUND);
            let server = own
                .or_else(near)
                .map_or_else(|| self.layout.owner(fight.1), |g| g.server);
            self.grounds.push(Ground { fight, server });
        }
        for (i, ground) in self.grounds.iter().enumerate() {
            cells_around(ground.fight.1, GROUND).for_each(|c| self.reached[c].push(i as u16));
        }
    }

    /// True while a server still holds the player, or a point within the margin.
    fn holds(&self, server: u8, at: Point) -> bool {
        self.zone(at) == server
            || self.margin > 0.0
                && self.probes[..8].iter().any(|(dx, dy)| {
                    let reach = self.margin / (BAND / 2.0);
                    self.zone((at.0 + dx * reach, at.1 + dy * reach)) == server
                })
    }

    /// Returns true when the map itself just changed.
    pub fn step(&mut self, world: &World) -> bool {
        let due = self.pending.take_if(|p| p.0 <= world.time);
        let switched = due.is_some();
        if let Some((_, layout)) = due {
            self.layout = layout;
            self.changed = world.time;
            self.totals.rebalances += 1;
        }
        self.hold_grounds(world, switched);
        let moved = self.hand_over(world);
        if switched {
            self.totals.migrated += moved;
        } else {
            self.totals.moved += moved;
        }
        switched
    }

    fn hand_over(&mut self, world: &World) -> u64 {
        let (rule, mut first, mut moved) = (self.rule, 0, 0);
        let same = |a: &Player, b: &Player| {
            rule == Rule::Together && a.group != ALONE && a.group == b.group
        };
        for group in world.players.chunk_by(same) {
            let members = first..first + group.len();
            first = members.end;
            let own = self.owners[members.start];
            let united = self.owners[members.clone()].iter().all(|o| *o == own);
            if united && group.iter().any(|p| self.holds(own, p.at)) {
                continue;
            }
            let mut present = [0u8; 256];
            group
                .iter()
                .for_each(|p| present[self.zone(p.at) as usize] += 1);
            let now = (0..=255u8)
                .max_by_key(|z| present[*z as usize])
                .expect("a zone");
            for i in members {
                let was = self.owners[i];
                if was == now {
                    continue;
                }
                self.owners[i] = now;
                moved += 1;
                let (zone, when) = self.left[i];
                self.totals.bounced += (zone == now && world.time - when < BOUNCE) as u64;
                self.left[i] = (was, world.time);
            }
        }
        moved
    }

    /// Counts the copies that each server receives from the others.
    pub fn count_ghosts(&mut self, players: &[Player]) {
        let near = |at: Point| {
            self.probes
                .iter()
                .map(move |(dx, dy)| (at.0 + dx, at.1 + dy))
        };
        let mut seen: Vec<u64> = players
            .iter()
            .map(|p| near(p.at).fold(0, |seen, at| seen | 1 << self.zone(at)))
            .collect();
        // A player outside the zone of its server still needs to see everyone around it.
        let outside: Vec<usize> = (0..PLAYERS)
            .filter(|&i| self.zone(players[i].at) != self.owners[i])
            .collect();
        let mut lodgers = vec![Vec::new(); if outside.is_empty() { 0 } else { CELLS }];
        for (i, player) in players.iter().enumerate().filter(|_| !outside.is_empty()) {
            lodgers[cell(player.at)].push(i);
        }
        for i in outside {
            for &other in cells_around(players[i].at, BAND).flat_map(|c| &lodgers[c]) {
                if distance(players[i].at, players[other].at) < BAND {
                    seen[other] |= 1 << self.owners[i];
                }
            }
        }
        let zones = self.layout.zones;
        let (mut owned, mut received) = (vec![0.0f32; zones], vec![0.0f32; zones]);
        self.ghosts_now = 0;
        for (i, mut seen) in seen.into_iter().enumerate() {
            owned[self.owners[i] as usize] += 1.0;
            seen &= !(1 << self.owners[i]);
            self.ghosted[i] = seen != 0;
            self.ghosts_now += seen.count_ones();
            while seen != 0 {
                received[seen.trailing_zeros() as usize] += 1.0;
                seen &= seen - 1;
            }
        }
        let ideal = PLAYERS as f32 / zones as f32;
        let peak = |cost: f32| {
            let loads = owned
                .iter()
                .zip(&received)
                .map(|(o, g)| (o + cost * g) / ideal);
            loads.fold(0.0, f32::max)
        };
        self.peak_now = peak(GHOST_COSTS[1]);
        self.totals.ghosts += self.ghosts_now as u64;
        self.totals.samples += 1;
        for (peaks, cost) in self.totals.peaks.iter_mut().zip(GHOST_COSTS) {
            peaks.push(peak(cost));
        }
    }

    pub fn count_links(&mut self, links: &[(usize, usize, Link)]) {
        for &(a, b, link) in links {
            let [all, cut] = &mut self.totals.links[link as usize];
            *all += 1;
            *cut += (self.owners[a] != self.owners[b]) as u64;
        }
    }

    /// Asks for a new map when one server stays too busy for a while.
    pub fn watch_load(&mut self, census: &Census, time: f32) {
        let mut owned = vec![0.0f32; self.layout.zones];
        self.owners.iter().for_each(|o| owned[*o as usize] += 1.0);
        for (smooth, owned) in self.smooth.iter_mut().zip(&owned) {
            *smooth += 0.2 * (owned - *smooth);
        }
        let mean = PLAYERS as f32 / self.layout.zones as f32;
        let hot =
            self.smooth.iter().fold(0.0f32, |a, b| a.max(*b)) > self.layout.tuning.trigger * mean;
        self.hot_since = if hot {
            self.hot_since.or(Some(time))
        } else {
            None
        };
        let long_enough = self.hot_since.is_some_and(|since| time - since >= HOT_FOR);
        if long_enough && self.pending.is_none() && time - self.changed >= COOLDOWN {
            self.changed = time;
            self.pending = self
                .layout
                .rebalance(census)
                .map(|layout| (time + NOTICE, layout));
        }
    }
}

impl Totals {
    pub fn peak(&self, cost: usize, quantile: f32) -> f32 {
        let mut sorted = self.peaks[cost].clone();
        sorted.sort_by(f32::total_cmp);
        sorted[((sorted.len() - 1) as f32 * quantile) as usize]
    }

    /// Handovers per player per minute.
    pub fn rate(&self, count: u64, seconds: f32) -> f32 {
        count as f32 / PLAYERS as f32 / ((seconds - WARM_UP) / 60.0)
    }

    pub fn ghosts_per_entity(&self) -> f32 {
        self.ghosts as f32 / self.samples as f32 / PLAYERS as f32
    }
}

pub const STEPS_PER_SECOND: usize = (1.0 / STEP) as usize;
