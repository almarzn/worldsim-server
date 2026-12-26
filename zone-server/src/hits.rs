//! Hits on whoever another zone has. It is `proofs/hit` in code.

use std::collections::{BTreeMap, BTreeSet};

use prost::Message;
use worldsim_core::{EntityId, TICKS_PER_SECOND, Tick, ZoneId};
use worldsim_world_messages::Ticket;

use crate::{Blow, inhabitants::FIRST_CHARACTER, traveller::proto};

/// If nobody answers for this long, the target may have changed zone, so the store says where it is: 250 ms.
const ASK_AFTER: u64 = TICKS_PER_SECOND / 4;
/// Then again after this long: 1 s.
const ASK_AGAIN_AFTER: u64 = TICKS_PER_SECOND;
/// A target can go out and get up again in this time, 5 s, so an older hit takes no health.
const TOO_OLD: u64 = 5 * TICKS_PER_SECOND;
/// A number is the tick of the shot, times this, plus a count. The shared tick never goes back, so a zone that restarts
/// takes numbers that it has never used.
const PER_TICK: u64 = 1 << 16;

/// A hit on its way to the zone of its target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hit {
    pub(crate) blow: Blow,
    pub(crate) number: u64,
    /// The first hit on this target that its zone still sends.
    oldest: u64,
}

impl Hit {
    pub(crate) fn encode(self) -> Vec<u8> {
        proto::Hit {
            target: self.blow.target.0,
            by: self.blow.by.0,
            harm: self.blow.harm.into(),
            number: self.number,
            oldest: self.oldest,
        }
        .encode_to_vec()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
        let from = proto::Hit::decode(bytes).ok()?;
        Some(Self {
            blow: Blow {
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
#[derive(Default)]
pub(crate) struct Sending {
    targets: BTreeMap<EntityId, Aimed>,
    of: BTreeMap<Ticket, (EntityId, u64)>,
    last: u64,
}

struct Aimed {
    /// The zone that has the target, as far as this one heard. `None` if it never did.
    owner: Option<ZoneId>,
    /// `None` for a hit that is not on its way.
    hits: BTreeMap<u64, (Blow, Option<Ticket>)>,
    asked: bool,
    ask_at: Tick,
}

impl Aimed {
    fn all(&self) -> impl Iterator<Item = (Hit, Option<Ticket>)> + '_ {
        let oldest = self.hits.keys().next().copied().unwrap_or_default();
        self.hits.iter().map(move |(&number, &(blow, ticket))| {
            let hit = Hit {
                blow,
                number,
                oldest,
            };
            (hit, ticket)
        })
    }
}

impl Sending {
    /// A hit in the tick `now`. `owner` is the zone that showed the target last.
    pub(crate) fn fire(&mut self, now: Tick, blow: Blow, owner: Option<ZoneId>) {
        // A character stays with its server. If that one is gone, so is the character.
        let character = blow.target.0 >= FIRST_CHARACTER;
        if character && owner.is_none() {
            return;
        }
        self.last = (self.last + 1).max(now.0 * PER_TICK);
        let aimed = self.targets.entry(blow.target).or_insert(Aimed {
            owner,
            hits: BTreeMap::new(),
            asked: false,
            ask_at: match owner {
                None => now,
                Some(_) if character => Tick(u64::MAX),
                Some(_) => Tick(now.0 + ASK_AFTER),
            },
        });
        aimed.hits.insert(self.last, (blow, None));
    }

    /// The hits that are not on their way yet, and where they go. None goes to `own`, the zone that sends them.
    pub(crate) fn due(&self, own: ZoneId) -> Vec<(ZoneId, Hit)> {
        self.targets
            .values()
            .filter_map(|aimed| Some((aimed.owner.filter(|&owner| owner != own)?, aimed)))
            .flat_map(|(owner, aimed)| {
                let hits = aimed.all().filter(|(_, ticket)| ticket.is_none());
                hits.map(move |(hit, _)| (owner, hit))
            })
            .collect()
    }

    /// All those on one target.
    pub(crate) fn to(&self, target: EntityId) -> Vec<Hit> {
        let aimed = self.targets.get(&target).into_iter();
        aimed.flat_map(Aimed::all).map(|(hit, _)| hit).collect()
    }

    pub(crate) fn sent(&mut self, hit: Hit, ticket: Ticket) {
        if let Some(aimed) = self.targets.get_mut(&hit.blow.target)
            && let Some((_, with)) = aimed.hits.get_mut(&hit.number)
        {
            *with = Some(ticket);
            self.of.insert(ticket, (hit.blow.target, hit.number));
        }
    }

    /// `ReceiveAck` of the model. Whether the ticket was of a hit.
    pub(crate) fn acknowledged(&mut self, ticket: Ticket) -> bool {
        let Some((target, number)) = self.of.remove(&ticket) else {
            return false;
        };
        self.forget(target, number);
        true
    }

    /// It needs no answer any more.
    pub(crate) fn forget(&mut self, target: EntityId, number: u64) {
        if let Some(aimed) = self.targets.get_mut(&target) {
            aimed.hits.remove(&number);
            if aimed.hits.is_empty() {
                self.targets.remove(&target);
            }
        }
    }

    /// Whose zone to ask the store about: `Ask` of the model.
    pub(crate) fn questions(&mut self, now: Tick) -> Vec<EntityId> {
        let due = |aimed: &Aimed| !aimed.asked && aimed.ask_at <= now;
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
        aimed.asked = false;
        aimed.ask_at = Tick(now.0 + ASK_AGAIN_AFTER);
        if zone.is_some() && zone == aimed.owner {
            return Vec::new();
        }
        aimed.owner = zone;
        let tickets: Vec<Ticket> = aimed
            .hits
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
            blow,
            number,
            oldest,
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
