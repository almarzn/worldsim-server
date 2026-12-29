//! Which zone drives the traffic where: the cut of `proofs/lane`.
//!
//! A junction works only if one server sees everyone who asks for it, so each one is whole in one zone. A lane that
//! leads from a junction of one zone to one of another is cut somewhere in between. Every zone works out the same cuts,
//! from the same lanes and the same layout.

use std::collections::BTreeMap;

use worldsim_core::{Vec3, ZoneId};
use worldsim_navigation::{Lane, LaneId, Lanes};

/// The room on each side of a cut, in meters: for the longest ride, and for the one that comes behind it. A lane without
/// that much on both sides goes with the junctions at its ends, which are then in one zone.
const ROOM: f32 = 30.0;
/// How finely the line between two zones is looked for along a lane, in meters.
const STEP: f32 = 1.0;

/// A lane, or the two parts of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Whole(ZoneId),
    /// The first zone up to here, in meters from the start, then the second one.
    Cut(ZoneId, f32, ZoneId),
}

#[derive(Debug)]
pub struct Cuts(Vec<Part>);

impl Cuts {
    /// `owner` says whose ground a point is.
    pub fn new(lanes: &Lanes, owner: impl Fn(Vec3) -> ZoneId) -> Self {
        let mut knots = Knots::new(lanes);
        let zones: Vec<ZoneId> = (0..2 * lanes.len())
            .map(|end| {
                // The first end of the knot speaks for all of it.
                let first = knots.first(end);
                let lane = lanes.lane(id(first / 2));
                let along = if first.is_multiple_of(2) {
                    0.0
                } else {
                    lane.length()
                };
                owner(lane.at(along))
            })
            .collect();
        let part = |(ends, lane): (&[ZoneId], &Lane)| {
            let (from, to) = (ends[0], ends[1]);
            if from == to {
                return Part::Whole(from);
            }
            let mut along = ROOM;
            while along + STEP <= lane.length() - ROOM && owner(lane.at(along)) != to {
                along += STEP;
            }
            Part::Cut(from, along, to)
        };
        Self(zones.chunks(2).zip(lanes.iter()).map(part).collect())
    }

    /// `lane` must come from the lanes that these cuts were made for.
    #[must_use]
    pub fn part(&self, lane: LaneId) -> Part {
        self.0[lane.0 as usize]
    }
}

/// The ends of the lanes, tied together where one zone must have them all. Lane `n` starts at `2n` and ends at `2n + 1`.
struct Knots(Vec<usize>);

impl Knots {
    fn new(lanes: &Lanes) -> Self {
        let mut knots = Self((0..2 * lanes.len()).collect());
        let mut junctions = BTreeMap::new();
        for (number, lane) in lanes.iter().enumerate() {
            let (start, end) = (2 * number, 2 * number + 1);
            if lane.is_turn() || lane.length() < 2.0 * ROOM {
                knots.tie(start, end);
            }
            if let Some(junction) = lane.shape().junction {
                knots.tie(start, *junctions.entry(junction).or_insert(start));
            }
            for next in &lane.shape().next {
                knots.tie(end, 2 * next.0 as usize);
            }
        }
        knots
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

#[expect(clippy::cast_possible_truncation, reason = "the ID of a lane is a u32")]
fn id(number: usize) -> LaneId {
    LaneId(number as u32)
}
