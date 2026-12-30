//! Players who drive from one zone to another, on a bus that loses, repeats and delays messages (`proofs/ride`).

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a made-up world that is wrong fails the test"
)]

mod common;
#[path = "riding/crashes.rs"]
mod crashes;
#[path = "common/grid.rs"]
mod grid;

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use common::{still_world, walker};
use grid::{Roads, flat, lane};
use worldsim_bus::{Faults, MemoryNetwork, MemoryZoneBus, Place};
use worldsim_core::{
    Board, EntityId, EntityState, Lean, Motion, Shots, TICKS_PER_SECOND, Tick, Vec3, Wish, ZoneId,
};
use worldsim_navigation::Lanes;
use worldsim_snapshots::{Epoch, MemorySnapshots, MemoryStore, Question, Record, Store};
use worldsim_world_messages::Timestamp;
use worldsim_zone_server::{Area, Border, FIRST_PARKED, Input, Kernel, Simulation, Walker};
use worldsim_zones::ZoneLayout;

const WEST: ZoneId = ZoneId(0);
const EAST: ZoneId = ZoneId(1);
const ANN: EntityId = EntityId(1);
const BOB: EntityId = EntityId(2);
const FIRST: u64 = 1000;
const TICK: f32 = 0.05;
/// Meters per second.
const SPEED: f32 = 20.0;
const BAD: Faults = Faults {
    lost: 20,
    repeated: 20,
    longest_delay: 4,
};

/// The line goes from south to north.
#[derive(Clone, Copy)]
struct Halves {
    line: f32,
}

const MAP: Halves = Halves { line: 0.0 };
/// The place of the ride of the west is in the east.
const MOVED: Halves = Halves { line: -100.0 };

impl ZoneLayout for Halves {
    fn owner(&self, position: Vec3) -> ZoneId {
        if position.x < self.line { WEST } else { EAST }
    }

    fn neighbors(&self, zone: ZoneId) -> Vec<ZoneId> {
        vec![if zone == WEST { EAST } else { WEST }]
    }
}

/// One player and its device, which moves the ride at once.
struct Client {
    id: EntityId,
    board: Option<EntityId>,
    /// Which way it drives: 1 for east, -1 for west, 0 to brake.
    way: f32,
    /// Meters per second.
    speed: f32,
    /// The decision of the zone that it started from, and where its ride is now.
    ride: Option<(Tick, EntityState)>,
    /// How many times the zone took it back.
    corrections: u32,
    wish: Wish,
}

impl Client {
    fn new(id: EntityId) -> Self {
        Self {
            id,
            board: None,
            way: 0.0,
            speed: SPEED,
            ride: None,
            corrections: 0,
            wish: Wish::STAY,
        }
    }

    fn see(&mut self, own: Option<Walker>) {
        let Some(own) = own else {
            return;
        };
        let placed = own.controlled.expect("a player").placed;
        self.ride = match (placed, self.ride) {
            (None, _) => None,
            (Some(placed), Some((from, ride))) if placed == from => Some((from, ride)),
            (Some(placed), before) => {
                self.corrections += u32::from(before.is_some());
                Some((placed, own.state))
            }
        };
    }

    fn motion(&mut self) -> Option<Motion> {
        let (placed, state) = self.ride.as_mut()?;
        let gains = (self.way * self.speed - state.velocity.x).clamp(-4.0 * TICK, 4.0 * TICK);
        state.velocity = Vec3::new(state.velocity.x + gains, 0.0, 0.0);
        state.position.x += state.velocity.x * TICK;
        let heading = state.heading;
        Motion::new(
            *placed,
            state.position,
            state.velocity,
            heading,
            Lean::default(),
        )
    }
}

type Zone = (Border<MemoryZoneBus, MemoryStore>, Simulation);

struct Game {
    now: u64,
    bus: MemoryNetwork,
    snapshots: MemorySnapshots,
    zones: [Option<Zone>; 2],
    /// How many servers there have been.
    servers: u32,
    clients: [Client; 2],
    /// How much each blow took from a player.
    harms: Vec<u8>,
    starts: [Vec3; 2],
    /// Without one, a ride can have its place on the ground of the other zone, and stays there.
    map: Option<Halves>,
}

/// Where the loop of a zone starts. The ride of the east is not in the way of the one of the west.
fn start_of(zone: ZoneId) -> Vec3 {
    if zone == WEST {
        flat(-30.0, 0.0)
    } else {
        flat(30.0, 40.0)
    }
}

fn kernel(loaded: Tick, zone: ZoneId, server: u32) -> Simulation {
    kernel_at(loaded, start_of(zone), server, |_| true)
}

fn kernel_at(
    loaded: Tick,
    start: Vec3,
    server: u32,
    owns: impl Fn(Vec3) -> bool + Send + Sync + 'static,
) -> Simulation {
    let mut world = still_world(&[]);
    world.start = start;
    world.lanes = loop_from(start);
    Simulation::new(world, walker(), loaded)
        .numbered(server)
        .inhabited(Box::new(Roads), 0)
        .with_rides_where(1, owns)
}

/// The lanes of [`kernel_at`].
fn loop_from(start: Vec3) -> Lanes {
    // One loop around the middle of the zone. A ride stands beside a lane, and the rest is for show.
    let (west, east) = (start.x - 20.0, start.x + 20.0);
    let (south, north) = (start.y, start.y + 100.0);
    let corners = [
        flat(west, south),
        flat(east, south),
        flat(east, north),
        flat(west, north),
    ];
    let lanes = (0..4_u32).map(|number| {
        let at = |corner: u32| corners[usize::try_from(corner % 4).expect("small")];
        lane(
            vec![at(number), at(number + 1)],
            14.0,
            vec![(number + 1) % 4],
            None,
        )
    });
    Lanes::new(lanes.collect()).expect("lanes")
}

impl Game {
    /// Each zone has one ride, 30 m from the line. The two players stand where they are told.
    fn new(seed: u64, faults: Faults, places: [Vec3; 2]) -> Self {
        Self::at(seed, faults, places, [WEST, EAST].map(start_of), MAP)
    }

    fn at(
        seed: u64,
        faults: Faults,
        places: [Vec3; 2],
        starts: [Vec3; 2],
        map: impl Into<Option<Halves>>,
    ) -> Self {
        let mut game = Self {
            now: FIRST,
            bus: MemoryNetwork::new(seed, faults, Timestamp(0)),
            snapshots: MemorySnapshots::default(),
            zones: [None, None],
            servers: 0,
            clients: [ANN, BOB].map(Client::new),
            harms: Vec::new(),
            starts,
            map: map.into(),
        };
        let mut store = game.snapshots.store();
        let mut nowhere = kernel(Tick(FIRST), WEST, 0);
        for (client, place) in places.into_iter().enumerate() {
            let input = game.input(client);
            nowhere.enter(&input, place);
            let traveller = nowhere
                .traveller(input.entity)
                .expect("it has just entered");
            let record = Record {
                zone: MAP.owner(place),
                epoch: Epoch::FIRST,
                state: traveller.encode(),
            };
            let entity = input.entity;
            store.ask(Question::Take { entity, record });
        }
        game.snapshots.advance(Duration::ZERO);
        game.start(WEST);
        game.start(EAST);
        game.wait(20);
        game
    }

    fn start(&mut self, zone: ZoneId) {
        self.servers += 1;
        let bus = self.bus.zone(Place::Zone(zone));
        let store = self.snapshots.store();
        let border = Border::new(
            zone,
            Box::new(self.map.unwrap_or(MAP)),
            Vec3::default(),
            bus,
            store,
        );
        let start = self.starts[zone.0 as usize];
        let map = self.map;
        let owns = move |place| map.is_none_or(|map| map.owner(place) == zone);
        let kernel = kernel_at(Tick(self.now), start, self.servers, owns);
        // One in each zone, but for a zone whose loop is in the other one.
        assert_eq!(kernel.parked(), usize::from(owns(start)));
        self.zones[zone.0 as usize] = Some((border, kernel));
    }

    fn redraw(&mut self, map: Halves) {
        self.map = Some(map);
        for (zone, running) in [WEST, EAST].into_iter().zip(&mut self.zones) {
            if let Some((border, kernel)) = running {
                border.redraw(Box::new(map), Tick(self.now + 1));
                kernel.redraw(Area {
                    zone,
                    owner: Arc::new(move |at| map.owner(at)),
                    start: Some(self.starts[zone.0 as usize]),
                    characters: 0,
                });
            }
        }
    }

    fn dies(&mut self, zone: ZoneId) {
        self.zones[zone.0 as usize] = None;
        self.start(zone);
    }

    fn input(&mut self, client: usize) -> Input {
        let now = self.now;
        let client = &mut self.clients[client];
        Input {
            entity: client.id,
            connection: 1,
            sequence: u32::try_from(now).expect("a short game"),
            seen: Tick(now),
            wish: client.wish,
            shots: Shots::NONE,
            board: Some(client.board.map_or(Board::OnFoot, Board::In)),
            motion: client.motion(),
        }
    }

    /// Everyone, with the zone that has them. Nobody is in two.
    fn all(&self) -> BTreeMap<EntityId, (ZoneId, Walker)> {
        let mut all = BTreeMap::new();
        for (zone, kernel) in [WEST, EAST].into_iter().zip(&self.zones) {
            for walker in kernel.iter().flat_map(|(_, kernel)| kernel.walkers()) {
                let before = all.insert(walker.state.id, (zone, walker));
                assert!(before.is_none(), "{:?} is in both zones", walker.state.id);
            }
        }
        for (_, walker) in all.values() {
            if let Some(ride) = walker.state.aboard {
                let (_, ride) = all.get(&ride).expect("the ride is with its driver");
                assert_eq!(ride.state.position, walker.state.position);
            }
        }
        all
    }

    fn get(&self, id: EntityId) -> Option<(ZoneId, EntityState)> {
        self.all()
            .get(&id)
            .map(|&(zone, walker)| (zone, walker.state))
    }

    fn has(&self, id: EntityId) -> (ZoneId, EntityState) {
        self.get(id).expect("in the world")
    }

    /// The ride that stands in `zone`.
    fn ride_of(&self, zone: ZoneId) -> EntityId {
        let all = self.all();
        let mut rides = all
            .iter()
            .filter(|(id, (of, _))| id.0 >= FIRST_PARKED && *of == zone);
        *rides.next().expect("a ride").0
    }

    fn tick(&mut self) {
        let inputs = [self.input(0), self.input(1)];
        self.now += 1;
        let tick = u32::try_from(self.now).expect("a short game");
        self.snapshots.advance(Duration::from_millis(50) * tick);
        self.bus.advance(Timestamp(0));
        for (border, kernel) in self.zones.iter_mut().flatten() {
            let mut inputs = inputs.to_vec();
            border.before(kernel, Tick(self.now), &mut inputs);
            Kernel::step(kernel, Tick(self.now), &inputs);
            self.harms
                .extend(kernel.harms().iter().map(|harm| harm.harm));
            // What the gateways are told, before anyone leaves.
            for walker in kernel.walkers() {
                for client in &mut self.clients {
                    if client.id == walker.state.id {
                        client.see(Some(walker));
                    }
                }
            }
            border.after(kernel);
        }
        self.all();
    }

    fn wait(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.tick();
        }
    }

    /// Waits until `client` is aboard `ride`.
    fn gets_in(&mut self, client: usize, ride: EntityId) {
        self.clients[client].board = Some(ride);
        let id = self.clients[client].id;
        for _ in 0..100 {
            self.tick();
            if self
                .get(id)
                .is_some_and(|(_, own)| own.aboard == Some(ride))
            {
                return;
            }
        }
        panic!("{id:?} never got in {ride:?}");
    }

    /// Drives one way until the ride is at `x`, then stands.
    fn drives_to(&mut self, client: usize, x: f32) {
        let id = self.clients[client].id;
        // It brakes over 50 m.
        for _ in 0..60 * TICKS_PER_SECOND {
            let Some((_, own)) = self.get(id) else {
                self.tick();
                continue;
            };
            let left = x - own.position.x;
            let speed = own.velocity.x;
            if left.abs() < 2.0 && speed.abs() < 0.5 {
                self.clients[client].way = 0.0;
                self.wait(20);
                return;
            }
            let brakes = speed * speed / (2.0 * 4.0) + 1.0;
            self.clients[client].way = if left.abs() <= brakes {
                0.0
            } else {
                left.signum()
            };
            self.tick();
        }
        panic!("{id:?} never got to {x}");
    }

    fn gets_out(&mut self, client: usize) {
        self.clients[client].board = None;
        let id = self.clients[client].id;
        for _ in 0..100 {
            self.tick();
            if self.get(id).is_some_and(|(_, own)| own.aboard.is_none()) {
                return;
            }
        }
        panic!("{id:?} never got out");
    }
}

fn beside(x: f32) -> Vec3 {
    flat(x, 0.0)
}

#[test]
fn a_driver_crosses_with_its_ride_and_feels_nothing() {
    for (seed, faults) in [
        (1, Faults::NONE),
        (
            2,
            Faults {
                lost: 0,
                repeated: 20,
                longest_delay: 2,
            },
        ),
    ] {
        let mut game = Game::new(seed, faults, [beside(-30.0), beside(-60.0)]);
        let ride = game.ride_of(WEST);
        game.gets_in(0, ride);
        for lap in 0..3 {
            game.drives_to(0, 120.0);
            let (zone, own) = game.has(ANN);
            assert_eq!((zone, own.aboard), (EAST, Some(ride)), "lap {lap}");
            game.drives_to(0, -120.0);
            let (zone, own) = game.has(ANN);
            assert_eq!((zone, own.aboard), (WEST, Some(ride)), "lap {lap}");
        }
        assert_eq!(game.clients[0].corrections, 0);
        game.gets_out(0);
        assert_eq!(game.has(ride).0, WEST);
    }
}

/// The gateways hear of it at every tick but the one or two that a handover takes.
#[test]
fn a_ride_goes_with_the_ground_of_its_place() {
    let mut game = Game::new(1, Faults::NONE, [beside(-30.0), beside(-120.0)]);
    let ride = game.ride_of(WEST);
    let (_, home) = game.has(ride);
    for (map, zone) in [(MOVED, EAST), (MAP, WEST), (MOVED, EAST)] {
        game.redraw(map);
        let mut away = 0;
        for _ in 0..TICKS_PER_SECOND {
            game.tick();
            match game.get(ride) {
                Some((_, state)) => assert_eq!(state, home),
                None => away += 1,
            }
        }
        assert!((1..=3).contains(&away), "gone for {away} ticks");
        assert_eq!(game.has(ride).0, zone);
    }
    // It has its place there now, even once that server is another one.
    game.gets_in(0, ride);
    assert_eq!(game.has(ANN).0, EAST);
    game.drives_to(0, 20.0);
    game.gets_out(0);
    game.wait(60);
    game.dies(EAST);
    game.wait(125 * TICKS_PER_SECOND);
    assert_eq!(game.has(ride).1.position, home.position);
}

/// At the end, one ride stands at each place, whatever became of the ones before. A server that dies can take a place
/// with it, if its ride was away.
#[test]
fn a_ride_that_arrives_after_yet_another_map_keeps_its_place() {
    let mut game = Game::new(1, Faults::NONE, [beside(-30.0), beside(-120.0)]);
    let ride = game.ride_of(WEST);
    let (_, home) = game.has(ride);
    game.redraw(MOVED);
    // The other zone gets it only once the map has changed again.
    let leaves = (0..10).any(|_| {
        game.tick();
        game.get(ride).is_none()
    });
    assert!(leaves);
    game.redraw(MAP);
    game.wait(TICKS_PER_SECOND);
    assert_eq!(game.has(ride), (WEST, home));
    // Whoever takes it away leaves it, and it goes home.
    game.gets_in(0, ride);
    game.drives_to(0, -20.0);
    game.gets_out(0);
    game.wait(125 * TICKS_PER_SECOND);
    assert_eq!(game.has(ride).1.position, home.position);
}

#[test]
fn a_ride_does_not_leave_without_whoever_sits_in_it() {
    let mut game = Game::new(1, Faults::NONE, [beside(-30.0), beside(-120.0)]);
    let ride = game.ride_of(WEST);
    game.gets_in(0, ride);
    game.redraw(MOVED);
    for _ in 0..TICKS_PER_SECOND {
        game.tick();
        let zones = [ANN, ride].map(|id| game.get(id).map(|(zone, _)| zone));
        assert_eq!(zones[0], zones[1]);
    }
    assert_eq!([game.has(ANN).0, game.has(ride).0], [EAST; 2]);
    assert_eq!(game.has(ANN).1.aboard, Some(ride));
}

#[test]
fn each_place_has_one_ride_however_often_the_ground_changes_hands() {
    let places = |game: &Game| -> Vec<Vec3> {
        let rides = game.all().into_iter();
        let mut places: Vec<Vec3> = rides
            .filter(|(id, _)| id.0 >= FIRST_PARKED)
            .map(|(_, (_, walker))| walker.state.position)
            .collect();
        places.sort_by(|a, b| a.x.total_cmp(&b.x));
        places
    };
    for seed in 0..12 {
        let mut game = Game::new(seed, BAD, [beside(-30.0), beside(-60.0)]);
        let first = places(&game);
        assert_eq!(first.len(), 2);
        let ride = game.ride_of(WEST);
        for turn in 0..6 {
            // Ann sometimes drives it away from its place, over one line or the other.
            if (seed + turn) % 3 == 0 {
                game.clients[0].board = Some(ride);
                game.clients[0].way = if turn % 2 == 0 { 1.0 } else { -1.0 };
            } else {
                game.clients[0].board = None;
                game.clients[0].way = 0.0;
            }
            game.wait((seed * 7 + turn * 13) % 100);
            game.redraw(if turn % 2 == 0 { MOVED } else { MAP });
            game.wait((seed + turn) % 12);
            match (seed + turn * 5) % 7 {
                _ if seed % 2 == 1 => {}
                0 => game.dies(WEST),
                1 => game.dies(EAST),
                2 => {
                    game.dies(WEST);
                    game.dies(EAST);
                }
                _ => {}
            }
            game.wait(10 * TICKS_PER_SECOND);
        }
        game.clients[0].board = None;
        game.clients[0].way = 0.0;
        // An abandoned one goes after 2 min. Then a new one can stand where it was in the way, and crash into the one
        // that a new server stood there. Both go home once more, and one of the two takes the place.
        game.wait(400 * TICKS_PER_SECOND);
        let mut last = places(&game);
        if seed % 2 == 0 && last.len() == 1 {
            last.insert(0, first[0]);
        }
        assert_eq!(last, first, "seed {seed}");
    }
}

#[test]
fn a_ride_never_gets_lost_on_a_bad_bus() {
    for seed in 0..20 {
        let mut game = Game::new(seed, BAD, [beside(-30.0), beside(-60.0)]);
        let ride = game.ride_of(WEST);
        game.gets_in(0, ride);
        for _ in 0..2 {
            game.drives_to(0, 120.0);
            game.drives_to(0, -120.0);
        }
        let (zone, own) = game.has(ANN);
        assert_eq!((zone, own.aboard), (WEST, Some(ride)), "seed {seed}");
    }
}

/// `broken-same-epoch` and `broken-same-ids` of `proofs/ride`: Bob takes the ride of Ann back, then the zones die.
#[test]
fn a_ride_is_never_there_twice_when_servers_die() {
    for seed in 0..10 {
        let mut game = Game::new(seed, BAD, [beside(-30.0), beside(80.0)]);
        let ride = game.ride_of(WEST);
        game.gets_in(0, ride);
        game.drives_to(0, 80.0);
        game.gets_out(0);
        game.gets_in(1, ride);
        game.drives_to(1, -120.0);
        assert_eq!(game.has(ride).0, WEST);
        // Ann was saved on the way, or not: she must not come back at the wheel.
        game.dies(EAST);
        game.wait(seed * 3);
        assert_eq!(game.has(BOB).1.aboard, Some(ride));
        game.drives_to(1, 120.0);
        game.dies(WEST);
        game.wait(60);
        assert_eq!(game.has(ride).0, EAST, "seed {seed}");
        assert_eq!(game.has(ANN).1.aboard, None);
        // The server that has it dies too. The next one has the ride, and Bob gets in again by himself.
        let before = game.has(ride).1.position;
        game.dies(EAST);
        assert_eq!(game.get(ride), None);
        game.wait(60);
        assert_eq!(game.has(ride).0, EAST);
        assert_eq!(game.has(BOB).1.aboard, Some(ride));
        assert!((game.has(ride).1.position.x - before.x).abs() < 0.1);
    }
}

/// `NeverLost` of `proofs/ride`, whatever dies in the middle of a handover. `Game::all` checks that it is never there
/// twice.
#[test]
fn a_ride_is_never_lost_when_servers_die() {
    for seed in 0..60 {
        let mut game = Game::new(seed, BAD, [beside(-30.0), beside(-60.0)]);
        let ride = game.ride_of(WEST);
        game.gets_in(0, ride);
        game.wait(20);
        // It is 75 m past the line after about 9 s.
        game.clients[0].way = 1.0;
        while game.get(ride).is_some_and(|(zone, _)| zone == WEST) {
            game.tick();
        }
        // Nobody has it in this tick, then the next zone does, then the store and the zone before hear of it.
        game.wait(seed % 12);
        match seed % 3 {
            0 => game.dies(WEST),
            1 => game.dies(EAST),
            _ => {
                game.dies(WEST);
                game.dies(EAST);
            }
        }
        game.clients[0].way = 0.0;
        game.wait(15 * TICKS_PER_SECOND);
        assert!(game.get(ride).is_some(), "seed {seed}");
        assert!(game.get(ANN).is_some(), "seed {seed}");
    }
}

#[test]
fn a_new_server_has_the_ride_and_its_place() {
    let mut game = Game::new(5, Faults::NONE, [beside(-30.0), beside(-120.0)]);
    let ride = game.ride_of(WEST);
    let home = game.has(ride).1.position;
    game.gets_in(0, ride);
    game.drives_to(0, -80.0);
    game.gets_out(0);
    game.wait(60);
    let left = game.has(ride).1.position.x;
    game.dies(WEST);
    game.wait(5);
    // Nothing else stands at its place, because it comes back there.
    let (zone, back) = game.has(ride);
    assert_eq!(zone, WEST);
    assert!((back.position.x - left).abs() < 0.01);
    let rides = |game: &Game| {
        let all = game.all();
        all.keys().filter(|id| id.0 >= FIRST_PARKED).count()
    };
    assert_eq!(rides(&game), 2, "one in each zone");
    game.wait(125 * TICKS_PER_SECOND);
    assert_eq!(game.has(ride).1.position, home);
    assert_eq!(rides(&game), 2);
}

/// The ride is back in its own zone, and a server dies at that moment.
#[test]
fn a_ride_that_comes_back_goes_home_whoever_dies() {
    for (dying, after) in [WEST, EAST]
        .into_iter()
        .flat_map(|z| (0..6).map(move |n| (z, n)))
    {
        let late = Faults {
            longest_delay: 4,
            ..Faults::NONE
        };
        let mut game = Game::new(1, late, [beside(-30.0), beside(-120.0)]);
        let ride = game.ride_of(WEST);
        let home = game.has(ride).1.position;
        game.gets_in(0, ride);
        game.drives_to(0, 110.0);
        game.clients[0].way = -1.0;
        while game.get(ride).is_some_and(|(zone, _)| zone == EAST) {
            game.tick();
        }
        game.wait(after);
        game.dies(dying);
        game.clients[0].way = 0.0;
        game.clients[0].board = None;
        game.wait(10 * TICKS_PER_SECOND);
        let (zone, _) = game.has(ride);
        game.wait(125 * TICKS_PER_SECOND);
        let there = game.get(ride).map(|(_, state)| state.position);
        // In the east it has no place, so there it is no more.
        assert_eq!(there, (zone == WEST).then_some(home), "{dying:?}, {after}");
    }
}

/// The store answers in any order.
#[test]
fn a_ride_loaded_at_the_place_of_another_does_not_take_it() {
    let rides = || {
        let mut world = still_world(&[]);
        world.lanes = grid::grid(4, &[40.0]);
        Simulation::new(world, walker(), Tick(FIRST))
            .inhabited(Box::new(Roads), 0)
            .with_rides(2)
    };
    let ids = [EntityId(FIRST_PARKED + 77), EntityId(FIRST_PARKED + 78)];
    let old = rides();
    let homes: Vec<_> = old.walkers().map(|walker| walker.state.id).collect();
    let [mut first, mut second] =
        [homes[0], homes[1]].map(|id| Kernel::ride(&old, id).expect("a ride"));
    let places = [first.position, second.position];
    first.position = places[1];
    second.position.x += 60.0;
    for order in [[0, 1], [1, 0]] {
        let mut new = rides();
        for one in order {
            assert!(new.stand(ids[one], [&first, &second][one], false));
        }
        for now in 0..125 * TICKS_PER_SECOND {
            Kernel::step(&mut new, Tick(FIRST + 1 + now), &[]);
        }
        let there = new.walkers().map(|walker| walker.state);
        let there: Vec<_> = there.map(|state| (state.id, state.position)).collect();
        assert_eq!(there, [(ids[0], places[0]), (ids[1], places[1])]);
    }
}

/// `broken-no-marker` of `proofs/ride`.
#[test]
fn a_ride_that_is_no_more_stays_away_after_a_crash() {
    let mut game = Game::new(4, Faults::NONE, [beside(-30.0), beside(-120.0)]);
    let ride = game.ride_of(WEST);
    game.gets_in(0, ride);
    game.drives_to(0, 110.0);
    game.gets_out(0);
    game.wait(125 * TICKS_PER_SECOND);
    assert_eq!(game.get(ride), None);
    game.dies(EAST);
    game.dies(WEST);
    game.wait(60);
    assert_eq!(game.get(ride), None);
}

#[test]
fn a_player_gets_in_a_ride_of_the_other_zone() {
    let mut game = Game::new(3, BAD, [beside(-30.0), beside(40.0)]);
    let ride = game.ride_of(WEST);
    // Not far enough for Ann to change zone, so the ride stays with the west.
    game.gets_in(0, ride);
    game.drives_to(0, 40.0);
    game.gets_out(0);
    assert_eq!((game.has(ride).0, game.has(BOB).0), (WEST, EAST));
    game.gets_in(1, ride);
    assert_eq!(game.has(BOB).0, WEST);
    game.drives_to(1, 120.0);
    assert_eq!((game.has(ride).0, game.has(BOB).0), (EAST, EAST));
}

#[test]
fn a_ride_left_in_another_zone_goes_and_a_new_one_stands_at_its_place() {
    let mut game = Game::new(4, Faults::NONE, [beside(-30.0), beside(-120.0)]);
    let ride = game.ride_of(WEST);
    let home = game.has(ride).1.position;
    game.gets_in(0, ride);
    game.drives_to(0, 110.0);
    game.gets_out(0);
    assert_eq!(game.has(ride).0, EAST);
    game.wait(100 * TICKS_PER_SECOND);
    assert!(game.get(ride).is_some(), "too early");
    game.wait(25 * TICKS_PER_SECOND);
    assert_eq!(game.get(ride), None);
    let new = game.ride_of(WEST);
    assert_ne!(new, ride, "the ID of a ride that could still be elsewhere");
    assert_eq!(game.has(new).1.position, home);
}

/// Bob stands at `x`, in the way of Ann, who drives east past him. Gives back what it took from him.
fn runs_over(seed: u64, faults: Faults, x: f32, pace: f32) -> Vec<u8> {
    let mut game = Game::new(seed, faults, [beside(-30.0), beside(x)]);
    let ride = game.ride_of(WEST);
    game.gets_in(0, ride);
    let way = game.has(ride).1.position.y;
    game.clients[1].wish = Wish::new(0.0, way.signum()).expect("a wish");
    while (game.has(BOB).1.position.y - way).abs() > 0.3 {
        game.tick();
    }
    game.clients[1].wish = Wish::STAY;
    game.clients[0].speed = pace;
    game.wait(10);
    game.drives_to(0, x + 20.0);
    game.harms
}

#[test]
fn a_driver_runs_over_someone_of_the_other_zone_once() {
    for seed in 0..100 {
        assert_eq!(runs_over(seed, BAD, 5.0, 3.6).len(), 1, "seed {seed}");
    }
    // While the ride itself changes zone.
    for x in [70.0, 74.0, 75.0, 76.0, 77.0, 78.0] {
        let harms = runs_over(1, Faults::NONE, x, 6.0);
        assert!(matches!(harms[..], [24..=26]), "at {x}: {harms:?}");
    }
}

/// The first motion after it covers all the way since the last one, and must not pass for speed.
#[test]
fn a_slow_change_of_zone_does_not_make_a_ride_faster() {
    let speed_after = |crosses: bool, away: u64| {
        let mut west = kernel(Tick(FIRST), WEST, 1);
        let mut east = kernel(Tick(FIRST), EAST, 2);
        let mut ann = Client::new(ANN);
        let mut rides = west.walkers().map(|walker| walker.state);
        let ride = rides.next().expect("a ride");
        drop(rides);
        ann.board = Some(ride.id);
        ann.speed = 12.0;
        ann.way = 1.0;
        let input = |ann: &mut Client, now: u64| Input {
            entity: ANN,
            connection: 1,
            sequence: u32::try_from(now).expect("small"),
            seen: Tick(now),
            wish: Wish::STAY,
            shots: Shots::NONE,
            board: ann.board.map(Board::In),
            motion: ann.motion(),
        };
        west.enter(&input(&mut ann, FIRST), ride.position);
        for now in FIRST..FIRST + 100 {
            let input = input(&mut ann, now);
            Kernel::step(&mut west, Tick(now + 1), &[input]);
            ann.see(west.walkers().find(|walker| walker.state.id == ANN));
        }
        let gone = crosses.then(|| west.release(ANN).expect("in the west"));
        for now in FIRST + 100..FIRST + 100 + away {
            input(&mut ann, now);
            Kernel::step(&mut west, Tick(now + 1), &[]);
            Kernel::step(&mut east, Tick(now + 1), &[]);
        }
        let zone = match gone {
            Some((traveller, drives)) => {
                east.admit(ANN, traveller, drives);
                &mut east
            }
            None => &mut west,
        };
        let now = FIRST + 100 + away;
        let input = input(&mut ann, now);
        Kernel::step(zone, Tick(now + 1), &[input]);
        let own = zone.walkers().find(|walker| walker.state.id == ANN);
        own.expect("in the world").state.velocity.x
    };
    for away in [1, 4, 8, 12, 20] {
        assert_eq!(speed_after(true, away), 12.0, "{away} ticks");
        assert_eq!(speed_after(false, away), 12.0, "{away} ticks");
    }
}

/// Bob is just far enough to be of the east, and the ride not quite.
#[test]
fn a_player_gets_in_a_ride_where_both_almost_change_zone() {
    let mut game = Game::new(3, Faults::NONE, [beside(-30.0), beside(75.5)]);
    let ride = game.ride_of(WEST);
    game.gets_in(0, ride);
    game.drives_to(0, 73.0);
    game.gets_out(0);
    assert_eq!((game.has(ride).0, game.has(BOB).0), (WEST, EAST));
    game.gets_in(1, ride);
}

#[test]
fn a_ride_that_comes_back_soon_goes_home_as_before() {
    let mut game = Game::new(6, Faults::NONE, [beside(-30.0), beside(-120.0)]);
    let ride = game.ride_of(WEST);
    let home = game.has(ride).1.position;
    game.gets_in(0, ride);
    game.drives_to(0, 110.0);
    game.drives_to(0, -90.0);
    game.wait(125 * TICKS_PER_SECOND);
    assert_eq!(game.ride_of(WEST), ride, "nothing took its place");
    game.gets_out(0);
    game.wait(125 * TICKS_PER_SECOND);
    assert_eq!(game.has(ride).1.position, home);
}

/// Both zones have the same lanes, and the nearest ones are on the line.
#[test]
fn two_zones_never_park_at_the_same_place() {
    let parked = |zone: ZoneId| {
        let mut world = still_world(&[]);
        world.lanes = grid::grid(4, &[40.0]);
        let kernel = Simulation::new(world, walker(), Tick(FIRST))
            .inhabited(Box::new(Roads), 0)
            .with_rides_where(10, move |place| MAP.owner(place) == zone);
        assert_eq!(kernel.parked(), 10);
        let places = kernel.walkers().map(|walker| walker.state.position);
        places.collect::<Vec<_>>()
    };
    for (zone, places) in [WEST, EAST].map(|zone| (zone, parked(zone))) {
        for place in places {
            assert_eq!(MAP.owner(place), zone, "{place:?}");
        }
    }
}

fn rides_at(game: &Game, place: Vec3) -> usize {
    let all = game.all().into_iter();
    all.filter(|(id, (_, walker))| id.0 >= FIRST_PARKED && walker.state.position == place)
        .count()
}

/// Until the store has heard of the ride, only its server knows its place: that takes a few ticks after a map.
#[test]
fn a_ride_goes_with_its_place_when_its_server_dies_while_the_ground_changes_hands() {
    for ticks in 2..10 {
        let mut game = Game::new(1, Faults::NONE, [beside(-30.0), beside(-120.0)]);
        let home = game.has(game.ride_of(WEST)).1.position;
        game.redraw(MOVED);
        game.wait(ticks);
        game.dies(WEST);
        game.wait(400 * TICKS_PER_SECOND);
        assert_eq!(rides_at(&game, home), 1, "dead after {ticks} ticks");
    }
}

#[test]
fn a_ride_goes_with_its_place_when_no_server_has_its_zone_as_the_map_changes() {
    let mut game = Game::new(1, Faults::NONE, [beside(-30.0), beside(-120.0)]);
    let ride = game.ride_of(WEST);
    let home = game.has(ride).1.position;
    // The store knows it once it has changed zone.
    for map in [MOVED, MAP] {
        game.redraw(map);
        game.wait(100);
    }
    game.zones[0] = None;
    game.wait(40);
    game.redraw(MOVED);
    game.wait(60);
    game.start(WEST);
    game.wait(400 * TICKS_PER_SECOND);
    assert_eq!(rides_at(&game, home), 1);
    assert_eq!(game.has(ride).0, EAST);
}
