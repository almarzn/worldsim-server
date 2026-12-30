//! A zone that this server has among several: until when, on which ground, and how much work it is.

use std::{
    error::Error,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use worldsim_bus::{Nats, NatsZoneBus, Place};
use worldsim_core::{Tick, Vec3, ZoneId};
use worldsim_navigation::Lanes;
use worldsim_snapshots::{Answer, Drawn, Lease, NatsStore, NatsStoreOptions, Store};
use worldsim_zone_messages::{Load, WorldMap};
use worldsim_zone_server::{
    Area, Atlas, Border, FIRST_CHARACTER, Kernel, Owns, Pace, Server, Simulation, start_in,
};
use worldsim_zones::{CELL, CellMap, ZoneLayout};

use crate::{pause, report};

const STORE: NatsStoreOptions = NatsStoreOptions {
    copies: 1,
    retry_after: Duration::from_millis(500),
};
/// A server starts with the time of the store once it knows it to half a tick, or after a few answers from a slow store.
const CLOSE: Duration = Duration::from_millis(25);
const MOST_TIMES: usize = 4;
/// Many more than there are servers in the largest world.
const MOST_ZONES: u32 = 10_000;
/// In bytes. The store has two maps in one record, and NATS takes 1 MB.
const LARGEST_MAP: usize = 400_000;
/// Ticks between two loads that a zone tells: 1 s.
const TELL_EVERY: u32 = 20;

/// The zones at the start of the world: those of a grid, then some without any ground yet.
#[derive(Clone)]
pub struct Layout {
    west: f32,
    south: f32,
    /// How many cells a zone of the grid is wide.
    side: usize,
    columns: usize,
    rows: usize,
    /// As in the options.
    text: String,
}

impl Layout {
    pub fn parse(text: &str) -> Option<Self> {
        let parts: Vec<&str> = text.split(',').collect();
        let &[west, south, side, columns, rows] = parts.as_slice() else {
            return None;
        };
        let number = |text: &str| text.parse::<f32>().ok();
        let (west, south, meters) = (number(west)?, number(south)?, number(side)?);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "compared with the meters below"
        )]
        let side = (meters / CELL) as usize;
        #[expect(clippy::cast_precision_loss, reason = "a few cells")]
        let whole = side > 0 && (side as f32 * CELL - meters).abs() < 0.01;
        let layout = Self {
            west,
            south,
            side,
            columns: columns.parse().ok()?,
            rows: rows.parse().ok()?,
            text: format!("{west},{south},{meters},{columns},{rows}"),
        };
        // Only to see that it makes sense.
        (whole && layout.map(0, 0).is_some()).then_some(layout)
    }

    /// How the world is split, in words. Two servers with other words cannot run the same world.
    fn split(&self, zones: u32) -> String {
        let grid = self.columns.saturating_mul(self.rows);
        if usize::try_from(zones).is_ok_and(|zones| zones <= grid) {
            self.text.clone()
        } else {
            format!("{} in {zones} zones", self.text)
        }
    }

    /// The first map, with `characters` in each zone of the grid, and at least `zones` zones.
    fn map(&self, zones: u32, characters: u32) -> Option<WorldMap> {
        let grid = u32::try_from(self.columns.checked_mul(self.rows)?).ok()?;
        if zones.max(grid) > MOST_ZONES {
            return None;
        }
        let size = (
            self.columns.checked_mul(self.side)?,
            self.rows.checked_mul(self.side)?,
        );
        let owner = |column: usize, row: usize| {
            let zone = row / self.side * self.columns + column / self.side;
            // Below `grid`.
            ZoneId(u32::try_from(zone).unwrap_or(u32::MAX))
        };
        let cells = CellMap::new((self.west, self.south), size, zones.max(grid), owner)?;
        let characters = |zone: ZoneId| if zone.0 < grid { characters } else { 0 };
        Some(WorldMap::new(cells, characters))
    }
}

/// A zone that this server has, before the first tick.
pub struct Held {
    pub zone: ZoneId,
    /// No other server has it.
    pub number: u32,
    lease: Lease,
    store: NatsStore,
    drawn: Drawn,
}

/// What the store said of the lease.
#[derive(Default)]
struct Heard {
    /// How far the clock of the store is into the Unix epoch, and how wrong that can be.
    time: Option<(Duration, Duration)>,
    drawn: Option<Drawn>,
}

/// Hears what the store says, and asks for what is due.
fn renew(lease: &mut Lease, store: &mut NatsStore, now: Duration) -> Heard {
    let mut heard = Heard::default();
    while let Some(answer) = store.answer() {
        heard.time = lease.hear(now, &answer).or(heard.time);
        if let Answer::Held { drawn, .. } = answer {
            heard.drawn = drawn.or(heard.drawn);
        }
    }
    if let Some(question) = lease.question(now) {
        store.ask(question);
    }
    heard
}

impl Held {
    /// Waits until a zone has no server. Gives how far the clock of the store was into the Unix epoch when `clock` was 0.
    pub fn wait(
        layout: &Layout,
        (zones, characters): (u32, u32),
        address: &str,
        clock: impl Fn() -> Duration,
    ) -> Result<(Self, Duration), Box<dyn Error + Send + Sync>> {
        let map = layout.map(zones, characters);
        let map = map.ok_or("the zones do not fit in a map")?;
        let first = map.encode();
        if first.len() > LARGEST_MAP {
            return Err("the map of the zones is too large for the store".into());
        }
        let mut store = NatsStore::connect(&[address], STORE)?;
        store.check_split(&layout.split(zones))?;
        store.draw_first(&first);
        let number = store.next_number();
        let mut lease = Lease::new(map.cells.zones().collect());
        report("waits for a zone without a server");
        // Every time that the store gave, how far it can be wrong first.
        let mut times: Vec<(Duration, Duration)> = Vec::new();
        let mut last = None;
        loop {
            let now = clock();
            let Heard { time, drawn } = renew(&mut lease, &mut store, now);
            times.extend(time.map(|(time, wrong)| (wrong, time.saturating_sub(now))));
            last = drawn.or(last);
            if !times.is_empty() && lease.zone(now).is_none() {
                return Err(
                    "the store went silent, and another server may have the zone by now".into(),
                );
            }
            // A store that has just come back answers late, and says little about the time. The next answer is better.
            if let Some(zone) = lease.zone(now)
                && let Some(drawn) = &last
                && let Some(&(wrong, epoch)) = times.iter().min()
                && (wrong <= CLOSE || times.len() >= MOST_TIMES)
            {
                report(&format!("has zone {}", zone.0));
                let held = Self {
                    zone,
                    number,
                    drawn: drawn.clone(),
                    lease,
                    store,
                };
                return Ok((held, epoch));
            }
            pause();
        }
    }

    /// While the server has no tick to run yet.
    pub fn renew(&mut self, now: Duration) {
        let heard = renew(&mut self.lease, &mut self.store, now);
        self.drawn = heard.drawn.unwrap_or_else(|| self.drawn.clone());
    }

    /// The map that counts at the tick `now`.
    pub fn map(&self, now: Tick) -> Result<(Atlas, Arc<WorldMap>), UnknownMap> {
        let (atlas, map) = Atlas::new(self.drawn.clone(), now);
        Ok((atlas, Arc::new(WorldMap::decode(&map).ok_or(UnknownMap)?)))
    }

    /// New players appear at `door`. `atlas` and `map` are those that the simulation started with.
    pub fn open(
        self,
        nats: &Nats,
        (atlas, map): (Atlas, Arc<WorldMap>),
        lanes: Lanes,
        door: Vec3,
    ) -> Post {
        let bus = nats.zone(Place::Zone(self.zone));
        let cells = Box::new(map.cells.clone());
        let mut post = Post {
            zone: self.zone,
            lease: self.lease,
            border: Border::new(self.zone, cells, door, bus, self.store).numbered(self.number),
            atlas,
            map,
            lanes: Arc::new(lanes),
            door,
            next: None,
            busy: Duration::ZERO,
            ticks: 0,
        };
        post.atlas.hear(&self.drawn);
        post.work_out_next();
        post
    }
}

/// A map that a later version drew.
#[derive(Debug)]
pub struct UnknownMap;

impl std::fmt::Display for UnknownMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "this server cannot read the map of the world")
    }
}

impl Error for UnknownMap {}

/// The ground of a zone, by this map.
pub fn owns(map: &Arc<WorldMap>, zone: ZoneId) -> Owns {
    let map = map.clone();
    Arc::new(move |place| map.cells.owner(place) == zone)
}

/// A map that does not count yet, and what it is for this zone.
type Next = Option<(Arc<WorldMap>, Area)>;

pub struct Post {
    zone: ZoneId,
    lease: Lease,
    pub border: Border<NatsZoneBus, NatsStore>,
    atlas: Atlas,
    map: Arc<WorldMap>,
    lanes: Arc<Lanes>,
    door: Vec3,
    /// A thread works it out: it has seconds for it, and a tick has not.
    next: Option<mpsc::Receiver<Next>>,
    /// Since the last load told.
    busy: Duration,
    ticks: u32,
}

impl Post {
    /// Before each tick. `false` once another server may have the zone.
    pub fn before(
        &mut self,
        server: &mut Server<Simulation>,
        pace: &mut Pace,
        (now, tick): (Duration, Tick),
    ) -> Result<bool, UnknownMap> {
        let (simulation, inputs) = server.parts_mut();
        self.turn(simulation, tick)?;
        for answer in self.border.before(simulation, tick, inputs) {
            if let Some((time, wrong)) = self.lease.hear(now, &answer) {
                pace.follow(now, time, wrong);
            }
            if let Answer::Held {
                drawn: Some(drawn), ..
            } = &answer
            {
                self.hear_of(drawn);
            }
        }
        if let Some(question) = self.lease.question(now) {
            self.border.store().ask(question);
        }
        Ok(self.lease.zone(now).is_some())
    }

    fn hear_of(&mut self, drawn: &Drawn) {
        if self.atlas.hear(drawn) {
            self.work_out_next();
        }
    }

    fn work_out_next(&mut self) {
        let Some(bytes) = self.atlas.next().cloned() else {
            return;
        };
        let (told, next) = mpsc::channel();
        self.next = Some(next);
        let (zone, door) = (self.zone, self.door);
        let lanes = self.lanes.clone();
        thread::spawn(move || {
            let map = WorldMap::decode(&bytes).map(Arc::new);
            let next = map.map(|map| {
                let characters = map.characters(zone);
                let area = Area {
                    zone,
                    owner: {
                        let map = map.clone();
                        Arc::new(move |place| map.cells.owner(place))
                    },
                    start: start_in(&lanes, door, &map.cells, zone),
                    characters: usize::try_from(characters).unwrap_or(usize::MAX),
                };
                (map, area)
            });
            // The zone may have stopped.
            told.send(next).ok();
        });
    }

    /// Changes map, if another one counts from this tick on.
    fn turn(&mut self, simulation: &mut Simulation, tick: Tick) -> Result<(), UnknownMap> {
        if self.atlas.turn(tick).is_none() {
            return Ok(());
        }
        // It was asked for seconds ago, unless the server has just taken the zone. Then nobody plays here yet.
        let next = self.next.take().and_then(|next| next.recv().ok());
        let (map, area) = next.flatten().ok_or(UnknownMap)?;
        report(&format!("changes map at tick {}", tick.0));
        self.border.redraw(Box::new(map.cells.clone()), tick);
        simulation.redraw(area);
        self.map = map;
        Ok(())
    }

    /// After a tick that took this long: tells the coordinator, once per second.
    pub fn worked(&mut self, simulation: &Simulation, tick: Duration) {
        self.busy += tick;
        self.ticks += 1;
        if self.ticks < TELL_EVERY {
            return;
        }
        let average = self.busy / self.ticks;
        (self.busy, self.ticks) = (Duration::ZERO, 0);
        let walkers = || simulation.walkers().map(|walker| walker.state);
        let load = Load::new(
            u32::try_from(average.as_micros()).unwrap_or(u32::MAX),
            &self.map.cells,
            walkers()
                .filter(|state| state.id.0 < FIRST_CHARACTER)
                .map(|state| state.position),
            walkers()
                .filter(|state| state.id.0 >= FIRST_CHARACTER)
                .map(|state| state.position),
        );
        self.border.tell(&load);
    }
}
