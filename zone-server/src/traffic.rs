//! What goes along the lanes, driven by nobody: each ride follows whoever is ahead, gives way at junctions and brakes
//! for people.
//!
//! Why the junctions cannot lock up: a ride enters a turn only with a grant for its whole way to a stretch with room for
//! it, with nobody waiting on the way, so whoever holds a turn can always drive on, and whoever waits holds none.
//! Waiting can therefore only go in a circle when a whole ring of lanes is full, and one that has found no room for
//! 10 s picks another way, which takes most rings apart.
//!
//! Lanes that join must join through the turns of a junction: nothing else keeps two rides apart there.

mod driving;
mod grants;
mod people;
mod place;
mod rider;
mod road;

use worldsim_core::{EntityId, EntityState, Health, StanceId, TICKS_PER_SECOND, Universe, Vec3};
use worldsim_navigation::Lanes;

use crate::inhabitants::FIRST_CHARACTER;
use grants::Junctions;
use people::People;
use rider::Rider;
use road::{Forks, Road};

/// The first ID of a ride, and the others follow. No player can have these, and JavaScript holds them exactly.
pub const FIRST_RIDE: u64 = FIRST_CHARACTER + (1 << 51);
/// The gap between two that stand, in meters.
const STANDSTILL: f32 = 2.0;
/// In seconds.
#[expect(clippy::cast_precision_loss, reason = "20 is exact")]
const TICK: f32 = 1.0 / TICKS_PER_SECOND as f32;

#[expect(
    clippy::cast_possible_truncation,
    reason = "the ticks of a second are a few"
)]
const fn seconds(count: u64) -> u32 {
    (count * TICKS_PER_SECOND) as u32
}

pub(crate) struct Traffic {
    lanes: Lanes,
    forks: Forks,
    junctions: Junctions,
    /// Their places here give their IDs.
    riders: Vec<Rider>,
}

impl Traffic {
    /// Places up to `count` rides of `universe` on `lanes`, near `start` first.
    pub(crate) fn new(universe: &dyn Universe, lanes: Lanes, count: usize, start: Vec3) -> Self {
        let riders = place::riders(universe, &lanes, count, start);
        Self {
            forks: Forks::new(&lanes),
            junctions: Junctions::new(lanes.len()),
            lanes,
            riders,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.riders.len()
    }

    /// In the order of their IDs.
    pub(crate) fn states(&self) -> impl Iterator<Item = EntityState> + '_ {
        (FIRST_RIDE..)
            .zip(&self.riders)
            .map(|(id, rider)| EntityState {
                id: EntityId(id),
                kind: rider.ride.kind,
                stance: StanceId::default(),
                health: Health::FULL,
                position: rider.position,
                velocity: rider.velocity,
                heading: rider.heading,
            })
    }

    /// Moves every ride by one tick. `people` is where everyone else stood at the end of the last one.
    pub(crate) fn step(&mut self, people: impl Iterator<Item = Vec3>) {
        for rider in &mut self.riders {
            rider.look_ahead(&self.lanes, driving::horizon(rider));
        }
        let road = Road::new(&self.lanes, &self.riders);
        self.junctions.grant(&self.lanes, &road, &mut self.riders);
        let people = People::new(people);
        // All decide from where everyone was, then all move.
        let moves: Vec<driving::Decision> = (0..self.riders.len())
            .map(|number| {
                driving::decide(
                    &self.lanes,
                    &self.forks,
                    &road,
                    &people,
                    &self.riders,
                    number,
                )
            })
            .collect();
        for (rider, decision) in self.riders.iter_mut().zip(moves) {
            rider.drive(&self.lanes, &mut self.junctions, &decision);
        }
    }
}
