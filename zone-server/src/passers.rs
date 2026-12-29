//! The characters that change zone.
//!
//! It is `proofs/handover` in code, for an entity that the store hears of only when it first arrives somewhere. After a
//! crash, a new server makes new characters, so it takes out of the world those that the store gives it back.

use std::collections::BTreeMap;

use worldsim_bus::{Edge, MustArrive, ZoneBus};
use worldsim_core::{EntityId, TICKS_PER_SECOND, Tick, ZoneId};
use worldsim_snapshots::{Answer, Epoch, Question, Record, Store};
use worldsim_world_messages::{Delivery, Ticket};

use crate::{
    Errands, FIRST_RIDE, Kernel, Taken,
    ground::{Ground, MOST_LEAVING},
    inhabitants::FIRST_CHARACTER,
    passer::{Crossing, Passer},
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
    Arriving(Box<Passer>, Tick),
    Frozen(Ticket),
}

enum Asked {
    Arrive(Box<Crossing>, Delivery),
    /// Its neighbor still showed it at this tick.
    Load(Tick),
    /// It is no more.
    Mark,
}

/// Whether the store may have a record of a character with this ID.
pub(crate) fn is_passer(entity: EntityId) -> bool {
    (FIRST_CHARACTER..FIRST_RIDE).contains(&entity.0)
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

    /// Before the tick `next`: puts those that arrived in the world.
    pub(crate) fn before(&mut self, kernel: &mut impl Kernel, next: Tick) {
        for (&id, known) in &mut self.known {
            if let Copy::Arriving(_, shown) = &known.copy
                && *shown < next
                && let Copy::Arriving(mut passer, _) =
                    std::mem::replace(&mut known.copy, Copy::Here)
            {
                self.taken.insert(id, std::mem::take(&mut passer.taken));
                let errands = std::mem::take(&mut passer.errands);
                if !errands.is_empty() {
                    self.errands.push((id, errands));
                }
                kernel.take_in(id, *passer);
            }
        }
    }

    /// `ReceiveHandover` of the model. One that is not taken now comes again.
    pub(crate) fn receive(
        &mut self,
        (bus, store): (&mut impl ZoneBus, &mut impl Store),
        crossing: Crossing,
        delivery: Delivery,
    ) {
        if !is_passer(crossing.entity) {
            return;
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
                state: crossing.passer.encode(),
            },
        });
        known.asked = Some(Asked::Arrive(Box::new(crossing), delivery));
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
                if let Some(Asked::Arrive(crossing, delivery)) = asked {
                    let Crossing {
                        epoch,
                        frozen_at,
                        passer,
                        ..
                    } = *crossing;
                    let copy = Copy::Arriving(Box::new(passer), frozen_at);
                    self.put(entity, epoch, copy, bus, kernel);
                    bus.acknowledge(delivery);
                }
            }
            Answer::Refused {
                entity,
                zone,
                epoch,
            } => {
                let known = self.known.entry(entity).or_default();
                let mut shown = Tick(0);
                if let Some(Asked::Arrive(crossing, delivery)) = known.asked.take() {
                    shown = crossing.frozen_at;
                    bus.acknowledge(delivery);
                }
                // The answer to an earlier question was lost, by this server or by the one before it.
                if zone == self.zone && epoch > known.epoch {
                    known.asked = Some(Asked::Load(shown));
                    store.ask(Question::Load { entity, zone });
                }
            }
            Answer::Loaded { entity, record } => {
                let known = self.known.entry(entity).or_default();
                if let Some(Asked::Load(shown)) = known.asked.take()
                    && let Some(passer) = Passer::decode(&record.state)
                {
                    let copy = Copy::Arriving(Box::new(passer), shown);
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
        self.known.remove(&id);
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
            if is_here && !kernel.has_character(id) {
                known.mark(self.zone, id, store);
            }
        }
        self.known
            .retain(|_, known| known.asked.is_some() || !matches!(known.copy, Copy::None));
        self.taken.retain(|&id, _| kernel.has_character(id));
        let crossed: Vec<(EntityId, ZoneId)> = kernel
            .walkers()
            .map(|walker| walker.state)
            .filter(|state| is_passer(state.id))
            .filter_map(|state| Some((state.id, ground.goes_to(state.position, tick)?)))
            .collect();
        let mut left = 0;
        for (id, to) in crossed {
            if left < MOST_LEAVING && self.hand_over(bus, kernel, (id, to), &mut errands) {
                left += 1;
            }
        }
    }

    /// `CrossBorder` of the model. Whether it left.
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
        let epoch = known.map_or(Epoch::FIRST, |known| known.epoch).next();
        // Whoever is down stays.
        let Some(mut passer) = kernel.let_go(id) else {
            return false;
        };
        passer.taken = self.taken.remove(&id).unwrap_or_default();
        passer.errands = errands(id);
        let crossing = Crossing {
            entity: id,
            epoch,
            frozen_at: kernel.tick(),
            passer,
        };
        let message = MustArrive::Handover(Edge {
            from: self.zone,
            to,
            payload: crossing.encode(),
        });
        // Only a message too large for any bus is refused, and a character is a few kilobytes.
        if let Ok(ticket) = bus.send_until_acknowledged(message) {
            self.leaving.insert(ticket, id);
            let known = self.known.entry(id).or_default();
            known.epoch = epoch;
            known.copy = Copy::Frozen(ticket);
        }
        true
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
