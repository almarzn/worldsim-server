//! What any store promises. Each test runs on each of them (rule 4).

use std::time::Duration;

use worldsim_core::{EntityId, ZoneId};
use worldsim_snapshots::{
    Answer, Drawn, Epoch, LEASE_LASTS, Lease, MAP_COUNTS_AFTER, Question, Record, STOP_AFTER, Store,
};

pub trait Bench {
    type Store: Store;

    /// One more program on the same store.
    fn store(&mut self) -> Self::Store;
    fn draw_first(store: &mut Self::Store, map: &[u8]);
    /// The time since the start.
    fn now(&self) -> Duration;
    /// Lets a little time pass.
    fn pass(&mut self);
}

const WEST: ZoneId = ZoneId(0);
const EAST: ZoneId = ZoneId(1);
const ALMA: EntityId = EntityId(7);

pub fn record(zone: ZoneId, epoch: u64, state: &str) -> Record {
    Record {
        zone,
        epoch: Epoch(epoch),
        state: state.as_bytes().to_vec(),
    }
}

/// Waits for `count` answers.
pub fn ask<B: Bench>(
    bench: &mut B,
    store: &mut B::Store,
    question: Question,
    count: usize,
) -> Vec<Answer> {
    store.ask(question);
    let started = bench.now();
    let mut answers = Vec::new();
    while answers.len() < count {
        assert!(
            bench.now() < started + Duration::from_secs(20),
            "no answer: {answers:?}"
        );
        bench.pass();
        answers.extend(std::iter::from_fn(|| store.answer()));
    }
    answers
}

fn take(record: Record) -> Question {
    Question::Take {
        entity: ALMA,
        record,
    }
}

fn save(record: Record) -> Question {
    Question::Save {
        entity: ALMA,
        record,
    }
}

fn load(zone: ZoneId) -> Question {
    Question::Load { entity: ALMA, zone }
}

pub fn an_entity_only_goes_to_a_higher_epoch(bench: &mut impl Bench) {
    let mut store = bench.store();
    let taken = [Answer::Taken { entity: ALMA }];
    let refused = [Answer::Refused {
        entity: ALMA,
        zone: EAST,
        epoch: Epoch(2),
    }];
    let mut ask = |question| ask(bench, &mut store, question, 1);
    assert_eq!(ask(take(record(WEST, 1, "enters"))), taken);
    assert_eq!(ask(take(record(EAST, 2, "crosses"))), taken);
    assert_eq!(ask(take(record(EAST, 2, "again"))), refused);
    assert_eq!(ask(take(record(WEST, 1, "late"))), refused);
}

pub fn only_the_owner_saves(bench: &mut impl Bench) {
    let mut store = bench.store();
    let saved = |done| [Answer::Saved { entity: ALMA, done }];
    let mut ask = |question| ask(bench, &mut store, question, 1);
    ask(take(record(WEST, 1, "enters")));
    assert_eq!(ask(save(record(WEST, 1, "walks"))), saved(true));
    ask(take(record(EAST, 2, "crosses")));
    assert_eq!(ask(save(record(WEST, 1, "too late"))), saved(false));
    assert_eq!(ask(save(record(WEST, 2, "not its own"))), saved(false));
    assert_eq!(
        ask(load(EAST)),
        [Answer::Loaded {
            entity: ALMA,
            record: record(EAST, 3, "crosses")
        }]
    );
}

pub fn anyone_can_ask_who_has_an_entity(bench: &mut impl Bench) {
    let mut store = bench.store();
    let mut ask = |question| ask(bench, &mut store, question, 1);
    let find = Question::Find { entity: ALMA };
    let found = |zone| [Answer::Found { entity: ALMA, zone }];
    assert_eq!(ask(find.clone()), found(None));
    ask(take(record(WEST, 1, "enters")));
    ask(take(record(EAST, 2, "crosses")));
    assert_eq!(ask(find), found(Some(EAST)));
    // It changed nothing.
    let saved = Answer::Saved {
        entity: ALMA,
        done: true,
    };
    assert_eq!(ask(save(record(EAST, 2, "walks"))), [saved]);
}

pub fn what_is_loaded_gets_a_new_epoch(bench: &mut impl Bench) {
    let mut store = bench.store();
    let mut ask = |question| ask(bench, &mut store, question, 1);
    assert_eq!(ask(load(WEST)), [Answer::NotLoaded { entity: ALMA }]);
    ask(take(record(WEST, 1, "enters")));
    assert_eq!(ask(load(EAST)), [Answer::NotLoaded { entity: ALMA }]);
    let loaded = |epoch| {
        [Answer::Loaded {
            entity: ALMA,
            record: record(WEST, epoch, "enters"),
        }]
    };
    assert_eq!(ask(load(WEST)), loaded(2));
    assert_eq!(ask(load(WEST)), loaded(3));
    // A handover that the server before it had sent.
    let late = ask(take(record(EAST, 2, "late")));
    assert!(matches!(late[..], [Answer::Refused { .. }]), "{late:?}");
}

/// Into the first of three zones, then the second, and so on.
fn enters(number: u32) -> Question {
    Question::Take {
        entity: EntityId(u64::from(number)),
        record: record(ZoneId(number % 3), 1, &number.to_string()),
    }
}

pub fn a_new_server_loads_its_zone_and_no_other(bench: &mut impl Bench) {
    let mut store = bench.store();
    // It waits for a zone while the others write.
    let spare = bench.store();
    let nothing = ask(bench, &mut store, Question::LoadAll { zone: WEST }, 1);
    assert_eq!(nothing, [Answer::AllLoaded]);
    for number in 0..299 {
        store.ask(enters(number));
    }
    assert_eq!(ask(bench, &mut store, enters(299), 300).len(), 300);

    for (mut new, epoch) in [(spare, 2), (bench.store(), 3)] {
        let mut loaded = ask(bench, &mut new, Question::LoadAll { zone: WEST }, 101);
        assert_eq!(loaded.pop(), Some(Answer::AllLoaded));
        loaded.sort_by_key(|answer| {
            if let Answer::Loaded { entity, .. } = answer {
                entity.0
            } else {
                u64::MAX
            }
        });
        let expected: Vec<Answer> = (0..300)
            .step_by(3)
            .map(|number: u32| Answer::Loaded {
                entity: EntityId(u64::from(number)),
                record: record(WEST, epoch, &number.to_string()),
            })
            .collect();
        assert_eq!(loaded, expected);
    }
}

type Servers<B> = [(<B as Bench>::Store, Lease); 2];

/// Lets two servers look for one zone, and kills the one that has it.
pub fn one_server_has_a_zone_until_it_stops<B: Bench>(bench: &mut B) {
    let mut servers: Servers<B> = [0, 1].map(|_| (bench.store(), Lease::new(vec![WEST])));
    let has = |servers: &Servers<B>, now| [0, 1].map(|n| servers[n].1.zone(now).is_some());
    let mut run = |servers: &mut Servers<B>, alive: &[usize], lasts: Duration| {
        let until = bench.now() + lasts;
        let mut had = [false; 2];
        while bench.now() < until {
            bench.pass();
            let now = bench.now();
            for &number in alive {
                let (store, lease) = &mut servers[number];
                while let Some(answer) = store.answer() {
                    lease.hear(now, &answer);
                }
                if let Some(question) = lease.question(now) {
                    store.ask(question);
                }
            }
            let has = has(servers, now);
            assert_ne!(has, [true, true], "two servers have the zone");
            had = [0, 1].map(|n| had[n] || has[n]);
        }
        (had, has(servers, bench.now()))
    };
    // Longer than a lease lasts, so it is renewed.
    let (had, has_it) = run(&mut servers, &[0, 1], LEASE_LASTS + STOP_AFTER / 2);
    assert_eq!(had, has_it, "the zone changed hands while both ran");
    let first = usize::from(has_it[1]);
    assert!(has_it[first], "nobody has the zone");
    // It hears nothing more, so it stops, and then the other one takes the zone.
    let (_, has_it) = run(
        &mut servers,
        &[1 - first],
        LEASE_LASTS + Duration::from_secs(1),
    );
    assert!(!has_it[first] && has_it[1 - first], "{has_it:?}");
}

/// The time on the clock of the store, and the last map if there is one.
fn look<B: Bench>(bench: &mut B, store: &mut B::Store) -> Vec<(Duration, Option<Drawn>)> {
    let hold = Question::Hold {
        zone: WEST,
        number: 1,
    };
    let answers = ask(bench, store, hold, 1).into_iter();
    answers
        .filter_map(|answer| {
            if let Answer::Held { at, drawn, .. } = answer {
                Some((at, drawn))
            } else {
                None
            }
        })
        .collect()
}

pub fn maps_follow_each_other_one_at_a_time<B: Bench>(bench: &mut B) {
    let mut store = bench.store();
    assert!(matches!(look(bench, &mut store)[..], [(_, None)]));
    B::draw_first(&mut store, b"first");
    let mut late = bench.store();
    B::draw_first(&mut late, b"another first");
    let looked = look(bench, &mut store);
    let [(now, Some(first))] = &looked[..] else {
        return assert_eq!(looked, [], "no first map");
    };
    let maps = |drawn: &Drawn| (drawn.before.to_vec(), drawn.map.to_vec());
    assert_eq!(maps(first), (b"first".to_vec(), b"first".to_vec()));
    assert!(first.at <= *now);

    let draw = |after, map: &str, now| Question::Draw {
        after,
        map: map.as_bytes().to_vec(),
        now,
    };
    let no = [Answer::Drawn { done: false }];
    let yes = [Answer::Drawn { done: true }];
    let counts = first.counts_from();
    assert_eq!(counts, first.at + MAP_COUNTS_AFTER);
    let soon = counts.saturating_sub(Duration::from_millis(1));
    let asked = draw(first.number, "too soon", soon);
    assert_eq!(ask(bench, &mut store, asked, 1), no);
    let asked = draw(first.number + 9, "after another", counts);
    assert_eq!(ask(bench, &mut store, asked, 1), no);
    let asked = draw(first.number, "second", counts);
    assert_eq!(ask(bench, &mut store, asked, 1), yes);
    // Someone who has not seen it yet.
    let asked = draw(first.number, "late", counts);
    assert_eq!(ask(bench, &mut late, asked, 1), no);
    let looked = look(bench, &mut store);
    let [(now, Some(second))] = &looked[..] else {
        return assert_eq!(looked, [], "no second map");
    };
    assert_eq!(maps(second), (b"first".to_vec(), b"second".to_vec()));
    assert!(second.number > first.number && second.at >= first.at && second.at <= *now);
}
