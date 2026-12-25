//! Many towns, on a bus that loses, repeats and reorders messages, with a police that restarts and officers who do as
//! they please.

use std::collections::{BTreeMap, BTreeSet};

use worldsim_bus::Faults;
use worldsim_urban_police::{Case, CaseNumber, Level, Police};
use worldsim_world_messages::{CharacterId, Ending, Intention, Sighting, Timestamp};

use crate::town::{ROUND, Spy, Town, at, errand};

const SEEDS: u64 = 40;
const OFFICERS: u64 = 12;
const SUSPECTS: u64 = 3;
const FAULTS: Faults = Faults {
    lost: 10,
    repeated: 10,
    longest_delay: 4,
};

/// `SplitMix64`.
struct Dice(u64);

impl Dice {
    fn below(&mut self, sides: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (mixed ^ (mixed >> 31)) % sides
    }

    fn one_in(&mut self, sides: u64) -> bool {
        self.below(sides) == 0
    }

    fn meters(&mut self, most: u16) -> f32 {
        f32::from(u16::try_from(self.below(u64::from(most))).unwrap())
    }
}

/// What the officers do with their errands, as a zone server would report it.
#[derive(Default)]
struct Errands {
    /// The one that each officer carries out, and how it will end. `None`: it never says.
    carried: BTreeMap<CharacterId, (Intention, Option<(Timestamp, Ending)>)>,
}

impl Errands {
    fn step(&mut self, town: &mut Town, dice: &mut Dice) {
        for intention in town.fresh.clone() {
            let ending = [Some(Ending::Done), Some(Ending::Failed), None]
                [usize::try_from(dice.below(3)).unwrap()];
            let ending = ending.map(|ending| {
                let rounds = u32::try_from(dice.below(150)).unwrap();
                (town.now.after(ROUND * rounds), ending)
            });
            let replaced = self
                .carried
                .insert(intention.character, (intention, ending));
            if let Some((old, _)) = replaced {
                town.end(&old, Ending::Failed);
            }
        }
        let due: Vec<CharacterId> = self
            .carried
            .iter()
            .filter(|(_, (_, ending))| ending.is_some_and(|(when, _)| when <= town.now))
            .map(|(&officer, _)| officer)
            .collect();
        for officer in due {
            if let Some((intention, Some((_, ending)))) = self.carried.remove(&officer) {
                town.end(&intention, ending);
            }
        }
    }
}

struct Suspect {
    look: u16,
    x: f32,
    y: f32,
}

struct Run {
    town: Town,
    dice: Dice,
    errands: Errands,
    suspects: Vec<Suspect>,
    /// A police that never stops, and never sends anything.
    witness: Police,
    witness_bus: Spy,
}

/// What shows that the runs went through what they are for.
#[derive(Default)]
struct Totals {
    restarts: u32,
    sent: usize,
    levels: BTreeSet<Level>,
}

/// What a restart must not change.
fn facts<'a>(cases: impl Iterator<Item = &'a Case>) -> Vec<(CaseNumber, u16, Level, Sighting)> {
    let mut facts: Vec<_> = cases
        .map(|case| (case.number, case.sighting.look, case.level, case.sighting))
        .collect();
    facts.sort_by_key(|fact| fact.0);
    facts
}

impl Run {
    fn new(seed: u64) -> Self {
        let town = Town::with(seed, FAULTS);
        let mut dice = Dice(seed);
        let witness_bus = Spy::new(&town.network, town.now, true);
        let suspects = (0..SUSPECTS)
            .map(|_| Suspect {
                // Few looks, so that suspects get taken for one another.
                look: u16::try_from(dice.below(2)).unwrap(),
                x: dice.meters(400),
                y: dice.meters(400),
            })
            .collect();
        Self {
            witness: Police::new(town.now),
            witness_bus,
            town,
            dice,
            errands: Errands::default(),
            suspects,
        }
    }

    fn patrol(&mut self, officer: u64) {
        let position = at(self.dice.meters(400), self.dice.meters(400));
        self.town.patrol(officer, position);
    }

    fn step(&mut self, totals: &mut Totals) {
        let published = self.town.bus.published.len();
        let now = self.town.now;
        self.town.step();
        self.witness.run(&mut self.witness_bus, now);
        self.errands.step(&mut self.town, &mut self.dice);

        let cases = self.town.cases();
        let mut on_a_case = BTreeSet::new();
        for case in &cases {
            totals.levels.insert(case.level);
            assert!(case.officers.len() <= case.level.officers(), "{case:?}");
            for officer in &case.officers {
                assert!(on_a_case.insert(*officer), "{officer:?} is on two cases");
            }
        }
        for intention in &self.town.bus.published[published..] {
            totals.sent += 1;
            let case = cases
                .iter()
                .find(|case| case.number.to_string() == intention.about.as_str())
                .unwrap_or_else(|| panic!("sent for a closed case: {intention:?}"));
            assert!(case.officers.contains(&intention.character));
            assert_eq!(errand(intention).sighting, case.sighting);
        }
    }

    /// Someone notices some of the suspects.
    fn notice(&mut self, chance: u64) {
        for index in 0..self.suspects.len() {
            let suspect = &mut self.suspects[index];
            suspect.x += self.dice.meters(5) - 2.0;
            suspect.y += self.dice.meters(5) - 2.0;
            let (look, position) = (suspect.look, at(suspect.x, suspect.y));
            if !self.dice.one_in(chance) {
                continue;
            }
            if self.dice.one_in(2) {
                self.town.call(look, position);
            } else {
                let officer = 1 + self.dice.below(OFFICERS);
                self.town.seen(officer, look, position);
            }
        }
    }
}

fn play(seed: u64, totals: &mut Totals) {
    let mut run = Run::new(seed);
    for officer in 1..=OFFICERS {
        run.patrol(officer);
    }
    // Trouble: sightings, officers who go silent and come back, restarts.
    for _ in 0..2000 {
        run.notice(40);
        if run.dice.one_in(100) {
            let officer = 1 + run.dice.below(OFFICERS);
            run.town.silence(officer);
        }
        if run.dice.one_in(100) {
            let officer = 1 + run.dice.below(OFFICERS);
            run.patrol(officer);
        }
        if run.dice.one_in(300) {
            run.town.restart();
            totals.restarts += 1;
        }
        run.step(totals);
    }
    // Settled: every officer speaks, and the suspects are still noticed.
    for officer in 1..=OFFICERS {
        run.patrol(officer);
    }
    for _ in 0..800 {
        run.notice(30);
        run.step(totals);
    }
    // No more officers than wanted have a recent errand for a case, whatever the restarts left.
    let recently = run.town.now.before(std::time::Duration::from_secs(30));
    let mut newest: BTreeMap<CharacterId, &Intention> = BTreeMap::new();
    for intention in run.town.said() {
        newest.insert(intention.character, intention);
    }
    for case in run.town.cases() {
        let sent = newest
            .values()
            .filter(|i| i.sent_at > recently && i.about.as_str() == case.number.to_string())
            .count();
        assert!(
            sent <= case.level.officers(),
            "seed {seed}: {sent} for {case:?}"
        );
        for officer in &case.officers {
            assert_eq!(
                newest[officer].about.as_str(),
                case.number.to_string(),
                "seed {seed}"
            );
        }
    }

    // A restarted police has the cases of one that never stopped.
    run.town.restart();
    for _ in 0..100 {
        run.step(totals);
    }
    assert!(run.town.police.is_caught_up(), "seed {seed}");
    assert_eq!(
        facts(run.town.police.cases()),
        facts(run.witness.cases()),
        "seed {seed}"
    );

    // Every case closes in the end, and then nothing more is sent.
    for _ in 0..1300 {
        run.step(totals);
    }
    assert_eq!(run.town.cases(), [], "seed {seed}");
    let sent = run.town.said().count();
    for _ in 0..300 {
        run.step(totals);
    }
    assert_eq!(run.town.said().count(), sent, "seed {seed}");
}

#[test]
fn many_towns_keep_the_police_in_order() {
    let mut totals = Totals::default();
    for seed in 0..SEEDS {
        play(seed, &mut totals);
    }
    assert!(totals.restarts > 100, "{}", totals.restarts);
    assert!(totals.sent > 1000, "{}", totals.sent);
    assert_eq!(totals.levels.len(), 3);
}
