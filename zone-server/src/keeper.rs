//! The rides that someone drove in this zone, each with a record and an epoch of its own in the store.
//!
//! It is `proofs/ride` in code, and [`crate::Border`] does the half of the drivers. No record says who drives: after a
//! crash the ride stands where it was saved, and its driver is on foot.

use std::collections::{BTreeMap, BTreeSet};

use worldsim_core::{EntityId, Tick, ZoneId};
use worldsim_snapshots::{Answer, Epoch, Question, Record, Store};

use crate::{Drives, FIRST_PARKED, Kernel, RideRecord, border::SAVE_EVERY};

pub(crate) struct Keeper {
    zone: ZoneId,
    kept: BTreeMap<EntityId, Kept>,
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
        store: &mut impl Store,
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
        // that is no more, and one that a later version wrote stays in the store.
        if kernel.ride(ride).is_none()
            && !RideRecord::decode(&record.state).is_some_and(|state| kernel.stand(ride, &state))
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
