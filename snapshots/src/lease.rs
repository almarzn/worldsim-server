//! Which zone this server has, and until when.

use std::time::Duration;

use worldsim_core::ZoneId;

use crate::{Answer, LEASE_LASTS, Question};

/// A server goes on for this long after the last renewal that worked, counted from when it asked. The store keeps the
/// lease for longer, so the server has stopped before another one can take the zone.
pub const STOP_AFTER: Duration = Duration::from_secs(3);
pub const RENEW_EVERY: Duration = Duration::from_millis(500);
/// How long a server without a zone waits before it asks for the next one.
const LOOK_EVERY: Duration = Duration::from_millis(50);

const _: () = assert!(STOP_AFTER.as_millis() < LEASE_LASTS.as_millis());

/// The server side of `proofs/lease`. It reads no clock: `now` is the time since any fixed instant, on a clock that
/// never goes back.
pub struct Lease {
    zones: Vec<ZoneId>,
    /// In `zones`, the one that it has or asks for.
    at: usize,
    /// When the last renewal that worked was asked for.
    since: Option<Duration>,
    number: u64,
    asked_at: Option<Duration>,
    answered: bool,
}

impl Lease {
    /// Looks for a zone without a server among `zones`.
    pub fn new(zones: Vec<ZoneId>) -> Self {
        Self {
            zones,
            at: 0,
            since: None,
            number: 0,
            asked_at: None,
            answered: true,
        }
    }

    /// What to ask now, if anything is due.
    pub fn question(&mut self, now: Duration) -> Option<Question> {
        let waited = |every| {
            self.asked_at
                .is_none_or(|at| now.saturating_sub(at) >= every)
        };
        let due = if self.since.is_none() && self.answered {
            waited(LOOK_EVERY)
        } else {
            waited(RENEW_EVERY)
        };
        let zone = *self.zones.get(self.at)?;
        if !due {
            return None;
        }
        self.number += 1;
        self.asked_at = Some(now);
        self.answered = false;
        Some(Question::Hold {
            zone,
            number: self.number,
        })
    }

    /// Takes an answer to its last question. The others are too late to count. When the lease was renewed, gives how far
    /// the clock of the store is into the Unix epoch at `now`, and how wrong that can be.
    pub fn hear(&mut self, now: Duration, answer: &Answer) -> Option<(Duration, Duration)> {
        let asked_at = self.asked_at?;
        match *answer {
            Answer::Held { number, at, .. } if number == self.number => {
                self.answered = true;
                self.since = Some(asked_at);
                let wrong = now.saturating_sub(asked_at) / 2;
                Some((at + wrong, wrong))
            }
            Answer::NotHeld { number } if number == self.number => {
                self.answered = true;
                if self.since.is_none() {
                    self.at = (self.at + 1) % self.zones.len().max(1);
                }
                None
            }
            Answer::Held { .. }
            | Answer::NotHeld { .. }
            | Answer::Taken { .. }
            | Answer::Refused { .. }
            | Answer::Saved { .. }
            | Answer::Loaded { .. }
            | Answer::NotLoaded { .. }
            | Answer::Found { .. }
            | Answer::AllLoaded
            | Answer::Drawn { .. } => None,
        }
    }

    /// The zone that this server has. `None` before it has one, and once it must stop: then it never has one again.
    pub fn zone(&self, now: Duration) -> Option<ZoneId> {
        let since = self.since?;
        (now.saturating_sub(since) < STOP_AFTER).then(|| self.zones.get(self.at).copied())?
    }
}
