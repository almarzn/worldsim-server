use std::{collections::BTreeMap, time::Duration};

use worldsim_core::{EntityId, TICKS_PER_SECOND};
use worldsim_network::View;

// The same as in `play/page/app.js`. A test compares them.
/// Others are shown this far behind the newest state, so that there is one on each side.
pub(crate) const BEHIND_MS: f64 = 100.0;
/// Past the newest state, an entity goes on at its velocity for this long at most.
pub(crate) const EXTRAPOLATE_MS: f64 = 100.0;

/// How many states of an entity it keeps.
const KEPT: usize = 8;

/// The milliseconds between two ticks.
#[expect(clippy::cast_precision_loss, reason = "20 is exact")]
pub(crate) const TICK_MS: f64 = 1000.0 / TICKS_PER_SECOND as f64;

/// The time of the world, in milliseconds.
pub(crate) fn world_time(tick: u64) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "f64 is exact up to the largest tick"
    )]
    let tick = tick as f64;
    tick * TICK_MS
}

#[derive(Clone, Copy, Debug)]
struct Sample {
    at: f64,
    position: [f64; 2],
    velocity: [f64; 2],
}

/// Where the page would draw the other players: the rule of `play/page/app.js`, without the picture.
///
/// The player's own character is not here. The page guesses it from the keys and the walls, and that rule only exists
/// there.
#[derive(Debug, Default)]
pub struct Screen {
    newest: u64,
    /// The time of the world less the time here, in milliseconds.
    clock: Option<f64>,
    others: BTreeMap<EntityId, Vec<Sample>>,
}

impl Screen {
    /// Takes what the client knows now.
    pub fn hear(&mut self, now: Duration, view: &View) {
        let tick = view.tick().0;
        if tick > self.newest {
            self.newest = tick;
            let offset = world_time(tick) - milliseconds(now);
            self.clock = Some(match self.clock {
                Some(clock) if offset <= clock && clock - offset <= 1000.0 => {
                    clock + (offset - clock) * 0.05
                }
                _ => offset,
            });
        }
        let mut others = BTreeMap::new();
        for sighting in view.others() {
            let state = sighting.state;
            let mut samples = self.others.remove(&state.id).unwrap_or_default();
            let at = world_time(sighting.tick.0);
            if samples.last().is_none_or(|last| last.at < at) {
                samples.push(Sample {
                    at,
                    position: [state.position.x, state.position.y].map(f64::from),
                    velocity: [state.velocity.x, state.velocity.y].map(f64::from),
                });
                if samples.len() > KEPT {
                    samples.remove(0);
                }
            }
            others.insert(state.id, samples);
        }
        self.others = others;
    }

    /// The time of the world that a picture drawn now shows, in milliseconds. `None` before the first state.
    pub fn shows(&self, now: Duration) -> Option<f64> {
        Some(milliseconds(now) + self.clock? - BEHIND_MS)
    }

    /// Where each other entity is in a picture of the time `at`. Without those that appeared later than that.
    pub fn picture(&self, at: f64) -> impl Iterator<Item = (EntityId, [f64; 2])> + '_ {
        self.others
            .iter()
            .filter_map(move |(&id, samples)| Some((id, between(samples, at)?)))
    }
}

pub(crate) fn milliseconds(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.0
}

fn between(samples: &[Sample], at: f64) -> Option<[f64; 2]> {
    let newest = samples.last()?;
    if at >= newest.at {
        let seconds = (at - newest.at).min(EXTRAPOLATE_MS) / 1000.0;
        let [x, y] = newest.position;
        return Some([
            x + newest.velocity[0] * seconds,
            y + newest.velocity[1] * seconds,
        ]);
    }
    let after = samples.iter().position(|sample| sample.at > at)?;
    let next = &samples[after];
    // Before its first state, the page already draws it there, still. It has just appeared, so that is no freeze.
    let before = &samples[after.checked_sub(1)?];
    let share = (at - before.at) / (next.at - before.at);
    let along =
        |axis: usize| before.position[axis] + (next.position[axis] - before.position[axis]) * share;
    Some([along(0), along(1)])
}
