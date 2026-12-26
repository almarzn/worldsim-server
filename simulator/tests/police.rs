#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use worldsim_bus::{Faults, MemoryNetwork, MemoryWorldBus, Reader, WorldBus};
use worldsim_core::{EntityId, EntityState, Shots, StanceId, Tick, Universe, Vec3, Wish};
use worldsim_urban_police::{Level, Police};
use worldsim_urban_rules::{ERRANDS, KINDS, STANCES, TOPICS, Urban};
use worldsim_world_messages::{
    CharacterId, Ending, Filter, IntentionId, Name, Timestamp, WorldMessage, WorldNews,
};
use worldsim_zone_server::{Blow, Body, Input, Link, Simulation, load_world};

const TICK: Duration = Duration::from_millis(50);
const SECOND: u64 = 20;
const SUSPECT: EntityId = EntityId(1);
const HONEST: Faults = Faults {
    lost: 0,
    repeated: 0,
    longest_delay: 1,
};

fn stance(name: &str) -> StanceId {
    let at = STANCES.iter().position(|&stance| stance == name).unwrap();
    StanceId(u16::try_from(at).unwrap())
}

fn is(state: &EntityState, kind: &str) -> bool {
    KINDS[usize::from(state.kind.0)] == kind
}

struct Town {
    network: MemoryNetwork,
    simulation: Simulation,
    link: Link<MemoryWorldBus>,
    police: Option<(Police, MemoryWorldBus)>,
    ear: MemoryWorldBus,
    sent: BTreeMap<IntentionId, CharacterId>,
    ended: Vec<(IntentionId, Ending)>,
    caught: usize,
    clock: Timestamp,
    sequence: u32,
}

impl Town {
    fn new(patrol: u8, faults: Faults) -> Self {
        let clock = Timestamp(1_800_000_000_000);
        let network = MemoryNetwork::new(5, faults, clock);
        let body = Body::new(0.4, 1.8, 4.0).unwrap();
        let world = load_world("test", body).unwrap();
        let universe = Box::new(Urban::new().unwrap().patrolled(patrol));
        let mut simulation =
            Simulation::new(world, body, Tick(clock.0 / 50)).inhabited(universe, 150);
        let bus = network.world(Reader::Since(clock), &[Filter::intentions()]);
        let modules = vec![Name::new("police").unwrap()];
        let link = Link::new(bus, modules, &simulation).unwrap();
        let ear = network.world(Reader::Since(clock), &Police::filters());
        let input = Input {
            entity: SUSPECT,
            connection: 1,
            sequence: 0,
            seen: simulation.tick(),
            wish: Wish::STAY,
            shots: Shots::default(),
            board: None,
            motion: None,
        };
        simulation.enter(&input, Vec3::default());
        let mut town = Self {
            network,
            simulation,
            link,
            police: None,
            ear,
            sent: BTreeMap::new(),
            ended: Vec::new(),
            caught: 0,
            clock,
            sequence: 0,
        };
        town.start_police();
        town
    }

    fn start_police(&mut self) {
        let since = self.clock.before(Police::REMEMBERS);
        let bus = self.network.world(Reader::Since(since), &Police::filters());
        self.police = Some((Police::new(self.clock), bus));
    }

    fn tick(&mut self, wish: Wish) {
        self.clock = self.clock.after(TICK);
        self.network.advance(self.clock);
        self.sequence += 1;
        let input = Input {
            entity: SUSPECT,
            connection: 1,
            sequence: self.sequence,
            seen: self.simulation.tick(),
            wish,
            shots: Shots::default(),
            board: None,
            motion: None,
        };
        self.link.before(&mut self.simulation, self.clock);
        self.simulation.step(Tick(self.clock.0 / 50), &[input]);
        self.link.after(&mut self.simulation, self.clock);
        if let Some((police, bus)) = &mut self.police {
            police.run(bus, self.clock);
        }
        while let Some(news) = self.ear.receive() {
            if let WorldNews::Message { delivery, message } = news {
                match message {
                    WorldMessage::Intention(intention) => {
                        self.sent.insert(intention.id, intention.character);
                    }
                    WorldMessage::Outcome(outcome) => {
                        self.ended.push((outcome.intention, outcome.ending));
                    }
                    WorldMessage::Event(event) => {
                        let name = event.event_type.name().as_str();
                        self.caught += usize::from(name == "suspect_caught");
                    }
                }
                self.ear.acknowledge(delivery);
            }
        }
    }

    fn states(&self) -> impl Iterator<Item = EntityState> + '_ {
        self.simulation.walkers().map(|walker| walker.state)
    }

    fn officers(&self) -> impl Iterator<Item = EntityState> + '_ {
        self.states().filter(|state| is(state, "officer"))
    }

    fn busy(&self) -> usize {
        self.officers()
            .filter(|officer| officer.stance != StanceId::default())
            .count()
    }

    fn level(&self) -> Option<Level> {
        let (police, _) = self.police.as_ref()?;
        police.cases().map(|case| case.level).max()
    }

    fn until(&mut self, seconds: u64, wish: Wish, done: impl Fn(&Self) -> bool) -> bool {
        for _ in 0..seconds * SECOND {
            if done(self) {
                return true;
            }
            self.tick(wish);
        }
        done(self)
    }

    fn everyone_is_calm_again(&mut self) {
        assert!(self.until(300, Wish::STAY, |town| town.level().is_none()));
        let over = |town: &Self| town.busy() == 0;
        assert!(self.until(60, Wish::STAY, over), "{} busy", self.busy());
        self.until(5, Wish::STAY, |_| false);
        let ended: BTreeSet<IntentionId> = self.ended.iter().map(|(id, _)| *id).collect();
        assert_eq!(ended, self.sent.keys().copied().collect());
        let distinct: BTreeSet<_> = self
            .ended
            .iter()
            .map(|(id, end)| (*id, format!("{end:?}")))
            .collect();
        assert_eq!(distinct.len(), ended.len(), "two ends for one errand");
    }
}

fn armed() -> Wish {
    Wish::STAY.with_stance(stance("armed"))
}

#[test]
fn the_universe_and_the_module_use_the_same_names() {
    let topics = TOPICS.map(|name| format!("world.{name}.*"));
    let heard: Vec<String> = Police::filters().iter().map(Filter::subject).collect();
    assert_eq!(heard[..TOPICS.len()], topics);
    assert_eq!(ERRANDS, ["search"]);
    assert_eq!(Urban::new().unwrap().errands(), ERRANDS);
}

#[test]
fn a_weapon_brings_the_police_and_the_town_calms_down() {
    for faults in [
        HONEST,
        Faults {
            lost: 20,
            repeated: 20,
            longest_delay: 5,
        },
    ] {
        let mut town = Town::new(8, faults);
        let officers = town.officers().count();
        assert!((6..=20).contains(&officers), "{officers} officers");
        town.until(10, Wish::STAY, |_| false);
        assert_eq!(
            (town.busy(), town.sent.len()),
            (0, 0),
            "nothing happened yet"
        );
        town.until(4, armed(), |_| false);
        assert!(town.until(40, Wish::STAY, |town| town.level().is_some()));
        assert!(town.until(10, Wish::STAY, |town| town.busy() > 0));
        town.everyone_is_calm_again();
        assert!(!town.sent.is_empty());
        let known: BTreeSet<u64> = town.officers().map(|officer| officer.id.0).collect();
        assert!(town.sent.values().all(|to| known.contains(&to.0)));
    }
}

#[test]
fn a_crime_that_goes_on_brings_more_officers() {
    let mut town = Town::new(20, HONEST);
    let hunted = |town: &Town| town.level() == Some(Level::Manhunt);
    assert!(town.until(120, armed(), hunted));
    assert!(
        town.until(10, armed(), |town| town.busy() >= 8),
        "{} busy",
        town.busy()
    );
    town.everyone_is_calm_again();
}

#[test]
fn a_town_without_officers_opens_cases_and_sends_nobody() {
    let mut town = Town::new(0, HONEST);
    town.until(4, armed(), |_| false);
    assert!(town.until(60, Wish::STAY, |town| town.level() == Some(Level::Reported)));
    town.everyone_is_calm_again();
    assert!(town.sent.is_empty());
}

#[test]
fn the_town_goes_on_when_the_module_dies() {
    let mut town = Town::new(20, HONEST);
    town.until(4, armed(), |_| false);
    assert!(town.until(60, Wish::STAY, |town| !town.sent.is_empty()));
    town.police = None;
    town.until(35, Wish::STAY, |_| false);
    assert_eq!(town.busy(), 0);
    town.start_police();
    let before = town.sent.len();
    assert!(town.until(120, armed(), |town| town.sent.len() > before));
    town.everyone_is_calm_again();
}

fn caught_after_four_seconds(patrol: u8) -> Town {
    let mut town = Town::new(patrol, HONEST);
    town.until(10, Wish::STAY, |_| false);
    town.until(4, armed(), |_| false);
    assert!(town.until(120, Wish::STAY, |town| town.caught > 0));
    town.tick(Wish::STAY);
    assert_eq!(town.level(), None);
    town
}

#[test]
fn a_caught_suspect_who_walks_away_is_left_alone() {
    for (east, north) in [(0.9, 0.4), (-0.4, 0.9), (-0.9, -0.4), (0.4, -0.9)] {
        let mut town = caught_after_four_seconds(8);
        let walk = Wish::new(east, north).unwrap();
        assert!(!town.until(25, walk, |town| town.level().is_some()));
        assert!(!town.until(60, Wish::STAY, |town| town.level().is_some()));
    }
}

#[test]
fn a_weapon_drawn_again_after_a_catch_brings_the_police_back() {
    let mut town = caught_after_four_seconds(20);
    town.until(1, Wish::STAY, |_| false);
    let sent = town.sent.len();
    let back = |town: &Town| town.level().is_some() && town.sent.len() > sent;
    assert!(town.until(5, armed(), back));
}

#[test]
fn a_caught_suspect_who_hurts_an_officer_without_a_weapon_brings_the_police_back() {
    let mut town = caught_after_four_seconds(20);
    town.until(1, Wish::STAY, |_| false);
    let sent = town.sent.len();
    let target = town.officers().next().unwrap().id;
    // As a driver who runs into them.
    town.simulation.strike(&[Blow {
        by: SUSPECT,
        target,
        harm: 34,
    }]);
    let back = |town: &Town| town.level().is_some() && town.sent.len() > sent;
    assert!(town.until(10, Wish::STAY, back));
}

#[test]
fn another_officer_takes_over_from_one_who_is_killed() {
    let mut town = Town::new(20, HONEST);
    assert!(town.until(30, armed(), |town| !town.sent.is_empty() && town.busy() > 0));
    let victims: BTreeSet<CharacterId> = town.sent.values().copied().collect();
    let blows: Vec<Blow> = victims
        .iter()
        .map(|officer| Blow {
            by: SUSPECT,
            target: EntityId(officer.0),
            harm: 100,
        })
        .collect();
    town.simulation.strike(&blows);
    let sent = town.sent.len();
    let others = |town: &Town| {
        let mut sent = town.sent.values();
        sent.any(|officer| !victims.contains(officer))
    };
    assert!(town.until(60, armed(), others), "{sent} sent");
    assert!(town.until(300, Wish::STAY, |town| town.level().is_none()));
    assert!(town.until(60, Wish::STAY, |town| town.busy() == 0));
}
