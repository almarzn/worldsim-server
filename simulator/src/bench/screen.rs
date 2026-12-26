use std::{collections::BTreeMap, time::Duration};

use worldsim_core::{EntityId, TICKS_PER_SECOND};
use worldsim_network::View;

// The same as in `play/page/app.js`. A test compares them.
/// Others are shown this far behind the newest state, so that there is one on each side.
pub(crate) const BEHIND_MS: f64 = 100.0;
/// Past the newest state, an entity goes on at its velocity for this long at most.
pub(crate) const EXTRAPOLATE_MS: f64 = 300.0;
/// A new state can put an entity elsewhere than where it was drawn. The gap fades with this time constant.
const FADE_MS: f64 = 100.0;
/// A gap longer than this, in meters, plus what the entity covers while it is guessed, is shown at once: the world has
/// put it elsewhere.
const SNAP_M: f64 = 4.0;
/// A driver sees the others this far ahead of the newest state at most.
const MOST_LEAD_MS: f64 = 200.0;
/// The age of the newest state changes with each packet. This follows it with this time constant, or the others would
/// speed up and slow down all the time.
const LEAD_SETTLES_MS: f64 = 1000.0;
/// How much of the time that passes this changes by at most, so that nobody jumps.
const LEAD_CHANGES: f64 = 0.3;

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
    position: [f64; 3],
    velocity: [f64; 3],
}

/// Another entity on the screen.
#[derive(Debug, Default)]
struct Other {
    samples: Vec<Sample>,
    /// From where the samples say to where it was drawn, when the last one came.
    gap: [f64; 3],
    /// When that was, in milliseconds.
    since: f64,
}

impl Other {
    fn hear(&mut self, sample: Sample) {
        self.samples.push(sample);
        if self.samples.len() > KEPT {
            self.samples.remove(0);
        }
    }

    /// From now on, the gap goes from the place at `at` to `drawn`.
    fn keep(&mut self, now: f64, at: f64, drawn: [f64; 3]) {
        self.since = now;
        self.gap = [0.0; 3];
        if let Some(place) = between(&self.samples, at) {
            let gap = [0, 1, 2].map(|axis| drawn[axis] - place[axis]);
            // The guess used the velocity of the state before. After a crash, the newest one is 0.
            let speeds = self.samples.iter().rev().take(2);
            let speed = speeds
                .map(|sample| length(sample.velocity))
                .fold(0.0, f64::max);
            if length(gap) <= SNAP_M + speed * EXTRAPOLATE_MS / 1000.0 {
                self.gap = gap;
            }
        }
    }

    /// Where it is in a picture drawn at `now`, that shows the time `at` of the world.
    fn drawn(&self, now: f64, at: f64) -> Option<[f64; 3]> {
        let place = between(&self.samples, at)?;
        let left = (-(now - self.since) / FADE_MS).exp();
        Some([0, 1, 2].map(|axis| place[axis] + self.gap[axis] * left))
    }
}

/// Where the page would draw the other players: the rule of `play/page/app.js`, without the picture, and in three
/// dimensions.
///
/// The player's own character is not here. The page guesses it from the keys and the walls, and that rule only exists
/// there.
#[derive(Debug)]
pub struct Screen {
    /// How far from the newest state the others are drawn, in milliseconds.
    leads: f64,
    newest: u64,
    /// The time of the world less the time here, in milliseconds.
    clock: Option<f64>,
    others: BTreeMap<EntityId, Other>,
}

impl Default for Screen {
    fn default() -> Self {
        Self {
            leads: -BEHIND_MS,
            newest: 0,
            clock: None,
            others: BTreeMap::new(),
        }
    }
}

impl Screen {
    /// `passed` more has gone by at the wheel. The screen comes to show the others where they are by the time that the
    /// zone hears of this player, which is `age` after the newest state.
    pub fn drive(&mut self, passed: Duration, age: Duration) {
        let most = milliseconds(passed) * LEAD_CHANGES;
        let goal = milliseconds(age).min(MOST_LEAD_MS);
        let gently = (goal - self.leads) * milliseconds(passed) / LEAD_SETTLES_MS;
        self.leads += gently.clamp(-most, most);
    }

    /// Takes what the client knows now.
    pub fn hear(&mut self, now: Duration, view: &View) {
        let shown = self.shows(now);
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
        let next = self.shows(now);
        let now = milliseconds(now);
        let mut others = BTreeMap::new();
        for sighting in view.others() {
            let state = sighting.state;
            let mut other = self.others.remove(&state.id).unwrap_or_default();
            let drawn = shown.and_then(|shown| other.drawn(now, shown));
            let at = world_time(sighting.tick.0);
            let newer = other.samples.last().is_none_or(|last| last.at < at);
            if newer {
                other.hear(Sample {
                    at,
                    position: [state.position.x, state.position.y, state.position.z].map(f64::from),
                    velocity: [state.velocity.x, state.velocity.y, state.velocity.z].map(f64::from),
                });
            }
            // A change of the clock moves those without a new state too.
            if let (Some(drawn), Some(next)) = (drawn, next)
                && (newer || shown != Some(next))
            {
                other.keep(now, next, drawn);
            }
            others.insert(state.id, other);
        }
        self.others = others;
    }

    /// The time of the world that a picture drawn now shows, in milliseconds. `None` before the first state.
    pub fn shows(&self, now: Duration) -> Option<f64> {
        Some(milliseconds(now) + self.clock? + self.leads)
    }

    /// Where each other entity is in a picture drawn at `now`, that shows the time `at` of the world. Without those that
    /// appeared later than that.
    pub fn picture(
        &self,
        now: Duration,
        at: f64,
    ) -> impl Iterator<Item = (EntityId, [f64; 3])> + '_ {
        let now = milliseconds(now);
        self.others
            .iter()
            .filter_map(move |(&id, other)| Some((id, other.drawn(now, at)?)))
    }
}

pub(crate) fn milliseconds(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.0
}

fn length([x, y, z]: [f64; 3]) -> f64 {
    x.hypot(y).hypot(z)
}

fn between(samples: &[Sample], at: f64) -> Option<[f64; 3]> {
    let newest = samples.last()?;
    if at >= newest.at {
        let seconds = (at - newest.at).min(EXTRAPOLATE_MS) / 1000.0;
        return Some([0, 1, 2].map(|axis| newest.position[axis] + newest.velocity[axis] * seconds));
    }
    let after = samples.iter().position(|sample| sample.at > at)?;
    let next = &samples[after];
    // Before its first state, the page already draws it there, still. It has just appeared, so that is no freeze.
    let before = &samples[after.checked_sub(1)?];
    let share = (at - before.at) / (next.at - before.at);
    let along =
        |axis: usize| before.position[axis] + (next.position[axis] - before.position[axis]) * share;
    Some([0, 1, 2].map(along))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture every 10 ms. The states of `path` come every 4 ticks, as in a crowd, without the one that starts at
    /// `lost`. `path` gives the place and the velocity at a time in seconds. Returns how far each picture is from the
    /// truth, and how much each step differs from the true one, at most.
    fn follow(lost: u32, path: impl Fn(f64) -> ([f64; 2], [f64; 2])) -> (f64, f64) {
        let mut other = Other::default();
        let flat = |[x, y]: [f64; 2]| [x, y, 0.0];
        let mut before: Option<[f64; 2]> = None;
        let (mut farthest, mut worst_step) = (0.0_f64, 0.0_f64);
        for step in 0..500_u32 {
            let now = f64::from(step) * 10.0;
            let at = now - BEHIND_MS;
            if step % 20 == 0 && step != lost {
                let (position, velocity) = path(now / 1000.0);
                let drawn = other.drawn(now, at);
                other.hear(Sample {
                    at: now,
                    position: flat(position),
                    velocity: flat(velocity),
                });
                if let Some(drawn) = drawn {
                    other.keep(now, at, drawn);
                }
            }
            let Some(drawn) = other.drawn(now, at) else {
                continue;
            };
            let truth = path(at / 1000.0).0;
            let gap = [drawn[0] - truth[0], drawn[1] - truth[1]];
            if let Some(before) = before {
                worst_step = worst_step.max((gap[0] - before[0]).hypot(gap[1] - before[1]));
            }
            before = Some(gap);
            farthest = farthest.max(gap[0].hypot(gap[1]));
        }
        (farthest, worst_step)
    }

    /// From 14 m/s to 0 in 2 s, from the second 1 on.
    fn braking(time: f64) -> ([f64; 2], [f64; 2]) {
        let brakes = (time - 1.0).clamp(0.0, 2.0);
        let driven = 14.0 * time.min(1.0) + 14.0 * brakes - 3.5 * brakes * brakes;
        ([driven, 0.0], [14.0 - 7.0 * brakes, 0.0])
    }

    /// Around a corner of 8 m at 6 m/s.
    fn cornering(time: f64) -> ([f64; 2], [f64; 2]) {
        let (sin, cos) = (time * 6.0 / 8.0).sin_cos();
        ([8.0 * cos, 8.0 * sin], [-6.0 * sin, 6.0 * cos])
    }

    /// The guess goes straight on, so it overshoots the most when a state is lost while the entity brakes or turns.
    /// Without the fade, some steps here are 38 cm off, and 1.8 m with a guess of 100 ms.
    #[test]
    fn who_brakes_or_turns_does_not_jump_even_when_a_state_is_lost() {
        for (name, path) in [
            ("braking", &braking as &dyn Fn(f64) -> _),
            ("cornering", &cornering),
        ] {
            for lost in [u32::MAX, 160, 240, 280, 300] {
                let (farthest, worst_step) = follow(lost, path);
                assert!(farthest < 0.5, "{name}, {lost}: {farthest} m away");
                assert!(
                    worst_step < 0.12,
                    "{name}, {lost}: a step of {worst_step} m"
                );
            }
        }
    }

    /// The guess goes 6 m into the wall. The newest state says 0 m/s, but the guess did not know.
    #[test]
    fn who_hits_a_wall_at_full_speed_does_not_jump_when_a_state_is_lost() {
        let crash = |time: f64| {
            if time < 1.625 {
                ([20.0 * time, 0.0], [20.0, 0.0])
            } else {
                ([32.5, 0.0], [0.0; 2])
            }
        };
        let (_, worst_step) = follow(180, crash);
        assert!(worst_step < 0.7, "a step of {worst_step} m");
    }

    #[test]
    fn who_is_put_elsewhere_is_there_at_once() {
        let mut other = Other::default();
        let still = |at, x| Sample {
            at,
            position: [x, 0.0, 0.0],
            velocity: [0.0; 3],
        };
        other.hear(still(0.0, 0.0));
        for (at, x) in [(200.0, 500.0), (250.0, 500.0)] {
            let drawn = other.drawn(at, at).unwrap();
            other.hear(still(at, x));
            other.keep(at, at, drawn);
        }
        assert_eq!(other.drawn(260.0, 250.0), Some([500.0, 0.0, 0.0]));
    }
}
