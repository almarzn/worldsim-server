//! What the zone server keeps in the snapshot store, so that a player comes back where they were.
//!
//! No call waits. An entity comes in only once the store has given it to this server, and a player who left stays
//! known until the store has the last save. The models are `proofs/handover` for the entities, and `proofs/lease` for
//! the zone.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use worldsim_core::{EntityId, Tick, ZoneId};
use worldsim_snapshots::{
    Answer, Connection, Entity, Epoch, Group, GroupId, Key, Lease, Question, Record, Saved,
    SnapshotStore, Stored, Ticket, Version,
};

use crate::{Input, Simulation, simulation::MOST_APPEARING};

/// From one save of an entity to the next.
pub const SAVE_EVERY: Duration = Duration::from_secs(5);
/// How many entities load at the same time. More would make the store so slow that every answer comes too late.
const MOST_LOADING: usize = 500;

/// The zone of this server, and its entities in the store.
pub struct Keeper {
    zone: ZoneId,
    store: Box<dyn SnapshotStore>,
    lease: Lease,
    /// This server has the zone.
    runs: bool,
    /// The question that finds the entities to bring back. `None` once they are known.
    listing: Option<Ticket>,
    kept: BTreeMap<EntityId, Kept>,
    /// In the order of the calls: those that wait to load.
    waiting: BTreeMap<u64, EntityId>,
    last_call: u64,
    loading: usize,
    asked: BTreeMap<Ticket, (EntityId, About)>,
    /// Given to this server, and not in the simulation yet.
    arriving: BTreeMap<EntityId, Arrival>,
    /// Taken by another server.
    taken: BTreeSet<EntityId>,
}

#[derive(Clone, Copy, Debug)]
enum About {
    Group,
    Entity,
    Connection,
}

#[derive(Clone, Copy)]
struct Arrival {
    saved: Option<Saved>,
    connection: Connection,
}

enum Kept {
    Loads {
        /// The player is there. Otherwise the entity only comes back if it was in the world.
        called: bool,
        step: Step,
    },
    Owned(Owned),
}

enum Step {
    Waits,
    Reads {
        group: Option<Found<Group>>,
        entity: Option<Found<Entity>>,
        connection: Option<Connection>,
    },
    TakesGroup {
        epoch: Epoch,
        entity: Found<Entity>,
        connection: Connection,
    },
    TakesEntity {
        epoch: Epoch,
        arrival: Arrival,
    },
}

/// A record as it was read. One that makes no sense has a version all the same, and can be written over.
#[derive(Clone, Copy)]
struct Found<T> {
    version: Option<Version>,
    record: Option<T>,
}

impl<T: Record> Found<T> {
    fn new(stored: Option<&Stored>) -> Self {
        Self {
            version: stored.map(|stored| stored.version),
            record: stored.and_then(|stored| T::decode(&stored.value)),
        }
    }
}

struct Owned {
    epoch: Epoch,
    version: Version,
    /// What the store has.
    stored: Option<Saved>,
    due: Duration,
    left: Option<Left>,
    asks: Asks,
}

/// The entity is not in the simulation any more, and was there last.
#[derive(Clone, Copy)]
struct Left(Option<Saved>);

#[derive(Clone, Copy)]
enum Asks {
    Nothing,
    ToWrite {
        saved: Option<Saved>,
        away: bool,
    },
    /// Whether the last write arrived.
    ToRead,
}

/// An entity alone is a group of its own.
fn group_of(entity: EntityId) -> GroupId {
    GroupId(entity.0)
}

impl Keeper {
    /// `name` tells this server from any other, also from an earlier one on the same machine.
    pub fn new(zone: ZoneId, name: u64, store: Box<dyn SnapshotStore>) -> Self {
        Self {
            zone,
            store,
            lease: Lease::new(zone, name),
            runs: false,
            listing: None,
            kept: BTreeMap::new(),
            waiting: BTreeMap::new(),
            last_call: 0,
            loading: 0,
            asked: BTreeMap::new(),
            arriving: BTreeMap::new(),
            taken: BTreeSet::new(),
        }
    }

    /// Whether this server has the zone.
    pub fn runs(&self) -> bool {
        self.runs
    }

    /// Call it before each tick. Without the zone, the simulation is empty and must not run: `false`.
    ///
    /// Brings in the entities that the store gave to this server, and leaves in `inputs` only what is for an entity of
    /// the simulation.
    pub(crate) fn before(
        &mut self,
        now: Duration,
        tick: Tick,
        simulation: &mut Simulation,
        inputs: &mut Vec<Input>,
    ) -> bool {
        while let Some((ticket, answer)) = self.store.answer() {
            if let Some(answer) = self.lease.hear(now, ticket, answer, &mut *self.store) {
                self.hear(now, ticket, answer);
            }
        }
        self.lease.update(now, &mut *self.store);
        if self.lease.holds(now) != self.runs {
            self.runs = !self.runs;
            simulation.restart(tick);
            self.forget_all();
            if self.runs {
                self.listing = Some(self.store.ask(Question::Entities));
            }
        }
        if !self.runs {
            inputs.clear();
            return false;
        }
        for entity in std::mem::take(&mut self.taken) {
            simulation.remove(entity);
        }
        for input in &*inputs {
            if simulation.lacks(input) {
                self.call(input.entity, true);
            }
        }
        self.start_loading();
        self.bring_in(now, simulation);
        inputs.retain(|input| simulation.has(input.entity));
        true
    }

    /// Call it after each tick.
    pub(crate) fn after(&mut self, now: Duration, simulation: &mut Simulation) {
        for (entity, saved) in simulation.take_departures() {
            if let Some(Kept::Owned(owned)) = self.kept.get_mut(&entity) {
                owned.left = Some(Left(Some(saved)));
            }
        }
        for (&entity, kept) in &mut self.kept {
            let Kept::Owned(owned) = kept else { continue };
            if !matches!(owned.asks, Asks::Nothing) {
                continue;
            }
            let (saved, away) = match owned.left {
                Some(Left(saved)) => (saved, true),
                None if now < owned.due => continue,
                None => match simulation.saved(entity) {
                    Some(saved) => (Some(saved), false),
                    // Not in yet.
                    None => continue,
                },
            };
            owned.due = now + SAVE_EVERY;
            if saved == owned.stored && !away {
                continue;
            }
            let record = Entity {
                group: group_of(entity),
                epoch: owned.epoch,
                away,
                saved,
            };
            let ticket = self.store.ask(Question::Write {
                key: Key::Entity(entity),
                over: Some(owned.version),
                value: record.encode(),
            });
            self.asked.insert(ticket, (entity, About::Entity));
            owned.asks = Asks::ToWrite { saved, away };
        }
    }

    fn forget_all(&mut self) {
        self.listing = None;
        self.kept.clear();
        self.waiting.clear();
        self.loading = 0;
        self.asked.clear();
        self.arriving.clear();
        self.taken.clear();
    }

    fn call(&mut self, entity: EntityId, by_player: bool) {
        match self.kept.get_mut(&entity) {
            None => {
                self.kept.insert(
                    entity,
                    Kept::Loads {
                        called: by_player,
                        step: Step::Waits,
                    },
                );
                self.wait(entity);
            }
            Some(Kept::Loads { called, .. }) => *called |= by_player,
            // On its way in, or its last save is on its way out: the player calls again.
            Some(Kept::Owned(_)) => {}
        }
    }

    fn wait(&mut self, entity: EntityId) {
        self.last_call += 1;
        self.waiting.insert(self.last_call, entity);
    }

    fn start_loading(&mut self) {
        while self.loading < MOST_LOADING
            && let Some((_, entity)) = self.waiting.pop_first()
        {
            let Some(Kept::Loads { step, .. }) = self.kept.get_mut(&entity) else {
                continue;
            };
            *step = Step::Reads {
                group: None,
                entity: None,
                connection: None,
            };
            self.loading += 1;
            for (key, about) in [
                (Key::Group(group_of(entity)), About::Group),
                (Key::Entity(entity), About::Entity),
                (Key::Connection(entity), About::Connection),
            ] {
                let ticket = self.store.ask(Question::Read(key));
                self.asked.insert(ticket, (entity, about));
            }
        }
    }

    fn bring_in(&mut self, now: Duration, simulation: &mut Simulation) {
        let mut arrivals = Vec::new();
        while arrivals.len() < MOST_APPEARING
            && let Some((entity, arrival)) = self.arriving.pop_first()
        {
            arrivals.push((entity, arrival.saved, arrival.connection.0));
        }
        for entity in simulation.arrive(&arrivals) {
            // No place for it. Its player calls again.
            if let Some(Kept::Owned(owned)) = self.kept.get_mut(&entity) {
                owned.left = Some(Left(owned.stored));
                owned.due = now;
            }
        }
    }

    fn hear(&mut self, now: Duration, ticket: Ticket, answer: Answer) {
        if self.listing == Some(ticket) {
            self.listing = None;
            if let Answer::Entities(all) = answer {
                for (entity, stored) in all {
                    if Entity::decode(&stored.value).is_some_and(|record| !record.away) {
                        self.call(entity, false);
                    }
                }
            } else {
                self.listing = Some(self.store.ask(Question::Entities));
            }
            return;
        }
        let Some((entity, about)) = self.asked.remove(&ticket) else {
            return;
        };
        match self.kept.remove(&entity) {
            None => {}
            Some(Kept::Loads { called, step }) => {
                self.go_on(now, entity, called, step, about, answer);
            }
            Some(Kept::Owned(owned)) => {
                if let Some(owned) = self.saved(entity, owned, answer) {
                    self.kept.insert(entity, Kept::Owned(owned));
                }
            }
        }
    }

    /// One step of a load. Whatever goes wrong, it starts again from what the store says.
    fn go_on(
        &mut self,
        now: Duration,
        entity: EntityId,
        called: bool,
        step: Step,
        about: About,
        answer: Answer,
    ) {
        let next = match (step, answer) {
            (
                Step::Reads {
                    mut group,
                    entity: mut one,
                    mut connection,
                },
                Answer::Found(stored),
            ) => {
                match about {
                    About::Group => group = Some(Found::new(stored.as_ref())),
                    About::Entity => one = Some(Found::new(stored.as_ref())),
                    About::Connection => {
                        let found = Found::<Connection>::new(stored.as_ref());
                        connection = Some(found.record.unwrap_or(Connection(0)));
                    }
                }
                if let (Some(group), Some(one), Some(connection)) = (group, one, connection) {
                    let here = group.record.is_none_or(|group| group.zone == self.zone);
                    let gone = one.record.is_none_or(|record: Entity| record.away);
                    if !here || (gone && !called) {
                        self.loading -= 1;
                        return;
                    }
                    Some(self.take_group(entity, group, one, connection))
                } else {
                    Some(Step::Reads {
                        group,
                        entity: one,
                        connection,
                    })
                }
            }
            (
                Step::TakesGroup {
                    epoch,
                    entity: found,
                    connection,
                },
                Answer::Written(_),
            ) => Some(self.take_entity(entity, epoch, found, connection)),
            (Step::TakesEntity { epoch, arrival }, Answer::Written(version)) => {
                self.loading -= 1;
                self.arriving.insert(entity, arrival);
                let owned = Owned {
                    epoch,
                    version,
                    stored: arrival.saved,
                    // One that was never anywhere is saved at once: a crash must not send it back to the start.
                    due: arrival.saved.map_or(now, |_| now + phase(entity)),
                    left: None,
                    asks: Asks::Nothing,
                };
                self.kept.insert(entity, Kept::Owned(owned));
                return;
            }
            (_, _) => None,
        };
        let step = next.unwrap_or_else(|| {
            self.loading -= 1;
            // The other answers are about a try that is over.
            self.asked.retain(|_, (of, _)| *of != entity);
            self.wait(entity);
            Step::Waits
        });
        self.kept.insert(entity, Kept::Loads { called, step });
    }

    /// The next epoch, so that a handover from an earlier server is refused.
    fn take_group(
        &mut self,
        entity: EntityId,
        group: Found<Group>,
        found: Found<Entity>,
        connection: Connection,
    ) -> Step {
        let epoch = Epoch(group.record.map_or(0, |group| group.epoch.0) + 1);
        let record = Group {
            zone: self.zone,
            epoch,
        };
        let ticket = self.store.ask(Question::Write {
            key: Key::Group(group_of(entity)),
            over: group.version,
            value: record.encode(),
        });
        self.asked.insert(ticket, (entity, About::Group));
        Step::TakesGroup {
            epoch,
            entity: found,
            connection,
        }
    }

    /// The next version, so that a late save from an earlier server is refused.
    fn take_entity(
        &mut self,
        entity: EntityId,
        epoch: Epoch,
        found: Found<Entity>,
        connection: Connection,
    ) -> Step {
        let saved = found.record.and_then(|record| record.saved);
        let record = Entity {
            group: group_of(entity),
            epoch,
            away: false,
            saved,
        };
        let ticket = self.store.ask(Question::Write {
            key: Key::Entity(entity),
            over: found.version,
            value: record.encode(),
        });
        self.asked.insert(ticket, (entity, About::Entity));
        let arrival = Arrival { saved, connection };
        Step::TakesEntity { epoch, arrival }
    }

    /// The answer about a save. `None` when the entity is not kept any more.
    fn saved(&mut self, entity: EntityId, mut owned: Owned, answer: Answer) -> Option<Owned> {
        match (owned.asks, answer) {
            (Asks::ToWrite { saved, away }, Answer::Written(version)) => {
                if away {
                    return None;
                }
                owned.version = version;
                owned.stored = saved;
                owned.asks = Asks::Nothing;
            }
            (Asks::ToRead, Answer::Found(stored)) => {
                let found = Found::<Entity>::new(stored.as_ref());
                let mine = found.record.filter(|record| record.epoch == owned.epoch);
                let (Some(version), Some(record)) = (found.version, mine) else {
                    // Another server took it.
                    self.arriving.remove(&entity);
                    self.taken.insert(entity);
                    return None;
                };
                if record.away {
                    return None;
                }
                owned.version = version;
                owned.stored = record.saved;
                // The save is due again.
                owned.due = Duration::ZERO;
                owned.asks = Asks::Nothing;
            }
            // Refused, or nobody knows: perhaps the write arrived, and only its answer got lost.
            (_, _) => {
                let ticket = self.store.ask(Question::Read(Key::Entity(entity)));
                self.asked.insert(ticket, (entity, About::Entity));
                owned.asks = Asks::ToRead;
            }
        }
        Some(owned)
    }
}

/// When the first save of an entity comes, so that the saves are spread.
fn phase(entity: EntityId) -> Duration {
    let mixed = entity.0.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 40;
    SAVE_EVERY * u32::try_from(mixed % 1000).unwrap_or(0) / 1000
}
