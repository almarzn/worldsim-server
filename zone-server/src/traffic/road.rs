//! Who is on which lane, and which lanes start side by side.

use worldsim_core::OnLane;
use worldsim_navigation::{Lane, LaneId, Lanes};

use super::rider::Rider;

/// Lanes that start at the same place are one road until their lines are this far apart, in meters.
const APART: f32 = 2.5;
/// How finely that is looked for, in meters.
const STEP: f32 = 0.5;

/// The number of a ride that another zone drives.
pub(super) const ABROAD: usize = usize::MAX;

/// The part of a ride that is on one lane, in meters from the start of that lane. Either end can be off the lane.
#[derive(Clone, Copy)]
pub(super) struct Occupant {
    pub(super) lane: LaneId,
    pub(super) front: f32,
    pub(super) rear: f32,
    /// Its number among the riders, or [`ABROAD`].
    pub(super) rider: usize,
    pub(super) speed: f32,
}

/// Every ride on every lane that it touches, at the start of a tick.
pub(super) struct Road(Vec<Occupant>);

impl Road {
    /// `abroad` are the rides that other zones drive.
    pub(super) fn new<'a>(
        lanes: &Lanes,
        riders: &[Rider],
        abroad: impl Iterator<Item = &'a OnLane>,
    ) -> Self {
        let mut all: Vec<Occupant> = abroad
            .map(|one| Occupant {
                lane: LaneId(one.lane),
                front: one.front,
                rear: one.rear,
                rider: ABROAD,
                speed: one.speed,
            })
            .collect();
        for (number, rider) in riders.iter().enumerate() {
            let mut start = 0.0;
            for &lane in &rider.route {
                all.push(Occupant {
                    lane,
                    front: rider.front - start,
                    rear: rider.front - rider.ride.length - start,
                    rider: number,
                    speed: rider.pace(),
                });
                start += lanes.lane(lane).length();
                if rider.front <= start {
                    break;
                }
            }
        }
        all.sort_by(|a, b| {
            a.lane
                .cmp(&b.lane)
                .then(a.front.total_cmp(&b.front))
                .then(a.rider.cmp(&b.rider))
        });
        Self(all)
    }

    /// Those on `lane`, the one farthest back first.
    pub(super) fn on(&self, lane: LaneId) -> &[Occupant] {
        let first = self.0.partition_point(|one| one.lane < lane);
        let count = self.0[first..].partition_point(|one| one.lane == lane);
        &self.0[first..first + count]
    }

    /// The first one on `lane` whose front is past `past`, other than `own`.
    pub(super) fn next(&self, lane: LaneId, past: f32, own: usize) -> Option<&Occupant> {
        let on = self.on(lane);
        let first = on.partition_point(|one| one.front <= past);
        on[first..].iter().find(|one| one.rider != own)
    }
}

/// For each lane, those that leave from the same place, and how far along each it is still in the way.
pub(super) struct Forks(Vec<Vec<(LaneId, f32)>>);

impl Forks {
    pub(super) fn new(lanes: &Lanes) -> Self {
        let mut forks: Vec<Vec<(LaneId, f32)>> = vec![Vec::new(); lanes.len()];
        for lane in lanes.iter() {
            let next = &lane.shape().next;
            for &own in next {
                for &other in next {
                    let known = forks[own.0 as usize].iter().any(|&(id, _)| id == other);
                    if own != other && !known {
                        let until = parts(lanes.lane(other), lanes.lane(own));
                        forks[own.0 as usize].push((other, until));
                    }
                }
            }
        }
        Self(forks)
    }

    pub(super) fn beside(&self, lane: LaneId) -> &[(LaneId, f32)] {
        &self.0[lane.0 as usize]
    }
}

/// How far along `one` it gets clear of `other`.
fn parts(one: &Lane, other: &Lane) -> f32 {
    let mut along = 0.0;
    while along < one.length() {
        let point = one.at(along);
        let near = other.shape().line.windows(2).any(|ends| {
            let (east, north) = (ends[1].x - ends[0].x, ends[1].y - ends[0].y);
            let square = east * east + north * north;
            let share = if square > 0.0 {
                (((point.x - ends[0].x) * east + (point.y - ends[0].y) * north) / square)
                    .clamp(0.0, 1.0)
            } else {
                0.0
            };
            let x = ends[0].x + east * share - point.x;
            let y = ends[0].y + north * share - point.y;
            x.hypot(y) < APART
        });
        if !near {
            break;
        }
        along += STEP;
    }
    along
}
