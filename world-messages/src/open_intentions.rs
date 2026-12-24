use std::collections::BTreeMap;

use crate::{CaughtUp, Ending, IntentionId, MARGIN, Outcome, Timestamp};

/// The intentions of a module that have no outcome yet. Each one ends up with exactly one.
///
/// It lives in memory. The module keeps the same list in its database, and `proofs/intention` shows what each habit
/// prevents:
///
/// - Record an intention **before** publishing it. Otherwise a restart forgets it.
/// - After a restart, publish the open ones again, with the same IDs. Otherwise one that never reached the bus expires.
/// - Act on an outcome and close the intention in **one transaction**. Otherwise a restart acts twice.
/// - Acknowledge the outcome **after** that transaction. Otherwise a restart loses it.
#[derive(Clone, Debug, Default)]
pub struct OpenIntentions {
    deadlines: BTreeMap<IntentionId, Timestamp>,
}

impl OpenIntentions {
    /// Call it before publishing the intention, and for each open intention of the database after a restart.
    pub fn open(&mut self, intention: IntentionId, deadline: Timestamp) {
        self.deadlines.insert(intention, deadline);
    }

    /// How the intention ended, the first time only. `None` for a second outcome, or for another module's intention.
    pub fn hear(&mut self, outcome: &Outcome) -> Option<Ending> {
        self.deadlines
            .remove(&outcome.intention)
            .map(|_| outcome.ending)
    }

    /// An intention has waited long enough: call [`WorldBus::catch_up`](crate::WorldBus::catch_up).
    pub fn is_overdue(&self, now: Timestamp) -> bool {
        self.deadlines
            .values()
            .any(|deadline| deadline.after(MARGIN) <= now)
    }

    /// Closes the intentions that nobody spoke about in time. They count as [`Ending::Expired`].
    ///
    /// Expired means that no outcome came in time. After a crash of a zone server, the character may still have done it.
    /// Asking again is safe, because an intention names a goal, and a goal already reached changes nothing.
    pub fn close_silent(&mut self, caught_up: CaughtUp) -> Vec<IntentionId> {
        self.deadlines
            .extract_if(.., |_, deadline| {
                deadline.after(MARGIN) <= caught_up.asked_at
            })
            .map(|(intention, _)| intention)
            .collect()
    }
}
