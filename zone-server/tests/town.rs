//! The townspeople in a zone, as the players around them see them.

#![allow(
    clippy::expect_used,
    reason = "a made-up world that is wrong fails the test"
)]

mod common;

use common::{Block, geometry, walker, world};
use worldsim_core::{EntityId, EntityState, Shots, StanceId, Tick, Vec3, Wish};
use worldsim_urban_rules::{STANCES, Urban};
use worldsim_zone_server::{Input, Simulation};

const LOADED: Tick = Tick(1000);

fn stance(name: &str) -> StanceId {
    let at = STANCES.iter().position(|&s| s == name).expect("a stance");
    StanceId(u16::try_from(at).expect("small"))
}

fn town(half: f32, blocks: &[Block], characters: usize) -> Simulation {
    let world = world(&geometry(&[[-half, -half, half, half]], blocks), walker());
    let urban = Urban::new().expect("a universe");
    Simulation::new(world, walker(), LOADED).inhabited(Box::new(urban), characters)
}

fn armed(entity: u64, sequence: u32, east: f32, north: f32) -> Input {
    let wish = Wish::new(east, north).expect("finite");
    Input {
        entity: EntityId(entity),
        connection: 1,
        sequence,
        seen: LOADED,
        wish: wish.with_stance(stance("armed")),
        shots: Shots::NONE,
        board: None,
        motion: None,
    }
}

fn step(simulation: &mut Simulation, inputs: &[Input]) -> Vec<EntityState> {
    simulation.step(Tick(simulation.tick().0 + 1), inputs);
    simulation
        .walkers()
        .filter(|walker| walker.controlled.is_none())
        .map(|walker| walker.state)
        .collect()
}

fn flat(a: Vec3, b: Vec3) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}

/// Whoever flees turns its back to the weapon, and must not forget it for that.
#[test]
fn someone_who_is_chased_does_not_calm_down() {
    let mut chased = 0;
    for victim in 0..4 {
        let mut simulation = town(400.0, &[], 12);
        let from = step(&mut simulation, &[])[victim];
        let (sin, cos) = from.heading.sin_cos();
        let mut hunter = Vec3::new(
            from.position.x + 6.0 * cos,
            from.position.y + 6.0 * sin,
            0.0,
        );
        simulation.enter(&armed(1, 0, 0.0, 0.0), hunter);
        let mut victim_at = from.position;
        let mut fled = false;
        for sequence in 1..700 {
            let (east, north) = (victim_at.x - hunter.x, victim_at.y - hunter.y);
            // It stays 3 m behind.
            let speed = ((flat(victim_at, hunter) - 3.0) / 0.2).clamp(0.0, 1.0);
            let way = east.hypot(north).max(0.01);
            let input = armed(1, sequence, east / way * speed, north / way * speed);
            let now = step(&mut simulation, &[input])[victim];
            victim_at = now.position;
            hunter = simulation
                .walkers()
                .find(|walker| walker.controlled.is_some())
                .expect("the hunter")
                .state
                .position;
            fled |= now.stance == stance("fleeing");
            assert!(
                !fled || now.stance == stance("fleeing"),
                "victim {victim} calmed down after {sequence} ticks, {} m away",
                flat(victim_at, hunter)
            );
        }
        chased += usize::from(fled);
    }
    assert!(chased > 1, "{chased}");
}

#[test]
fn nobody_shakes_on_the_spot_between_two_weapons() {
    let weapons = [Vec3::default(), Vec3::new(25.0, 0.0, 0.0)];
    let mut simulation = town(100.0, &[], 600);
    for (entity, at) in (1..).zip(weapons) {
        simulation.enter(&armed(entity, 0, 0.0, 0.0), at);
    }
    let start = step(&mut simulation, &[]);
    let mut before = start.clone();
    let mut fled = vec![false; start.len()];
    let mut turns = vec![0; start.len()];
    for sequence in 1..300 {
        let inputs = [1, 2].map(|entity| armed(entity, sequence, 0.0, 0.0));
        let now = step(&mut simulation, &inputs);
        for (number, (was, is)) in before.iter().zip(&now).enumerate() {
            let flees = [was, is].map(|state| state.stance == stance("fleeing"));
            fled[number] |= flees[1];
            let back = (was.heading - is.heading).cos() < -0.4;
            turns[number] += usize::from(flees == [true, true] && back);
        }
        before = now;
    }
    let between = |state: &EntityState| {
        (3.0..22.0).contains(&state.position.x) && state.position.y.abs() < 8.0
    };
    let mut trapped = 0;
    for number in 0..start.len() {
        assert!(turns[number] < 5, "{number} turned {} times", turns[number]);
        if fled[number] && between(&start[number]) {
            trapped += 1;
            for weapon in weapons {
                let left = flat(before[number].position, weapon);
                assert!(left > 25.0, "{number} is still {left} m from a weapon");
            }
        }
    }
    assert!(trapped > 3, "{trapped}");
}

/// In a panic the screams come from every side, and new ones all the time.
#[test]
fn nobody_shakes_on_the_spot_among_screams() {
    let blocks: Vec<Block> = (-3_i8..=3)
        .flat_map(|x| (-3_i8..=3).map(move |y| (f32::from(x) * 30.0, f32::from(y) * 30.0)))
        .map(|(x, y)| Block::new((x + 15.0, y + 15.0), (10.0, 10.0), 0.0))
        .collect();
    let mut simulation = town(180.0, &blocks, 3000);
    let weapons = [(0.0, 0.0), (60.0, 0.0), (0.0, 60.0), (-60.0, -60.0)];
    for (entity, (x, y)) in (1..).zip(weapons) {
        simulation.enter(&armed(entity, 0, 0.0, 0.0), Vec3::new(x, y, 0.0));
    }
    let mut before = step(&mut simulation, &[]);
    let mut turns = vec![0; before.len()];
    let mut hurried = 0;
    for sequence in 1..300 {
        let inputs = [1, 2, 3, 4].map(|entity| armed(entity, sequence, 0.0, 0.0));
        let now = step(&mut simulation, &inputs);
        for (number, (was, is)) in before.iter().zip(&now).enumerate() {
            if [was, is]
                .iter()
                .all(|state| state.stance == stance("hurrying"))
            {
                hurried += 1;
                turns[number] += usize::from((was.heading - is.heading).cos() < -0.4);
            }
        }
        before = now;
    }
    assert!(hurried > 10_000, "{hurried}");
    let shaking = turns.iter().filter(|&&turns| turns >= 2).count();
    assert!(shaking < 10, "{shaking} people turned back more than once");
}
