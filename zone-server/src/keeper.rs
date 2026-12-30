//! The rides that someone drove in this zone, each with a record and an epoch of its own in the store.
//!
//! It is `proofs/ride` in code, and [`crate::Border`] does the half of the drivers. No record says who drives: after a
//! crash the ride stands where it was saved, and its driver is on foot.

use std::collections::{BTreeMap, BTreeSet};

use worldsim_bus::{Edge, MustArrive, ZoneBus};
use worldsim_core::{EntityId, Tick, ZoneId};
use worldsim_snapshots::{Answer, Epoch, Question, Record, Store};

use worldsim_world_messages::{Delivery, Ticket};

use crate::{
    Drives, FIRST_PARKED, Kernel, RideRecord,
    border::SAVE_EVERY,
    ground::{Ground, MOST_LEAVING},
    traveller::Moving,
};

pub(crate) struct Keeper {
    zone: ZoneId,
    kept: BTreeMap<EntityId, Kept>,
    /// The rides that left alone, until the next zone says that they arrived.
    leaving: BTreeMap<Ticket, EntityId>,
    /// Those that came alone. Their neighbor still showed each one at this tick, so it appears after it.
    arriving: BTreeMap<EntityId, (RideRecord, Tick)>,
}

struct Kept {
    /// 0 until the store has answered for the first time.
    epoch: Epoch,
    /// What the store has of it.
    saved: Vec<u8>,
    /// One question at a time, so that a ride never leaves while the store still writes about it.
    asked: Option<Asked>,
    /// The next save, if nobody drives it.
    save_at: Tick,
    /// `false` while the store has not answered for its driver.
    in_world: bool,
}

enum Asked {
    /// The first record of a ride of this zone.
    Write(Vec<u8>),
    /// It comes from another zone with this driver.
    Arrive {
        driver: EntityId,
        epoch: Epoch,
        state: Vec<u8>,
    },
    /// It comes alone.
    ArriveAlone(Moving, Delivery),
    Save(Vec<u8>),
    Load,
}

/// What happens to the ride of a handover.
pub(crate) enum Arrival {
    /// [`Keeper::hear`] says it later.
    Asked,
    /// The store still writes about it. The handover comes again.
    Busy,
    /// The ride was already here since then.
    Old,
}

/// The store has answered for a ride that comes with `driver`.
#[derive(Clone, Copy)]
pub(crate) struct Settled {
    pub(crate) driver: EntityId,
    /// Whether this zone has the ride now. If not, the driver comes on foot.
    pub(crate) taken: bool,
}

/// Whether a record with this ID is one of a ride.
pub(crate) fn is_ride(entity: EntityId) -> bool {
    entity.0 >= FIRST_PARKED
}

impl Keeper {
    pub(crate) fn new(zone: ZoneId) -> Self {
        Self {
            zone,
            kept: BTreeMap::new(),
            leaving: BTreeMap::new(),
            arriving: BTreeMap::new(),
        }
    }

    /// The epoch with which this ride can leave now. `None` if the store has not answered yet.
    pub(crate) fn leaves_with(&self, ride: EntityId) -> Option<Epoch> {
        let kept = self.kept.get(&ride)?;
        kept.asked.is_none().then(|| kept.epoch.next())
    }

    /// It left with its driver.
    pub(crate) fn forget(&mut self, ride: EntityId) {
        self.kept.remove(&ride);
    }

    /// `TakeRide` of the model: asks the store for a ride that comes with `driver`.
    pub(crate) fn arrive(
        &mut self,
        store: &mut impl Store,
        driver: EntityId,
        ride: &Drives,
        epoch: Epoch,
    ) -> Arrival {
        let kept = self.kept.entry(ride.id).or_insert_with(Kept::unknown);
        if kept.asked.is_some() {
            return Arrival::Busy;
        }
        if kept.epoch >= epoch {
            return Arrival::Old;
        }
        let state = RideRecord::from(ride).encode();
        kept.asked = Some(Asked::Arrive {
            driver,
            epoch,
            state: state.clone(),
        });
        let record = Record {
            zone: self.zone,
            epoch,
            state,
        };
        store.ask(Question::Take {
            entity: ride.id,
            record,
        });
        Arrival::Asked
    }

    /// Before the tick `next`: puts those that came alone in the world.
    pub(crate) fn before(&mut self, kernel: &mut impl Kernel, next: Tick) {
        let due = |_: &EntityId, (_, shown): &mut (RideRecord, Tick)| *shown < next;
        for (ride, (record, _)) in self.arriving.extract_if(.., due) {
            kernel.stand(ride, &record, true);
            let known = kernel.ride(ride).is_some();
            if known && let Some(kept) = self.kept.get_mut(&ride) {
                kept.in_world = true;
            } else {
                // The universe knows no such ride. Its record stays, for a server that does.
                self.kept.remove(&ride);
            }
        }
    }

    /// `CrossAlone` of the model: hands over the rides whose places are on the ground of other zones, a few in each tick.
    pub(crate) fn part(
        &mut self,
        bus: &mut impl ZoneBus,
        kernel: &mut impl Kernel,
        ground: &Ground,
    ) {
        let tick = kernel.tick();
        let mut left = 0;
        for ride in kernel.strays() {
            // The store hears of it first. From then on, no crash can lose it.
            let kept = self.kept.entry(ride).or_insert_with(|| Kept {
                in_world: true,
                ..Kept::unknown()
            });
            if kept.asked.is_some() || kept.epoch == Epoch::default() || left == MOST_LEAVING {
                continue;
            }
            let epoch = kept.epoch.next();
            let Some(record) = kernel.part(ride) else {
                continue;
            };
            let to = ground.owner(record.position);
            let moving = Moving {
                ride,
                epoch,
                frozen_at: tick,
                record,
            };
            let message = MustArrive::Handover(Edge {
                from: self.zone,
                to,
                payload: moving.encode(),
            });
            self.kept.remove(&ride);
            // Only a message too large for any bus is refused.
            if let Ok(ticket) = bus.send_until_acknowledged(message) {
                self.leaving.insert(ticket, ride);
            }
            left += 1;
        }
    }

    /// Whether the ticket was one of a ride alone.
    pub(crate) fn acknowledged(&mut self, ticket: Ticket) -> bool {
        self.leaving.remove(&ticket).is_some()
    }

    /// `TakeRide` of the model, without a driver. One that is not taken now comes again.
    pub(crate) fn receive(
        &mut self,
        (bus, store): (&mut impl ZoneBus, &mut impl Store),
        moving: Moving,
        delivery: Delivery,
    ) {
        if !is_ride(moving.ride) {
            return;
        }
        let kept = self.kept.entry(moving.ride).or_insert_with(Kept::unknown);
        if kept.asked.is_some() {
            return;
        }
        if kept.epoch >= moving.epoch {
            bus.acknowledge(delivery);
            return;
        }
        store.ask(Question::Take {
            entity: moving.ride,
            record: Record {
                zone: self.zone,
                epoch: moving.epoch,
                state: moving.record.encode(),
            },
        });
        kept.asked = Some(Asked::ArriveAlone(moving, delivery));
    }

    /// Whether the ride came into the world, after its driver was let in or refused.
    pub(crate) fn came(&mut self, kernel: &impl Kernel, ride: EntityId) {
        if kernel.ride(ride).is_none() {
            // The universe knows no such ride. Its record stays, for a server that does.
            self.forget(ride);
        } else if let Some(kept) = self.kept.get_mut(&ride) {
            kept.in_world = true;
        }
    }

    /// An answer about a ride.
    pub(crate) fn hear(
        &mut self,
        answer: Answer,
        (bus, store): (&mut impl ZoneBus, &mut impl Store),
        kernel: &mut impl Kernel,
    ) -> Option<Settled> {
        match answer {
            Answer::Taken { entity } => {
                let kept = self.kept.get_mut(&entity)?;
                match kept.asked.take()? {
                    Asked::Write(state) => {
                        kept.epoch = Epoch::FIRST;
                        kept.saved = state;
                        None
                    }
                    Asked::Arrive {
                        driver,
                        epoch,
                        state,
                    } => {
                        // An old copy, from before this zone lost it.
                        kernel.remove(entity);
                        *kept = Kept {
                            epoch,
                            saved: state,
                            ..Kept::unknown()
                        };
                        Some(Settled {
                            driver,
                            taken: true,
                        })
                    }
                    Asked::ArriveAlone(moving, delivery) => {
                        // An old copy, from before this zone lost it.
                        kernel.remove(entity);
                        *kept = Kept {
                            epoch: moving.epoch,
                            saved: moving.record.encode(),
                            ..Kept::unknown()
                        };
                        let arriving = (moving.record, moving.frozen_at);
                        self.arriving.insert(entity, arriving);
                        bus.acknowledge(delivery);
                        None
                    }
                    Asked::Save(_) | Asked::Load => None,
                }
            }
            Answer::Refused {
                entity,
                zone,
                epoch,
            } => {
                let kept = self.kept.get_mut(&entity)?;
                let asked = kept.asked.take();
                if zone != self.zone {
                    kernel.remove(entity);
                    self.forget(entity);
                } else if epoch > kept.epoch {
                    // The answer to an earlier question was lost, by this server or by the one before it.
                    kept.asked = Some(Asked::Load);
                    store.ask(Question::Load { entity, zone });
                }
                if let Some(Asked::ArriveAlone(_, delivery)) = asked {
                    bus.acknowledge(delivery);
                    return None;
                }
                match asked {
                    Some(Asked::Arrive { driver, .. }) => Some(Settled {
                        driver,
                        taken: false,
                    }),
                    _ => None,
                }
            }
            Answer::Loaded { entity, record } => {
                self.load(kernel, entity, record);
                None
            }
            Answer::NotLoaded { entity }
            | Answer::Saved {
                entity,
                done: false,
            } => {
                // Another zone has it, so what is here is a copy too many.
                kernel.remove(entity);
                self.forget(entity);
                None
            }
            Answer::Saved { entity, done: true } => {
                let kept = self.kept.get_mut(&entity)?;
                if let Some(Asked::Save(state)) = kept.asked.take() {
                    kept.saved = state;
                }
                if kept.saved.is_empty() {
                    self.forget(entity);
                }
                None
            }
            Answer::Held { .. }
            | Answer::NotHeld { .. }
            | Answer::Found { .. }
            | Answer::Drawn { .. }
            | Answer::AllLoaded => None,
        }
    }

    fn load(&mut self, kernel: &mut impl Kernel, ride: EntityId, record: Record) {
        self.forget(ride);
        // Its place is where it is now, if it is still in the world. Otherwise the record says it. An empty one is a ride
        // that is no more, and one that a later version wrote stays in the store. One that stands in its place has it, even on
        // ground that went to another zone since: it goes there with its place.
        if kernel.ride(ride).is_none()
            && !RideRecord::decode(&record.state)
                .is_some_and(|state| kernel.stand(ride, &state, state.stands_at_home()))
        {
            return;
        }
        let kept = Kept {
            epoch: record.epoch,
            saved: record.state,
            in_world: true,
            ..Kept::unknown()
        };
        self.kept.insert(ride, kept);
    }

    /// Call it after the tick, once this zone has loaded all that it had: saves the rides that someone drove. Those in
    /// `with_driver` are saved now, together with whoever drives them, so that a crash puts both at the same place. The
    /// others have their turns.
    pub(crate) fn save(
        &mut self,
        store: &mut impl Store,
        kernel: &impl Kernel,
        with_driver: &BTreeSet<EntityId>,
    ) {
        let tick = kernel.tick();
        for ride in kernel.used_rides() {
            self.kept.entry(ride).or_insert_with(|| Kept {
                in_world: true,
                ..Kept::unknown()
            });
        }
        for (&entity, kept) in &mut self.kept {
            if kept.asked.is_some() || !kept.in_world {
                continue;
            }
            let ride = kernel.ride(entity);
            let is_new = kept.epoch == Epoch::default();
            let due = is_new || ride.is_none() || kept.save_at <= tick;
            if !due && !with_driver.contains(&entity) {
                continue;
            }
            kept.save_at = Tick(tick.0 + SAVE_EVERY);
            // A ride that is no more leaves an empty record: without it, a late handover would bring it back.
            let state = ride.map_or_else(Vec::new, |ride| ride.encode());
            if state == kept.saved {
                continue;
            }
            let record = Record {
                zone: self.zone,
                epoch: kept.epoch.max(Epoch::FIRST),
                state: state.clone(),
            };
            if is_new {
                kept.asked = Some(Asked::Write(state));
                store.ask(Question::Take { entity, record });
            } else {
                kept.asked = Some(Asked::Save(state));
                store.ask(Question::Save { entity, record });
            }
        }
    }
}

impl Kept {
    fn unknown() -> Self {
        Self {
            epoch: Epoch::default(),
            saved: Vec::new(),
            asked: None,
            save_at: Tick(0),
            in_world: false,
        }
    }
}
