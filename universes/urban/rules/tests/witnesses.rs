#![expect(
    clippy::unwrap_used,
    reason = "clippy only allows it inside a test, and these helpers serve tests"
)]

mod common;

use common::{SECOND, armed, body, is, kind, stance, topic};
use worldsim_core::{
    Character, EntityState, Go, LookId, Order, Sense, Sight, Tick, Universe, Vec3, Word,
};
use worldsim_urban_rules::{OUTFITS, Urban};

fn world() -> Urban {
    Urban::new().unwrap()
}

fn me() -> EntityState {
    body(1000, "pedestrian", "usual", 0.0)
}

fn live(
    character: &mut dyn Character,
    (from, to): (u64, u64),
    sees: impl Fn(u64) -> Vec<(EntityState, Sense)>,
) -> (Vec<Order>, Vec<(u64, Word)>) {
    let (mut orders, mut words) = (Vec::new(), Vec::new());
    for now in from..to {
        for (other, sense) in sees(now) {
            character.notice(Tick(now), &me(), &other, sense);
        }
        orders.push(character.think(Tick(now), &me()));
        words.extend(std::iter::from_fn(|| character.tell()).map(|word| (now, word)));
    }
    (orders, words)
}

fn once(at: u64, other: EntityState) -> impl Fn(u64) -> Vec<(EntityState, Sense)> {
    move |now| {
        (now == at)
            .then_some((other, Sense::Sight))
            .into_iter()
            .collect()
    }
}

fn calling(orders: &[Order]) -> Vec<usize> {
    let called = orders
        .iter()
        .enumerate()
        .filter(|(_, order)| order.stance == stance("calling"));
    called.map(|(tick, _)| tick).collect()
}

fn caller(world: &Urban, answer: &str) -> u64 {
    (0..1000)
        .find(|&seed| {
            let mut character = world.character(seed);
            let (orders, words) = live(&mut *character, (0, 30 * SECOND), once(0, armed(1, 10.0)));
            orders[0].stance == stance(answer) && !words.is_empty()
        })
        .unwrap()
}

#[test]
fn a_call_comes_once_after_two_quiet_seconds_and_takes_three() {
    let world = world();
    let mut character = world.character(caller(&world, "fleeing"));
    let (orders, words) = live(&mut *character, (0, 30 * SECOND), once(0, armed(1, 10.0)));
    assert_eq!(calling(&orders), (40..=100).collect::<Vec<_>>());
    let call = orders[40];
    assert_eq!((call.go, call.wary), (Go::Stay, true));
    assert_eq!(orders[39].stance, stance("fleeing"));
    assert_eq!(orders[101].stance, stance("fleeing"));
    assert_eq!(words.len(), 1, "{words:?}");
    assert_eq!(words[0].0, 100);
    assert!(is(&words[0].1, "weapon_reported"));
}

#[test]
fn a_report_says_how_the_suspect_was_last_seen() {
    let world = world();
    let mut character = world.character(caller(&world, "fleeing"));
    let (first, last) = (armed(1, 10.0), armed(1, 25.0));
    let (_, words) = live(&mut *character, (0, 10 * SECOND), |now| match now {
        0 => vec![(first, Sense::Sight)],
        5 => vec![(last, Sense::Sight)],
        _ => Vec::new(),
    });
    let look = world.look(&last);
    assert!((1..OUTFITS.len()).contains(&usize::from(look.0)));
    let sight = Sight {
        kind: kind("player"),
        stance: stance("armed"),
        look,
        place: Vec3::new(25.0, 0.0, 0.0),
        heading: 0.5,
        at: Tick(5),
    };
    let news = Word::News {
        topic: topic("weapon_reported"),
        sight: Some(sight),
    };
    assert_eq!(words, [(105, news)]);
}

#[test]
fn a_second_sighting_cuts_the_call() {
    let world = world();
    let mut character = world.character(caller(&world, "fleeing"));
    let (orders, words) = live(&mut *character, (0, 20 * SECOND), |now| match now {
        0 | 70 => vec![(armed(1, 10.0), Sense::Sight)],
        _ => Vec::new(),
    });
    let expected: Vec<usize> = (40..70).chain(110..=170).collect();
    assert_eq!(calling(&orders), expected);
    assert_eq!(orders[70].stance, stance("fleeing"));
    assert_eq!(words.iter().map(|w| w.0).collect::<Vec<_>>(), [170]);
}

#[test]
fn nobody_calls_while_others_scream_around() {
    let world = world();
    let mut character = world.character(caller(&world, "fleeing"));
    let scream = body(2, "pedestrian", "fleeing", 12.0);
    let quiet_at = 6 * SECOND;
    let (orders, words) = live(&mut *character, (0, 20 * SECOND), |now| {
        let weapon = (now == 0).then_some((armed(1, 10.0), Sense::Sight));
        let screams = now < quiet_at || now == 14 * SECOND;
        let heard = screams.then_some((scream, Sense::Hearing));
        weapon.into_iter().chain(heard).collect()
    });
    let called = calling(&orders);
    assert!(called[0] as u64 > quiet_at, "{called:?}");
    assert!(words.len() <= 1, "{words:?}");
    assert!(called.iter().all(|&tick| orders[tick].go == Go::Stay));
}

#[test]
fn nobody_calls_about_what_it_only_heard() {
    let world = world();
    for seed in 0..100 {
        let mut character = world.character(seed);
        let (orders, words) = live(&mut *character, (0, 30 * SECOND), |now| {
            let scream = body(2, "pedestrian", "fleeing", 10.0);
            let heard = (armed(1, 10.0), Sense::Hearing);
            (now < SECOND)
                .then_some([(scream, Sense::Hearing), heard])
                .into_iter()
                .flatten()
                .collect()
        });
        assert_eq!(calling(&orders), [0; 0], "seed {seed}");
        assert_eq!(words, [], "seed {seed}");
    }
}

#[test]
fn a_subject_is_reported_again_only_for_a_new_offence() {
    let world = world();
    let mut character = world.character(caller(&world, "fleeing"));
    let (_, words) = live(&mut *character, (0, 120 * SECOND), |now| {
        [0, 200, 2000]
            .contains(&now)
            .then(|| (armed(1, 10.0), Sense::Sight))
            .into_iter()
            .collect()
    });
    assert_eq!(words.iter().map(|w| w.0).collect::<Vec<_>>(), [100, 2100]);
}

#[test]
fn one_call_tells_of_every_suspect() {
    let world = world();
    let mut character = world.character(caller(&world, "fleeing"));
    let (orders, words) = live(&mut *character, (0, 30 * SECOND), |now| {
        let both = [
            (armed(1, 10.0), Sense::Sight),
            (armed(2, 12.0), Sense::Sight),
        ];
        (now == 0).then_some(both).into_iter().flatten().collect()
    });
    assert_eq!(calling(&orders).len(), 61);
    assert_eq!(words.iter().map(|w| w.0).collect::<Vec<_>>(), [100, 100]);
}

#[test]
fn the_brave_call_only_once_they_stand_down() {
    let world = world();
    let mut character = world.character(caller(&world, "confronting"));
    let (orders, words) = live(&mut *character, (0, 60 * SECOND), once(0, armed(1, 10.0)));
    let stands_down = orders
        .iter()
        .position(|order| order.stance != stance("confronting"))
        .unwrap();
    assert!(stands_down > 80, "{stands_down}");
    assert!(calling(&orders)[0] >= stands_down);
    assert_eq!(words.len(), 1);
}

#[test]
fn about_four_in_ten_call() {
    let world = world();
    let callers = (0..1000)
        .filter(|&seed| {
            let mut character = world.character(seed);
            let (_, words) = live(&mut *character, (0, 30 * SECOND), once(0, armed(1, 8.0)));
            !words.is_empty()
        })
        .count();
    assert!((350..450).contains(&callers), "{callers}");
}

#[test]
fn an_outfit_stays_and_only_people_wear_one() {
    let world = world();
    let mut worn = [0; OUTFITS.len()];
    for id in 0..1200 {
        let player = body(id, "player", "usual", 0.0);
        let look = world.look(&player);
        assert_eq!(look, Urban::new().unwrap().look(&armed(id, 9.0)));
        assert_eq!(look, world.look(&body(id, "pedestrian", "fleeing", 3.0)));
        assert_eq!(world.look(&body(id, "officer", "usual", 0.0)), LookId(0));
        worn[usize::from(look.0)] += 1;
    }
    assert_eq!(worn[0], 0);
    assert!(
        worn[1..].iter().all(|&n| (60..140).contains(&n)),
        "{worn:?}"
    );
}

#[test]
fn a_shot_is_a_weapon_and_one_that_is_only_heard_cannot_be_described() {
    let world = world();
    let seed = caller(&world, "fleeing");
    let shot = body(1, "player", "firing", 10.0);
    let lived = |senses: &'static [(u64, Sense)]| {
        let mut character = world.character(seed);
        live(&mut *character, (0, 30 * SECOND), |now| {
            let felt = senses.iter().filter(|(at, _)| *at == now);
            felt.map(|&(_, sense)| (shot, sense)).collect()
        })
    };
    let (_, words) = lived(&[(0, Sense::Sight)]);
    assert_eq!(words.len(), 1);
    assert!(is(&words[0].1, "weapon_reported"));
    for unseen in [&[(0, Sense::Hearing)], &[(0, Sense::Pain)]] {
        let (orders, words) = lived(unseen);
        assert_eq!(orders[0].stance, stance("fleeing"));
        assert_eq!(words, []);
    }
    let (orders, _) = lived(&[(0, Sense::Sight), (60, Sense::Hearing)]);
    let expected: Vec<usize> = (40..60).chain(100..=160).collect();
    assert_eq!(calling(&orders), expected);
}
