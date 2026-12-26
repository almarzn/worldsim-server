use std::time::Duration;

use worldsim_urban_police::{CaseNumber, Level, Police};
use worldsim_world_messages::{CharacterId, Ending, Filter, WorldMessage};

use crate::town::{Town, at, errand};

fn patrolled(count: u64) -> Town {
    let mut town = Town::new();
    for officer in 1..=count {
        town.patrol(
            officer,
            at(10.0 * f32::from(u16::try_from(officer).unwrap()), 0.0),
        );
    }
    town.wait(1);
    town
}

fn levels(town: &Town) -> Vec<Level> {
    town.cases().iter().map(|case| case.level).collect()
}

#[test]
fn it_listens_to_its_topics_intentions_and_outcomes() {
    let subjects: Vec<String> = Police::filters().iter().map(Filter::subject).collect();
    assert_eq!(
        subjects,
        [
            "world.on_patrol.*",
            "world.weapon_reported.*",
            "world.weapon_seen.*",
            "world.suspect_seen.*",
            "world.suspect_caught.*",
            "world.officer_hurt.*",
            "world.case_confirmed.*",
            "world.case_hunted.*",
            "world.intent.*",
            "world.outcome.*",
        ]
    );
}

#[test]
fn reports_that_fit_make_one_case_and_others_do_not() {
    let mut town = Town::new();
    town.call(1, at(0.0, 0.0));
    town.wait(1);
    town.call(1, at(20.0, 0.0));
    town.wait(1);
    assert_eq!(town.cases().len(), 1);
    assert_eq!(town.cases()[0].reports, 2);
    assert_eq!(town.cases()[0].sighting.position, at(20.0, 0.0));

    town.call(1, at(500.0, 0.0));
    town.call(2, at(20.0, 0.0));
    town.wait(1);
    assert_eq!(town.cases().len(), 3);

    town.wait(8);
    town.call(1, at(125.0, 0.0));
    town.wait(1);
    assert_eq!(town.cases().len(), 3);
    town.wait(9);
    town.call(1, at(300.0, 0.0));
    town.wait(1);
    assert_eq!(town.cases().len(), 4);
}

#[test]
fn the_nearest_case_takes_a_sighting() {
    let mut town = Town::new();
    town.call(1, at(0.0, 0.0));
    town.call(1, at(50.0, 0.0));
    town.wait(5);
    town.call(1, at(40.0, 0.0));
    town.wait(1);
    let held: Vec<(usize, f32)> = town
        .cases()
        .iter()
        .map(|case| (case.reports, case.sighting.position.x()))
        .collect();
    assert_eq!(held, [(1, 0.0), (2, 40.0)]);
}

#[test]
fn late_and_repeated_events_change_nothing_and_the_future_is_ignored() {
    let mut town = Town::new();
    let older = town.sighting(1, at(0.0, 0.0));
    town.wait(2);
    let event = town.call(1, at(10.0, 0.0));
    town.wait(1);
    let number = town.cases()[0].number;

    town.network.inject(
        &WorldMessage::Event(event.clone()).subject(),
        &WorldMessage::Event(event).encode(),
    );
    town.wait(1);
    assert_eq!(town.cases()[0].reports, 1);

    town.event("weapon_reported", 1000, at(0.0, 0.0), Some(older));
    town.wait(1);
    let case = &town.cases()[0];
    assert_eq!(case.reports, 2);
    assert_eq!(case.sighting.position, at(10.0, 0.0));
    assert_eq!(case.opened, older.seen_at);
    assert_ne!(case.number, number);

    let mut future = town.sighting(9, at(0.0, 0.0));
    future.seen_at = town.now.after(Duration::from_secs(7));
    town.event("weapon_reported", 1000, at(0.0, 0.0), Some(future));
    town.wait(1);
    assert_eq!(town.cases().len(), 1);
    assert_eq!(town.police.unreadable(), 0);
}

#[test]
fn what_does_not_decode_is_counted_and_ignored() {
    let mut town = Town::new();
    let mut event = town.call(1, at(0.0, 0.0));
    event.id.0 += 100;
    event.body = vec![0xff; 5];
    town.network.inject(
        &WorldMessage::Event(event.clone()).subject(),
        &WorldMessage::Event(event).encode(),
    );
    town.wait(1);
    assert_eq!(town.police.unreadable(), 1);
    assert_eq!(town.cases()[0].reports, 1);
}

#[test]
fn an_officer_confirms_and_a_level_never_goes_down() {
    let mut town = Town::new();
    town.call(1, at(0.0, 0.0));
    town.wait(1);
    assert_eq!(levels(&town), [Level::Reported]);
    town.seen(1, 1, at(0.0, 0.0));
    town.wait(1);
    assert_eq!(levels(&town), [Level::Confirmed]);
    town.call(1, at(0.0, 0.0));
    town.wait(1);
    assert_eq!(levels(&town), [Level::Confirmed]);
}

#[test]
fn sightings_that_go_on_for_a_minute_start_a_manhunt() {
    let mut town = Town::new();
    for _ in 0..20 {
        town.seen(1, 1, at(0.0, 0.0));
        town.wait(3);
    }
    assert_eq!(levels(&town), [Level::Confirmed]);
    town.seen(1, 1, at(0.0, 0.0));
    town.wait(1);
    assert_eq!(levels(&town), [Level::Manhunt]);
}

#[test]
fn a_suspect_lost_and_found_twice_is_hunted() {
    let mut town = Town::new();
    town.seen(1, 1, at(0.0, 0.0));
    town.wait(10);
    town.seen(1, 1, at(0.0, 0.0));
    town.wait(9);
    town.seen(1, 1, at(0.0, 0.0));
    town.wait(1);
    assert_eq!(levels(&town), [Level::Confirmed]);
    town.wait(9);
    town.seen(1, 1, at(0.0, 0.0));
    town.wait(1);
    assert_eq!(levels(&town), [Level::Manhunt]);
}

#[test]
fn a_long_case_is_as_bad_after_restarts() {
    for (seen_for, level) in [(1, Level::Confirmed), (21, Level::Manhunt)] {
        let mut town = Town::new();
        for _ in 0..seen_for {
            town.weapon(1, 1, at(0.0, 0.0));
            town.wait(3);
        }
        for _ in 0..3 {
            for _ in 0..25 {
                town.call(1, at(0.0, 0.0));
                town.wait(30);
            }
            town.wait(25);
            town.restart();
            town.wait(3);
            assert_eq!(levels(&town), [level]);
        }
        town.patrol(1, at(0.0, 0.0));
        town.wait(1);
        assert_eq!(town.cases()[0].officers, [CharacterId(1)]);
    }
}

#[test]
fn a_restart_does_not_forget_that_a_suspect_was_lost() {
    for quiet in (0..=14).map(|half_minutes| 30 * half_minutes) {
        let play = |restarts: bool| {
            let mut town = Town::new();
            let on = |town: &mut Town, seconds: u64| {
                for _ in 0..seconds / 30 {
                    town.call(1, at(0.0, 0.0));
                    town.wait(30);
                }
            };
            town.seen(1, 1, at(0.0, 0.0));
            town.wait(1);
            on(&mut town, 60 + quiet);
            town.seen(1, 1, at(0.0, 0.0));
            town.wait(1);
            on(&mut town, 180);
            if restarts {
                town.restart();
            }
            town.wait(3);
            town.seen(1, 1, at(0.0, 0.0));
            town.wait(1);
            levels(&town)
        };
        assert_eq!(play(true), play(false), "{quiet} s");
    }
}

#[test]
fn a_caught_suspect_closes_the_case_whatever_others_still_say() {
    let mut town = patrolled(6);
    town.call(1, at(0.0, 0.0));
    let before = town.sighting(1, at(0.0, 0.0));
    town.wait(2);
    assert_eq!(levels(&town), [Level::Reported]);
    town.caught(1, 1, at(2.0, 0.0));
    town.wait(1);
    assert_eq!(town.cases(), []);
    let sent = town.said().count();
    town.event("weapon_reported", 1000, at(3.0, 0.0), Some(before));
    for _ in 0..60 {
        town.seen(2, 1, at(3.0, 0.0));
        town.wait(3);
        assert_eq!(town.cases(), []);
    }
    assert_eq!(town.said().count(), sent);
    town.call(2, at(3.0, 0.0));
    town.wait(1);
    assert_eq!(town.cases().len(), 1);
}

#[test]
fn a_new_offence_right_after_a_catch_opens_a_case() {
    for officer_saw in [false, true] {
        let mut town = patrolled(6);
        town.weapon(1, 1, at(0.0, 0.0));
        town.wait(2);
        town.caught(1, 1, at(2.0, 0.0));
        town.wait(1);
        assert_eq!(town.cases(), []);
        if officer_saw {
            town.weapon(2, 1, at(2.0, 0.0));
        } else {
            town.call(1, at(2.0, 0.0));
        }
        town.wait(1);
        assert_eq!(town.cases().len(), 1);
        town.seen(3, 1, at(2.0, 0.0));
        town.wait(1);
        assert_eq!(town.cases()[0].reports, 2);
        town.caught(3, 1, at(2.0, 0.0));
        town.wait(1);
        assert_eq!(town.cases(), []);
        town.restart();
        town.wait(3);
        assert_eq!(town.cases(), []);
    }
}

#[test]
fn a_case_closes_without_a_new_sighting_and_nothing_is_sent_for_it() {
    for (officer_saw, lasts) in [(false, 45), (true, 60)] {
        let mut town = patrolled(2);
        if officer_saw {
            town.seen(1, 1, at(0.0, 0.0));
        } else {
            town.call(1, at(0.0, 0.0));
        }
        town.wait(lasts - 1);
        assert_eq!(town.cases().len(), 1, "{lasts}");
        town.wait(2);
        assert_eq!(town.cases(), [], "{lasts}");
        let sent = town.said().count();
        assert!(sent > 0);
        town.wait(60);
        assert_eq!(town.said().count(), sent);
    }
}

#[test]
fn an_errand_names_its_case_and_an_area_that_grows() {
    let mut town = patrolled(1);
    town.call(1, at(0.0, 0.0));
    town.wait(1);
    let first = town.sent_to(1)[0].clone();
    let case = town.cases()[0].clone();
    assert_eq!(first.module.as_str(), "police");
    assert_eq!(first.intention_type.name.as_str(), "search");
    assert_eq!(first.intention_type.lifetime.get(), Duration::from_secs(45));
    assert_eq!(first.about.as_str(), case.number.to_string());
    assert_eq!(errand(&first).sighting, case.sighting);
    assert!((errand(&first).radius - 20.0).abs() < 1.0);

    town.wait(23);
    assert_eq!(town.sent_to(1).len(), 1);
    town.wait(3);
    let sent = town.sent_to(1);
    assert_eq!(sent.len(), 2);
    assert_ne!(sent[0].id, sent[1].id);
    assert!((errand(sent[1]).radius - 95.0).abs() < 2.0);
}

#[test]
fn the_nearest_officers_go_and_their_number_grows_with_the_level() {
    let mut town = patrolled(10);
    town.call(1, at(0.0, 0.0));
    town.wait(1);
    assert_eq!(town.sent_officers(), [1, 2]);
    town.seen(1, 1, at(0.0, 0.0));
    town.wait(1);
    assert_eq!(town.sent_officers(), [1, 2, 3, 4]);
    for _ in 0..21 {
        town.seen(1, 1, at(0.0, 0.0));
        town.wait(3);
    }
    assert_eq!(town.sent_officers(), [1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(town.cases()[0].officers.len(), 8);
}

#[test]
fn officers_at_the_same_distance_go_by_id() {
    let mut town = Town::new();
    for officer in [5, 3, 4] {
        town.patrol(officer, at(10.0, 0.0));
    }
    town.wait(1);
    town.call(1, at(0.0, 0.0));
    town.wait(1);
    assert_eq!(town.sent_officers(), [3, 4]);
}

#[test]
fn the_worse_case_comes_first_and_takes_nobody_from_another() {
    let mut town = patrolled(3);
    town.call(1, at(0.0, 0.0));
    town.wait(1);
    assert_eq!(town.sent_officers(), [1, 2]);
    town.seen(3, 2, at(10.0, 0.0));
    town.wait(2);
    let crews: Vec<usize> = town
        .cases()
        .iter()
        .map(|case| case.officers.len())
        .collect();
    assert_eq!(crews, [2, 1]);

    let mut town = patrolled(0);
    town.call(1, at(0.0, 0.0));
    town.seen(9, 2, at(100.0, 0.0));
    town.wait(1);
    town.silence(9);
    for officer in 1..=3 {
        town.patrol(officer, at(0.0, 0.0));
    }
    town.wait(31);
    let crews: Vec<(Level, usize)> = town
        .cases()
        .iter()
        .map(|case| (case.level, case.officers.len()))
        .collect();
    assert!(crews.contains(&(Level::Confirmed, 3)), "{crews:?}");
}

#[test]
fn a_replaced_errand_that_fails_frees_nobody_and_sends_nothing() {
    let mut town = patrolled(2);
    town.call(1, at(0.0, 0.0));
    town.wait(6);
    town.call(1, at(14.0, 0.0));
    town.wait(1);
    assert_eq!(town.sent_to(1).len(), 1, "not far enough to matter");
    town.call(1, at(40.0, 0.0));
    town.wait(1);
    let old = town.sent_to(1)[0].clone();
    assert_eq!(town.sent_to(1).len(), 2);

    town.end(&old, Ending::Failed);
    town.patrol(3, at(40.0, 0.0));
    town.wait(8);
    assert_eq!(town.sent_to(1).len(), 2);
    assert_eq!(town.sent_officers(), [1, 2]);
}

#[test]
fn an_errand_that_ends_is_sent_again_but_not_at_once() {
    for ending in [Ending::Done, Ending::Failed, Ending::Expired] {
        let mut town = patrolled(1);
        town.call(1, at(0.0, 0.0));
        town.wait(1);
        let first = town.sent_to(1)[0].clone();
        town.end(&first, ending);
        town.wait(3);
        assert_eq!(town.sent_to(1).len(), 1, "{ending:?}");
        town.wait(2);
        assert_eq!(town.sent_to(1).len(), 2, "{ending:?}");
    }
}

#[test]
fn an_outcome_read_before_its_intention_still_ends_it() {
    let mut other = patrolled(1);
    other.call(1, at(0.0, 0.0));
    other.wait(1);
    let first = other.sent_to(1)[0].clone();

    let mut town = Town::new();
    town.wait(1);
    town.call(1, at(0.0, 0.0));
    town.wait(1);
    town.end(&first, Ending::Done);
    town.wait(1);
    let word = WorldMessage::Intention(first);
    town.network.inject(&word.subject(), &word.encode());
    town.patrol(1, at(10.0, 0.0));
    town.wait(6);
    assert_eq!(town.sent_to(1).len(), 1);
}

#[test]
fn a_new_errand_is_sent_when_the_suspect_moves_but_not_within_5_s() {
    let mut town = patrolled(1);
    town.call(1, at(0.0, 0.0));
    town.wait(1);
    town.call(1, at(30.0, 0.0));
    town.wait(3);
    assert_eq!(town.sent_to(1).len(), 1);
    town.wait(2);
    let sent = town.sent_to(1);
    assert_eq!(sent.len(), 2);
    assert_eq!(errand(sent[1]).sighting.position, at(30.0, 0.0));
}

#[test]
fn another_officer_replaces_one_who_goes_silent() {
    let mut town = patrolled(3);
    town.call(1, at(0.0, 0.0));
    town.wait(1);
    assert_eq!(town.sent_officers(), [1, 2]);
    town.silence(1);
    town.wait(32);
    assert_eq!(town.sent_officers(), [1, 2, 3]);
    assert_eq!(
        town.cases()[0]
            .officers
            .iter()
            .map(|id| id.0)
            .collect::<Vec<_>>(),
        [2, 3]
    );
}

#[test]
fn without_an_officer_a_case_opens_waits_and_closes() {
    let mut town = Town::new();
    town.call(1, at(0.0, 0.0));
    town.wait(10);
    assert_eq!(town.cases().len(), 1);
    assert_eq!(town.said().count(), 0);
    town.patrol(1, at(50.0, 0.0));
    town.wait(1);
    assert_eq!(town.sent_officers(), [1]);
    town.wait(40);
    assert_eq!(town.cases(), []);
}

#[test]
fn a_new_instance_has_the_same_cases_and_sends_nothing_again() {
    let mut town = patrolled(5);
    town.call(1, at(0.0, 0.0));
    town.wait(2);
    town.call(2, at(200.0, 0.0));
    town.wait(2);
    let before = town.cases();
    let sent = town.said().count();

    town.restart();
    town.wait(3);
    assert!(town.police.is_caught_up());
    let after = town.cases();
    let numbers = |cases: &[worldsim_urban_police::Case]| -> Vec<(CaseNumber, Level)> {
        cases.iter().map(|case| (case.number, case.level)).collect()
    };
    assert_eq!(numbers(&after), numbers(&before));
    assert_eq!(town.said().count(), sent);
    town.wait(10);
    assert_eq!(town.cases()[0].officers, before[0].officers);
    assert_eq!(town.cases()[1].officers, before[1].officers);
}

#[test]
fn a_case_keeps_the_number_that_officers_were_sent_with() {
    let mut town = patrolled(1);
    let older = town.sighting(1, at(0.0, 0.0));
    town.wait(1);
    town.call(1, at(0.0, 0.0));
    town.wait(1);
    let number = town.cases()[0].number;
    town.event("weapon_reported", 1000, at(0.0, 0.0), Some(older));
    town.wait(1);
    assert_eq!(town.cases().len(), 1);
    assert_eq!(town.cases()[0].number, number);
}

#[test]
fn a_late_sighting_that_fills_a_gap_does_not_lower_a_level() {
    let mut town = Town::new();
    let mut late = Vec::new();
    for _ in 0..2 {
        town.seen(1, 1, at(0.0, 0.0));
        town.wait(6);
        late.push(town.sighting(1, at(0.0, 0.0)));
        town.wait(6);
    }
    town.seen(1, 1, at(0.0, 0.0));
    town.wait(1);
    assert_eq!(levels(&town), [Level::Manhunt]);
    for sighting in late {
        town.event("suspect_seen", 1, at(0.0, 0.0), Some(sighting));
    }
    town.wait(1);
    assert_eq!(town.cases()[0].reports, 5);
    assert_eq!(levels(&town), [Level::Manhunt]);
}

#[test]
fn an_old_word_that_comes_again_does_not_keep_an_officer() {
    let mut town = Town::new();
    let word = WorldMessage::Event(town.event("on_patrol", 1, at(0.0, 0.0), None));
    town.wait(25);
    town.network.inject(&word.subject(), &word.encode());
    town.wait(10);
    town.call(1, at(0.0, 0.0));
    town.wait(1);
    assert_eq!(town.said().count(), 0);
}
