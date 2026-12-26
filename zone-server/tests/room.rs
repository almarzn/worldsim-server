//! Characters make way where players are many, and come back.

#![allow(
    clippy::expect_used,
    reason = "a made-up world that is wrong fails the test"
)]

mod common;

use std::collections::BTreeMap;

use common::{Block, geometry, walker, world};
use worldsim_core::{
    Board, EntityId, EntityState, Errand, ErrandId, ErrandKind, KindId, LookId, Shots, Sight,
    StanceId, Tick, Vec3, Wish,
};
use worldsim_navigation::{Lanes, Way};
use worldsim_urban_rules::{STANCES, Urban};
use worldsim_zone_server::{Blow, FIRST_PARKED, Input, Simulation};

const LOADED: Tick = Tick(1000);
const ROOM: usize = 150;
const CHARACTERS: usize = 600;

/// 340 m wide, with a building every 30 m.
fn blocks() -> Vec<Block> {
    (-5_i8..5)
        .flat_map(|x| (-5_i8..5).map(move |y| (f32::from(x) * 30.0, f32::from(y) * 30.0)))
        .map(|(x, y)| Block::new((x + 15.0, y + 15.0), (10.0, 10.0), 0.0))
        .collect()
}

fn town(blocks: &[Block]) -> Simulation {
    let world = world(
        &geometry(&[[-170.0, -170.0, 170.0, 170.0]], blocks),
        walker(),
    );
    let urban = Urban::new().expect("a universe");
    Simulation::new(world, walker(), LOADED)
        .inhabited(Box::new(urban), CHARACTERS)
        .with_room(ROOM)
}

fn input(entity: u64, sequence: u32, stance: &str) -> Input {
    let stance = STANCES.iter().position(|&s| s == stance).expect("a stance");
    Input {
        entity: EntityId(entity),
        connection: 1,
        sequence,
        seen: LOADED,
        wish: Wish::STAY.with_stance(StanceId(u16::try_from(stance).expect("small"))),
        shots: Shots::NONE,
        board: None,
        motion: None,
    }
}

/// Players 1.5 m apart, in rows of `wide`, from this corner on.
fn arrive(simulation: &mut Simulation, count: u32, wide: u32, corner: (f32, f32)) {
    let along = |number: u32| f32::from(u8::try_from(number).expect("small")) * 1.5;
    for number in 0..count {
        let (x, y) = (along(number % wide), along(number / wide));
        simulation.enter(
            &input(u64::from(number) + 1, 0, "usual"),
            Vec3::new(corner.0 + x, corner.1 + y, 0.0),
        );
    }
}

fn characters(simulation: &Simulation) -> BTreeMap<EntityId, EntityState> {
    simulation
        .walkers()
        .filter(|walker| walker.controlled.is_none())
        .map(|walker| (walker.state.id, walker.state))
        .collect()
}

fn players(simulation: &Simulation) -> Vec<Vec3> {
    simulation
        .walkers()
        .filter(|walker| walker.controlled.is_some())
        .map(|walker| walker.state.position)
        .collect()
}

fn flat(a: Vec3, b: Vec3) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}

fn within(states: &BTreeMap<EntityId, EntityState>, far: f32) -> usize {
    let start = Vec3::default();
    states
        .values()
        .filter(|state| flat(state.position, start) < far)
        .count()
}

/// Steps with `count` players who stay, and tells of each one that disappears or appears where it was.
fn live(
    simulation: &mut Simulation,
    ticks: u32,
    count: u32,
    stance: &str,
    mut change: impl FnMut(&EntityState, &[Vec3], bool),
) {
    let mut before = characters(simulation);
    for _ in 0..ticks {
        let now = Tick(simulation.tick().0 + 1);
        let sequence = u32::try_from(now.0).expect("small");
        let inputs: Vec<Input> = (1..=count)
            .map(|entity| input(entity.into(), sequence, stance))
            .collect();
        simulation.step(now, &inputs);
        let players = players(simulation);
        let after = characters(simulation);
        for (id, state) in &before {
            if !after.contains_key(id) {
                change(state, &players, false);
            }
        }
        for (id, state) in &after {
            if !before.contains_key(id) {
                change(state, &players, true);
            }
        }
        before = after;
    }
}

fn nearest(at: Vec3, players: &[Vec3]) -> f32 {
    players
        .iter()
        .map(|&player| flat(player, at))
        .fold(f32::INFINITY, f32::min)
}

fn seen(blocks: &[Block], at: Vec3, players: &[Vec3]) -> bool {
    players
        .iter()
        .filter(|&&player| flat(player, at) < 99.0)
        .any(|&player| !blocks.iter().any(|block| block.crossed(player, at)))
}

#[test]
fn characters_are_as_many_as_ever_with_no_player() {
    let mut simulation = town(&blocks());
    let all = simulation.characters();
    live(&mut simulation, 100, 0, "usual", |state, _, _| {
        panic!("{state:?} came or went")
    });
    assert_eq!(simulation.characters(), all);
}

#[test]
fn a_crowd_of_players_makes_characters_leave_out_of_sight_and_come_back() {
    let blocks = blocks();
    let mut simulation = town(&blocks);
    let all = simulation.characters();
    let before = within(&characters(&simulation), 50.0);
    arrive(&mut simulation, 80, 4, (-2.2, -15.0));
    // The players alone do not fill the room, so nobody disappears before their eyes.
    live(&mut simulation, 390, 80, "usual", |state, players, _| {
        let at = state.position;
        assert!(nearest(at, players) > 19.0, "{at:?}");
        assert!(
            !seen(&blocks, at, players),
            "{at:?} came or went in plain sight"
        );
    });
    // Then it matters less and less.
    let not_close = |state: &EntityState, players: &[Vec3], _: bool| {
        assert!(nearest(state.position, players) > 19.0);
    };
    live(&mut simulation, 800, 80, "usual", not_close);
    let states = characters(&simulation);
    let after = within(&states, 50.0);
    assert!(before > 50 && after * 2 < before, "{before}, then {after}");
    assert!(80 + within(&states, 75.0) < ROOM + 40);
    // The players stop, and leave after a while.
    live(&mut simulation, 2400, 0, "usual", |_, _, _| {});
    assert_eq!(simulation.characters(), all);
}

/// Many who see nothing do not hide a character from the few who are farther away.
#[test]
fn nobody_disappears_in_sight_of_players_behind_a_crowd() {
    let blocks = blocks();
    let mut simulation = town(&blocks);
    arrive(&mut simulation, 100, 4, (-2.2, -18.0));
    for number in 101..=130_u8 {
        // In the next street, and farther from its other end than the crowd is.
        let along = f32::from(number - 101) * 0.8 + 61.0;
        let at = Vec3::new(29.0, along, 0.0);
        simulation.enter(&input(number.into(), 0, "usual"), at);
    }
    let (mut gone, mut in_sight) = (0, 0);
    live(
        &mut simulation,
        390,
        130,
        "usual",
        |state, players, came| {
            gone += u32::from(!came);
            in_sight += u32::from(seen(&blocks, state.position, players));
        },
    );
    // One that walks behind a corner may go in the same tick.
    assert!(gone > 50 && in_sight <= 3, "{gone}, {in_sight} in sight");
}

#[test]
fn when_players_fill_the_room_characters_disappear_from_50_m_on() {
    let mut simulation = town(&[]);
    // All in the square from 0 to 50 m, so that those around it count the same players.
    arrive(&mut simulation, 160, 16, (13.0, 17.0));
    let near = |state: &&EntityState| {
        let at = state.position;
        [at.x, at.y].iter().all(|v| (-45.0..95.0).contains(v))
    };
    let first = characters(&simulation).values().filter(near).count();
    live(&mut simulation, 30, 160, "usual", |state, players, _| {
        assert!(nearest(state.position, players) > 49.0);
    });
    let left = characters(&simulation);
    for state in left.values().filter(near) {
        let far = nearest(state.position, &players(&simulation));
        assert!(far < 55.0, "{far} m away");
    }
    // The last ones walk away.
    live(&mut simulation, 1200, 160, "usual", |_, _, _| {});
    // One may still pass by, until its next turn.
    let still = characters(&simulation).values().filter(near).count();
    assert!(first > 50 && still < 4, "{first}, then {still}");
}

#[test]
fn whoever_flees_from_a_player_stays() {
    let mut simulation = town(&blocks());
    arrive(&mut simulation, 80, 4, (-2.2, -15.0));
    let (mut calm, mut busy) = (0, 0);
    live(&mut simulation, 200, 80, "armed", |state, _, came| {
        let was_calm = state.stance == StanceId(0);
        calm += u32::from(!came && was_calm);
        busy += u32::from(!came && !was_calm);
    });
    // One that calms down may go in the same tick.
    assert!(calm > 30 && busy <= 3, "{calm} calm, {busy} busy");
}

/// With players all over the town, somebody sees every place.
#[test]
fn characters_come_back_among_players_who_are_everywhere() {
    let mut simulation = town(&blocks());
    for number in 0..80_u8 {
        let street = |line: u8| f32::from(line) * 30.0 - 150.0;
        let along = f32::from(number / 10) * 35.0 - 125.0;
        let at = Vec3::new(street(number % 10), along, 0.0);
        simulation.enter(&input(u64::from(number) + 1, 0, "usual"), at);
    }
    let blows: Vec<Blow> = characters(&simulation)
        .keys()
        .map(|&target| Blow {
            by: EntityId(1),
            target,
            harm: 100,
        })
        .collect();
    simulation.strike(&blows);
    live(
        &mut simulation,
        2400,
        80,
        "usual",
        |state, players, came| {
            assert!(!came || nearest(state.position, players) > 19.0);
        },
    );
    let characters = characters(&simulation);
    let up = characters.values().filter(|c| c.health.percent() > 0);
    let back = up.count();
    assert!(back > 120, "{back}");
}

/// A street of 1 km, with a player at one end, and then one at each.
#[test]
fn characters_follow_the_players_far_from_the_start() {
    let blocks: Vec<Block> = (-16_i8..16)
        .map(|x| Block::new((f32::from(x) * 30.0 + 15.0, 0.0), (10.0, 10.0), 0.0))
        .collect();
    let world = world(
        &geometry(&[[-500.0, -40.0, 500.0, 40.0]], &blocks),
        walker(),
    );
    let mut simulation = Simulation::new(world, walker(), LOADED)
        .inhabited(Box::new(Urban::new().expect("a universe")), 100)
        .with_room(ROOM);
    let around = |simulation: &Simulation, at: Vec3| {
        characters(simulation)
            .values()
            .filter(|state| flat(state.position, at) < 200.0)
            .count()
    };
    let (west, east) = (Vec3::new(-480.0, 30.0, 0.0), Vec3::new(480.0, 30.0, 0.0));
    let far = |state: &EntityState, players: &[Vec3], came: bool| {
        let distance = nearest(state.position, players);
        // Seen as far as 300 m.
        assert!(if came {
            distance < 151.0
        } else {
            distance > 299.0
        });
    };
    simulation.enter(&input(1, 0, "usual"), west);
    assert_eq!(around(&simulation, west), 0);
    live(&mut simulation, 600, 1, "usual", far);
    let there = around(&simulation, west);
    assert!(there > 80, "{there}");

    // Those in the west stay for the first player. Whoever dies there comes back at either end.
    simulation.enter(&input(2, 0, "usual"), east);
    let blows: Vec<Blow> = characters(&simulation)
        .keys()
        .map(|&target| Blow {
            by: EntityId(1),
            target,
            harm: 100,
        })
        .collect();
    simulation.strike(&blows);
    live(&mut simulation, 1200, 2, "usual", |_, _, _| {});
    let (left, right) = (around(&simulation, west), around(&simulation, east));
    assert!(
        left > 25 && right > 25,
        "{left} in the west, {right} in the east"
    );
}

#[test]
fn officers_on_an_errand_stay_when_players_fill_the_room() {
    let blocks = blocks();
    let world = world(
        &geometry(&[[-170.0, -170.0, 170.0, 170.0]], &blocks),
        walker(),
    );
    let urban = Urban::new().expect("a universe").patrolled(100);
    let mut simulation = Simulation::new(world, walker(), LOADED)
        .inhabited(Box::new(urban), CHARACTERS)
        .with_room(ROOM);
    arrive(&mut simulation, 160, 16, (-12.0, -7.0));
    let officers: Vec<EntityId> = characters(&simulation).into_keys().collect();
    let (sent, free): (Vec<_>, Vec<_>) = officers.iter().partition(|id| id.0 % 20 == 0);
    let nobody = Sight {
        kind: KindId(1),
        stance: StanceId(1),
        look: LookId(0),
        place: Vec3::default(),
        heading: 0.0,
        at: LOADED,
    };
    for &officer in &sent {
        let errand = Errand {
            id: ErrandId(1),
            kind: ErrandKind(0),
            sight: nobody,
            radius: 100.0,
            until: Tick(LOADED.0 + 100_000),
        };
        assert!(simulation.ask(officer, &errand));
    }
    // Less than it takes to be through with the search.
    live(&mut simulation, 380, 160, "usual", |_, _, _| {});
    let left = characters(&simulation);
    assert!(sent.len() > 20);
    assert!(sent.iter().all(|id| left.contains_key(id)));
    let gone = free.iter().filter(|id| !left.contains_key(id)).count();
    assert!(gone * 3 > free.len(), "{gone} of {}", free.len());
}

#[test]
fn characters_make_way_for_a_player_who_drives() {
    let mut world = world(&geometry(&[[-170.0, -170.0, 170.0, 170.0]], &[]), walker());
    world.lanes = Lanes::along(&[Way {
        line: vec![Vec3::new(-100.0, 0.0, 0.0), Vec3::new(100.0, 0.0, 0.0)],
        ends: [1, 2],
        speed: 14.0,
        both_ways: true,
    }])
    .expect("a road");
    let urban = Urban::new().expect("a universe");
    // A single player fills the room.
    let mut simulation = Simulation::new(world, walker(), LOADED)
        .inhabited(Box::new(urban), CHARACTERS)
        .with_rides(1)
        .with_room(1);
    let ride = EntityId(FIRST_PARKED);
    let at = characters(&simulation)[&ride].position;
    let near = |simulation: &Simulation| {
        characters(simulation)
            .iter()
            .filter(|&(&id, state)| id != ride && flat(state.position, at) < 40.0)
            .count()
    };
    let before = near(&simulation);
    simulation.enter(&input(1, 0, "usual"), Vec3::new(at.x, at.y - 2.0, at.z));
    for _ in 0..1200 {
        let now = Tick(simulation.tick().0 + 1);
        let sequence = u32::try_from(now.0).expect("small");
        let input = Input {
            board: Some(Board::In(ride)),
            ..input(1, sequence, "usual")
        };
        simulation.step(now, &[input]);
    }
    let driver = simulation
        .walkers()
        .find(|walker| walker.controlled.is_some());
    assert_eq!(driver.expect("there").state.aboard, Some(ride));
    let after = near(&simulation);
    assert!(before > 15 && after < 4, "{before}, then {after}");
}
