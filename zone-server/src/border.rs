//! Which players this zone has: those that come in, those that cross to a neighbor, and those that a server before
//! this one left in the store.
//!
//! It also tells the neighbors about what is near the line, and carries hits and crashes across. It is `proofs/handover`
//! in code. It never waits (rules 9 and 20): the program calls it before and after each tick, and what takes longer is
//! answered later. Until then, a player that arrives is not in the world.

use std::collections::{BTreeMap, BTreeSet};

use worldsim_bus::{Edge, MustArrive, Passing, ZoneBus, ZoneNews};
use worldsim_core::{EntityId, EntityState, TICKS_PER_SECOND, Tick, Vec3, ZoneId};
use worldsim_network::{FromZone, ZoneEntity};
use worldsim_snapshots::{Answer, Epoch, Question, Record, Store};
use worldsim_world_messages::{Delivery, Ticket};
use worldsim_zone_messages::Load;
use worldsim_zones::ZoneLayout;

use crate::{
    Blow, Drives, Errands, Input, Kernel, Push, RideRecord, Taken, Traveller, Wanted,
    ground::{Ground, MOST_LEAVING},
    hits::{Hit, Sending},
    inhabitants::FIRST_CHARACTER,
    keeper::{Arrival, Keeper, Settled, is_ride},
    passer::Crossing,
    passers::{Passers, is_passer},
    traveller::{Handover, Moving},
};

/// Each player and each ride is saved this often, if something changed: 2.5 s. With the 3 s for which a server goes
/// on when it is cut off, the world goes back by less than 6 s.
pub(crate) const SAVE_EVERY: u64 = 5 * TICKS_PER_SECOND / 2;
/// Another zone has the player, or it is on its way there. Ask again after this long, if its gateway still sends its
/// input here.
const ASK_AGAIN_AFTER: u64 = TICKS_PER_SECOND;
/// The zone that showed an entity is where a hit on it goes first, for this long: 1 s.
const SHOWN_FOR: u64 = TICKS_PER_SECOND;
/// The most players that this zone asks the store about in one tick: made-up ones cannot flood it.
const MOST_ASKED: usize = 200;

/// The players of one zone. `B` carries them to the neighbors, and `S` keeps them.
pub struct Border<B, S> {
    zone: ZoneId,
    ground: Ground,
    /// Where new players appear. The zone that owns it lets them in.
    start: Vec3,
    bus: B,
    store: S,
    entries: BTreeMap<EntityId, Entry>,
    rides: Keeper,
    /// Those on their way to a neighbor.
    leaving: BTreeMap<Ticket, EntityId>,
    /// Everything that the server before this one had is here.
    ready: bool,
    /// The zone that showed each entity last, and at which tick.
    shown_by: BTreeMap<EntityId, (Tick, ZoneId)>,
    hits: Sending<Blow>,
    pushes: Sending<Push>,
    passers: Passers,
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
    Here(Box<Here>),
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
    /// The hits that it took from other zones.
    taken: Taken,
    /// It has just come back into the world, asleep before or read by a new server. If the ground under it went to another
    /// zone meanwhile, it goes there at once: nobody remembers which ground this zone had.
    is_back: bool,
}

enum Outside {
    /// The store has let it in. Its next input makes it appear.
    New,
    Arriving(Box<Arriving>),
    Asleep(Traveller),
}

struct Arriving {
    traveller: Traveller,
    /// Its neighbor still showed it at this tick, so it appears after it.
    shown: Tick,
    drives: Option<Drives>,
}

enum Asked {
    Enter,
    /// About the ride of the handover first, then about the player.
    Ride(Box<Handover>, Delivery),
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
            ground: Ground::new(zone, layout),
            start,
            bus,
            store,
            entries: BTreeMap::new(),
            rides: Keeper::new(zone),
            leaving: BTreeMap::new(),
            ready: false,
            shown_by: BTreeMap::new(),
            hits: Sending::default(),
            pushes: Sending::default(),
            passers: Passers::new(zone),
        }
    }

    /// The world is split like this from the tick `now` on, in every zone. Whoever is on ground that this zone gave away
    /// goes to its new zone, a few in each tick. Call it before [`before`](Self::before), and tell the kernel too.
    pub fn redraw(&mut self, layout: Box<dyn ZoneLayout>, now: Tick) {
        self.ground.redraw(layout, now);
        self.passers.lanes.redraw(now);
    }

    /// Tells the coordinator how much work the zone is. Losing it is harmless: the next one comes in a second.
    pub fn tell(&mut self, load: &Load) {
        let (zone, payload) = (self.zone, load.encode());
        self.bus.send(Passing::Load { zone, payload }).ok();
    }

    /// Tells this server from those before it: no server had this `number` or a higher one before. Rides of the traffic
    /// only change zone if each has its own.
    #[must_use]
    pub fn numbered(mut self, number: u32) -> Self {
        self.passers.lanes.server = number;
        self
    }

    /// The same store holds the lease of the zone.
    pub fn store(&mut self) -> &mut S {
        &mut self.store
    }

    /// The characters that have just arrived with something that a module asked of them, for [`crate::Link::come`]. Call it
    /// after [`before`](Self::before), or their next zone never hears of it.
    pub fn take_errands(&mut self) -> Vec<(EntityId, Errands)> {
        self.passers.take_errands()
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
            self.take(news, kernel, next);
        }
        for (&id, entry) in &mut self.entries {
            let Copy::Here(here) = &mut entry.copy else {
                continue;
            };
            if let Some(Outside::Arriving(arriving)) = &here.outside
                && arriving.shown < next
                && let Some(Outside::Arriving(arriving)) = here.outside.take()
            {
                let ride = arriving.drives.as_ref().map(|drives| drives.id);
                kernel.admit(id, arriving.traveller, arriving.drives);
                if let Some(ride) = ride {
                    self.rides.came(kernel, ride);
                }
            }
        }
        self.passers
            .before((&mut self.bus, &mut self.store), kernel, next);
        self.rides.before(kernel, next);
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
                        kernel.admit(id, traveller.awake(next), None);
                        here.is_back = true;
                    }
                    back
                }
                Some(Outside::Arriving(..)) | None => false,
            };
        }
        if !self.ground.owns(self.start)
            || !self.ready
            || id.0 >= FIRST_CHARACTER
            || *asked >= MOST_ASKED
        {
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

    fn take(&mut self, news: ZoneNews, kernel: &mut impl Kernel, next: Tick) {
        match news {
            ZoneNews::MustArrive {
                delivery,
                message: MustArrive::Handover(edge),
            } => self.receive(kernel, &edge, delivery),
            ZoneNews::MustArrive {
                delivery,
                message: MustArrive::Hit(edge),
            } => {
                if let Some(hit) = Hit::decode(&edge.payload)
                    && self.is_hit(kernel, next, edge.from, hit)
                {
                    self.bus.acknowledge(delivery);
                }
            }
            ZoneNews::MustArrive {
                delivery,
                message: MustArrive::Push(edge),
            } => {
                if let Some(push) = Push::decode(&edge.payload)
                    && kernel.push(push)
                {
                    self.bus.acknowledge(delivery);
                }
            }
            ZoneNews::Passing(Passing::Ghosts(edge)) => self.see(kernel, &edge),
            ZoneNews::Passing(Passing::Lanes(edge)) => self.passers.lanes.hear(&edge),
            ZoneNews::Acknowledged(ticket) => {
                if self.hits.acknowledged(ticket).is_some() {
                    return;
                }
                if let Some(push) = self.pushes.acknowledged(ticket) {
                    kernel.answered(&push, next);
                } else if self.passers.acknowledged(ticket, next) || self.rides.acknowledged(ticket)
                {
                } else if let Some(id) = self.leaving.remove(&ticket)
                    && let Some(entry) = self.entries.get_mut(&id)
                    && matches!(entry.copy, Copy::Frozen { ticket: of, .. } if of == ticket)
                {
                    entry.copy = Copy::None;
                }
            }
            ZoneNews::Passing(Passing::Load { .. }) => {}
        }
    }

    /// What a neighbor has near the line.
    fn see(&mut self, kernel: &mut impl Kernel, edge: &Edge) {
        let Ok(FromZone::States { tick, states }) = FromZone::decode(&edge.payload) else {
            return;
        };
        let states: Vec<EntityState> = states.into_iter().map(|entity| entity.state).collect();
        for state in &states {
            let last = self.shown_by.entry(state.id).or_insert((tick, edge.from));
            if last.0 <= tick {
                *last = (tick, edge.from);
            }
        }
        kernel.show(tick, &states);
    }

    /// `Receive` of the model: whether to answer the hit. If not, it comes again, here or in the zone that has the
    /// target by then.
    fn is_hit(&mut self, kernel: &mut impl Kernel, next: Tick, from: ZoneId, hit: Hit) -> bool {
        let target = hit.target;
        let taken = if target.0 >= FIRST_CHARACTER {
            match self.passers.taken(kernel, target) {
                Ok(taken) => taken,
                Err(is_no_more) => return is_no_more,
            }
        } else {
            let Some(Entry {
                copy: Copy::Here(here),
                ..
            }) = self.entries.get_mut(&target)
            else {
                return false;
            };
            // Its handover, or its record, is here, but it is not yet.
            if matches!(here.outside, Some(Outside::Arriving(..))) {
                return false;
            }
            &mut here.taken
        };
        if taken.take(from, hit) && hit.hurts(next) {
            kernel.hurt(hit.what);
        }
        true
    }

    /// A handover. One that is not taken now comes again.
    fn receive(&mut self, kernel: &mut impl Kernel, edge: &Edge, delivery: Delivery) {
        // The store is still loading this zone, so it would load the player a second time. The two answers could not be
        // told apart.
        if !self.ready {
            return;
        }
        if let Some(crossing) = Crossing::decode(&edge.payload) {
            let ways = (&mut self.bus, &mut self.store);
            self.passers.receive(ways, (edge.from, crossing), delivery);
            return;
        }
        if let Some(moving) = Moving::decode(&edge.payload) {
            let ways = (&mut self.bus, &mut self.store);
            self.rides.receive(ways, moving, delivery);
            return;
        }
        let Some(mut handover) = Handover::decode(&edge.payload) else {
            return;
        };
        let entry = self.entries.entry(handover.entity).or_default();
        if entry.asked.is_some() {
            return;
        }
        if let Some((drives, epoch)) = &handover.drives {
            let driver = handover.entity;
            match self.rides.arrive(&mut self.store, driver, drives, *epoch) {
                Arrival::Asked => {
                    entry.asked = Some(Asked::Ride(Box::new(handover), delivery));
                    return;
                }
                Arrival::Busy => return,
                Arrival::Old => handover.drives = None,
            }
        }
        self.take_player(kernel, handover, delivery);
    }

    /// The store has answered for the ride of a handover, if it has one. `drives` is still there if this zone took it.
    fn take_player(&mut self, kernel: &mut impl Kernel, handover: Handover, delivery: Delivery) {
        let entry = self.entries.entry(handover.entity).or_default();
        // The store has at least the epoch of the copy that is here.
        if entry.epoch() >= handover.epoch {
            self.bus.acknowledge(delivery);
            self.stands_alone(kernel, handover);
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

    /// A new server of the zone before has the player, and this zone the ride.
    fn stands_alone(&mut self, kernel: &mut impl Kernel, handover: Handover) {
        if let Some((drives, _)) = handover.drives {
            kernel.stand(drives.id, &RideRecord::from(&drives), false);
            self.rides.came(kernel, drives.id);
        }
    }

    /// The store has answered for the ride of a handover.
    fn settled(&mut self, kernel: &mut impl Kernel, ride: Settled) {
        let entry = self.entries.entry(ride.driver).or_default();
        match entry.asked.take() {
            Some(Asked::Ride(mut handover, delivery)) => {
                if !ride.taken {
                    handover.drives = None;
                }
                self.take_player(kernel, *handover, delivery);
            }
            asked => entry.asked = asked,
        }
    }

    /// Gives back what is about neither a player nor a ride.
    fn hear(&mut self, answer: Answer, kernel: &mut impl Kernel, next: Tick) -> Option<Answer> {
        match answer {
            Answer::Taken { entity }
            | Answer::Refused { entity, .. }
            | Answer::Loaded { entity, .. }
            | Answer::NotLoaded { entity }
            | Answer::Saved { entity, .. }
                if is_ride(entity) =>
            {
                let ways = (&mut self.bus, &mut self.store);
                if let Some(ride) = self.rides.hear(answer, ways, kernel) {
                    self.settled(kernel, ride);
                }
            }
            Answer::Taken { entity }
            | Answer::Refused { entity, .. }
            | Answer::Loaded { entity, .. }
            | Answer::NotLoaded { entity }
            | Answer::Saved { entity, .. }
                if is_passer(entity) =>
            {
                let ways = (&mut self.bus, &mut self.store);
                self.passers.hear(answer, ways, kernel);
            }
            Answer::Held { .. } | Answer::NotHeld { .. } | Answer::Drawn { .. } => {
                return Some(answer);
            }
            Answer::AllLoaded => self.ready = true,
            Answer::Found { entity, zone } => self.found(kernel, next, entity, zone),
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
                        let outside = Outside::Arriving(Box::new(Arriving {
                            traveller,
                            shown: handover.frozen_at,
                            drives: handover.drives.map(|(drives, _)| drives),
                        }));
                        self.put(
                            entity,
                            Here::new(handover.epoch, saved, connection, outside),
                        );
                        self.bus.acknowledge(delivery);
                    }
                    Some(Asked::Ride(..) | Asked::Load | Asked::Save(..)) | None => {}
                }
            }
            Answer::Refused {
                entity,
                zone,
                epoch,
            } => {
                let entry = self.entries.entry(entity).or_default();
                let asked = entry.asked.take();
                // The answer to an earlier save was lost, by this server or by the one before it.
                if zone == self.zone && epoch > entry.epoch() {
                    entry.asked = Some(Asked::Load);
                    self.store.ask(Question::Load { entity, zone });
                }
                if let Some(Asked::Arrive(handover, delivery)) = asked {
                    self.bus.acknowledge(delivery);
                    self.stands_alone(kernel, *handover);
                }
            }
            Answer::Loaded { entity, record } => self.loaded(kernel, next, entity, record),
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
                        kernel.remove(entity);
                        entry.copy = Copy::None;
                    }
                }
            }
        }
        None
    }

    /// A player that this zone had before.
    fn loaded(&mut self, kernel: &mut impl Kernel, next: Tick, entity: EntityId, record: Record) {
        self.entries.entry(entity).or_default().asked = None;
        let outside = if record.state.is_empty() {
            Outside::New
        } else {
            // A record that a later version wrote stays in the store, for a server that can read it.
            let Some(traveller) = Traveller::decode(&record.state) else {
                return;
            };
            let traveller = traveller.after_a_crash(next);
            if traveller.asleep_since.is_some() {
                Outside::Asleep(traveller)
            } else {
                Outside::Arriving(Box::new(Arriving {
                    traveller,
                    shown: Tick(0),
                    drives: None,
                }))
            }
        };
        let connection = match &outside {
            Outside::Arriving(arriving) => arriving.traveller.connection,
            Outside::New | Outside::Asleep(_) => 0,
        };
        kernel.remove(entity);
        let mut here = Here::new(record.epoch, record.state, connection, outside);
        here.is_back = true;
        self.put(entity, here);
    }

    /// The store says which zone has the target of some hits or pushes.
    fn found(
        &mut self,
        kernel: &mut impl Kernel,
        next: Tick,
        target: EntityId,
        zone: Option<ZoneId>,
    ) {
        self.found_ride(kernel, next, target, zone);
        for ticket in self.hits.hear(next, target, zone) {
            self.bus.give_up(ticket);
        }
        // It came here after the shot.
        if zone == Some(self.zone) {
            for hit in self.hits.to(target) {
                if self.is_hit(kernel, next, self.zone, hit) {
                    self.hits.forget(target, hit.number);
                }
            }
        }
    }

    /// The same for the target of some pushes.
    fn found_ride(
        &mut self,
        kernel: &mut impl Kernel,
        next: Tick,
        target: EntityId,
        zone: Option<ZoneId>,
    ) {
        // The store knows no ride that nobody has driven yet, but a zone still shows it.
        let shown_by = self.shown_by.get(&target).map(|&(_, zone)| zone);
        let zone = zone.or(shown_by);
        let pushes = self.pushes.to(target);
        for ticket in self.pushes.hear(next, target, zone) {
            self.bus.give_up(ticket);
        }
        for push in pushes {
            if zone.is_none() || zone == Some(self.zone) && kernel.push(push.what) {
                self.pushes.forget(target, push.number);
                kernel.answered(&push.what, next);
            }
        }
    }

    /// Sends the hits and the pushes of the last tick, and the earlier ones that go to another zone now.
    fn send_blows(&mut self, kernel: &mut impl Kernel, tick: Tick) {
        for blow in kernel.take_blows() {
            let shown_by = self.shown_by.get(&blow.target).map(|&(_, zone)| zone);
            // Whoever was hit in the picture of a moment ago can have left since. The store will know where it went.
            let left = || self.passers.just_left(blow.target).then_some(self.zone);
            self.hits
                .fire(tick, blow.target, blow, shown_by.or_else(left));
        }
        for push in kernel.take_pushes() {
            let shown_by = self.shown_by.get(&push.target).map(|&(_, zone)| zone);
            self.pushes.fire(tick, push.target, push, shown_by);
        }
        for (to, hit) in self.hits.due(self.zone) {
            let message = MustArrive::Hit(Edge {
                from: self.zone,
                to,
                payload: hit.encode(),
            });
            // Only a message too large for any bus is refused.
            if let Ok(ticket) = self.bus.send_until_acknowledged(message) {
                self.hits.sent(hit, ticket);
            }
        }
        for (to, push) in self.pushes.due(self.zone) {
            let message = MustArrive::Push(Edge {
                from: self.zone,
                to,
                payload: push.what.encode(),
            });
            if let Ok(ticket) = self.bus.send_until_acknowledged(message) {
                self.pushes.sent(push, ticket);
            }
        }
        let mut lost = self.hits.questions(tick);
        lost.extend(self.pushes.questions(tick));
        for entity in lost {
            self.store.ask(Question::Find { entity });
        }
    }

    /// Tells the neighbors about what is near the line. Losing it is harmless: the next tick tells it again.
    fn show(&mut self, kernel: &impl Kernel) {
        let mut near: BTreeMap<ZoneId, Vec<ZoneEntity>> = BTreeMap::new();
        for walker in kernel.walkers() {
            let state = walker.state;
            for zone in self.ground.shown_to(state.position) {
                near.entry(zone).or_default().push(ZoneEntity {
                    state,
                    controlled: None,
                });
            }
        }
        for (to, states) in near {
            let states = FromZone::States {
                tick: kernel.tick(),
                states,
            };
            for payload in states.encode() {
                let edge = Edge {
                    from: self.zone,
                    to,
                    payload,
                };
                // A datagram fits in any message of the bus.
                self.bus.send(Passing::Ghosts(edge)).ok();
            }
        }
    }

    /// The player is here now, instead of whatever was.
    fn put(&mut self, entity: EntityId, here: Here) {
        let entry = self.entries.entry(entity).or_default();
        if let Copy::Frozen { ticket, .. } = entry.copy {
            self.leaving.remove(&ticket);
            self.bus.give_up(ticket);
        }
        entry.copy = Copy::Here(Box::new(here));
    }

    /// Call it after the tick, once the gateways have its states: hands over those that crossed, and saves the others by
    /// turns. Tells the neighbors what they must know.
    pub fn after(&mut self, kernel: &mut impl Kernel) {
        self.after_with(kernel, |_| Errands::default());
    }

    /// The same, with what the modules asked of each character that leaves now: see [`crate::Link::leave`].
    pub fn after_with(
        &mut self,
        kernel: &mut impl Kernel,
        errands: impl FnMut(EntityId) -> Errands,
    ) {
        let tick = kernel.tick();
        // Those that leave now were still here in this tick.
        self.show(kernel);
        self.passers.show_lanes(&mut self.bus, kernel);
        self.send_blows(kernel, tick);
        self.shown_by
            .retain(|_, (at, _)| tick.0.saturating_sub(at.0) < SHOWN_FOR);
        for (id, traveller) in kernel.take_left() {
            if let Some(entry) = self.entries.get_mut(&id)
                && let Copy::Here(here) = &mut entry.copy
            {
                here.outside = Some(Outside::Asleep(traveller.asleep(tick)));
            }
        }
        let players: Vec<(EntityState, u64)> = kernel
            .walkers()
            .filter_map(|walker| {
                let connection = walker.controlled?.connection;
                Some((walker.state, connection))
            })
            .collect();
        let mut with_driver = BTreeSet::new();
        let mut left = 0;
        for (state, connection) in players {
            let id = state.id;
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
            // To get in a ride, it goes to the zone that has the ride, or stays with it.
            let crosses = match kernel.wants(id) {
                Some(Wanted::Here) => None,
                Some(Wanted::Elsewhere(ride)) => self.shown_by.get(&ride).map(|&(_, zone)| zone),
                None if here.is_back && !self.ground.owns(state.position) => {
                    Some(self.ground.owner(state.position))
                }
                None => self.ground.goes_to(state.position, tick),
            };
            here.is_back &= crosses.is_some();
            if let Some(to) = crosses
                && left < MOST_LEAVING
            {
                let ride_epoch = state.aboard.map(|ride| self.rides.leaves_with(ride));
                if ride_epoch == Some(None) {
                    // The store still writes about its ride. It takes a few milliseconds.
                    continue;
                }
                let epoch = here.epoch.next();
                if let Some((mut traveller, drives)) = kernel.release(id) {
                    traveller.taken = std::mem::take(&mut here.taken);
                    let drives = drives.zip(ride_epoch.flatten());
                    if let Some((drives, _)) = &drives {
                        self.rides.forget(drives.id);
                    }
                    let handover = Handover {
                        entity: id,
                        epoch,
                        frozen_at: tick,
                        traveller,
                        drives,
                    };
                    self.hand_over(to, &handover);
                    left += 1;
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
            with_driver.extend(state.aboard);
            if let Some(traveller) = kernel.traveller(id) {
                self.save(id, traveller);
            }
        }
        self.save_the_sleepers(tick);
        let ways = (&mut self.bus, &mut self.store);
        self.passers.after(ways, kernel, &self.ground, errands);
        // Until then, the store may still be reading what is written now.
        if self.ready {
            self.rides.part(&mut self.bus, kernel, &self.ground);
            self.rides.save(&mut self.store, kernel, &with_driver);
        }
    }

    fn hand_over(&mut self, to: ZoneId, handover: &Handover) {
        let message = MustArrive::Handover(Edge {
            from: self.zone,
            to,
            payload: handover.encode(),
        });
        // Only a message too large for any bus is refused, and a player is under a kilobyte.
        if let Ok(ticket) = self.bus.send_until_acknowledged(message) {
            let Handover { entity, epoch, .. } = *handover;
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
            .filter_map(|(&id, entry)| {
                let Copy::Here(here) = &entry.copy else {
                    return None;
                };
                let Some(Outside::Asleep(traveller)) = &here.outside else {
                    return None;
                };
                let new = here.connection != 0 || here.saved.is_empty();
                new.then(|| (id, traveller.clone()))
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
        let Some(entry) = self.entries.get_mut(&entity) else {
            return;
        };
        let Copy::Here(here) = &entry.copy else {
            return;
        };
        let connection = traveller.connection;
        let traveller = Traveller {
            taken: here.taken.clone(),
            ..traveller.for_the_store()
        };
        let state = traveller.encode();
        if here.saved != state {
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
    fn new(epoch: Epoch, saved: Vec<u8>, connection: u64, mut outside: Outside) -> Self {
        let taken = match &mut outside {
            Outside::New => Taken::default(),
            Outside::Arriving(arriving) => std::mem::take(&mut arriving.traveller.taken),
            Outside::Asleep(traveller) => std::mem::take(&mut traveller.taken),
        };
        Self {
            taken,
            epoch,
            saved,
            connection,
            outside: Some(outside),
            is_back: false,
        }
    }
}
