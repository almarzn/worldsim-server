//! How fast a ride goes: the Intelligent Driver Model behind whatever is ahead.

use worldsim_navigation::Lanes;

use super::{
    STANDSTILL, TICK,
    people::People,
    rider::Rider,
    road::{Forks, Occupant, Road},
    seconds,
};

/// In seconds.
const HEADWAY: f32 = 1.2;
/// The most speed lost in a second, in meters per second.
pub(super) const HARDEST: f32 = 8.0;
/// Whoever stands in the way for longer is passed slowly. That does no harm.
const PATIENCE: u32 = seconds(8);
/// The speed for that, in meters per second.
const CREEP: f32 = 1.0;
/// Below this a ride stands, in meters per second.
const STILL: f32 = 0.5;
/// How much before the end of the braking distance a turn is asked for, in meters.
const MARGIN: f32 = 20.0;
/// However close something gets, the gap counts as at least this, in meters.
const TOUCHING: f32 = 0.1;

pub(super) struct Decision {
    pub(super) speed: f32,
    /// The front must not get past this, whatever the speed says.
    pub(super) no_farther: f32,
    pub(super) held_up: u32,
}

/// The gap that the model wants behind something that goes at `ahead`.
fn wanted(rider: &Rider, ahead: f32) -> f32 {
    let speed = rider.speed;
    let closing = speed * (speed - ahead) / (2.0 * (rider.ride.gains * rider.ride.brakes).sqrt());
    STANDSTILL + (speed * HEADWAY + closing).max(0.0)
}

/// How far ahead a ride looks, in meters.
pub(super) fn horizon(rider: &Rider) -> f32 {
    2.0 * wanted(rider, 0.0) + 50.0
}

/// How close to a turn a ride asks for it, in meters.
pub(super) fn asks_from(rider: &Rider) -> f32 {
    rider.speed * rider.speed / (2.0 * rider.ride.brakes) + rider.speed * HEADWAY + MARGIN
}

/// Where the rear of the nearest ride ahead is, on the route of `number`, and how fast it goes.
fn leader(
    lanes: &Lanes,
    forks: &Forks,
    road: &Road,
    rider: &Rider,
    number: usize,
) -> Option<(f32, f32)> {
    let (head, mut start) = rider.head(lanes);
    let far = rider.front + horizon(rider);
    let mut nearest: Option<(f32, f32)> = None;
    let mut consider = |rear: f32, one: &Occupant| {
        if nearest.is_none_or(|(best, _)| rear < best) {
            nearest = Some((rear, one.speed));
        }
    };
    for (index, &lane) in rider.route.iter().enumerate().skip(head) {
        if start > far {
            break;
        }
        let past = if index == head {
            rider.front - start
        } else {
            f32::NEG_INFINITY
        };
        if let Some(one) = road.next(lane, past, number) {
            consider(start + one.rear, one);
        }
        // One that took another way has not left this one yet.
        for &(other, until) in forks.beside(lane) {
            let on = road.on(other);
            if let Some(one) = on
                .iter()
                .find(|one| one.rider != number && start + one.front > rider.front)
                && one.rear < until
            {
                consider(start + one.rear, one);
            }
        }
        start += lanes.lane(lane).length();
    }
    nearest
}

/// The most it may go at after this tick, for the lane it is on and for slower ones ahead.
fn limit(lanes: &Lanes, rider: &Rider) -> f32 {
    let (head, mut start) = rider.head(lanes);
    let mut limit = rider.ride.top_speed;
    for (index, &id) in rider.route.iter().enumerate().skip(head) {
        let lane = lanes.lane(id);
        let speed = lane.shape().speed;
        let away = if index == head {
            0.0
        } else {
            (start - rider.front - rider.speed * TICK).max(0.0)
        };
        limit = limit.min((speed * speed + 2.0 * rider.ride.brakes * away).sqrt());
        start += lane.length();
    }
    limit
}

/// `closed` is how far it may go before a zone that takes nobody now, from the start of its route.
#[expect(clippy::too_many_arguments, reason = "all that a driver looks at")]
pub(super) fn decide(
    lanes: &Lanes,
    forks: &Forks,
    road: &Road,
    people: &People,
    blocks: &People,
    rider: &Rider,
    number: usize,
    closed: Option<f32>,
) -> Decision {
    if rider.held {
        return Decision {
            speed: 0.0,
            no_farther: rider.front,
            held_up: 0,
        };
    }
    let near = horizon(rider).min(2.0 * wanted(rider, 0.0) + 5.0);
    let person = people.ahead(lanes, rider, near);
    let block = blocks.ahead(lanes, rider, near);
    let held_up = match person {
        None => 0,
        Some(_) if rider.speed < STILL || rider.held_up > PATIENCE => rider.held_up + 1,
        Some(_) => rider.held_up,
    };
    let creeps = held_up > PATIENCE;

    // Each obstacle: how far its near side is from the front, and how fast it goes.
    let mut obstacles: [Option<(f32, f32)>; 5] = [None; 5];
    let mut no_farther = f32::INFINITY;
    if let Some((rear, speed)) = leader(lanes, forks, road, rider, number) {
        obstacles[0] = Some((rear - rider.front, speed));
        no_farther = rear - TOUCHING;
    }
    if rider.clear < rider.route.len() {
        // The model stops a standstill gap before what is ahead, and here it must stop at the line.
        let line = rider.start_of(lanes, rider.clear);
        obstacles[1] = Some((line - rider.front + STANDSTILL, 0.0));
    }
    if !creeps {
        obstacles[2] = person.map(|away| (away, 0.0));
    }
    // What cannot step aside is never passed, however long the wait, and however hard the brakes have to be.
    if let Some(away) = block {
        obstacles[3] = Some((away, 0.0));
        no_farther = no_farther.min(rider.front + away - TOUCHING);
    }

    if let Some(line) = closed {
        obstacles[4] = Some((line - rider.front + STANDSTILL, 0.0));
        no_farther = no_farther.min(line);
    }

    let mut most = limit(lanes, rider);
    if creeps {
        most = most.min(CREEP);
    }
    let (speed, gains) = (rider.speed, rider.ride.gains);
    let share = speed / most.max(CREEP);
    let free = gains * (1.0 - share.powi(4));
    let change = obstacles
        .iter()
        .flatten()
        .map(|&(gap, ahead)| {
            let crowding = wanted(rider, ahead) / gap.max(TOUCHING);
            free - gains * crowding * crowding
        })
        .fold(free, f32::min)
        .min((most - speed) / TICK)
        .max(-HARDEST);
    Decision {
        speed: (speed + change * TICK).max(0.0),
        no_farther,
        held_up,
    }
}
