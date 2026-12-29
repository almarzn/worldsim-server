//! The entities of other zones, as those zones showed them in the last ticks.

use std::collections::BTreeMap;

use worldsim_core::{EntityId, EntityState, Health, Tick, Vec3};

use crate::{rides::FIRST_PARKED, shots::LOOKS_BACK, traffic::FIRST_RIDE};

/// Each with its states of the last ticks, oldest first and never empty. Every zone tells of its own, and any message can
/// be lost: so what is missing of one says nothing about another.
#[derive(Default)]
pub(crate) struct Others(BTreeMap<EntityId, Vec<(Tick, EntityState)>>);

impl Others {
    /// States come late, or twice.
    pub(crate) fn show(&mut self, tick: Tick, state: EntityState) {
        let states = self.0.entry(state.id).or_default();
        let at = states.partition_point(|&(earlier, _)| earlier < tick);
        if states.get(at).is_none_or(|&(same, _)| same != tick) {
            states.insert(at, (tick, state));
        }
    }

    /// Forgets the states too old to look at in the tick `now`, and whoever has no other.
    pub(crate) fn forget(&mut self, now: Tick) {
        self.0.retain(|_, states| {
            states.retain(|&(tick, _)| now.0.saturating_sub(tick.0) <= LOOKS_BACK);
            !states.is_empty()
        });
    }

    /// Everyone, as last shown.
    pub(crate) fn last(&self) -> impl Iterator<Item = EntityState> + '_ {
        self.0
            .values()
            .filter_map(|states| states.last().map(|&(_, state)| state))
    }

    /// The rides that no traffic drives, each with the tick at which it was last shown.
    pub(crate) fn rides(&self) -> impl Iterator<Item = (Tick, EntityState)> + '_ {
        let rides = self.0.range(EntityId(FIRST_PARKED)..);
        rides.filter_map(|(_, states)| states.last().copied())
    }

    /// One, as last shown.
    pub(crate) fn get(&self, id: EntityId) -> Option<EntityState> {
        self.0.get(&id)?.last().map(|&(_, state)| state)
    }

    /// Where each body stood at `seen`.
    pub(crate) fn at(&self, seen: Tick) -> impl Iterator<Item = (EntityId, Vec3)> + '_ {
        self.0
            .iter()
            .filter_map(move |(&id, states)| Some((id, stood(states, seen)?)))
    }

    /// One that is here now. Gives back where it stood at any tick.
    pub(crate) fn take(&mut self, id: EntityId) -> impl Fn(Tick) -> Option<Vec3> + use<> {
        let states = self.0.remove(&id).unwrap_or_default();
        move |seen| stood(&states, seen)
    }
}

/// By the newest state that is not later than `seen`, or else the oldest one. `None` if there was no one to hit.
fn stood(states: &[(Tick, EntityState)], seen: Tick) -> Option<Vec3> {
    let after = states.partition_point(|&(tick, _)| tick <= seen);
    let (_, state) = states.get(after.saturating_sub(1))?;
    (state.id.0 < FIRST_RIDE && state.health != Health::NONE).then_some(state.position)
}
