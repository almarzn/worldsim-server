//! Which zone drives the traffic where: the cut of `proofs/lane`, for a map that changes (`proofs/lane-switch`).
//!
//! A junction works only if one server sees everyone who asks for it, so each one is whole in one zone, with half of each
//! lane that leads to another. A lane is always cut at the same place, whatever the map: when it changes, a junction
//! changes hands, and no cut moves. Every zone works out the same, from the same lanes and the same map.

use std::collections::{BTreeMap, BTreeSet};

use worldsim_core::{Vec3, ZoneId};
use worldsim_navigation::{Lane, LaneId, Lanes};

/// The room on each side of a cut, in meters: for the longest ride, and for the one that comes behind it. A lane without
/// that much on both sides goes with the junctions at its ends, which are then in one zone.
pub(super) const ROOM: f32 = 15.0;

/// A lane, or the two parts of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Whole(ZoneId),
    /// The first zone up to here, in meters from the start, then the second one.
    Cut(ZoneId, f32, ZoneId),
}

/// Lanes that one zone always has together: a junction, or several that are close, and their halves of the lanes around.
pub(super) type Knot = usize;

/// The two knots of a lane, and how far along the cut between them is. `None` if there is only one.
#[derive(Clone, Copy, Debug)]
pub(super) struct Halves {
    pub(super) first: Knot,
    pub(super) cut: Option<(f32, Knot)>,
}

#[derive(Debug)]
pub struct Cuts {
    lanes: Vec<Halves>,
    /// The middle of the ends of its lanes, for each knot.
    middles: Vec<Vec3>,
    owners: Vec<ZoneId>,
}

impl Cuts {
    /// `owner` says whose ground a point is.
    pub fn new(lanes: &Lanes, owner: impl Fn(Vec3) -> ZoneId) -> Self {
        let mut ends = Ends::new(lanes);
        let mut knots: BTreeMap<usize, Knot> = BTreeMap::new();
        let mut points: Vec<Vec<Vec3>> = Vec::new();
        let mut knot_of = |end: usize, point: Vec3| {
            let knot = *knots.entry(ends.first(end)).or_insert(points.len());
            if knot == points.len() {
                points.push(Vec::new());
            }
            points[knot].push(point);
            knot
        };
        let halves = |(number, lane): (usize, &Lane)| {
            let first = knot_of(2 * number, lane.at(0.0));
            let last = knot_of(2 * number + 1, lane.at(lane.length()));
            let along = (lane.length() / 2.0).max(2.0 * ROOM);
            Halves {
                first,
                cut: (first != last).then_some((along, last)),
            }
        };
        let lanes = lanes.iter().enumerate().map(halves).collect();
        let middles: Vec<Vec3> = points.iter().map(|points| middle(points)).collect();
        Self {
            lanes,
            owners: middles.iter().map(|&at| owner(at)).collect(),
            middles,
        }
    }

    /// Another map counts. Gives the knots that `zone` got, and the other zones that have or had them, or knots next to
    /// them.
    pub(super) fn redraw(
        &mut self,
        zone: ZoneId,
        owner: impl Fn(Vec3) -> ZoneId,
    ) -> (Vec<Knot>, BTreeSet<ZoneId>) {
        let now: Vec<ZoneId> = self.middles.iter().map(|&at| owner(at)).collect();
        let got: Vec<Knot> = (0..now.len())
            .filter(|&knot| now[knot] == zone && self.owners[knot] != zone)
            .collect();
        let mut there = self.beside(&got);
        self.owners = now;
        there.append(&mut self.beside(&got));
        there.remove(&zone);
        (got, there)
    }

    pub(super) fn owner(&self, knot: Knot) -> ZoneId {
        self.owners[knot]
    }

    /// `lane` must come from the lanes that these cuts were made for.
    pub(super) fn halves(&self, lane: LaneId) -> Halves {
        self.lanes[lane.0 as usize]
    }

    /// The same.
    #[must_use]
    pub fn part(&self, lane: LaneId) -> Part {
        let halves = self.halves(lane);
        let from = self.owner(halves.first);
        match halves.cut {
            Some((along, last)) if self.owner(last) != from => {
                Part::Cut(from, along, self.owner(last))
            }
            Some(_) | None => Part::Whole(from),
        }
    }

    /// The zones that have `knots`, which are in order, and those next to them.
    fn beside(&self, knots: &[Knot]) -> BTreeSet<ZoneId> {
        let mut beside: BTreeSet<ZoneId> = knots.iter().map(|&knot| self.owner(knot)).collect();
        for halves in &self.lanes {
            let Some((_, last)) = halves.cut else {
                continue;
            };
            for (one, other) in [(halves.first, last), (last, halves.first)] {
                if knots.binary_search(&one).is_ok() {
                    beside.insert(self.owner(other));
                }
            }
        }
        beside
    }

    /// The zones that share lanes with `zone`, in ascending order.
    pub(super) fn around(&self, zone: ZoneId) -> Vec<ZoneId> {
        let other = |halves: &Halves| {
            let (first, last) = (self.owner(halves.first), self.owner(halves.cut?.1));
            match (first == zone, last == zone) {
                (true, false) => Some(last),
                (false, true) => Some(first),
                (true, true) | (false, false) => None,
            }
        };
        let around: BTreeSet<ZoneId> = self.lanes.iter().filter_map(other).collect();
        around.into_iter().collect()
    }
}

fn middle(points: &[Vec3]) -> Vec3 {
    #[expect(clippy::cast_precision_loss, reason = "a few lanes")]
    let share = 1.0 / points.len().max(1) as f32;
    let mut middle = Vec3::default();
    for point in points {
        middle.x += point.x * share;
        middle.y += point.y * share;
        middle.z += point.z * share;
    }
    middle
}

/// The ends of the lanes, tied together where one zone must have them all. Lane `n` starts at `2n` and ends at `2n + 1`.
struct Ends(Vec<usize>);

impl Ends {
    fn new(lanes: &Lanes) -> Self {
        let mut ends = Self((0..2 * lanes.len()).collect());
        let mut junctions = BTreeMap::new();
        for (number, lane) in lanes.iter().enumerate() {
            let (start, end) = (2 * number, 2 * number + 1);
            if lane.is_turn() || lane.length() < 3.0 * ROOM {
                ends.tie(start, end);
            }
            if let Some(junction) = lane.shape().junction {
                ends.tie(start, *junctions.entry(junction).or_insert(start));
            }
            for next in &lane.shape().next {
                ends.tie(end, 2 * next.0 as usize);
            }
        }
        ends
    }

    /// The lowest end that is tied to this one.
    fn first(&mut self, end: usize) -> usize {
        let mut first = end;
        while self.0[first] != first {
            self.0[first] = self.0[self.0[first]];
            first = self.0[first];
        }
        first
    }

    fn tie(&mut self, one: usize, other: usize) {
        let (one, other) = (self.first(one), self.first(other));
        self.0[one.max(other)] = one.min(other);
    }
}
