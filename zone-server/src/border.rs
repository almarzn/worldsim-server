//! Which players this zone has: those that come in, those that cross to a neighbor, and those that a server before
//! this one left in the store.
//!
//! It is `proofs/handover` in code. It never waits (rules 9 and 20): the program calls it before and after each tick,
//! and what takes longer is answered later. Until then, a player that arrives is not in the world.

use std::collections::BTreeMap;

use worldsim_bus::{Edge, MustArrive, ZoneBus, ZoneNews};
use worldsim_core::{EntityId, TICKS_PER_SECOND, Tick, Vec3, ZoneId};
use worldsim_snapshots::{Answer, Epoch, Question, Record, Store};
use worldsim_world_messages::{Delivery, Ticket};
use worldsim_zones::{ZoneLayout, crosses_to};

use crate::{Input, Kernel, Traveller, inhabitants::FIRST_CHARACTER, traveller::Handover};

/// Each player is saved this often, if something changed: 2.5 s. With the 3 s for which a server goes
/// on when it is cut off, the world goes back by less than 6 s.
const SAVE_EVERY: u64 = 5 * TICKS_PER_SECOND / 2;
/// Another zone has the player, or it is on its way there. Ask again after this long, if its gateway still sends its
/// input here.
const ASK_AGAIN_AFTER: u64 = TICKS_PER_SECOND;
/// The most players that this zone asks the store about in one tick: made-up ones cannot flood it.
const MOST_ASKED: usize = 200;

/// The players of one zone. `B` carries them to the neighbors, and `S` keeps them.
pub struct Border<B, S> {
    zone: ZoneId,
    layout: Box<dyn ZoneLayout>,
    /// Whether new players appear here.
    door: bool,
    bus: B,
    store: S,
    entries: BTreeMap<EntityId, Entry>,
    /// Those on their way to a neighbor.
    leaving: BTreeMap<Ticket, EntityId>,
    /// Everything that the server before this one had is here.
    ready: bool,
}

/// What the zone knows of one player.
#[derive(Default)]
struct Entry {
    copy: Copy,
    /// One question at a time, so that a player never leaves while the store still writes about it.
    asked: Option<Asked>,
    /// Not before this tick.
    ask_again: Tick,
    /// The next save. This very tick may be skipped.
    save_at: Option<Tick>,
}

/// `role` and `epoch` of the model.
#[derive(Default)]
enum Copy {
    #[default]
    None,
    /// This zone has it.
    Here(Here),
    /// It has left, and the neighbor has not said yet that it arrived.
    Frozen { epoch: Epoch, ticket: Ticket },
}

struct Here {
    epoch: Epoch,
    /// What the store has of it.
    saved: Vec<u8>,
    /// The connection that `saved` has.
    connection: u64,
    /// Why it is not in the world, if it is not.
    outside: Option<Outside>,
}

enum Outside {
    /// The store has let it in. Its next input makes it appear.
    New,
    /// Its neighbor still showed it at this tick, so it appears after it.
    Arriving(Traveller, Tick),
    Asleep(Traveller),
}

enum Asked {
    Enter,
    Arrive(Box<Handover>, Delivery),
    Load,
    Save(Vec<u8>, u64),
}

impl<B: ZoneBus, S: Store> Border<B, S> {
    /// Asks the store at once for the players of `zone`. New players appear at `start`, in the zone that owns it.
    pub fn new(
        zone: ZoneId,
        layout: Box<dyn ZoneLayout>,
        start: Vec3,
        bus: B,
        mut store: S,
    ) -> Self {
        store.ask(Question::LoadAll { zone });
        Self {
            zone,
            door: layout.owner(start) == zone,
            layout,
            bus,
            store,
            entries: BTreeMap::new(),
            leaving: BTreeMap::new(),
            ready: false,
        }
    }

    /// The same store holds the lease of the zone.
    pub fn store(&mut self) -> &mut S {
        &mut self.store
    }

    /// Whether the players of the server before this one are back.
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    /// How many players this zone has, asleep or not.
    pub fn players(&self) -> usize {
        let here = |entry: &&Entry| matches!(entry.copy, Copy::Here(_));
        self.entries.values().filter(here).count()
    }

    /// Call it before the tick `next`, with the inputs of that tick. It puts those that arrived in the world, and leaves
    /// only the inputs of players that this zone has. An answer to anything but a player comes back.
    pub fn before(
        &mut self,
        kernel: &mut impl Kernel,
        next: Tick,
        inputs: &mut Vec<Input>,
    ) -> Vec<Answer> {
        let mut others = Vec::new();
        while let Some(answer) = self.store.answer() {
            others.extend(self.hear(answer, kernel, next));
        }
        while let Some(news) = self.bus.receive() {
            self.take(news);
        }
        for (&id, entry) in &mut self.entries {
            let Copy::Here(here) = &mut entry.copy else {
                continue;
            };
            if let Some(Outside::Arriving(_, shown)) = here.outside
                && shown < next
                && let Some(Outside::Arriving(traveller, _)) = here.outside.take()
            {
                kernel.admit(id, traveller);
            }
        }
        let mut asked = 0;
        inputs.retain(|input| self.lets_in(kernel, next, input, &mut asked));
        others
    }

    /// Whether the input is for a player that is in the world, or that comes back with it.
    fn lets_in(
        &mut self,
        kernel: &mut impl Kernel,
        next: Tick,
        input: &Input,
        asked: &mut usize,
    ) -> bool {
        let id = input.entity;
        if kernel.has_player(id) {
            return true;
        }
        if let Some(entry) = self.entries.get_mut(&id)
            && let Copy::Here(here) = &mut entry.copy
        {
            return match &here.outside {
                Some(Outside::New) => true,
                Some(Outside::Asleep(traveller)) => {
                    let back = traveller
                        .asleep_since
                        .is_none_or(|since| input.seen >= since);
                    if back && let Some(Outside::Asleep(traveller)) = here.outside.take() {
                        kernel.admit(id, traveller.awake(next));
                    }
                    back
                }
                Some(Outside::Arriving(..)) | None => false,
            };
        }
        if !self.door || !self.ready || id.0 >= FIRST_CHARACTER || *asked >= MOST_ASKED {
            return false;
        }
        let entry = self.entries.entry(id).or_default();
        let known = matches!(entry.copy, Copy::Frozen { .. });
        if !known && entry.asked.is_none() && entry.ask_again <= next {
            *asked += 1;
            entry.asked = Some(Asked::Enter);
            entry.ask_again = Tick(next.0 + ASK_AGAIN_AFTER);
            self.store.ask(Question::Take {
                entity: id,
                record: Record {
                    zone: self.zone,
                    epoch: Epoch::FIRST,
                    state: Vec::new(),
                },
            });
        }
        false
    }

    fn take(&mut self, news: ZoneNews) {
        match news {
            ZoneNews::MustArrive {
                delivery,
                message: MustArrive::Handover(edge),
            } => self.receive(&edge.payload, delivery),
            ZoneNews::Acknowledged(ticket) => {
                if let Some(id) = self.leaving.remove(&ticket)
                    && let Some(entry) = self.entries.get_mut(&id)
                    && matches!(entry.copy, Copy::Frozen { ticket: of, .. } if of == ticket)
                {
                    entry.copy = Copy::None;
                }
            }
            // Nobody sends hits nor ghosts yet.
            ZoneNews::MustArrive { .. } | ZoneNews::Passing(_) => {}
        }
    }

    /// A handover. One that is not taken now comes again.
    fn receive(&mut self, payload: &[u8], delivery: Delivery) {
        // The store is still loading this zone, so it would load the player a second time. The two answers could not be
        // told apart.
        if !self.ready {
            return;
        }
        let Some(handover) = Handover::decode(payload) else {
            return;
        };
        let entry = self.entries.entry(handover.entity).or_default();
        if entry.asked.is_some() {
            return;
        }
        // The store has at least the epoch of the copy that is here.
        if entry.epoch() >= handover.epoch {
            self.bus.acknowledge(delivery);
            return;
        }
        self.store.ask(Question::Take {
            entity: handover.entity,
            record: Record {
                zone: self.zone,
                epoch: handover.epoch,
                state: handover.traveller.encode(),
            },
        });
        entry.asked = Some(Asked::Arrive(Box::new(handover), delivery));
    }

    /// Gives back what is not about a player.
    fn hear(&mut self, answer: Answer, kernel: &mut impl Kernel, next: Tick) -> Option<Answer> {
        match answer {
            Answer::Held { .. } | Answer::NotHeld { .. } => return Some(answer),
            Answer::AllLoaded => self.ready = true,
            Answer::Taken { entity } => {
                let entry = self.entries.entry(entity).or_default();
                match entry.asked.take() {
                    Some(Asked::Enter) => {
                        let here = Here::new(Epoch::FIRST, Vec::new(), 0, Outside::New);
                        self.put(entity, here);
                    }
                    Some(Asked::Arrive(handover, delivery)) => {
                        let traveller = handover.traveller;
                        let (saved, connection) = (traveller.encode(), traveller.connection);
                        let outside = Outside::Arriving(traveller, handover.frozen_at);
                        self.put(
                            entity,
                            Here::new(handover.epoch, saved, connection, outside),
                        );
                        self.bus.acknowledge(delivery);
                    }
                    Some(Asked::Load | Asked::Save(..)) | None => {}
                }
            }
            Answer::Refused {
                entity,
                zone,
                epoch,
            } => {
                let entry = self.entries.entry(entity).or_default();
                if let Some(Asked::Arrive(_, delivery)) = entry.asked.take() {
                    self.bus.acknowledge(delivery);
                }
                // The answer to an earlier save was lost, by this server or by the one before it.
                if zone == self.zone && epoch > entry.epoch() {
                    entry.asked = Some(Asked::Load);
                    self.store.ask(Question::Load { entity, zone });
                }
            }
            Answer::Loaded { entity, record } => {
                self.entries.entry(entity).or_default().asked = None;
                let outside = if record.state.is_empty() {
                    Outside::New
                } else {
                    // A record that a later version wrote stays in the store, for a server that can read it.
                    let traveller = Traveller::decode(&record.state)?.after_a_crash(next);
                    if traveller.asleep_since.is_some() {
                        Outside::Asleep(traveller)
                    } else {
                        Outside::Arriving(traveller, Tick(0))
                    }
                };
                let connection = match &outside {
                    Outside::Arriving(traveller, _) => traveller.connection,
                    Outside::New | Outside::Asleep(_) => 0,
                };
                kernel.release(entity);
                let here = Here::new(record.epoch, record.state, connection, outside);
                self.put(entity, here);
            }
            Answer::NotLoaded { entity } => {
                self.entries.entry(entity).or_default().asked = None;
            }
            Answer::Saved { entity, done } => {
                let entry = self.entries.entry(entity).or_default();
                let Some(Asked::Save(saved, connection)) = entry.asked.take() else {
                    return None;
                };
                if let Copy::Here(here) = &mut entry.copy {
                    if done {
                        here.saved = saved;
                        here.connection = connection;
                    } else {
                        // Another zone has it, so what is here is a copy too many.
                        kernel.release(entity);
                        entry.copy = Copy::None;
                    }
                }
            }
        }
        None
    }

    /// The player is here now, instead of whatever was.
    fn put(&mut self, entity: EntityId, here: Here) {
        let entry = self.entries.entry(entity).or_default();
        if let Copy::Frozen { ticket, .. } = entry.copy {
            self.leaving.remove(&ticket);
            self.bus.give_up(ticket);
        }
        entry.copy = Copy::Here(here);
    }

    /// Call it after the tick, once the gateways have its states: hands over those that crossed, and saves the others by
    /// turns.
    pub fn after(&mut self, kernel: &mut impl Kernel) {
        let tick = kernel.tick();
        for (id, traveller) in kernel.take_left() {
            if let Some(entry) = self.entries.get_mut(&id)
                && let Copy::Here(here) = &mut entry.copy
            {
                here.outside = Some(Outside::Asleep(traveller.asleep(tick)));
            }
        }
        let players: Vec<(EntityId, Vec3, u64, bool)> = kernel
            .walkers()
            .filter_map(|walker| {
                let connection = walker.controlled?.connection;
                let state = walker.state;
                Some((state.id, state.position, connection, state.aboard.is_some()))
            })
            .collect();
        for (id, position, connection, aboard) in players {
            let Some(entry) = self.entries.get_mut(&id) else {
                continue;
            };
            let Copy::Here(here) = &mut entry.copy else {
                continue;
            };
            here.outside = None;
            if entry.asked.is_some() {
                continue;
            }
            let crosses = crosses_to(self.layout.as_ref(), self.zone, position);
            if let Some(to) = crosses.filter(|_| !aboard) {
                let epoch = here.epoch.next();
                if let Some(traveller) = kernel.release(id) {
                    self.hand_over(to, id, epoch, tick, traveller);
                }
                continue;
            }
            // An earlier connection must not come back after a crash.
            let first = Tick(tick.0 + id.0 % SAVE_EVERY);
            let save_at = entry.save_at.get_or_insert(first);
            if *save_at > tick && here.connection == connection {
                continue;
            }
            *save_at = Tick(tick.0 + SAVE_EVERY);
            if let Some(traveller) = kernel.traveller(id) {
                self.save(id, traveller);
            }
        }
        self.save_the_sleepers(tick);
    }

    fn hand_over(
        &mut self,
        to: ZoneId,
        entity: EntityId,
        epoch: Epoch,
        frozen_at: Tick,
        traveller: Traveller,
    ) {
        let handover = Handover {
            entity,
            epoch,
            frozen_at,
            traveller,
        };
        let message = MustArrive::Handover(Edge {
            from: self.zone,
            to,
            payload: handover.encode(),
        });
        // Only a message too large for any bus is refused, and a player is a few hundred bytes.
        if let Ok(ticket) = self.bus.send_until_acknowledged(message) {
            self.leaving.insert(ticket, entity);
            self.entries.entry(entity).or_default().copy = Copy::Frozen { epoch, ticket };
        }
    }

    /// Those that fell asleep and are not saved yet, then forgets those that this zone has nothing of.
    fn save_the_sleepers(&mut self, tick: Tick) {
        let asleep: Vec<(EntityId, Traveller)> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.asked.is_none())
            .filter_map(|(&id, entry)| match &entry.copy {
                Copy::Here(Here {
                    outside: Some(Outside::Asleep(traveller)),
                    connection,
                    saved,
                    ..
                }) if *connection != 0 || saved.is_empty() => Some((id, traveller.clone())),
                Copy::Here(_) | Copy::Frozen { .. } | Copy::None => None,
            })
            .collect();
        for (id, traveller) in asleep {
            self.save(id, traveller);
        }
        self.entries.retain(|_, entry| {
            !matches!(entry.copy, Copy::None) || entry.asked.is_some() || entry.ask_again > tick
        });
    }

    fn save(&mut self, entity: EntityId, traveller: Traveller) {
        let connection = traveller.connection;
        let state = traveller.for_the_store().encode();
        if let Some(entry) = self.entries.get_mut(&entity)
            && let Copy::Here(here) = &entry.copy
            && here.saved != state
        {
            entry.asked = Some(Asked::Save(state.clone(), connection));
            let record = Record {
                zone: self.zone,
                epoch: here.epoch,
                state,
            };
            self.store.ask(Question::Save { entity, record });
        }
    }
}

impl Entry {
    /// Of the copy that is here. 0 without one.
    fn epoch(&self) -> Epoch {
        match &self.copy {
            Copy::None => Epoch::default(),
            Copy::Here(here) => here.epoch,
            Copy::Frozen { epoch, .. } => *epoch,
        }
    }
}

impl Here {
    fn new(epoch: Epoch, saved: Vec<u8>, connection: u64, outside: Outside) -> Self {
        Self {
            epoch,
            saved,
            connection,
            outside: Some(outside),
        }
    }
}
