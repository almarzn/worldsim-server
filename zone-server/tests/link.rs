#![allow(
    clippy::expect_used,
    reason = "a made-up world that is wrong fails the test"
)]

mod common;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use common::{Random, still_world, walker};
use worldsim_bus::{Faults, MemoryNetwork, MemoryWorldBus, Reader, WorldBus};
use worldsim_core::{
    Ability, Character, EntityId, EntityState, Errand, ErrandId, ErrandKind, Go, KindId, LookId,
    Order, Sense, Sight, Signs, StanceId, Tick, TopicId, Universe, Vec3, Word,
};
use worldsim_world_messages::{
    CharacterId, Ending, Event, EventType, Filter, Intention, IntentionId, IntentionType,
    InvalidName, Lifetime, MARGIN, Name, Position, Report, Sighting, Timestamp, WorldMessage,
    WorldNews,
};
use worldsim_zone_server::{FIRST_CHARACTER, Kernel, Link, OpenGround, Simulation};

const ROUND: Duration = Duration::from_millis(50);
const START: Timestamp = Timestamp(1_000_000_000_000);
const TOPICS: [&str; 2] = ["hive_found", "swarm_left"];
const ERRANDS: [&str; 2] = ["fetch", "guard"];
const GUARD: ErrandKind = ErrandKind(1);

#[derive(Default)]
struct Script {
    to_say: BTreeMap<EntityId, Vec<Word>>,
    asked: Vec<(EntityId, Tick, Errand)>,
    worked: Vec<(ErrandId, Tick)>,
    done: BTreeSet<ErrandId>,
    born: u64,
}

#[derive(Clone, Default)]
struct Apiary(Arc<Mutex<Script>>);

impl Apiary {
    fn script(&self) -> MutexGuard<'_, Script> {
        self.0.lock().expect("one thread")
    }
}

impl Universe for Apiary {
    fn ability(&self, _: &EntityState) -> Option<Ability> {
        None
    }

    fn player(&self) -> KindId {
        KindId(1)
    }

    fn player_stance(&self, wished: StanceId) -> StanceId {
        wished
    }

    fn character(&self, _: u64) -> Box<dyn Character> {
        let mut script = self.script();
        let id = EntityId(FIRST_CHARACTER + script.born);
        script.born += 1;
        drop(script);
        Box::new(Keeper {
            id,
            apiary: self.clone(),
            errand: None,
            words: Vec::new(),
        })
    }

    fn signs(&self, _: &EntityState) -> Signs {
        Signs::default()
    }

    fn topics(&self) -> &[&'static str] {
        &TOPICS
    }

    fn errands(&self) -> &[&'static str] {
        &ERRANDS
    }
}

struct Keeper {
    id: EntityId,
    apiary: Apiary,
    errand: Option<(Errand, Tick)>,
    words: Vec<Word>,
}

impl Character for Keeper {
    fn kind(&self) -> KindId {
        KindId(2)
    }

    fn notice(&mut self, _: Tick, _: &EntityState, _: &EntityState, _: Sense) {}

    fn think(&mut self, now: Tick, _: &EntityState) -> Order {
        let mut script = self.apiary.script();
        if let Some(words) = script.to_say.remove(&self.id) {
            self.words.extend(words);
        }
        if let Some((errand, since)) = self.errand
            && now < errand.until
        {
            script.worked.push((errand.id, now));
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a small whole number"
            )]
            let takes = errand.radius as u64;
            if takes > 0 && now.0 - since.0 >= takes {
                script.done.insert(errand.id);
                self.words.push(Word::Ended {
                    errand: errand.id,
                    done: true,
                });
                self.errand = None;
            }
        }
        Order {
            go: Go::Stay,
            speed: 0.0,
            stance: StanceId::default(),
            wary: false,
        }
    }

    fn ask(&mut self, now: Tick, errand: &Errand) -> bool {
        self.apiary.script().asked.push((self.id, now, *errand));
        if errand.kind == GUARD {
            return false;
        }
        self.errand = Some((*errand, now));
        true
    }

    fn tell(&mut self) -> Option<Word> {
        (!self.words.is_empty()).then(|| self.words.remove(0))
    }
}

fn name(name: &str) -> Name {
    Name::new(name).expect("a name")
}

fn character(number: u64) -> EntityId {
    EntityId(FIRST_CHARACTER + number)
}

struct Bench {
    network: MemoryNetwork,
    now: Timestamp,
    apiary: Apiary,
    simulation: Simulation,
    link: Link<MemoryWorldBus>,
    module: MemoryWorldBus,
    witness: MemoryWorldBus,
    endings: BTreeMap<IntentionId, Vec<Ending>>,
    events: Vec<Event>,
}

impl Bench {
    fn new(seed: u64, faults: Faults) -> Self {
        let network = MemoryNetwork::new(seed, faults, START);
        let apiary = Apiary::default();
        let simulation = Simulation::new(still_world(&[]), walker(), tick_at(START))
            .inhabited(Box::new(apiary.clone()), 3);
        assert_eq!(simulation.characters(), 3);
        let bus = network.world(Reader::Since(START), &[Filter::intentions()]);
        let modules = vec![name("keepers"), name("gardeners")];
        let link = Link::new(bus, modules, &simulation).expect("good names");
        let module = network.world(Reader::Since(START), &[]);
        let mut heard = vec![Filter::outcomes()];
        heard.extend(TOPICS.map(|topic| Filter::events(&EventType::new(topic).expect("a name"))));
        let witness = network.world(Reader::Since(START), &heard);
        Self {
            network,
            now: START,
            apiary,
            simulation,
            link,
            module,
            witness,
            endings: BTreeMap::new(),
            events: Vec::new(),
        }
    }

    fn round(&mut self) {
        self.now = self.now.after(ROUND);
        self.network.advance(self.now);
        self.link.before(&mut self.simulation, self.now);
        self.simulation.step(tick_at(self.now), &[]);
        self.link.after(&mut self.simulation, self.now);
        while let Some(news) = self.witness.receive() {
            if let WorldNews::Message { delivery, message } = news {
                match message {
                    // The bus can give a message twice: only what it holds counts.
                    WorldMessage::Outcome(outcome) => {
                        let endings = self.endings.entry(outcome.intention).or_default();
                        if !endings.contains(&outcome.ending) {
                            endings.push(outcome.ending);
                        }
                    }
                    WorldMessage::Event(event) => {
                        if !self.events.contains(&event) {
                            self.events.push(event);
                        }
                    }
                    WorldMessage::Intention(_) => {}
                }
                self.witness.acknowledge(delivery);
            }
        }
    }

    fn run(&mut self, rounds: u32) {
        for _ in 0..rounds {
            self.round();
        }
    }

    fn send(&mut self, intention: &Intention) {
        self.module
            .publish(&WorldMessage::Intention(intention.clone()))
            .expect("small");
    }

    fn ask(&mut self, order: Ask) -> Intention {
        let intention = order.intention(self.now);
        self.send(&intention);
        intention
    }

    fn ending(&self, intention: &Intention) -> &[Ending] {
        self.endings.get(&intention.id).map_or(&[], Vec::as_slice)
    }

    fn asked(&self) -> Vec<(EntityId, u128)> {
        let script = self.apiary.script();
        script
            .asked
            .iter()
            .map(|(character, _, errand)| (*character, errand.id.0))
            .collect()
    }
}

fn tick_at(clock: Timestamp) -> Tick {
    Tick(clock.0 / 50)
}

#[derive(Clone, Copy)]
struct Ask {
    id: u128,
    module: &'static str,
    errand: &'static str,
    character: u64,
    takes: f32,
    lifetime: Duration,
}

const ASK: Ask = Ask {
    id: 1,
    module: "keepers",
    errand: "fetch",
    character: 0,
    takes: 5.0,
    lifetime: Duration::from_secs(60),
};

const SEEN_AT: Timestamp = Timestamp(START.0 - 1000);

fn seen() -> Sighting {
    Sighting {
        kind: 7,
        stance: 8,
        look: 9,
        position: Position::new(1.0, 2.0, 0.0).expect("finite"),
        heading: 0.5,
        seen_at: SEEN_AT,
    }
}

impl Ask {
    fn intention(self, now: Timestamp) -> Intention {
        Intention {
            id: IntentionId(self.id),
            module: name(self.module),
            intention_type: IntentionType {
                name: name(self.errand),
                lifetime: Lifetime::new(self.lifetime).expect("a lifetime"),
            },
            about: name("hive-1"),
            character: CharacterId(FIRST_CHARACTER + self.character),
            sent_at: now,
            body: worldsim_world_messages::Errand {
                sighting: seen(),
                radius: self.takes,
            }
            .encode(),
        }
    }
}

#[test]
fn an_errand_reaches_its_character_in_ticks_and_ends_as_done() {
    let mut bench = Bench::new(1, Faults::NONE);
    let sent = bench.ask(ASK);
    bench.run(30);
    assert_eq!(bench.ending(&sent), [Ending::Done]);
    let script = bench.apiary.script();
    let [(who, at, errand)] = script.asked.as_slice() else {
        panic!("asked once: {:?}", script.asked);
    };
    assert_eq!(*who, character(0));
    assert_eq!((errand.id, errand.kind), (ErrandId(1), ErrandKind(0)));
    assert!((errand.radius - 5.0).abs() < f32::EPSILON);
    let sight = errand.sight;
    assert_eq!(
        (sight.kind, sight.stance, sight.look, sight.heading),
        (KindId(7), StanceId(8), LookId(9), 0.5)
    );
    assert_eq!(sight.place, Vec3::new(1.0, 2.0, 0.0));
    let clock = Timestamp((at.0 + 1) * 50);
    assert_eq!(sight.at, Tick(at.0 - (clock.0 - SEEN_AT.0) / 50));
    let stops = sent.deadline().before(MARGIN);
    assert_eq!(errand.until, Tick(at.0 + (stops.0 - clock.0) / 50));
}

/// `KeepAll` of `proofs/intention`: it can come while the character is between two zones.
#[test]
fn an_errand_waits_for_a_character_that_changes_zone() {
    let mut bench = Bench::new(1, Faults::NONE);
    bench.run(5);
    let gone = bench.simulation.let_go(character(0)).expect("a character");
    let sent = bench.ask(ASK);
    bench.run(100);
    assert!(bench.ending(&sent).is_empty(), "nobody has it");
    bench.simulation.take_in(character(0), gone);
    bench.run(30);
    assert_eq!(bench.ending(&sent), [Ending::Done]);
}

/// Another zone may have the character, so nobody here answers for it.
fn an_errand_for_a_character_of_nobody_here_gets_no_ending(mut kernel: impl Kernel) {
    let network = MemoryNetwork::new(1, Faults::NONE, START);
    let bus = network.world(Reader::Since(START), &[Filter::intentions()]);
    let mut link = Link::new(bus, vec![name("keepers")], &kernel).expect("good names");
    let mut module = network.world(Reader::Since(START), &[Filter::outcomes()]);
    module
        .publish(&WorldMessage::Intention(ASK.intention(START)))
        .expect("small");
    let mut now = START;
    for _ in 0..80 * 20 {
        now = now.after(ROUND);
        network.advance(now);
        link.before(&mut kernel, now);
        kernel.step(tick_at(now), &[]);
        link.after(&mut kernel, now);
        while let Some(news) = module.receive() {
            assert!(!matches!(news, WorldNews::Message { .. }), "{news:?}");
        }
    }
}

#[test]
fn a_zone_where_nobody_lives_leaves_errands_to_the_others() {
    let empty = Simulation::new(still_world(&[]), walker(), tick_at(START));
    an_errand_for_a_character_of_nobody_here_gets_no_ending(empty);
    let open = OpenGround::new(walker(), Vec3::default(), tick_at(START));
    an_errand_for_a_character_of_nobody_here_gets_no_ending(open);
}

#[test]
fn what_a_character_says_reaches_the_bus_once() {
    let mut bench = Bench::new(2, Faults::NONE);
    bench.run(3);
    let now = tick_at(bench.now);
    let sight = Sight {
        kind: KindId(3),
        stance: StanceId(4),
        look: LookId(5),
        place: Vec3::new(10.0, 20.0, 0.0),
        heading: -1.0,
        at: Tick(now.0 - 99),
    };
    let news = |topic, sight| Word::News {
        topic: TopicId(topic),
        sight,
    };
    let nowhere = Sight {
        place: Vec3::new(f32::NAN, 0.0, 0.0),
        ..sight
    };
    bench.apiary.script().to_say.insert(
        character(1),
        vec![
            news(1, Some(sight)),
            news(0, None),
            news(0, None),
            news(2, None),
            news(0, Some(nowhere)),
        ],
    );
    let said_at = bench.now.after(ROUND);
    let stands = bench
        .simulation
        .walkers()
        .map(|walker| walker.state)
        .find(|state| state.id == character(1))
        .expect("there")
        .position;
    bench.run(100);

    let mut types: Vec<&str> = bench
        .events
        .iter()
        .map(|event| event.event_type.name().as_str())
        .collect();
    types.sort_unstable();
    assert_eq!(types, ["hive_found", "hive_found", "swarm_left"]);
    let ids: BTreeSet<_> = bench.events.iter().map(|event| event.id).collect();
    assert_eq!(ids.len(), 3);
    for event in &bench.events {
        assert_eq!(event.about, name(&format!("character-{}", character(1).0)));
        let at = event.position;
        assert_eq!(Vec3::new(at.x(), at.y(), at.z()), stands);
        let report = Report::decode(&event.body).expect("a report");
        assert_eq!(report.character, CharacterId(character(1).0));
        if event.event_type.name().as_str() == "swarm_left" {
            let sighting = report.sighting.expect("a sighting");
            assert_eq!((sighting.kind, sighting.stance, sighting.look), (3, 4, 5));
            assert_eq!((sighting.position.x(), sighting.position.y()), (10.0, 20.0));
            assert!((sighting.heading + 1.0).abs() < f32::EPSILON);
            assert_eq!(sighting.seen_at, said_at.before(100 * ROUND));
        } else {
            assert_eq!(report.sighting, None);
        }
    }
}

#[test]
fn words_that_nobody_takes_do_not_pile_up() {
    let mut bench = Bench::new(3, Faults::NONE);
    let ended = |errand| Word::Ended {
        errand: ErrandId(errand),
        done: true,
    };
    for errand in 1..=3 {
        let mut script = bench.apiary.script();
        script.to_say.insert(character(2), vec![ended(errand)]);
        drop(script);
        // Until its turn comes to think, and so to say it.
        while !bench.apiary.script().to_say.is_empty() {
            bench.simulation.step(Tick(0), &[]);
        }
    }
    let said: Vec<_> = bench
        .simulation
        .take_words()
        .into_iter()
        .map(|said| (said.character, said.word))
        .collect();
    assert_eq!(said, [(character(2), ended(3))]);
    assert_eq!(bench.simulation.take_words(), []);
}

#[test]
fn the_newest_of_a_module_replaces_the_one_before() {
    let mut bench = Bench::new(4, Faults::NONE);
    let older = ASK.intention(bench.now);
    bench.send(&Ask { takes: 0.0, ..ASK }.intention(bench.now));
    bench.run(10);
    let newer = bench.ask(Ask { id: 2, ..ASK });
    bench.run(40);
    assert_eq!(bench.ending(&older), [Ending::Failed]);
    assert_eq!(bench.ending(&newer), [Ending::Done]);
    assert_eq!(bench.asked(), [(character(0), 1), (character(0), 2)]);
}

#[test]
fn one_that_comes_after_a_newer_one_does_not_start() {
    let mut bench = Bench::new(5, Faults::NONE);
    let older = ASK.intention(bench.now);
    bench.run(2);
    let newer = bench.ask(Ask { id: 2, ..ASK });
    bench.run(20);
    bench.send(&older);
    bench.run(20);
    assert_eq!(bench.ending(&newer), [Ending::Done]);
    assert_eq!(bench.ending(&older), [Ending::Failed]);
    assert_eq!(bench.asked(), [(character(0), 2)]);
}

#[test]
fn a_lower_rank_waits_for_the_higher_one_to_end() {
    let mut bench = Bench::new(6, Faults::NONE);
    let higher = bench.ask(Ask { takes: 40.0, ..ASK });
    let lower = bench.ask(Ask {
        id: 2,
        module: "gardeners",
        ..ASK
    });
    bench.run(20);
    assert_eq!(bench.asked(), [(character(0), 1)]);
    bench.run(60);
    assert_eq!(bench.ending(&higher), [Ending::Done]);
    assert_eq!(bench.ending(&lower), [Ending::Done]);
    assert_eq!(bench.asked(), [(character(0), 1), (character(0), 2)]);
}

#[test]
fn a_higher_rank_takes_the_character_from_a_lower_one() {
    let mut bench = Bench::new(7, Faults::NONE);
    let lower = bench.ask(Ask {
        module: "gardeners",
        takes: 0.0,
        ..ASK
    });
    bench.run(10);
    let higher = bench.ask(Ask { id: 2, ..ASK });
    bench.run(30);
    assert_eq!(bench.ending(&lower), [Ending::Failed]);
    assert_eq!(bench.ending(&higher), [Ending::Done]);
}

#[test]
fn what_cannot_be_carried_out_fails_and_the_next_one_starts() {
    let mut bench = Bench::new(8, Faults::NONE);
    let waiting = bench.ask(Ask {
        id: 1,
        module: "gardeners",
        ..ASK
    });
    let refused = bench.ask(Ask {
        id: 2,
        errand: "guard",
        ..ASK
    });
    let unranked = bench.ask(Ask {
        id: 3,
        module: "strangers",
        ..ASK
    });
    let unknown = bench.ask(Ask {
        id: 4,
        errand: "dance",
        ..ASK
    });
    let mut garbled = Ask { id: 5, ..ASK }.intention(bench.now);
    garbled.body = vec![0xff; 3];
    bench.send(&garbled);
    let elsewhere = bench.ask(Ask {
        id: 6,
        character: 9,
        ..ASK
    });
    bench.run(30);
    for failed in [&refused, &unranked, &unknown, &garbled] {
        assert_eq!(bench.ending(failed), [Ending::Failed], "{:?}", failed.id);
    }
    assert_eq!(bench.ending(&waiting), [Ending::Done]);
    assert_eq!(bench.ending(&elsewhere), []);
}

#[test]
fn nothing_is_carried_out_in_the_last_15_seconds() {
    let mut bench = Bench::new(9, Faults::NONE);
    let endless = Ask {
        takes: 0.0,
        lifetime: Duration::from_secs(20),
        ..ASK
    };
    let current = bench.ask(endless);
    let waiting = bench.ask(Ask {
        id: 2,
        module: "gardeners",
        ..endless
    });
    bench.run(99);
    assert_eq!(bench.ending(&current), []);
    bench.run(10);
    assert_eq!(bench.ending(&current), [Ending::Expired]);
    assert_eq!(bench.ending(&waiting), [Ending::Expired]);
    let late = Ask { id: 3, ..endless }.intention(bench.now.before(Duration::from_secs(8)));
    let dead = Ask { id: 4, ..endless }.intention(bench.now.before(Duration::from_secs(25)));
    bench.send(&late);
    bench.send(&dead);
    bench.run(600);
    assert_eq!(bench.ending(&late), [Ending::Expired]);
    assert_eq!(bench.ending(&dead), []);
    assert_eq!(bench.asked(), [(character(0), 1)]);
    let last = bench
        .apiary
        .script()
        .worked
        .iter()
        .map(|&(_, tick)| tick)
        .max();
    assert!(last.expect("it worked") < tick_at(current.deadline().before(MARGIN)));
}

#[test]
fn one_that_comes_again_does_not_start_again() {
    let mut bench = Bench::new(10, Faults::NONE);
    let done = bench.ask(ASK);
    bench.run(30);
    for wait in [20, 2400] {
        bench.run(wait);
        bench.send(&done);
        bench.run(20);
    }
    assert_eq!(bench.ending(&done), [Ending::Done]);
    assert_eq!(bench.asked(), [(character(0), 1)]);
}

#[test]
fn a_universe_with_a_bad_name_is_refused_at_start_up() {
    struct Loud;
    impl Universe for Loud {
        fn ability(&self, _: &EntityState) -> Option<Ability> {
            None
        }

        fn player(&self) -> KindId {
            KindId(1)
        }
        fn player_stance(&self, wished: StanceId) -> StanceId {
            wished
        }
        fn character(&self, seed: u64) -> Box<dyn Character> {
            Apiary::default().character(seed)
        }
        fn signs(&self, _: &EntityState) -> Signs {
            Signs::default()
        }
        fn topics(&self) -> &[&'static str] {
            &["intent"]
        }
    }
    let network = MemoryNetwork::new(0, Faults::NONE, START);
    let bus = network.world(Reader::Since(START), &[Filter::intentions()]);
    let simulation =
        Simulation::new(still_world(&[]), walker(), Tick(0)).inhabited(Box::new(Loud), 1);
    let refused = Link::new(bus, Vec::new(), &simulation).err();
    assert_eq!(refused, Some(InvalidName("intent".to_owned())));
}

#[test]
#[expect(
    clippy::print_stdout,
    reason = "the last line names the seed that fails"
)]
fn each_intention_gets_one_ending_on_a_bad_bus() {
    let faults = Faults {
        lost: 30,
        repeated: 30,
        longest_delay: 5,
    };
    let mut totals: BTreeMap<String, usize> = BTreeMap::new();
    for seed in 0..100 {
        println!("seed {seed}");
        let mut bench = Bench::new(seed, faults);
        let mut dice = Random(seed);
        let mut sent: Vec<Intention> = Vec::new();
        for _ in 0..600 {
            if dice.below(20) == 0 {
                let id = u128::try_from(sent.len()).expect("few") + 1;
                let order = Ask {
                    id,
                    module: ["keepers", "keepers", "gardeners", "gardeners", "strangers"]
                        [usize::from(dice.below(5))],
                    errand: if dice.below(8) == 0 { "guard" } else { "fetch" },
                    character: u64::from(dice.below(4)),
                    takes: [0.0, 1.0, 20.0, 200.0][usize::from(dice.below(4))],
                    lifetime: Duration::from_secs(16 + u64::from(dice.below(20))),
                };
                sent.push(order.intention(bench.now));
                bench.send(sent.last().expect("just pushed"));
            }
            if !sent.is_empty() && dice.below(30) == 0 {
                let again = usize::from(dice.below(u16::try_from(sent.len()).expect("few")));
                bench.send(&sent[again]);
            }
            bench.round();
        }
        bench.run(900);

        let mut asked: Vec<u128> = bench.asked().into_iter().map(|(_, id)| id).collect();
        let times = asked.len();
        asked.sort_unstable();
        asked.dedup();
        assert_eq!(asked.len(), times, "one started twice");
        let script = bench.apiary.script();
        for intention in &sent {
            let endings = bench.ending(intention);
            let id = intention.id.0;
            if intention.character.0 == character(3).0 {
                assert_eq!(endings, [], "intention {id} is for nobody");
                continue;
            }
            let [ending] = endings else {
                panic!("intention {id}: {endings:?}");
            };
            *totals.entry(format!("{ending:?}")).or_default() += 1;
            if *ending == Ending::Done {
                assert!(script.done.contains(&ErrandId(id)), "intention {id}");
            }
            let stops = tick_at(intention.deadline().before(MARGIN));
            assert!(
                script
                    .worked
                    .iter()
                    .all(|&(errand, tick)| errand != ErrandId(id) || tick < stops),
                "intention {id} was carried out too late"
            );
        }
    }
    println!("{totals:?}");
    for ending in ["Done", "Failed", "Expired"] {
        assert!(totals.get(ending).is_some_and(|&n| n > 100), "{totals:?}");
    }
}

/// Its zone dies just after it has given the character away, and `modules` are those of the next one.
fn next_zone(bench: &mut Bench, modules: Vec<Name>) {
    let errands = bench.link.leave(character(0));
    let bus = bench
        .network
        .world(Reader::Since(START), &[Filter::intentions()]);
    bench.link = Link::new(bus, modules, &bench.simulation).expect("good names");
    bench.link.come(character(0), errands);
}

/// `broken-silent-heir` of the model.
#[test]
fn the_next_zone_says_how_it_ended_if_the_one_before_could_not() {
    let mut bench = Bench::new(1, Faults::NONE);
    let sent = bench.ask(ASK);
    while bench.apiary.script().done.is_empty() {
        bench.round();
    }
    assert_eq!(bench.ending(&sent), []);
    next_zone(&mut bench, vec![name("keepers")]);
    bench.run(80 * 20);
    assert_eq!(bench.ending(&sent), [Ending::Done]);
    assert_eq!(bench.asked(), [(character(0), 1)]);
}

#[test]
fn a_zone_that_does_not_know_the_module_says_that_it_failed() {
    let mut bench = Bench::new(1, Faults::NONE);
    // It waits behind another one.
    bench.ask(Ask {
        module: "keepers",
        takes: 100.0,
        ..ASK
    });
    let sent = bench.ask(Ask {
        id: 2,
        module: "gardeners",
        ..ASK
    });
    bench.run(20);
    assert_eq!(bench.asked(), [(character(0), 1)]);
    next_zone(&mut bench, vec![name("keepers")]);
    bench.run(20);
    assert_eq!(bench.ending(&sent), [Ending::Failed]);
}
