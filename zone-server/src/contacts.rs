//! What two rides of two zones did to each other. It is `proofs/crash` in code.

use std::collections::BTreeMap;

use prost::Message;
use worldsim_core::{EntityId, RideState, TICKS_PER_SECOND, Tick, Vec3};

use crate::{
    World,
    crash::{Placed, slide},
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
    /// Where the target was taken to be, and how fast it went.
    pub before: RideState,
    /// Where the crash left it, and how fast it goes from there.
    pub after: RideState,
}

impl Push {
    /// The same crash for a target that was elsewhere, at `unpushed`.
    #[must_use]
    pub(crate) fn from(self, unpushed: RideState) -> Self {
        Self {
            before: unpushed,
            after: self.on(&unpushed),
            ..self
        }
    }

    /// What the crash does to a target that is there.
    pub(crate) fn on(&self, now: &RideState) -> RideState {
        let plus = |now: Vec3, after: Vec3, before: Vec3| {
            Vec3::new(
                now.x + after.x - before.x,
                now.y + after.y - before.y,
                now.z + after.z - before.z,
            )
        };
        let (before, after) = (&self.before, &self.after);
        RideState {
            position: plus(now.position, after.position, before.position),
            velocity: plus(now.velocity, after.velocity, before.velocity),
            heading: now.heading + after.heading - before.heading,
            ..*now
        }
    }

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
            at_before: Some(state_to_place(&self.before)),
            velocity_before: Some(to_point(self.before.velocity)),
        }
    }

    fn from_proto(from: &proto::Push) -> Option<Self> {
        Some(Self {
            by: EntityId(from.by),
            target: EntityId(from.target),
            decided: Tick(from.decided),
            seen: Tick(from.seen),
            before: RideState {
                velocity: from_point(from.velocity_before)?,
                ..from_place(from.at_before?)?
            },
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
    /// Where it would be without what this zone did to it and it does not show yet.
    pub(crate) unpushed: RideState,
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

/// By two rides.
type Pairs<T> = BTreeMap<(EntityId, EntityId), T>;

/// The variables of the model, for every pair. The ride with the lowest ID is `a` there, and the other one is `b`.
#[derive(Default)]
pub(crate) struct Contacts {
    /// By `b` and `a`: the push of `b` that has no answer yet.
    pending: Pairs<Push>,
    /// By `b`: its states from before this tick decide nothing.
    after: BTreeMap<EntityId, Tick>,
    /// By `a` and `b`: the same for the two of them, which goes with `a` to its next zone.
    both_after: Pairs<Tick>,
    /// By `b` and `a`: the last push that `b` took.
    last: Pairs<Tick>,
    unsent: Vec<Push>,
    /// The rides of other zones that this one pushed, until they show it.
    guesses: BTreeMap<EntityId, Placed>,
}

impl Contacts {
    /// Whether a state of `b` that its zone showed at `seen` may decide something between the two. Until a push shows in
    /// it, other rides than the one that pushed go by [`Self::guess`], or wait if there is none.
    pub(crate) fn can_decide(&self, a: EntityId, b: EntityId, seen: Tick) -> bool {
        !self.pending.contains_key(&(b, a))
            && self
                .both_after
                .get(&(a, b))
                .is_none_or(|&after| seen >= after)
            && (self.guesses.contains_key(&b) || self.shows_all(b, seen))
    }

    /// Whether a state of `b` that its zone showed at `seen` has every push that this zone decided.
    fn shows_all(&self, b: EntityId, seen: Tick) -> bool {
        all_of(&self.pending, b).next().is_none()
            && self.after.get(&b).is_none_or(|&after| seen >= after)
    }

    /// Where a ride is that this zone pushed, as long as its own zone, which showed it last at `seen`, does not know yet.
    pub(crate) fn guess(&mut self, b: EntityId, seen: Tick) -> Option<Placed> {
        if self.shows_all(b, seen) {
            self.guesses.remove(&b);
        }
        self.guesses.get(&b).copied()
    }

    /// One tick of the rides that this zone pushed. Without it, whoever drives behind the one that pushed would hit
    /// them where they were.
    pub(crate) fn slide(&mut self, world: &World) {
        for guess in self.guesses.values_mut() {
            slide(world, guess);
        }
    }

    fn look_after(&mut self, b: EntityId, tick: Tick) {
        let after = self.after.entry(b).or_insert(tick);
        *after = tick.max(*after);
    }

    pub(crate) fn guess_from(&mut self, b: EntityId, at: Placed) {
        self.guesses.insert(b, at);
    }

    pub(crate) fn decide(&mut self, push: Push) {
        self.pending.insert((push.target, push.by), push);
        self.unsent.push(push);
    }

    /// Two rides of this zone ran into each other at `tick`. If one of them leaves, it is over for both all the same.
    pub(crate) fn decided_here(&mut self, a: EntityId, b: EntityId, tick: Tick) {
        self.both_after.insert((a, b), tick);
        self.last.insert((b, a), tick);
    }

    /// The pushes to send, but for those that need it no more.
    pub(crate) fn take_unsent(&mut self) -> Vec<Push> {
        let mut unsent = std::mem::take(&mut self.unsent);
        unsent.retain(|push| self.pending.get(&(push.target, push.by)) == Some(push));
        unsent
    }

    /// Those that wait for a ride that is in this zone now, where they need no message.
    pub(crate) fn waiting_for(&self, here: impl Fn(EntityId) -> bool) -> Vec<Push> {
        let waiting = self.pending.values().filter(|push| here(push.target));
        waiting.copied().collect()
    }

    /// `Hear` of the model, at `now`.
    pub(crate) fn hear(&mut self, push: &Push, now: Tick) {
        let pair = (push.target, push.by);
        if self.pending.get(&pair) == Some(push) {
            self.pending.remove(&pair);
            let after = Tick(now.0 + CLOCKS_APART);
            self.look_after(push.target, after);
            self.both_after.insert((push.by, push.target), after);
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
        self.look_after(ride, Tick(now.0 + 1));
        // This zone goes on sending what it decided, and waits for the answer too: the target is still the same.
        let pending = self.pending.values().filter(|push| push.by == ride);
        Met {
            pending: pending.copied().collect(),
            after: all_of(&self.both_after, ride).collect(),
            last: all_of(&self.last, ride).collect(),
        }
    }

    pub(crate) fn come(&mut self, ride: EntityId, met: &Met) {
        // This zone's guess of a ride does not have what this one did to it elsewhere.
        let pushed = met.pending.iter().map(|push| push.target);
        for b in pushed.chain(met.after.iter().map(|&(b, _)| b)) {
            self.guesses.remove(&b);
        }
        for &push in &met.pending {
            self.decide(push);
        }
        for &(other, tick) in &met.after {
            self.look_after(other, tick);
            self.both_after.insert((ride, other), tick);
        }
        let last = met.last.iter();
        self.last
            .extend(last.map(|&(other, tick)| ((ride, other), tick)));
    }

    /// Forgets what changes nothing any more: no state older than 250 ms is looked at, and no push older than 1 s
    /// counts. What a ride pushed is kept as long, for the guess of the zone that it goes to.
    pub(crate) fn forget(&mut self, now: Tick) {
        let ago = |tick: &Tick| now.0.saturating_sub(tick.0);
        self.after.retain(|_, after| ago(after) <= LOOKS_BACK);
        let (pending, after) = (&self.pending, &self.after);
        self.guesses
            .retain(|&b, _| after.contains_key(&b) || all_of(pending, b).next().is_some());
        self.both_after
            .retain(|_, after| ago(after) <= TOO_OLD + LOOKS_BACK);
        self.last
            .retain(|_, last| ago(last) <= TOO_OLD + LOOKS_BACK);
    }
}

fn all_of<T: Copy>(pairs: &Pairs<T>, ride: EntityId) -> impl Iterator<Item = (EntityId, T)> + '_ {
    let all = pairs.range((ride, ANYONE)..=(ride, EntityId(u64::MAX)));
    all.map(|(&(_, other), &one)| (other, one))
}

#[cfg(test)]
mod tests {
    use worldsim_core::{KindId, Lean};

    use super::*;
    use crate::crash::tests::at;

    const A: EntityId = EntityId(1);
    const B: EntityId = EntityId(2);

    fn push(decided: u64, seen: u64) -> Push {
        let state = RideState {
            kind: KindId::default(),
            position: Vec3::default(),
            velocity: Vec3::default(),
            heading: 0.0,
            lean: Lean::default(),
        };
        Push {
            by: A,
            target: B,
            decided: Tick(decided),
            seen: Tick(seen),
            before: state,
            after: state,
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

    /// The other rides of the zone go by where the push left it. The one that pushed waits: a second push would take the
    /// place of the first one, which may have been lost.
    #[test]
    fn only_the_one_that_pushed_waits_for_the_answer() {
        let mut contacts = Contacts::default();
        contacts.decide(push(10, 9));
        contacts.guess_from(B, at(0.0, 0.0, 1.0, 0.0));
        assert!(!contacts.can_decide(A, B, Tick(12)));
        assert!(contacts.can_decide(EntityId(3), B, Tick(12)));
        contacts.hear(&push(10, 9), Tick(12));
        assert!(contacts.guess(B, Tick(12)).is_some());
        assert!(contacts.guess(B, Tick(12 + CLOCKS_APART)).is_none());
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
        assert!(
            !here.can_decide(EntityId(3), B, Tick(11)),
            "it still waits too"
        );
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

    /// `broken-keeps-guess` of `proofs/pile-up`. It pushed the other ride elsewhere, and this zone's guess does not know.
    #[test]
    fn a_guess_goes_when_a_ride_comes_that_pushed_the_same_one() {
        let other = EntityId(3);
        for answered in [false, true] {
            let (mut here, mut there) = (Contacts::default(), Contacts::default());
            here.decide(push(10, 9));
            there.decide(Push {
                by: other,
                ..push(10, 9)
            });
            there.guess_from(B, at(0.0, 0.0, 1.0, 0.0));
            if answered {
                here.hear(&push(10, 9), Tick(12));
            }
            there.come(A, &here.leave(A, Tick(13)));
            assert!(!there.can_decide(A, B, Tick(20)), "answered: {answered}");
            assert!(there.guess(B, Tick(20)).is_none());
        }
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
