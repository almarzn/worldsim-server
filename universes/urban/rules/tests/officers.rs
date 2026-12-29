#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "clippy only allows it inside a test, and these helpers serve tests"
)]

mod common;

use common::{SECOND, armed, body, is, kind, stance, topic};
use worldsim_core::{
    Character, Description, EntityState, Errand, ErrandId, ErrandKind, Go, LookId, Order, Sense,
    Sight, Tick, Universe, Vec3, Word,
};
use worldsim_urban_rules::{ERRANDS, TOPICS, Urban};

fn player_with(look: LookId) -> Description {
    Description {
        kind: kind("player"),
        look,
    }
}

fn world() -> Urban {
    Urban::new().unwrap().patrolled(100)
}

fn me(x: f32) -> EntityState {
    body(1000, "officer", "usual", x)
}

fn show(officer: &mut dyn Character, now: u64, other: &EntityState) {
    officer.notice(Tick(now), &me(0.0), other, Sense::Sight);
}

fn think(officer: &mut dyn Character, now: u64, x: f32) -> (Order, Vec<Word>) {
    let order = officer.think(Tick(now), &me(x));
    (order, std::iter::from_fn(|| officer.tell()).collect())
}

fn ticks_of(
    officer: &mut dyn Character,
    name: &str,
    (to, every): (u64, u64),
    sees: impl Fn(u64) -> Option<EntityState>,
) -> Vec<u64> {
    let mut at = Vec::new();
    for now in 0..to {
        if now % 4 == 0
            && let Some(other) = sees(now)
        {
            show(officer, now, &other);
        }
        if now % every == 0 {
            let words = think(officer, now, 0.0).1;
            at.extend(words.iter().filter(|word| is(word, name)).map(|_| now));
        }
    }
    at
}

fn goal(order: Order) -> Vec3 {
    match order.go {
        Go::To { goal, near } => {
            assert!((near - 2.0).abs() < f32::EPSILON);
            goal
        }
        Go::Stay | Go::Wander | Go::AwayFrom(_) => panic!("goes nowhere: {order:?}"),
    }
}

fn is_patrol(order: Order) -> bool {
    order.go == Go::Wander
        && order.stance == stance("usual")
        && (order.speed - 1.4).abs() < f32::EPSILON
}

const CENTER: Vec3 = Vec3::new(50.0, 0.0, 0.0);

fn errand(id: u128, look: LookId, until: u64) -> Errand {
    Errand {
        id: ErrandId(id),
        kind: ErrandKind(0),
        sight: Sight {
            kind: kind("player"),
            stance: stance("armed"),
            look,
            place: CENTER,
            heading: 0.0,
            at: Tick(0),
        },
        radius: 20.0,
        until: Tick(until),
    }
}

fn away_from_center(point: Vec3) -> f32 {
    (point.x - CENTER.x).hypot(point.y - CENTER.y)
}

fn ends(officer: &mut dyn Character, (to, every): (u64, u64), x: f32) -> Vec<(u64, Word)> {
    let mut ends = Vec::new();
    for now in (0..to).step_by(usize::try_from(every).unwrap()) {
        let words = think(officer, now, x).1.into_iter();
        ends.extend(
            words
                .filter(|word| matches!(word, Word::Ended { .. }))
                .map(|word| (now, word)),
        );
    }
    ends
}

fn done(id: u128) -> Word {
    Word::Ended {
        errand: ErrandId(id),
        done: true,
    }
}

#[test]
fn the_names_are_those_that_the_others_go_by() {
    let world = world();
    assert_eq!(world.topics(), TOPICS);
    assert_eq!(
        world.topics(),
        [
            "on_patrol",
            "weapon_reported",
            "weapon_seen",
            "suspect_seen",
            "suspect_caught",
            "officer_hurt"
        ]
    );
    assert_eq!(world.errands(), ERRANDS);
    assert_eq!(world.errands(), ["search"]);
}

#[test]
fn a_share_of_the_characters_are_officers() {
    let officers = |percent| {
        let world = Urban::new().unwrap().patrolled(percent);
        (0..2000)
            .filter(|&seed| world.character(seed).kind() == kind("officer"))
            .count()
    };
    assert_eq!(officers(0), 0);
    assert_eq!(officers(100), 2000);
    let some = officers(10);
    assert!((150..250).contains(&some), "{some}");
    let none = Urban::new().unwrap();
    assert!((0..2000).all(|seed| none.character(seed).kind() == kind("pedestrian")));
}

#[test]
fn the_civilians_stay_as_they_were() {
    let (plain, policed) = (Urban::new().unwrap(), Urban::new().unwrap().patrolled(30));
    for seed in 0..200 {
        let mut after = policed.character(seed);
        if after.kind() != kind("pedestrian") {
            continue;
        }
        let mut before = plain.character(seed);
        for now in 0..600 {
            for character in [&mut before, &mut after] {
                if now == 0 {
                    show(&mut **character, now, &armed(1, 10.0));
                }
            }
            assert_eq!(
                think(&mut *before, now, 0.0),
                think(&mut *after, now, 0.0),
                "seed {seed} at {now}"
            );
        }
    }
}

#[test]
fn an_officer_patrols_and_says_so_every_ten_seconds() {
    let world = world();
    let mut officer = world.character(0);
    assert!(is_patrol(think(&mut *officer, 0, 0.0).0));
    for every in [1, 20] {
        let mut officer = world.character(0);
        let said = ticks_of(&mut *officer, "on_patrol", (41 * SECOND, every), |_| None);
        assert_eq!(said, [0, 200, 400, 600, 800], "every {every}");
    }
    let mut officer = world.character(0);
    let news = Word::News {
        topic: topic("on_patrol"),
        sight: None,
    };
    assert_eq!(think(&mut *officer, 7, 0.0).1, [news]);
}

#[test]
fn an_officer_chases_who_holds_a_weapon() {
    let world = world();
    let mut officer = world.character(0);
    let suspect = armed(1, 30.0);
    show(&mut *officer, 0, &suspect);
    let (order, words) = think(&mut *officer, 0, 0.0);
    assert_eq!(goal(order), suspect.position);
    assert_eq!(order.stance, stance("pursuing"));
    assert!(order.wary && (order.speed - 4.0).abs() < f32::EPSILON);
    assert_eq!(officer.seeks(), Some(player_with(world.look(&suspect))));
    let seen = words.iter().find(|word| is(word, "weapon_seen"));
    let Some(Word::News {
        sight: Some(sight), ..
    }) = seen
    else {
        panic!("{words:?}");
    };
    assert_eq!(
        (sight.look, sight.place, sight.at),
        (world.look(&suspect), suspect.position, Tick(0))
    );
}

#[test]
fn only_what_is_seen_and_suspect_is_chased() {
    let world = world();
    let mut officer = world.character(0);
    show(&mut *officer, 0, &body(1, "player", "usual", 10.0));
    show(&mut *officer, 0, &body(2, "officer", "armed", 10.0));
    officer.notice(Tick(0), &me(0.0), &armed(3, 10.0), Sense::Hearing);
    assert!(is_patrol(think(&mut *officer, 0, 0.0).0));
    assert_eq!(officer.seeks(), None);
}

#[test]
fn a_weapon_put_away_changes_nothing_and_the_trail_goes_cold() {
    let world = world();
    let mut officer = world.character(0);
    show(&mut *officer, 0, &armed(1, 30.0));
    think(&mut *officer, 0, 0.0);
    let hidden = body(1, "player", "usual", 40.0);
    show(&mut *officer, 40, &hidden);
    assert_eq!(goal(think(&mut *officer, 40, 0.0).0), hidden.position);
    assert_eq!(think(&mut *officer, 140, 0.0).0.stance, stance("pursuing"));
    assert!(is_patrol(think(&mut *officer, 141, 0.0).0));
    assert_eq!(officer.seeks(), None);
}

#[test]
fn the_radio_tells_of_a_suspect_at_most_every_three_seconds() {
    let world = world();
    let sees = |now: u64| (now < 10 * SECOND).then(|| armed(1, 30.0));
    let mut officer = world.character(0);
    let said = ticks_of(&mut *officer, "weapon_seen", (20 * SECOND, 1), sees);
    assert_eq!(said, [0, 60, 120, 180]);
    let mut officer = world.character(0);
    let said = ticks_of(&mut *officer, "weapon_seen", (20 * SECOND, 20), sees);
    assert_eq!(said, [0, 60, 120, 180]);
}

#[test]
fn the_nearest_of_the_surest_is_chased() {
    let world = world();
    let mut officer = world.character(0);
    let (near, far) = (armed(1, 10.0), armed(2, 30.0));
    assert_ne!(world.look(&near), world.look(&far));
    show(&mut *officer, 0, &far);
    show(&mut *officer, 0, &near);
    assert_eq!(goal(think(&mut *officer, 0, 0.0).0), near.position);
    show(&mut *officer, 20, &far);
    assert_eq!(goal(think(&mut *officer, 20, 0.0).0), far.position);
}

#[test]
fn a_search_walks_from_point_to_point_of_the_disk() {
    let world = world();
    let mut officer = world.character(0);
    assert!(officer.ask(Tick(0), &errand(7, LookId(3), u64::MAX)));
    assert_eq!(officer.seeks(), Some(player_with(LookId(3))));
    let (order, _) = think(&mut *officer, 0, 0.0);
    assert_eq!(order.stance, stance("searching"));
    assert!(order.wary && (order.speed - 3.0).abs() < f32::EPSILON);
    let first = goal(order);
    assert_eq!(goal(think(&mut *officer, 159, 0.0).0), first);
    let second = goal(think(&mut *officer, 160, 0.0).0);
    assert_ne!(second, first);
    let there = EntityState {
        position: second,
        ..me(0.0)
    };
    assert_ne!(goal(officer.think(Tick(161), &there)), second);
    let points: Vec<_> = (2..300)
        .map(|n| goal(think(&mut *officer, n * 160, 0.0).0))
        .collect();
    assert!(points.iter().all(|&p| away_from_center(p) <= 20.001));
    let outer = points
        .iter()
        .filter(|&&p| away_from_center(p) > 14.14)
        .count();
    assert!((120..180).contains(&outer), "{outer}");
}

#[test]
fn a_search_ends_after_twenty_seconds_in_the_disk() {
    let world = world();
    for every in [1, 20] {
        let mut officer = world.character(0);
        officer.ask(Tick(0), &errand(7, LookId(3), 10_000));
        let ends = ends(&mut *officer, (60 * SECOND, every), CENTER.x);
        assert_eq!(ends, [(400, done(7))], "every {every}");
        assert_eq!(officer.seeks(), None);
        assert!(is_patrol(think(&mut *officer, 60 * SECOND, CENTER.x).0));
    }
}

#[test]
fn nothing_more_is_done_or_said_from_the_last_tick_on() {
    let world = world();
    let mut officer = world.character(0);
    officer.ask(Tick(0), &errand(7, LookId(3), 100));
    assert_eq!(
        think(&mut *officer, 99, CENTER.x).0.stance,
        stance("searching")
    );
    assert!(is_patrol(think(&mut *officer, 100, CENTER.x).0));
    assert_eq!(officer.seeks(), None);
    assert_eq!(ends(&mut *officer, (60 * SECOND, 1), CENTER.x), []);
}

#[test]
fn the_suspect_of_an_errand_is_chased_and_the_chase_does_not_count() {
    let world = world();
    let mut officer = world.character(0);
    let suspect = body(1, "player", "usual", 45.0);
    officer.ask(Tick(0), &errand(7, world.look(&suspect), 10_000));
    let mut ended = Vec::new();
    for now in 0..60 * SECOND {
        if (100..=300).contains(&now) {
            show(&mut *officer, now, &suspect);
        }
        let (order, words) = think(&mut *officer, now, CENTER.x);
        let chases = (100..=400).contains(&now);
        let expected = if chases { "pursuing" } else { "searching" };
        if now < 702 {
            assert_eq!(order.stance, stance(expected), "at {now}");
        }
        ended.extend(
            words
                .into_iter()
                .filter(|word| matches!(word, Word::Ended { .. }))
                .map(|word| (now, word)),
        );
    }
    assert_eq!(ended, [(702, done(7))]);
}

#[test]
fn who_wears_the_same_is_taken_for_the_suspect() {
    let world = world();
    let suspect = body(1, "player", "usual", 45.0);
    let double = (2..1000)
        .map(|id| body(id, "player", "usual", 60.0))
        .find(|other| world.look(other) == world.look(&suspect))
        .unwrap();
    let mut officer = world.character(0);
    officer.ask(Tick(0), &errand(7, world.look(&suspect), 10_000));
    show(&mut *officer, 0, &double);
    let (order, _) = think(&mut *officer, 0, 0.0);
    assert_eq!(goal(order), double.position);
    assert_eq!(order.stance, stance("pursuing"));
}

#[test]
fn an_unarmed_suspect_is_dropped_with_its_errand() {
    let world = world();
    let suspect = body(1, "player", "usual", 45.0);
    let mut officer = world.character(0);
    officer.ask(Tick(0), &errand(7, world.look(&suspect), 20));
    show(&mut *officer, 0, &suspect);
    assert_eq!(think(&mut *officer, 19, 0.0).0.stance, stance("pursuing"));
    assert!(is_patrol(think(&mut *officer, 20, 0.0).0));
}

#[test]
fn the_same_errand_twice_is_one_errand() {
    let world = world();
    let (mut once, mut twice) = (world.character(3), world.character(3));
    let asked = errand(7, LookId(3), 10_000);
    assert!(once.ask(Tick(0), &asked));
    for now in 0..60 * SECOND {
        if now % 100 == 0 {
            assert!(twice.ask(Tick(now), &asked));
        }
        assert_eq!(
            think(&mut *once, now, CENTER.x),
            think(&mut *twice, now, CENTER.x),
            "at {now}"
        );
    }
}

#[test]
fn an_errand_replaces_the_one_before_without_a_word() {
    let world = world();
    let mut officer = world.character(0);
    officer.ask(Tick(0), &errand(7, LookId(3), 10_000));
    think(&mut *officer, 0, CENTER.x);
    officer.ask(Tick(0), &errand(8, LookId(4), 10_000));
    assert_eq!(officer.seeks(), Some(player_with(LookId(4))));
    let ends = ends(&mut *officer, (60 * SECOND, 1), CENTER.x);
    assert_eq!(ends.iter().map(|end| end.1).collect::<Vec<_>>(), [done(8)]);
}

#[test]
fn only_a_search_is_taken() {
    let world = world();
    let mut officer = world.character(0);
    let other = Errand {
        kind: ErrandKind(1),
        ..errand(7, LookId(3), 100)
    };
    assert!(!officer.ask(Tick(0), &other));
    assert!(is_patrol(think(&mut *officer, 0, 0.0).0));
    let mut civilian = Urban::new().unwrap().character(0);
    assert!(!civilian.ask(Tick(0), &errand(7, LookId(3), 100)));
}

#[test]
fn the_same_seed_gives_the_same_run() {
    let (first, second) = (world(), world());
    for seed in 0..10 {
        let (mut a, mut b) = (first.character(seed), second.character(seed));
        for now in 0..2000 {
            for officer in [&mut a, &mut b] {
                if now == 100 || now == 900 {
                    officer.ask(Tick(now), &errand(u128::from(now), LookId(3), now + 700));
                }
                if now % 600 < 40 {
                    show(&mut **officer, now, &armed(1, 30.0));
                }
            }
            assert_eq!(
                think(&mut *a, now, CENTER.x),
                think(&mut *b, now, CENTER.x),
                "seed {seed} at {now}"
            );
        }
    }
}

fn catches(x: f32, sees: impl Fn(u64) -> Option<EntityState>) -> Vec<u64> {
    let mut officer = world().character(3);
    let mut at = Vec::new();
    for now in 0..30 * SECOND {
        if now % 4 == 0
            && let Some(other) = sees(now)
        {
            officer.notice(Tick(now), &me(other.position.x - x), &other, Sense::Sight);
        }
        let words = think(&mut *officer, now, 10.0 - x).1;
        at.extend(
            words
                .iter()
                .filter(|word| is(word, "suspect_caught"))
                .map(|_| now),
        );
    }
    at
}

#[test]
fn a_suspect_held_without_a_weapon_is_caught_once() {
    let unarmed = body(1, "player", "usual", 10.0);
    let put_away_at = |tick| move |now| Some(if now < tick { armed(1, 10.0) } else { unarmed });
    assert_eq!(catches(2.0, put_away_at(40)), [40 + 5 * SECOND]);
    assert_eq!(catches(2.0, |_| Some(armed(1, 10.0))), [0; 0], "armed");
    assert_eq!(catches(5.0, put_away_at(40)), [0; 0], "too far");
    let slips = |now: u64| (now % 80 < 40).then(|| if now == 0 { armed(1, 10.0) } else { unarmed });
    assert_eq!(catches(2.0, slips), [0; 0], "out of sight in between");
    let again = |now| {
        let holds = now == 0 || (200..240).contains(&now);
        Some(if holds { armed(1, 10.0) } else { unarmed })
    };
    assert_eq!(catches(2.0, again), [4 + 5 * SECOND, 240 + 5 * SECOND]);
}

#[test]
fn the_errand_about_a_caught_suspect_is_done() {
    let world = world();
    let suspect = body(1, "player", "usual", 10.0);
    let mut officer = world.character(3);
    assert!(officer.ask(Tick(0), &errand(7, world.look(&suspect), 1000)));
    let mut all = Vec::new();
    for now in 0..10 * SECOND {
        if now % 4 == 0 {
            officer.notice(Tick(now), &me(8.0), &suspect, Sense::Sight);
        }
        let (order, words) = think(&mut *officer, now, 8.0);
        all.extend(words);
        assert_eq!(is_patrol(order), now >= 5 * SECOND, "at {now}");
    }
    assert!(all.contains(&done(7)));
}

#[test]
fn a_passer_by_in_the_same_clothes_is_not_the_suspect() {
    let world = world();
    let look = world.look(&armed(1, 10.0));
    let passer = (2..1000)
        .map(|id| body(id, "pedestrian", "usual", 10.0))
        .find(|passer| world.look(passer) == look)
        .unwrap();
    let mut officer = world.character(3);
    assert!(officer.ask(Tick(0), &errand(7, look, 1000)));
    show(&mut *officer, 0, &passer);
    assert_eq!(think(&mut *officer, 0, 0.0).0.stance, stance("searching"));
}

#[test]
fn an_officer_goes_after_who_fires_or_hits_it() {
    let world = world();
    for (sense, chased) in [
        (Sense::Sight, true),
        (Sense::Pain, true),
        (Sense::Hearing, false),
    ] {
        let mut officer = world.character(0);
        officer.notice(Tick(0), &me(0.0), &body(1, "player", "firing", 30.0), sense);
        let (order, words) = think(&mut *officer, 0, 0.0);
        assert_eq!(order.stance == stance("pursuing"), chased, "{sense:?}");
        assert_eq!(words.iter().any(|word| is(word, "weapon_seen")), chased);
    }
}

#[test]
fn who_hurts_an_officer_without_a_weapon_is_told_of_at_once_and_once() {
    let world = world();
    let mut officer = world.character(0);
    let mut told = Vec::new();
    for tick in 0..=10 * SECOND {
        let armed = tick < SECOND;
        let stance = if armed { "armed" } else { "usual" };
        let suspect = body(1, "player", stance, 20.0);
        show(&mut *officer, tick, &suspect);
        if tick == 2 * SECOND {
            officer.notice(Tick(tick), &me(0.0), &suspect, Sense::Pain);
        }
        let (_, words) = think(&mut *officer, tick, 0.0);
        told.extend(words.iter().filter_map(|word| match word {
            Word::News {
                topic,
                sight: Some(sight),
            } => Some((world.topics()[usize::from(topic.0)], tick, sight.at.0)),
            Word::News { .. } | Word::Ended { .. } => None,
        }));
    }
    let now = |name, tick| (name, tick, tick);
    assert_eq!(
        told,
        [
            now("weapon_seen", 0),
            now("officer_hurt", 2 * SECOND),
            now("suspect_seen", 5 * SECOND),
            now("suspect_seen", 8 * SECOND),
        ]
    );
}

#[test]
fn who_fires_is_never_caught_with_a_weapon_in_hand() {
    let world = world();
    let mut officer = world.character(0);
    let sees = |_| Some(body(1, "player", "firing", 1.0));
    let caught = ticks_of(&mut *officer, "suspect_caught", (20 * SECOND, 1), sees);
    assert_eq!(caught, []);
}

#[test]
fn time_on_the_way_to_another_server_counts_for_nothing() {
    let world = world();
    let suspect = body(1, "player", "usual", 1.0);
    let mut searches = world.character(0);
    searches.ask(Tick(0), &errand(7, LookId::default(), 10_000));
    let mut holds = world.character(0);
    show(&mut *holds, 0, &body(1, "player", "armed", 1.0));
    let away = 4 * SECOND;
    let (mut done, mut caught) = (Vec::new(), Vec::new());
    for lived in 0..40 * SECOND {
        let gone = lived >= 2 * SECOND;
        let now = if gone { lived + away } else { lived };
        if lived == 2 * SECOND {
            searches = world.resume(0, &searches.save(Tick(lived)));
            holds = world.resume(0, &holds.save(Tick(lived)));
        }
        if lived > 0 {
            show(&mut *holds, now, &suspect);
        }
        let ended = |word: &Word| matches!(word, Word::Ended { .. });
        done.extend(
            think(&mut *searches, now, CENTER.x)
                .1
                .iter()
                .any(ended)
                .then_some(lived),
        );
        let is_caught = |word: &Word| is(word, "suspect_caught");
        caught.extend(
            think(&mut *holds, now, 0.0)
                .1
                .iter()
                .any(is_caught)
                .then_some(lived),
        );
    }
    // It has searched for 2 s, and begins to hold a suspect again.
    assert_eq!(done, [20 * SECOND + 1]);
    assert_eq!(caught.first(), Some(&(7 * SECOND)));
}
