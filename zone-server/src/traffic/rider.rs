//! One ride: its numbers, its route and where it is on it.

use std::collections::VecDeque;

use worldsim_core::{Lean, OnLane, Record, Ride, RideState, Universe, Vec3};
use worldsim_navigation::{LaneId, Lanes};

use super::{TICK, driving::Decision, grants::Junctions, makes_sense};
use crate::random::Random;

/// The most lanes of a route.
pub(super) const MOST_LANES: usize = 32;

pub(super) struct Rider {
    pub(super) ride: Ride,
    /// What the universe made it from.
    pub(super) seed: u64,
    /// The first one is the one its rear is on.
    pub(super) route: VecDeque<LaneId>,
    /// How many lanes of the route it may drive on. The next one is a turn, or not chosen yet.
    pub(super) clear: usize,
    /// How far its front is from the start of the first lane, in meters.
    pub(super) front: f32,
    pub(super) speed: f32,
    /// Ticks for which it has asked for a turn in vain.
    pub(super) waited: u32,
    /// Ticks for which it has stood because someone is in the way.
    pub(super) held_up: u32,
    /// The place in the route of the lane on which room is kept for it, until it gets there.
    pub(super) booked: Option<usize>,
    /// It stays where it is, whatever happens.
    pub(super) held: bool,
    pub(super) random: Random,
}

impl Rider {
    /// Stands with its front `front` meters along `lane`, which is not a turn.
    pub(super) fn new((seed, ride): (u64, Ride), lane: LaneId, front: f32, random: Random) -> Self {
        Self {
            ride,
            seed,
            route: VecDeque::from([lane]),
            clear: 1,
            front,
            speed: 0.0,
            waited: 0,
            held_up: 0,
            booked: None,
            held: false,
            random,
        }
    }

    /// What it needs to go on elsewhere. It waits for no turn, and its rear has left all of them.
    pub(super) fn save(&self) -> Record {
        Record::default()
            .with(1, &self.seed)
            .with(2, &u64::from(self.route[0].0))
            .with(3, &self.front)
            .with(4, &self.speed)
            .with(5, &self.random.state())
    }

    /// `None` for a record that makes no sense. Whoever calls it checks the lane.
    pub(super) fn resume(universe: &dyn Universe, saved: &Record) -> Option<Self> {
        let seed = saved.get(1)?;
        let ride = universe.ride(seed).filter(makes_sense)?;
        let lane = LaneId(u32::try_from(saved.get::<u64>(2)?).ok()?);
        let (front, pace): (f32, f32) = (saved.get(3)?, saved.get(4)?);
        let fine = front.is_finite() && (0.0..=ride.top_speed).contains(&pace);
        let random = Random::from_state(saved.get(5)?);
        fine.then(|| Self {
            speed: pace,
            ..Self::new((seed, ride), lane, front, random)
        })
    }

    /// Where it is on the lane that its rear is on.
    pub(super) fn on_first(&self) -> OnLane {
        OnLane {
            lane: self.route[0].0,
            rear: self.front - self.ride.length,
            front: self.front,
            speed: self.speed,
        }
    }

    /// From the start of the first lane to the start of the one at `index`, in meters.
    pub(super) fn start_of(&self, lanes: &Lanes, index: usize) -> f32 {
        self.route
            .iter()
            .take(index)
            .map(|&id| lanes.lane(id).length())
            .sum()
    }

    /// The place in the route of the lane its front is on, and where that lane starts.
    pub(super) fn head(&self, lanes: &Lanes) -> (usize, f32) {
        let mut start = 0.0;
        for (index, &id) in self.route.iter().enumerate() {
            let end = start + lanes.lane(id).length();
            if self.front <= end || index + 1 == self.route.len() {
                return (index, start);
            }
            start = end;
        }
        (0, 0.0)
    }

    /// Adds a lane at the end of the route, picked at random among those that follow.
    pub(super) fn extend(&mut self, lanes: &Lanes) -> bool {
        if self.route.len() >= MOST_LANES {
            return false;
        }
        let Some(&last) = self.route.back() else {
            return false;
        };
        let next = &lanes.lane(last).shape().next;
        let pick = self.random.next() % next.len() as u64;
        let Some(&id) = usize::try_from(pick).ok().and_then(|pick| next.get(pick)) else {
            return false;
        };
        self.route.push_back(id);
        true
    }

    /// Chooses lanes until the route goes `far` meters past the front, and clears those that need no grant.
    pub(super) fn look_ahead(&mut self, lanes: &Lanes, far: f32) {
        let mut length = self.start_of(lanes, self.route.len());
        while length < self.front + far && self.extend(lanes) {
            length = self.start_of(lanes, self.route.len());
        }
        self.clear_the_rest(lanes);
    }

    /// Drops the lanes that it may not drive on yet, to choose others.
    pub(super) fn forget_the_rest(&mut self) {
        self.route.truncate(self.clear);
    }

    pub(super) fn clear_the_rest(&mut self, lanes: &Lanes) {
        while self
            .route
            .get(self.clear)
            .is_some_and(|&id| !lanes.lane(id).is_turn())
        {
            self.clear += 1;
        }
    }

    pub(super) fn drive(&mut self, lanes: &Lanes, junctions: &mut Junctions, decision: &Decision) {
        self.held_up = decision.held_up;
        let line = self.start_of(lanes, self.clear);
        let limit = line.min(decision.no_farther).max(self.front);
        let front = (self.front + decision.speed * TICK).min(limit);
        self.speed = (front - self.front) / TICK;
        self.front = front;
        if let Some(index) = self.booked
            && self.front > self.start_of(lanes, index)
        {
            junctions.arrive(self.route[index], &self.ride);
            self.booked = None;
        }
        // What the rear has left.
        while let Some(&first) = self.route.front() {
            let left = lanes.lane(first);
            if self.front - self.ride.length < left.length() || self.route.len() == 1 {
                break;
            }
            if left.is_turn() {
                junctions.release(first);
            }
            self.route.pop_front();
            self.front -= left.length();
            self.clear -= 1;
            self.booked = self.booked.map(|index| index.saturating_sub(1));
        }
    }

    /// The point `along` meters from the start of the first lane.
    fn point(&self, lanes: &Lanes, along: f32) -> Vec3 {
        let mut left = along;
        for (index, &id) in self.route.iter().enumerate() {
            let lane = lanes.lane(id);
            if left <= lane.length() || index + 1 == self.route.len() {
                return lane.at(left);
            }
            left -= lane.length();
        }
        Vec3::default()
    }

    /// Where it is, standing still.
    pub(super) fn standing(&self, lanes: &Lanes) -> RideState {
        let (position, heading) = self.pose(lanes);
        RideState {
            kind: self.ride.kind,
            position,
            velocity: Vec3::default(),
            heading,
            lean: Lean::default(),
        }
    }

    /// Brings `state`, which was one tick ago, to where it is now.
    pub(super) fn follow(&self, lanes: &Lanes, state: &mut RideState) {
        let from = state.position;
        (state.position, state.heading) = self.pose(lanes);
        state.velocity = Vec3::new(
            (state.position.x - from.x) / TICK,
            (state.position.y - from.y) / TICK,
            (state.position.z - from.z) / TICK,
        );
    }

    /// Its position and heading: in the middle between two points of the route, a third of its length from its
    /// center on each side.
    fn pose(&self, lanes: &Lanes) -> (Vec3, f32) {
        let center = self.front - self.ride.length / 2.0;
        let back = self.point(lanes, center - self.ride.length / 3.0);
        let fore = self.point(lanes, center + self.ride.length / 3.0);
        let position = Vec3::new(
            f32::midpoint(back.x, fore.x),
            f32::midpoint(back.y, fore.y),
            f32::midpoint(back.z, fore.z),
        );
        (position, (fore.y - back.y).atan2(fore.x - back.x))
    }
}
