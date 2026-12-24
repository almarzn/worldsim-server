use crate::layouts::{CELLS, COLUMNS, Census, Layout, cell};
use crate::map::Point;
use crate::world::{Kind, PLAYERS, Player, STEP};

/// Width of the shared band in meters, from docs/architecture.md.
const BAND: f32 = 300.0;
/// Planes above this altitude belong to the air layer, when there is one.
const AIR_FLOOR: f32 = 300.0;
const BOUNCE: f32 = 5.0;
const COOLDOWN: f32 = 30.0;
const HOT_FOR: f32 = 10.0;
const NOTICE: f32 = 3.0;
/// The first minute only lets crowds and averages settle. The first maps are drawn at its end.
pub const WARM_UP: f32 = 60.0;
pub const GHOST_COSTS: [f32; 4] = [0.0, 0.25, 0.5, 1.0];

/// Averages the world for the coordinator. The ground census leaves out planes in flight.
pub struct Counter {
    pub all: Census,
    pub ground: Census,
    before: Vec<usize>,
    moves: [Vec<[f32; 2]>; 2],
}

fn in_air(player: &Player) -> bool {
    player.altitude > AIR_FLOOR
}

impl Counter {
    pub fn new(players: &[Player]) -> Self {
        let empty = Census {
            people: vec![0.0; CELLS],
            flow: vec![[0.0; 2]; CELLS],
        };
        let mut counter = Self {
            all: empty.clone(),
            ground: empty.clone(),
            before: players.iter().map(|p| cell(p.at)).collect(),
            moves: [empty.flow.clone(), empty.flow],
        };
        counter.second(players, 1.0, 1.0);
        counter
    }

    pub fn step(&mut self, players: &[Player]) {
        for (player, before) in players.iter().zip(&mut self.before) {
            let now = cell(player.at);
            let was = std::mem::replace(before, now);
            if now == was {
                continue;
            }
            let (low, high) = (now.min(was), now.max(was));
            let side = (high - low >= COLUMNS) as usize;
            self.moves[0][low][side] += 1.0;
            if !in_air(player) {
                self.moves[1][low][side] += 1.0;
            }
        }
    }

    pub fn second(&mut self, players: &[Player], people_share: f32, flow_share: f32) {
        for (census, moves) in [&mut self.all, &mut self.ground]
            .into_iter()
            .zip(&mut self.moves)
        {
            census
                .people
                .iter_mut()
                .for_each(|p| *p *= 1.0 - people_share);
            for (flow, moves) in census.flow.iter_mut().zip(moves) {
                for side in 0..2 {
                    flow[side] += flow_share * (moves[side] - flow[side]);
                    moves[side] = 0.0;
                }
            }
        }
        for player in players {
            self.all.people[cell(player.at)] += people_share;
            if !in_air(player) {
                self.ground.people[cell(player.at)] += people_share;
            }
        }
    }
}

#[derive(Default, Clone)]
pub struct Totals {
    pub moved: u64,
    pub migrated: u64,
    pub bounced: u64,
    pub plane_moved: u64,
    pub ghosts: u64,
    pub samples: u64,
    pub rebalances: u64,
    pub plane_ghosts: u64,
    pub shots: u64,
    /// Shots whose target belongs to another server.
    pub crossed: u64,
    /// For each ghost cost, the busiest server over the ideal share, one value per sample.
    pub peaks: [Vec<f32>; 4],
}

pub struct Observer {
    pub layout: Layout,
    pub servers: usize,
    pub air: bool,
    /// How far past the line an entity must be before it is handed over, in meters.
    margin: f32,
    pub owners: Vec<u8>,
    pub ghosted: Vec<bool>,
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

impl Observer {
    pub fn new(layout: Layout, air: bool, margin: f32, players: &[Player]) -> Self {
        let servers = layout.zones + air as usize;
        let probe = |i: usize| {
            let (count, first, radius) = if i < 8 {
                (8, 0, BAND / 2.0)
            } else {
                (16, 8, BAND)
            };
            let angle = (i - first) as f32 / count as f32 * std::f32::consts::TAU;
            (angle.cos() * radius, angle.sin() * radius)
        };
        let mut observer = Self {
            layout,
            servers,
            air,
            margin,
            owners: vec![0; PLAYERS],
            ghosted: vec![false; PLAYERS],
            totals: Totals::default(),
            ghosts_now: 0,
            peak_now: 0.0,
            left: vec![(u8::MAX, 0.0); PLAYERS],
            smooth: vec![0.0; servers],
            hot_since: None,
            changed: 0.0,
            pending: None,
            probes: std::array::from_fn(probe),
        };
        for (i, player) in players.iter().enumerate() {
            observer.owners[i] = observer.owner(player);
            observer.smooth[observer.owners[i] as usize] += 1.0;
        }
        observer
    }

    fn owner(&self, player: &Player) -> u8 {
        if self.air && in_air(player) {
            self.layout.zones as u8
        } else {
            self.layout.owner(player.at)
        }
    }

    /// True while the old owner still holds a point within the margin.
    fn lingers(&self, player: &Player, own: u8) -> bool {
        self.margin > 0.0
            && !(self.air && player.kind == Kind::Plane)
            && self.probes[..8].iter().any(|(dx, dy)| {
                let reach = self.margin / (BAND / 2.0);
                self.layout
                    .owner((player.at.0 + dx * reach, player.at.1 + dy * reach))
                    == own
            })
    }

    /// Hands entities over. Returns true when the map itself just changed.
    pub fn step(&mut self, players: &[Player], time: f32) -> bool {
        let due = self.pending.take_if(|p| p.0 <= time);
        let switched = due.is_some();
        if let Some((_, layout)) = due {
            for (owner, player) in self.owners.iter_mut().zip(players) {
                let same_layer = !(self.air && in_air(player));
                if same_layer && layout.owner(player.at) != self.layout.owner(player.at) {
                    *owner = layout.owner(player.at);
                    self.totals.migrated += 1;
                }
            }
            self.layout = layout;
            self.changed = time;
            self.totals.rebalances += 1;
        }
        for (i, player) in players.iter().enumerate() {
            let (now, was) = (self.owner(player), self.owners[i]);
            if now == was || self.lingers(player, was) {
                continue;
            }
            self.owners[i] = now;
            self.totals.moved += 1;
            self.totals.plane_moved += (player.kind == Kind::Plane) as u64;
            let (zone, when) = self.left[i];
            self.totals.bounced += (zone == now && time - when < BOUNCE) as u64;
            self.left[i] = (was, time);
        }
        switched
    }

    /// Counts the copies that each server receives from its neighbors.
    pub fn count_ghosts(&mut self, players: &[Player]) {
        let (mut owned, mut received) = (vec![0.0f32; self.servers], vec![0.0f32; self.servers]);
        self.ghosts_now = 0;
        for (i, player) in players.iter().enumerate() {
            let own = self.owners[i];
            owned[own as usize] += 1.0;
            let mut seen = 0u64;
            if self.air && in_air(player) {
                if player.altitude < AIR_FLOOR + BAND {
                    seen |= 1 << self.layout.owner(player.at);
                }
            } else {
                for (dx, dy) in self.probes {
                    seen |= 1 << self.layout.owner((player.at.0 + dx, player.at.1 + dy));
                }
                if self.air && player.kind == Kind::Plane {
                    seen |= 1 << self.layout.zones;
                }
            }
            seen &= !(1 << own);
            self.ghosted[i] = seen != 0;
            self.ghosts_now += seen.count_ones();
            if player.kind == Kind::Plane {
                self.totals.plane_ghosts += seen.count_ones() as u64;
            }
            while seen != 0 {
                received[seen.trailing_zeros() as usize] += 1.0;
                seen &= seen - 1;
            }
        }
        let ideal = PLAYERS as f32 / self.servers as f32;
        let peak = |cost: f32| {
            owned
                .iter()
                .zip(&received)
                .map(|(o, g)| (o + cost * g) / ideal)
                .fold(0.0, f32::max)
        };
        self.peak_now = peak(GHOST_COSTS[1]);
        self.totals.ghosts += self.ghosts_now as u64;
        self.totals.samples += 1;
        for (peaks, cost) in self.totals.peaks.iter_mut().zip(GHOST_COSTS) {
            peaks.push(peak(cost));
        }
    }

    pub fn count_shots(&mut self, shots: &[(usize, usize)]) {
        self.totals.shots += shots.len() as u64;
        let split = |s: &&(usize, usize)| self.owners[s.0] != self.owners[s.1];
        self.totals.crossed += shots.iter().filter(split).count() as u64;
    }

    /// Asks for a new map when one server stays too busy for a while.
    pub fn watch_load(&mut self, census: &Census, time: f32) {
        let mut owned = vec![0.0f32; self.servers];
        self.owners.iter().for_each(|o| owned[*o as usize] += 1.0);
        for (smooth, owned) in self.smooth.iter_mut().zip(&owned) {
            *smooth += 0.2 * (owned - *smooth);
        }
        let ground = &self.smooth[..self.layout.zones];
        let mean = ground.iter().sum::<f32>() / ground.len() as f32;
        let hot = ground.iter().fold(0.0f32, |a, b| a.max(*b)) > self.layout.tuning.trigger * mean;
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
