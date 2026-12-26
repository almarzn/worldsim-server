//! When the next tick is due, and which number it has.

use std::time::Duration;

use worldsim_core::{TICKS_PER_SECOND, Tick};

const PERIOD: Duration = Duration::from_millis(1000 / TICKS_PER_SECOND);

/// Ticks on a steady clock, numbered from the time of the world when the program started. A
/// restarted program is therefore later than the one it replaces.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    first: Tick,
    due: Duration,
}

impl Pace {
    pub fn new(since_unix_epoch: Duration) -> Self {
        let first = since_unix_epoch.as_millis() / PERIOD.as_millis();
        Self {
            first: Tick(u64::try_from(first).unwrap_or(u64::MAX)),
            due: Duration::ZERO,
        }
    }

    /// The number for a tick run `running` after the start.
    pub fn tick(&self, running: Duration) -> Tick {
        let passed = running.as_millis() / PERIOD.as_millis();
        Tick(
            self.first
                .0
                .saturating_add(u64::try_from(passed).unwrap_or(u64::MAX)),
        )
    }

    /// How long to wait after a tick that ended `running` after the start. A late tick is
    /// followed at once by one tick, not by all those that were missed.
    pub fn wait(&mut self, running: Duration) -> Duration {
        self.due = (self.due + PERIOD).max(running);
        self.due.saturating_sub(running)
    }
}
