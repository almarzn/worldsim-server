//! A character that goes to another server does as one that stayed.
#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use worldsim_core::{
    EntityId, EntityState, Go, Health, KindId, Lean, Record, Sense, StanceId, TICKS_PER_SECOND,
    Tick, Universe, Vec3,
};
use worldsim_medieval_rules::{KINDS, Medieval, STANCES};

fn number(names: &[&str], wanted: &str) -> u16 {
    u16::try_from(names.iter().position(|&name| name == wanted).unwrap()).unwrap()
}

fn body(id: u64, kind: &str, stance: &str, x: f32) -> EntityState {
    EntityState {
        id: EntityId(id),
        kind: KindId(number(&KINDS, kind)),
        stance: StanceId(number(&STANCES, stance)),
        health: Health::FULL,
        position: Vec3::new(x, 0.0, 0.0),
        velocity: Vec3::default(),
        heading: 0.0,
        lean: Lean::default(),
        aboard: None,
    }
}

#[test]
fn an_inhabitant_that_changes_server_does_as_one_that_stays() {
    let universe = Medieval::new().unwrap();
    let own = body(100, "villager", "usual", 0.0);
    let (mut fled, mut stood) = (0, 0);
    for seed in 0..200 {
        let mut stays = universe.character(seed);
        let mut moves = universe.character(seed);
        for tick in 0..60 * TICKS_PER_SECOND {
            let now = Tick(1000 + tick);
            // Down to 0 and up again: near the middle, what it did last decides what it does next.
            let health = (tick / 5 % 200).abs_diff(100);
            let own = EntityState {
                health: Health::new(u8::try_from(health).unwrap()).unwrap(),
                ..own
            };
            // Three blades, one after the other, each from farther.
            if tick % (7 * TICKS_PER_SECOND) == seed % 40 && tick < 30 * TICKS_PER_SECOND {
                let far = 5.0 + f32::from(u8::try_from(tick / TICKS_PER_SECOND).unwrap());
                let other = body(1 + tick % 3, "player", "blade_drawn", far);
                stays.notice(now, &own, &other, Sense::Sight);
                moves.notice(now, &own, &other, Sense::Sight);
            }
            let order = stays.think(now, &own);
            assert_eq!(moves.think(now, &own), order, "seed {seed}, tick {tick}");
            fled += u32::from(matches!(order.go, Go::AwayFrom(_)));
            stood += u32::from(matches!(order.go, Go::To { .. }));
            if (tick + seed) % 9 == 0 {
                moves = universe.resume(seed, &moves.save(now));
            }
        }
    }
    assert!(fled > 1000 && stood > 100, "{fled} {stood}");
}

#[test]
fn a_record_that_makes_no_sense_gives_a_new_character() {
    let universe = Medieval::new().unwrap();
    let own = body(100, "villager", "usual", 0.0);
    let odd = Record::default().with(1, &7_u64).with(2, &7_u64);
    for saved in [Record::default(), odd] {
        let mut character = universe.resume(5, &saved);
        let mut new = universe.character(5);
        assert_eq!(character.think(Tick(9), &own), new.think(Tick(9), &own));
    }
}
