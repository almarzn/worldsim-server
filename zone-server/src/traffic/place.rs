//! Where the rides are at the start.

use worldsim_core::{Ride, Universe, Vec3};
use worldsim_navigation::{LaneId, Lanes};

use super::{STANDSTILL, rider::Rider};
use crate::random::Random;

/// Lanes whose middle is this close to the start of the world are filled first, in meters.
const NEAR: f32 = 600.0;
/// How often a place is picked for one ride, near and then farther, before it is left out.
const TRIES: usize = 16;
/// What the random numbers are for.
const RIDE: u64 = 4 << 32;
const PLACE: u64 = 5 << 32;
const ROUTE: u64 = 6 << 32;

/// Lanes to pick from, the longer ones more often.
#[derive(Default)]
struct Ground {
    lanes: Vec<LaneId>,
    /// The length of each and of all before it.
    up_to: Vec<f32>,
}

impl Ground {
    fn add(&mut self, id: LaneId, length: f32) {
        let before = self.up_to.last().copied().unwrap_or(0.0);
        self.lanes.push(id);
        self.up_to.push(before + length);
    }

    fn pick(&self, random: &mut Random) -> Option<LaneId> {
        let at = random.share() * self.up_to.last()?;
        let index = self.up_to.partition_point(|&far| far <= at);
        self.lanes.get(index).copied()
    }
}

/// Whether every number of a ride is a positive one, and it kills only faster than it harms.
pub(crate) fn makes_sense(ride: &Ride) -> bool {
    let numbers = [
        ride.length,
        ride.width,
        ride.height,
        ride.top_speed,
        ride.gains,
        ride.most_gains,
        ride.brakes,
        ride.driving.boards_from,
        ride.driving.boards_below,
        ride.driving.leaves_below,
        ride.driving.harms_from,
        ride.driving.kills_from,
    ];
    numbers
        .iter()
        .all(|&number| number > 0.0 && number.is_finite())
        && ride.driving.harms_from < ride.driving.kills_from
}

/// Up to `count` rides, standing on lanes that are not turns, never closer to each other than the standstill gap.
/// `claim` gets the lane of a free place, with where the rear and the front would be, and may refuse it.
pub(super) fn riders(
    universe: &dyn Universe,
    lanes: &Lanes,
    count: usize,
    start: Vec3,
    mut claim: impl FnMut(LaneId, f32, f32) -> bool,
) -> Vec<Rider> {
    let (mut near, mut far) = (Ground::default(), Ground::default());
    for (id, lane) in (0..).map(LaneId).zip(lanes.iter()) {
        if lane.is_turn() {
            continue;
        }
        let middle = lane.at(lane.length() / 2.0);
        let close = (middle.x - start.x).hypot(middle.y - start.y) <= NEAR;
        let ground = if close { &mut near } else { &mut far };
        ground.add(id, lane.length());
    }
    // For each lane, the rides on it by their rears, with their fronts.
    let mut taken: Vec<Vec<(f32, f32)>> = vec![Vec::new(); lanes.len()];
    let mut riders = Vec::new();
    for number in 0..count as u64 {
        let seed = Random::new(RIDE, number).next();
        let ride = universe.ride(seed);
        let Some(ride) = ride.filter(makes_sense) else {
            continue;
        };
        let mut random = Random::new(PLACE, number);
        let spot = [&near, &far].into_iter().find_map(|ground| {
            (0..TRIES).find_map(|_| spot(lanes, ground, &ride, &mut taken, &mut random, &mut claim))
        });
        if let Some((lane, front)) = spot {
            let route = Random::new(ROUTE, number);
            riders.push(Rider::new((seed, ride), lane, front, route));
        }
    }
    riders
}

/// A free place picked at random, and takes it. Half a gap stays free at each end of the lane.
fn spot(
    lanes: &Lanes,
    ground: &Ground,
    ride: &Ride,
    taken: &mut [Vec<(f32, f32)>],
    random: &mut Random,
    claim: &mut impl FnMut(LaneId, f32, f32) -> bool,
) -> Option<(LaneId, f32)> {
    let id = ground.pick(random)?;
    let slack = lanes.lane(id).length() - ride.length - STANDSTILL;
    if slack < 0.0 {
        return None;
    }
    let rear = STANDSTILL / 2.0 + random.share() * slack;
    let front = rear + ride.length;
    let on = &mut taken[id.0 as usize];
    let at = on.partition_point(|&(other, _)| other < rear);
    let clear_behind = at == 0 || on[at - 1].1 + STANDSTILL <= rear;
    let clear_ahead = on
        .get(at)
        .is_none_or(|&(other, _)| front + STANDSTILL <= other);
    (clear_behind && clear_ahead && claim(id, rear, front)).then(|| {
        on.insert(at, (rear, front));
        (id, front)
    })
}
