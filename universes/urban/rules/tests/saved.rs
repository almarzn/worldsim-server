//! A character that goes to another server does as one that stayed.
#![expect(
    clippy::unwrap_used,
    reason = "clippy only allows it inside a test, and these helpers serve tests"
)]

mod common;

use common::{SECOND, body, is};
use worldsim_core::{
    Character, EntityState, Errand, ErrandId, ErrandKind, Health, LookId, Order, Record, Sense,
    Sight, Tick, Universe, Vec3, Word,
};
use worldsim_urban_rules::Urban;

/// The same seed gives the same life (rule 23).
struct Dice(u64);

impl Dice {
    fn below(&mut self, most: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mixed = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        (mixed ^ (mixed >> 27)) % most
    }

    fn meters(&mut self, most: u8) -> f32 {
        f32::from(u8::try_from(self.below(most.into())).unwrap())
    }
}

fn someone(dice: &mut Dice) -> (EntityState, Sense) {
    let stances = ["usual", "armed", "firing", "fleeing"];
    let stance = stances[usize::try_from(dice.below(4)).unwrap()];
    let kind = ["player", "pedestrian"][usize::try_from(dice.below(2)).unwrap()];
    let mut other = body(1 + dice.below(6), kind, stance, dice.meters(40));
    other.position.y = dice.meters(5);
    let senses = [Sense::Sight, Sense::Sight, Sense::Hearing, Sense::Pain];
    (other, senses[usize::try_from(dice.below(4)).unwrap()])
}

fn errand(dice: &mut Dice, about: &EntityState, look: LookId, now: Tick) -> Errand {
    Errand {
        id: ErrandId(u128::from(dice.below(u64::MAX)) << 64 | 7),
        kind: ErrandKind(0),
        sight: Sight {
            kind: about.kind,
            stance: about.stance,
            look,
            place: about.position,
            heading: about.heading,
            at: now,
        },
        radius: 5.0 + dice.meters(30),
        until: Tick(now.0 + 30 * SECOND),
    }
}

/// What one tick brings, the same to both.
struct Hour {
    own: EntityState,
    seen: Vec<(EntityState, Sense)>,
    errand: Option<Errand>,
}

/// Lives through one tick, with `between` after it looked around and before it thinks.
fn live(
    who: &mut Box<dyn Character>,
    now: Tick,
    hour: &Hour,
    between: impl FnOnce(&mut Box<dyn Character>),
) -> (Order, Vec<Word>) {
    for (other, sense) in &hour.seen {
        who.notice(now, &hour.own, other, *sense);
    }
    if let Some(errand) = &hour.errand {
        who.ask(now, errand);
    }
    between(who);
    let order = who.think(now, &hour.own);
    (order, std::iter::from_fn(|| who.tell()).collect())
}

/// Lives of a minute, with 20 quieter seconds in the middle and moves at any time.
fn lives_of(universe: &Urban) -> Vec<Word> {
    let mut words = Vec::new();
    for seed in 0..300 {
        let mut dice = Dice(seed);
        let mut stays = universe.character(seed);
        let mut moves = universe.character(seed);
        let mut position = Vec3::default();
        let mut last = None;
        for tick in 0..60 * SECOND {
            let now = Tick(1000 + tick);
            let quiet = (20 * SECOND..40 * SECOND).contains(&tick);
            let mut hour = Hour {
                own: EntityState {
                    position,
                    health: Health::new(if tick < 50 * SECOND { 100 } else { 40 }).unwrap(),
                    ..body(1000, "pedestrian", "usual", 0.0)
                },
                seen: Vec::new(),
                errand: None,
            };
            if !quiet && dice.below(40) == 0 {
                hour.seen.push(someone(&mut dice));
            }
            // Someone puts a weapon away and stays near, which is how an officer catches them.
            if (20 * SECOND..28 * SECOND).contains(&tick) && tick.is_multiple_of(4) {
                let stance = if tick == 20 * SECOND {
                    "armed"
                } else {
                    "usual"
                };
                let mut near = body(3, "player", stance, position.x + 1.0);
                near.position.y = position.y;
                hour.seen.push((near, Sense::Sight));
            }
            if dice.below(300) == 0 {
                let (about, _) = someone(&mut dice);
                last = Some(errand(&mut dice, &about, universe.look(&about), now));
                hour.errand = last;
            } else if dice.below(50) == 0 {
                // A module that heard nothing asks again.
                hour.errand = last;
            }
            let (order, said) = live(&mut stays, now, &hour, |_| {});
            let move_it = |who: &mut Box<dyn Character>| {
                *who = universe.resume(seed, &who.save(now));
            };
            let (before, after) = (dice.below(10) == 0, dice.below(10) == 0);
            let does = live(&mut moves, now, &hour, |who| {
                if before {
                    move_it(who);
                }
            });
            assert_eq!(does, (order, said.clone()), "seed {seed}, tick {tick}");
            words.extend(said);
            if after {
                move_it(&mut moves);
            }
            if let worldsim_core::Go::To { goal, .. } = order.go {
                position = Vec3::new(
                    position.x + (goal.x - position.x) * 0.05,
                    position.y + (goal.y - position.y) * 0.05,
                    0.0,
                );
            }
        }
    }
    words
}

#[test]
fn a_townsperson_that_changes_server_does_as_one_that_stays() {
    let words = lives_of(&Urban::new().unwrap());
    let calls = words.iter().filter(|word| is(word, "weapon_reported"));
    assert!(calls.count() > 50, "too quiet a life to show anything");
}

#[test]
fn so_does_an_officer() {
    let words = lives_of(&Urban::new().unwrap().patrolled(100));
    for (topic, least) in [
        ("suspect_seen", 50),
        ("weapon_seen", 50),
        ("officer_hurt", 50),
        ("suspect_caught", 5),
    ] {
        let said = words.iter().filter(|word| is(word, topic)).count();
        assert!(said >= least, "{topic}: {said}");
    }
    let ended = |word: &&Word| matches!(word, Word::Ended { .. });
    assert!(words.iter().filter(ended).count() >= 5);
}

#[test]
fn a_character_stays_what_it_was_when_the_share_of_officers_changes() {
    let (all, none) = (Urban::new().unwrap().patrolled(100), Urban::new().unwrap());
    let saved = |universe: &Urban| universe.character(3).save(Tick(1));
    let kind = |universe: &Urban, saved: &Record| universe.resume(3, saved).kind();
    assert_eq!(kind(&none, &saved(&all)), common::kind("officer"));
    assert_eq!(kind(&all, &saved(&none)), common::kind("pedestrian"));
}

#[test]
fn a_record_that_makes_no_sense_gives_a_new_character() {
    let universe = Urban::new().unwrap();
    let odd = Record::default().with(1, &7_u64).with(2, &7_u64);
    let empty = Record::default().with(1, &Record::default());
    for saved in [Record::default(), odd, empty] {
        let mut character = universe.resume(5, &saved);
        let mut new = universe.character(5);
        let own = body(1000, "pedestrian", "usual", 0.0);
        assert_eq!(character.think(Tick(9), &own), new.think(Tick(9), &own));
    }
}
