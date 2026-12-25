//! The police, and what it hears from the rest of the world.

use std::{collections::BTreeMap, time::Duration};

use worldsim_bus::{Faults, MemoryNetwork, MemoryWorldBus, Reader, WorldBus};
use worldsim_urban_police::{Case, Police};
use worldsim_world_messages::{
    CharacterId, Delivery, Ending, Errand, Event, EventId, EventType, Filter, Intention,
    IntentionId, Name, Outcome, Position, Report, Sighting, Ticket, Timestamp, TooLarge,
    WorldMessage, WorldNews,
};

pub const ROUND: Duration = Duration::from_millis(100);
pub const START: Timestamp = Timestamp(1_000_000);
/// Between two words of an officer on patrol.
const PATROL_EVERY: Duration = Duration::from_secs(10);
/// Officers are numbered from 1, the citizen who calls is this one.
const CITIZEN: u64 = 1000;

pub fn at(x: f32, y: f32) -> Position {
    Position::new(x, y, 0.0).unwrap()
}

fn name(name: &str) -> Name {
    Name::new(name).unwrap()
}

/// The bus as the police sees it, with what it said.
pub struct Spy {
    bus: MemoryWorldBus,
    /// Never tells that it has caught up, so whoever reads it never sends anything.
    mute: bool,
    caught_up: bool,
    pub published: Vec<Intention>,
}

impl Spy {
    pub fn new(network: &MemoryNetwork, now: Timestamp, mute: bool) -> Self {
        let since = now.before(Police::REMEMBERS);
        Self {
            bus: network.world(Reader::Since(since), &Police::filters()),
            mute,
            caught_up: false,
            published: Vec::new(),
        }
    }
}

impl WorldBus for Spy {
    fn publish(&mut self, message: &WorldMessage) -> Result<Ticket, TooLarge> {
        assert!(self.caught_up, "sent before catching up: {message:?}");
        match message {
            WorldMessage::Intention(intention) => self.published.push(intention.clone()),
            WorldMessage::Event(_) | WorldMessage::Outcome(_) => {
                panic!("the police only sends intentions, not {message:?}")
            }
        }
        self.bus.publish(message)
    }

    fn receive(&mut self) -> Option<WorldNews> {
        loop {
            let news = self.bus.receive()?;
            if matches!(news, WorldNews::CaughtUp(_)) {
                if self.mute {
                    continue;
                }
                self.caught_up = true;
            }
            return Some(news);
        }
    }

    fn acknowledge(&mut self, delivery: Delivery) {
        self.bus.acknowledge(delivery);
    }

    fn catch_up(&mut self, now: Timestamp) {
        self.bus.catch_up(now);
    }
}

pub struct Town {
    pub now: Timestamp,
    pub network: MemoryNetwork,
    pub police: Police,
    pub bus: Spy,
    /// What the police of earlier instances said.
    said_before: Vec<Intention>,
    /// The zone server: it reads the intentions and publishes what happens.
    zone: MemoryWorldBus,
    /// The intentions that reached the zone, each once.
    pub arrived: BTreeMap<IntentionId, Intention>,
    /// Those that arrived in the last step.
    pub fresh: Vec<Intention>,
    /// Officers who say that they are on patrol, where, and when next.
    patrols: BTreeMap<u64, (Position, Timestamp)>,
    last_event: u128,
}

impl Town {
    /// A town whose police has caught up.
    pub fn new() -> Self {
        let mut town = Self::with(0, Faults::NONE);
        town.wait(1);
        town
    }

    pub fn with(seed: u64, faults: Faults) -> Self {
        let network = MemoryNetwork::new(seed, faults, START);
        Self {
            now: START,
            police: Police::new(START),
            bus: Spy::new(&network, START, false),
            said_before: Vec::new(),
            zone: network.world(Reader::Since(START), &[Filter::intentions()]),
            network,
            arrived: BTreeMap::new(),
            fresh: Vec::new(),
            patrols: BTreeMap::new(),
            last_event: 0,
        }
    }

    pub fn step(&mut self) {
        let due: Vec<(u64, Position)> = self
            .patrols
            .iter_mut()
            .filter(|(_, (_, next))| *next <= self.now)
            .map(|(&officer, (position, next))| {
                *next = self.now.after(PATROL_EVERY);
                (officer, *position)
            })
            .collect();
        for (officer, position) in due {
            self.event("on_patrol", officer, position, None);
        }
        self.network.advance(self.now);
        self.police.run(&mut self.bus, self.now);
        self.fresh.clear();
        while let Some(news) = self.zone.receive() {
            if let WorldNews::Message { delivery, message } = news {
                if let WorldMessage::Intention(intention) = message
                    && self
                        .arrived
                        .insert(intention.id, intention.clone())
                        .is_none()
                {
                    self.fresh.push(intention);
                }
                self.zone.acknowledge(delivery);
            }
        }
        self.now = self.now.after(ROUND);
    }

    pub fn wait(&mut self, seconds: u64) {
        for _ in 0..seconds * 10 {
            self.step();
        }
    }

    /// The police dies, and a new instance starts.
    pub fn restart(&mut self) {
        self.said_before.append(&mut self.bus.published);
        self.police = Police::new(self.now);
        self.bus = Spy::new(&self.network, self.now, false);
    }

    /// Everything that every instance of the police sent, in order.
    pub fn said(&self) -> impl Iterator<Item = &Intention> {
        self.said_before.iter().chain(&self.bus.published)
    }

    pub fn sent_to(&self, officer: u64) -> Vec<&Intention> {
        self.said()
            .filter(|intention| intention.character == CharacterId(officer))
            .collect()
    }

    /// Every officer who was ever sent, by ID.
    pub fn sent_officers(&self) -> Vec<u64> {
        let mut officers: Vec<u64> = self.said().map(|i| i.character.0).collect();
        officers.sort_unstable();
        officers.dedup();
        officers
    }

    pub fn cases(&self) -> Vec<Case> {
        self.police.cases().cloned().collect()
    }

    pub fn patrol(&mut self, officer: u64, position: Position) {
        self.patrols.insert(officer, (position, self.now));
    }

    /// It says nothing more.
    pub fn silence(&mut self, officer: u64) {
        self.patrols.remove(&officer);
    }

    pub fn sighting(&self, look: u16, position: Position) -> Sighting {
        Sighting {
            kind: 0,
            stance: 0,
            look,
            position,
            heading: 0.0,
            seen_at: self.now,
        }
    }

    pub fn event(
        &mut self,
        topic: &str,
        character: u64,
        position: Position,
        sighting: Option<Sighting>,
    ) -> Event {
        self.last_event += 1;
        let report = Report {
            character: CharacterId(character),
            sighting,
        };
        let event = Event {
            id: EventId(self.last_event),
            event_type: EventType::new(topic).unwrap(),
            about: name(&format!("character-{character}")),
            position,
            body: report.encode(),
        };
        self.publish(&WorldMessage::Event(event.clone()));
        event
    }

    fn publish(&mut self, message: &WorldMessage) {
        self.zone.publish(message).unwrap();
    }

    /// A citizen calls: someone with this look, there, now.
    pub fn call(&mut self, look: u16, position: Position) -> Event {
        let sighting = self.sighting(look, position);
        self.event("weapon_reported", CITIZEN, position, Some(sighting))
    }

    /// An officer sees someone with this look, there, now.
    pub fn seen(&mut self, officer: u64, look: u16, position: Position) {
        let sighting = self.sighting(look, position);
        let own = self
            .patrols
            .get(&officer)
            .map_or(position, |patrol| patrol.0);
        self.event("suspect_seen", officer, own, Some(sighting));
    }

    pub fn end(&mut self, intention: &Intention, ending: Ending) {
        self.publish(&WorldMessage::Outcome(Outcome {
            intention: intention.id,
            about: intention.about.clone(),
            ending,
        }));
    }
}

pub fn errand(intention: &Intention) -> Errand {
    Errand::decode(&intention.body).unwrap()
}
