//! Lanes: lines that lead one way, for what cannot go wherever a walker does.
//!
//! A lane leads to others. Those that cross each other inside a junction are turns, and each knows which others it
//! crosses, so that whoever takes one can wait for them.

use std::collections::BTreeMap;

use worldsim_core::Vec3;

use crate::MAX_COORDINATE;

/// Two turns of a junction whose lines come this close cross each other, in meters.
pub(crate) const CLEAR: f32 = 2.5;
/// A lane starts this close to where the one before it ends, in meters.
pub(crate) const JOINED: f32 = 0.1;

/// The most turns of one junction, and points of one turn: each turn is compared with all the others.
const MOST_TURNS: usize = 512;
const MOST_POINTS: usize = 64;

/// The place of a lane in its [`Lanes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LaneId(pub u32);

/// What a lane is made from.
#[derive(Clone, Debug, PartialEq)]
pub struct LaneShape {
    pub line: Vec<Vec3>,
    /// The most that one may go at, in meters per second.
    pub speed: f32,
    /// Where one can go from its end.
    pub next: Vec<LaneId>,
    /// The junction that it goes through, if it is a turn.
    pub junction: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lane {
    shape: LaneShape,
    /// From the start to each point of the line, in meters.
    along: Vec<f32>,
    crosses: Vec<LaneId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadLane {
    /// Fewer than two points, one out of range, two that follow each other at the same place, or a turn with more than
    /// 64 points.
    Line { lane: usize },
    /// The speed is not a positive number.
    Speed { lane: usize },
    /// It leads nowhere, to a lane that does not exist, to one that starts elsewhere, or from a turn to a turn.
    Next { lane: usize },
    /// Several lanes lead to it, and not all of them are turns of one junction: nobody would give way there.
    Merge { lane: usize },
    /// Its junction has more than 512 turns.
    Crowded { lane: usize },
}

/// Every lane leads to another one, so nothing ever gets to an end.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lanes(Vec<Lane>);

impl Lane {
    pub fn shape(&self) -> &LaneShape {
        &self.shape
    }

    /// In meters.
    pub fn length(&self) -> f32 {
        self.along.last().copied().unwrap_or(0.0)
    }

    pub fn is_turn(&self) -> bool {
        self.shape.junction.is_some()
    }

    /// The turns of the same junction that nobody may be on at the same time. Not those that start from the same
    /// lane: whoever takes them comes one behind the other.
    pub fn crosses(&self) -> &[LaneId] {
        &self.crosses
    }

    /// The point `along` meters from the start, at most at one of the ends.
    pub fn at(&self, along: f32) -> Vec3 {
        let last = self.along.len() - 1;
        let end = self
            .along
            .partition_point(|&far| far < along)
            .clamp(1, last);
        let (from, to) = (self.shape.line[end - 1], self.shape.line[end]);
        let (start, stop) = (self.along[end - 1], self.along[end]);
        let share = ((along - start) / (stop - start)).clamp(0.0, 1.0);
        Vec3::new(
            from.x + (to.x - from.x) * share,
            from.y + (to.y - from.y) * share,
            from.z + (to.z - from.z) * share,
        )
    }
}

impl Lanes {
    pub fn new(shapes: Vec<LaneShape>) -> Result<Self, BadLane> {
        for (lane, shape) in shapes.iter().enumerate() {
            let in_range = |point: &Vec3| {
                [point.x, point.y, point.z]
                    .iter()
                    .all(|coordinate| coordinate.abs() <= MAX_COORDINATE)
            };
            let moves = shape
                .line
                .windows(2)
                .all(|ends| apart(ends[0], ends[1]) > 0.0);
            let winds = shape.junction.is_some() && shape.line.len() > MOST_POINTS;
            if shape.line.len() < 2 || winds || !moves || !shape.line.iter().all(in_range) {
                return Err(BadLane::Line { lane });
            }
            if !(shape.speed > 0.0 && shape.speed.is_finite()) {
                return Err(BadLane::Speed { lane });
            }
            let end = shape.line[shape.line.len() - 1];
            let leads = |id: &LaneId| {
                shapes.get(id.0 as usize).is_some_and(|next| {
                    let both_turn = shape.junction.is_some() && next.junction.is_some();
                    let joined = next
                        .line
                        .first()
                        .is_some_and(|&start| apart(end, start) <= JOINED);
                    joined && !both_turn
                })
            };
            if shape.next.is_empty() || !shape.next.iter().all(leads) {
                return Err(BadLane::Next { lane });
            }
        }
        check_merges(&shapes)?;
        let crosses = crossings(&shapes)?;
        let lanes = shapes
            .into_iter()
            .zip(crosses)
            .map(|(shape, crosses)| {
                let mut far = 0.0;
                let mut along = vec![far];
                for ends in shape.line.windows(2) {
                    far += apart(ends[0], ends[1]);
                    along.push(far);
                }
                Lane {
                    shape,
                    along,
                    crosses,
                }
            })
            .collect();
        Ok(Self(lanes))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The lane `id`, which must come from these lanes.
    pub fn lane(&self, id: LaneId) -> &Lane {
        &self.0[id.0 as usize]
    }

    /// In the order of their IDs.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &Lane> {
        self.0.iter()
    }
}

pub(crate) fn apart(from: Vec3, to: Vec3) -> f32 {
    let (x, y, z) = (to.x - from.x, to.y - from.y, to.z - from.z);
    (x * x + y * y + z * z).sqrt()
}

fn check_merges(shapes: &[LaneShape]) -> Result<(), BadLane> {
    // For each lane, the junction of the first one that leads to it.
    let mut from: Vec<Option<Option<u32>>> = vec![None; shapes.len()];
    for shape in shapes {
        for next in &shape.next {
            let lane = next.0 as usize;
            if from[lane].is_some_and(|other| other.is_none() || other != shape.junction) {
                return Err(BadLane::Merge { lane });
            }
            from[lane] = Some(shape.junction);
        }
    }
    Ok(())
}

/// For each lane, the turns that it crosses.
fn crossings(shapes: &[LaneShape]) -> Result<Vec<Vec<LaneId>>, BadLane> {
    let mut before: Vec<Vec<usize>> = vec![Vec::new(); shapes.len()];
    let mut junctions: BTreeMap<u32, Vec<(LaneId, usize)>> = BTreeMap::new();
    for (index, (id, shape)) in (0..).map(LaneId).zip(shapes).enumerate() {
        for next in &shape.next {
            before[next.0 as usize].push(index);
        }
        if let Some(junction) = shape.junction {
            junctions.entry(junction).or_default().push((id, index));
        }
    }
    let mut crosses = vec![Vec::new(); shapes.len()];
    for turns in junctions.values() {
        if turns.len() > MOST_TURNS {
            return Err(BadLane::Crowded { lane: turns[0].1 });
        }
        for &(_, one) in turns {
            for &(id, other) in turns {
                let same_start = before[one].iter().any(|lane| before[other].contains(lane));
                if one != other
                    && !same_start
                    && nearest(&shapes[one].line, &shapes[other].line) < CLEAR
                {
                    crosses[one].push(id);
                }
            }
        }
    }
    Ok(crosses)
}

/// How close two lines come, seen from above.
fn nearest(one: &[Vec3], other: &[Vec3]) -> f32 {
    let mut least = f32::INFINITY;
    for a in one.windows(2) {
        for b in other.windows(2) {
            if meet(a, b) {
                return 0.0;
            }
            least = least
                .min(to_segment(a[0], b))
                .min(to_segment(a[1], b))
                .min(to_segment(b[0], a))
                .min(to_segment(b[1], a));
        }
    }
    least
}

fn meet(a: &[Vec3], b: &[Vec3]) -> bool {
    let side = |from: Vec3, to: Vec3, point: Vec3| {
        (to.x - from.x) * (point.y - from.y) - (to.y - from.y) * (point.x - from.x)
    };
    side(a[0], a[1], b[0]) * side(a[0], a[1], b[1]) < 0.0
        && side(b[0], b[1], a[0]) * side(b[0], b[1], a[1]) < 0.0
}

fn to_segment(point: Vec3, ends: &[Vec3]) -> f32 {
    let (east, north) = (ends[1].x - ends[0].x, ends[1].y - ends[0].y);
    let square = east * east + north * north;
    let share = if square > 0.0 {
        (((point.x - ends[0].x) * east + (point.y - ends[0].y) * north) / square).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (ends[0].x + east * share - point.x).hypot(ends[0].y + north * share - point.y)
}
