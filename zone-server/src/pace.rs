//! When the next tick is due, and which number it has.

use std::time::Duration;

use worldsim_core::{TICKS_PER_SECOND, Tick};

const PERIOD: Duration = Duration::from_millis(1000 / TICKS_PER_SECOND);

/// The most that one correction moves the clock. Twice a second, that is 1 % of the pace, which no player notices.
const STEP: Duration = Duration::from_millis(5);

/// Ticks on a steady clock, numbered from the time of the world when the program started. A
/// restarted program is therefore later than the one it replaces.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    /// How far its clock was into the Unix epoch when the program started.
    started: Duration,
    /// On its clock.
    due: Duration,
}

impl Pace {
    pub fn new(since_unix_epoch: Duration) -> Self {
        let past = since_unix_epoch.as_nanos() % PERIOD.as_nanos();
        let started =
            since_unix_epoch.saturating_sub(Duration::from_nanos(u64::try_from(past).unwrap_or(0)));
        Self {
            started,
            due: started,
        }
    }

    /// The number for a tick run `running` after the start.
    pub fn tick(&self, running: Duration) -> Tick {
        let tick = (self.started + running).as_millis() / PERIOD.as_millis();
        Tick(u64::try_from(tick).unwrap_or(u64::MAX))
    }

    /// How long to wait after a tick that ended `running` after the start. A late tick is
    /// followed at once by one tick, not by all those that were missed.
    pub fn wait(&mut self, running: Duration) -> Duration {
        let now = self.started + running;
        self.due = (self.due + PERIOD).max(now);
        self.due.saturating_sub(now)
    }

    /// Goes a little toward a clock that all the servers share. `running` after the start, that clock was
    /// `since_unix_epoch` into the epoch, and at most `wrong` away from it.
    pub fn follow(&mut self, running: Duration, since_unix_epoch: Duration, wrong: Duration) {
        let now = self.started + running;
        if since_unix_epoch > now + wrong {
            self.started += STEP.min(since_unix_epoch.saturating_sub(now));
        } else if now > since_unix_epoch + wrong {
            self.started = self
                .started
                .saturating_sub(STEP.min(now.saturating_sub(since_unix_epoch)));
        }
    }
}
