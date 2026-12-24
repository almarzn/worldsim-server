//! Which entities are near a point, without looking at all of them.
//!
//! A k-d tree laid out in one vector, built once per round. It splits where the entities are, so it stays fast when
//! they all stand in one place.

use std::cmp::Ordering;

/// Below this many points, a part of the tree is read through.
const LEAF: usize = 16;

#[derive(Clone, Copy)]
pub(crate) struct Point {
    pub(crate) at: [f32; 2],
    /// Breaks ties, so that the same entities give the same answer (rule 23).
    pub(crate) id: u64,
    /// Where the caller keeps the rest.
    pub(crate) slot: u32,
}

#[derive(Clone, Copy)]
pub(crate) struct Found {
    distance_squared: f32,
    id: u64,
    pub(crate) slot: u32,
}

fn closer(a: &Found, b: &Found) -> Ordering {
    a.distance_squared
        .total_cmp(&b.distance_squared)
        .then(a.id.cmp(&b.id))
}

#[derive(Default)]
pub(crate) struct Nearby(Vec<Point>);

impl Nearby {
    pub(crate) fn build(mut points: Vec<Point>) -> Self {
        split(&mut points, 0);
        Self(points)
    }

    /// Fills `found` with the `most` points nearest to `at` within `radius`, nearest first.
    pub(crate) fn nearest(&self, at: [f32; 2], radius: f32, most: usize, found: &mut Vec<Found>) {
        found.clear();
        if most == 0 {
            return;
        }
        let mut search = Search {
            at,
            most,
            bound: radius * radius,
            found,
        };
        search.visit(&self.0, 0);
        found.sort_unstable_by(closer);
        found.truncate(most);
    }
}

fn split(points: &mut [Point], axis: usize) {
    if points.len() <= LEAF {
        return;
    }
    let middle = points.len() / 2;
    points.select_nth_unstable_by(middle, |a, b| {
        a.at[axis].total_cmp(&b.at[axis]).then(a.id.cmp(&b.id))
    });
    let (before, after) = points.split_at_mut(middle);
    split(before, 1 - axis);
    split(&mut after[1..], 1 - axis);
}

struct Search<'a> {
    at: [f32; 2],
    most: usize,
    /// No point farther than the square root of this can be in the answer.
    bound: f32,
    found: &'a mut Vec<Found>,
}

impl Search<'_> {
    fn visit(&mut self, points: &[Point], axis: usize) {
        if points.len() <= LEAF {
            for point in points {
                self.look(point);
            }
            return;
        }
        let middle = points.len() / 2;
        let (before, after) = (&points[..middle], &points[middle + 1..]);
        let gap = self.at[axis] - points[middle].at[axis];
        let (near, far) = if gap < 0.0 {
            (before, after)
        } else {
            (after, before)
        };
        self.look(&points[middle]);
        self.visit(near, 1 - axis);
        if gap * gap <= self.bound {
            self.visit(far, 1 - axis);
        }
    }

    fn look(&mut self, point: &Point) {
        let (east, north) = (point.at[0] - self.at[0], point.at[1] - self.at[1]);
        let distance_squared = east * east + north * north;
        if distance_squared > self.bound {
            return;
        }
        self.found.push(Found {
            distance_squared,
            id: point.id,
            slot: point.slot,
        });
        // Cut back now and then rather than at each point.
        if self.found.len() >= self.most * 2 {
            self.found.select_nth_unstable_by(self.most - 1, closer);
            self.found.truncate(self.most);
            self.bound = self.found[self.most - 1].distance_squared;
        }
    }
}

#[cfg(test)]
#[expect(clippy::cast_precision_loss, reason = "small numbers")]
mod tests {
    use super::*;

    /// Against reading through every point, on a crowd in one corner and strays far from it.
    #[test]
    fn finds_what_reading_every_point_finds() {
        let mut state = 1_u64;
        let mut random = move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (state >> 40) as u32
        };
        let points: Vec<Point> = (0..3000_u32)
            .map(|slot| {
                let side = if slot % 3 == 0 { 2000 } else { 50 };
                let at = [(random() % side) as f32, (random() % side) as f32];
                Point {
                    at,
                    id: u64::from(slot),
                    slot,
                }
            })
            .collect();
        let tree = Nearby::build(points.clone());
        let mut found = Vec::new();
        for (center, most) in [([25.0, 25.0], 1), ([0.0, 0.0], 150), ([900.0, 900.0], 40)] {
            tree.nearest(center, 300.0, most, &mut found);
            let mut expected: Vec<Found> = points
                .iter()
                .map(|point| {
                    let (east, north) = (point.at[0] - center[0], point.at[1] - center[1]);
                    Found {
                        distance_squared: east * east + north * north,
                        id: point.id,
                        slot: point.slot,
                    }
                })
                .filter(|one| one.distance_squared <= 300.0 * 300.0)
                .collect();
            expected.sort_unstable_by(closer);
            expected.truncate(most);
            let ids = |list: &[Found]| list.iter().map(|one| one.id).collect::<Vec<_>>();
            assert_eq!(ids(&found), ids(&expected), "{center:?} {most}");
        }
    }
}
