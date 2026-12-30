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
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use boxes::{apart, assert_apart};
use common::{still_world, walker};
use grid::{Roads, STREET, flat, grid};
use shapes::ring;
use worldsim_bus::{
    Faults, MemoryNetwork, MemoryZoneBus, MustArrive, Passing, Place, ZoneBus, ZoneNews,
};
use worldsim_core::{EntityId, EntityState, Shots, Tick, Vec3, Wish, ZoneId};
use worldsim_navigation::{LaneId, Lanes};
use worldsim_snapshots::{MemorySnapshots, MemoryStore};
use worldsim_world_messages::{Delivery, Ticket, Timestamp, TooLarge};
use worldsim_zone_server::{Area, Border, Cuts, FIRST_RIDE, Input, Kernel, Part, Simulation};
use worldsim_zones::ZoneLayout;

const FIRST: u64 = 1000;
const SECOND: u64 = 20;
const BAD: Faults = Faults {
    lost: 20,
    repeated: 20,
    longest_delay: 4,
};

/// Four zones that meet at a point.
#[derive(Clone, Copy)]
struct Quarters(f32, f32);

impl ZoneLayout for Quarters {
    fn owner(&self, at: Vec3) -> ZoneId {
        ZoneId(u32::from(at.x >= self.0) + 2 * u32::from(at.y >= self.1))
    }

    fn neighbors(&self, zone: ZoneId) -> Vec<ZoneId> {
        (0..4).map(ZoneId).filter(|&other| other != zone).collect()
    }
}

/// Holds everything of one kind back for a while, then for another while. What comes later can then overtake it. The bus
/// itself delays each message on its own, so the news of the last ticks always get through.
struct Late {
    bus: MemoryZoneBus,
    clock: Rc<Cell<u64>>,
    /// `None` holds nothing back.
    seed: Option<u64>,
    /// By the tick at which each arrives, then in the order in which they came.
    held: BTreeMap<(u64, usize), ZoneNews>,
    came: usize,
}

impl Late {
    fn delay(&self, news: &ZoneNews) -> u64 {
        let (Some(seed), kind) = (
            self.seed,
            match news {
                ZoneNews::Passing(Passing::Lanes(_)) => 1,
                ZoneNews::MustArrive { .. } => 2,
                ZoneNews::Passing(_) | ZoneNews::Acknowledged(_) => return 0,
            },
        ) else {
            return 0;
        };
        let stretch = (seed * 31 + kind) * 1009 + self.clock.get() / 110;
        match (stretch * 2_654_435_761) >> 7 & 3 {
            0 | 1 => 0,
            2 => 60,
            _ => 160,
        }
    }
}

impl ZoneBus for Late {
    fn send(&mut self, message: Passing) -> Result<(), TooLarge> {
        self.bus.send(message)
    }

    fn send_until_acknowledged(&mut self, message: MustArrive) -> Result<Ticket, TooLarge> {
        self.bus.send_until_acknowledged(message)
    }

    fn give_up(&mut self, ticket: Ticket) {
        self.bus.give_up(ticket);
    }

    fn receive(&mut self) -> Option<ZoneNews> {
        while let Some(news) = self.bus.receive() {
            let due = self.clock.get() + self.delay(&news);
            self.came += 1;
            self.held.insert((due, self.came), news);
        }
        let first = self.held.first_entry()?;
        (first.key().0 <= self.clock.get()).then(|| first.remove())
    }

    fn acknowledge(&mut self, delivery: Delivery) {
        self.bus.acknowledge(delivery);
    }
}

type Zone = (Border<Late, MemoryStore>, Simulation);

struct Game {
    now: u64,
    /// The same, for the buses.
    clock: Rc<Cell<u64>>,
    late: Option<u64>,
    bus: MemoryNetwork,
    snapshots: MemorySnapshots,
    zones: Vec<Option<Zone>>,
    servers: u32,
    lanes: Lanes,
    map: Quarters,
    /// Whether rides may touch: a server died close to a change of map.
    rough: bool,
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
            clock: Rc::new(Cell::new(FIRST)),
            late: None,
            bus: MemoryNetwork::new(seed, faults, Timestamp(0)),
            snapshots: MemorySnapshots::default(),
            zones: (0..4).map(|_| None).collect(),
            servers: 0,
            lanes,
            map: Quarters(0.0, 0.0),
            rough: false,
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
        let bus = Late {
            bus: self.bus.zone(Place::Zone(zone)),
            clock: Rc::clone(&self.clock),
            seed: self.late.map(|seed| seed * 4 + u64::from(zone.0)),
            held: BTreeMap::new(),
            came: 0,
        };
        let store = self.snapshots.store();
        let border = Border::new(zone, Box::new(self.map), Vec3::default(), bus, store)
            .numbered(self.servers);
        let mut world = still_world(&[]);
        let side = |on: usize| if on == 0 { -60.0 } else { 60.0 };
        world.start = Vec3::new(side(number % 2), side(number / 2), 0.0);
        let cuts = Cuts::new(&self.lanes, |at| self.map.owner(at));
        let kernel = Simulation::new(world, walker(), Tick(self.now))
            .numbered(self.servers)
            .inhabited(Box::new(Roads), 0)
            .with_traffic_in(self.lanes.clone(), self.own, Some((zone, cuts)));
        self.zones[number] = Some((border, kernel));
    }

    /// From the next tick on, the four zones meet elsewhere.
    fn redraw(&mut self, map: Quarters) {
        self.map = map;
        for (zone, running) in (0..).map(ZoneId).zip(&mut self.zones) {
            if let Some((border, kernel)) = running {
                border.redraw(Box::new(map), Tick(self.now + 1));
                kernel.redraw(Area {
                    zone,
                    owner: Arc::new(move |at| map.owner(at)),
                    start: None,
                    characters: 0,
                });
            }
        }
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
        self.clock.set(self.now);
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
        if !self.rough {
            assert_apart(&states, usize::try_from(self.now).expect("a short game"));
        }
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

    /// Makes someone stand a few meters after each cut for 10 s, so that whoever crosses stops there.
    fn stand_after_the_cuts(&mut self) {
        let map = self.map;
        let cuts = Cuts::new(&self.lanes, |at| map.owner(at));
        for (id, lane) in (0..).map(LaneId).zip(self.lanes.iter()) {
            if let Part::Cut(_, along, to) = cuts.part(id)
                && let Some((_, kernel)) = &mut self.zones[to.0 as usize]
            {
                let input = Input {
                    entity: EntityId(1 + u64::from(id.0)),
                    connection: self.now,
                    sequence: 1,
                    seen: Tick(self.now),
                    wish: Wish::STAY,
                    shots: Shots::NONE,
                    board: None,
                    motion: None,
                };
                kernel.enter(&input, lane.at(along + 5.0));
            }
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

/// One that a server before this one handed over can come at any moment, at full speed. Its rear is then before the cut.
#[test]
fn a_new_server_places_no_ride_where_one_can_have_just_crossed() {
    let lanes = ring(flat(17.0, 23.0), 60.0, 4, STREET);
    let mut game = Game::new(1, Faults::NONE, lanes.clone(), 50);
    let cuts = Cuts::new(&lanes, |at| game.map.owner(at));
    game.run(1);
    let rides = game.rides();
    assert!(rides.len() > 10);
    for (id, lane) in (0..).map(LaneId).zip(lanes.iter()) {
        let Part::Cut(from, along, to) = cuts.part(id) else {
            continue;
        };
        for (zone, ride) in &rides {
            // From the middle of a ride of 3.8 m or more, in a straight line.
            let away = apart(ride.position, lane.at(along));
            assert!(*zone != from.0 as usize || away > 16.0, "{ride:?}");
            assert!(*zone != to.0 as usize || away > 17.5, "{ride:?}");
        }
    }
}

/// Where rides stand and go close behind each other, each step of the way counts.
#[test]
fn rides_in_a_queue_never_touch_when_servers_die_and_messages_are_very_late() {
    let mut crossed = 0;
    for seed in 0..12 {
        let lanes = ring(flat(17.0, 23.0), 60.0, 4, STREET);
        let mut game = Game::new(seed, BAD, lanes, 9);
        game.late = Some(seed);
        for zone in 0..4 {
            game.start(zone);
        }
        for round in 0..12 {
            game.stand_after_the_cuts();
            game.run(4 * SECOND + (seed * 7 + round * 31) % 97);
            let zone = usize::try_from(seed + round).expect("small") % 4;
            let both = round % 3 == 0;
            game.zones[zone] = None;
            if both {
                game.zones[(zone + 1) % 4] = None;
            }
            game.run((seed + round) % 3 * 10);
            game.start(zone);
            if both {
                game.start((zone + 1) % 4);
            }
        }
        crossed += game.crossed;
    }
    assert!(crossed > 50, "only {crossed} crossed");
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

/// Where the zones meet: a street or two farther each time, so that some junctions change hands and others do not.
fn meeting_point(round: u64) -> Quarters {
    const POINTS: [(f32, f32); 6] = [
        (0.0, 0.0),
        (125.0, 0.0),
        (125.0, -125.0),
        (-125.0, 125.0),
        (0.0, 125.0),
        (400.0, 400.0),
    ];
    let (east, north) = POINTS[usize::try_from(round).expect("small") % POINTS.len()];
    Quarters(east, north)
}

#[test]
fn rides_go_on_when_their_junction_changes_hands_and_never_touch() {
    for seed in 0..6 {
        let mut game = Game::new(seed, BAD, grid(4, &[120.0]), 10);
        game.run(1);
        let all = game.last.len();
        for round in 1..14 {
            game.run(10 * SECOND + (seed * 7 + round * 13) % 40);
            game.redraw(meeting_point(seed + round));
        }
        game.run(20 * SECOND);
        assert_eq!(game.last.len(), all);
        assert_eq!(game.seen_in(10 * SECOND), all, "none is lost");
        game.all_go(60 * SECOND);
    }
}

/// How long a ride stands when its junction changes hands on a good bus.
#[test]
fn a_ride_hardly_waits_when_its_junction_changes_hands() {
    let mut game = Game::new(1, Faults::NONE, grid(4, &[120.0]), 10);
    let mut waits = 0;
    for round in 0..12 {
        game.redraw(meeting_point(round));
        for _ in 0..12 * SECOND {
            game.tick();
            for (ride, (_, seen, _)) in &game.last {
                let ticks = game.now - seen;
                assert!(ticks <= 3, "{ride:?} was nowhere for {ticks} ticks");
                waits += u32::from(ticks == 3);
            }
        }
    }
    assert!(waits > 100, "only {waits} changed zone");
}

#[test]
fn rides_never_touch_when_servers_die_between_two_maps() {
    for seed in 0..6 {
        let mut game = Game::new(seed, BAD, grid(4, &[120.0]), 10);
        for round in 1..7 {
            game.run(12 * SECOND + seed * 7);
            game.redraw(meeting_point(seed + round));
            game.run(12 * SECOND);
            let zone = usize::try_from(seed + round).expect("small") % 4;
            game.zones[zone] = None;
            game.run((round % 4) * 15);
            game.start(zone);
        }
        game.run(30 * SECOND);
        game.all_go(60 * SECOND);
    }
}

/// `design-crash` of `proofs/lane-switch`: rides can then touch for a while, but nobody waits for ever.
#[test]
fn rides_go_on_when_servers_die_as_the_map_changes() {
    for seed in 0..12 {
        let mut game = Game::new(seed, BAD, grid(4, &[120.0]), 8);
        game.rough = true;
        for round in 1..6 {
            game.run(12 * SECOND);
            let zone = usize::try_from(seed + round).expect("small") % 4;
            let before = seed % 2 == 0;
            if before {
                game.zones[zone] = None;
                game.run(seed % 5);
            }
            game.redraw(meeting_point(seed + round));
            game.run(seed % 7);
            game.zones[zone] = None;
            game.run((round % 4) * 15);
            game.start(zone);
        }
        game.run(30 * SECOND);
        game.all_go(90 * SECOND);
    }
}
