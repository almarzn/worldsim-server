//! The players of a zone: their inputs, where they appear, and when they leave.

#![allow(
    clippy::expect_used,
    reason = "a made-up world that is wrong fails the test"
)]

mod common;

use std::{
    collections::BTreeSet,
    num::{NonZeroU16, NonZeroUsize},
    time::Duration,
};

use common::{Block, Random, geometry, walker, world};
use worldsim_core::{EntityId, Shots, Tick, Vec3, Wish, ZoneId};
use worldsim_navigation::{Agent, Ball, Lanes, Navmesh, Way, World as Prepared};
use worldsim_urban_rules::Urban;
use worldsim_zone_server::{
    Input, LoadError, Pace, Simulation, Walker, World, load_world, start_in,
};
use worldsim_zones::{FixedGrid, ZoneLayout};

const LOADED: Tick = Tick(1000);

fn plain(half: f32, blocks: &[Block]) -> Simulation {
    let geometry = geometry(&[[-half, -half, half, half]], blocks);
    Simulation::new(world(&geometry, walker()), walker(), LOADED)
}

fn wish(east: f32, north: f32) -> Wish {
    Wish::new(east, north).expect("finite")
}

fn input(entity: u64, connection: u64, sequence: u32, wish: Wish) -> Input {
    Input {
        entity: EntityId(entity),
        connection,
        sequence,
        seen: LOADED,
        wish,
        shots: Shots::NONE,
        board: None,
        motion: None,
    }
}

fn walkers(simulation: &Simulation) -> Vec<Walker> {
    simulation.walkers().collect()
}

fn step(simulation: &mut Simulation, inputs: &[Input]) {
    simulation.step(Tick(simulation.tick().0 + 1), inputs);
}

/// The number of the last packet that moved a player.
fn sequence(walker: &Walker) -> u32 {
    walker.controlled.expect("a player").sequence
}

/// Where the only entity is, and the last packet that counted.
fn only(simulation: &Simulation) -> (f32, (u64, u32)) {
    let all = walkers(simulation);
    assert_eq!(all.len(), 1);
    let by = all[0].controlled.expect("a player");
    (all[0].state.position.x, (by.connection, by.sequence))
}

#[test]
fn an_entity_appears_at_its_first_input_and_walks_as_it_wishes() {
    let mut simulation = plain(20.0, &[]);
    step(&mut simulation, &[input(1, 5, 1, wish(1.0, 0.0))]);
    let first = walkers(&simulation)[0];
    assert_eq!(first.state.id, EntityId(1));
    step(&mut simulation, &[]);
    let then = walkers(&simulation)[0];
    assert!((then.state.position.x - first.state.position.x - 0.2).abs() < 1e-4);
    assert!((then.state.velocity.x - 4.0).abs() < 1e-2);
    step(&mut simulation, &[input(1, 5, 2, wish(0.0, -0.5))]);
    let turned = walkers(&simulation)[0];
    assert!((turned.state.velocity.y + 2.0).abs() < 1e-2);
    assert!((turned.state.heading + std::f32::consts::FRAC_PI_2).abs() < 1e-4);
    step(&mut simulation, &[input(1, 5, 3, Wish::STAY)]);
    let stopped = walkers(&simulation)[0];
    assert_eq!(stopped.state.velocity, worldsim_core::Vec3::default());
    assert_eq!(stopped.state.heading, turned.state.heading);
}

#[test]
fn a_packet_that_is_not_newer_changes_nothing() {
    let east = wish(1.0, 0.0);
    let west = wish(-1.0, 0.0);
    let mut clean = plain(20.0, &[]);
    let mut noisy = plain(20.0, &[]);
    for simulation in [&mut clean, &mut noisy] {
        step(simulation, &[input(1, 5, 10, east)]);
    }
    let stale = [
        ("repeated", input(1, 5, 10, west)),
        ("older", input(1, 5, 9, west)),
        ("of an earlier connection", input(1, 4, 99, west)),
    ];
    for (what, packet) in stale {
        step(&mut clean, &[]);
        step(&mut noisy, &[packet]);
        assert_eq!(walkers(&noisy), walkers(&clean), "a {what} packet");
    }
    // A later connection starts its sequence again.
    step(&mut noisy, &[input(1, 6, 1, west)]);
    assert_eq!(only(&noisy).1, (6, 1));
    assert!(walkers(&noisy)[0].state.velocity.x < 0.0);
}

#[test]
fn a_packet_sent_before_the_load_was_seen_changes_nothing() {
    let mut simulation = plain(20.0, &[]);
    let old = Input {
        seen: Tick(LOADED.0 - 1),
        ..input(1, 5, 1, wish(1.0, 0.0))
    };
    step(&mut simulation, &[old]);
    assert_eq!(walkers(&simulation), [], "it made an entity appear");
    step(&mut simulation, &[input(1, 5, 2, Wish::STAY)]);
    let before = walkers(&simulation);
    step(&mut simulation, &[Input { sequence: 3, ..old }]);
    assert_eq!(walkers(&simulation), before);
}

#[test]
fn without_input_an_entity_stops_after_half_a_second_and_leaves_after_ten() {
    let mut simulation = plain(20.0, &[]);
    step(&mut simulation, &[input(1, 5, 1, wish(1.0, 0.0))]);
    let start = only(&simulation).0;
    for _ in 0..30 {
        step(&mut simulation, &[]);
    }
    // Nine ticks of walking: at the tenth without input, it stands.
    assert!((only(&simulation).0 - start - 9.0 * 0.2).abs() < 1e-3);
    for _ in 30..199 {
        step(&mut simulation, &[]);
    }
    assert_eq!(walkers(&simulation).len(), 1);
    step(&mut simulation, &[]);
    assert_eq!(walkers(&simulation), []);
    // What it sent before it left does not bring it back.
    step(&mut simulation, &[input(1, 5, 1, wish(1.0, 0.0))]);
    step(&mut simulation, &[input(1, 4, 7, wish(1.0, 0.0))]);
    assert_eq!(walkers(&simulation), []);
    step(&mut simulation, &[input(1, 5, 2, Wish::STAY)]);
    assert_eq!(walkers(&simulation), []);
    let gone = Tick(LOADED.0 + 201);
    let after = |seen, connection, sequence| Input {
        seen,
        ..input(1, connection, sequence, Wish::STAY)
    };
    step(&mut simulation, &[after(Tick(gone.0 - 1), 5, 3)]);
    assert_eq!(walkers(&simulation), [], "sent while it was still there");
    step(&mut simulation, &[after(gone, 5, 4)]);
    assert_eq!(only(&simulation).1, (5, 4));
}

/// The new gateway has a clock that is late, so its number is lower than that of the connection before.
#[test]
fn a_player_whose_entity_left_comes_back_with_any_connection() {
    let mut simulation = plain(20.0, &[]);
    step(&mut simulation, &[input(1, 9, 1, Wish::STAY)]);
    while !walkers(&simulation).is_empty() {
        step(&mut simulation, &[]);
    }
    let gone = simulation.tick();
    step(&mut simulation, &[]);
    let back = Input {
        seen: gone,
        ..input(1, 5, 1, Wish::STAY)
    };
    step(&mut simulation, &[back]);
    assert_eq!(only(&simulation).1, (5, 1));
}

#[test]
fn entities_never_appear_at_the_same_place() {
    let block = [Block::new((2.0, 1.0), (1.0, 1.0), 0.4)];
    let mut simulation = plain(20.0, &block);
    let inputs: Vec<Input> = (0..200).map(|id| input(id, 1, 1, Wish::STAY)).collect();
    // All at once, then one by one.
    step(&mut simulation, &inputs[..150]);
    for one in &inputs[150..] {
        step(&mut simulation, std::slice::from_ref(one));
    }
    let all = walkers(&simulation);
    assert_eq!(all.len(), 200);
    for (i, a) in all.iter().enumerate() {
        let at = a.state.position;
        assert!(
            block[0].distance(at) >= 0.4 - 2e-3,
            "{at:?} is in the block"
        );
        assert!(at.x.hypot(at.y) < 15.0, "{at:?} is far from the start");
        for b in &all[i + 1..] {
            let other = b.state.position;
            assert!(
                (at.x - other.x).hypot(at.y - other.y) >= 0.8,
                "{at:?} {other:?}"
            );
        }
    }
}

#[test]
fn nobody_appears_when_no_place_is_left_and_it_can_later() {
    // Room for a few bodies only.
    let mut simulation = plain(1.5, &[]);
    let inputs: Vec<Input> = (0..40).map(|id| input(id, 1, 1, Wish::STAY)).collect();
    step(&mut simulation, &inputs);
    let room = walkers(&simulation).len();
    assert!((4..40).contains(&room), "{room}");
    assert_eq!(simulation.turned_away(), 40 - room as u64);
    let out = 39;
    assert!(walkers(&simulation).iter().all(|w| w.state.id.0 != out));
    // The others go quiet and leave. The one that keeps asking gets in.
    for sequence in 2..260 {
        step(&mut simulation, &[input(out, 1, sequence, Wish::STAY)]);
    }
    assert_eq!(walkers(&simulation).len(), 1);
    assert_eq!(walkers(&simulation)[0].state.id.0, out);
}

#[test]
fn nobody_appears_where_the_start_cannot_be_walked_to() {
    // A closed yard next to the start, too far from it to be the first place.
    let walls = [
        Block::new((4.0, 0.0), (0.2, 2.2), 0.0),
        Block::new((8.0, 0.0), (0.2, 2.2), 0.0),
        Block::new((6.0, 2.0), (2.2, 0.2), 0.0),
        Block::new((6.0, -2.0), (2.2, 0.2), 0.0),
    ];
    let mut simulation = plain(20.0, &walls);
    let inputs: Vec<Input> = (0..300).map(|id| input(id, 1, 1, Wish::STAY)).collect();
    step(&mut simulation, &inputs);
    for walker in walkers(&simulation) {
        let at = walker.state.position;
        assert!(
            !(4.2..7.8).contains(&at.x) || at.y.abs() > 1.8,
            "{at:?} is in the yard"
        );
    }
}

/// A run of players who come, walk and go, by a fixed seed. Returns every state of every tick.
fn run(seed: u64) -> Vec<u32> {
    let mut random = Random(seed);
    let blocks: Vec<Block> = (0..20)
        .map(|_| {
            Block::new(
                (random.between(-15.0, 15.0), random.between(-15.0, 15.0)),
                (random.between(0.2, 2.0), random.between(0.2, 2.0)),
                random.between(0.0, 3.0),
            )
        })
        .collect();
    let mut simulation = plain(20.0, &blocks);
    let mut states = Vec::new();
    for tick in 0..150 {
        let inputs: Vec<Input> = (0..random.below(60))
            .map(|_| {
                let (east, north) = random.direction();
                let entity = u64::from(random.below(80));
                input(
                    entity,
                    1,
                    tick + u32::from(random.below(3)),
                    wish(east, north),
                )
            })
            .collect();
        step(&mut simulation, &inputs);
        for walker in simulation.walkers() {
            let s = walker.state;
            states.push(u32::try_from(s.id.0).expect("small"));
            states.extend(
                [
                    s.position.x,
                    s.position.y,
                    s.position.z,
                    s.velocity.x,
                    s.velocity.y,
                    s.heading,
                ]
                .map(f32::to_bits),
            );
            states.push(sequence(&walker));
        }
    }
    states
}

#[test]
fn the_same_inputs_give_the_same_states_bit_for_bit() {
    let first = run(5);
    assert!(first.len() > 40_000);
    assert!(first == run(5), "two runs differ");
    assert!(first != run(6), "the seed changes nothing");
}

/// 1,000 players who walk and turn among blocks. Returns every state of every tick.
fn run_on(threads: usize) -> Vec<[u32; 9]> {
    let mut random = Random(9);
    let blocks: Vec<Block> = (0..60)
        .map(|_| {
            Block::new(
                (random.between(-40.0, 40.0), random.between(-40.0, 40.0)),
                (random.between(0.2, 3.0), random.between(0.2, 3.0)),
                random.between(0.0, 3.0),
            )
        })
        .collect();
    let threads = NonZeroUsize::new(threads).expect("at least one");
    let mut simulation = plain(50.0, &blocks).on_threads(threads).expect("threads");
    let mut states = Vec::new();
    for tick in 0..60 {
        let inputs: Vec<Input> = (0..1000)
            .filter_map(|entity| {
                let (east, north) = random.direction();
                let turns = tick < 6 || random.below(8) == 0;
                turns.then(|| input(entity, 1, tick, wish(east, north)))
            })
            .collect();
        step(&mut simulation, &inputs);
        states.extend(simulation.walkers().map(|walker| {
            let s = walker.state;
            [
                u32::try_from(s.id.0).expect("small"),
                sequence(&walker),
                s.position.x.to_bits(),
                s.position.y.to_bits(),
                s.position.z.to_bits(),
                s.velocity.x.to_bits(),
                s.velocity.y.to_bits(),
                s.velocity.z.to_bits(),
                s.heading.to_bits(),
            ]
        }));
    }
    states
}

#[test]
fn any_number_of_threads_gives_the_same_states_bit_for_bit() {
    let one = run_on(1);
    assert!(one.len() > 50_000, "{} states", one.len());
    for threads in [2, 3, 8] {
        assert!(one == run_on(threads), "{threads} threads differ from one");
    }
}

#[test]
fn a_late_tick_is_followed_by_one_tick_and_then_the_normal_pace() {
    let mut pace = Pace::new(Duration::from_millis(1_700_000_000_123));
    let ms = Duration::from_millis;
    let mut now = ms(0);
    assert_eq!(pace.tick(now), Tick(34_000_000_002));
    // How long each tick took, and when the next one starts after the start of the program.
    let ticks = [
        (3, 50),
        (3, 100),
        // The machine stops for 2 s: one tick at once, not the 40 that were missed.
        (2000, 2100),
        (3, 2150),
        (3, 2200),
        // Ticks a little too long follow each other without a pause.
        (70, 2270),
        (70, 2340),
        (3, 2390),
    ];
    let mut last = pace.tick(now);
    for (took, next) in ticks {
        now += ms(took);
        now += pace.wait(now);
        assert_eq!(now, ms(next));
        assert!(pace.tick(now) >= last);
        last = pace.tick(now);
    }
    // The number follows the clock, so it does not fall behind after a stop.
    assert_eq!(last, Tick(34_000_000_002 + 2390 / 50));
}

/// Two servers whose clocks are not the same number their ticks alike, once they have heard the time of the store.
#[test]
fn servers_that_follow_one_clock_agree_on_the_tick() {
    let ms = Duration::from_millis;
    let real = ms(1_700_000_000_123);
    let start = real + ms(1000);
    // One is early and one is late, and each answer about the time is up to 3 ms wrong.
    let mut paces = [Pace::new(start + ms(180)), Pace::new(real + ms(870))];
    let mut now = [ms(0); 2];
    let mut last = [Tick(0); 2];
    for tick in 0..2000_u64 {
        for ((pace, now), last) in paces.iter_mut().zip(&mut now).zip(&mut last) {
            *now += pace.wait(*now);
            assert!(pace.tick(*now) > *last || tick == 0);
            *last = pace.tick(*now);
            if tick % 10 == 0 {
                pace.follow(*now, real + *now + ms(997 + tick % 7), ms(3));
            }
        }
    }
    for pace in paces {
        for at in [ms(100_000), ms(100_020), ms(100_040)] {
            let tick = pace.tick(at).0;
            let [early, late] = [994, 1006]
                .map(|off| u64::try_from((real + at + ms(off)).as_millis() / 50).expect("small"));
            assert!((early..=late).contains(&tick), "{tick} at {at:?}");
        }
    }
}

#[test]
fn servers_give_their_characters_and_rides_ids_of_their_own() {
    let ids = |number| -> BTreeSet<EntityId> {
        let world = load_world("test", walker()).expect("the test world");
        let lanes = world.lanes.clone();
        let town = Box::new(Urban::new().expect("the town"));
        let simulation = Simulation::new(world, walker(), LOADED)
            .numbered(number)
            .inhabited(town, 20)
            .with_traffic(lanes, 5)
            .with_rides(5);
        assert_eq!(simulation.parked(), 5);
        walkers(&simulation)
            .iter()
            .map(|walker| walker.state.id)
            .collect()
    };
    let (one, other) = (ids(0), ids(7));
    assert_eq!(one.len(), 30);
    assert_eq!(other.len(), 30);
    assert!(one.is_disjoint(&other));
}

/// Zone 1 is half a meter around a place, and zone 0 the rest.
struct Around(Vec3);

impl ZoneLayout for Around {
    fn owner(&self, position: Vec3) -> ZoneId {
        let away = (position.x - self.0.x).hypot(position.y - self.0.y);
        ZoneId(u32::from(away < 0.5))
    }

    fn neighbors(&self, zone: ZoneId) -> Vec<ZoneId> {
        vec![ZoneId(1 - zone.0.min(1))]
    }
}

#[test]
fn entities_appear_on_the_ground_of_their_own_zone() {
    let world = load_world("test", walker()).expect("the test world");
    let two = NonZeroU16::new(2).expect("two");
    let four = FixedGrid::new(-600.0, -600.0, 600.0, two, two).expect("a grid");
    let start = world.start;
    for number in 0..4 {
        let place = start_in(&world.lanes, world.start, &four, ZoneId(number)).expect("a place");
        assert_eq!(four.owner(place), ZoneId(number));
        assert!((place.x - start.x).hypot(place.y - start.y) < 60.0);
    }
    // Nothing of the world is in the west.
    let far = FixedGrid::new(-1200.0, -300.0, 900.0, two, NonZeroU16::MIN).expect("a grid");
    assert_eq!(start_in(&world.lanes, world.start, &far, ZoneId(0)), None);
    assert_eq!(
        start_in(&world.lanes, world.start, &far, ZoneId(1)),
        Some(start)
    );
    // A zone that has one end of a lane, and no middle of any.
    let longest = world
        .lanes
        .iter()
        .max_by(|a, b| a.length().total_cmp(&b.length()));
    let end = longest.expect("a lane").at(0.0);
    assert!(start_in(&world.lanes, world.start, &Around(end), ZoneId(1)).is_some());
}

#[test]
fn the_tick_number_never_goes_down() {
    let mut simulation = plain(20.0, &[]);
    simulation.step(Tick(2000), &[]);
    assert_eq!(simulation.tick(), Tick(2000));
    for late in [Tick(2000), Tick(1500)] {
        let before = simulation.tick();
        simulation.step(late, &[]);
        assert_eq!(simulation.tick(), Tick(before.0 + 1));
    }
}

#[test]
fn the_test_world_loads() {
    let world = load_world("test", walker()).expect("the test world");
    let mut simulation = Simulation::new(world, walker(), LOADED);
    let inputs: Vec<Input> = (0..100).map(|id| input(id, 1, 1, Wish::STAY)).collect();
    step(&mut simulation, &inputs);
    assert_eq!(walkers(&simulation).len(), 100);
}

#[test]
fn the_lanes_of_the_test_world_stay_clear_of_its_blocks() {
    let world = load_world("test", walker()).expect("the test world");
    assert!(world.lanes.len() > 100);
    for lane in world.lanes.iter() {
        let mut along = 0.0;
        while along <= lane.length() {
            let at = lane.at(along);
            assert!(at.x.abs() < 99.0 && at.y.abs() < 99.0, "{at:?}");
            let center = Vec3::new(at.x, at.y, 1.5);
            let ball = Ball {
                center,
                radius: 1.0,
            };
            assert!(world.collisions.contacts(ball).is_empty(), "{at:?}");
            along += 0.5;
        }
    }
}

/// Writes a world file, loads it, and removes it.
fn load_file(name: &str, bytes: &[u8]) -> Result<World, LoadError> {
    let path = std::env::temp_dir().join(format!("worldsim-{}-{name}", std::process::id()));
    std::fs::write(&path, bytes).expect("a file");
    let world = load_world(path.to_str().expect("text"), walker());
    std::fs::remove_file(path).expect("removed");
    world
}

#[test]
fn a_prepared_world_file_is_walked_as_it_was_made() {
    let block = [Block::new((3.0, 0.0), (1.0, 5.0), 0.0)];
    let geometry = geometry(&[[-20.0, -20.0, 20.0, 20.0]], &block);
    let agent = Agent {
        radius: 0.4,
        height: 1.8,
        step: 0.4,
        slope: std::f32::consts::FRAC_PI_4,
    };
    let navmesh = Navmesh::new(&geometry, &agent).expect("a mesh");
    let lanes = Lanes::along(&[Way {
        line: vec![Vec3::new(-15.0, 10.0, 0.0), Vec3::new(15.0, 10.0, 0.0)],
        ends: [0, 1],
        speed: 8.0,
        both_ways: true,
    }])
    .expect("lanes");
    let bytes = Prepared::write("Made up.", &geometry, &lanes, Some(&navmesh)).expect("a file");

    let world = load_file("prepared", &bytes).expect("it loads");
    assert_eq!(world.notice, "Made up.");
    assert_eq!(world.lanes, lanes);
    let mut simulation = Simulation::new(world, walker(), LOADED);
    step(&mut simulation, &[input(1, 1, 1, wish(1.0, 0.0))]);
    for sequence in 2..60 {
        step(&mut simulation, &[input(1, 1, sequence, wish(1.0, 0.0))]);
    }
    // The block of the file stops it.
    assert!(
        (only(&simulation).0 - 1.6).abs() < 0.05,
        "{:?}",
        only(&simulation)
    );

    let bare = Prepared::write("Made up.", &geometry, &lanes, None).expect("a file");
    assert!(matches!(load_file("bare", &bare), Err(LoadError::NoMesh)));
    let cut = &bytes[..bytes.len() - 1];
    assert!(matches!(load_file("cut", cut), Err(LoadError::World(_))));
    assert!(matches!(
        load_world("no such file", walker()),
        Err(LoadError::File(_))
    ));
}

#[test]
fn a_crowd_appears_over_several_ticks() {
    let mut simulation = plain(50.0, &[]);
    let inputs: Vec<Input> = (0..500).map(|id| input(id, 1, 1, Wish::STAY)).collect();
    for expected in [200, 400, 500] {
        step(&mut simulation, &inputs);
        assert_eq!(walkers(&simulation).len(), expected);
    }
    assert_eq!(simulation.turned_away(), 0);
}
