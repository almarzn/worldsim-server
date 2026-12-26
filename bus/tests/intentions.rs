//! A module and two zone servers follow the rules of `proofs/intention`, on a network that loses, repeats and reorders
//! messages. Characters change zone, servers crash and forget, the module restarts, and no two clocks agree.

#![expect(
    clippy::panic,
    clippy::unwrap_used,
    reason = "a test stops at the first surprise"
)]

use std::{collections::BTreeMap, time::Duration};

use worldsim_bus::{Faults, MemoryNetwork, MemoryWorldBus, Reader, WorldBus};
use worldsim_world_messages::{
    CharacterId, Duty, Ending, Filter, Intention, IntentionId, IntentionType, Lifetime, MARGIN,
    Name, OpenIntentions, Outcome, Timestamp, WorldMessage, WorldNews,
};

const ROUND: Duration = Duration::from_millis(50);
const INTENTIONS: u128 = 12;
const CHARACTERS: u64 = 3;
/// The intentions leave at the start, and every zone has forgotten the last one well before this.
const ROUNDS: u32 = 1000;

fn name(name: &str) -> Name {
    Name::new(name).unwrap()
}

/// Any fixed sequence will do here.
struct Dice(u64);

impl Dice {
    fn one_in(&mut self, sides: u64) -> bool {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33).is_multiple_of(sides)
    }
}

/// The part of a module that survives a restart.
#[derive(Default)]
struct Database {
    open: BTreeMap<IntentionId, Intention>,
    acted_on: Vec<(IntentionId, Ending)>,
    silences: usize,
}

struct Module {
    bus: MemoryWorldBus,
    open: OpenIntentions,
}

impl Module {
    fn start(network: &MemoryNetwork, database: &Database) -> Self {
        let mut module = Self {
            bus: network.world(Reader::Resume(name("module-a")), &[Filter::outcomes()]),
            open: OpenIntentions::default(),
        };
        for intention in database.open.values() {
            module.publish(intention);
        }
        module
    }

    fn send(&mut self, database: &mut Database, intention: Intention) {
        self.publish(&intention);
        database.open.insert(intention.id, intention);
    }

    fn publish(&mut self, intention: &Intention) {
        self.open.open(intention.id, intention.deadline());
        self.bus
            .publish(&WorldMessage::Intention(intention.clone()))
            .unwrap();
    }

    fn run(&mut self, database: &mut Database, now: Timestamp) {
        if self.open.is_overdue(now) {
            self.bus.catch_up(now);
        }
        while let Some(news) = self.bus.receive() {
            match news {
                WorldNews::Message { delivery, message } => {
                    if let WorldMessage::Outcome(outcome) = message
                        && let Some(ending) = self.open.hear(&outcome)
                    {
                        database.open.remove(&outcome.intention);
                        database.acted_on.push((outcome.intention, ending));
                    }
                    self.bus.acknowledge(delivery);
                }
                WorldNews::CaughtUp(caught_up) => {
                    for intention in self.open.close_silent(caught_up) {
                        database.open.remove(&intention);
                        database.acted_on.push((intention, Ending::Expired));
                        database.silences += 1;
                    }
                }
                WorldNews::Stored(_) => {}
                WorldNews::Refused { subject, reason } => panic!("{subject}: {reason}"),
            }
        }
    }
}

#[derive(Clone, Default)]
struct State {
    /// What a zone can read: how each intention ended, and when to forget it.
    ends: BTreeMap<IntentionId, (Outcome, Timestamp)>,
    /// What no zone can read: how each intention really ended.
    truth: BTreeMap<IntentionId, Ending>,
}

#[derive(Clone, Default)]
struct Character {
    zone: usize,
    live: State,
    saved: State,
}

struct ZoneServer {
    bus: MemoryWorldBus,
    kept: BTreeMap<IntentionId, Intention>,
    published: Vec<Outcome>,
}

impl ZoneServer {
    fn start(network: &MemoryNetwork, clock: Timestamp) -> Self {
        let since = clock.before(Lifetime::MAX);
        Self {
            bus: network.world(Reader::Since(since), &[Filter::intentions()]),
            kept: BTreeMap::new(),
            published: Vec::new(),
        }
    }

    fn run(
        &mut self,
        character: &mut Character,
        id: CharacterId,
        clock: Timestamp,
        dice: &mut Dice,
    ) {
        while let Some(news) = self.bus.receive() {
            if let WorldNews::Message { delivery, message } = news {
                if let WorldMessage::Intention(intention) = message {
                    self.kept.insert(intention.id, intention);
                }
                self.bus.acknowledge(delivery);
            }
        }
        let State { ends, truth } = &mut character.live;
        ends.retain(|_, (_, forgotten_at)| clock < *forgotten_at);
        for intention in self.kept.values().filter(|kept| kept.character == id) {
            if ends.contains_key(&intention.id) {
                continue;
            }
            let ending = match intention.duty_at(clock) {
                Duty::Drop => continue,
                Duty::Expire => Ending::Expired,
                Duty::CarryOut if !dice.one_in(20) => continue,
                Duty::CarryOut if dice.one_in(3) => Ending::Failed,
                Duty::CarryOut => Ending::Done,
            };
            let outcome = Outcome {
                intention: intention.id,
                about: intention.about.clone(),
                ending,
            };
            ends.insert(intention.id, (outcome, intention.end_forgotten_at()));
            truth.entry(intention.id).or_insert(ending);
        }
        if dice.one_in(5) {
            character.saved = character.live.clone();
        }
        for (outcome, _) in character.saved.ends.values() {
            if !self.published.contains(outcome) {
                self.bus
                    .publish(&WorldMessage::Outcome(outcome.clone()))
                    .unwrap();
                self.published.push(outcome.clone());
            }
        }
    }
}

/// One of the characters, or one more that does not exist.
fn character_of(number: u128) -> CharacterId {
    CharacterId(u64::try_from(number).unwrap() % (CHARACTERS + 1))
}

#[derive(Default)]
struct Totals {
    endings: Vec<Ending>,
    crashes: usize,
    moves: usize,
}

fn play(seed: u64, totals: &mut Totals) {
    let start = Timestamp(1_000_000_000);
    let faults = Faults {
        lost: 30,
        repeated: 30,
        longest_delay: 5,
    };
    let network = MemoryNetwork::new(seed, faults, start);
    let mut dice = Dice(seed);
    let clocks = |now: Timestamp| [now, now.after(Duration::from_secs(2))];

    let mut database = Database::default();
    let mut module = Module::start(&network, &database);
    let mut servers = clocks(start).map(|clock| ZoneServer::start(&network, clock));
    let mut characters = vec![Character::default(); usize::try_from(CHARACTERS).unwrap()];

    for number in 0..INTENTIONS {
        let intention_type = IntentionType {
            name: name("hold"),
            lifetime: Lifetime::new(
                MARGIN + Duration::from_millis(500 + 300 * u64::try_from(number).unwrap()),
            )
            .unwrap(),
        };
        let intention = Intention {
            id: IntentionId(number),
            module: name("module-a"),
            intention_type,
            about: name("group-1"),
            character: character_of(number),
            sent_at: start,
            body: Vec::new(),
        };
        module.send(&mut database, intention);
    }

    let mut now = start;
    for _ in 0..ROUNDS {
        now = now.after(ROUND);
        network.advance(now);
        module.run(&mut database, now);
        for (id, character) in (0..).map(CharacterId).zip(&mut characters) {
            let before = character.live.clone();
            let zone = character.zone;
            servers[zone].run(character, id, clocks(now)[zone], &mut dice);
            for (outcome, _) in character
                .live
                .ends
                .values()
                .filter(|(outcome, _)| !before.ends.contains_key(&outcome.intention))
            {
                assert!(
                    outcome.ending == Ending::Expired
                        || !database
                            .acted_on
                            .iter()
                            .any(|(acted_on, _)| *acted_on == outcome.intention),
                    "carried out after the module counted an outcome"
                );
            }
            if dice.one_in(40) {
                character.saved = character.live.clone();
                character.zone = 1 - character.zone;
                totals.moves += 1;
            }
        }
        if dice.one_in(100) {
            module = Module::start(&network, &database);
        }
        if dice.one_in(200) {
            let zone = usize::from(dice.one_in(2));
            servers[zone] = ZoneServer::start(&network, clocks(now)[zone]);
            for character in characters.iter_mut().filter(|c| c.zone == zone) {
                character.live = character.saved.clone();
            }
            totals.crashes += 1;
        }
    }

    check_endings(&database, &characters, totals);
    for outcome in everything_said(&network, start, now) {
        assert_eq!(
            Some(outcome.ending),
            truth(&characters, outcome.intention),
            "a zone said something false, even if the module had already counted another outcome"
        );
    }
}

/// How the intention really ended, if a character had it.
fn truth(characters: &[Character], intention: IntentionId) -> Option<Ending> {
    characters
        .iter()
        .find_map(|character| character.live.truth.get(&intention).copied())
}

fn check_endings(database: &Database, characters: &[Character], totals: &mut Totals) {
    let mut ended: Vec<IntentionId> = database.acted_on.iter().map(|(id, _)| *id).collect();
    ended.sort_unstable();
    assert_eq!(
        ended,
        (0..INTENTIONS).map(IntentionId).collect::<Vec<_>>(),
        "one outcome for each intention"
    );
    let for_nobody = (0..INTENTIONS).filter(|number| character_of(*number).0 == CHARACTERS);
    assert_eq!(
        database.silences,
        for_nobody.count(),
        "a zone answers for every character it has"
    );
    for (id, ending) in &database.acted_on {
        assert_eq!(
            *ending,
            truth(characters, *id).unwrap_or(Ending::Expired),
            "the module and the world disagree"
        );
        totals.endings.push(*ending);
    }
}

fn everything_said(network: &MemoryNetwork, start: Timestamp, mut now: Timestamp) -> Vec<Outcome> {
    let mut witness = network.world(Reader::Since(start), &[Filter::outcomes()]);
    let mut said = Vec::new();
    witness.catch_up(now);
    loop {
        now = now.after(ROUND);
        network.advance(now);
        while let Some(news) = witness.receive() {
            match news {
                WorldNews::Message { delivery, message } => {
                    if let WorldMessage::Outcome(outcome) = message {
                        said.push(outcome);
                    }
                    witness.acknowledge(delivery);
                }
                WorldNews::CaughtUp(_) => return said,
                WorldNews::Stored(_) => {}
                WorldNews::Refused { subject, reason } => panic!("{subject}: {reason}"),
            }
        }
    }
}

#[test]
#[expect(
    clippy::print_stdout,
    reason = "the last line names the seed that fails"
)]
fn each_intention_ends_with_one_true_outcome() {
    let mut totals = Totals::default();
    for seed in 0..100 {
        println!("seed {seed}");
        play(seed, &mut totals);
    }
    for ending in [Ending::Done, Ending::Failed, Ending::Expired] {
        assert!(
            totals.endings.contains(&ending),
            "{ending:?} never happened"
        );
    }
    assert!(totals.crashes > 0 && totals.moves > 0);
}
