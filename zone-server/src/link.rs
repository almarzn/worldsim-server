//! Carries what the characters say to the slow modules, and what the modules want to the characters.
//!
//! It never waits (rule 9) and reads no clock: the program gives it the time, before and after each tick. It follows the
//! zone side of `proofs/intention`, without saving: a new server has new people, and what the old ones were asked ends in
//! silence, which a module counts as expired. A character that was asked something does not change zone.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use worldsim_bus::WorldBus;
use worldsim_core::{
    EntityId, Errand, ErrandId, ErrandKind, KindId, LookId, Sight, StanceId, TICKS_PER_SECOND,
    Tick, TopicId, Vec3, Word,
};
use worldsim_world_messages::{
    CharacterId, Duty, Ending, Event, EventId, EventType, Intention, IntentionId, InvalidName,
    MARGIN, Name, Outcome, Position, Report, Sighting, Timestamp, WorldMessage, WorldNews,
};

use crate::{Kernel, Said};

const TICK_MILLIS: u64 = 1000 / TICKS_PER_SECOND;

/// The bus of one zone server, and what its characters have been asked to do.
pub struct Link<B> {
    bus: B,
    /// Highest rank first (rule 16).
    modules: Vec<Name>,
    /// By the [`TopicId`] of the universe.
    topics: Vec<EventType>,
    /// By the [`ErrandKind`] of the universe.
    errands: Vec<Name>,
    /// Every intention taken, until its end is forgotten. One that comes again changes nothing.
    taken: BTreeMap<IntentionId, Timestamp>,
    /// Those for characters that are not here, until these come or nobody carries them out any more.
    elsewhere: BTreeMap<IntentionId, Intention>,
    /// By character, then by the rank of the module. The first one with a job has the character.
    asked: BTreeMap<(EntityId, usize), Asked>,
}

/// What one module asks of one character.
struct Asked {
    /// When its newest intention was sent, and its ID. An older one comes too late.
    newest: (Timestamp, IntentionId),
    /// No older one can still be alive after this.
    forgotten_at: Timestamp,
    job: Option<Job>,
}

/// An intention without an outcome.
struct Job {
    intention: Intention,
    kind: ErrandKind,
    errand: worldsim_world_messages::Errand,
    /// Set once the character has it: the first tick that it does not carry it out.
    until: Option<Tick>,
}

impl<B: WorldBus> Link<B> {
    /// `bus` listens to the intentions. `modules` are those that may ask something of a character, highest rank first.
    /// The names are those of the universe of `simulation`, and a wrong one is refused here, at start-up.
    pub fn new(bus: B, modules: Vec<Name>, simulation: &impl Kernel) -> Result<Self, InvalidName> {
        let universe = simulation.universe();
        let topics = universe.map_or(&[][..], |universe| universe.topics());
        let errands = universe.map_or(&[][..], |universe| universe.errands());
        Ok(Self {
            bus,
            modules,
            topics: topics
                .iter()
                .copied()
                .map(EventType::new)
                .collect::<Result<_, _>>()?,
            errands: errands
                .iter()
                .copied()
                .map(Name::new)
                .collect::<Result<_, _>>()?,
            taken: BTreeMap::new(),
            elsewhere: BTreeMap::new(),
            asked: BTreeMap::new(),
        })
    }

    /// Call it before the tick: takes what came, and sends characters on errands.
    pub fn before(&mut self, simulation: &mut impl Kernel, clock: Timestamp) {
        self.taken.retain(|_, forgotten_at| clock < *forgotten_at);
        self.run_out(clock);
        self.elsewhere
            .retain(|_, intention| intention.duty_at(clock) == Duty::CarryOut);
        let come = |_: &IntentionId, intention: &mut Intention| {
            simulation.has_character(EntityId(intention.character.0))
        };
        let come: Vec<Intention> = self
            .elsewhere
            .extract_if(.., come)
            .map(|(_, intention)| intention)
            .collect();
        for intention in come {
            self.take(simulation, intention, clock);
        }
        while let Some(news) = self.bus.receive() {
            if let WorldNews::Message { delivery, message } = news {
                if let WorldMessage::Intention(intention) = message {
                    self.take(simulation, intention, clock);
                }
                // Nothing is saved, so there is nothing to record first.
                self.bus.acknowledge(delivery);
            }
        }
        self.hand_out(simulation, clock);
    }

    /// The characters that a module asked something of, until the end of that is forgotten. What they were asked does not
    /// go with them, so they must not change zone.
    pub fn tied(&self) -> BTreeSet<EntityId> {
        self.asked.keys().map(|&(character, _)| character).collect()
    }

    /// Call it after the tick: publishes what the characters said, and how errands ended.
    pub fn after(&mut self, simulation: &mut impl Kernel, clock: Timestamp) {
        let tick = simulation.tick();
        let mut last = None;
        let mut rank: u16 = 0;
        for said in simulation.take_words() {
            rank = if last == Some(said.character) {
                rank.saturating_add(1)
            } else {
                0
            };
            last = Some(said.character);
            match said.word {
                Word::News { topic, sight } => {
                    self.report(&said, topic, sight, rank, (clock, tick));
                }
                Word::Ended { errand, done } => {
                    self.end(said.character, errand, done, (clock, tick));
                }
            }
        }
    }

    /// Ends what has run out of time.
    fn run_out(&mut self, clock: Timestamp) {
        let bus = &mut self.bus;
        self.asked.retain(|_, asked| {
            if let Some(job) = &asked.job {
                match job.intention.duty_at(clock) {
                    Duty::CarryOut => {}
                    Duty::Expire => {
                        say(bus, &job.intention, Ending::Expired);
                        asked.job = None;
                    }
                    Duty::Drop => asked.job = None,
                }
            }
            asked.job.is_some() || clock < asked.forgotten_at
        });
    }

    fn take(&mut self, simulation: &impl Kernel, intention: Intention, clock: Timestamp) {
        let character = EntityId(intention.character.0);
        if self.taken.contains_key(&intention.id) {
            return;
        }
        // Another zone has it, or nobody does.
        if !simulation.has_character(character) {
            self.elsewhere.insert(intention.id, intention);
            return;
        }
        let duty = intention.duty_at(clock);
        if duty == Duty::Drop {
            return;
        }
        let forgotten_at = intention.end_forgotten_at();
        self.taken.insert(intention.id, forgotten_at);
        if duty == Duty::Expire {
            say(&mut self.bus, &intention, Ending::Expired);
            return;
        }
        let rank = self
            .modules
            .iter()
            .position(|module| *module == intention.module);
        let kind = (0..)
            .zip(&self.errands)
            .find(|(_, name)| **name == intention.intention_type.name)
            .map(|(number, _)| ErrandKind(number));
        let errand = worldsim_world_messages::Errand::decode(&intention.body);
        let (Some(rank), Some(kind), Ok(errand)) = (rank, kind, errand) else {
            say(&mut self.bus, &intention, Ending::Failed);
            return;
        };
        let sent = (intention.sent_at, intention.id);
        let asked = self.asked.entry((character, rank)).or_insert(Asked {
            newest: sent,
            forgotten_at,
            job: None,
        });
        if sent < asked.newest {
            say(&mut self.bus, &intention, Ending::Failed);
            return;
        }
        asked.newest = sent;
        asked.forgotten_at = asked.forgotten_at.max(forgotten_at);
        let job = Job {
            intention,
            kind,
            errand,
            until: None,
        };
        if let Some(older) = asked.job.replace(job) {
            say(&mut self.bus, &older.intention, Ending::Failed);
        }
    }

    /// Gives each character the job of the highest rank that it accepts, unless it has it already.
    fn hand_out(&mut self, simulation: &mut impl Kernel, clock: Timestamp) {
        let mut busy = None;
        for (&(character, _), asked) in &mut self.asked {
            let Some(job) = &mut asked.job else {
                continue;
            };
            if busy == Some(character) {
                // It waits for the higher one to end, unless it had started.
                if job.until.is_some() {
                    say(&mut self.bus, &job.intention, Ending::Failed);
                    asked.job = None;
                }
                continue;
            }
            if job.until.is_none() {
                let errand = job.for_character(clock, simulation.tick());
                if !simulation.ask(character, &errand) {
                    say(&mut self.bus, &job.intention, Ending::Failed);
                    asked.job = None;
                    continue;
                }
                job.until = Some(errand.until);
            }
            busy = Some(character);
        }
    }

    /// The character is through with an errand.
    fn end(
        &mut self,
        character: EntityId,
        errand: ErrandId,
        done: bool,
        (clock, tick): (Timestamp, Tick),
    ) {
        let ranks = (character, 0)..=(character, usize::MAX);
        for (_, asked) in self.asked.range_mut(ranks) {
            let current = asked.job.take_if(|job| {
                job.intention.id.0 == errand.0
                    && job.until.is_some_and(|until| tick < until)
                    && job.intention.duty_at(clock) != Duty::Drop
            });
            if let Some(job) = current {
                let ending = if done { Ending::Done } else { Ending::Failed };
                say(&mut self.bus, &job.intention, ending);
            }
        }
    }

    /// Publishes something that happened to a character. What makes no sense is dropped.
    fn report(
        &mut self,
        said: &Said,
        topic: TopicId,
        sight: Option<Sight>,
        rank: u16,
        now: (Timestamp, Tick),
    ) {
        let Some(event_type) = self.topics.get(usize::from(topic.0)) else {
            return;
        };
        let Some(position) = position(said.position) else {
            return;
        };
        let sighting = match sight.map(|sight| sighting(sight, now)) {
            Some(None) => return,
            sighting => sighting.flatten(),
        };
        let character = said.character.0;
        let Ok(about) = Name::new(format!("character-{character}")) else {
            return;
        };
        let report = Report {
            character: CharacterId(character),
            sighting,
        };
        // Never the same twice, also after a restart: a new server numbers its ticks later.
        let id = u128::from(character) << 64 | u128::from(now.1.0) << 16 | u128::from(rank);
        publish(
            &mut self.bus,
            &WorldMessage::Event(Event {
                id: EventId(id),
                event_type: event_type.clone(),
                about,
                position,
                body: report.encode(),
            }),
        );
    }
}

impl Job {
    /// The errand as the character gets it, in ticks.
    fn for_character(&self, clock: Timestamp, tick: Tick) -> Errand {
        let last = self.intention.deadline().before(MARGIN);
        let left = last.0.saturating_sub(clock.0).div_ceil(TICK_MILLIS);
        let sighting = self.errand.sighting;
        let ago = clock.0.saturating_sub(sighting.seen_at.0) / TICK_MILLIS;
        let place = sighting.position;
        Errand {
            id: ErrandId(self.intention.id.0),
            kind: self.kind,
            sight: Sight {
                kind: KindId(sighting.kind),
                stance: StanceId(sighting.stance),
                look: LookId(sighting.look),
                place: Vec3::new(place.x(), place.y(), place.z()),
                heading: sighting.heading,
                at: Tick(tick.0.saturating_sub(ago)),
            },
            radius: self.errand.radius,
            until: Tick(tick.0.saturating_add(left)),
        }
    }
}

fn position(point: Vec3) -> Option<Position> {
    Position::new(point.x, point.y, point.z).ok()
}

/// The sight as a module reads it, with a time in place of the tick.
fn sighting(sight: Sight, (clock, tick): (Timestamp, Tick)) -> Option<Sighting> {
    let ago = Duration::from_millis(
        tick.0
            .saturating_sub(sight.at.0)
            .saturating_mul(TICK_MILLIS),
    );
    Some(Sighting {
        kind: sight.kind.0,
        stance: sight.stance.0,
        look: sight.look.0,
        position: position(sight.place)?,
        heading: Some(sight.heading).filter(|heading| heading.is_finite())?,
        seen_at: clock.before(ago),
    })
}

fn say(bus: &mut impl WorldBus, intention: &Intention, ending: Ending) {
    publish(
        bus,
        &WorldMessage::Outcome(Outcome {
            intention: intention.id,
            about: intention.about.clone(),
            ending,
        }),
    );
}

fn publish(bus: &mut impl WorldBus, message: &WorldMessage) {
    // Only a message too large for any bus is refused, and these are a few bytes.
    bus.publish(message).ok();
}
