use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    convert::Infallible,
    fmt,
    net::SocketAddr,
    time::Duration,
};

use worldsim_core::{EntityId, TICKS_PER_SECOND, Vec3, ZoneId};
use worldsim_gateway::{Config, Gateway};
use worldsim_network::{Datagrams, Faults, MemoryNetwork, MemorySocket};
use worldsim_snapshots::{Entity, Faults as StoreFaults, Key, MemoryStore, Record};
use worldsim_zone_server::{Body, Keeper, Pace, Server, Simulation, World};

use crate::bench::{Crowd, Pattern, Quality, ReadError, Watch, random::Random, zone::Fingerprint};

/// The simulated clock moves 100 times per second: 5 steps for a tick.
const STEP: Duration = Duration::from_millis(10);
const STEPS_PER_TICK: u32 = 5;
const TICK: Duration = Duration::from_millis(1000 / TICKS_PER_SECOND);
const EPOCH: Duration = Duration::from_secs(1_000_000);
/// Nothing breaks in the last part, so that everyone can come back, and then in the time after the players have left,
/// so that every last save arrives.
const CALM: Duration = Duration::from_secs(25);
const EMPTYING: Duration = Duration::from_secs(15);
/// The world may go back this far after a crash: `docs/architecture.md`, "Performance targets". The time that a server
/// went on without the store, which is 3 s at most, comes on top.
const FURTHEST_BACK: Duration = Duration::from_secs(6);
const MOST_ALONE: Duration = Duration::from_secs(3);
const REMEMBERED: Duration = Duration::from_secs(30);

const LOSSES: Faults = Faults {
    lost: 3,
    repeated: 5,
    longest_delay: Duration::from_millis(60),
};
const STORE_LOSSES: StoreFaults = StoreFaults {
    lost: 1,
    longest_delay: Duration::from_millis(60),
};

/// The real zone server, gateways, clients and store logic in one program, on a simulated clock and network that lose,
/// repeat and delay messages. Everything crashes in turn. Same seed, same run (rule 23).
pub struct Replay {
    pub players: u32,
    pub lasts: Duration,
    pub body: Body,
    pub seed: u64,
}

/// What a run did, and what it broke.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Of every position at every tick.
    pub fingerprint: u64,
    /// How many times each thing went wrong.
    pub accidents: BTreeMap<Accident, u32>,
    /// How many times an entity was brought back from the store by another server.
    pub brought_back: u32,
    /// The furthest that one of them went back.
    pub furthest_back: Duration,
    /// The same, without the ticks when its server could not reach the store.
    pub furthest_back_with_store: Duration,
    /// The longest that no server ran the zone.
    pub longest_empty: Duration,
    /// Empty if every promise held.
    pub broken: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Accident {
    ZoneDies,
    /// It goes on without the store, and so does its successor beside it.
    ZoneCutOff,
    /// It does nothing for a while, then goes on as if no time had passed.
    ZoneStalls,
    GatewayDies,
    StoreStops,
}

const ACCIDENTS: [Accident; 5] = [
    Accident::ZoneDies,
    Accident::ZoneCutOff,
    Accident::ZoneStalls,
    Accident::GatewayDies,
    Accident::StoreStops,
];

impl Outcome {
    pub fn passes(&self) -> bool {
        self.broken.is_empty()
    }
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = |accident| self.accidents.get(&accident).copied().unwrap_or(0);
        write!(
            f,
            "zone server: {} crashes, {} cut off, {} stalls; {} gateway crashes, {} store stops; {} players brought back, \
             at most {:.2?} behind, {:.2?} without the time that its server went on alone; at most {:.1?} without a zone server; fingerprint {:016x}",
            count(Accident::ZoneDies),
            count(Accident::ZoneCutOff),
            count(Accident::ZoneStalls),
            count(Accident::GatewayDies),
            count(Accident::StoreStops),
            self.brought_back,
            self.furthest_back,
            self.furthest_back_with_store,
            self.longest_empty,
            self.fingerprint,
        )?;
        for broken in self.broken.iter().take(5) {
            write!(f, "\n  {broken}")?;
        }
        if self.broken.len() > 5 {
            write!(f, "\n  and {} more", self.broken.len() - 5)?;
        }
        Ok(())
    }
}

/// One zone server program.
struct Zone {
    server: Server,
    socket: MemorySocket,
    connect: Box<dyn Fn(bool)>,
    connected: bool,
    /// It does nothing until then.
    stalled_until: Duration,
    /// It dies then, if it lives beside its successor.
    ends: Option<Duration>,
}

/// Where a gateway runs.
struct Door {
    players_at: SocketAddr,
    inside_at: SocketAddr,
    /// `None` while it is dead.
    running: Option<RunningGateway>,
    back_at: Duration,
}

struct RunningGateway {
    gateway: Gateway<Box<dyn FnMut() -> u64>>,
    players: MemorySocket,
    inside: MemorySocket,
}

struct Machines {
    body: Body,
    network: MemoryNetwork,
    store: MemoryStore,
    random: Random,
    zone_at: SocketAddr,
    /// The last one is the current one.
    zones: Vec<Zone>,
    doors: Vec<Door>,
    store_up: bool,
    accident_at: Duration,
    store_back_at: Duration,
}

impl Machines {
    /// The zone servers read what has arrived.
    fn hear(&mut self, now: Duration) {
        for zone in &mut self.zones {
            if now < zone.stalled_until {
                continue;
            }
            while let Some((from, payload)) = zone.socket.receive() {
                zone.server.receive(now, from, &payload);
            }
        }
    }

    fn pass_on(&mut self, now: Duration) {
        for running in self
            .doors
            .iter_mut()
            .filter_map(|door| door.running.as_mut())
        {
            let RunningGateway {
                gateway,
                players,
                inside,
            } = running;
            gateway.step(now, players, inside);
        }
    }

    /// One tick of every server that is not stalled.
    fn tick(
        &mut self,
        now: Duration,
        past: &mut Past,
        fingerprint: &mut Fingerprint,
        outcome: &mut Outcome,
    ) {
        let tick = Pace::new(now).tick(Duration::ZERO);
        let mut simulated = BTreeSet::new();
        for zone in &mut self.zones {
            if now < zone.stalled_until {
                continue;
            }
            zone.server.tick(now, tick, &mut zone.socket);
            if zone.server.runs() {
                let reaches = zone.connected && self.store_up;
                past.note(now, reaches, &zone.server, &mut simulated, outcome);
            }
            for walker in zone.server.simulation().walkers() {
                fingerprint.add_place(&walker.state);
            }
        }
        past.forget(now, &simulated);
    }

    /// Whether every player is connected and in the world.
    fn all_here<D: Datagrams>(&self, crowd: &Crowd<'_, D>) -> bool {
        let simulated: usize = self
            .zones
            .iter()
            .map(|zone| zone.server.simulation().walkers().len())
            .sum();
        crowd.connected() == crowd.present() && simulated >= crowd.present()
    }
    fn start_zone(&mut self, now: Duration, world: World) {
        let pace = Pace::new(now);
        let simulation = Simulation::new(world, self.body, pace.tick(Duration::ZERO));
        let client = self.store.client();
        let connect = Box::new(client.cable());
        let keeper = Keeper::new(ZoneId(0), self.random.next(), Box::new(client));
        self.zones.push(Zone {
            server: Server::kept(simulation, keeper),
            socket: self.network.socket(self.zone_at),
            connect,
            connected: true,
            stalled_until: Duration::ZERO,
            ends: None,
        });
    }

    fn next_accident(&mut self, now: Duration) -> Option<Accident> {
        if now < self.accident_at {
            return None;
        }
        self.accident_at =
            now + Duration::from_secs(3) + self.random.up_to(Duration::from_secs(12));
        let which = usize::try_from(self.random.next()).unwrap_or(0) % ACCIDENTS.len();
        Some(ACCIDENTS[which])
    }

    fn breaks(&mut self, now: Duration, accident: Accident, world: World) {
        let lasts = Duration::from_millis(500) + self.random.up_to(Duration::from_secs(8));
        match accident {
            Accident::ZoneDies => {
                self.zones.pop();
                self.start_zone(now, world);
            }
            Accident::ZoneCutOff | Accident::ZoneStalls => {
                if let Some(zone) = self.zones.last_mut() {
                    // The store hears it again after a while, when its successor may have the zone.
                    zone.ends = Some(now + lasts + Duration::from_secs(5));
                    zone.stalled_until = now + lasts;
                    if accident == Accident::ZoneCutOff {
                        zone.stalled_until = Duration::ZERO;
                        (zone.connect)(false);
                        zone.connected = false;
                    }
                }
                self.start_zone(now, world);
            }
            Accident::GatewayDies => {
                let which = usize::from(self.random.percent(50));
                self.doors[which].running = None;
                self.doors[which].back_at = now + lasts;
            }
            Accident::StoreStops => {
                self.store.set_up(false);
                self.store_up = false;
                self.store_back_at = now + lasts;
            }
        }
    }

    fn mend(&mut self, now: Duration) {
        self.zones
            .retain(|zone| zone.ends.is_none_or(|ends| now < ends));
        for zone in &mut self.zones {
            if zone
                .ends
                .is_some_and(|ends| now + Duration::from_secs(5) >= ends)
            {
                (zone.connect)(true);
                zone.connected = true;
            }
        }
        if now >= self.store_back_at {
            self.store.set_up(true);
            self.store_up = true;
        }
        for door in &mut self.doors {
            if door.running.is_none() && now >= door.back_at {
                let mut random = Random(self.random.next());
                let random: Box<dyn FnMut() -> u64> = Box::new(move || random.next());
                let config = Config {
                    zone: self.zone_at,
                    most_players: usize::MAX,
                    threads: 1,
                };
                door.running = Some(RunningGateway {
                    gateway: Gateway::new(config, random, Box::new(self.store.client())),
                    players: self.network.socket(door.players_at),
                    inside: self.network.socket(door.inside_at),
                });
            }
        }
    }
}

/// Where each entity was, and who had it.
#[derive(Default)]
struct Past {
    entities: BTreeMap<EntityId, Life>,
    /// When a server last ran the zone.
    ran_at: Option<Duration>,
}

struct Place {
    at: Duration,
    position: Vec3,
    /// The server could reach the store.
    reaches: bool,
}

#[derive(Default)]
struct Life {
    places: VecDeque<Place>,
    connection: u64,
}

impl Replay {
    /// Each server that starts loads the world that `world` gives.
    pub fn run(&self, world: impl Fn() -> World) -> Result<Outcome, ReadError> {
        let recording = Pattern {
            players: self.players,
            lasts: self.lasts,
            arrive_within: Duration::from_secs(5),
            stays: self.lasts,
            radius: 80.0,
            top_speed: self.body.top_speed(),
            seed: self.seed,
        }
        .recording()?;
        let [zone_at, one, two, inside_one, inside_two] =
            [1, 2, 3, 4, 5].map(|port| SocketAddr::from(([10, 0, 0, 1], port)));
        let network = MemoryNetwork::new(self.seed, LOSSES);
        let mut machines = Machines {
            body: self.body,
            network: network.clone(),
            store: MemoryStore::new(!self.seed, STORE_LOSSES),
            random: Random(self.seed.rotate_left(32)),
            zone_at,
            zones: Vec::new(),
            doors: [(one, inside_one), (two, inside_two)]
                .map(|(players_at, inside_at)| Door {
                    players_at,
                    inside_at,
                    running: None,
                    back_at: EPOCH,
                })
                .into(),
            store_up: true,
            accident_at: EPOCH + Duration::from_secs(8),
            store_back_at: EPOCH,
        };
        machines.store.advance(EPOCH);
        network.advance(EPOCH);
        machines.start_zone(EPOCH, world());

        let nobody_looks = Watch {
            players: 0,
            visible: 1.0,
        };
        let gateways = vec![one, two];
        let mut crowd = Crowd::new(
            &recording,
            EPOCH,
            gateways,
            1,
            Quality::PERFECT,
            nobody_looks,
        );
        let mut sockets = 0_u32;
        let mut open = || -> Result<MemorySocket, Infallible> {
            sockets += 1;
            let [_, a, b, c] = sockets.to_be_bytes();
            Ok(network.socket(SocketAddr::from(([11, a, b, c], 1))))
        };

        let mut outcome = Outcome::default();
        let mut past = Past::default();
        let mut fingerprint = Fingerprint::new();
        let end_of_accidents = EPOCH + self.lasts.saturating_sub(CALM);

        let end = EPOCH + self.lasts + EMPTYING;
        let (mut now, mut step) = (EPOCH, 0_u32);
        let mut all_here = false;
        while now < end {
            now += STEP;
            step += 1;
            network.advance(now);
            machines.store.advance(now);
            machines.mend(now);
            if now < end_of_accidents
                && let Some(accident) = machines.next_accident(now)
            {
                *outcome.accidents.entry(accident).or_default() += 1;
                machines.breaks(now, accident, world());
            }
            machines.hear(now);
            if step.is_multiple_of(STEPS_PER_TICK) {
                machines.tick(now, &mut past, &mut fingerprint, &mut outcome);
            }
            machines.pass_on(now);
            let Ok(()) = crowd.update(now, &mut open);
            // Some may have come a moment ago, so once in the last seconds is enough.
            let calm = end_of_accidents + CALM / 2..EPOCH + self.lasts;
            all_here |= calm.contains(&now) && machines.all_here(&crowd);
        }
        if !all_here {
            let missing = "some players were not back long after the last accident";
            outcome.broken.push(missing.to_owned());
        }
        past.all_saved(&machines.store, &mut outcome);
        outcome.fingerprint = fingerprint.value();
        Ok(outcome)
    }
}

impl Past {
    /// One tick of a server that runs the zone.
    fn note(
        &mut self,
        now: Duration,
        reaches: bool,
        zone: &Server,
        simulated: &mut BTreeSet<EntityId>,
        outcome: &mut Outcome,
    ) {
        if let Some(before) = self.ran_at.replace(now) {
            outcome.longest_empty = outcome.longest_empty.max(now.saturating_sub(before));
        }
        for walker in zone.simulation().walkers() {
            let id = walker.state.id;
            let place = walker.state.position;
            if !simulated.insert(id) {
                outcome
                    .broken
                    .push(format!("{id:?} is in two places at {now:?}"));
            }
            let life = self.entities.entry(id).or_default();
            if walker.connection < life.connection {
                outcome.broken.push(format!(
                    "{id:?} obeys connection {} after {} at {now:?}",
                    walker.connection, life.connection
                ));
            }
            life.connection = walker.connection;
            // It was away for a while, or its server died or did nothing.
            if let Some(last) = life.places.back().map(|last| last.at)
                && now > last + TICK
            {
                outcome.brought_back += 1;
                if let Some((at, ticks_with_store)) = life.last_at(place) {
                    let with_store = TICK * ticks_with_store;
                    let back = last.saturating_sub(at);
                    // What came after that never happened. A server that only stalled for a moment undoes nothing.
                    life.places.retain(|place| place.at <= at);
                    outcome.furthest_back = outcome.furthest_back.max(back);
                    outcome.furthest_back_with_store =
                        outcome.furthest_back_with_store.max(with_store);
                    if with_store >= FURTHEST_BACK || back >= FURTHEST_BACK + MOST_ALONE {
                        outcome
                            .broken
                            .push(format!("{id:?} went back {back:?} at {now:?}"));
                    }
                } else {
                    outcome
                        .broken
                        .push(format!("{id:?} comes back where it never was at {now:?}"));
                }
            }
            life.places.push_back(Place {
                at: now,
                position: place,
                reaches,
            });
        }
    }

    fn forget(&mut self, now: Duration, simulated: &BTreeSet<EntityId>) {
        for id in simulated {
            if let Some(life) = self.entities.get_mut(id) {
                while let Some(first) = life.places.front()
                    && first.at + REMEMBERED < now
                {
                    life.places.pop_front();
                }
            }
        }
    }

    /// Everyone has left: the store has each of them, away and in their last place.
    fn all_saved(&self, store: &MemoryStore, outcome: &mut Outcome) {
        for (&id, life) in &self.entities {
            let record = Entity::read(store.record(Key::Entity(id)).as_ref());
            let saved = record
                .filter(|(_, record)| record.away)
                .and_then(|(_, record)| record.saved);
            let last = life.places.back().map(|last| last.position);
            if saved.map(|saved| saved.position) != last {
                outcome.broken.push(format!(
                    "{id:?} was last at {last:?}, and the store says {record:?}"
                ));
            }
        }
    }
}

impl Life {
    /// When the entity was last at this place, and how many ticks have followed with the store in reach.
    fn last_at(&self, place: Vec3) -> Option<(Duration, u32)> {
        let mut with_store = 0;
        for before in self.places.iter().rev() {
            // It may have walked for one tick already, 0.2 m, each time that it came back.
            if (before.position.x - place.x).hypot(before.position.y - place.y) < 0.41 {
                return Some((before.at, with_store));
            }
            with_store += u32::from(before.reaches);
        }
        None
    }
}
