//! The characters and the rides of the traffic that change zone.
//!
//! It is `proofs/handover` in code, for an entity that the store hears of only when it first arrives somewhere. After a
//! crash, a new server makes new ones, so it takes out of the world those that the store gives it back.

use std::collections::BTreeMap;

use worldsim_bus::{Edge, MustArrive, ZoneBus};
use worldsim_core::{EntityId, TICKS_PER_SECOND, Tick, ZoneId};
use worldsim_snapshots::{Answer, Epoch, Question, Record, Store};
use worldsim_world_messages::{Delivery, Ticket};

use crate::{
    Errands, FIRST_PARKED, FIRST_RIDE, Kernel, Taken,
    ground::{Ground, MOST_LEAVING},
    inhabitants::FIRST_CHARACTER,
    passer::{Crossing, Goer, Passer},
    shared_lanes::{SharedLanes, Takes},
};

/// How long a zone knows that one has left it: 10 s. A hit that comes later is too old to take health.
const LEFT_FOR: u64 = 10 * TICKS_PER_SECOND;

pub(crate) struct Passers {
    zone: ZoneId,
    /// Those that have changed zone, or are about to.
    known: BTreeMap<EntityId, Known>,
    leaving: BTreeMap<Ticket, EntityId>,
    /// Those that another zone has taken, and when it said so.
    left: BTreeMap<EntityId, Tick>,
    /// What those that have just arrived were asked elsewhere.
    errands: Vec<(EntityId, Errands)>,
    /// The hits that the characters of this zone took from others.
    taken: BTreeMap<EntityId, Taken>,
    pub(crate) lanes: SharedLanes,
    /// Rides from servers that this one has not heard yet, or that have not heard it.
    later: Vec<(ZoneId, Crossing, Delivery)>,
}

#[derive(Default)]
struct Known {
    /// 0 until the store has answered for the first time.
    epoch: Epoch,
    copy: Copy,
    /// One question at a time.
    asked: Option<Asked>,
}

/// `role` of the model.
#[derive(Default)]
enum Copy {
    #[default]
    None,
    Here,
    /// Its neighbor still showed it at this tick, so it appears after it.
    Arriving(Goer, Tick),
    Frozen(Ticket),
}

enum Asked {
    /// From this zone.
    Arrive(ZoneId, Box<Crossing>, Delivery),
    /// Its neighbor still showed it at this tick.
    Load(Tick),
    /// It is no more.
    Mark,
}

/// Whether the ID is one of a character or of a ride of the traffic. The store may have a record of it.
pub(crate) fn is_passer(entity: EntityId) -> bool {
    (FIRST_CHARACTER..FIRST_PARKED).contains(&entity.0)
}

fn is_here(kernel: &impl Kernel, id: EntityId) -> bool {
    kernel.has_character(id) || kernel.has_in_traffic(id)
}

impl Passers {
    pub(crate) fn new(zone: ZoneId) -> Self {
        Self {
            zone,
            known: BTreeMap::new(),
            leaving: BTreeMap::new(),
            left: BTreeMap::new(),
            errands: Vec::new(),
            taken: BTreeMap::new(),
            lanes: SharedLanes::new(zone),
            later: Vec::new(),
        }
    }

    pub(crate) fn take_errands(&mut self) -> Vec<(EntityId, Errands)> {
        std::mem::take(&mut self.errands)
    }

    /// Whether it left this zone a moment ago. Nobody else may have shown it yet, nor the store have heard of it.
    pub(crate) fn just_left(&self, character: EntityId) -> bool {
        self.left.contains_key(&character)
            || self
                .known
                .get(&character)
                .is_some_and(|known| matches!(known.copy, Copy::Frozen(_)))
    }

    /// The hits that a character took. `Err` for one that is not here: whether it is no more, as far as this zone knows.
    pub(crate) fn taken(
        &mut self,
        kernel: &impl Kernel,
        character: EntityId,
    ) -> Result<&mut Taken, bool> {
        if kernel.has_character(character) {
            return Ok(self.taken.entry(character).or_default());
        }
        let elsewhere = self.left.contains_key(&character)
            || self.known.get(&character).is_some_and(|known| {
                matches!(known.asked, Some(Asked::Arrive(..) | Asked::Load(_)))
                    || matches!(known.copy, Copy::Arriving(..) | Copy::Frozen(_))
            });
        Err(!elsewhere)
    }

    /// Before the tick `next`: gives away the rides on ground that has just gone to other zones, and puts those that
    /// arrived in the world.
    pub(crate) fn before(
        &mut self,
        (bus, store): (&mut impl ZoneBus, &mut impl Store),
        kernel: &mut impl Kernel,
        next: Tick,
    ) {
        if self.lanes.is_redrawn_at(next) {
            self.leave_lanes(bus, kernel);
        }
        self.lanes.see(kernel, next);
        for (from, crossing, delivery) in std::mem::take(&mut self.later) {
            self.receive((&mut *bus, &mut *store), (from, crossing), delivery);
        }
        for (&id, known) in &mut self.known {
            if let Copy::Arriving(_, shown) = &known.copy
                && *shown < next
                && let Copy::Arriving(goer, _) = std::mem::replace(&mut known.copy, Copy::Here)
            {
                let mut passer = match goer {
                    Goer::Character(passer) => passer,
                    Goer::Ride(saved, _) => {
                        // One that makes no sense here is no more, see `after`.
                        kernel.take_ride_in(id, &saved);
                        self.lanes.comes(id);
                        continue;
                    }
                };
                self.taken.insert(id, std::mem::take(&mut passer.taken));
                let errands = std::mem::take(&mut passer.errands);
                if !errands.is_empty() {
                    self.errands.push((id, errands));
                }
                kernel.take_in(id, *passer);
            }
        }
        let known = &self.known;
        let on_its_way = |ride| {
            let copy = known.get(&ride).map(|known| &known.copy);
            matches!(copy, Some(Copy::Frozen(_)))
        };
        self.lanes.before(kernel, next, on_its_way);
    }

    /// After the tick: shows the other zones the rides on the lanes that they share.
    pub(crate) fn show_lanes(&self, bus: &mut impl ZoneBus, kernel: &impl Kernel) {
        let arriving = |known: &Known| matches!(known.copy, Copy::Arriving(Goer::Ride(..), _));
        // Its zone before must not count on a picture without it.
        if !self.known.values().any(arriving) {
            self.lanes.show(bus, kernel);
        }
    }

    fn takes(&self, from: ZoneId, goer: &Goer) -> Takes {
        match goer {
            Goer::Character(_) => Takes::Now,
            Goer::Ride(_, server) => self.lanes.takes(from, *server),
        }
    }

    /// `ReceiveHandover` of the model. One that is not taken now comes again.
    pub(crate) fn receive(
        &mut self,
        (bus, store): (&mut impl ZoneBus, &mut impl Store),
        (from, crossing): (ZoneId, Crossing),
        delivery: Delivery,
    ) {
        if !is_passer(crossing.entity) {
            return;
        }
        match self.takes(from, &crossing.goer) {
            Takes::Now => {}
            Takes::Later => {
                let same = |other: &(ZoneId, Crossing, Delivery)| other.1.entity == crossing.entity;
                // The bus sends it again until it has an answer.
                self.later.retain(|other| !same(other));
                self.later.push((from, crossing, delivery));
                return;
            }
            Takes::Never => {
                bus.acknowledge(delivery);
                return;
            }
        }
        let known = self.known.entry(crossing.entity).or_default();
        if known.asked.is_some() {
            return;
        }
        if known.epoch >= crossing.epoch {
            bus.acknowledge(delivery);
            return;
        }
        store.ask(Question::Take {
            entity: crossing.entity,
            record: Record {
                zone: self.zone,
                epoch: crossing.epoch,
                state: crossing.goer.encode(),
            },
        });
        known.asked = Some(Asked::Arrive(from, Box::new(crossing), delivery));
    }

    /// An answer about a character.
    pub(crate) fn hear(
        &mut self,
        answer: Answer,
        (bus, store): (&mut impl ZoneBus, &mut impl Store),
        kernel: &mut impl Kernel,
    ) {
        match answer {
            Answer::Taken { entity } => {
                let asked = self.known.entry(entity).or_default().asked.take();
                if let Some(Asked::Arrive(from, crossing, delivery)) = asked {
                    let Crossing {
                        epoch,
                        frozen_at,
                        goer,
                        ..
                    } = *crossing;
                    bus.acknowledge(delivery);
                    // The server that it left may have died since the question.
                    if self.takes(from, &goer) == Takes::Never {
                        let known = self.known.entry(entity).or_default();
                        known.epoch = epoch;
                        known.mark(self.zone, entity, store);
                        return;
                    }
                    let copy = Copy::Arriving(goer, frozen_at);
                    self.put(entity, epoch, copy, bus, kernel);
                }
            }
            Answer::Refused {
                entity,
                zone,
                epoch,
            } => {
                let known = self.known.entry(entity).or_default();
                let mut shown = Tick(0);
                if let Some(Asked::Arrive(_, crossing, delivery)) = known.asked.take() {
                    shown = crossing.frozen_at;
                    bus.acknowledge(delivery);
                }
                // The answer to an earlier question was lost, by this server or by the one before it.
                if zone != self.zone || epoch <= known.epoch {
                    return;
                }
                if entity.0 >= FIRST_RIDE {
                    // Rides that came after it may be where it was then.
                    known.epoch = epoch;
                    known.mark(self.zone, entity, store);
                } else {
                    known.asked = Some(Asked::Load(shown));
                    store.ask(Question::Load { entity, zone });
                }
            }
            Answer::Loaded { entity, record } => {
                let known = self.known.entry(entity).or_default();
                if let Some(Asked::Load(shown)) = known.asked.take()
                    && let Some(passer) = Passer::decode(&record.state)
                {
                    let copy = Copy::Arriving(Goer::Character(Box::new(passer)), shown);
                    self.put(entity, record.epoch, copy, bus, kernel);
                } else if record.state.is_empty() {
                    self.known.remove(&entity);
                } else {
                    // With the server before this one, or with a universe that this one cannot read.
                    known.epoch = record.epoch;
                    known.mark(self.zone, entity, store);
                }
            }
            Answer::NotLoaded { entity } => {
                if let Some(known) = self.known.get_mut(&entity) {
                    known.asked = None;
                }
            }
            Answer::Saved { entity, .. } => {
                // It is no more, or another zone has it.
                self.known.remove(&entity);
            }
            Answer::Held { .. }
            | Answer::NotHeld { .. }
            | Answer::Found { .. }
            | Answer::Drawn { .. }
            | Answer::AllLoaded => {}
        }
    }

    /// It is here now, instead of whatever was.
    fn put(
        &mut self,
        entity: EntityId,
        epoch: Epoch,
        copy: Copy,
        bus: &mut impl ZoneBus,
        kernel: &mut impl Kernel,
    ) {
        kernel.remove(entity);
        self.left.remove(&entity);
        let known = self.known.entry(entity).or_default();
        known.epoch = epoch;
        if let Copy::Frozen(ticket) = std::mem::replace(&mut known.copy, copy) {
            self.leaving.remove(&ticket);
            bus.give_up(ticket);
        }
    }

    /// `ReceiveAck` of the model. Whether the ticket was one of a character.
    pub(crate) fn acknowledged(&mut self, ticket: Ticket, now: Tick) -> bool {
        let Some(id) = self.leaving.remove(&ticket) else {
            return false;
        };
        // It may already be on its way back. What the store was asked about that still counts.
        if let Some(known) = self.known.get_mut(&id) {
            known.copy = Copy::None;
            if known.asked.is_none() {
                self.known.remove(&id);
            }
        }
        self.left.insert(id, now);
        true
    }

    /// After the tick: hands over those that crossed, and tells the store of those that are no more.
    pub(crate) fn after(
        &mut self,
        (bus, store): (&mut impl ZoneBus, &mut impl Store),
        kernel: &mut impl Kernel,
        ground: &Ground,
        mut errands: impl FnMut(EntityId) -> Errands,
    ) {
        let tick = kernel.tick();
        self.left
            .retain(|_, since| tick.0.saturating_sub(since.0) < LEFT_FOR);
        for (&id, known) in &mut self.known {
            let is_here = matches!(known.copy, Copy::Here) && known.asked.is_none();
            if is_here && !self::is_here(kernel, id) {
                known.mark(self.zone, id, store);
            }
        }
        self.known
            .retain(|_, known| known.asked.is_some() || !matches!(known.copy, Copy::None));
        self.taken.retain(|&id, _| kernel.has_character(id));
        let crossed: Vec<(EntityId, ZoneId)> = kernel
            .walkers()
            .map(|walker| walker.state)
            .filter(|state| (FIRST_CHARACTER..FIRST_RIDE).contains(&state.id.0))
            .filter_map(|state| Some((state.id, ground.goes_to(state.position, tick)?)))
            .collect();
        let mut left = 0;
        for (id, to) in crossed {
            if left < MOST_LEAVING && self.hand_over(bus, kernel, (id, to), &mut errands) {
                left += 1;
            }
        }
        self.leave_lanes(bus, kernel);
    }

    fn leave_lanes(&mut self, bus: &mut impl ZoneBus, kernel: &mut impl Kernel) {
        let tick = kernel.tick();
        for (id, gone) in kernel.leave_lanes() {
            self.lanes.leaves(id, &gone, tick);
            let goer = Goer::Ride(gone.saved, self.lanes.server);
            self.send(bus, tick, (id, gone.to), goer);
        }
    }

    /// Whether it left.
    fn hand_over(
        &mut self,
        bus: &mut impl ZoneBus,
        kernel: &mut impl Kernel,
        (id, to): (EntityId, ZoneId),
        errands: &mut impl FnMut(EntityId) -> Errands,
    ) -> bool {
        let known = self.known.get(&id);
        if known.is_some_and(|known| known.asked.is_some()) {
            return false;
        }
        // Whoever is down stays.
        let Some(mut passer) = kernel.let_go(id) else {
            return false;
        };
        passer.taken = self.taken.remove(&id).unwrap_or_default();
        passer.errands = errands(id);
        self.send(
            bus,
            kernel.tick(),
            (id, to),
            Goer::Character(Box::new(passer)),
        );
        true
    }

    /// `CrossBorder` of the model, for one that is no longer in the world.
    fn send(
        &mut self,
        bus: &mut impl ZoneBus,
        frozen_at: Tick,
        (id, to): (EntityId, ZoneId),
        goer: Goer,
    ) {
        let known = self.known.get(&id);
        let epoch = known.map_or(Epoch::FIRST, |known| known.epoch).next();
        let crossing = Crossing {
            entity: id,
            epoch,
            frozen_at,
            goer,
        };
        let message = MustArrive::Handover(Edge {
            from: self.zone,
            to,
            payload: crossing.encode(),
        });
        // Only a message too large for any bus is refused, and these are a few kilobytes.
        if let Ok(ticket) = bus.send_until_acknowledged(message) {
            self.leaving.insert(ticket, id);
            let known = self.known.entry(id).or_default();
            known.epoch = epoch;
            known.copy = Copy::Frozen(ticket);
        }
    }
}

impl Known {
    /// `Remove` of the model. The empty record keeps a late handover from bringing it back, and says which zone answers
    /// the hits on it.
    fn mark(&mut self, zone: ZoneId, entity: EntityId, store: &mut impl Store) {
        self.copy = Copy::None;
        self.asked = Some(Asked::Mark);
        let record = Record {
            zone,
            epoch: self.epoch,
            state: Vec::new(),
        };
        store.ask(Question::Save { entity, record });
    }
}
