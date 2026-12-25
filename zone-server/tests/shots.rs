//! Shots and harm in a zone: who is hit, who goes out, who comes back, and what the townspeople do.

#![allow(
    clippy::expect_used,
    reason = "a made-up world that is wrong fails the test"
)]

mod common;

use std::collections::BTreeSet;

use common::{Block, geometry, walker, world};
use worldsim_core::{EntityId, EntityState, Health, Shot, Shots, StanceId, Tick, Vec3, Wish};
use worldsim_urban_rules::{STANCES, Urban};
use worldsim_zone_server::{Blow, FIRST_CHARACTER, Input, Simulation, Walker};

const LOADED: Tick = Tick(1000);
/// An entity that is no player and no character.
const NOBODY: EntityId = EntityId(999);

fn stance(name: &str) -> StanceId {
    let at = STANCES.iter().position(|&s| s == name).expect("a stance");
    StanceId(u16::try_from(at).expect("small"))
}

fn flat(a: Vec3, b: Vec3) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}

fn at(x: f32, y: f32) -> Vec3 {
    Vec3::new(x, y, 0.0)
}

fn health(percent: u8) -> Health {
    Health::new(percent).expect("a percentage")
}

/// A town, and the players that send it input at every tick.
struct Game {
    simulation: Simulation,
    sequence: u32,
}

impl Game {
    fn new(half: f32, blocks: &[Block], characters: usize) -> Self {
        let world = world(&geometry(&[[-half, -half, half, half]], blocks), walker());
        let urban = Urban::new().expect("a universe");
        let simulation =
            Simulation::new(world, walker(), LOADED).inhabited(Box::new(urban), characters);
        Self {
            simulation,
            sequence: 0,
        }
    }

    fn input(&mut self, entity: u64, wish: Wish, shots: &[Shot]) -> Input {
        self.sequence += 1;
        Input {
            entity: EntityId(entity),
            connection: 1,
            sequence: self.sequence,
            seen: self.simulation.tick(),
            wish,
            shots: Shots::new(shots.iter().copied()).expect("shots in order"),
        }
    }

    /// Puts a player that holds itself like this at a place.
    fn enter(&mut self, entity: u64, stance: &str, position: Vec3) {
        let input = self.input(entity, standing(stance), &[]);
        self.simulation.enter(&input, position);
    }

    fn step(&mut self, inputs: &[Input]) {
        self.simulation
            .step(Tick(self.simulation.tick().0 + 1), inputs);
    }

    /// One tick in which each of these players sends its wish.
    fn tick(&mut self, players: &[(u64, Wish)]) {
        let inputs: Vec<Input> = players
            .iter()
            .map(|&(entity, wish)| self.input(entity, wish, &[]))
            .collect();
        self.step(&inputs);
    }

    fn walker(&self, entity: u64) -> Walker {
        self.simulation
            .walkers()
            .find(|walker| walker.state.id.0 == entity)
            .expect("an entity")
    }

    fn state(&self, entity: u64) -> EntityState {
        self.walker(entity).state
    }

    fn characters(&self) -> Vec<EntityState> {
        self.simulation
            .walkers()
            .filter(|walker| walker.controlled.is_none())
            .map(|walker| walker.state)
            .collect()
    }

    fn strike(&mut self, by: EntityId, target: EntityId, harm: u8) {
        self.simulation.strike(&[Blow { by, target, harm }]);
    }
}

fn standing(name: &str) -> Wish {
    Wish::STAY.with_stance(stance(name))
}

fn walking(name: &str, east: f32, north: f32) -> Wish {
    Wish::new(east, north)
        .expect("finite")
        .with_stance(stance(name))
}

#[test]
fn health_falls_to_nothing_and_the_blows_of_one_call_all_count() {
    let mut game = Game::new(20.0, &[], 0);
    game.enter(1, "usual", at(0.0, 0.0));
    let target = EntityId(1);
    game.strike(NOBODY, target, 30);
    assert_eq!(game.state(1).health, health(70));
    game.strike(NOBODY, EntityId(2), 30);
    assert_eq!(game.simulation.harms().len(), 1, "nobody was there");

    let blow = |by| Blow {
        by: EntityId(by),
        target,
        harm: 60,
    };
    game.simulation.strike(&[blow(7), blow(8), blow(9)]);
    assert_eq!(game.state(1).health, health(0));
    let by: Vec<(u64, bool)> = game.simulation.harms()[1..]
        .iter()
        .map(|harm| (harm.by.0, harm.out))
        .collect();
    assert_eq!(by, [(7, true), (8, true), (9, true)]);

    game.strike(NOBODY, target, 10);
    assert_eq!(game.simulation.harms().len(), 4, "it was out already");
    game.tick(&[]);
    assert_eq!(game.simulation.harms(), []);
}

#[test]
fn a_player_that_is_out_does_not_move_and_gets_up_elsewhere_after_five_seconds() {
    let mut game = Game::new(20.0, &[], 0);
    game.enter(1, "armed", at(0.0, 0.0));
    let east = walking("armed", 1.0, 0.0);
    game.tick(&[(1, east)]);
    let before = game.state(1);
    assert!(before.velocity.x > 3.0);
    game.strike(NOBODY, EntityId(1), 100);
    let fell = game.simulation.tick();
    for _ in 0..99 {
        game.tick(&[(1, walking("armed", 0.0, 1.0))]);
        let out = game.state(1);
        assert_eq!(out.health, health(0));
        assert_eq!(out.stance, stance("usual"));
        assert_eq!(out.velocity, Vec3::default());
        assert_eq!(
            (out.position, out.heading),
            (before.position, before.heading)
        );
        // It still counts as controlled, and its packets still count.
        let by = game.walker(1).controlled.expect("a player");
        assert_eq!(by.sequence, game.sequence);
    }
    game.tick(&[(1, standing("armed"))]);
    assert_eq!(game.simulation.tick(), Tick(fell.0 + 100));
    let up = game.state(1);
    assert_eq!(up.health, Health::FULL);
    assert_eq!(up.stance, stance("armed"));
    assert!(
        flat(up.position, before.position) >= 0.8,
        "{:?}",
        up.position
    );
}

#[test]
fn whoever_gets_up_finds_a_place_before_the_newcomers_and_waits_without_one() {
    // Room for a few bodies only.
    let mut game = Game::new(1.5, &[], 0);
    let ids: Vec<u64> = (1..40).collect();
    let asking: Vec<(u64, Wish)> = ids.iter().map(|&id| (id, Wish::STAY)).collect();
    game.tick(&asking);
    let room = game.simulation.walkers().len();
    game.strike(NOBODY, EntityId(1), 100);
    for _ in 0..150 {
        game.tick(&asking);
    }
    // Every place is taken, its own included.
    assert_eq!(game.state(1).health, health(0));
    assert_eq!(game.simulation.walkers().len(), room);
    // One of the others leaves, and its place goes to the one that is down, not to a newcomer.
    let stays: Vec<(u64, Wish)> = asking.iter().copied().filter(|&(id, _)| id != 2).collect();
    let there = |game: &Game| {
        game.simulation
            .walkers()
            .any(|walker| walker.state.id.0 == 2)
    };
    while there(&game) {
        game.tick(&stays);
    }
    assert_eq!(game.state(1).health, Health::FULL);
    assert_eq!(game.simulation.walkers().len(), room - 1);
}

#[test]
fn a_character_that_is_out_lies_still_and_another_takes_its_place_after_twenty_seconds() {
    let mut game = Game::new(60.0, &[], 100);
    for _ in 0..40 {
        game.tick(&[]);
    }
    let before = game.characters();
    let victim = before[3];
    game.strike(NOBODY, victim.id, 100);
    let lies = game.characters()[3];
    for _ in 0..399 {
        game.tick(&[]);
        let out = game.characters()[3];
        assert_eq!(out.id, victim.id);
        assert_eq!(out.health, health(0));
        assert_eq!(out.stance, stance("usual"));
        assert_eq!(out.velocity, Vec3::default());
        assert_eq!((out.position, out.heading), (lies.position, lies.heading));
    }
    game.tick(&[]);
    let after = game.characters();
    assert_eq!(after.len(), before.len());
    let newcomer = after[3];
    assert!(before.iter().all(|old| old.id != newcomer.id));
    assert!(newcomer.id.0 >= FIRST_CHARACTER);
    assert_eq!(newcomer.health, Health::FULL);
    assert!(flat(newcomer.position, lies.position) > 1.0);
    // The one that is gone cannot be harmed any more, the new one can.
    game.strike(NOBODY, victim.id, 10);
    assert_eq!(game.simulation.harms(), []);
    game.strike(NOBODY, newcomer.id, 10);
    assert_eq!(game.characters()[3].health, health(90));
}

#[test]
fn no_two_entities_ever_share_an_id() {
    let mut game = Game::new(60.0, &[], 50);
    game.enter(1, "usual", at(0.0, 0.0));
    let mut gone = BTreeSet::new();
    let mut there: BTreeSet<EntityId> = BTreeSet::new();
    for tick in 0..2000 {
        // Each one in turn, so that many places change hands more than once.
        let all = game.characters();
        let target = all[tick % all.len()].id;
        if tick % 7 == 0 {
            game.strike(NOBODY, target, 100);
        }
        game.tick(&[(1, Wish::STAY)]);
        let ids: Vec<EntityId> = game.simulation.walkers().map(|w| w.state.id).collect();
        let now: BTreeSet<EntityId> = ids.iter().copied().collect();
        assert_eq!(now.len(), ids.len(), "twice at tick {tick}");
        assert!(now.is_disjoint(&gone), "one came back at tick {tick}");
        gone.extend(there.difference(&now).copied());
        there = now;
    }
    assert!(gone.len() > 100, "{}", gone.len());
}

/// Nothing shows of the one who harms: only the pain says who it is.
#[test]
fn a_passer_by_that_is_harmed_gets_away_from_whoever_did_it_also_without_looking() {
    let mut game = Game::new(200.0, &[], 300);
    game.enter(1, "usual", at(0.0, 0.0));
    for _ in 0..20 {
        game.tick(&[(1, Wish::STAY)]);
    }
    let player = game.state(1).position;
    let behind = |state: &EntityState| {
        let way = (player.y - state.position.y).atan2(player.x - state.position.x);
        (way - state.heading).cos() < -0.5
    };
    let targets: Vec<EntityState> = game
        .characters()
        .into_iter()
        .filter(|state| behind(state) && flat(state.position, player) > 45.0)
        .take(20)
        .collect();
    assert_eq!(targets.len(), 20);
    for target in &targets {
        assert_eq!(target.stance, stance("usual"));
        game.strike(EntityId(1), target.id, 10);
    }
    for _ in 0..60 {
        game.tick(&[(1, Wish::STAY)]);
    }
    let mut fled = 0;
    for target in &targets {
        let now = game.state(target.id.0);
        if now.stance == stance("fleeing") {
            let (was, is) = (flat(target.position, player), flat(now.position, player));
            assert!(is > was + 5.0, "from {was} m to {is} m");
            fled += 1;
        } else {
            // The brave stand up to it instead.
            assert_eq!(now.stance, stance("confronting"));
        }
    }
    assert!(fled > 10, "{fled}");
}
