//! Rides of the traffic that change zone, on a bus that loses, repeats and delays messages, with servers that die
//! (`proofs/lane` and `proofs/handover`).

#![allow(
    clippy::expect_used,
    reason = "a made-up world that is wrong fails the test"
)]

#[path = "common/boxes.rs"]
mod boxes;
mod common;
#[path = "common/grid.rs"]
mod grid;
#[path = "common/shapes.rs"]
mod shapes;

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use boxes::{apart, assert_apart};
use common::{still_world, walker};
use grid::{Roads, STREET, flat, grid};
use shapes::ring;
use worldsim_bus::{Faults, MemoryNetwork, MemoryZoneBus, Place};
use worldsim_core::{EntityId, EntityState, Tick, Vec3, ZoneId};
use worldsim_navigation::Lanes;
use worldsim_snapshots::{MemorySnapshots, MemoryStore};
use worldsim_world_messages::Timestamp;
use worldsim_zone_server::{Border, Cuts, FIRST_RIDE, Kernel, Simulation};
use worldsim_zones::ZoneLayout;

const FIRST: u64 = 1000;
const SECOND: u64 = 20;
const BAD: Faults = Faults {
    lost: 20,
    repeated: 20,
    longest_delay: 4,
};

/// Four zones that meet at the origin.
#[derive(Clone, Copy)]
struct Quarters;

impl ZoneLayout for Quarters {
    fn owner(&self, at: Vec3) -> ZoneId {
        ZoneId(u32::from(at.x >= 0.0) + 2 * u32::from(at.y >= 0.0))
    }

    fn neighbors(&self, zone: ZoneId) -> Vec<ZoneId> {
        (0..4).map(ZoneId).filter(|&other| other != zone).collect()
    }
}

type Zone = (Border<MemoryZoneBus, MemoryStore>, Simulation);

struct Game {
    now: u64,
    bus: MemoryNetwork,
    snapshots: MemorySnapshots,
    zones: Vec<Option<Zone>>,
    servers: u32,
    lanes: Lanes,
    /// How many rides each new server makes.
    own: usize,
    /// Each ride as last seen, and when.
    last: BTreeMap<EntityId, (EntityState, u64, usize)>,
    crossed: u32,
}

impl Game {
    fn new(seed: u64, faults: Faults, lanes: Lanes, own: usize) -> Self {
        let mut game = Self {
            now: FIRST,
            bus: MemoryNetwork::new(seed, faults, Timestamp(0)),
            snapshots: MemorySnapshots::default(),
            zones: (0..4).map(|_| None).collect(),
            servers: 0,
            lanes,
            own,
            last: BTreeMap::new(),
            crossed: 0,
        };
        for zone in 0..4 {
            game.start(zone);
        }
        game
    }

    fn start(&mut self, number: usize) {
        let zone = ZoneId(u32::try_from(number).expect("few zones"));
        self.servers += 1;
        let bus = self.bus.zone(Place::Zone(zone));
        let store = self.snapshots.store();
        let border = Border::new(zone, Box::new(Quarters), Vec3::default(), bus, store)
            .numbered(self.servers);
        let mut world = still_world(&[]);
        let side = |on: usize| if on == 0 { -60.0 } else { 60.0 };
        world.start = Vec3::new(side(number % 2), side(number / 2), 0.0);
        let cuts = Cuts::new(&self.lanes, |at| Quarters.owner(at));
        let kernel = Simulation::new(world, walker(), Tick(self.now))
            .numbered(self.servers)
            .inhabited(Box::new(Roads), 0)
            .with_traffic_in(self.lanes.clone(), self.own, Some((zone, cuts)));
        self.zones[number] = Some((border, kernel));
    }

    fn rides(&self) -> Vec<(usize, EntityState)> {
        let zones = self.zones.iter().enumerate();
        zones
            .filter_map(|(number, zone)| Some((number, &zone.as_ref()?.1)))
            .flat_map(|(number, kernel)| kernel.walkers().map(move |walker| (number, walker.state)))
            .filter(|(_, state)| state.id.0 >= FIRST_RIDE)
            .collect()
    }

    /// Moves everyone, then checks that each ride is in one place, goes on from where it was, and touches no other.
    fn tick(&mut self) {
        self.now += 1;
        let tick = u32::try_from(self.now - FIRST).expect("a short game");
        self.snapshots.advance(Duration::from_millis(50) * tick);
        self.bus.advance(Timestamp(0));
        for (border, kernel) in self.zones.iter_mut().flatten() {
            border.before(kernel, Tick(self.now), &mut Vec::new());
            Kernel::step(kernel, Tick(self.now), &[]);
        }
        let rides = self.rides();
        let ids: BTreeSet<EntityId> = rides.iter().map(|(_, state)| state.id).collect();
        assert_eq!(ids.len(), rides.len(), "a ride is in two zones");
        let states: Vec<EntityState> = rides.iter().map(|&(_, state)| state).collect();
        assert_apart(&states, usize::try_from(self.now).expect("a short game"));
        for (zone, state) in rides {
            if let Some((was, _, before)) = self.last.get(&state.id) {
                let gone = apart(was.position, state.position);
                assert!(gone < 1.6, "{was:?} jumped to {state:?}");
                self.crossed += u32::from(*before != zone);
            }
            self.last.insert(state.id, (state, self.now, zone));
        }
        for (border, kernel) in self.zones.iter_mut().flatten() {
            border.after(kernel);
        }
    }

    fn run(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.tick();
        }
    }

    /// How many rides anyone has seen in the last ticks.
    fn seen_in(&self, ticks: u64) -> usize {
        let lately = |&&(_, at, _): &&(EntityState, u64, usize)| self.now - at < ticks;
        self.last.values().filter(lately).count()
    }

    /// Checks that every ride goes on in the next ticks.
    fn all_go(&mut self, ticks: u64) {
        let mut gone: BTreeMap<EntityId, f32> = BTreeMap::new();
        let mut before: BTreeMap<EntityId, EntityState> = BTreeMap::new();
        for _ in 0..ticks {
            self.tick();
            for (_, state) in self.rides() {
                if let Some(was) = before.insert(state.id, state) {
                    *gone.entry(state.id).or_default() += apart(was.position, state.position);
                }
            }
        }
        assert!(!gone.is_empty());
        for (id, far) in gone {
            assert!(far > 20.0, "{id:?} went {far} m in {ticks} ticks");
        }
    }
}

#[test]
fn rides_go_on_in_the_next_zone_and_never_touch() {
    for seed in 0..6 {
        let mut game = Game::new(seed, BAD, grid(4, &[120.0]), 10);
        game.run(1);
        let all = game.last.len();
        assert!(all > 35, "only {all} found room");
        game.run(120 * SECOND);
        assert_eq!(game.last.len(), all);
        // A crossing starts again when a message is lost.
        assert_eq!(game.seen_in(10 * SECOND), all, "none is lost");
        assert!(game.crossed > 60, "only {} crossed", game.crossed);
        game.all_go(60 * SECOND);
    }
}

#[test]
fn rides_never_touch_when_servers_die() {
    let mut crossed = 0;
    for seed in 0..6 {
        let mut game = Game::new(seed, BAD, grid(4, &[120.0]), 10);
        for round in 0..8 {
            game.run(5 * SECOND + (seed * 7 + round * 13) % 40);
            let first = usize::try_from(seed + round).expect("small") % 4;
            // Sometimes two at once, sometimes a while before the next server.
            let both = round % 3 == 0;
            let dead: Vec<usize> = if both {
                vec![first, (first + 1) % 4]
            } else {
                vec![first]
            };
            for &zone in &dead {
                game.zones[zone] = None;
            }
            game.run((round % 4) * 15);
            for &zone in &dead {
                game.start(zone);
            }
        }
        game.run(30 * SECOND);
        game.all_go(60 * SECOND);
        crossed += game.crossed;
    }
    assert!(crossed > 250, "only {crossed} crossed");
}

/// Where rides stand and go close behind each other, each step of the way counts.
#[test]
fn rides_in_a_queue_never_touch_when_servers_die_and_messages_are_very_late() {
    let faults = Faults {
        lost: 50,
        repeated: 40,
        longest_delay: 30,
    };
    let mut crossed = 0;
    for seed in 0..40 {
        let lanes = ring(flat(17.0, 23.0), 60.0, 4, STREET);
        let mut game = Game::new(seed, faults, lanes, 9);
        for round in 0..12 {
            game.run(4 * SECOND + (seed * 7 + round * 31) % 97);
            let zone = usize::try_from(seed + round).expect("small") % 4;
            game.zones[zone] = None;
            game.run((seed + round) % 3 * 10);
            game.start(zone);
        }
        crossed += game.crossed;
    }
    assert!(crossed > 500, "only {crossed} crossed");
}

#[test]
fn without_a_server_next_door_rides_wait_before_the_cut_and_go_on_later() {
    let mut game = Game::new(1, Faults::NONE, grid(4, &[120.0]), 10);
    game.zones[1] = None;
    game.run(60 * SECOND);
    let crossed = game.crossed;
    let there = |game: &Game| {
        let rides = game.rides();
        rides.iter().filter(|(zone, _)| *zone == 1).count()
    };
    assert_eq!(there(&game), 0);
    game.start(1);
    game.run(60 * SECOND);
    assert!(there(&game) > 0);
    assert!(game.crossed > crossed);
    game.all_go(60 * SECOND);
}
