//! Who may enter which turn.

use std::{cmp::Reverse, collections::BTreeSet};

use worldsim_core::Ride;
use worldsim_navigation::{LaneId, Lanes};

use super::{STANDSTILL, driving, rider::Rider, road::Road, seconds};

/// After this long in vain, a ride that only waits for held turns keeps others off the turns that cross them, so
/// that a steady flow cannot starve it.
const PATIENCE: u32 = seconds(5);
/// A ride that finds no room for this long picks another way, so that a ring of full lanes comes apart.
const THINKS_AGAIN: u32 = seconds(10);

/// The room kept on a lane for rides that have a grant up to it and are not there yet.
#[derive(Clone, Copy, Default)]
struct Kept {
    rides: u32,
    meters: f32,
}

pub(super) struct Junctions {
    /// For each lane, how many rides hold it, if it is a turn.
    held: Vec<u32>,
    kept: Vec<Kept>,
    /// For each lane, whether it leads to another zone. What comes after it is not for this one to grant.
    leaves: Vec<bool>,
}

/// A way through one junction or more, up to a stretch with room.
struct Way {
    turns: Vec<LaneId>,
    /// The places in the route of the first and the last lane of that stretch.
    entry: usize,
    last: usize,
}

impl Junctions {
    pub(super) fn new(lanes: usize) -> Self {
        Self {
            held: vec![0; lanes],
            kept: vec![Kept::default(); lanes],
            leaves: vec![false; lanes],
        }
    }

    /// `leaves` says for each lane whether it leads to where this zone does not drive now.
    pub(super) fn part(&mut self, leaves: Vec<bool>) {
        self.leaves = leaves;
    }

    /// A ride came with the turns that it holds.
    pub(super) fn take_in(&mut self, lanes: &Lanes, rider: &Rider) {
        for &lane in rider.route.iter().take(rider.clear) {
            if lanes.lane(lane).is_turn() {
                self.held[lane.0 as usize] += 1;
            }
        }
        if let Some(index) = rider.booked {
            self.keep(rider.route[index], &rider.ride);
        }
    }

    /// Takes back what a ride may drive on, but for the first `clear` lanes of its route.
    pub(super) fn take_back(&mut self, lanes: &Lanes, rider: &mut Rider, clear: usize) {
        for &lane in rider.route.iter().take(rider.clear).skip(clear) {
            if lanes.lane(lane).is_turn() {
                self.release(lane);
            }
        }
        if let Some(index) = rider.booked.filter(|&index| index >= clear) {
            self.arrive(rider.route[index], &rider.ride);
            rider.booked = None;
        }
        rider.clear = rider.clear.min(clear);
        rider.forget_the_rest();
    }

    fn keep(&mut self, lane: LaneId, ride: &Ride) {
        let kept = &mut self.kept[lane.0 as usize];
        kept.rides += 1;
        kept.meters += ride.length + STANDSTILL;
    }

    pub(super) fn release(&mut self, turn: LaneId) {
        self.held[turn.0 as usize] -= 1;
    }

    pub(super) fn arrive(&mut self, lane: LaneId, ride: &Ride) {
        let kept = &mut self.kept[lane.0 as usize];
        kept.rides -= 1;
        kept.meters = if kept.rides == 0 {
            0.0
        } else {
            kept.meters - ride.length - STANDSTILL
        };
    }

    /// Serves those that come close to a turn: the longest wait first, then the lowest ID.
    pub(super) fn grant(&mut self, lanes: &Lanes, road: &Road, riders: &mut [Rider]) {
        let mut asking: Vec<usize> = (0..riders.len())
            .filter(|&number| {
                let rider = &riders[number];
                !rider.held
                    && !rider.frozen
                    && rider.clear < rider.route.len()
                    && !self.leave(rider, (0, rider.clear))
                    && rider.start_of(lanes, rider.clear) - rider.front <= driving::asks_from(rider)
            })
            .collect();
        asking.sort_by_key(|&number| (Reverse(riders[number].waited), number));
        let mut claimed = BTreeSet::new();
        for number in asking {
            let Some(way) = self.way(lanes, road, riders, number) else {
                let rider = &mut riders[number];
                rider.waited += 1;
                if rider.waited.is_multiple_of(THINKS_AGAIN) {
                    rider.forget_the_rest();
                }
                continue;
            };
            let rider = &riders[number];
            let crossing = |turn: &LaneId| lanes.lane(*turn).crosses();
            let held = way.turns.iter().flat_map(crossing).any(|&other| {
                let own = rider
                    .route
                    .iter()
                    .take(rider.clear)
                    .filter(|&&id| id == other)
                    .count();
                self.held[other.0 as usize] as usize > own
            });
            let barred = way
                .turns
                .iter()
                .flat_map(crossing)
                .any(|other| claimed.contains(other));
            if held || barred {
                if held && !barred && rider.waited >= PATIENCE {
                    claimed.extend(way.turns);
                }
                riders[number].waited += 1;
                continue;
            }
            self.give(lanes, &way, &mut riders[number]);
        }
    }

    fn give(&mut self, lanes: &Lanes, way: &Way, rider: &mut Rider) {
        for &turn in &way.turns {
            self.held[turn.0 as usize] += 1;
        }
        if let Some(index) = rider.booked {
            self.arrive(rider.route[index], &rider.ride);
        }
        self.keep(rider.route[way.entry], &rider.ride);
        rider.booked = Some(way.entry);
        rider.clear = way.last + 1;
        rider.clear_the_rest(lanes);
        rider.waited = 0;
    }

    /// From the next turn of a ride to the first stretch with room for all of it. `None` if there is none, or if
    /// someone on the way is going to stand there.
    fn way(&self, lanes: &Lanes, road: &Road, riders: &mut [Rider], number: usize) -> Option<Way> {
        let (head, _) = riders[number].head(lanes);
        let (mut first, mut end) = (head, riders[number].clear);
        let mut turns = Vec::new();
        loop {
            // Up to here, nobody may be waiting ahead.
            if self.waits(lanes, road, riders, number, (first, end), first == head) {
                return None;
            }
            let rider = &mut riders[number];
            turns.push(rider.route[end]);
            (first, end) = (end + 1, end + 1);
            loop {
                if end == rider.route.len() && !rider.extend(lanes) {
                    return None;
                }
                if lanes.lane(rider.route[end]).is_turn() {
                    break;
                }
                end += 1;
            }
            let leaves = self.leave(rider, (first, end));
            if self.room(lanes, road, rider, number, (first, end)) {
                return Some(Way {
                    turns,
                    entry: first,
                    last: end - 1,
                });
            }
            if leaves {
                return None;
            }
        }
    }

    /// Whether one of these lanes of the route leads to another zone.
    fn leave(&self, rider: &Rider, (first, end): (usize, usize)) -> bool {
        let mut lanes = rider.route.iter().take(end).skip(first);
        lanes.any(|lane| self.leaves[lane.0 as usize])
    }

    /// Whether a ride ahead on these lanes of the route has no grant to go past them.
    fn waits(
        &self,
        lanes: &Lanes,
        road: &Road,
        riders: &[Rider],
        number: usize,
        (first, end): (usize, usize),
        own_stretch: bool,
    ) -> bool {
        let rider = &riders[number];
        let stretch = || rider.route.iter().take(end).skip(first);
        stretch().enumerate().any(|(place, &lane)| {
            // Room is kept here for one that is on its way.
            let booked = !own_stretch && self.kept[lane.0 as usize].rides > 0;
            let past = if own_stretch && place == 0 {
                rider.front - rider.start_of(lanes, first)
            } else {
                f32::NEG_INFINITY
            };
            // Nobody gets past one that waits, so the nearest one tells.
            booked
                || road.next(lane, past, number).is_some_and(|one| {
                    // One of another zone is past every turn that this one grants.
                    riders.get(one.rider).is_some_and(|other| {
                        let stops = other.route[other.clear - 1];
                        stretch().any(|&id| id == stops)
                    })
                })
        })
    }

    /// Whether the stretch has room for the whole ride behind the last one there.
    fn room(
        &self,
        lanes: &Lanes,
        road: &Road,
        rider: &Rider,
        number: usize,
        (first, end): (usize, usize),
    ) -> bool {
        let (mut free, mut kept, mut behind) = (0.0, 0.0, None);
        for &lane in rider.route.iter().take(end).skip(first) {
            kept += self.kept[lane.0 as usize].meters;
            if behind.is_none() {
                behind = road
                    .on(lane)
                    .iter()
                    .find(|one| one.rider != number)
                    .map(|one| free + one.rear);
            }
            free += lanes.lane(lane).length();
        }
        behind.unwrap_or(free) - kept >= rider.ride.length + STANDSTILL
    }
}
