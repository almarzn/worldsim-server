//! Each ride follows whoever is ahead, gives way at junctions and brakes for people.
//!
//! Why the junctions cannot lock up: a ride enters a turn only with a grant for its whole way to a stretch with room for
//! it, with nobody waiting on the way, so whoever holds a turn can always drive on, and whoever waits holds none.
//! Waiting can therefore only go in a circle when a whole ring of lanes is full, and one that has found no room for
//! 10 s picks another way, which takes most rings apart.

use worldsim_core::{Obstacle, Ride, RideState, Traffic, Universe, Vec3};
use worldsim_navigation::Lanes;

use super::{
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
}

impl Following {
    /// Places up to `count` rides of `universe` on `lanes`, near `start` first.
    pub fn new(universe: &dyn Universe, lanes: Lanes, count: usize, start: Vec3) -> Self {
        let riders = place::riders(universe, &lanes, count, start, |_| true);
        let states = riders.iter().map(|rider| rider.standing(&lanes)).collect();
        Self {
            forks: Forks::new(&lanes),
            junctions: Junctions::new(lanes.len()),
            lanes,
            riders,
            states,
        }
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
        let road = Road::new(&self.lanes, &self.riders);
        self.junctions.grant(&self.lanes, &road, &mut self.riders);
        let points = |gives_way| {
            let of_that_sort = move |obstacle: &&Obstacle| obstacle.gives_way == gives_way;
            People::new(in_the_way.iter().filter(of_that_sort).map(|one| one.at))
        };
        let (people, blocks) = (points(true), points(false));
        // All decide from where everyone was, then all move.
        let moves: Vec<driving::Decision> = (0..self.riders.len())
            .map(|number| {
                driving::decide(
                    &self.lanes,
                    &self.forks,
                    &road,
                    &people,
                    &blocks,
                    &self.riders,
                    number,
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
}
