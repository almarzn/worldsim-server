//! The number of each connection, that the snapshot store gives and keeps.
//!
//! A gateway reads the last number of the player, then writes the next one. It writes only once an input shows that
//! the client was still there after the read. Otherwise a late packet of a connection that the client has left could
//! take a number above the one that it uses now. The model is `proofs/connection`.

use std::collections::BTreeMap;

use worldsim_core::{EntityId, Tick};
use worldsim_network::{ConnectionId, Session};
use worldsim_snapshots::{
    Answer, Connection, Key, Question, Record, SnapshotStore, Stored, Ticket, Version,
};

pub(crate) struct Numbers {
    store: Box<dyn SnapshotStore>,
    /// Which sessions wait for a number, and how far each one is.
    waiting: BTreeMap<Session, Step>,
    asked: BTreeMap<Ticket, Session>,
}

enum Step {
    Asked,
    Read {
        over: Option<Version>,
        next: ConnectionId,
        /// The newest tick heard when the answer came. The client cannot have seen a later one before.
        heard: Tick,
    },
    Wrote(ConnectionId),
}

impl Numbers {
    pub(crate) fn new(store: Box<dyn SnapshotStore>) -> Self {
        Self {
            store,
            waiting: BTreeMap::new(),
            asked: BTreeMap::new(),
        }
    }

    /// An input of a session without a number, from a player who had seen this tick. `newest` is the newest tick from
    /// the zone.
    pub(crate) fn ask(&mut self, session: Session, entity: EntityId, seen: Tick, newest: Tick) {
        let key = Key::Connection(entity);
        let (question, step) = match self.waiting.get(&session) {
            // The player comes from a gateway that is ahead of this one. What it saw there would prove nothing here.
            None if seen > newest => return,
            None => (Question::Read(key), Step::Asked),
            Some(&Step::Read { over, next, heard }) if seen > heard => {
                let value = Connection(next.0).encode();
                (Question::Write { key, over, value }, Step::Wrote(next))
            }
            Some(Step::Asked | Step::Read { .. } | Step::Wrote(_)) => return,
        };
        let ticket = self.store.ask(question);
        self.asked.insert(ticket, session);
        self.waiting.insert(session, step);
    }

    /// The next session that got its number. `heard` is the newest tick from the zone.
    pub(crate) fn given(&mut self, heard: Tick) -> Option<(Session, ConnectionId)> {
        while let Some((ticket, answer)) = self.store.answer() {
            let Some(session) = self.asked.remove(&ticket) else {
                continue;
            };
            match (self.waiting.remove(&session), answer) {
                (Some(Step::Asked), Answer::Found(stored)) => {
                    self.waiting.insert(session, read(stored.as_ref(), heard));
                }
                (Some(Step::Wrote(number)), Answer::Written(_)) => return Some((session, number)),
                // Someone else came first, or nobody knows. The next input starts again.
                (_, _) => {}
            }
        }
        None
    }

    pub(crate) fn forget(&mut self, session: Session) {
        if self.waiting.remove(&session).is_some() {
            self.asked.retain(|_, of| *of != session);
        }
    }
}

fn read(stored: Option<&Stored>, heard: Tick) -> Step {
    let last = stored
        .and_then(|stored| Connection::decode(&stored.value))
        .map_or(0, |last| last.0);
    Step::Read {
        over: stored.map(|stored| stored.version),
        next: ConnectionId(last.saturating_add(1)),
        heard,
    }
}
