//! Hits on whoever another zone has, and how anything that must arrive finds the zone of its target. It is
//! `proofs/hit` in code.

use std::collections::{BTreeMap, BTreeSet};

use prost::Message;
use worldsim_core::{EntityId, TICKS_PER_SECOND, Tick, ZoneId};
use worldsim_world_messages::Ticket;

use crate::{Blow, passers::is_passer, traveller::proto};

/// If nobody answers for this long, the target may have changed zone, so the store says where it is: 250 ms.
const ASK_AFTER: u64 = TICKS_PER_SECOND / 4;
/// Then again after this long: 1 s.
const ASK_AGAIN_AFTER: u64 = TICKS_PER_SECOND;
/// A target can go out and get up again in this time, 5 s, so an older hit takes no health.
const TOO_OLD: u64 = 5 * TICKS_PER_SECOND;
/// A number is the tick of the shot, times this, plus a count. The shared tick never goes back, so a zone that restarts
/// takes numbers that it has never used.
const PER_TICK: u64 = 1 << 16;

/// Something on its way to the zone of its target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Aimed<T> {
    pub(crate) what: T,
    pub(crate) target: EntityId,
    pub(crate) number: u64,
    /// The first one at this target that its zone still sends.
    oldest: u64,
}

pub(crate) type Hit = Aimed<Blow>;

impl Hit {
    pub(crate) fn encode(self) -> Vec<u8> {
        proto::Hit {
            target: self.target.0,
            by: self.what.by.0,
            harm: self.what.harm.into(),
            number: self.number,
            oldest: self.oldest,
        }
        .encode_to_vec()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
        let from = proto::Hit::decode(bytes).ok()?;
        Some(Self {
            target: EntityId(from.target),
            what: Blow {
                by: EntityId(from.by),
                target: EntityId(from.target),
                harm: from.harm.try_into().ok()?,
            },
            number: from.number,
            oldest: from.oldest,
        })
    }

    /// Whether it still takes health away at `now`.
    pub(crate) fn hurts(self, now: Tick) -> bool {
        now.0.saturating_sub(self.number / PER_TICK) < TOO_OLD
    }
}

/// The hits that one target took, by the zone that they came from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Taken(BTreeMap<ZoneId, List>);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct List {
    knows: BTreeSet<u64>,
    oldest: u64,
}

impl Taken {
    /// Whether it is the first time.
    pub(crate) fn take(&mut self, from: ZoneId, hit: Hit) -> bool {
        let list = self.0.entry(from).or_default();
        let new = hit.number >= list.oldest && list.knows.insert(hit.number);
        list.oldest = list.oldest.max(hit.oldest);
        // Nobody sends these any more. A late copy of one is refused from now on.
        list.knows = list.knows.split_off(&list.oldest);
        new
    }

    pub(crate) fn to_proto(&self) -> Vec<proto::Taken> {
        self.0
            .iter()
            .map(|(zone, list)| proto::Taken {
                zone: zone.0,
                knows: list.knows.iter().copied().collect(),
                oldest: list.oldest,
            })
            .collect()
    }

    pub(crate) fn from_proto(from: Vec<proto::Taken>) -> Self {
        let list = |taken: proto::Taken| {
            let list = List {
                knows: taken.knows.into_iter().collect(),
                oldest: taken.oldest,
            };
            (ZoneId(taken.zone), list)
        };
        Self(from.into_iter().map(list).collect())
    }
}

/// What this zone sends until it is answered, by target.
pub(crate) struct Sending<T> {
    targets: BTreeMap<EntityId, AllAt<T>>,
    of: BTreeMap<Ticket, (EntityId, u64)>,
    last: u64,
}

struct AllAt<T> {
    /// The zone that has the target, as far as this one heard. `None` if it never did.
    owner: Option<ZoneId>,
    /// `None` for one that is not on its way.
    sent: BTreeMap<u64, (T, Option<Ticket>)>,
    asked: bool,
    ask_at: Tick,
}

impl<T: Copy> AllAt<T> {
    fn all(&self, target: EntityId) -> impl Iterator<Item = (Aimed<T>, Option<Ticket>)> + '_ {
        let oldest = self.sent.keys().next().copied().unwrap_or_default();
        self.sent.iter().map(move |(&number, &(what, ticket))| {
            let one = Aimed {
                what,
                target,
                number,
                oldest,
            };
            (one, ticket)
        })
    }
}

impl<T> Default for Sending<T> {
    fn default() -> Self {
        Self {
            targets: BTreeMap::new(),
            of: BTreeMap::new(),
            last: 0,
        }
    }
}

impl<T: Copy> Sending<T> {
    /// One in the tick `now`. `owner` is the zone that showed the target last.
    pub(crate) fn fire(&mut self, now: Tick, target: EntityId, what: T, owner: Option<ZoneId>) {
        self.last = (self.last + 1).max(now.0 * PER_TICK);
        let aimed = self.targets.entry(target).or_insert(AllAt {
            owner,
            sent: BTreeMap::new(),
            asked: false,
            ask_at: match owner {
                None => now,
                Some(_) => Tick(now.0 + ASK_AFTER),
            },
        });
        aimed.sent.insert(self.last, (what, None));
    }

    /// Those that are not on their way yet, and where they go. None goes to `own`, the zone that sends them.
    pub(crate) fn due(&self, own: ZoneId) -> Vec<(ZoneId, Aimed<T>)> {
        self.targets
            .iter()
            .filter_map(|(&target, aimed)| {
                Some((target, aimed.owner.filter(|&owner| owner != own)?, aimed))
            })
            .flat_map(|(target, owner, aimed)| {
                let due = aimed.all(target).filter(|(_, ticket)| ticket.is_none());
                due.map(move |(one, _)| (owner, one))
            })
            .collect()
    }

    /// All those on one target.
    pub(crate) fn to(&self, target: EntityId) -> Vec<Aimed<T>> {
        let aimed = self.targets.get(&target).into_iter();
        let all = aimed.flat_map(|aimed| aimed.all(target));
        all.map(|(one, _)| one).collect()
    }

    pub(crate) fn sent(&mut self, one: Aimed<T>, ticket: Ticket) {
        if let Some(aimed) = self.targets.get_mut(&one.target)
            && let Some((_, with)) = aimed.sent.get_mut(&one.number)
        {
            *with = Some(ticket);
            self.of.insert(ticket, (one.target, one.number));
        }
    }

    /// `ReceiveAck` of the model. Gives back what the ticket was of. `None` if this did not send it.
    pub(crate) fn acknowledged(&mut self, ticket: Ticket) -> Option<T> {
        let (target, number) = self.of.remove(&ticket)?;
        self.forget(target, number)
    }

    /// It needs no answer any more.
    pub(crate) fn forget(&mut self, target: EntityId, number: u64) -> Option<T> {
        let aimed = self.targets.get_mut(&target)?;
        let one = aimed.sent.remove(&number);
        if aimed.sent.is_empty() {
            self.targets.remove(&target);
        }
        one.map(|(what, _)| what)
    }

    /// Whose zone to ask the store about: `Ask` of the model.
    pub(crate) fn questions(&mut self, now: Tick) -> Vec<EntityId> {
        let due = |aimed: &AllAt<T>| !aimed.asked && aimed.ask_at <= now;
        self.targets
            .iter_mut()
            .filter(|(_, aimed)| due(aimed))
            .map(|(&target, aimed)| {
                aimed.asked = true;
                target
            })
            .collect()
    }

    /// `Hear` of the model. `zone` is what the store says. Gives the tickets of what must not be sent any more: those of
    /// a target that is gone, or that go to a zone that no longer has it.
    pub(crate) fn hear(
        &mut self,
        now: Tick,
        target: EntityId,
        zone: Option<ZoneId>,
    ) -> Vec<Ticket> {
        let Some(aimed) = self.targets.get_mut(&target) else {
            return Vec::new();
        };
        // The store does not know a character that never changed zone. The zone that showed it says whether it is gone.
        let zone = if is_passer(target) {
            zone.or(aimed.owner)
        } else {
            zone
        };
        aimed.asked = false;
        aimed.ask_at = Tick(now.0 + ASK_AGAIN_AFTER);
        if zone.is_some() && zone == aimed.owner {
            return Vec::new();
        }
        aimed.owner = zone;
        let tickets: Vec<Ticket> = aimed
            .sent
            .values_mut()
            .filter_map(|(_, ticket)| ticket.take())
            .collect();
        for ticket in &tickets {
            self.of.remove(ticket);
        }
        if zone.is_none() {
            self.targets.remove(&target);
        }
        tickets
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WEST: ZoneId = ZoneId(0);
    const NORTH: ZoneId = ZoneId(1);

    fn hit(number: u64, oldest: u64) -> Hit {
        let blow = Blow {
            by: EntityId(1),
            target: EntityId(2),
            harm: 1,
        };
        Hit {
            target: blow.target,
            what: blow,
            number,
            oldest,
        }
    }

    /// `broken-no-record-stops` of the model. The store does not know a character that never changed zone.
    #[test]
    fn a_hit_on_a_passer_by_goes_on_without_a_record() {
        for (target, goes_on) in [(EntityId(2), false), (EntityId(1 << 52), true)] {
            let mut sending = Sending::default();
            sending.fire(Tick(5), target, hit(0, 0).what, Some(NORTH));
            let due = sending.due(WEST);
            assert_eq!(due[0].0, NORTH);
            sending.sent(due[0].1, Ticket(1));
            let stopped = sending.hear(Tick(9), target, None);
            assert_eq!(stopped.is_empty(), goes_on);
            assert_eq!(!sending.to(target).is_empty(), goes_on);
        }
    }

    /// `broken-one-list` of the model: two zones that fire in the same tick give the same number.
    #[test]
    fn a_target_keeps_one_list_for_each_zone() {
        let mut taken = Taken::default();
        assert!(taken.take(WEST, hit(7, 7)));
        assert!(taken.take(NORTH, hit(7, 7)));
        assert!(!taken.take(WEST, hit(7, 7)));
        let saved = Taken::from_proto(taken.to_proto());
        assert_eq!(saved, taken);
    }

    /// `broken-forgets-too-early` of the model.
    #[test]
    fn a_target_forgets_old_numbers_and_refuses_them() {
        let mut taken = Taken::default();
        // The second one overtakes the first one.
        assert!(taken.take(WEST, hit(8, 7)));
        assert!(taken.take(WEST, hit(7, 7)));
        assert!(taken.take(WEST, hit(9, 9)));
        assert_eq!(taken.0[&WEST].knows, BTreeSet::from([9]));
        assert!(!taken.take(WEST, hit(7, 7)));
        assert!(!taken.take(WEST, hit(8, 7)));
    }

    #[test]
    fn a_hit_that_comes_too_late_takes_no_health() {
        let fired = hit(1000 * PER_TICK, 0);
        assert!(fired.hurts(Tick(1000)));
        assert!(fired.hurts(Tick(1000 + TOO_OLD - 1)));
        assert!(!fired.hurts(Tick(1000 + TOO_OLD)));
    }
}
