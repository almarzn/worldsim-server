//! The characters of a zone: what they notice, how they move, and what players cannot do to them.

#![allow(
    clippy::expect_used,
    reason = "a made-up world that is wrong fails the test"
)]

mod common;

use std::{
    collections::BTreeMap,
    net::SocketAddr,
    num::NonZeroUsize,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use common::{Block, geometry, walker, world};
use worldsim_core::{
    Ability, Character, EntityId, EntityState, Go, KindId, Order, Sense, Shots, Signs, StanceId,
    Tick, Universe, Vec3, Wish,
};
use worldsim_navigation::{NoPath, Paths};
use worldsim_network::{Datagrams, FromZone, ToZone};
use worldsim_zone_server::{
    FIRST_CHARACTER, Input, SEARCHES_PER_TICK, Server, Simulation, Walker, World,
};

const LOADED: Tick = Tick(1000);

const PLAYER: KindId = KindId(1);
const CHARACTER: KindId = KindId(2);
const USUAL: StanceId = StanceId(0);
/// Of a player: seen from 40 m.
const ARMED: StanceId = StanceId(1);
/// Of a player: heard from 20 m.
const NOISY: StanceId = StanceId(2);
/// Of a player: seen from 40 m and heard from 100 m.
const LOUD: StanceId = StanceId(3);
/// Of a character that has seen something.
const SAW: StanceId = StanceId(10);
/// Of a character that has only heard it.
const HEARD: StanceId = StanceId(11);
/// Of a character that runs: heard from 10 m.
const FLEEING: StanceId = StanceId(12);

#[derive(Clone, Copy)]
enum Mind {
    /// Stands, and shows in its stance what it has noticed.
    Watches,
    /// Stands until it notices a player, then gets away from where that was.
    Flees,
    GoesTo {
        goal: Vec3,
        near: f32,
    },
    Wanders,
    /// Its stance is how many times it has thought.
    Counts,
    /// Changes its mind at every turn, so that it always waits for a way. Every other one wanders.
    Restless,
    /// Each character does one of the three above.
    Any,
}

struct Town(Mind);

impl Universe for Town {
    fn player(&self) -> KindId {
        PLAYER
    }

    fn player_stance(&self, wished: StanceId) -> StanceId {
        if [ARMED, NOISY, LOUD].contains(&wished) {
            wished
        } else {
            USUAL
        }
    }

    fn ability(&self, _: &EntityState) -> Option<Ability> {
        None
    }

    fn character(&self, seed: u64) -> Box<dyn Character> {
        let mind = match (self.0, seed % 3) {
            (Mind::Any, 0) => Mind::Flees,
            (Mind::Any, 1) => Mind::GoesTo {
                goal: Vec3::new(3.0, 2.0, 0.0),
                near: 2.0,
            },
            (Mind::Any, _) => Mind::Wanders,
            (Mind::Restless, _) if seed % 2 == 0 => Mind::Wanders,
            (mind, _) => mind,
        };
        Box::new(Person {
            mind,
            saw: false,
            heard: false,
            threat: None,
            count: 0,
        })
    }

    fn signs(&self, state: &EntityState) -> Signs {
        let (seen, heard) = match state.stance {
            ARMED => (40.0, 0.0),
            NOISY => (0.0, 20.0),
            LOUD => (40.0, 100.0),
            FLEEING => (0.0, 10.0),
            _ => (0.0, 0.0),
        };
        Signs { seen, heard }
    }
}

struct Person {
    mind: Mind,
    saw: bool,
    heard: bool,
    threat: Option<Vec3>,
    count: u16,
}

impl Character for Person {
    fn kind(&self) -> KindId {
        CHARACTER
    }

    fn notice(&mut self, _: Tick, _: &EntityState, other: &EntityState, sense: Sense) {
        match sense {
            Sense::Sight => self.saw = true,
            Sense::Hearing => self.heard = true,
            Sense::Pain => {}
        }
        if other.kind == PLAYER {
            self.threat = Some(other.position);
        }
    }

    fn think(&mut self, _: Tick, _: &EntityState) -> Order {
        let (go, speed, stance) = match self.mind {
            Mind::Watches | Mind::Any => {
                let stance = match (self.saw, self.heard) {
                    (true, _) => SAW,
                    (false, true) => HEARD,
                    (false, false) => USUAL,
                };
                (Go::Stay, 0.0, stance)
            }
            Mind::Flees => match self.threat {
                Some(threat) => (Go::AwayFrom(threat.into()), 4.0, FLEEING),
                None => (Go::Stay, 0.0, USUAL),
            },
            Mind::GoesTo { goal, near } => (Go::To { goal, near }, 4.0, USUAL),
            Mind::Counts => {
                self.count += 1;
                (Go::Stay, 0.0, StanceId(self.count))
            }
            Mind::Wanders => (Go::Wander, 1.5, USUAL),
            Mind::Restless => {
                self.saw = !self.saw;
                let side = if self.saw { 50.0 } else { -50.0 };
                (Go::AwayFrom(Vec3::new(side, 0.0, 0.0).into()), 1.5, FLEEING)
            }
        };
        Order {
            go,
            speed,
            stance,
            wary: stance == FLEEING,
        }
    }
}

fn square(half: f32, blocks: &[Block]) -> World {
    world(&geometry(&[[-half, -half, half, half]], blocks), walker())
}

fn town(world: World, mind: Mind, characters: usize) -> Simulation {
    Simulation::new(world, walker(), LOADED).inhabited(Box::new(Town(mind)), characters)
}

fn input(entity: u64, sequence: u32, wish: Wish) -> Input {
    Input {
        entity: EntityId(entity),
        connection: 1,
        sequence,
        seen: LOADED,
        wish,
        shots: Shots::NONE,
        board: None,
        motion: None,
    }
}

fn standing(stance: StanceId) -> Wish {
    Wish::STAY.with_stance(stance)
}

fn step(simulation: &mut Simulation, inputs: &[Input]) {
    simulation.step(Tick(simulation.tick().0 + 1), inputs);
}

/// Ticks with player 1 standing in this stance.
fn show(simulation: &mut Simulation, stance: StanceId, ticks: u32) {
    for _ in 0..ticks {
        let sequence = u32::try_from(simulation.tick().0).expect("small");
        step(simulation, &[input(1, sequence, standing(stance))]);
    }
}

fn characters(simulation: &Simulation) -> Vec<EntityState> {
    simulation
        .walkers()
        .filter(|walker| walker.controlled.is_none())
        .map(|walker| walker.state)
        .collect()
}

fn player(simulation: &Simulation) -> EntityState {
    simulation
        .walkers()
        .find(|walker| walker.controlled.is_some())
        .expect("a player")
        .state
}

fn flat(a: Vec3, b: Vec3) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}

/// The angle between where an entity looks and a point, in degrees.
fn off(state: &EntityState, point: Vec3) -> f32 {
    let way = (point.y - state.position.y).atan2(point.x - state.position.x);
    let turn = (way - state.heading).rem_euclid(std::f32::consts::TAU);
    turn.min(std::f32::consts::TAU - turn).to_degrees()
}

#[test]
fn an_armed_player_is_seen_in_front_and_in_the_open_only() {
    let wall = |thicker: f32| Block::new((0.0, 8.0), (10.0 + thicker, 0.5 + thicker), 0.0);
    let mut simulation = town(square(50.0, &[wall(0.0)]), Mind::Watches, 600);
    show(&mut simulation, ARMED, 9);
    let at = player(&simulation).position;
    let (mut saw, mut behind_the_wall, mut behind_the_back, mut too_far) = (0, 0, 0, 0);
    for character in characters(&simulation) {
        let distance = flat(character.position, at);
        let angle = off(&character, at);
        let hidden = wall(0.0).crossed(character.position, at);
        // Too close to an edge to say.
        if (angle - 100.0).abs() < 0.5
            || (distance - 40.0).abs() < 0.1
            || wall(-0.1).crossed(character.position, at)
                != wall(0.1).crossed(character.position, at)
        {
            continue;
        }
        let sees = distance <= 40.0 && angle <= 100.0 && !hidden;
        assert_eq!(
            character.stance,
            if sees { SAW } else { USUAL },
            "{distance} m away, {angle} degrees off, hidden {hidden}"
        );
        saw += u32::from(sees);
        behind_the_wall += u32::from(distance <= 40.0 && angle <= 100.0 && hidden);
        behind_the_back += u32::from(distance <= 40.0 && angle > 100.0 && !hidden);
        too_far += u32::from(distance > 40.0 && angle <= 100.0 && !hidden);
    }
    for (what, count) in [
        ("saw", saw),
        ("behind the wall", behind_the_wall),
        ("behind the back", behind_the_back),
        ("too far", too_far),
    ] {
        assert!(count > 5, "{what}: only {count}");
    }
}

#[test]
fn a_noisy_player_is_heard_through_walls_and_backs() {
    let wall = Block::new((0.0, 8.0), (10.0, 0.5), 0.0);
    let mut simulation = town(square(50.0, &[wall]), Mind::Watches, 600);
    show(&mut simulation, NOISY, 9);
    let at = player(&simulation).position;
    let (mut heard, mut through_the_wall, mut too_far) = (0, 0, 0);
    for character in characters(&simulation) {
        let distance = flat(character.position, at);
        if (distance - 20.0).abs() < 0.1 {
            continue;
        }
        let near = distance <= 20.0;
        assert_eq!(
            character.stance,
            if near { HEARD } else { USUAL },
            "{distance} m away"
        );
        heard += u32::from(near);
        through_the_wall += u32::from(near && wall.crossed(character.position, at));
        too_far += u32::from(!near);
    }
    assert!(heard > 20 && through_the_wall > 5 && too_far > 20);
}

#[test]
fn characters_far_from_every_player_think_less_often() {
    let mut simulation = town(square(200.0, &[]), Mind::Counts, 300);
    let at = Vec3::new(-150.0, -50.0, 0.0);
    simulation.enter(&input(1, 0, standing(USUAL)), at);
    for _ in 0..20 {
        step(&mut simulation, &[]);
    }
    let (mut near, mut far) = (0, 0);
    for character in characters(&simulation) {
        let distance = flat(character.position, at);
        if distance <= 100.0 {
            assert_eq!(character.stance.0, 5, "{distance} m away");
            near += 1;
        } else if character.position.x > 0.0 {
            assert_eq!(character.stance.0, 2, "{distance} m away");
            far += 1;
        }
    }
    assert!(near > 10 && far > 10, "{near} near, {far} far");
}

/// A server that runs late gives its ticks numbers that are far apart.
#[test]
fn every_character_looks_around_when_tick_numbers_skip() {
    let mut simulation = town(square(20.0, &[]), Mind::Watches, 300);
    for sequence in 0..8 {
        let late = Tick(simulation.tick().0 + 4);
        simulation.step(late, &[input(1, sequence, standing(NOISY))]);
    }
    let at = player(&simulation).position;
    for character in characters(&simulation) {
        if flat(character.position, at) < 19.9 {
            assert_eq!(character.stance, HEARD);
        }
    }
}

#[test]
fn what_is_both_seen_and_heard_is_seen() {
    let mut simulation = town(square(50.0, &[]), Mind::Watches, 300);
    show(&mut simulation, LOUD, 9);
    let at = player(&simulation).position;
    let mut saw = 0;
    for character in characters(&simulation) {
        let (distance, angle) = (flat(character.position, at), off(&character, at));
        if distance < 39.9 && angle < 99.5 {
            assert_eq!(character.stance, SAW, "{distance} m away, {angle} degrees");
            saw += 1;
        } else if distance > 40.1 || angle > 100.5 {
            assert_eq!(
                character.stance, HEARD,
                "{distance} m away, {angle} degrees"
            );
        }
    }
    assert!(saw > 20, "{saw}");
}

#[test]
fn characters_that_get_away_end_farther() {
    let blocks = [
        Block::new((20.0, 3.0), (3.0, 8.0), 0.3),
        Block::new((-18.0, -12.0), (10.0, 2.0), 1.1),
        Block::new((-5.0, 25.0), (6.0, 6.0), 0.0),
    ];
    let mut simulation = town(square(200.0, &blocks), Mind::Flees, 400);
    show(&mut simulation, USUAL, 2);
    let at = player(&simulation).position;
    let before = characters(&simulation);
    show(&mut simulation, LOUD, 160);
    let after = characters(&simulation);
    let mut fled = 0;
    for (from, to) in before.iter().zip(&after) {
        let (was, is) = (flat(from.position, at), flat(to.position, at));
        if was < 60.0 {
            assert_eq!(to.stance, FLEEING);
            assert!(is > was + 15.0, "from {was} m to {is} m");
            fled += 1;
        }
    }
    assert!(fled > 40, "{fled}");
}

/// The only way out of the alley leads past the player.
#[test]
fn whoever_is_in_a_dead_end_does_not_get_away_past_the_threat() {
    let blocks = [
        Block::new((18.0, 4.0), (13.0, 1.0), 0.0),
        Block::new((18.0, -4.0), (13.0, 1.0), 0.0),
        Block::new((32.0, 0.0), (1.0, 5.0), 0.0),
    ];
    let mut simulation = town(square(60.0, &blocks), Mind::Flees, 1500);
    show(&mut simulation, USUAL, 2);
    let at = player(&simulation).position;
    let before = characters(&simulation);
    let inside =
        |from: &EntityState| (6.0..31.0).contains(&from.position.x) && from.position.y.abs() < 3.0;
    let cornered = before.iter().filter(|from| inside(from)).count();
    assert!(cornered > 5, "{cornered}");
    for _ in 0..300 {
        show(&mut simulation, LOUD, 1);
        for (from, now) in before.iter().zip(characters(&simulation)) {
            if inside(from) {
                let (was, is) = (flat(from.position, at), flat(now.position, at));
                assert!(is > 0.65 * was, "from {was} m to {is} m");
            }
        }
    }
}

/// A character is stuck after some ticks without progress, whatever the server numbers them.
#[test]
fn characters_walk_the_same_way_when_tick_numbers_skip() {
    let walk = |apart: u64| {
        let blocks = [Block::new((12.0, 3.0), (4.0, 6.0), 0.3)];
        let mut simulation = town(square(60.0, &blocks), Mind::Any, 200);
        for sequence in 0..200 {
            let tick = Tick(simulation.tick().0 + apart);
            simulation.step(tick, &[input(1, sequence, standing(LOUD))]);
        }
        characters(&simulation)
    };
    assert_eq!(walk(1), walk(30));
}

fn go_to(goal: Vec3, half: f32, characters_asked: usize, ticks: u32) {
    let near = 3.0;
    let blocks = [
        Block::new((8.0, 0.0), (2.0, 12.0), 0.0),
        Block::new((-15.0, 14.0), (8.0, 2.0), 0.6),
        Block::new((-6.0, -20.0), (5.0, 5.0), 0.2),
    ];
    let mind = Mind::GoesTo { goal, near };
    let mut simulation = town(square(half, &blocks), mind, characters_asked);
    let before = characters(&simulation);
    for _ in 0..ticks {
        step(&mut simulation, &[]);
    }
    let all = characters(&simulation);
    assert!(all.len() > 30, "{}", all.len());
    for (from, state) in before.iter().zip(all) {
        let left = flat(state.position, goal);
        assert!(left <= near + 0.01, "{left} m from the goal");
        // Whoever came from farther stopped as soon as it was near enough.
        let came = flat(from.position, goal) > near;
        assert!(!came || left > near - 0.5, "{left} m: it did not stop");
        assert_eq!(state.velocity, Vec3::default());
        assert!(
            off(&state, goal) < 1.0,
            "it looks {} degrees off",
            off(&state, goal)
        );
    }
}

#[test]
fn a_character_walks_up_to_its_goal_stops_near_it_and_faces_it() {
    go_to(Vec3::new(20.0, 2.0, 0.0), 40.0, 200, 1200);
}

/// Farther than any one search goes.
#[test]
fn a_character_reaches_a_goal_that_is_far() {
    go_to(Vec3::new(180.0, 30.0, 0.0), 200.0, 150, 1900);
}

#[test]
fn wanderers_move_and_never_end_inside_an_obstacle() {
    let blocks: Vec<Block> = (-2_i8..=2)
        .flat_map(|x| (-2_i8..=2).map(move |y| (f32::from(x) * 18.0, f32::from(y) * 18.0)))
        .map(|(x, y)| Block::new((x + 9.0, y + 9.0), (4.0, 3.0), x / 50.0))
        .collect();
    let mut simulation = town(square(60.0, &blocks), Mind::Wanders, 300);
    let from = characters(&simulation);
    let mut farthest = vec![0.0_f32; from.len()];
    for _ in 0..1200 {
        step(&mut simulation, &[]);
        for (number, state) in characters(&simulation).iter().enumerate() {
            farthest[number] = farthest[number].max(flat(state.position, from[number].position));
            for block in &blocks {
                let distance = block.distance(state.position);
                assert!(distance >= 0.4 - 2e-3, "{:?} is in a block", state.position);
            }
        }
    }
    assert!(from.len() > 100, "{}", from.len());
    let idle = farthest.iter().filter(|&&far| far < 10.0).count();
    assert_eq!(idle, 0, "of {}", from.len());
}

/// Everything about every entity, bit for bit.
fn bits(walker: &Walker) -> (u64, [u16; 2], [u32; 7]) {
    let s = walker.state;
    let numbers = [
        s.position.x,
        s.position.y,
        s.position.z,
        s.velocity.x,
        s.velocity.y,
        s.velocity.z,
        s.heading,
    ];
    (s.id.0, [s.kind.0, s.stance.0], numbers.map(f32::to_bits))
}

fn run(threads: usize) -> Vec<(u64, [u16; 2], [u32; 7])> {
    let blocks = [
        Block::new((10.0, 5.0), (2.0, 8.0), 0.3),
        Block::new((-12.0, -6.0), (7.0, 2.0), 1.0),
    ];
    let mut simulation = town(square(60.0, &blocks), Mind::Any, 500)
        .on_threads(NonZeroUsize::new(threads).expect("at least one"))
        .expect("threads");
    let mut states = Vec::new();
    for tick in 0..200 {
        let stance = if tick < 40 { USUAL } else { LOUD };
        let way = Wish::new(1.0, 0.3).expect("finite").with_stance(stance);
        step(&mut simulation, &[input(1, tick, way)]);
        states.extend(simulation.walkers().map(|walker| bits(&walker)));
    }
    states
}

#[test]
fn the_same_inputs_give_the_same_states_on_any_number_of_threads() {
    let first = run(1);
    assert!(first.len() > 50_000, "{} states", first.len());
    assert!(first == run(1), "two runs differ");
    assert!(first == run(4), "4 threads differ from one");
}

#[test]
fn characters_appear_around_the_start_where_it_can_be_walked_to() {
    // A closed yard, and a block.
    let walls = [
        Block::new((30.0, 0.0), (0.5, 20.0), 0.0),
        Block::new((70.0, 0.0), (0.5, 20.0), 0.0),
        Block::new((50.0, 20.0), (20.5, 0.5), 0.0),
        Block::new((50.0, -20.0), (20.5, 0.5), 0.0),
        Block::new((-40.0, 0.0), (15.0, 15.0), 0.4),
    ];
    let appear = || town(square(200.0, &walls), Mind::Watches, 1000);
    let simulation = appear();
    let all: Vec<Walker> = simulation.walkers().collect();
    assert_eq!(all.len(), simulation.characters());
    assert_eq!(simulation.walkers().len(), all.len());
    assert!(all.len() > 950, "{}", all.len());
    let mut far = 0;
    for (number, walker) in all.iter().enumerate() {
        let (state, at) = (walker.state, walker.state.position);
        assert_eq!(state.id, EntityId(FIRST_CHARACTER + number as u64));
        assert_eq!((state.kind, state.stance), (CHARACTER, USUAL));
        assert_eq!(walker.controlled, None);
        assert!(at.x.hypot(at.y) <= 150.0, "{at:?} is far from the start");
        assert!(
            !(30.0..70.0).contains(&at.x) || at.y.abs() > 20.0,
            "{at:?} is in the yard"
        );
        assert!(walls[4].distance(at) >= 0.4 - 2e-3, "{at:?} is in a block");
        far += u32::from(at.x.hypot(at.y) > 75.0);
    }
    // Spread over the disk: three quarters of it are past half the radius.
    assert!(far > 600, "{far}");
    let again: Vec<Walker> = appear().walkers().collect();
    assert_eq!(all, again);
}

#[test]
fn a_player_cannot_take_a_character() {
    let build = || town(square(50.0, &[]), Mind::Watches, 100);
    let (mut left_alone, mut attacked) = (build(), build());
    let east = Wish::new(1.0, 0.0).expect("finite");
    let taken = characters(&left_alone)[0].id.0;
    for sequence in 0..20 {
        step(&mut left_alone, &[]);
        step(
            &mut attacked,
            &[
                input(taken, sequence, east),
                input(FIRST_CHARACTER + 5_000, sequence, east),
            ],
        );
    }
    let all = |s: &Simulation| s.walkers().collect::<Vec<_>>();
    assert_eq!(all(&left_alone), all(&attacked));
    let place = Vec3::default();
    attacked.enter(&input(taken, 99, east), place);
    assert_eq!(all(&left_alone), all(&attacked));
    // The one below is a player like any other.
    step(&mut attacked, &[input(FIRST_CHARACTER - 1, 1, east)]);
    assert_eq!(player(&attacked).id, EntityId(FIRST_CHARACTER - 1));
}

#[test]
fn a_universe_says_what_a_player_is_and_how_it_may_hold_itself() {
    let mut simulation = town(square(20.0, &[]), Mind::Watches, 0);
    step(&mut simulation, &[input(1, 1, standing(ARMED))]);
    let state = player(&simulation);
    assert_eq!((state.kind, state.stance), (PLAYER, ARMED));
    // A player that goes silent stops, and still holds its weapon.
    for _ in 0..30 {
        step(&mut simulation, &[]);
    }
    assert_eq!(player(&simulation).stance, ARMED);
    step(&mut simulation, &[input(1, 2, standing(SAW))]);
    assert_eq!(player(&simulation).stance, USUAL);
}

#[test]
fn without_a_universe_a_player_is_of_no_kind_and_any_id_is_its_own() {
    let mut simulation = Simulation::new(square(20.0, &[]), walker(), LOADED);
    step(
        &mut simulation,
        &[input(FIRST_CHARACTER, 1, standing(ARMED))],
    );
    let state = player(&simulation);
    assert_eq!(state.id, EntityId(FIRST_CHARACTER));
    assert_eq!((state.kind, state.stance), (KindId(0), StanceId(0)));
    assert_eq!(simulation.characters(), 0);
}

/// Counts the searches that the world is asked for.
struct Counting(Box<dyn Paths>, Arc<AtomicUsize>);

impl Paths for Counting {
    fn path(&self, from: Vec3, to: Vec3) -> Result<Vec<Vec3>, NoPath> {
        self.1.fetch_add(1, Ordering::Relaxed);
        self.0.path(from, to)
    }
}

#[test]
fn a_crowd_that_gets_away_all_at_once_all_moves_with_few_searches_per_tick() {
    let searches = Arc::new(AtomicUsize::new(0));
    let mut ground = square(300.0, &[]);
    ground.paths = Box::new(Counting(ground.paths, Arc::clone(&searches)));
    let mut simulation = town(ground, Mind::Flees, 600);
    show(&mut simulation, USUAL, 2);
    let at = player(&simulation).position;
    let before = characters(&simulation);
    let mut most = 0;
    let mut ran = vec![false; before.len()];
    for _ in 0..80 {
        let so_far = searches.load(Ordering::Relaxed);
        // From 40 m away they see it, from 100 m they hear it.
        show(&mut simulation, LOUD, 1);
        most = most.max(searches.load(Ordering::Relaxed) - so_far);
        for (number, state) in characters(&simulation).iter().enumerate() {
            ran[number] |= state.velocity.x.hypot(state.velocity.y) > 3.0;
        }
    }
    assert_eq!(most, SEARCHES_PER_TICK);
    let mut heard = 0;
    for (number, from) in before.iter().enumerate() {
        if flat(from.position, at) < 95.0 {
            assert!(ran[number], "character {number} never ran");
            heard += 1;
        }
    }
    assert!(heard > 200, "{heard}");
}

/// Wanderers stand until they have a way, so all of them move only if all get their turn.
#[test]
fn every_wanderer_gets_its_turn_to_search() {
    let mut simulation = town(square(200.0, &[]), Mind::Wanders, 2000);
    let from = characters(&simulation);
    // Two searches each, at most, before all have a way.
    for _ in 0..2 * from.len().div_ceil(SEARCHES_PER_TICK) + 10 {
        step(&mut simulation, &[]);
    }
    let still = characters(&simulation)
        .iter()
        .zip(&from)
        .filter(|(now, before)| flat(now.position, before.position) < 0.05)
        .count();
    assert_eq!(still, 0, "of {}", from.len());
}

#[test]
fn those_that_keep_asking_for_a_way_do_not_hold_up_the_others() {
    let mut simulation = town(square(200.0, &[]), Mind::Restless, 600);
    let from = characters(&simulation);
    for _ in 0..80 {
        step(&mut simulation, &[]);
    }
    let still = characters(&simulation)
        .iter()
        .zip(&from)
        .filter(|(now, before)| now.stance == USUAL && flat(now.position, before.position) < 0.05)
        .count();
    assert_eq!(still, 0, "of {}", from.len());
}

#[derive(Default)]
struct Sent(Vec<Vec<u8>>);

impl Datagrams for Sent {
    fn send(&mut self, _: SocketAddr, payload: &[u8]) {
        self.0.push(payload.to_vec());
    }

    fn receive(&mut self) -> Option<(SocketAddr, Vec<u8>)> {
        None
    }
}

#[test]
fn gateways_learn_of_the_characters_and_that_nobody_controls_them() {
    let mut server = Server::new(town(square(20.0, &[]), Mind::Watches, 100));
    let gateway = SocketAddr::from(([127, 0, 0, 1], 1));
    server.receive(Duration::ZERO, gateway, &ToZone::Listen.encode()[0]);
    let mut sent = Sent::default();
    server.tick(Duration::ZERO, Tick(0), &mut sent);
    let entities: BTreeMap<EntityId, _> = sent
        .0
        .iter()
        .flat_map(|payload| {
            let FromZone::States { states, .. } = FromZone::decode(payload).expect("states");
            states
        })
        .map(|entity| (entity.state.id, entity))
        .collect();
    assert_eq!(entities.len(), server.simulation().characters());
    assert!(entities.len() > 1);
    for (id, entity) in entities {
        assert!(id.0 >= FIRST_CHARACTER);
        assert_eq!(entity.state.kind, CHARACTER);
        assert_eq!(entity.controlled, None);
    }
}
