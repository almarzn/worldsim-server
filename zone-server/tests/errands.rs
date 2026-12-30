//! Characters that change zone while they do what a module asked, on a bus that loses, repeats and delays messages, with
//! servers that die (`proofs/intention`).

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a made-up world that is wrong fails the test"
)]

mod common;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use common::{Random, still_world};
use worldsim_bus::{Faults, MemoryNetwork, MemoryWorldBus, MemoryZoneBus, Place, Reader, WorldBus};
use worldsim_core::{
    Ability, Character, EntityId, EntityState, Errand, ErrandId, ErrandKind, Go, KindId, LookId,
    Order, Record, Sense, Shots, Signs, StanceId, Tick, Universe, Vec3, Wish, Word, ZoneId,
};
use worldsim_snapshots::{MemorySnapshots, MemoryStore, Question, Store};
use worldsim_world_messages::{
    CharacterId, Ending, Filter, Intention, IntentionId, IntentionType, Lifetime, MARGIN, Name,
    Position, Sighting, Timestamp, WorldMessage, WorldNews,
};
use worldsim_zone_server::{
    Body, Border, FIRST_CHARACTER, Input, Kernel, Link, Simulation, asked_since,
};
use worldsim_zones::ZoneLayout;

const WEST: ZoneId = ZoneId(0);
const EAST: ZoneId = ZoneId(1);
const PLAYER: EntityId = EntityId(1);
const START: Timestamp = Timestamp(1_000_000_000_000);
const ROUND: Duration = Duration::from_millis(50);
const SECOND: u32 = 20;
const BAD: Faults = Faults {
    lost: 20,
    repeated: 20,
    longest_delay: 4,
};

/// The line goes from south to north through the origin.
struct Halves;

impl ZoneLayout for Halves {
    fn owner(&self, position: Vec3) -> ZoneId {
        if position.x < 0.0 { WEST } else { EAST }
    }

    fn neighbors(&self, zone: ZoneId) -> Vec<ZoneId> {
        vec![if zone == WEST { EAST } else { WEST }]
    }
}

/// What everyone did, in every zone.
#[derive(Default)]
struct Diary {
    asked: Vec<ErrandId>,
    worked: Vec<(ErrandId, Tick)>,
    done: BTreeSet<ErrandId>,
    /// Those that went on in another zone.
    carried: BTreeSet<ErrandId>,
}

/// Its characters pace to and fro over the line, and work for as many thoughts as an errand has meters.
#[derive(Clone, Default)]
struct Couriers(Arc<Mutex<Diary>>);

impl Couriers {
    fn diary(&self) -> MutexGuard<'_, Diary> {
        self.0.lock().expect("one thread")
    }
}

struct Courier {
    diary: Couriers,
    goes_east: bool,
    /// Its ID, how many thoughts are left, and when it must stop.
    errand: Option<(ErrandId, u64, Tick)>,
    words: Vec<Word>,
}

impl Universe for Couriers {
    fn player(&self) -> KindId {
        KindId(1)
    }

    fn player_stance(&self, wished: StanceId) -> StanceId {
        wished
    }

    fn ability(&self, _: &EntityState) -> Option<Ability> {
        None
    }

    fn character(&self, seed: u64) -> Box<dyn Character> {
        Box::new(Courier {
            diary: self.clone(),
            goes_east: seed.is_multiple_of(2),
            errand: None,
            words: Vec::new(),
        })
    }

    fn signs(&self, _: &EntityState) -> Signs {
        Signs::default()
    }

    fn errands(&self) -> &[&'static str] {
        &["fetch", "guard"]
    }

    fn resume(&self, _: u64, saved: &Record) -> Box<dyn Character> {
        let get = |field| saved.get::<u64>(field);
        let errand = get(2).map(|high| {
            let low = get(3).expect("the rest of the ID");
            let id = ErrandId(u128::from(high) << 64 | u128::from(low));
            self.diary().carried.insert(id);
            (id, get(4).expect("work"), Tick(get(5).expect("an end")))
        });
        Box::new(Courier {
            diary: self.clone(),
            goes_east: get(1) == Some(1),
            errand,
            words: Vec::new(),
        })
    }
}

impl Character for Courier {
    fn kind(&self) -> KindId {
        KindId(2)
    }

    #[expect(clippy::cast_possible_truncation, reason = "half of the ID")]
    fn save(&self, _: Tick) -> Record {
        let record = Record::default().with(1, &u64::from(self.goes_east));
        let Some((id, left, until)) = self.errand else {
            return record;
        };
        record
            .with(2, &((id.0 >> 64) as u64))
            .with(3, &(id.0 as u64))
            .with(4, &left)
            .with(5, &until.0)
    }

    fn notice(&mut self, _: Tick, _: &EntityState, _: &EntityState, _: Sense) {}

    fn think(&mut self, now: Tick, own: &EntityState) -> Order {
        if own.position.x.abs() > 110.0 {
            self.goes_east = own.position.x < 0.0;
        }
        self.errand = self.errand.filter(|&(_, _, until)| now < until);
        if let Some((id, left, _)) = &mut self.errand {
            let mut diary = self.diary.diary();
            diary.worked.push((*id, now));
            *left -= 1;
            if *left == 0 {
                diary.done.insert(*id);
                let errand = *id;
                self.words.push(Word::Ended { errand, done: true });
                drop(diary);
                self.errand = None;
            }
        }
        let x = if self.goes_east { 120.0 } else { -120.0 };
        Order {
            go: Go::To {
                goal: Vec3::new(x, own.position.y, 0.0),
                near: 1.0,
            },
            speed: 20.0,
            stance: StanceId(0),
            wary: true,
        }
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a small whole number"
    )]
    fn ask(&mut self, _: Tick, errand: &Errand) -> bool {
        self.diary.diary().asked.push(errand.id);
        if errand.kind == ErrandKind(1) {
            return false;
        }
        self.errand = Some((errand.id, errand.radius as u64, errand.until));
        true
    }

    fn tell(&mut self) -> Option<Word> {
        self.words.pop()
    }
}

struct Zone {
    border: Border<MemoryZoneBus, MemoryStore>,
    kernel: Simulation,
    link: Link<MemoryWorldBus>,
}

struct Game {
    now: Timestamp,
    /// How far the clock of the east is ahead.
    ahead: Duration,
    /// The modules that the east knows.
    modules_of_the_east: Vec<Name>,
    bus: MemoryNetwork,
    snapshots: MemorySnapshots,
    couriers: Couriers,
    zones: [Option<Zone>; 2],
    servers: u32,
    module: MemoryWorldBus,
    witness: MemoryWorldBus,
    endings: BTreeMap<IntentionId, Vec<Ending>>,
}

fn runner() -> Body {
    Body::new(0.4, 1.8, 40.0).expect("a body")
}

fn name(name: &str) -> Name {
    Name::new(name).expect("a name")
}

fn tick_at(clock: Timestamp) -> Tick {
    Tick(clock.0 / 50)
}

impl Game {
    fn new(seed: u64, faults: Faults) -> Self {
        let bus = MemoryNetwork::new(seed, faults, START);
        let mut game = Self {
            now: START,
            ahead: Duration::ZERO,
            modules_of_the_east: vec![name("keepers"), name("gardeners")],
            snapshots: MemorySnapshots::default(),
            couriers: Couriers::default(),
            zones: [None, None],
            servers: 0,
            module: bus.world(Reader::Since(START), &[]),
            witness: bus.world(Reader::Since(START), &[Filter::outcomes()]),
            bus,
            endings: BTreeMap::new(),
        };
        // Without a player, those that a zone did not make itself go.
        let mut nowhere = Simulation::new(still_world(&[]), runner(), tick_at(START));
        nowhere.enter(&game.input(), Vec3::new(-20.0, 0.0, 0.0));
        let record = worldsim_snapshots::Record {
            zone: WEST,
            epoch: worldsim_snapshots::Epoch::FIRST,
            state: nowhere.traveller(PLAYER).expect("it is there").encode(),
        };
        let mut store = game.snapshots.store();
        let entity = PLAYER;
        store.ask(Question::Take { entity, record });
        game.snapshots.advance(Duration::ZERO);
        game.start(WEST);
        game.start(EAST);
        game
    }

    fn start(&mut self, zone: ZoneId) {
        let bus = self.bus.zone(Place::Zone(zone));
        let store = self.snapshots.store();
        let border = Border::new(zone, Box::new(Halves), Vec3::default(), bus, store);
        let mut world = still_world(&[]);
        world.start = Vec3::new(if zone == WEST { -20.0 } else { 20.0 }, 0.0, 0.0);
        self.servers += 1;
        let kernel = Simulation::new(world, runner(), tick_at(self.now))
            .numbered(self.servers)
            .inhabited_where(Box::new(self.couriers.clone()), 3, move |at| {
                Halves.owner(at) == zone
            });
        let since = Reader::Since(asked_since(self.now));
        let bus = self.bus.world(since, &[Filter::intentions()]);
        let modules = if zone == EAST {
            self.modules_of_the_east.clone()
        } else {
            vec![name("keepers"), name("gardeners")]
        };
        let link = Link::new(bus, modules, &kernel).expect("good names");
        self.zones[zone.0 as usize] = Some(Zone {
            border,
            kernel,
            link,
        });
    }

    fn input(&self) -> Input {
        Input {
            entity: PLAYER,
            connection: 1,
            sequence: u32::try_from((self.now.0 - START.0) / 50).expect("a short game"),
            seen: tick_at(self.now),
            wish: Wish::STAY,
            shots: Shots::NONE,
            board: None,
            motion: None,
        }
    }

    /// In the order of the program.
    fn round(&mut self) {
        let input = self.input();
        self.now = self.now.after(ROUND);
        self.bus.advance(self.now);
        self.snapshots
            .advance(Duration::from_millis(self.now.0 - START.0));
        let tick = tick_at(self.now);
        let clocks = [self.now, self.now.after(self.ahead)];
        for (zone, now) in self.zones.iter_mut().zip(clocks) {
            let Some(zone) = zone else {
                continue;
            };
            let Zone {
                border,
                kernel,
                link,
            } = zone;
            link.before(kernel, now);
            border.before(kernel, tick, &mut vec![input]);
            for (character, errands) in border.take_errands() {
                link.come(character, errands);
            }
            Kernel::step(kernel, tick, &[input]);
            link.after(kernel, now);
            border.after_with(kernel, |character| link.leave(character));
        }
        while let Some(news) = self.witness.receive() {
            if let WorldNews::Message { delivery, message } = news {
                if let WorldMessage::Outcome(outcome) = message {
                    // The bus can give a message twice.
                    let endings = self.endings.entry(outcome.intention).or_default();
                    if !endings.contains(&outcome.ending) {
                        endings.push(outcome.ending);
                    }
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

    /// Each character that is in a zone.
    fn here(&self) -> BTreeSet<EntityId> {
        let walkers = self.zones.iter().flatten().flat_map(|zone| {
            let walkers = zone.kernel.walkers();
            walkers
                .map(|walker| walker.state.id)
                .filter(|id| id.0 >= FIRST_CHARACTER)
        });
        walkers.collect()
    }

    fn send(&mut self, intention: &Intention) {
        let message = WorldMessage::Intention(intention.clone());
        self.module.publish(&message).expect("small");
    }

    /// What `module` wants `character` to do for `takes` thoughts.
    fn intention(
        &self,
        id: u128,
        (module, kind): (&str, &str),
        character: EntityId,
        (takes, lifetime): (f32, u64),
    ) -> Intention {
        let sighting = Sighting {
            kind: 1,
            stance: 0,
            look: LookId::default().0,
            position: Position::new(0.0, 0.0, 0.0).expect("a place"),
            heading: 0.0,
            seen_at: self.now,
        };
        Intention {
            // Both halves of the ID matter.
            id: IntentionId(id << 64 | id),
            module: name(module),
            intention_type: IntentionType {
                name: name(kind),
                lifetime: Lifetime::new(Duration::from_secs(lifetime)).expect("long enough"),
            },
            about: name("parcel"),
            character: CharacterId(character.0),
            sent_at: self.now,
            body: worldsim_world_messages::Errand {
                sighting,
                radius: takes,
            }
            .encode(),
        }
    }

    fn ending(&self, intention: &Intention) -> &[Ending] {
        self.endings.get(&intention.id).map_or(&[], Vec::as_slice)
    }

    /// Sends intentions for `rounds`, and waits until all of them are over. `each` runs before every round.
    fn send_many(
        &mut self,
        dice: &mut Random,
        rounds: u32,
        mut each: impl FnMut(&mut Self, u32),
    ) -> Vec<Intention> {
        let mut sent: Vec<Intention> = Vec::new();
        for round in 0..rounds {
            each(self, round);
            if dice.below(12) == 0 {
                let everyone: Vec<EntityId> = self.here().into_iter().collect();
                let count = u16::try_from(everyone.len()).expect("few");
                if count > 0 {
                    let to = everyone[usize::from(dice.below(count))];
                    let module = ["keepers", "keepers", "gardeners", "strangers"]
                        [usize::from(dice.below(4))];
                    let kind = if dice.below(8) == 0 { "guard" } else { "fetch" };
                    let takes = [1.0, 40.0, 200.0, 400.0][usize::from(dice.below(4))];
                    let lifetime = 16 + u64::from(dice.below(25));
                    let id = u128::try_from(sent.len()).expect("few") + 1;
                    sent.push(self.intention(id, (module, kind), to, (takes, lifetime)));
                    self.send(sent.last().expect("just pushed"));
                }
            }
            if !sent.is_empty() && dice.below(20) == 0 {
                let again = usize::from(dice.below(u16::try_from(sent.len()).expect("few")));
                self.send(&sent[again].clone());
            }
            self.round();
        }
        self.run(60 * SECOND);
        sent
    }

    /// What must hold even when servers die.
    fn check(&self, sent: &[Intention]) {
        let diary = self.couriers.diary();
        let mut asked = diary.asked.clone();
        asked.sort_unstable_by_key(|errand| errand.0);
        asked.dedup();
        assert_eq!(asked.len(), diary.asked.len(), "one started twice");
        let mut last: BTreeMap<u128, Tick> = BTreeMap::new();
        for &(errand, tick) in &diary.worked {
            let last = last.entry(errand.0).or_insert(tick);
            *last = tick.max(*last);
        }
        for intention in sent {
            let id = intention.id.0;
            let endings = self.ending(intention);
            assert!(endings.len() <= 1, "{id:x}: {endings:?}");
            let done = diary.done.contains(&ErrandId(id));
            assert!(done || endings != [Ending::Done], "{id:x} is not done");
            let stops = tick_at(intention.deadline().before(MARGIN));
            let last = last.get(&id).copied().unwrap_or_default();
            // It goes on with one that a newer one replaced, if it refuses the newer one. So one that failed can be done.
            assert!(!done || endings != [Ending::Expired], "{id:x} is done");
            assert!(last < stops, "{id:x} was carried out too late");
        }
    }
}

#[test]
#[expect(
    clippy::print_stdout,
    reason = "the last line names the seed that fails"
)]
fn each_errand_has_one_ending_while_characters_change_zone() {
    let mut totals: BTreeMap<String, usize> = BTreeMap::new();
    let mut elsewhere = 0;
    for seed in 0..12 {
        println!("seed {seed}");
        let mut game = Game::new(seed, BAD);
        game.run(SECOND);
        let sent = game.send_many(&mut Random(seed), 60 * SECOND, |_, _| {});
        game.check(&sent);
        for intention in &sent {
            let [ending] = game.ending(intention) else {
                panic!("{:x}: {:?}", intention.id.0, game.ending(intention));
            };
            *totals.entry(format!("{ending:?}")).or_default() += 1;
        }
        let diary = game.couriers.diary();
        elsewhere += diary.carried.intersection(&diary.done).count();
    }
    println!("{totals:?}, {elsewhere} done in another zone than where they began");
    assert_eq!(totals.len(), 3);
    assert!(elsewhere > 20, "{elsewhere}");
}

#[test]
#[expect(
    clippy::print_stdout,
    reason = "the last line names the seed that fails"
)]
fn a_server_that_dies_makes_no_errand_start_twice() {
    for seed in 0..12 {
        println!("seed {seed}");
        let mut game = Game::new(seed, BAD);
        let sent = game.send_many(&mut Random(seed), 60 * SECOND, |game, round| {
            if round % (170 + u32::try_from(seed).expect("small") * 13) == 169 {
                let zone = if round % 2 == 0 { WEST } else { EAST };
                game.zones[zone.0 as usize] = None;
                game.start(zone);
            }
        });
        game.check(&sent);
    }
}

/// `broken-read-once` of the model.
#[test]
fn a_new_server_hears_of_what_was_asked_of_one_on_its_way() {
    let mut game = Game::new(1, Faults::NONE);
    game.run(SECOND);
    game.zones[EAST.0 as usize] = None;
    let west = game.here();
    let gone = loop {
        game.round();
        let here = game.here();
        if let Some(gone) = west.difference(&here).next() {
            break *gone;
        }
    };
    let sent = game.intention(1, ("keepers", "fetch"), gone, (10.0, 60));
    game.send(&sent);
    game.run(2 * SECOND);
    game.start(EAST);
    game.run(5 * SECOND);
    assert_eq!(game.ending(&sent), [Ending::Done]);
}

/// The bus takes no message above 1 MiB, and what a character was asked goes in one with it.
#[test]
fn large_intentions_do_not_keep_a_character_from_the_next_zone() {
    let mut game = Game::new(1, Faults::NONE);
    game.run(SECOND);
    let who = *game.here().first().expect("someone");
    let mut sent = Vec::new();
    for (id, module, takes) in [(1, "keepers", 60.0), (2, "gardeners", 10.0)] {
        let mut intention = game.intention(id, (module, "fetch"), who, (takes, 60));
        // A field of 600,000 bytes that this version does not know.
        intention.body.extend([0x7a, 0xc0, 0xcf, 0x24]);
        intention.body.extend(vec![0; 600_000]);
        game.send(&intention);
        sent.push(intention);
    }
    game.run(40 * SECOND);
    assert!(
        game.couriers
            .diary()
            .carried
            .contains(&ErrandId(sent[0].id.0))
    );
    assert!(game.here().contains(&who));
    for intention in &sent {
        assert_eq!(game.ending(intention), [Ending::Done]);
    }
}

/// `broken-expired-at-work` of the model.
#[test]
fn a_zone_whose_clock_is_ahead_lets_a_character_finish() {
    let mut across = 0;
    for lifetime in 20..46 {
        let mut game = Game::new(1, Faults::NONE);
        game.ahead = Duration::from_secs(4);
        game.run(SECOND);
        let who = *game.here().first().expect("someone");
        // It thinks 5 times per second, so this ends in the last seconds.
        let takes = f32::from(u8::try_from(5 * (lifetime - 16)).expect("small"));
        let sent = game.intention(1, ("keepers", "fetch"), who, (takes, lifetime));
        game.send(&sent);
        game.run(60 * SECOND);
        let done = !game.couriers.diary().done.is_empty();
        let ending = if done { Ending::Done } else { Ending::Expired };
        assert_eq!(game.ending(&sent), [ending], "{lifetime} s");
        across += usize::from(done && !game.couriers.diary().carried.is_empty());
    }
    assert!(across > 5, "{across}");
}

#[test]
fn a_zone_that_does_not_know_the_module_says_nothing_of_what_goes_on() {
    let mut game = Game::new(1, Faults::NONE);
    game.modules_of_the_east = vec![name("gardeners")];
    game.zones[EAST.0 as usize] = None;
    game.run(SECOND);
    let who = *game.here().first().expect("someone");
    game.start(EAST);
    let sent = game.intention(1, ("keepers", "fetch"), who, (60.0, 60));
    game.send(&sent);
    game.run(70 * SECOND);
    let id = ErrandId(sent.id.0);
    assert!(game.couriers.diary().carried.contains(&id));
    assert!(game.couriers.diary().done.contains(&id));
    assert_eq!(game.ending(&sent), []);
}

#[test]
fn a_character_that_is_asked_too_much_still_changes_zone() {
    let mut game = Game::new(1, Faults::NONE);
    game.run(SECOND);
    let who = *game.here().first().expect("someone");
    let mut sent = Vec::new();
    for id in 1..=9000 {
        let mut intention = game.intention(id, ("keepers", "fetch"), who, (10.0, 600));
        intention.about = name(&"a".repeat(Name::MAX_LEN));
        game.send(&intention);
        sent.push(intention);
        if id % 100 == 0 {
            game.round();
        }
    }
    game.run(60 * SECOND);
    assert!(game.here().contains(&who));
    let ended = sent.iter().filter(|it| !game.ending(it).is_empty());
    assert_eq!(ended.count(), 1000);
    assert!(!game.couriers.diary().done.is_empty());
}
