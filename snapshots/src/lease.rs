//! One server at a time runs a zone. The model is `proofs/lease`.

use std::time::Duration;

use worldsim_core::ZoneId;

use crate::{
    Answer, Key, Question, SnapshotStore, Stored, Ticket, Version, record::Holder, record::Record,
};

/// The holder stops this long after it sent the last write that the store accepted.
pub const STOP_AFTER: Duration = Duration::from_secs(3);
/// Another server takes the zone once the lease has not changed for this long. The rest of the time is for a holder
/// that is slow to look at its clock.
pub const TAKE_AFTER: Duration = Duration::from_secs(5);
/// From one write to the next, for the holder, and from one look to the next, for one that waits.
const EVERY: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug)]
enum Standing {
    /// `None` before the first look.
    Waits(Option<Seen>),
    Holds {
        known: Version,
        /// When the last accepted write left.
        from: Duration,
    },
}

/// The lease at the last look of a server that waits.
#[derive(Clone, Copy, Debug)]
struct Seen {
    version: Option<Version>,
    /// The first look that found this version.
    since: Duration,
    /// Nobody else can be running the zone: it was never held, or the last write is from this server.
    free: bool,
}

/// The lease of a zone, for one server. The time given to it never goes back.
#[derive(Debug)]
pub struct Lease {
    key: Key,
    me: Holder,
    standing: Standing,
    /// The question without an answer yet, and when it left.
    asked: Option<(Ticket, Duration)>,
    next: Duration,
}

impl Lease {
    /// `name` tells this server from any other, also from one that ran on the same machine before.
    pub fn new(zone: ZoneId, name: u64) -> Self {
        Self {
            key: Key::Lease(zone),
            me: Holder(name),
            standing: Standing::Waits(None),
            asked: None,
            next: Duration::ZERO,
        }
    }

    /// Whether this server may run the zone. Ask before each tick.
    pub fn holds(&self, now: Duration) -> bool {
        match self.standing {
            Standing::Waits(_) => false,
            Standing::Holds { from, .. } => now.saturating_sub(from) < STOP_AFTER,
        }
    }

    /// Asks the store what is due. Call it often.
    pub fn update(&mut self, now: Duration, store: &mut (impl SnapshotStore + ?Sized)) {
        if matches!(self.standing, Standing::Holds { .. }) && !self.holds(now) {
            self.standing = Standing::Waits(None);
            self.next = now;
        }
        if self.asked.is_some() || now < self.next {
            return;
        }
        let over = match self.standing {
            Standing::Holds { known, .. } => Some(Some(known)),
            Standing::Waits(Some(seen)) if seen.free || now >= seen.since + TAKE_AFTER => {
                Some(seen.version)
            }
            Standing::Waits(_) => None,
        };
        let question = match over {
            Some(over) => Question::Write {
                key: self.key,
                over,
                value: self.me.encode(),
            },
            None => Question::Read(self.key),
        };
        self.asked = Some((store.ask(question), now));
        self.next = now + EVERY;
    }

    /// Takes an answer. Returns it if the question was not about the lease.
    pub fn hear(
        &mut self,
        now: Duration,
        ticket: Ticket,
        answer: Answer,
        store: &mut (impl SnapshotStore + ?Sized),
    ) -> Option<Answer> {
        let Some((_, sent)) = self.asked.filter(|&(asked, _)| asked == ticket) else {
            return Some(answer);
        };
        self.asked = None;
        // Too late: this server has to stop first.
        let in_time = !matches!(self.standing, Standing::Holds { .. }) || self.holds(now);
        match answer {
            Answer::Written(known) if in_time && now.saturating_sub(sent) < STOP_AFTER => {
                self.standing = Standing::Holds { known, from: sent };
            }
            Answer::Found(stored) if in_time => self.see(now, stored.as_ref()),
            // Someone else wrote it, or a write of this server arrived without its answer.
            Answer::Refused if in_time => {
                self.asked = Some((store.ask(Question::Read(self.key)), now));
            }
            Answer::Silence => self.next = now,
            Answer::Written(_) | Answer::Found(_) | Answer::Refused | Answer::Entities(_) => {}
        }
        None
    }

    fn see(&mut self, now: Duration, stored: Option<&Stored>) {
        let version = stored.map(|stored| stored.version);
        let mine = Holder::read(stored).is_some_and(|(_, holder)| holder == self.me);
        match (&mut self.standing, version) {
            (Standing::Holds { known, .. }, Some(version)) if mine => {
                // It gives no more time: only a write that is known to be accepted does.
                *known = version;
                self.next = now;
            }
            (Standing::Waits(Some(seen)), _) if seen.version == version => {}
            (Standing::Holds { .. } | Standing::Waits(_), _) => {
                let free = mine || version.is_none();
                self.standing = Standing::Waits(Some(Seen {
                    version,
                    since: now,
                    free,
                }));
                if free {
                    self.next = now;
                }
            }
        }
    }
}
