//! What two rides of two zones did to each other. It is `proofs/crash` in code.

use std::collections::BTreeMap;

use prost::Message;
use worldsim_core::{EntityId, RideState, TICKS_PER_SECOND, Tick, Vec3};

use crate::{
    crash::Placed,
    shots::LOOKS_BACK,
    traveller::{from_place, from_point, proto, state_to_place, to_point},
};

/// After this long, 1 s, a push is answered but moves nothing: nobody would know what it comes from.
const TOO_OLD: u64 = TICKS_PER_SECOND;
/// How far apart the clocks of two servers can be, in ticks: 100 ms.
const CLOCKS_APART: u64 = 2;
/// In place of one ride, for all of them. No entity has this ID.
const ANYONE: EntityId = EntityId(0);

/// What a crash did to a ride of another zone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Push {
    /// The ride whose zone decided.
    pub by: EntityId,
    pub target: EntityId,
    pub decided: Tick,
    /// The state of the target that it was decided from.
    pub seen: Tick,
    /// Where the crash left the target, and how fast it goes from there.
    pub after: RideState,
}

impl Push {
    pub(crate) fn encode(&self) -> Vec<u8> {
        self.to_proto().encode_to_vec()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
        Self::from_proto(&proto::Push::decode(bytes).ok()?)
    }

    fn to_proto(self) -> proto::Push {
        proto::Push {
            by: self.by.0,
            target: self.target.0,
            decided: self.decided.0,
            seen: self.seen.0,
            at: Some(state_to_place(&self.after)),
            velocity: Some(to_point(self.after.velocity)),
        }
    }

    fn from_proto(from: &proto::Push) -> Option<Self> {
        Some(Self {
            by: EntityId(from.by),
            target: EntityId(from.target),
            decided: Tick(from.decided),
            seen: Tick(from.seen),
            after: RideState {
                velocity: from_point(from.velocity)?,
                ..from_place(from.at?)?
            },
        })
    }
}

/// A ride of another zone, where it should be by now.
pub(crate) struct Abroad {
    pub(crate) id: EntityId,
    /// The tick at which its zone showed it.
    pub(crate) seen: Tick,
    pub(crate) at: Placed,
    /// One tick before.
    pub(crate) was: Vec3,
}

/// What a ride takes along to another zone: `CarryPending` and `CarryPush` of the model.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Met {
    pending: Vec<Push>,
    after: Vec<(EntityId, Tick)>,
    last: Vec<(EntityId, Tick)>,
}

impl Met {
    pub(crate) fn to_proto(&self) -> proto::Met {
        let since = |all: &[(EntityId, Tick)]| {
            let one = |&(ride, tick): &(EntityId, Tick)| proto::Since {
                ride: ride.0,
                tick: tick.0,
            };
            all.iter().map(one).collect()
        };
        proto::Met {
            pending: self.pending.iter().map(|push| push.to_proto()).collect(),
            after: since(&self.after),
            last: since(&self.last),
        }
    }

    pub(crate) fn from_proto(from: &proto::Met) -> Option<Self> {
        let since = |all: &[proto::Since]| {
            let one = |since: &proto::Since| (EntityId(since.ride), Tick(since.tick));
            all.iter().map(one).collect()
        };
        Some(Self {
            pending: from
                .pending
                .iter()
                .map(Push::from_proto)
                .collect::<Option<_>>()?,
            after: since(&from.after),
            last: since(&from.last),
        })
    }
}

/// The key is two rides: the first one is of this zone.
type Pairs<T> = BTreeMap<(EntityId, EntityId), T>;

/// The variables of the model, for every pair. The ride with the lowest ID is `a` there, and the other one is `b`.
#[derive(Default)]
pub(crate) struct Contacts {
    /// By `a` and `b`: the push of `b` that has no answer yet.
    pending: Pairs<Push>,
    /// By `a` and `b`: the states of `b` from before this tick decide nothing.
    after: Pairs<Tick>,
    /// By `b` and `a`: the last push that `b` took.
    last: Pairs<Tick>,
    unsent: Vec<Push>,
}

impl Contacts {
    /// Whether a state that the zone of `b` showed at `seen` may decide something.
    pub(crate) fn can_decide(&self, a: EntityId, b: EntityId, seen: Tick) -> bool {
        let new = |key| self.after.get(&key).is_none_or(|&after| seen >= after);
        !self.pending.contains_key(&(a, b)) && new((a, b)) && new((ANYONE, b))
    }

    pub(crate) fn decide(&mut self, push: Push) {
        self.pending.insert((push.by, push.target), push);
        self.unsent.push(push);
    }

    /// Two rides of this zone ran into each other at `tick`. If one of them leaves, it is over for both all the same.
    pub(crate) fn decided_here(&mut self, a: EntityId, b: EntityId, tick: Tick) {
        self.after.insert((a, b), tick);
        self.last.insert((b, a), tick);
    }

    /// The pushes to send, but for those that need it no more.
    pub(crate) fn take_unsent(&mut self) -> Vec<Push> {
        let mut unsent = std::mem::take(&mut self.unsent);
        unsent.retain(|push| self.pending.get(&(push.by, push.target)) == Some(push));
        unsent
    }

    /// Those that wait for a ride that is in this zone now, where they need no message.
    pub(crate) fn waiting_for(&self, here: impl Fn(EntityId) -> bool) -> Vec<Push> {
        let waiting = self.pending.values().filter(|push| here(push.target));
        waiting.copied().collect()
    }

    /// `Hear` of the model, at `now`.
    pub(crate) fn hear(&mut self, push: &Push, now: Tick) {
        let pair = (push.by, push.target);
        if self.pending.get(&pair) == Some(push) {
            self.pending.remove(&pair);
            self.after.insert(pair, Tick(now.0 + CLOCKS_APART));
        }
    }

    /// `Take` of the model, in the tick `now`: whether the push counts.
    pub(crate) fn take(&mut self, push: &Push, now: Tick) -> bool {
        let new = |key| self.last.get(&key).is_none_or(|&last| push.seen >= last);
        let counts = new((push.target, push.by))
            && new((push.target, ANYONE))
            && now.0.saturating_sub(push.decided.0) < TOO_OLD;
        if counts {
            self.last.insert((push.target, push.by), now);
        }
        counts
    }

    /// `CrashB` of the model: a server loaded this ride, and shows it for the first time after the tick `now`.
    pub(crate) fn loaded(&mut self, ride: EntityId, now: Tick) {
        self.last.insert((ride, ANYONE), Tick(now.0 + 1));
    }

    /// The ride leaves the zone after the tick `now`. Until then, this zone knew better than any late picture of it.
    pub(crate) fn leave(&mut self, ride: EntityId, now: Tick) -> Met {
        self.after.insert((ANYONE, ride), Tick(now.0 + 1));
        Met {
            pending: take_all(&mut self.pending, ride)
                .map(|(_, push)| push)
                .collect(),
            after: take_all(&mut self.after, ride).collect(),
            last: take_all(&mut self.last, ride).collect(),
        }
    }

    pub(crate) fn come(&mut self, ride: EntityId, met: &Met) {
        for &push in &met.pending {
            self.decide(push);
        }
        let with = |all: &[(EntityId, Tick)]| -> Vec<_> {
            all.iter()
                .map(|&(other, tick)| ((ride, other), tick))
                .collect()
        };
        self.after.extend(with(&met.after));
        self.last.extend(with(&met.last));
    }

    /// Forgets what changes nothing any more: no state older than 250 ms is looked at, and no push older than 1 s
    /// counts.
    pub(crate) fn forget(&mut self, now: Tick) {
        self.after.retain(|_, after| after.0 + LOOKS_BACK >= now.0);
        self.last
            .retain(|_, last| last.0 + TOO_OLD + LOOKS_BACK >= now.0);
    }
}

fn take_all<T: Copy>(
    pairs: &mut Pairs<T>,
    ride: EntityId,
) -> impl Iterator<Item = (EntityId, T)> + use<T> {
    let all: Vec<(EntityId, T)> = pairs
        .range((ride, ANYONE)..=(ride, EntityId(u64::MAX)))
        .map(|(&(_, other), &one)| (other, one))
        .collect();
    for &(other, _) in &all {
        pairs.remove(&(ride, other));
    }
    all.into_iter()
}

#[cfg(test)]
mod tests {
    use worldsim_core::{KindId, Lean};

    use super::*;

    const A: EntityId = EntityId(1);
    const B: EntityId = EntityId(2);

    fn push(decided: u64, seen: u64) -> Push {
        Push {
            by: A,
            target: B,
            decided: Tick(decided),
            seen: Tick(seen),
            after: RideState {
                kind: KindId::default(),
                position: Vec3::default(),
                velocity: Vec3::default(),
                heading: 0.0,
                lean: Lean::default(),
            },
        }
    }

    /// `broken-decides-again` and `broken-old-state` of the model.
    #[test]
    fn nothing_more_is_decided_before_the_answer_nor_from_an_older_state() {
        let mut contacts = Contacts::default();
        assert!(contacts.can_decide(A, B, Tick(9)));
        contacts.decide(push(10, 9));
        assert!(!contacts.can_decide(A, B, Tick(12)));
        contacts.hear(&push(10, 9), Tick(12));
        assert!(!contacts.can_decide(A, B, Tick(12)));
        assert!(contacts.can_decide(A, B, Tick(12 + CLOCKS_APART)));
        // The answer to an earlier one comes again.
        contacts.decide(push(20, 19));
        contacts.hear(&push(10, 9), Tick(21));
        assert!(!contacts.can_decide(A, B, Tick(30)));
    }

    /// `broken-takes-any-push` of the model.
    #[test]
    fn a_push_from_before_the_last_one_does_not_count() {
        let mut contacts = Contacts::default();
        assert!(contacts.take(&push(10, 9), Tick(12)));
        assert!(!contacts.take(&push(10, 9), Tick(13)));
        assert!(!contacts.take(&push(14, 11), Tick(15)));
        assert!(contacts.take(&push(14, 12), Tick(15)));
    }

    /// `broken-forgets-pending` and `broken-forgets-push` of the model.
    #[test]
    fn what_a_ride_met_goes_with_it() {
        let (mut here, mut there) = (Contacts::default(), Contacts::default());
        here.decide(push(10, 9));
        let met = here.leave(A, Tick(10));
        assert_eq!(here.take_unsent(), []);
        let met = Met::from_proto(&met.to_proto()).expect("it is right");
        there.come(A, &met);
        assert!(!there.can_decide(A, B, Tick(11)));
        assert_eq!(there.take_unsent(), [push(10, 9)]);

        let (mut here, mut there) = (Contacts::default(), Contacts::default());
        assert!(here.take(&push(10, 9), Tick(12)));
        there.come(B, &here.leave(B, Tick(12)));
        assert!(!there.take(&push(10, 9), Tick(13)));
        // A late picture of it from before it was here.
        assert!(!here.can_decide(A, B, Tick(12)));
        assert!(here.can_decide(A, B, Tick(13)));
    }

    /// `broken-loaded-takes-old` of the model.
    #[test]
    fn a_ride_that_a_server_loaded_ignores_what_was_decided_before() {
        let mut contacts = Contacts::default();
        contacts.loaded(B, Tick(12));
        assert!(!contacts.take(&push(12, 12), Tick(14)));
        assert!(contacts.take(&push(14, 13), Tick(15)));
    }

    #[test]
    fn nothing_is_forgotten_while_it_matters() {
        let mut contacts = Contacts::default();
        assert!(contacts.take(&push(10, 9), Tick(12)));
        // Decided from the oldest state that anyone looks at, and heard as late as it counts.
        let late = push(11 + LOOKS_BACK, 11);
        for now in 13..11 + LOOKS_BACK + TOO_OLD {
            contacts.forget(Tick(now));
            assert!(!contacts.take(&late, Tick(now)), "at {now}");
        }
        assert!(!contacts.take(&push(20, 20), Tick(20 + TOO_OLD)));
        contacts.forget(Tick(100));
        assert!(contacts.last.is_empty());
    }
}
