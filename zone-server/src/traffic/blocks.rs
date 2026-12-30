//! Driving by blocks, as trains do. The simple one: it shows what any traffic must do, which is to keep its rides
//! apart, to get them somewhere and to stop for people.
//!
//! A lane or a turn holds one ride at a time. A ride takes, all at once, everything up to a stretch that holds all of
//! it, so whoever waits holds no turn, and it gives back what its rear has left. Rides of a full circle of lanes
//! would wait for good: none starts with another just ahead, and one that waits long picks another way.

use std::{cmp::Reverse, iter};

use worldsim_core::{Obstacle, Ride, RideState, Traffic, Universe, Vec3};
use worldsim_navigation::{LaneId, Lanes};

use super::{STANDSTILL, TICK, people::People, place, rider::Rider, seconds};

/// How far ahead a ride looks for people, and how close to the end of what it holds it asks for more, in meters.
const AHEAD: f32 = 10.0;
/// How far the rear is past a lane before the ride gives it back, in meters.
const BEHIND: f32 = 1.0;
/// A ride that waits this long picks another way.
const THINKS_AGAIN: u32 = seconds(10);

/// The simple traffic: constant speeds, sudden stops, and never two rides on a lane.
pub struct Blocks {
    lanes: Lanes,
    /// For each lane, the number of the ride that holds it.
    taken: Vec<Option<usize>>,
    /// Each holds the first `clear` lanes of its route.
    riders: Vec<Rider>,
    states: Vec<RideState>,
}

/// The lanes that one gets to next from `lane`, past the turns.
fn after(lanes: &Lanes, lane: LaneId) -> impl Iterator<Item = LaneId> + '_ {
    lanes.lane(lane).shape().next.iter().flat_map(|&next| {
        let shape = lanes.lane(next).shape();
        match shape.junction {
            Some(_) => shape.next.clone(),
            None => vec![next],
        }
    })
}

impl Blocks {
    /// Places up to `count` rides of `universe` on `lanes`, near `start` first. Fewer fit than on a road.
    pub fn new(universe: &dyn Universe, lanes: Lanes, count: usize, start: Vec3) -> Self {
        let mut spoken_for = vec![false; lanes.len()];
        let riders = place::riders(universe, &lanes, count, start, |own, _, _| {
            let around = || iter::once(own).chain(after(&lanes, own));
            let free = around().all(|id| !spoken_for[id.0 as usize]);
            if free {
                around().for_each(|id| spoken_for[id.0 as usize] = true);
            }
            free
        });
        let mut taken = vec![None; lanes.len()];
        for (number, rider) in riders.iter().enumerate() {
            taken[rider.route[0].0 as usize] = Some(number);
        }
        let states = riders.iter().map(|rider| rider.standing(&lanes)).collect();
        Self {
            lanes,
            taken,
            riders,
            states,
        }
    }

    /// Takes all from the end of what a ride holds up to a stretch that holds all of it, or nothing.
    fn take(&mut self, number: usize) -> bool {
        let rider = &mut self.riders[number];
        let free = |id: LaneId| self.taken[id.0 as usize].is_none_or(|by| by == number);
        let (mut end, mut stretch) = (rider.clear, 0.0);
        while stretch < rider.ride.length + STANDSTILL {
            if end == rider.route.len() && !rider.extend(&self.lanes) {
                return false;
            }
            let lane = self.lanes.lane(rider.route[end]);
            // Also the other ways from the lane before, where two rides would be side by side.
            let beside = &self.lanes.lane(rider.route[end - 1]).shape().next;
            if !beside.iter().chain(lane.crosses()).all(|&id| free(id)) {
                return false;
            }
            stretch = if lane.is_turn() {
                0.0
            } else {
                stretch + lane.length()
            };
            end += 1;
        }
        for &id in rider.route.iter().take(end).skip(rider.clear) {
            self.taken[id.0 as usize] = Some(number);
        }
        rider.clear = end;
        true
    }

    fn drive(&mut self, number: usize, people: &People) {
        if self.riders[number].held {
            self.states[number].velocity = Vec3::default();
            return;
        }
        let rider = &self.riders[number];
        if rider.start_of(&self.lanes, rider.clear) - rider.front < AHEAD {
            let took = self.take(number);
            let rider = &mut self.riders[number];
            rider.waited = if took { 0 } else { rider.waited + 1 };
            if !took && rider.waited.is_multiple_of(THINKS_AGAIN) {
                rider.forget_the_rest();
            }
        }
        let rider = &mut self.riders[number];
        while rider.start_of(&self.lanes, rider.route.len()) < rider.front + AHEAD
            && rider.extend(&self.lanes)
        {}
        let lane = self.lanes.lane(rider.route[rider.head(&self.lanes).0]);
        let speed = lane.shape().speed.min(rider.ride.top_speed);
        let mut front = (rider.front + speed * TICK).min(rider.start_of(&self.lanes, rider.clear));
        if let Some(away) = people.ahead(&self.lanes, rider, AHEAD) {
            front = front.min(rider.front + away - STANDSTILL);
        }
        rider.front = front.max(rider.front);
        while rider.clear > 1 {
            let first = rider.route[0];
            let length = self.lanes.lane(first).length();
            if rider.front - rider.ride.length < length + BEHIND {
                break;
            }
            rider.route.pop_front();
            rider.front -= length;
            rider.clear -= 1;
            // A small circle may have it a second time.
            if !rider.route.iter().take(rider.clear).any(|&id| id == first) {
                self.taken[first.0 as usize] = None;
            }
        }
        rider.follow(&self.lanes, &mut self.states[number]);
    }
}

impl Traffic for Blocks {
    fn states(&self) -> &[RideState] {
        &self.states
    }

    fn step(&mut self, in_the_way: &[Obstacle]) {
        // Whatever it is, a ride stops for it and waits.
        let people = People::new(in_the_way.iter().map(|obstacle| obstacle.at));
        // The longest wait first.
        let mut order: Vec<usize> = (0..self.riders.len()).collect();
        order.sort_by_key(|&number| Reverse(self.riders[number].waited));
        for number in order {
            self.drive(number, &people);
        }
    }

    fn ride(&self, number: usize) -> &Ride {
        &self.riders[number].ride
    }

    fn hold(&mut self, number: usize, held: bool) {
        self.riders[number].held = held;
    }
}
