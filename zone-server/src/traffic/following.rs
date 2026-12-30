//! Each ride follows whoever is ahead, gives way at junctions and brakes for people.
//!
//! Why the junctions cannot lock up: a ride enters a turn only with a grant for its whole way to a stretch with room for
//! it, with nobody waiting on the way, so whoever holds a turn can always drive on, and whoever waits holds none.
//! Waiting can therefore only go in a circle when a whole ring of lanes is full, and one that has found no room for
//! 10 s picks another way, which takes most rings apart.

use std::collections::BTreeMap;

use worldsim_core::{
    LetGo, Obstacle, OnLane, Record, Ride, RideState, Traffic, Universe, Vec3, ZoneId,
};
use worldsim_navigation::{LaneId, Lanes};

use super::{
    STANDSTILL,
    cuts::{Cuts, Part, ROOM},
    driving,
    grants::Junctions,
    people::People,
    place,
    rider::Rider,
    road::{Forks, Road},
};

/// Drives as on a road: close behind the one ahead, several on a lane, and it gives way at junctions.
pub struct Following {
    lanes: Lanes,
    forks: Forks,
    junctions: Junctions,
    riders: Vec<Rider>,
    /// Those of the riders, in the same order.
    states: Vec<RideState>,
    /// The zone that it drives in, if there are others.
    zone: Option<(ZoneId, Cuts)>,
    /// Those that share lanes with it.
    neighbors: Vec<ZoneId>,
    /// What each of them showed last, and whether it is open.
    abroad: BTreeMap<ZoneId, (bool, Vec<OnLane>)>,
}

impl Following {
    /// Places up to `count` rides of `universe` on `lanes`, near `start` first.
    pub fn new(universe: &dyn Universe, lanes: Lanes, count: usize, start: Vec3) -> Self {
        Self::build(universe, lanes, count, start, None)
    }

    /// The same, for one zone among others. `cuts` says where it drives.
    pub fn in_zone(
        universe: &dyn Universe,
        lanes: Lanes,
        count: usize,
        start: Vec3,
        zone: (ZoneId, Cuts),
    ) -> Self {
        Self::build(universe, lanes, count, start, Some(zone))
    }

    fn build(
        universe: &dyn Universe,
        lanes: Lanes,
        count: usize,
        start: Vec3,
        zone: Option<(ZoneId, Cuts)>,
    ) -> Self {
        let riders = place::riders(universe, &lanes, count, start, |lane, rear, front| {
            zone.as_ref().is_none_or(|(own, cuts)| {
                fits(front - rear)
                    && match cuts.part(lane) {
                        Part::Whole(zone) => zone == *own,
                        Part::Cut(from, along, _) if from == *own => front <= along - ROOM,
                        // Someone may just have been handed over there, at full speed: `KeepClear` of the model.
                        Part::Cut(_, along, to) => {
                            let speed = lanes.lane(lane).shape().speed;
                            let stops_in = speed * speed / (2.0 * driving::HARDEST);
                            to == *own && rear >= along + stops_in + 2.0 * STANDSTILL
                        }
                    }
            })
        });
        let states = riders.iter().map(|rider| rider.standing(&lanes)).collect();
        let leaves = (0..)
            .map(LaneId)
            .take(lanes.len())
            .map(|lane| cut_from(zone.as_ref(), lane).is_some())
            .collect();
        let neighbors = zone.as_ref();
        let neighbors = neighbors.map_or_else(Vec::new, |(own, cuts)| cuts.around(*own));
        Self {
            neighbors,
            forks: Forks::new(&lanes),
            junctions: Junctions::new(leaves),
            lanes,
            riders,
            states,
            zone,
            abroad: BTreeMap::new(),
        }
    }

    /// Up to where it may drive if the zone after the next cut takes nobody now. The rear of one that a server before this
    /// one handed over can still be on this side: `StayBack` of the model.
    fn closed(&self, rider: &Rider) -> Option<f32> {
        let mut start = 0.0;
        for &lane in &rider.route {
            if let Some((along, to)) = cut_from(self.zone.as_ref(), lane) {
                let open = self.abroad.get(&to).is_some_and(|(open, _)| *open);
                return (!open).then_some(start + along - ROOM);
            }
            start += self.lanes.lane(lane).length();
        }
        None
    }
}

/// Whether a ride of this length has room on either side of a cut, and does not hang over the junction before it.
fn fits(length: f32) -> bool {
    length + STANDSTILL <= ROOM
}

/// Where a lane leaves the ground of this zone, in meters from its start, and for which one.
fn cut_from(zone: Option<&(ZoneId, Cuts)>, lane: LaneId) -> Option<(f32, ZoneId)> {
    let (own, cuts) = zone?;
    match cuts.part(lane) {
        Part::Cut(from, along, to) if from == *own => Some((along, to)),
        Part::Whole(_) | Part::Cut(..) => None,
    }
}

impl Traffic for Following {
    fn states(&self) -> &[RideState] {
        &self.states
    }

    fn step(&mut self, in_the_way: &[Obstacle]) {
        for rider in &mut self.riders {
            rider.look_ahead(&self.lanes, driving::horizon(rider));
        }
        let abroad = self.abroad.values().flat_map(|(_, rides)| rides);
        let road = Road::new(&self.lanes, &self.riders, abroad);
        self.junctions.grant(&self.lanes, &road, &mut self.riders);
        let points = |gives_way| {
            let of_that_sort = move |obstacle: &&Obstacle| obstacle.gives_way == gives_way;
            People::new(in_the_way.iter().filter(of_that_sort).map(|one| one.at))
        };
        let (people, blocks) = (points(true), points(false));
        // All decide from where everyone was, then all move.
        let moves: Vec<driving::Decision> = self
            .riders
            .iter()
            .enumerate()
            .map(|(number, rider)| {
                driving::decide(
                    &self.lanes,
                    &self.forks,
                    &road,
                    &people,
                    &blocks,
                    rider,
                    number,
                    self.closed(rider),
                )
            })
            .collect();
        let riders = self.riders.iter_mut().zip(&mut self.states);
        for ((rider, state), decision) in riders.zip(moves) {
            rider.drive(&self.lanes, &mut self.junctions, &decision);
            rider.follow(&self.lanes, state);
        }
    }

    fn ride(&self, number: usize) -> &Ride {
        &self.riders[number].ride
    }

    fn hold(&mut self, number: usize, held: bool) {
        self.riders[number].held = held;
    }

    fn let_go(&mut self) -> Vec<LetGo> {
        let mut gone = Vec::new();
        for (number, rider) in self.riders.iter().enumerate() {
            // Its rear is on the same lane, see `fits`.
            let lane = rider.route[0];
            if let Some((along, to)) = cut_from(self.zone.as_ref(), lane)
                && rider.front > along
                && self.closed(rider).is_none()
                && !rider.held
            {
                gone.push(LetGo {
                    number,
                    to,
                    saved: rider.save(),
                    at: rider.on_first(),
                });
            }
        }
        for one in gone.iter().rev() {
            self.riders.remove(one.number);
            self.states.remove(one.number);
        }
        gone
    }

    fn take_in(&mut self, universe: &dyn Universe, saved: &Record) -> bool {
        let rider = Rider::resume(universe, saved).filter(|rider| {
            let lane = rider.route[0];
            let known = (lane.0 as usize) < self.lanes.len();
            known
                && fits(rider.ride.length)
                && rider.front <= self.lanes.lane(lane).length()
                && self.zone.as_ref().is_some_and(|(own, cuts)| {
                    matches!(cuts.part(lane), Part::Cut(_, along, to) if to == *own && rider.front > along)
                })
        });
        let Some(rider) = rider else {
            return false;
        };
        self.states.push(rider.standing(&self.lanes));
        self.riders.push(rider);
        true
    }

    fn zones(&self) -> Vec<ZoneId> {
        self.neighbors.clone()
    }

    fn show(&self, zone: ZoneId) -> Vec<OnLane> {
        let Some((own, cuts)) = &self.zone else {
            return Vec::new();
        };
        let comes =
            |lane| matches!(cuts.part(lane), Part::Cut(from, _, to) if from == zone && to == *own);
        let first = self.riders.iter().map(Rider::on_first);
        first.filter(|one| comes(LaneId(one.lane))).collect()
    }

    fn see(&mut self, zone: ZoneId, open: bool, rides: Vec<OnLane>) {
        self.abroad.insert(zone, (open, rides));
    }
}
