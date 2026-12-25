//! Whose turn it is to be sent to a player, in a crowd too large to send whole in one round.

use std::mem;

use worldsim_core::{EntityId, Tick};

use crate::nearby::Found;

/// How many rounds a crowd may be spread over. With more, a player sees more of the crowd, but hears of each one less
/// often. A client draws 100 ms in the past, and goes on at the last velocity for 100 ms: up to 4 ticks between two
/// states of an entity, it moves without a stop.
pub(crate) const ROUNDS: usize = 4;

/// When each entity around one player was last sent to it, in the order of the IDs. [`NEVER`] for those who still wait
/// for the first time. A gateway that has lost it only starts with the nearest ones again.
#[derive(Default)]
pub(crate) struct Turns(Vec<(EntityId, Tick)>);

const NEVER: Tick = Tick(0);

/// For the work of [`Turns::take`]. It can be used again.
#[derive(Default)]
pub(crate) struct Desk {
    /// One bit for each slot: whether it is near. It puts the slots in order much faster than a sort.
    marks: Vec<u64>,
    /// By slot. Only right for those that are near.
    distances: Vec<f32>,
    slots: Vec<usize>,
    order: Vec<Place>,
    turns: Vec<(EntityId, Tick)>,
}

/// A place in the queue. The first to be sent is the least: 8 bits that go down with the wait, 24 bits that go up with
/// the distance, then the index in [`Desk::slots`]. One number sorts much faster than three.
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

impl Turns {
    /// Calls `send` with the slot of each of `near` until it answers `false`: first those who have waited the longest,
    /// newcomers before all, and the nearest first among equals. About `fits` of them have room. `ids` has the ID of
    /// each slot, in order.
    pub(crate) fn take(
        &mut self,
        now: Tick,
        near: &[Found],
        ids: &[EntityId],
        fits: usize,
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
        desk.slots.clear();
        desk.order.clear();
        desk.turns.clear();
        let mut before = self.0.iter().peekable();
        for (word, &marks) in desk.marks.iter().enumerate() {
            let mut left = marks;
            while left != 0 {
                let slot = word * 64 + left.trailing_zeros() as usize;
                left &= left - 1;
                let id = ids[slot];
                while before.next_if(|(other, _)| *other < id).is_some() {}
                let last = before
                    .next_if(|(other, _)| *other == id)
                    .map_or(NEVER, |&(_, last)| last);
                let index = desk.slots.len();
                desk.order
                    .push(Place::new(now, last, desk.distances[slot], index));
                desk.slots.push(slot);
                desk.turns.push((id, last));
            }
        }
        // Only those who may have room have to be in order.
        let mut left = desk.order.as_mut_slice();
        'queue: while !left.is_empty() {
            let part = left.len().min(fits + 1);
            if part < left.len() {
                left.select_nth_unstable(part);
            }
            let (first, others) = left.split_at_mut(part);
            first.sort_unstable();
            for place in first {
                if !send(desk.slots[place.index()]) {
                    break 'queue;
                }
                desk.turns[place.index()].1 = now;
            }
            left = others;
        }
        mem::swap(&mut self.0, &mut desk.turns);
    }
}
