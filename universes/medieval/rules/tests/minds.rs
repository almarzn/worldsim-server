//! The village, seen as the zone server sees it: through `Universe` and `Character` only.

#![expect(
    clippy::unwrap_used,
    reason = "clippy only allows it inside a test, and these helpers serve tests"
)]

use worldsim_core::{
    Ability, Character, EntityId, EntityState, Go, Health, KindId, Lean, Sense, Signs, StanceId,
    TICKS_PER_SECOND, Tick, Universe, Vec3,
};
use worldsim_medieval_rules::{KINDS, Medieval, STANCES};

fn world() -> Box<dyn Universe> {
    Box::new(Medieval::new().unwrap())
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
        kind: kind("villager"),
        stance,
        health: Health::FULL,
        position: Vec3::new(x, 0.0, 0.0),
        velocity: Vec3::default(),
        heading: 0.0,
        lean: Lean::default(),
        aboard: None,
    }
}

/// The first of this kind.
fn one(world: &dyn Universe, name: &str) -> Box<dyn Character> {
    (0..1000)
        .map(|seed| world.character(seed))
        .find(|character| character.kind() == kind(name))
        .unwrap()
}

#[test]
fn a_villager_flees_a_blade_and_a_guard_confronts_it() {
    let world = world();
    let me = body(0, 0.0, stance("usual"));
    let blade = body(1, 10.0, stance("blade_drawn"));
    let place = Vec3::new(10.0, 0.0, 0.0);
    let mut guards = 0;
    for seed in 0..1000 {
        let mut character = world.character(seed);
        assert_eq!(character.think(Tick(0), &me).go, Go::Wander);
        character.notice(Tick(1), &me, &blade, Sense::Sight);
        let order = character.think(Tick(1), &me);
        if character.kind() == kind("guard") {
            guards += 1;
            let goal = Go::To {
                goal: place,
                near: 15.0,
            };
            assert_eq!(order.go, goal, "seed {seed}");
            assert_eq!(order.stance, stance("confronting"));
        } else {
            assert_eq!(order.go, Go::AwayFrom(place.into()), "seed {seed}");
            assert_eq!(order.stance, stance("fleeing"));
        }
    }
    assert!((50..200).contains(&guards), "{guards}");
}

#[test]
fn a_badly_hurt_guard_flees() {
    let world = world();
    let mut guard = one(&*world, "guard");
    let me = EntityState {
        health: Health::new(5).unwrap(),
        ..body(0, 0.0, stance("usual"))
    };
    let blade = body(1, 10.0, stance("blade_drawn"));
    guard.notice(Tick(0), &me, &blade, Sense::Sight);
    assert_eq!(guard.think(Tick(0), &me).stance, stance("fleeing"));
}

#[test]
fn calm_returns_after_the_last_sighting() {
    let world = world();
    let me = body(0, 0.0, stance("usual"));
    let mut character = one(&*world, "villager");
    character.notice(
        Tick(0),
        &me,
        &body(1, 10.0, stance("blade_drawn")),
        Sense::Sight,
    );
    let mut order = |now| character.think(Tick(now), &me);
    assert_eq!(order(0).stance, stance("fleeing"));
    assert_eq!(order(7 * TICKS_PER_SECOND).stance, stance("fleeing"));
    assert_eq!(order(9 * TICKS_PER_SECOND).stance, stance("usual"));
}

#[test]
fn only_a_drawn_blade_is_noticed() {
    let world = world();
    let signs = |name| world.signs(&body(1, 0.0, stance(name)));
    let seen = Signs {
        seen: 30.0,
        heard: 0.0,
    };
    assert_eq!(signs("blade_drawn"), seen);
    assert_eq!(signs("striking"), seen);
    for name in ["usual", "fleeing", "confronting"] {
        assert_eq!(signs(name), Signs::default(), "{name}");
    }
}

#[test]
fn a_player_can_only_be_usual_or_have_a_blade_drawn() {
    let world = world();
    assert_eq!(world.player(), kind("player"));
    for name in STANCES {
        let expected = if name == "blade_drawn" { name } else { "usual" };
        assert_eq!(
            world.player_stance(stance(name)),
            stance(expected),
            "{name}"
        );
    }
}

#[test]
fn the_same_seed_gives_the_same_orders() {
    let (first, second) = (world(), world());
    let me = body(0, 0.0, stance("usual"));
    let blade = body(1, 10.0, stance("blade_drawn"));
    for seed in 0..50 {
        let (mut a, mut b) = (first.character(seed), second.character(seed));
        assert_eq!(a.kind(), b.kind(), "seed {seed}");
        for now in 0..2000 {
            if now % 700 < 40 {
                a.notice(Tick(now), &me, &blade, Sense::Sight);
                b.notice(Tick(now), &me, &blade, Sense::Sight);
            }
            let order = a.think(Tick(now), &me);
            assert_eq!(order, b.think(Tick(now), &me), "seed {seed} at {now}");
        }
    }
}

#[test]
fn each_seed_gives_its_own_cart_and_always_the_same_one() {
    let world = world();
    let rides: Vec<_> = (0..100).map(|seed| world.ride(seed).unwrap()).collect();
    for (seed, ride) in (0..).zip(&rides) {
        assert_eq!(world.ride(seed), Some(*ride));
        assert_eq!(ride.kind, kind("cart"));
        assert!(ride.top_speed <= 3.0, "{ride:?}");
    }
    assert!(rides.iter().any(|ride| *ride != rides[0]));
}

#[test]
fn only_a_drawn_blade_can_strike() {
    let world = world();
    for name in STANCES {
        let ability = world.ability(&body(1, 0.0, stance(name)));
        let expected = (name == "blade_drawn").then(|| Ability {
            range: 2.0,
            harm: 40,
            cooldown: 12,
            stance: stance("striking"),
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
fn a_blow_that_is_seen_or_felt_is_fled_like_a_drawn_blade() {
    let world = world();
    let me = body(0, 0.0, stance("usual"));
    let cases = [
        ("striking", Sense::Sight),
        ("usual", Sense::Pain),
        ("striking", Sense::Pain),
    ];
    for (name, sense) in cases {
        let mut character = one(&*world, "villager");
        character.notice(Tick(0), &me, &body(1, 10.0, stance(name)), sense);
        let order = character.think(Tick(0), &me);
        assert_eq!(order.stance, stance("fleeing"), "{name}, {sense:?}");
        let place = Vec3::new(10.0, 0.0, 0.0);
        assert_eq!(order.go, Go::AwayFrom(place.into()), "{name}, {sense:?}");
    }
}
