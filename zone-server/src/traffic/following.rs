//! Each ride follows whoever is ahead, gives way at junctions and brakes for people.
//!
//! Why the junctions cannot lock up: a ride enters a turn only with a grant for its whole way to a stretch with room for
//! it, with nobody waiting on the way, so whoever holds a turn can always drive on, and whoever waits holds none.
//! Waiting can therefore only go in a circle when a whole ring of lanes is full, and one that has found no room for
//! 10 s picks another way, which takes most rings apart.

use std::collections::BTreeSet;

use worldsim_core::{Obstacle, Record, Ride, RideState, Traffic, Universe, Vec3, ZoneId};
use worldsim_navigation::{LaneId, Lanes};

use super::{
    STANDSTILL,
    cuts::{Cuts, Knot, Part, ROOM},
    driving,
    grants::Junctions,
    people::People,
    place,
    rider::Rider,
    road::{Forks, Road},
    shared::{LetGo, OnLane, SharedTraffic},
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
    zone: Option<Zone>,
    /// The other zones that take rides.
    open: BTreeSet<ZoneId>,
    /// The rides that others drive.
    abroad: Vec<OnLane>,
}

/// Which of the lanes one zone among others drives on.
struct Zone {
    own: ZoneId,
    cuts: Cuts,
    /// The knots that it got and does not drive in yet.
    shut: BTreeSet<Knot>,
    /// Those to hear from before it does.
    unsettled: BTreeSet<ZoneId>,
    /// Those that share lanes with it.
    neighbors: Vec<ZoneId>,
    /// It has not given away yet what it had to at the last change of map.
    must_give: bool,
}

impl Zone {
    fn new((own, cuts): (ZoneId, Cuts)) -> Self {
        Self {
            own,
            shut: BTreeSet::new(),
            unsettled: BTreeSet::new(),
            neighbors: cuts.around(own),
            must_give: false,
            cuts,
        }
    }

    fn drives(&self, knot: Knot) -> bool {
        self.cuts.owner(knot) == self.own && !self.shut.contains(&knot)
    }

    /// Where the front of a ride is.
    fn knot(&self, lanes: &Lanes, rider: &Rider) -> Knot {
        let (head, start) = rider.head(lanes);
        let halves = self.cuts.halves(rider.route[head]);
        match halves.cut {
            Some((along, last)) if rider.front > start + along => last,
            Some(_) | None => halves.first,
        }
    }

    /// For each lane, whether it leads from where this zone drives to where it does not.
    fn leaves(&self, lanes: &Lanes) -> Vec<bool> {
        let leaves = |lane| {
            let halves = self.cuts.halves(lane);
            let last = halves.cut.map(|(_, last)| last);
            self.drives(halves.first) && last.is_some_and(|last| !self.drives(last))
        };
        (0..).map(LaneId).take(lanes.len()).map(leaves).collect()
    }

    /// How many lanes of its route a ride has before the first cut ahead with another zone behind it.
    fn before_the_next(&self, lanes: &Lanes, rider: &Rider) -> Option<usize> {
        let own = self.cuts.owner(self.knot(lanes, rider));
        let mut start = 0.0;
        for (index, &lane) in rider.route.iter().enumerate() {
            if let Some((along, last)) = self.cuts.halves(lane).cut
                && rider.front <= start + along
                && self.cuts.owner(last) != own
            {
                return Some(index + 1);
            }
            start += lanes.lane(lane).length();
        }
        None
    }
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
        let mut following = Self {
            forks: Forks::new(&lanes),
            junctions: Junctions::new(lanes.len()),
            lanes,
            riders,
            states,
            zone: zone.map(Zone::new),
            open: BTreeSet::new(),
            abroad: Vec::new(),
        };
        following.part();
        following
    }

    /// Tells the junctions where this zone does not drive.
    fn part(&mut self) {
        if let Some(zone) = &self.zone {
            self.junctions.part(zone.leaves(&self.lanes));
        }
    }

    /// Up to where it may drive if nobody takes it after the next cut now. The rear of one that a server before this one
    /// handed over can still be on this side: `StayBack` of the model.
    fn closed(&self, rider: &Rider) -> Option<f32> {
        let zone = self.zone.as_ref()?;
        let mut start = 0.0;
        for &lane in &rider.route {
            if let Some((along, last)) = zone.cuts.halves(lane).cut
                && rider.front <= start + along
                && !zone.drives(last)
            {
                let open = self.open.contains(&zone.cuts.owner(last));
                return (!open).then_some(start + along - ROOM);
            }
            start += self.lanes.lane(lane).length();
        }
        None
    }

    /// Takes back the turns of those behind one that comes and has none. They would wait for it, and it for their turns.
    fn goes_first(&mut self, first: &Rider) {
        let (head, start) = first.head(&self.lanes);
        if first.clear > head + 1 {
            return;
        }
        for rider in &mut self.riders {
            let place = rider
                .route
                .iter()
                .position(|&lane| lane == first.route[head]);
            if let Some(place) = place
                && rider.front - rider.start_of(&self.lanes, place) < first.front - start
            {
                self.junctions.take_back(&self.lanes, rider, place + 1);
            }
        }
    }
}

/// Whether a ride of this length has room on either side of a cut, and does not hang over the junction before it.
fn fits(length: f32) -> bool {
    length + STANDSTILL <= ROOM
}

impl Traffic for Following {
    fn states(&self) -> &[RideState] {
        &self.states
    }

    fn step(&mut self, in_the_way: &[Obstacle]) {
        for rider in &mut self.riders {
            let zone = self.zone.as_ref();
            rider.frozen = zone.is_some_and(|zone| !zone.drives(zone.knot(&self.lanes, rider)));
            if !rider.frozen {
                rider.look_ahead(&self.lanes, driving::horizon(rider));
            }
        }
        let road = Road::new(&self.lanes, &self.riders, self.abroad.iter());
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
            // It keeps its speed, for whoever drives it on.
            if !rider.frozen {
                rider.drive(&self.lanes, &mut self.junctions, &decision);
            }
            rider.follow(&self.lanes, state);
        }
    }

    fn ride(&self, number: usize) -> &Ride {
        &self.riders[number].ride
    }

    fn hold(&mut self, number: usize, held: bool) {
        self.riders[number].held = held;
    }
}

impl SharedTraffic for Following {
    fn let_go(&mut self) -> Vec<LetGo> {
        let Some(zone) = &self.zone else {
            return Vec::new();
        };
        let mut gone = Vec::new();
        for (number, rider) in self.riders.iter().enumerate() {
            let knot = zone.knot(&self.lanes, rider);
            let to = zone.cuts.owner(knot);
            // One that has just passed a cut can wait here until the other zone takes it. For all others, that zone waits.
            let crosses = zone.cuts.owner(zone.cuts.halves(rider.route[0]).first) == zone.own;
            let crosses = crosses && !zone.must_give && !rider.came;
            let waits = crosses && (rider.held || !self.open.contains(&to));
            if to != zone.own && !waits {
                gone.push(LetGo {
                    number,
                    to,
                    saved: rider.save(),
                    at: rider.on_first(),
                    crosses,
                });
            }
        }
        for rider in &mut self.riders {
            rider.came = false;
        }
        for one in gone.iter().rev() {
            let mut rider = self.riders.remove(one.number);
            self.junctions.take_back(&self.lanes, &mut rider, 0);
            self.states.remove(one.number);
        }
        if let Some(zone) = &mut self.zone {
            zone.must_give = false;
        }
        gone
    }

    fn redraw(&mut self, owner: &dyn Fn(Vec3) -> ZoneId) {
        let Some(zone) = &mut self.zone else {
            return;
        };
        let (got, mut there) = zone.cuts.redraw(zone.own, owner);
        zone.shut.retain(|&knot| zone.cuts.owner(knot) == zone.own);
        zone.shut.extend(got);
        zone.unsettled.append(&mut there);
        zone.neighbors = zone.cuts.around(zone.own);
        zone.must_give = true;
        // Only the zone that has a junction now grants its turns.
        for rider in &mut self.riders {
            if let Some(clear) = zone.before_the_next(&self.lanes, rider) {
                self.junctions.take_back(&self.lanes, rider, clear);
            }
        }
        self.part();
    }

    fn unsettled(&self) -> Vec<ZoneId> {
        let zone = self.zone.as_ref();
        zone.map_or_else(Vec::new, |zone| zone.unsettled.iter().copied().collect())
    }

    fn settle(&mut self) {
        if let Some(zone) = &mut self.zone {
            zone.shut.clear();
            zone.unsettled.clear();
        }
        self.part();
    }

    fn take_in(&mut self, universe: &dyn Universe, saved: &Record) -> bool {
        let rider = Rider::resume(universe, &self.lanes, saved);
        let (Some(mut rider), Some(zone)) = (rider, &self.zone) else {
            return false;
        };
        if !fits(rider.ride.length) {
            return false;
        }
        self.junctions.take_in(&self.lanes, &rider);
        if let Some(clear) = zone.before_the_next(&self.lanes, &rider) {
            self.junctions.take_back(&self.lanes, &mut rider, clear);
        }
        self.goes_first(&rider);
        rider.came = true;
        self.states.push(rider.standing(&self.lanes));
        self.riders.push(rider);
        true
    }

    fn zones(&self) -> Vec<ZoneId> {
        let zone = self.zone.as_ref();
        zone.map_or_else(Vec::new, |zone| zone.neighbors.clone())
    }

    fn show(&self) -> Vec<(usize, OnLane)> {
        let own = self.zone.as_ref().map(|zone| zone.own);
        let riders = self.riders.iter().map(Rider::on_first).enumerate();
        riders
            .filter(|(_, at)| self.behind(at).is_some_and(|zone| Some(zone) != own))
            .collect()
    }

    fn behind(&self, at: &OnLane) -> Option<ZoneId> {
        let zone = self.zone.as_ref()?;
        let halves = zone.cuts.halves(LaneId(at.lane));
        let (along, _) = halves.cut?;
        (at.front > along).then(|| zone.cuts.owner(halves.first))
    }

    fn owner(&self, at: &OnLane) -> Option<ZoneId> {
        let cuts = &self.zone.as_ref()?.cuts;
        let halves = cuts.halves(LaneId(at.lane));
        let after = halves.cut.filter(|(along, _)| at.front > *along);
        Some(cuts.owner(after.map_or(halves.first, |(_, last)| last)))
    }

    fn see(&mut self, open: &BTreeSet<ZoneId>, rides: Vec<OnLane>) {
        self.open.clone_from(open);
        self.abroad = rides;
    }
}
