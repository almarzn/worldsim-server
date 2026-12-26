//! Shots and harm in a zone: who is hit, who goes out, who comes back, and what the townspeople do.

#![allow(
    clippy::expect_used,
    reason = "a made-up world that is wrong fails the test"
)]

mod common;

use std::{collections::BTreeSet, num::NonZeroUsize};

use common::{Block, Random, geometry, walker, world};
use worldsim_core::{
    Ability, Character, EntityId, EntityState, Go, Health, KindId, Order, Sense, Shot, ShotNumber,
    Shots, Signs, StanceId, Tick, Universe, Vec3, Wish,
};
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
            board: None,
            motion: None,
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

    /// One tick in which an armed player sends these shots.
    fn fire(&mut self, entity: u64, shots: &[Shot]) {
        let input = self.input(entity, standing("armed"), shots);
        self.step(&[input]);
    }

    /// A shot at the chest of one who stands at `target`, aimed at the picture of the last tick.
    fn shot(&self, number: u32, target: Vec3) -> Shot {
        Shot {
            number: ShotNumber(number),
            seen: self.simulation.tick(),
            at: Vec3::new(target.x, target.y, target.z + 1.2),
        }
    }

    fn wait(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.tick(&[]);
        }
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

/// An armed player 1 at the start, and others around it, all in a picture that can be aimed at.
fn range(blocks: &[Block], others: &[(u64, Vec3)]) -> Game {
    let mut game = Game::new(60.0, blocks, 0);
    game.enter(1, "armed", at(0.0, 0.0));
    for &(entity, position) in others {
        game.enter(entity, "usual", position);
    }
    game.wait(1);
    game
}

/// The last shot answered.
fn answered(game: &Game, entity: u64) -> u32 {
    game.walker(entity).controlled.expect("a player").shot.0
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
fn whoever_gets_up_is_far_from_where_it_fell() {
    let mut game = Game::new(100.0, &[], 0);
    let ids = 1..=20;
    for (id, x) in ids.clone().zip((0_u8..).map(f32::from)) {
        game.enter(id, "usual", at(2.0 * x, 0.0));
    }
    game.wait(1);
    let fell: Vec<Vec3> = ids.clone().map(|id| game.state(id).position).collect();
    for id in ids.clone() {
        game.strike(NOBODY, EntityId(id), 100);
    }
    // A few get up in each tick.
    game.wait(110);
    for (id, fell) in ids.zip(fell) {
        let up = game.state(id);
        assert_eq!(up.health, Health::FULL, "{id}");
        assert!(flat(up.position, fell) >= 50.0, "{id}: {:?}", up.position);
    }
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

#[test]
fn three_hits_put_a_player_out() {
    let target = at(10.0, 0.0);
    let mut game = range(&[], &[(2, target)]);
    for (number, left) in [(1, 66), (2, 32), (3, 0)] {
        let shot = game.shot(number, target);
        game.fire(1, &[shot]);
        assert_eq!(game.state(2).health, health(left), "shot {number}");
        let harm = game.simulation.harms()[0];
        assert_eq!(
            (harm.by, harm.target, harm.harm, harm.out, harm.position),
            (EntityId(1), EntityId(2), 34, left == 0, target)
        );
        assert_eq!(answered(&game, 1), number);
        game.wait(5);
    }
}

#[test]
fn a_wall_stops_a_shot() {
    let target = at(10.0, 0.0);
    let wall = Block::new((5.0, 0.0), (0.5, 3.0), 0.0);
    let mut game = range(&[wall], &[(2, target)]);
    let shot = game.shot(1, target);
    game.fire(1, &[shot]);
    assert_eq!(game.simulation.harms(), []);
    assert_eq!(game.state(1).stance, stance("firing"), "it did fire");
}

#[test]
fn the_nearest_of_two_in_line_is_hit_also_past_the_point_aimed_at() {
    let mut game = range(&[], &[(2, at(20.0, 0.0)), (3, at(30.0, 0.0))]);
    // Aimed well short of both.
    let shot = game.shot(1, at(5.0, 0.0));
    let aim = Shot {
        at: Vec3::new(5.0, 0.0, 1.5),
        ..shot
    };
    game.fire(1, &[aim]);
    assert_eq!(game.state(2).health, health(66));
    assert_eq!(game.state(3).health, Health::FULL);
}

#[test]
fn a_shot_goes_no_farther_than_its_range() {
    let mut game = Game::new(60.0, &[], 0);
    game.enter(1, "armed", at(-40.0, 0.0));
    game.enter(2, "usual", at(19.0, 0.0));
    game.wait(1);
    let shot = game.shot(1, at(19.0, 0.0));
    game.fire(1, &[shot]);
    assert_eq!(game.state(2).health, health(66), "59 m away");
    let mut other = Game::new(60.0, &[], 0);
    other.enter(1, "armed", at(-40.0, 0.0));
    other.enter(2, "usual", at(21.5, 0.0));
    other.wait(1);
    let shot = other.shot(1, at(21.5, 0.0));
    other.fire(1, &[shot]);
    assert_eq!(other.state(2).health, Health::FULL, "61 m away");
}

#[test]
fn a_target_that_ran_is_hit_where_it_was_seen() {
    let mut game = range(&[], &[(2, at(10.0, 0.0))]);
    let run = walking("usual", 0.0, 1.0);
    for _ in 0..5 {
        game.tick(&[(2, run)]);
    }
    let then = game.shot(1, game.state(2).position);
    for _ in 0..4 {
        game.tick(&[(2, run)]);
    }
    assert!(flat(game.state(2).position, then.at) > 0.5, "it is gone");
    game.fire(1, &[then]);
    assert_eq!(game.simulation.harms().len(), 1);
    for _ in 0..5 {
        game.tick(&[(2, run)]);
    }
    // At the same spot, in the picture of now: nobody is there.
    let now = Shot {
        number: ShotNumber(2),
        seen: game.simulation.tick(),
        ..then
    };
    game.fire(1, &[now]);
    assert_eq!(game.simulation.harms(), []);
    assert_eq!(game.state(1).stance, stance("firing"), "it did fire");
}

#[test]
fn a_target_seen_longer_ago_than_250_ms_is_hit_only_where_it_was_250_ms_ago() {
    let mut game = range(&[], &[(2, at(10.0, 0.0))]);
    let run = walking("usual", 0.0, 1.0);
    let then = game.shot(1, game.state(2).position);
    for _ in 0..12 {
        game.tick(&[(2, run)]);
    }
    game.fire(1, &[then]);
    assert_eq!(game.simulation.harms(), []);
    assert_eq!(game.state(1).stance, stance("firing"), "it did fire");
}

#[test]
fn a_server_that_runs_late_looks_no_farther_back() {
    let mut game = range(&[], &[(2, at(10.0, 0.0))]);
    let run = walking("usual", 0.0, 1.0);
    let then = game.shot(1, game.state(2).position);
    // 200 ms from one tick to the next.
    let late = |game: &mut Game, id: u64, wish: Wish, shots: &[Shot]| {
        let input = game.input(id, wish, shots);
        let next = Tick(game.simulation.tick().0 + 4);
        game.simulation.step(next, &[input]);
    };
    for _ in 0..4 {
        late(&mut game, 2, run, &[]);
    }
    assert!(flat(game.state(2).position, then.at) > 0.5, "it is gone");
    late(&mut game, 1, standing("armed"), &[then]);
    assert_eq!(game.simulation.harms(), []);
    assert_eq!(game.state(1).stance, stance("firing"), "it did fire");
}

#[test]
fn a_shot_aimed_before_getting_up_is_not_fired() {
    let mut game = range(&[], &[]);
    game.strike(NOBODY, EntityId(1), 100);
    let mut then = game.shot(1, at(10.0, 0.0));
    while game.state(1).health == health(0) {
        then.seen = game.simulation.tick();
        game.tick(&[(1, standing("armed"))]);
    }
    game.fire(1, &[then]);
    assert_eq!(game.state(1).stance, stance("armed"));
    let now = Shot {
        number: ShotNumber(2),
        seen: game.simulation.tick(),
        ..then
    };
    game.fire(1, &[now]);
    assert_eq!(game.state(1).stance, stance("firing"));
}

#[test]
fn whoever_falls_where_few_places_are_50_m_away_still_gets_up_far() {
    let mut game = Game::new(45.0, &[], 0);
    for _ in 0..20 {
        game.enter(1, "usual", at(0.0, 0.0));
        game.strike(NOBODY, EntityId(1), 100);
        game.wait(101);
        let up = game.state(1);
        assert_eq!(up.health, Health::FULL);
        assert!(flat(up.position, at(0.0, 0.0)) > 20.0, "{:?}", up.position);
    }
}

#[test]
fn a_shot_that_comes_again_is_fired_once() {
    let target = at(10.0, 0.0);
    let mut game = range(&[], &[(2, target)]);
    let shot = game.shot(1, target);
    let packet = game.input(1, standing("armed"), &[shot]);
    game.step(&[packet, packet]);
    assert_eq!(game.state(2).health, health(66));
    game.wait(6);
    game.step(&[packet]);
    // A later packet still holds it.
    game.fire(1, &[shot]);
    game.wait(6);
    assert_eq!(game.state(2).health, health(66));
}

#[test]
fn a_shot_aimed_before_the_player_appeared_or_the_zone_loaded_is_only_answered() {
    let target = at(10.0, 0.0);
    let mut game = Game::new(60.0, &[], 0);
    game.enter(2, "usual", target);
    game.wait(5);
    // The packet that makes it appear.
    let first = game.shot(1, target);
    let packet = game.input(1, standing("armed"), &[first]);
    game.step(&[packet]);
    assert_eq!(answered(&game, 1), 1);
    // Aimed before it appeared, from a packet that came after.
    let before = Shot {
        number: ShotNumber(2),
        seen: Tick(game.simulation.tick().0 - 1),
        ..first
    };
    game.fire(1, &[first, before]);
    assert_eq!(answered(&game, 1), 2);
    let loaded = Shot {
        number: ShotNumber(3),
        seen: Tick(LOADED.0 - 1),
        ..first
    };
    game.fire(1, &[loaded]);
    assert_eq!(answered(&game, 1), 3);
    game.wait(10);
    assert_eq!(game.state(2).health, Health::FULL);
    // One aimed since is fired.
    let shot = game.shot(4, target);
    game.fire(1, &[shot]);
    assert_eq!(game.state(2).health, health(66));
}

#[test]
fn a_shot_more_than_a_second_old_is_not_fired() {
    let target = at(10.0, 0.0);
    let mut game = range(&[], &[(2, target)]);
    game.wait(40);
    let now = game.simulation.tick().0;
    // It is one tick older when it fires.
    let aimed = |number, ago| Shot {
        seen: Tick(now - ago),
        ..game.shot(number, target)
    };
    let (stale, fresh) = (aimed(1, 20), aimed(2, 19));
    game.fire(1, &[stale, fresh]);
    assert_eq!(game.simulation.harms().len(), 1, "the next one is tried");
    assert_eq!(answered(&game, 1), 2);
}

#[test]
fn shots_of_one_packet_fire_one_cooldown_apart_and_those_beyond_four_never() {
    let (east, north) = (at(10.0, 0.0), at(0.0, 10.0));
    let mut game = range(&[], &[(2, east), (3, north)]);
    let shots: Vec<Shot> = (1..=8)
        .map(|number| game.shot(number, if number % 2 == 1 { east } else { north }))
        .collect();
    let mut fired = Vec::new();
    for tick in 0..60 {
        if tick == 0 {
            game.fire(1, &shots);
        } else {
            game.tick(&[]);
        }
        fired.extend(
            game.simulation
                .harms()
                .iter()
                .map(|harm| (tick, harm.target.0)),
        );
    }
    assert_eq!(fired, [(0, 2), (5, 3), (10, 2), (15, 3)]);
    assert_eq!(answered(&game, 1), 8);
}

#[test]
fn one_who_is_not_armed_fires_nothing() {
    let target = at(10.0, 0.0);
    let mut game = range(&[], &[(2, target)]);
    let shot = game.shot(1, target);
    let input = game.input(1, standing("usual"), &[shot]);
    game.step(&[input]);
    // The shot is gone, not kept for when it draws.
    for _ in 0..10 {
        game.tick(&[(1, standing("armed"))]);
    }
    assert_eq!(game.state(2).health, Health::FULL);
    assert_eq!(answered(&game, 1), 1);
}

#[test]
fn a_shooter_faces_where_it_fired_until_it_can_fire_again() {
    let mut game = range(&[], &[]);
    let east = walking("armed", 1.0, 0.0);
    game.tick(&[(1, east)]);
    let shot = game.shot(1, at(game.state(1).position.x, 10.0));
    let input = game.input(1, east, &[shot]);
    game.step(&[input]);
    for tick in 0..5 {
        let shooter = game.state(1);
        assert_eq!(shooter.stance, stance("firing"), "tick {tick}");
        assert!(
            (shooter.heading - std::f32::consts::FRAC_PI_2).abs() < 0.1,
            "tick {tick}: {}",
            shooter.heading
        );
        assert!(shooter.velocity.x > 3.0, "it walks on");
        game.tick(&[(1, east)]);
    }
    let after = game.state(1);
    assert_eq!(after.stance, stance("armed"));
    assert!(after.heading.abs() < 1e-4, "{}", after.heading);
}

#[test]
fn two_players_can_take_each_other_out_in_one_tick() {
    let other = at(10.0, 0.0);
    let mut game = range(&[], &[(2, other)]);
    game.strike(NOBODY, EntityId(1), 70);
    game.strike(NOBODY, EntityId(2), 70);
    let inputs = [(1, game.shot(1, other)), (2, game.shot(1, at(0.0, 0.0)))]
        .map(|(entity, shot)| game.input(entity, standing("armed"), &[shot]));
    game.step(&inputs);
    assert_eq!(game.state(1).health, health(0));
    assert_eq!(game.state(2).health, health(0));
}

#[test]
fn one_who_is_out_fires_nothing_and_shots_pass_over_it() {
    let (near, far) = (at(10.0, 0.0), at(20.0, 0.0));
    let mut game = range(&[], &[(2, near), (3, far)]);
    game.strike(NOBODY, EntityId(2), 100);
    let from_the_ground = game.shot(1, at(0.0, 0.0));
    let input = game.input(2, standing("armed"), &[from_the_ground]);
    game.step(&[input]);
    assert_eq!(game.state(1).health, Health::FULL);
    assert_eq!(answered(&game, 2), 1);
    let shot = game.shot(1, far);
    game.fire(1, &[shot]);
    assert_eq!(game.state(3).health, health(66));
}

#[test]
fn a_passer_by_that_is_shot_gets_away() {
    let mut game = Game::new(100.0, &[], 200);
    game.enter(1, "armed", at(0.0, 0.0));
    game.wait(20);
    let from = game.state(1).position;
    let target = game
        .characters()
        .into_iter()
        .find(|state| (10.0..30.0).contains(&flat(state.position, from)))
        .expect("someone near");
    let shot = game.shot(1, target.position);
    game.fire(1, &[shot]);
    let harm = game.simulation.harms()[0];
    assert!(harm.target.0 >= FIRST_CHARACTER);
    let before = game.state(harm.target.0);
    assert_eq!(before.health, health(66));
    for _ in 0..60 {
        game.tick(&[(1, standing("armed"))]);
    }
    let after = game.state(harm.target.0);
    if after.stance == stance("fleeing") {
        assert!(flat(after.position, from) > flat(before.position, from) + 3.0);
    } else {
        assert_eq!(after.stance, stance("confronting"));
    }
}

/// The wall hides the shooter: all they have to go by is the noise.
#[test]
fn firing_makes_people_get_away_behind_a_wall() {
    let wall = Block::new((0.0, 8.0), (20.0, 0.5), 0.0);
    let mut game = Game::new(60.0, &[wall], 400);
    game.enter(1, "armed", at(0.0, 0.0));
    for _ in 0..20 {
        game.tick(&[(1, standing("armed"))]);
    }
    let from = game.state(1).position;
    let hidden: Vec<EntityId> = game
        .characters()
        .iter()
        .filter(|state| wall.crossed(state.position, from) && flat(state.position, from) < 50.0)
        .map(|state| state.id)
        .collect();
    assert!(hidden.len() > 10, "{}", hidden.len());
    let reacts = |game: &Game, id: &EntityId| {
        let now = game.state(id.0).stance;
        now == stance("fleeing") || now == stance("confronting")
    };
    assert!(hidden.iter().all(|id| !reacts(&game, id)), "too early");
    // Away from all of them.
    let shot = game.shot(1, at(from.x, from.y - 10.0));
    game.fire(1, &[shot]);
    for _ in 0..8 {
        game.tick(&[(1, standing("armed"))]);
    }
    for id in &hidden {
        assert!(reacts(&game, id), "{id:?}");
    }
}

/// A universe in which one can fire again at the next tick, and the passers-by only tell whether they noticed it.
struct Quick;

const NOTICES: StanceId = StanceId(1);
const QUICK_FIRE: StanceId = StanceId(2);

impl Universe for Quick {
    fn player(&self) -> KindId {
        KindId(1)
    }

    fn player_stance(&self, _: StanceId) -> StanceId {
        StanceId(0)
    }

    fn ability(&self, _: &EntityState) -> Option<Ability> {
        Some(Ability {
            range: 10.0,
            harm: 1,
            cooldown: 0,
            stance: QUICK_FIRE,
        })
    }

    fn character(&self, _: u64) -> Box<dyn Character> {
        Box::new(Witness(false))
    }

    fn signs(&self, state: &EntityState) -> Signs {
        let heard = if state.stance == QUICK_FIRE {
            500.0
        } else {
            0.0
        };
        Signs { seen: 0.0, heard }
    }
}

struct Witness(bool);

impl Character for Witness {
    fn kind(&self) -> KindId {
        KindId(2)
    }

    fn notice(&mut self, _: Tick, _: &EntityState, _: &EntityState, _: Sense) {
        self.0 = true;
    }

    fn think(&mut self, _: Tick, _: &EntityState) -> Order {
        Order {
            go: Go::Stay,
            speed: 0.0,
            stance: if self.0 { NOTICES } else { StanceId(0) },
            wary: false,
        }
    }
}

#[test]
fn the_stance_of_a_shot_lasts_at_least_one_tick() {
    let world = world(&geometry(&[[-20.0, -20.0, 20.0, 20.0]], &[]), walker());
    let simulation = Simulation::new(world, walker(), LOADED).inhabited(Box::new(Quick), 40);
    let mut game = Game {
        simulation,
        sequence: 0,
    };
    game.enter(1, "usual", at(0.0, 0.0));
    game.wait(1);
    // One shot at each of four ticks, so that everyone has looked during one of them.
    for number in 1..=4 {
        let shot = game.shot(number, at(5.0, 0.0));
        game.fire(1, &[shot]);
        assert_eq!(game.state(1).stance, QUICK_FIRE);
        // 5 ticks from one to the next, so that each falls on another turn to look.
        game.wait(4);
        assert_eq!(game.state(1).stance, StanceId(0));
    }
    let noticed = game
        .characters()
        .iter()
        .filter(|c| c.stance == NOTICES)
        .count();
    assert_eq!(noticed, game.characters().len());
}

/// Armed players who walk, turn and fire at whoever is near, among townspeople. Everything about every entity at every
/// tick, how much harm was done, and how many characters were replaced.
fn battle(threads: usize) -> (Vec<(u64, [u32; 10])>, usize, usize) {
    let blocks = [
        Block::new((10.0, 5.0), (2.0, 8.0), 0.3),
        Block::new((-12.0, -6.0), (7.0, 2.0), 1.0),
    ];
    let mut game = Game::new(40.0, &blocks, 150);
    game.simulation = game
        .simulation
        .on_threads(NonZeroUsize::new(threads).expect("at least one"))
        .expect("threads");
    let mut random = Random(3);
    let mut states = Vec::new();
    let mut harms = 0;
    let mut newcomers = BTreeSet::new();
    let mut numbers = [0; 30];
    for _ in 0..700 {
        let everyone: Vec<EntityState> = game.simulation.walkers().map(|w| w.state).collect();
        let inputs: Vec<Input> = (0..30_u16)
            .map(|player| {
                let (east, north) = random.direction();
                let mut shots = Vec::new();
                if random.below(4) == 0 && !everyone.is_empty() {
                    let of = u16::try_from(everyone.len()).expect("few");
                    let target = everyone[usize::from(random.below(of))].position;
                    numbers[usize::from(player)] += 1;
                    shots.push(game.shot(numbers[usize::from(player)], target));
                }
                let wish = walking("armed", east, north);
                game.input(u64::from(player), wish, &shots)
            })
            .collect();
        game.step(&inputs);
        harms += game.simulation.harms().len();
        for walker in game.simulation.walkers() {
            let s = walker.state;
            if s.id.0 >= FIRST_CHARACTER + 150 {
                newcomers.insert(s.id);
            }
            let numbers = [
                u32::from(s.stance.0),
                u32::from(s.health.percent()),
                walker.controlled.map_or(0, |by| by.shot.0),
                s.position.x.to_bits(),
                s.position.y.to_bits(),
                s.position.z.to_bits(),
                s.velocity.x.to_bits(),
                s.velocity.y.to_bits(),
                s.velocity.z.to_bits(),
                s.heading.to_bits(),
            ];
            states.push((s.id.0, numbers));
        }
    }
    (states, harms, newcomers.len())
}

#[test]
fn the_same_shots_give_the_same_states_on_any_number_of_threads() {
    let first = battle(1);
    let (ref states, harms, newcomers) = first;
    assert!(states.len() > 100_000, "{}", states.len());
    assert!(harms > 100 && newcomers > 5, "{harms} {newcomers}");
    assert!(first == battle(3), "3 threads differ from one");
}
