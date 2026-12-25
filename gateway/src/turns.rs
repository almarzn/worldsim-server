//! Whose turn it is to be sent to a player, in a crowd too large to send whole in one round.

use std::mem;

use worldsim_core::{EntityId, Tick};

use crate::nearby::Found;

/// How many rounds a crowd may be spread over. With more, a player sees more of the crowd, but hears of each one less
/// often. A client draws 100 ms in the past, and goes on at the last velocity for 300 ms: with 4 ticks between two
/// states of an entity, it moves without a stop even when one of them is lost.
const ROUNDS: usize = 4;

/// An entity that was not in this many ticks has lost its place. Its client forgets it by then too.
const REMEMBERED: u64 = 10;

/// Who was sent to one player, and how many there was room for. A gateway that has lost it only starts with the nearest
/// ones again.
#[derive(Default)]
pub(crate) struct Turns {
    /// When each entity was last sent, in the order of the IDs. [`NEVER`] for those who still wait for the first time.
    /// An entity that is not in a round, because its datagram is late for example, keeps its place for a while.
    sent: Vec<(EntityId, Tick)>,
    /// How many went in the last round that had no room for all, and its budget.
    full: Option<(usize, usize)>,
}

const NEVER: Tick = Tick(0);

/// For the work of [`Turns::take`]. It can be used again.
#[derive(Default)]
pub(crate) struct Desk {
    /// One bit for each slot: whether it is near. It puts the slots in order much faster than a sort.
    marks: Vec<u64>,
    /// By slot. Only right for those that are near.
    distances: Vec<f32>,
    /// The slot of each one near, and its index in `sent`.
    near: Vec<(usize, usize)>,
    order: Vec<Place>,
    sent: Vec<(EntityId, Tick)>,
}

/// A place in the queue. The first to be sent is the least: 8 bits that go down with the wait, 24 bits that go up with
/// the distance, then the index in [`Desk::near`]. One number sorts much faster than three.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Place(u64);

impl Place {
    fn new(now: Tick, sent: Tick, distance_squared: f32, index: usize) -> Self {
        // All who have waited longer than that are equal: the nearest of them goes first.
        let waited = now.0.saturating_sub(sent.0).min(0xff);
        // The bits of numbers above zero are in the order of the numbers. The sign is 0, and the last 7 bits are far
        // below a centimeter.
        let distance = u64::from(distance_squared.to_bits() >> 7);
        Self((0xff - waited) << 56 | distance << 32 | index as u64)
    }

    fn index(self) -> usize {
        (self.0 & 0xffff_ffff) as usize
    }
}

/// What there is room for.
#[derive(Clone, Copy)]
pub(crate) struct Room {
    budget: usize,
    /// About how many go in this round.
    pub(crate) fits: usize,
    /// How many of the nearest ones take turns, so that each comes back within [`ROUNDS`].
    pub(crate) most: usize,
}

impl Turns {
    /// For a round that has `budget` bytes, when most have `usual`. `typical_size` is that of an entity. It only counts
    /// for a player who has not had a full round yet: headers take some room too, and those around the player may take
    /// more bytes than the others.
    pub(crate) fn room(&self, budget: usize, usual: usize, typical_size: usize) -> Room {
        let (fits, usually) = match self.full {
            Some((went, of)) => (went * budget / of, went * usual / of),
            None => (budget / typical_size, usual / typical_size),
        };
        Room {
            budget,
            fits,
            // One in 32 less, since not all rounds have room for exactly as many. One more for the player's own entity.
            most: usually * ROUNDS * 31 / 32 + 1,
        }
    }

    /// Calls `send` with the slot of each of `near` until it answers `false`: first those who have waited the longest,
    /// newcomers before all, and the nearest first among equals. `ids` has the ID of each slot, in order. `near` has
    /// up to `room.most` of them.
    pub(crate) fn take(
        &mut self,
        now: Tick,
        near: &[Found],
        ids: &[EntityId],
        room: Room,
        desk: &mut Desk,
        mut send: impl FnMut(usize) -> bool,
    ) {
        desk.marks.clear();
        desk.marks.resize(ids.len().div_ceil(64), 0);
        desk.distances.resize(ids.len(), 0.0);
        for found in near {
            let slot = found.slot();
            desk.marks[slot / 64] |= 1 << (slot % 64);
            desk.distances[slot] = found.distance_squared();
        }
        desk.near.clear();
        desk.order.clear();
        desk.sent.clear();
        let mut before = self.sent.iter().copied().peekable();
        let remembered = |(_, last): &(EntityId, Tick)| last.0 + REMEMBERED > now.0;
        for (word, &marks) in desk.marks.iter().enumerate() {
            let mut left = marks;
            while left != 0 {
                let slot = word * 64 + left.trailing_zeros() as usize;
                left &= left - 1;
                let id = ids[slot];
                while let Some(absent) = before.next_if(|(other, _)| *other < id) {
                    desk.sent.extend(Some(absent).filter(remembered));
                }
                let last = before
                    .next_if(|(other, _)| *other == id)
                    .map_or(NEVER, |(_, last)| last);
                let index = desk.near.len();
                desk.order
                    .push(Place::new(now, last, desk.distances[slot], index));
                desk.near.push((slot, desk.sent.len()));
                desk.sent.push((id, last));
            }
        }
        desk.sent.extend(before.filter(remembered));
        // Only those who may have room have to be in order.
        // If everyone asked for goes, there may be room for more than the last full round had.
        let mut full = self.full.filter(|_| near.len() < room.most);
        let mut went = 0;
        let mut left = desk.order.as_mut_slice();
        'queue: while !left.is_empty() {
            let part = left.len().min(room.fits + 1);
            if part < left.len() {
                left.select_nth_unstable(part);
            }
            let (first, others) = left.split_at_mut(part);
            first.sort_unstable();
            for place in first {
                let (slot, index) = desk.near[place.index()];
                if !send(slot) {
                    full = Some(self.steady(went, room.budget.max(1)));
                    break 'queue;
                }
                desk.sent[index].1 = now;
                went += 1;
            }
            left = others;
        }
        self.full = full;
        mem::swap(&mut self.sent, &mut desk.sent);
    }
    /// What to remember of a full round: the last one, unless it had room for more or fewer by over one in 32. Otherwise
    /// the farthest ones would come and go at each round.
    fn steady(&self, went: usize, budget: usize) -> (usize, usize) {
        self.full
            .filter(|&(before, of)| (before * budget).abs_diff(went * of) * 32 <= went * of)
            .unwrap_or((went, budget))
    }
}
