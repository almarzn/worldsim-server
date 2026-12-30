//! Several zone servers in one program, with a clock, a bus and a store that are made up. Servers die or get cut off
//! while players walk from zone to zone. Same seed, same run (rule 23).

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a made-up world that is wrong fails the test"
)]

mod common;

use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet, VecDeque},
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use common::{geometry, world};
use worldsim_bus::{
    Edge, Faults, MemoryNetwork, MemoryZoneBus, MustArrive, Place, ZoneBus, ZoneNews,
};
use worldsim_core::{EntityId, Shots, TICKS_PER_SECOND, Tick, Vec3, Wish, ZoneId};
use worldsim_snapshots::{Answer, Lease, MemorySnapshots, MemoryStore, Question, Record, Store};
use worldsim_world_messages::Timestamp;
use worldsim_zone_server::{
    Area, Atlas, Body, Border, Input, Kernel, OpenGround, Simulation, Traveller,
};
use worldsim_zones::ZoneLayout;

/// Three zones side by side, narrower than any real one so that players cross often.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Strips {
    /// How far east the lines are, in meters. A new map moves them.
    east: i16,
}

impl Strips {
    fn read(map: &[u8]) -> Self {
        let east = map.try_into().expect("a map");
        Self {
            east: i16::from_le_bytes(east),
        }
    }
}

const WIDTH: f32 = 160.0;
const ZONES: [ZoneId; 3] = [ZoneId(0), ZoneId(1), ZoneId(2)];
/// How far from the middle the players walk.
const FAR: f32 = 230.0;
/// Meters per second.
const SPEED: f32 = 40.0;
const PLAYERS: u64 = 24;
const TICK: Duration = Duration::from_millis(1000 / TICKS_PER_SECOND);
/// The world goes back by less than this after a crash: the 2.5 s between two saves, and the time for one to arrive.
const GOES_BACK: u64 = 3 * TICKS_PER_SECOND;
/// A server that cannot reach the store also goes on for 3 s, and saves nothing of them.
const GOES_BACK_AFTER_A_CUT: u64 = GOES_BACK + 3 * TICKS_PER_SECOND;

impl ZoneLayout for Strips {
    fn owner(&self, position: Vec3) -> ZoneId {
        let x = position.x - f32::from(self.east);
        if x < -WIDTH / 2.0 {
            ZONES[0]
        } else if x < WIDTH / 2.0 {
            ZONES[1]
        } else {
            ZONES[2]
        }
    }

    fn neighbors(&self, zone: ZoneId) -> Vec<ZoneId> {
        ZONES.into_iter().filter(|&other| other != zone).collect()
    }
}

fn runner() -> Body {
    Body::new(0.4, 1.8, SPEED).expect("a body")
}

/// One zone server, as the program runs it.
struct Program<K> {
    /// `None` once it runs a zone: the border has it.
    store: Option<MemoryStore>,
    lease: Lease,
    zone: Option<(Border<MemoryZoneBus, MemoryStore>, K)>,
    /// Set with the lease, and the map that it uses.
    atlas: Option<(Atlas, Strips)>,
    /// Until this tick, it cannot reach the store.
    cut_until: u64,
}

/// What the screen of a player shows, and what is checked on it.
struct Screen {
    tick: Tick,
    sequence: u32,
    /// Its last places, for as long as a crash may take back.
    places: VecDeque<(Tick, Vec3)>,
    east: bool,
}

struct Town<K> {
    new_kernel: fn(Tick) -> K,
    random: u64,
    now: u64,
    bus: MemoryNetwork,
    snapshots: MemorySnapshots,
    programs: Vec<Program<K>>,
    screens: BTreeMap<EntityId, Screen>,
    /// Set once something has gone wrong: from then on the world may go back.
    failed: bool,
    /// Whether servers can also be cut off, and not only die.
    cuts: bool,
    /// Draws the maps, and dies too. Without it, there is only the first one.
    coordinator: Option<MemoryStore>,
    maps: BTreeSet<i16>,
    crossings: usize,
    homes: BTreeMap<EntityId, ZoneId>,
}

impl<K: Kernel> Town<K> {
    fn new(seed: u64, faults: Faults, new_kernel: fn(Tick) -> K) -> Self {
        let mut town = Self {
            new_kernel,
            random: seed,
            now: 1_000_000,
            bus: MemoryNetwork::new(seed, faults, Timestamp(0)),
            snapshots: MemorySnapshots::default(),
            programs: Vec::new(),
            screens: BTreeMap::new(),
            failed: false,
            cuts: seed % 2 == 1,
            coordinator: None,
            maps: BTreeSet::new(),
            crossings: 0,
            homes: BTreeMap::new(),
        };
        let first = Strips::default().east.to_le_bytes();
        town.snapshots.store().draw_first(&first);
        // One for each zone, and one to spare.
        for _ in 0..=ZONES.len() {
            let program = town.program();
            town.programs.push(program);
        }
        town
    }

    fn program(&self) -> Program<K> {
        Program {
            store: Some(self.snapshots.store()),
            lease: Lease::new(ZONES.to_vec()),
            zone: None,
            atlas: None,
            cut_until: 0,
        }
    }

    fn random(&mut self, below: u64) -> u64 {
        self.random = self
            .random
            .wrapping_mul(0x5851_f42d_4c95_7f2d)
            .wrapping_add(0x1405_7b7e_f767_814f);
        (self.random >> 33) % below
    }

    fn time(&self) -> Duration {
        TICK * u32::try_from(self.now).expect("a short run")
    }

    /// One of the servers dies, or cannot reach the store for up to 6 s.
    fn fail(&mut self) {
        self.failed = true;
        let number = usize::try_from(self.random(self.programs.len() as u64)).expect("small");
        if !self.cuts || self.random(2) == 0 {
            self.programs[number] = self.program();
        } else {
            self.programs[number].cut_until = self.now + self.random(6 * TICKS_PER_SECOND);
        }
    }

    fn tick(&mut self) {
        self.now += 1;
        let now = self.time();
        self.snapshots.advance(now);
        self.bus.advance(Timestamp(0));
        self.draw();
        let inputs = self.inputs();
        for number in 0..self.programs.len() {
            self.run(number, now, &inputs);
        }
        self.look();
    }

    /// Draws one map after the other, as soon as the store lets it.
    fn draw(&mut self) {
        if self.coordinator.is_none() {
            return;
        }
        let east = i16::try_from(self.random(300)).expect("small") - 150;
        let number = self.now;
        let Some(store) = &mut self.coordinator else {
            return;
        };
        while let Some(answer) = store.answer() {
            if let Answer::Held {
                at,
                drawn: Some(last),
                ..
            } = answer
            {
                store.ask(Question::Draw {
                    after: last.number,
                    map: east.to_le_bytes().to_vec(),
                    now: at,
                });
            }
        }
        let zone = ZoneId(u32::MAX);
        store.ask(Question::Hold { zone, number });
    }

    /// Everyone walks to one end of the world, then to the other, and tells every server.
    fn inputs(&mut self) -> Vec<Input> {
        let first = Tick(self.now - 1);
        (1..=PLAYERS)
            .map(|number| {
                let id = EntityId(number);
                let screen = self.screens.entry(id).or_insert_with(|| Screen {
                    tick: first,
                    sequence: 0,
                    places: VecDeque::new(),
                    east: number % 2 == 0,
                });
                let x = screen.places.back().map_or(0.0, |(_, place)| place.x);
                // Each has its own way, so that they do not all cross at once.
                let far = FAR - f32::from(u16::try_from(number).expect("small"));
                if x.abs() > far {
                    screen.east = x < 0.0;
                }
                screen.sequence += 1;
                Input {
                    entity: id,
                    connection: 1,
                    sequence: screen.sequence,
                    // A gateway that hears nothing of a player for a second tells it the newest tick.
                    seen: if first.0 - screen.tick.0 > TICKS_PER_SECOND {
                        first
                    } else {
                        screen.tick
                    },
                    wish: Wish::new(if screen.east { 1.0 } else { -1.0 }, 0.0).expect("a wish"),
                    shots: Shots::NONE,
                    board: None,
                    motion: None,
                }
            })
            .collect()
    }

    fn run(&mut self, number: usize, now: Duration, inputs: &[Input]) {
        let tick = Tick(self.now);
        let program = &mut self.programs[number];
        let cut = self.now < program.cut_until;
        if let Some((border, kernel)) = &mut program.zone {
            border.store().cut_off(cut);
            if program.lease.zone(now).is_none() {
                // It stops, and another one starts in its place.
                self.programs[number] = self.program();
                return;
            }
            let mut inputs = inputs.to_vec();
            let (atlas, map) = program.atlas.as_mut().expect("a server with a zone");
            if let Some(next) = atlas.turn(tick) {
                *map = Strips::read(&next);
                border.redraw(Box::new(*map), tick);
                kernel.redraw(Area {
                    zone: ZoneId(0),
                    owner: Arc::new(|_| ZoneId(0)),
                    start: None,
                    characters: 0,
                });
            }
            for answer in border.before(kernel, tick, &mut inputs) {
                program.lease.hear(now, &answer);
                if let Answer::Held {
                    drawn: Some(drawn), ..
                } = &answer
                {
                    atlas.hear(drawn);
                }
            }
            if let Some(question) = program.lease.question(now) {
                border.store().ask(question);
            }
            kernel.step(tick, &inputs);
        } else if let Some(store) = &mut program.store {
            store.cut_off(cut);
            while let Some(answer) = store.answer() {
                program.lease.hear(now, &answer);
                if let Answer::Held {
                    drawn: Some(drawn), ..
                } = answer
                {
                    let (atlas, map) = Atlas::new(drawn, tick);
                    program.atlas = Some((atlas, Strips::read(&map)));
                }
            }
            if let Some(question) = program.lease.question(now) {
                store.ask(question);
            }
            if let Some(zone) = program.lease.zone(now)
                && let Some((_, map)) = program.atlas
                && let Some(store) = program.store.take()
            {
                let bus = self.bus.zone(Place::Zone(zone));
                let border = Border::new(zone, Box::new(map), Vec3::default(), bus, store);
                program.zone = Some((border, (self.new_kernel)(tick)));
            }
        }
    }

    /// Checks what the gateways hear, then lets the borders act: they do so after the states have left.
    fn look(&mut self) {
        let mut shown: BTreeMap<EntityId, ZoneId> = BTreeMap::new();
        let kept = if self.cuts {
            GOES_BACK_AFTER_A_CUT
        } else {
            GOES_BACK
        };
        let mut map = None;
        for program in &mut self.programs {
            let Some((border, kernel)) = &mut program.zone else {
                continue;
            };
            let own = program.atlas.as_ref().map(|&(_, map)| map);
            assert_eq!(own, *map.get_or_insert(own), "two maps at once");
            self.maps.extend(own.map(|map| map.east));
            let zone = program
                .lease
                .zone(TICK * u32::try_from(self.now).expect("a short run"));
            let zone = zone.expect("a server without a zone runs");
            let tick = kernel.tick();
            for walker in kernel.walkers() {
                let (id, place) = (walker.state.id, walker.state.position);
                let other = shown.insert(id, zone);
                assert_eq!(other, None, "{id:?} is in two zones at {tick:?}");
                let screen = self.screens.get_mut(&id).expect("a player");
                assert!(tick > screen.tick, "the screen of {id:?} goes back");
                let taken = walker.controlled.expect("a player").sequence;
                assert!(taken <= screen.sequence);
                if let Some(&(last, from)) = screen.places.back() {
                    let ticks = tick.0 - last.0;
                    #[expect(clippy::cast_precision_loss, reason = "a short run")]
                    let reach = |ticks: u64| ticks as f32 * SPEED / TICKS_PER_SECOND as f32 + 0.1;
                    if self.failed {
                        let from_there = screen.places.iter().any(|&(at, from)| {
                            (place.x - from.x).abs() <= reach(tick.0.saturating_sub(at.0).min(20))
                        });
                        assert!(from_there, "{id:?} was never near {place:?}");
                    } else {
                        assert!((place.x - from.x).abs() <= reach(ticks), "{id:?} jumps");
                        // One message out of five is lost, and it leaves again after half a second.
                        assert!(ticks <= 120, "{id:?} is gone for {ticks} ticks");
                    }
                    if self.homes.insert(id, zone) != Some(zone) {
                        self.crossings += 1;
                    }
                }
                screen.tick = tick;
                screen.places.push_back((tick, place));
                while screen.places.len() > usize::try_from(kept).expect("small") {
                    screen.places.pop_front();
                }
            }
            border.after(kernel);
        }
    }

    fn all_here(&self) -> bool {
        let count: usize = self
            .programs
            .iter()
            .filter_map(|program| Some(program.zone.as_ref()?.1.walkers().len()))
            .sum();
        count == usize::try_from(PLAYERS).expect("small")
    }

    fn fingerprint(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        for (id, screen) in &self.screens {
            (id, screen.tick, screen.sequence).hash(&mut hasher);
            for (tick, place) in &screen.places {
                (tick, place.x.to_bits(), place.y.to_bits()).hash(&mut hasher);
            }
        }
        hasher.finish()
    }
}

const BAD: Faults = Faults {
    lost: 20,
    repeated: 20,
    longest_delay: 4,
};

fn open_ground(loaded: Tick) -> OpenGround {
    OpenGround::new(runner(), Vec3::default(), loaded)
}

fn simulation(loaded: Tick) -> Simulation {
    let geometry = geometry(&[[-300.0, -80.0, 300.0, 80.0]], &[]);
    Simulation::new(world(&geometry, runner()), runner(), loaded)
}

/// The players walk while the lines move under them.
fn on_moving_lines<K: Kernel>(seed: u64, new_kernel: fn(Tick) -> K) -> Town<K> {
    let mut town = Town::new(seed, BAD, new_kernel);
    town.coordinator = Some(town.snapshots.store());
    town
}

/// Two minutes with a failure every 8 s on average, then 40 s for everyone to come back.
fn with_failures<K: Kernel>(seed: u64, new_kernel: fn(Tick) -> K) -> (u64, usize) {
    fail(seed, Town::new(seed, BAD, new_kernel))
}

fn fail<K: Kernel>(seed: u64, mut town: Town<K>) -> (u64, usize) {
    for _ in 0..120 * TICKS_PER_SECOND {
        if town.random(8 * TICKS_PER_SECOND) == 0 {
            town.fail();
        }
        town.tick();
    }
    for _ in 0..40 * TICKS_PER_SECOND {
        town.tick();
    }
    let back = (0..10 * TICKS_PER_SECOND).any(|_| {
        town.tick();
        town.all_here()
    });
    assert!(back, "seed {seed}: someone never came back");
    (town.fingerprint(), town.crossings)
}

#[test]
fn a_player_walks_through_every_zone_without_a_jump() {
    fn walks<K: Kernel>(new_kernel: fn(Tick) -> K) {
        let mut town = Town::new(1, BAD, new_kernel);
        for _ in 0..90 * TICKS_PER_SECOND {
            town.tick();
        }
        assert!(town.crossings > 100, "only {} crossings", town.crossings);
        assert!(
            town.screens
                .values()
                .all(|screen| screen.places.len() > 100)
        );
    }
    walks(open_ground);
    walks(simulation);
}

#[test]
fn a_new_map_makes_nobody_jump() {
    fn walks<K: Kernel>(seed: u64, new_kernel: fn(Tick) -> K) {
        let mut town = on_moving_lines(seed, new_kernel);
        for _ in 0..120 * TICKS_PER_SECOND {
            town.tick();
        }
        assert!(town.maps.len() >= 11, "only {} maps", town.maps.len());
        assert!(town.crossings > 100, "only {} crossings", town.crossings);
    }
    (0..6).for_each(|seed| walks(seed, open_ground));
    walks(6, simulation);
}

#[test]
fn nobody_is_lost_or_doubled_when_servers_fail_under_moving_lines() {
    let run = |seed| fail(seed, on_moving_lines(seed, open_ground));
    let crossings: usize = (0..16).map(|seed| run(seed).1).sum();
    assert!(crossings > 500, "only {crossings} crossings");
    assert_eq!(run(3), run(3));
    fail(100, on_moving_lines(100, simulation));
}

#[test]
fn nobody_is_lost_or_doubled_when_servers_fail() {
    let crossings: usize = (0..16).map(|seed| with_failures(seed, open_ground).1).sum();
    assert!(crossings > 500, "only {crossings} crossings");
    with_failures(100, simulation);
}

#[test]
fn the_same_seed_gives_the_same_run() {
    assert_eq!(with_failures(7, open_ground), with_failures(7, open_ground));
}

/// Two zones without leases, for what takes too long to happen by itself.
struct Pair {
    now: u64,
    bus: MemoryNetwork,
    snapshots: MemorySnapshots,
}

type Zone = (Border<MemoryZoneBus, MemoryStore>, OpenGround);

const WALKER: EntityId = EntityId(7);

impl Pair {
    fn new() -> Self {
        Self {
            now: 1000,
            bus: MemoryNetwork::new(1, Faults::NONE, Timestamp(0)),
            snapshots: MemorySnapshots::default(),
        }
    }

    fn zone(&self, zone: ZoneId) -> Zone {
        let bus = self.bus.zone(Place::Zone(zone));
        let store = self.snapshots.store();
        let border = Border::new(
            zone,
            Box::new(Strips::default()),
            Vec3::default(),
            bus,
            store,
        );
        (border, open_ground(Tick(self.now)))
    }

    /// The player walks east all along.
    fn run(&mut self, zones: &mut [&mut Zone], ticks: u64) {
        for _ in 0..ticks {
            self.now += 1;
            self.snapshots
                .advance(TICK * u32::try_from(self.now).expect("a short run"));
            self.bus.advance(Timestamp(0));
            for (border, kernel) in &mut *zones {
                let mut inputs = vec![Input {
                    entity: WALKER,
                    connection: 1,
                    sequence: u32::try_from(self.now).expect("a short run"),
                    seen: Tick(self.now - 1),
                    wish: Wish::new(1.0, 0.0).expect("a wish"),
                    shots: Shots::NONE,
                    board: None,
                    motion: None,
                }];
                border.before(kernel, Tick(self.now), &mut inputs);
                kernel.step(Tick(self.now), &inputs);
                border.after(kernel);
            }
        }
    }

    /// Runs the zone in the middle until it has handed the player over, and gives what it sent east.
    fn hand_over(&mut self, middle: &mut Zone) -> Vec<u8> {
        let mut east = self.bus.zone(Place::Zone(ZONES[2]));
        for _ in 0..200 {
            self.run(&mut [middle], 1);
            if let Some(ZoneNews::MustArrive { message, .. }) = east.receive() {
                let (MustArrive::Handover(edge) | MustArrive::Hit(edge) | MustArrive::Push(edge)) =
                    message;
                assert!(!middle.1.has_player(WALKER));
                return edge.payload;
            }
        }
        panic!("nobody was handed over");
    }
}

/// Says that the zone is loaded only once it may.
struct Late {
    store: MemoryStore,
    may: Rc<Cell<bool>>,
    done: bool,
}

impl Store for Late {
    fn ask(&mut self, question: Question) {
        self.store.ask(question);
    }

    fn answer(&mut self) -> Option<Answer> {
        if self.done && self.may.get() {
            self.done = false;
            return Some(Answer::AllLoaded);
        }
        let answer = self.store.answer()?;
        if answer == Answer::AllLoaded {
            self.done = true;
            return self.answer();
        }
        Some(answer)
    }
}

/// While the store loads the zone, a player taken in as well would be loaded twice, and the answers mixed up.
#[test]
fn a_new_server_takes_nobody_before_its_own_players_are_back() {
    let mut pair = Pair::new();
    let mut middle = pair.zone(ZONES[1]);
    let may = Rc::new(Cell::new(false));
    let late = Late {
        store: pair.snapshots.store(),
        may: Rc::clone(&may),
        done: false,
    };
    let bus = pair.bus.zone(Place::Zone(ZONES[2]));
    let border = Border::new(
        ZONES[2],
        Box::new(Strips::default()),
        Vec3::default(),
        bus,
        late,
    );
    let mut east = (border, open_ground(Tick(pair.now)));
    let zone_of_it = |pair: &Pair| pair.snapshots.record(WALKER).map(|record| record.zone);
    for tick in 0..200 {
        may.set(tick >= 150);
        pair.run(&mut [&mut middle], 1);
        east.0.before(&mut east.1, Tick(pair.now), &mut Vec::new());
        east.1.step(Tick(pair.now), &[]);
        if tick == 149 {
            assert!(!middle.1.has_player(WALKER), "it has not left yet");
            assert_eq!(zone_of_it(&pair), Some(ZONES[1]));
        }
    }
    assert_eq!(zone_of_it(&pair), Some(ZONES[2]));
    assert!(east.1.has_player(WALKER));
}

/// A server that is late skips ticks, always the same ones if it is late by as much each time.
#[test]
fn a_late_server_still_saves_everyone_on_time() {
    let snapshots = MemorySnapshots::default();
    let bus = MemoryNetwork::new(1, Faults::NONE, Timestamp(0));
    let bus = bus.zone(Place::Zone(ZONES[1]));
    let mut border = Border::new(
        ZONES[1],
        Box::new(Strips::default()),
        Vec3::default(),
        bus,
        snapshots.store(),
    );
    let mut kernel = open_ground(Tick(1000));
    let mut last = BTreeMap::new();
    for number in 1..=300_u32 {
        let now = 1000 + 2 * u64::from(number);
        snapshots.advance(TICK * u32::try_from(now).expect("a short run"));
        let mut inputs: Vec<Input> = (1..=10)
            .map(|id| Input {
                entity: EntityId(id),
                connection: 1,
                sequence: number,
                seen: Tick(now - 1),
                // Along the zone, so that there is always something new to save.
                wish: Wish::new(0.0, 1.0).expect("a wish"),
                shots: Shots::NONE,
                board: None,
                motion: None,
            })
            .collect();
        border.before(&mut kernel, Tick(now), &mut inputs);
        kernel.step(Tick(now), &inputs);
        border.after(&mut kernel);
        for id in 1..=10 {
            let state = snapshots.record(EntityId(id)).map(|record| record.state);
            let (since, was) = last.entry(id).or_insert((now, None));
            if *was != state {
                (*since, *was) = (now, state);
            }
            assert!(now - *since <= GOES_BACK, "player {id} at {now}");
        }
    }
}

/// `broken-same-epoch` of `proofs/handover`.
#[test]
fn a_handover_of_a_dead_server_that_comes_late_changes_nothing() {
    let mut pair = Pair::new();
    let mut middle = pair.zone(ZONES[1]);
    let payload = pair.hand_over(&mut middle);
    drop(middle);
    pair.run(&mut [], 10);

    let (mut new, mut east) = (pair.zone(ZONES[1]), pair.zone(ZONES[2]));
    // The player is on ground of the new server, which would hand it over at once otherwise.
    for (border, _) in [&mut new, &mut east] {
        border.redraw(Box::new(Strips { east: 100 }), Tick(pair.now));
    }
    pair.run(&mut [&mut new], 5);
    assert!(new.1.has_player(WALKER), "the new server has the player");
    let late = MustArrive::Handover(Edge {
        from: ZONES[1],
        to: ZONES[2],
        payload,
    });
    let mut dead = pair.bus.zone(Place::Zone(ZoneId(9)));
    dead.send_until_acknowledged(late).expect("a small message");
    pair.run(&mut [&mut east], 10);
    assert!(!east.1.has_player(WALKER), "a second copy");
    assert!(dead.receive().is_some(), "the answer says to stop sending");
}

/// `LoseSaveReply` of `proofs/handover`.
#[test]
fn a_player_whose_arrival_is_saved_without_an_answer_is_loaded() {
    let mut pair = Pair::new();
    let mut middle = pair.zone(ZONES[1]);
    pair.hand_over(&mut middle);
    // It has read the store before that write, and the bus is late.
    let mut east = pair.zone(ZONES[2]);
    for _ in 0..3 {
        pair.now += 1;
        pair.snapshots.advance(TICK);
        east.0.before(&mut east.1, Tick(pair.now), &mut Vec::new());
    }
    assert!(east.0.is_ready());
    let record = pair.snapshots.record(WALKER).expect("a record");
    let mut traveller = Traveller::decode(&record.state).expect("a player");
    traveller.position.x = 160.0;
    let mut lost = pair.snapshots.store();
    lost.ask(Question::Take {
        entity: WALKER,
        record: Record {
            zone: ZONES[2],
            epoch: record.epoch.next(),
            state: traveller.encode(),
        },
    });
    pair.run(&mut [&mut middle, &mut east], 30);
    assert!(east.1.has_player(WALKER));
    assert!(!middle.1.has_player(WALKER));
}

/// A player stands on ground that goes to another zone, further than 16 m but less than 75 m from the new line.
/// It says nothing for so many ticks before the map changes, and after. `then` is what happens as it changes.
fn stands_on_ground_given_away(
    [quiet, still]: [u64; 2],
    then: impl Fn(&mut Pair, &mut Zone, Strips),
) {
    let mut pair = Pair::new();
    let mut middle = pair.zone(ZONES[1]);
    let mut east = pair.zone(ZONES[2]);
    let step = |pair: &mut Pair, zones: [&mut Zone; 2], way: Option<f32>| {
        pair.now += 1;
        let time = u32::try_from(pair.now).expect("a short test");
        pair.snapshots.advance(TICK * time);
        pair.bus.advance(Timestamp(0));
        for (border, kernel) in zones {
            let input = way.map(|way| Input {
                entity: WALKER,
                connection: 1,
                sequence: time,
                seen: Tick(pair.now - 1),
                wish: Wish::new(way, 0.0).expect("a wish"),
                shots: Shots::NONE,
                board: None,
                motion: None,
            });
            let mut inputs: Vec<Input> = input.into_iter().collect();
            border.before(kernel, Tick(pair.now), &mut inputs);
            kernel.step(Tick(pair.now), &inputs);
            border.after(kernel);
        }
    };
    let at = |zone: &Zone| {
        let mut walkers = zone.1.walkers();
        let walker = walkers.find(|walker| walker.state.id == WALKER)?;
        Some(walker.state.position.x)
    };
    while at(&middle).is_none_or(|x| x < 35.0) {
        step(&mut pair, [&mut middle, &mut east], Some(1.0));
    }
    // Long enough for a save.
    for _ in 0..100 {
        step(&mut pair, [&mut middle, &mut east], Some(0.0));
    }
    for _ in 0..quiet {
        step(&mut pair, [&mut middle, &mut east], None);
    }
    let map = Strips { east: -60 };
    let next = Tick(pair.now + 1);
    middle.0.redraw(Box::new(map), next);
    east.0.redraw(Box::new(map), next);
    then(&mut pair, &mut middle, map);
    for _ in 0..still {
        step(&mut pair, [&mut middle, &mut east], None);
    }
    for _ in 0..200 {
        step(&mut pair, [&mut middle, &mut east], Some(0.0));
    }
    assert_eq!(
        at(&middle),
        None,
        "still in the zone that gave its ground away"
    );
    assert!(at(&east).is_some());
}

#[test]
fn a_new_server_sends_players_on_after_their_ground() {
    stands_on_ground_given_away([0; 2], |_, _, _| {});
    stands_on_ground_given_away([0; 2], |pair, middle, map| {
        let bus = pair.bus.zone(Place::Zone(ZONES[1]));
        let store = pair.snapshots.store();
        let border = Border::new(ZONES[1], Box::new(map), Vec3::default(), bus, store);
        *middle = (border, open_ground(Tick(pair.now)));
    });
}

#[test]
fn a_player_who_wakes_late_goes_after_its_ground() {
    // It falls asleep after 10 s, and the zone forgets the ground that it had after as long.
    stands_on_ground_given_away([15 * TICKS_PER_SECOND; 2], |_, _, _| {});
}
