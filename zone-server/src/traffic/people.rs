//! Whoever is on foot, and whether they are in the way of a ride.

use worldsim_core::Vec3;
use worldsim_navigation::Lanes;

use super::rider::Rider;

/// The side of a cell, in meters.
const CELL: f32 = 8.0;
/// Free room on each side of a ride, in meters.
const BESIDE: f32 = 0.5;
/// What is this little past the front of a ride is still ahead of it, in meters: two that touch overlap a little.
const PAST: f32 = 0.3;
/// Someone this far above or below is on another level, in meters.
const LEVEL: f32 = 2.0;

/// Row, then column.
type Cell = (i32, i32);

fn along(value: f32) -> i32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a map is a few kilometers wide"
    )]
    let cell = (value / CELL).floor() as i32;
    cell
}

/// In the order of their cells.
pub(super) struct People(Vec<(Cell, Vec3)>);

impl People {
    pub(super) fn new(standing: impl Iterator<Item = Vec3>) -> Self {
        let mut people: Vec<(Cell, Vec3)> = standing
            .map(|at| ((along(at.y), along(at.x)), at))
            .collect();
        people.sort_by_key(|&(cell, _)| cell);
        Self(people)
    }

    fn within(&self, low: (f32, f32), high: (f32, f32)) -> impl Iterator<Item = Vec3> + '_ {
        let columns = (along(low.0), along(high.0));
        (along(low.1)..=along(high.1)).flat_map(move |row| {
            let first = self.0.partition_point(|(cell, _)| *cell < (row, columns.0));
            self.0[first..]
                .iter()
                .take_while(move |(cell, _)| *cell <= (row, columns.1))
                .map(|&(_, at)| at)
        })
    }

    /// How far along its route the first one in the way is from the front of a ride, up to `far` meters.
    pub(super) fn ahead(&self, lanes: &Lanes, rider: &Rider, far: f32) -> Option<f32> {
        if self.0.is_empty() {
            return None;
        }
        let half = rider.ride.width / 2.0 + BESIDE;
        let (first, mut start) = rider.head(lanes);
        let mut nearest: Option<f32> = None;
        for &id in rider.route.iter().skip(first) {
            for ends in lanes.lane(id).shape().line.windows(2) {
                let (from, to) = (ends[0], ends[1]);
                let (east, north) = (to.x - from.x, to.y - from.y);
                let length = east.hypot(north);
                let end = start + length;
                // The part of this segment from the front to `far` past it.
                let low = (rider.front - PAST - start).max(0.0);
                let high = (rider.front + far - start).min(length);
                if low < high {
                    let at = |share: f32| (from.x + east * share, from.y + north * share);
                    let (a, b) = (at(low / length), at(high / length));
                    let box_low = (a.0.min(b.0) - half, a.1.min(b.1) - half);
                    let box_high = (a.0.max(b.0) + half, a.1.max(b.1) + half);
                    for person in self.within(box_low, box_high) {
                        let (x, y) = (person.x - from.x, person.y - from.y);
                        let on = (x * east + y * north) / length;
                        let beside = (x * north - y * east).abs() / length;
                        let up = person.z - (from.z + (to.z - from.z) * on / length);
                        if (low..=high).contains(&on) && beside <= half && up.abs() < LEVEL {
                            let away = start + on - rider.front;
                            nearest = Some(nearest.map_or(away, |best| best.min(away)));
                        }
                    }
                }
                start = end;
                if nearest.is_some() || start > rider.front + far {
                    return nearest;
                }
            }
        }
        nearest
    }
}
