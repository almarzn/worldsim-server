//! Which entities are near a point, without looking at all of them.
//!
//! A k-d tree laid out in one vector, built once per round. It splits where the entities are, so it stays fast when
//! they all stand in one place.

/// Below this many points, a part of the tree is read through.
const LEAF: usize = 32;

#[derive(Clone, Copy)]
pub(crate) struct Point {
    pub(crate) at: [f32; 2],
    /// Where the caller keeps the rest. Of two points as far from the player, the lower slot comes first, so that the
    /// same entities give the same answer (rule 23).
    pub(crate) slot: u32,
}

/// The square of a distance, then a slot, in one number: it sorts much faster than the two apart. The bits of numbers
/// above zero are in the order of the numbers.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Found(u64);

impl Found {
    fn new(distance_squared: f32, slot: u32) -> Self {
        Self(u64::from(distance_squared.to_bits()) << 32 | u64::from(slot))
    }

    pub(crate) fn distance_squared(self) -> f32 {
        f32::from_bits((self.0 >> 32) as u32)
    }

    #[expect(clippy::cast_possible_truncation, reason = "the lower half")]
    pub(crate) fn slot(self) -> usize {
        self.0 as u32 as usize
    }
}

#[derive(Default)]
pub(crate) struct Nearby(Vec<Point>);

impl Nearby {
    pub(crate) fn build(mut points: Vec<Point>) -> Self {
        split(&mut points, 0);
        Self(points)
    }

    /// The `most` points nearest to `at` within `radius`, in any order. `space` is for the work, and can be used again.
    pub(crate) fn nearest<'a>(
        &self,
        at: [f32; 2],
        radius: f32,
        most: usize,
        space: &'a mut Vec<Found>,
    ) -> &'a [Found] {
        // Room for one more part of the tree after the last cut.
        let room = most * 2 + LEAF;
        if space.len() < room {
            space.resize(room, Found(0));
        }
        let mut search = Search {
            at,
            most: most.max(1),
            bound: radius * radius,
            found: space,
            count: 0,
        };
        search.visit(&self.0, 0);
        let count = search.count;
        let found = &mut space[..count];
        if most < count {
            found.select_nth_unstable(most);
        }
        &found[..count.min(most)]
    }
}

fn split(points: &mut [Point], axis: usize) {
    if points.len() <= LEAF {
        return;
    }
    let middle = points.len() / 2;
    points.select_nth_unstable_by(middle, |a, b| {
        a.at[axis].total_cmp(&b.at[axis]).then(a.slot.cmp(&b.slot))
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
    found: &'a mut [Found],
    /// How many of `found` are in use.
    count: usize,
}

impl Search<'_> {
    fn visit(&mut self, points: &[Point], axis: usize) {
        if points.len() <= LEAF {
            self.look(points);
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
        self.look(&points[middle..=middle]);
        self.visit(near, 1 - axis);
        if gap * gap <= self.bound {
            self.visit(far, 1 - axis);
        }
    }

    /// Reads a part of the tree, at most [`LEAF`] points.
    fn look(&mut self, points: &[Point]) {
        for point in points {
            let (east, north) = (point.at[0] - self.at[0], point.at[1] - self.at[1]);
            let distance_squared = east * east + north * north;
            // Written in any case, and counted only if it is near: with no branch to guess, this is twice as fast.
            self.found[self.count] = Found::new(distance_squared, point.slot);
            self.count += usize::from(distance_squared <= self.bound);
        }
        // Cut back now and then rather than at each point.
        if self.count >= self.most * 2 {
            let (_, last, _) = self.found[..self.count].select_nth_unstable(self.most - 1);
            self.bound = last.distance_squared();
            self.count = self.most;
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
                Point { at, slot }
            })
            .collect();
        let tree = Nearby::build(points.clone());
        let mut space = Vec::new();
        for (center, most) in [
            ([25.0, 25.0], 1),
            ([25.0, 25.0], 0),
            ([0.0, 0.0], 150),
            ([900.0, 900.0], 40),
        ] {
            let found = tree.nearest(center, 300.0, most, &mut space);
            let mut expected: Vec<(f32, u32)> = points
                .iter()
                .map(|point| {
                    let (east, north) = (point.at[0] - center[0], point.at[1] - center[1]);
                    (east * east + north * north, point.slot)
                })
                .filter(|one| one.0 <= 300.0 * 300.0)
                .collect();
            expected.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            expected.truncate(most);
            let mut found: Vec<usize> = found.iter().map(|one| one.slot()).collect();
            let mut expected: Vec<usize> = expected.iter().map(|one| one.1 as usize).collect();
            found.sort_unstable();
            expected.sort_unstable();
            assert_eq!(found, expected, "{center:?} {most}");
        }
    }
}
