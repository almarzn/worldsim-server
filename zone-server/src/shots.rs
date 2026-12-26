//! Where a shot goes: the line that it takes, and where the bodies stood when its shooter looked.

use std::{cell::OnceCell, cmp::Ordering, collections::VecDeque};

use worldsim_core::{EntityId, TICKS_PER_SECOND, Tick, Vec3};

use crate::{
    Body,
    notice::{CELL, along},
};

/// A shot finds the bodies where its shooter saw them, up to this long before the last tick: 250 ms. Any longer, and people are hit well after they took cover. A player whose picture is later has to aim ahead.
const LOOKS_BACK: u64 = TICKS_PER_SECOND / 4;
/// Cells this much farther than a radius are read too, so that no rounding leaves a body out.
const SPARE: f32 = 0.1;

/// A straight line from one point, of some length.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ray {
    pub(crate) from: Vec3,
    /// Of length 1.
    pub(crate) way: Vec3,
    length: f32,
}

impl Ray {
    /// From `from` through `through`, and on up to `length` meters in all. `None` if that is no line: it has no length,
    /// no end or no way.
    pub(crate) fn new(from: Vec3, through: Vec3, length: f32) -> Option<Self> {
        let (x, y, z) = (through.x - from.x, through.y - from.y, through.z - from.z);
        let far = x.hypot(y).hypot(z);
        let line = far > 0.0 && far.is_finite() && length > 0.0 && length.is_finite();
        line.then(|| Self {
            from,
            way: Vec3::new(x / far, y / far, z / far),
            length,
        })
    }

    pub(crate) fn end(&self) -> Vec3 {
        Vec3::new(
            self.from.x + self.way.x * self.length,
            self.from.y + self.way.y * self.length,
            self.from.z + self.way.z * self.length,
        )
    }

    /// The same line, but no farther than `point`.
    #[must_use]
    pub(crate) fn up_to(self, point: Vec3) -> Self {
        let (x, y, z) = (
            point.x - self.from.x,
            point.y - self.from.y,
            point.z - self.from.z,
        );
        Self {
            length: self.length.min(x.hypot(y).hypot(z)),
            ..self
        }
    }

    /// How far along the line it first is in an upright cylinder that stands on `feet`, of the size of `body`. If it
    /// starts inside, 0 on the way to the middle and `None` on the way out: bodies can stand in each other, and nobody
    /// hits the one behind.
    pub(crate) fn enters(&self, feet: Vec3, body: Body) -> Option<f64> {
        let (radius, height) = (f64::from(body.radius()), f64::from(body.height()));
        let x = f64::from(self.from.x) - f64::from(feet.x);
        let y = f64::from(self.from.y) - f64::from(feet.y);
        let z = f64::from(self.from.z) - f64::from(feet.z);
        let (east, north, up) = (
            f64::from(self.way.x),
            f64::from(self.way.y),
            f64::from(self.way.z),
        );
        let toward = x * east + y * north;
        let outside = x * x + y * y - radius * radius;
        if outside < 0.0 && toward > 0.0 && (0.0..=height).contains(&z) {
            return None;
        }
        let (mut enter, mut leave) = (0.0, f64::from(self.length));
        // Between the two distances where it is as far from the axis as the radius.
        let square = east * east + north * north;
        if square > 0.0 {
            let room = toward * toward - square * outside;
            if room < 0.0 {
                return None;
            }
            enter = f64::max(enter, (-toward - room.sqrt()) / square);
            leave = f64::min(leave, (-toward + room.sqrt()) / square);
        } else if outside > 0.0 {
            return None;
        }
        // Between the feet and the head.
        if up == 0.0 {
            if !(0.0..=height).contains(&z) {
                return None;
            }
        } else {
            let (feet, head) = (-z / up, (height - z) / up);
            enter = f64::max(enter, feet.min(head));
            leave = f64::min(leave, feet.max(head));
        }
        (enter <= leave).then_some(enter)
    }
}

/// Row, then column.
type Cell = (i32, i32);

/// Where the bodies stood at the end of one tick.
pub(crate) struct Record {
    tick: Tick,
    bodies: Vec<(EntityId, Vec3)>,
    /// The same by cell, sorted the first time that a shot asks.
    cells: OnceCell<Vec<(Cell, EntityId, Vec3)>>,
}

impl Record {
    fn cells(&self) -> &[(Cell, EntityId, Vec3)] {
        self.cells.get_or_init(|| {
            let mut cells: Vec<_> = self
                .bodies
                .iter()
                .map(|&(id, feet)| ((along(feet.y), along(feet.x)), id, feet))
                .collect();
            cells.sort_unstable_by_key(|&(cell, id, _)| (cell, id));
            cells
        })
    }

    /// The bodies of the cells that are within `reach` of the line, seen from above, and some more.
    fn beside(&self, ray: &Ray, reach: f32) -> impl Iterator<Item = (EntityId, Vec3)> + '_ {
        let cells = self.cells();
        let (from, end) = (ray.from, ray.end());
        let (east, north) = (end.x - from.x, end.y - from.y);
        let rows = along(from.y.min(end.y) - reach)..=along(from.y.max(end.y) + reach);
        rows.flat_map(move |row| {
            #[expect(clippy::cast_precision_loss, reason = "a map is a few kilometers wide")]
            let south = row as f32 * CELL;
            // The shares of the line between which it is within reach of this row.
            let (mut enter, mut leave) = (0.0, 1.0);
            if north != 0.0 {
                let low = (south - reach - from.y) / north;
                let high = (south + CELL + reach - from.y) / north;
                enter = f32::max(enter, low.min(high));
                leave = f32::min(leave, low.max(high));
            }
            let (one, other) = (from.x + east * enter, from.x + east * leave);
            let first = (row, along(one.min(other) - reach));
            let last = (row, along(one.max(other) + reach));
            let start = cells.partition_point(|&(cell, ..)| cell < first);
            cells[start..]
                .iter()
                .take_while(move |&&(cell, ..)| enter <= leave && cell <= last)
                .map(|&(_, id, feet)| (id, feet))
        })
    }

    /// The first body on the line, other than `but`, and how far along it is.
    pub(crate) fn nearest(&self, ray: &Ray, body: Body, but: EntityId) -> Option<(f64, EntityId)> {
        self.beside(ray, body.radius() + SPARE)
            .filter(|&(id, _)| id != but)
            .filter_map(|(id, feet)| Some((ray.enters(feet, body)?, id)))
            .min_by(nearer)
    }
}

/// Of two bodies on a line. Both at the same place, the lower ID comes first.
pub(crate) fn nearer(a: &(f64, EntityId), b: &(f64, EntityId)) -> Ordering {
    a.0.total_cmp(&b.0).then(a.1.cmp(&b.1))
}

/// The last ticks, oldest first.
#[derive(Default)]
pub(crate) struct Past(VecDeque<Record>);

impl Past {
    pub(crate) fn record(&mut self, tick: Tick, bodies: impl Iterator<Item = (EntityId, Vec3)>) {
        self.forget(tick);
        self.add(tick, bodies);
    }

    /// Those too old to look at in the tick `now`.
    pub(crate) fn forget(&mut self, now: Tick) {
        // By tick and not by count: a server that runs late skips some.
        self.0
            .retain(|record| now.0.saturating_sub(record.tick.0) <= LOOKS_BACK);
    }

    /// Bodies come in several parts for one tick, and late ones after newer ones.
    pub(crate) fn add(&mut self, tick: Tick, bodies: impl Iterator<Item = (EntityId, Vec3)>) {
        let at = self.0.partition_point(|record| record.tick < tick);
        if let Some(record) = self.0.get_mut(at)
            && record.tick == tick
        {
            record.bodies.extend(bodies);
            record.cells = OnceCell::new();
            return;
        }
        let record = Record {
            tick,
            bodies: bodies.collect(),
            cells: OnceCell::new(),
        };
        self.0.insert(at, record);
    }

    /// The newest record that is not later than `seen`, or else the oldest one.
    pub(crate) fn at(&self, seen: Tick) -> Option<&Record> {
        let newest = self.0.iter().rev().find(|record| record.tick <= seen);
        newest.or_else(|| self.0.front())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::Random;

    fn body() -> Body {
        Body::new(0.4, 1.8, 4.0).expect("a body")
    }

    fn record(bodies: Vec<(EntityId, Vec3)>) -> Past {
        let mut past = Past::default();
        past.record(Tick(1), bodies.into_iter());
        past
    }

    fn enters(from: Vec3, through: Vec3, length: f32) -> Option<f64> {
        Ray::new(from, through, length)?.enters(Vec3::default(), body())
    }

    #[test]
    fn a_ray_enters_a_body_by_its_side_its_head_or_from_inside() {
        let near = |found: Option<f64>, expected: f64| {
            let found = found.expect("a hit");
            assert!((found - expected).abs() < 1e-5, "{found}, not {expected}");
        };
        let ahead = Vec3::new(0.0, 0.0, 1.0);
        near(enters(Vec3::new(-5.0, 0.0, 1.0), ahead, 60.0), 4.6);
        near(enters(Vec3::new(0.0, 0.0, 5.0), Vec3::default(), 60.0), 3.2);
        near(enters(ahead, Vec3::new(9.0, 0.0, 1.0), 60.0), 0.0);
        let beside = Vec3::new(0.3, 0.0, 1.0);
        near(enters(beside, Vec3::new(-9.0, 0.0, 1.0), 60.0), 0.0);
        assert_eq!(enters(beside, Vec3::new(9.0, 0.0, 1.0), 60.0), None);
        // Too short, too high, to the side, and away from it.
        assert_eq!(enters(Vec3::new(-5.0, 0.0, 1.0), ahead, 4.5), None);
        for (from, through) in [
            (Vec3::new(-5.0, 0.0, 1.9), Vec3::new(0.0, 0.0, 1.9)),
            (Vec3::new(-5.0, 0.5, 1.0), Vec3::new(0.0, 0.5, 1.0)),
            (Vec3::new(-5.0, 0.0, 1.0), Vec3::new(-6.0, 0.0, 1.0)),
        ] {
            assert_eq!(enters(from, through, 60.0), None, "{from:?} {through:?}");
        }
    }

    #[test]
    fn a_ray_without_length_end_or_way_hits_nothing() {
        let inside = Vec3::new(0.0, 0.0, 1.0);
        let ahead = Vec3::new(1.0, 0.0, 1.0);
        assert_eq!(enters(inside, inside, 60.0), None);
        for bad in [f32::INFINITY, f32::NAN] {
            assert_eq!(enters(inside, Vec3::new(bad, 0.0, 1.0), 60.0), None);
            assert_eq!(enters(inside, ahead, bad), None);
        }
        assert_eq!(enters(inside, ahead, 0.0), None);
    }

    /// Crowds and lines, often right on the edges of the cells.
    #[test]
    fn the_cells_give_what_a_look_at_every_body_gives() {
        let mut random = Random::new(1, 0);
        let mut point = |wide: f32, high: f32| {
            let mut along = |limit: f32| {
                let value = random.between(-limit, limit);
                if random.next() % 4 == 0 {
                    (value / 8.0).round() * 8.0
                } else {
                    value
                }
            };
            Vec3::new(along(wide), along(wide), along(high))
        };
        let (mut hits, mut misses) = (0, 0);
        for _ in 0..200 {
            let bodies: Vec<(EntityId, Vec3)> = (0..150)
                .map(|id| (EntityId(id), point(40.0, 0.5)))
                .collect();
            let past = record(bodies.clone());
            let record = past.at(Tick(1)).expect("one record");
            for number in 0..100 {
                let (from, at) = (point(40.0, 1.0), point(40.0, 1.0));
                // Some go just beside one body, where the next cell begins.
                let feet = bodies[number].1;
                let through = if number % 2 == 0 {
                    at
                } else {
                    Vec3::new(feet.x + 0.39, feet.y, feet.z + 1.0)
                };
                let Some(ray) = Ray::new(from, through, 5.0 + at.x.abs() * 2.0) else {
                    continue;
                };
                let but = EntityId(7);
                let expected = bodies
                    .iter()
                    .filter(|&&(id, _)| id != but)
                    .filter_map(|&(id, feet)| Some((ray.enters(feet, body())?, id)))
                    .min_by(nearer);
                assert_eq!(record.nearest(&ray, body(), but), expected, "{ray:?}");
                hits += u32::from(expected.is_some());
                misses += u32::from(expected.is_none());
            }
        }
        assert!(hits > 5_000 && misses > 1_000, "{hits} {misses}");
    }

    #[test]
    fn a_record_of_the_tick_that_was_seen_or_the_oldest_answers() {
        let mut past = Past::default();
        assert!(past.at(Tick(5)).is_none());
        for tick in (10..40).step_by(2) {
            past.record(Tick(tick), std::iter::empty());
        }
        let tick = |seen| past.at(Tick(seen)).expect("a record").tick;
        assert_eq!(tick(100), Tick(38));
        assert_eq!(tick(37), Tick(36));
        assert_eq!(tick(3), Tick(34));
    }
}
