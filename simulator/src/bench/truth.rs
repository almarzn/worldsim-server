use std::collections::BTreeMap;

use worldsim_core::{EntityId, EntityState, Tick};

use crate::bench::screen::{TICK_MS, world_time};

/// Two positions further apart in time than this say nothing about what is between them: 500 ms.
const LONGEST_HOLE: u64 = 10;
/// When a player comes back, the server may put it elsewhere. It is then further away than its speed explains, by at
/// least this many meters: more than what rounding loses on the network.
const PUT_ELSEWHERE: f64 = 0.05;
/// How long positions are kept: 5 s.
const KEPT: u64 = 100;

/// Where the server had everyone, tick by tick.
#[derive(Debug, Default)]
pub struct Truth {
    entities: BTreeMap<EntityId, BTreeMap<u64, Place>>,
}

/// An entity at one instant.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    pub(crate) position: [f64; 2],
    /// Meters per second.
    pub(crate) speed: f64,
}

impl Truth {
    pub fn note(&mut self, tick: Tick, state: &EntityState) {
        let place = Place {
            position: [state.position.x, state.position.y].map(f64::from),
            speed: f64::from(state.velocity.x.hypot(state.velocity.y)),
        };
        self.entities
            .entry(state.id)
            .or_default()
            .insert(tick.0, place);
    }

    pub(crate) fn entities(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.entities.keys().copied()
    }

    /// Forgets what is too old to be asked for.
    pub fn forget(&mut self, now: Tick) {
        let oldest = now.0.saturating_sub(KEPT);
        self.entities.retain(|_, ticks| {
            *ticks = ticks.split_off(&oldest);
            !ticks.is_empty()
        });
    }

    /// The entity at the time `at` of the world. `None` if the server did not have it then or put it elsewhere, or if
    /// nobody knows.
    pub(crate) fn place(&self, entity: EntityId, at: f64) -> Option<Place> {
        let ticks = self.entities.get(&entity)?;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a time of the world is a tick, in milliseconds"
        )]
        let tick = (at / TICK_MS).floor() as u64;
        let (&before, from) = ticks.range(..=tick).next_back()?;
        let (&after, to) = ticks.range(tick + 1..).next()?;
        if after - before > LONGEST_HOLE {
            return None;
        }
        let lasts = world_time(after) - world_time(before);
        let east = to.position[0] - from.position[0];
        let north = to.position[1] - from.position[1];
        let way = east.hypot(north);
        if way > from.speed.max(to.speed) * lasts / 1000.0 + PUT_ELSEWHERE {
            return None;
        }
        let share = (at - world_time(before)) / lasts;
        Some(Place {
            position: [
                from.position[0] + east * share,
                from.position[1] + north * share,
            ],
            speed: way / lasts * 1000.0,
        })
    }
}
