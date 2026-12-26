//! The townspeople, seen as the zone server sees them: through `Universe` and `Character` only.

#![expect(
    clippy::unwrap_used,
    reason = "clippy only allows it inside a test, and these helpers serve tests"
)]

use worldsim_core::{
    Ability, Character, EntityId, EntityState, Go, Health, KindId, Lean, Order, Sense, Signs,
    StanceId, TICKS_PER_SECOND, Tick, Universe, Vec3,
};
use worldsim_urban_rules::{KINDS, STANCES, Urban};

const SECOND: u64 = TICKS_PER_SECOND;

fn world() -> Box<dyn Universe> {
    Box::new(Urban::new().unwrap())
}

fn stance(name: &str) -> StanceId {
    let at = STANCES.iter().position(|&s| s == name).unwrap();
    StanceId(u16::try_from(at).unwrap())
}

fn kind(name: &str) -> KindId {
    let at = KINDS.iter().position(|&k| k == name).unwrap();
    KindId(u16::try_from(at).unwrap())
}

fn body(id: u64, x: f32, stance: StanceId) -> EntityState {
    EntityState {
        id: EntityId(id),
        kind: kind("pedestrian"),
        stance,
        health: Health::FULL,
        position: Vec3::new(x, 0.0, 0.0),
        velocity: Vec3::default(),
        heading: 0.0,
        lean: Lean::default(),
        aboard: None,
    }
}

fn me() -> EntityState {
    body(0, 0.0, stance("usual"))
}

/// Someone who holds a weapon in plain sight, `x` meters east.
fn armed(x: f32) -> EntityState {
    body(1, x, stance("armed"))
}

fn screaming(x: f32) -> EntityState {
    body(2, x, stance("fleeing"))
}

fn show(character: &mut dyn Character, now: u64, other: &EntityState, sense: Sense) -> Order {
    character.notice(Tick(now), &me(), other, sense);
    character.think(Tick(now), &me())
}

fn alone(character: &mut dyn Character, now: u64) -> Order {
    character.think(Tick(now), &me())
}

/// The first seed whose character answers a weapon 10 meters away in this stance.
fn seed_that(world: &dyn Universe, answer: &str) -> u64 {
    (0..1000)
        .find(|&seed| {
            let mut character = world.character(seed);
            show(&mut *character, 0, &armed(10.0), Sense::Sight).stance == stance(answer)
        })
        .unwrap()
}

/// How many ticks after one notice at tick 0 the character is still not back to the usual stance.
fn lasts(character: &mut dyn Character, other: &EntityState, sense: Sense) -> u64 {
    let mut order = show(character, 0, other, sense);
    let mut now = 0;
    while order.stance != stance("usual") {
        now += 1;
        assert!(now < 60 * SECOND, "never calm again");
        order = alone(character, now);
    }
    now
}

#[test]
fn a_new_character_strolls_or_rests() {
    let world = world();
    let mut strolls = 0;
    for seed in 0..100 {
        let mut character = world.character(seed);
        assert_eq!(character.kind(), kind("pedestrian"));
        let order = alone(&mut *character, 0);
        assert_eq!(order.stance, stance("usual"));
        if order.go == Go::Wander {
            assert!((1.2..=1.6).contains(&order.speed), "{}", order.speed);
            strolls += 1;
        } else {
            assert_eq!(order.go, Go::Stay);
        }
    }
    assert!((60..100).contains(&strolls), "{strolls}");
}

#[test]
fn the_fearful_flee_from_where_the_weapon_was() {
    let world = world();
    let mut character = world.character(seed_that(&*world, "fleeing"));
    let order = show(&mut *character, 0, &armed(10.0), Sense::Sight);
    assert_eq!(order.go, Go::AwayFrom(Vec3::new(10.0, 0.0, 0.0).into()));
    assert!((order.speed - 4.0).abs() < f32::EPSILON);
    // Out of sight, it still runs from the place it remembers.
    assert_eq!(alone(&mut *character, SECOND), order);
}

#[test]
fn the_brave_confront_until_they_are_hurt() {
    let world = world();
    let mut character = world.character(seed_that(&*world, "confronting"));
    let order = show(&mut *character, 0, &armed(10.0), Sense::Sight);
    let goal = Vec3::new(10.0, 0.0, 0.0);
    assert_eq!(order.go, Go::To { goal, near: 2.0 });
    assert_eq!(order.stance, stance("confronting"));
    let hurt = EntityState {
        health: Health::new(5).unwrap(),
        ..me()
    };
    let order = character.think(Tick(1), &hurt);
    assert_eq!(order.stance, stance("fleeing"));
}

#[test]
fn about_one_in_six_confronts() {
    let world = world();
    let mut brave = 0;
    for seed in 0..1000 {
        let mut character = world.character(seed);
        let order = show(&mut *character, 0, &armed(8.0), Sense::Sight);
        if order.stance == stance("confronting") {
            brave += 1;
        } else {
            assert_eq!(order.stance, stance("fleeing"), "seed {seed}");
        }
    }
    assert!((100..250).contains(&brave), "{brave}");
}

#[test]
fn calm_returns_some_seconds_after_the_last_sighting() {
    let world = world();
    for seed in 0..200 {
        let mut character = world.character(seed);
        let ticks = lasts(&mut *character, &armed(10.0), Sense::Sight);
        assert!(
            (5 * SECOND..=21 * SECOND).contains(&ticks),
            "seed {seed}: {ticks}"
        );
    }
}

#[test]
fn a_rumor_makes_one_hurry_silently_and_not_for_long() {
    let world = world();
    for seed in 0..200 {
        let mut character = world.character(seed);
        let order = show(&mut *character, 0, &screaming(10.0), Sense::Hearing);
        assert_eq!(order.stance, stance("hurrying"), "seed {seed}");
        assert_eq!(order.go, Go::AwayFrom(Vec3::new(10.0, 0.0, 0.0).into()));
        assert!((order.speed - 3.0).abs() < f32::EPSILON);
        assert_eq!(world.signs(&body(0, 0.0, order.stance)), Signs::default());

        let heard = lasts(
            &mut *world.character(seed),
            &screaming(10.0),
            Sense::Hearing,
        );
        let seen = lasts(&mut *world.character(seed), &armed(10.0), Sense::Sight);
        assert!(heard <= 7 * SECOND, "seed {seed}: {heard}");
        assert!(heard < seen, "seed {seed}: {heard} {seen}");
    }
}

#[test]
fn a_rumor_never_replaces_what_was_seen() {
    let world = world();
    for answer in ["fleeing", "confronting"] {
        let mut character = world.character(seed_that(&*world, answer));
        let first = show(&mut *character, 0, &armed(10.0), Sense::Sight);
        let mut hurried = false;
        // Someone else screams all along, from the other side.
        for now in 1..30 * SECOND {
            let order = show(&mut *character, now, &screaming(-10.0), Sense::Hearing);
            if order.stance == stance("hurrying") {
                assert_eq!(order.go, Go::AwayFrom(Vec3::new(-10.0, 0.0, 0.0).into()));
                hurried = true;
            } else {
                assert!(!hurried, "{answer} came back at {now}");
                assert_eq!(order, first, "at {now}");
            }
        }
        assert!(hurried);
    }
}

#[test]
fn a_panic_does_not_echo() {
    let world = world();
    let seer = seed_that(&*world, "fleeing");
    let mut row: Vec<_> = (0..30)
        .map(|i| world.character(if i == 0 { seer } else { seer + i }))
        .collect();
    let mut states: Vec<_> = (0..30_u8)
        .map(|i| body(10 + u64::from(i), 10.0 * f32::from(i), stance("usual")))
        .collect();
    let mut hurried = [false; 30];
    for now in 0..60 * SECOND {
        let before = states.clone();
        for (i, character) in row.iter_mut().enumerate() {
            let own = before[i];
            // Only the first one ever sees the weapon, and only for a second.
            if i == 0 && now < SECOND {
                character.notice(Tick(now), &own, &armed(-5.0), Sense::Sight);
            }
            for other in before.iter().filter(|other| other.id != own.id) {
                let away = (other.position.x - own.position.x).abs();
                if away <= world.signs(other).heard {
                    character.notice(Tick(now), &own, other, Sense::Hearing);
                }
            }
            states[i].stance = character.think(Tick(now), &own).stance;
            hurried[i] |= states[i].stance == stance("hurrying");
        }
    }
    assert!(hurried[1], "nobody heard the scream");
    assert!(!hurried[2..].contains(&true), "{hurried:?}");
    assert!(states.iter().all(|state| state.stance == stance("usual")));
}

#[test]
fn the_same_seed_gives_the_same_orders() {
    let (first, second) = (world(), world());
    for seed in 0..20 {
        let mut a = first.character(seed);
        let mut b = second.character(seed);
        for now in 0..2000 {
            for character in [&mut a, &mut b] {
                if now % 700 < 40 {
                    character.notice(Tick(now), &me(), &armed(10.0), Sense::Sight);
                }
                if now % 500 > 450 {
                    character.notice(Tick(now), &me(), &screaming(-10.0), Sense::Hearing);
                }
            }
            let order = a.think(Tick(now), &me());
            assert_eq!(order, b.think(Tick(now), &me()), "seed {seed} at {now}");
        }
    }
}

#[test]
fn only_a_weapon_and_a_scream_are_noticed() {
    let world = world();
    let signs = |name| world.signs(&body(3, 0.0, stance(name)));
    let seen = Signs {
        seen: 40.0,
        heard: 0.0,
    };
    let heard = Signs {
        seen: 0.0,
        heard: 15.0,
    };
    assert_eq!(signs("armed"), seen);
    assert_eq!(signs("fleeing"), heard);
    let fired = Signs {
        seen: 40.0,
        heard: 60.0,
    };
    assert_eq!(signs("firing"), fired);
    for name in ["usual", "hurrying", "confronting"] {
        assert_eq!(signs(name), Signs::default(), "{name}");
    }
    let mut character = world.character(0);
    let order = alone(&mut *character, 0);
    let after = show(
        &mut *character,
        0,
        &body(3, 5.0, stance("usual")),
        Sense::Sight,
    );
    assert_eq!(after, order);
}

#[test]
fn a_player_can_only_be_usual_or_armed() {
    let world = world();
    assert_eq!(world.player(), kind("player"));
    for name in STANCES {
        let got = world.player_stance(stance(name));
        let expected = if name == "armed" { "armed" } else { "usual" };
        assert_eq!(got, stance(expected), "{name}");
    }
    assert_eq!(world.player_stance(StanceId(999)), stance("usual"));
}

#[test]
fn each_seed_gives_its_own_car_and_always_the_same_one() {
    let world = world();
    let rides: Vec<_> = (0..100).map(|seed| world.ride(seed).unwrap()).collect();
    for (seed, ride) in (0..).zip(&rides) {
        assert_eq!(world.ride(seed), Some(*ride));
        assert_eq!(ride.kind, kind("car"));
        assert_eq!(ride.length, 4.3);
        assert!((ride.width - 1.8).abs() < f32::EPSILON, "{ride:?}");
        assert!((30.0..=42.0).contains(&ride.top_speed), "{ride:?}");
        assert!((1.5..=2.5).contains(&ride.gains), "{ride:?}");
        assert!((2.5..=3.5).contains(&ride.brakes), "{ride:?}");
    }
    assert!(rides.iter().any(|ride| *ride != rides[0]));
}

#[test]
fn only_one_who_is_armed_can_fire() {
    let world = world();
    for name in STANCES {
        let ability = world.ability(&body(1, 0.0, stance(name)));
        let expected = (name == "armed").then(|| Ability {
            range: 60.0,
            harm: 34,
            cooldown: 5,
            stance: stance("firing"),
        });
        assert_eq!(ability, expected, "{name}");
        let driver = EntityState {
            aboard: Some(EntityId(9)),
            ..body(1, 0.0, stance(name))
        };
        assert_eq!(world.ability(&driver), None, "{name} in a ride");
    }
}

#[test]
fn whoever_is_down_draws_no_attention() {
    let world = world();
    for name in STANCES {
        let down = EntityState {
            health: Health::new(0).unwrap(),
            ..body(1, 0.0, stance(name))
        };
        assert_eq!(world.signs(&down), Signs::default(), "{name}");
    }
}

#[test]
fn a_shot_that_is_seen_or_heard_is_a_threat_like_a_weapon_in_sight() {
    let world = world();
    let fired = body(1, 10.0, stance("firing"));
    for seed in 0..200 {
        let seen = show(&mut *world.character(seed), 0, &armed(10.0), Sense::Sight);
        for sense in [Sense::Sight, Sense::Hearing] {
            let order = show(&mut *world.character(seed), 0, &fired, sense);
            assert_eq!(order, seen, "seed {seed}, {sense:?}");
        }
    }
}

#[test]
fn pain_is_a_threat_like_a_weapon_in_sight_whatever_the_other_holds() {
    let world = world();
    let quiet = body(1, 10.0, stance("usual"));
    for seed in 0..200 {
        let seen = show(&mut *world.character(seed), 0, &armed(10.0), Sense::Sight);
        let hurt = show(&mut *world.character(seed), 0, &quiet, Sense::Pain);
        assert_eq!(hurt, seen, "seed {seed}");
    }
}
