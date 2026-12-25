//! Lanes made from the lines of a map, which go one way or both, and meet at junctions.

use std::collections::BTreeMap;

use worldsim_core::Vec3;

use crate::{
    BadLane, LaneId, LaneShape, Lanes, MAX_COORDINATE,
    lanes::{CLEAR, JOINED, apart},
};

/// From the line of a way that goes both ways to each of its lanes, in meters: half of a lane.
const SHIFT: f32 = 1.75;
/// How much of a lane is left to the turns at each end, in meters, at least and at most: more where another way leaves
/// the junction at a narrow angle.
const ROOM: (f32, f32) = (6.0, 20.0);
/// How far from the end of a way its angle is measured, in meters.
const LOOK: f32 = 10.0;
/// The least length of a way, in meters. The junctions at the ends of a shorter one are taken as one.
const SHORTEST: f32 = 1.0;
/// What a lane gives up at its end where the next one would start at the same place, in meters.
const GAP: f32 = 0.5;
/// The most that a turn may push to the side, in meters per second, per second.
const SIDE: f32 = 2.5;
/// No bend asks to go slower than this, in meters per second.
const SLOWEST: f32 = 2.0;
/// The cosine of 135 degrees: a turn that bends more than this turns back. Lower than the 180 of a true turn round,
/// since two ways that part from a junction bend away from each other.
const BACK: f32 = -0.707;
/// Points of a way closer than this are taken as one, in meters.
const CLOSE: f32 = 0.25;

/// A line that lanes follow.
#[derive(Clone, Debug, PartialEq)]
pub struct Way {
    /// Its middle.
    pub line: Vec<Vec3>,
    /// The names of the junctions at its first and last point. Ways that share a name meet there.
    pub ends: [u64; 2],
    /// The most that one may go at, in meters per second.
    pub speed: f32,
    /// Whether one can also go from its end to its start.
    pub both_ways: bool,
}

/// A lane of a way, before the turns.
struct Side {
    way: usize,
    ahead: bool,
    /// The junctions where it starts and where it ends.
    ends: [u64; 2],
}

impl Lanes {
    /// Lanes on the right of each way, and the turns from one to the next.
    ///
    /// Only the largest set of lanes that can all be reached from each other is kept.
    ///
    /// Fails on a way with a point out of range or a speed that is not a positive number. `lane` is then the place of
    /// the way in `ways`.
    pub fn along(ways: &[Way]) -> Result<Self, BadLane> {
        let mut lines = Vec::with_capacity(ways.len());
        for (way, given) in ways.iter().enumerate() {
            check(given, way)?;
            let line = cleaned(&given.line);
            let length: f32 = line.windows(2).map(|ends| apart(ends[0], ends[1])).sum();
            lines.push((line, length));
        }
        let junctions = junctions(ways, &lines);
        let rooms = rooms(ways, &lines, &junctions);
        let mut shapes = Vec::new();
        let mut sides = Vec::new();
        for (way, given) in ways.iter().enumerate() {
            let (line, length) = &lines[way];
            if *length < SHORTEST {
                continue;
            }
            let [first_room, last_room] = rooms[way];
            let middle = between(line, first_room, length - last_room);
            let Way {
                speed, both_ways, ..
            } = *given;
            let [first, last] = junctions[way];
            let shift = shift(given);
            let mut add = |line: &[Vec3], ahead, ends| {
                shapes.push(LaneShape {
                    line: shifted(line, shift),
                    speed,
                    next: Vec::new(),
                    junction: None,
                });
                sides.push(Side { way, ahead, ends });
            };
            add(&middle, true, [first, last]);
            if both_ways {
                let back: Vec<Vec3> = middle.iter().rev().copied().collect();
                add(&back, false, [last, first]);
            }
        }
        join(&mut shapes, &sides);
        Self::new(connected(shapes))
    }
}

fn check(way: &Way, lane: usize) -> Result<(), BadLane> {
    let in_range = |point: &Vec3| {
        [point.x, point.y, point.z]
            .iter()
            // Room for the shift.
            .all(|coordinate| coordinate.abs() <= MAX_COORDINATE - 2.0 * SHIFT)
    };
    if !way.line.iter().all(in_range) {
        return Err(BadLane::Line { lane });
    }
    if !(way.speed > 0.0 && way.speed.is_finite()) {
        return Err(BadLane::Speed { lane });
    }
    Ok(())
}

/// How far the lanes of a way are from its line.
fn shift(way: &Way) -> f32 {
    if way.both_ways { SHIFT } else { 0.0 }
}

/// The names of the junctions at the ends of each way, the same for those that a very short way links.
fn junctions(ways: &[Way], lines: &[(Vec<Vec3>, f32)]) -> Vec<[u64; 2]> {
    fn find(same: &BTreeMap<u64, u64>, mut name: u64) -> u64 {
        while let Some(&other) = same.get(&name) {
            name = other;
        }
        name
    }
    // Each name leads to a lower one, so none leads back to itself.
    let mut same = BTreeMap::new();
    for (way, (_, length)) in ways.iter().zip(lines) {
        let [one, other] = way.ends.map(|name| find(&same, name));
        if *length < SHORTEST && one != other {
            same.insert(one.max(other), one.min(other));
        }
    }
    ways.iter()
        .map(|way| way.ends.map(|name| find(&same, name)))
        .collect()
}

/// How much each way leaves to the turns at its two ends: enough for whoever waits there to be clear of the lanes of
/// the other ways.
fn rooms(ways: &[Way], lines: &[(Vec<Vec3>, f32)], junctions: &[[u64; 2]]) -> Vec<[f32; 2]> {
    // For each junction, the ways that end there: the way, which end, and where it goes from there.
    let mut arms: BTreeMap<u64, Vec<(usize, usize, Vec3)>> = BTreeMap::new();
    for (way, (line, length)) in lines.iter().enumerate() {
        if *length < SHORTEST {
            continue;
        }
        let back: Vec<Vec3> = line.iter().rev().copied().collect();
        for (end, line) in [line, &back].into_iter().enumerate() {
            let near = between(line, 0.0, LOOK.min(*length));
            if let [from, .., to] = near[..] {
                let arm = (way, end, heading(from, to));
                arms.entry(junctions[way][end]).or_default().push(arm);
            }
        }
    }
    let mut rooms = vec![[ROOM.0; 2]; ways.len()];
    for arms in arms.values() {
        for &(way, end, toward) in arms {
            for &(other, other_end, other_toward) in arms {
                if (way, end) == (other, other_end) {
                    continue;
                }
                // Two points as far along each are this many times that far from each other.
                let spread = (2.0 - 2.0 * dot(toward, other_toward)).max(0.0).sqrt();
                let clear = CLEAR + shift(&ways[way]) + shift(&ways[other]);
                let room = &mut rooms[way][end];
                *room = room.max((clear / spread).min(ROOM.1));
            }
        }
    }
    for (rooms, (_, length)) in rooms.iter_mut().zip(lines) {
        *rooms = rooms.map(|room| room.min(length / 3.0));
    }
    rooms
}

/// Shortens a lane that ends where another starts, so that there is room for a turn between them.
fn part(line: &mut Vec<Vec3>) {
    let length: f32 = line.windows(2).map(|ends| apart(ends[0], ends[1])).sum();
    let shorter = between(line, 0.0, length - GAP.min(length / 3.0));
    if shorter.len() > 1 {
        *line = shorter;
    }
}

/// Adds the turns of every junction, and says where each lane leads.
fn join(shapes: &mut Vec<LaneShape>, sides: &[Side]) {
    let mut junctions: BTreeMap<u64, [Vec<usize>; 2]> = BTreeMap::new();
    for (lane, side) in sides.iter().enumerate() {
        junctions.entry(side.ends[1]).or_default()[0].push(lane);
        junctions.entry(side.ends[0]).or_default()[1].push(lane);
    }
    for (junction, [ins, outs]) in (0..).zip(junctions.into_values()) {
        // Where only one lane leads to only one other, they can follow each other without a turn.
        let alone = ins.len() == 1 && outs.len() == 1;
        for &from in &ins {
            let end = last(&shapes[from].line).0;
            let touches = |&to: &usize| apart(end, first(&shapes[to].line).0) <= JOINED;
            if !alone && outs.iter().any(touches) {
                part(&mut shapes[from].line);
            }
            let (end, heading) = last(&shapes[from].line);
            let turns_back = |&to: &usize| {
                let same_way = sides[from].way == sides[to].way;
                (same_way && sides[from].ahead != sides[to].ahead)
                    || dot(heading, first(&shapes[to].line).1) < BACK
            };
            let mut onward: Vec<usize> =
                outs.iter().copied().filter(|to| !turns_back(to)).collect();
            if onward.is_empty() {
                onward.clone_from(&outs);
            }
            for to in onward {
                let (start, ahead) = first(&shapes[to].line);
                let next = if apart(end, start) <= JOINED {
                    if !alone {
                        continue;
                    }
                    to
                } else {
                    let line = curve(end, heading, start, ahead);
                    let speed = bend_speed(&line, heading, ahead)
                        .min(shapes[from].speed)
                        .min(shapes[to].speed);
                    shapes.push(LaneShape {
                        line,
                        speed,
                        next: vec![id(to)],
                        junction: Some(junction),
                    });
                    shapes.len() - 1
                };
                shapes[from].next.push(id(next));
            }
        }
    }
}

fn id(lane: usize) -> LaneId {
    // More lanes than this do not fit in memory.
    LaneId(u32::try_from(lane).unwrap_or(u32::MAX))
}

/// The line without the points that are too close to the one before, or to the end.
fn cleaned(line: &[Vec3]) -> Vec<Vec3> {
    let (Some(&start), Some(&end)) = (line.first(), line.last()) else {
        return Vec::new();
    };
    let mut kept = vec![start];
    for &point in line {
        if apart(kept[kept.len() - 1], point) >= CLOSE && apart(point, end) >= CLOSE {
            kept.push(point);
        }
    }
    if apart(kept[kept.len() - 1], end) > 0.0 {
        kept.push(end);
    }
    kept
}

/// The part of a line from `from` to `to` meters along it.
fn between(line: &[Vec3], from: f32, to: f32) -> Vec<Vec3> {
    let mut part = Vec::new();
    let mut far = 0.0;
    for ends in line.windows(2) {
        let length = apart(ends[0], ends[1]);
        let next = far + length;
        let at = |along: f32| mix(ends[0], ends[1], (along - far) / length);
        if part.is_empty() && from < next {
            part.push(at(from));
        }
        if to <= next {
            part.push(at(to));
            break;
        }
        if !part.is_empty() {
            part.push(ends[1]);
        }
        far = next;
    }
    distinct(part)
}

/// Without the points that are at the same place as the one before them.
fn distinct(line: Vec<Vec3>) -> Vec<Vec3> {
    let mut kept: Vec<Vec3> = Vec::with_capacity(line.len());
    for point in line {
        if kept.last().is_none_or(|&last| apart(last, point) > 0.01) {
            kept.push(point);
        }
    }
    kept
}

/// The line `by` meters to the right of `line`, seen from above.
fn shifted(line: &[Vec3], by: f32) -> Vec<Vec3> {
    if by == 0.0 || line.len() < 2 {
        return line.to_vec();
    }
    let ways: Vec<Vec3> = line
        .windows(2)
        .map(|ends| heading(ends[0], ends[1]))
        .collect();
    let right =
        |point: Vec3, x: f32, y: f32| Vec3::new(point.x + y * by, point.y - x * by, point.z);
    // Each point, with the way that leads to it.
    let mut points = vec![(right(line[0], ways[0].x, ways[0].y), ways[0])];
    for (i, pair) in ways.windows(2).enumerate() {
        let (one, two, point) = (pair[0], pair[1], line[i + 1]);
        let spread = 1.0 + dot(one, two);
        if spread < 0.5 {
            // Too sharp for one corner.
            points.push((right(point, one.x, one.y), one));
            let both = Vec3::new(one.x + two.x, one.y + two.y, 0.0);
            points.push((right(point, two.x, two.y), both));
        } else {
            let corner = right(point, (one.x + two.x) / spread, (one.y + two.y) / spread);
            points.push((corner, one));
        }
    }
    let end = ways[ways.len() - 1];
    points.push((right(line[line.len() - 1], end.x, end.y), end));

    // On the inside of a tight bend the shifted line goes backwards for a while: leave that out.
    let mut kept: Vec<Vec3> = vec![points[0].0];
    let count = points.len();
    for (i, &(point, way)) in points.iter().enumerate().skip(1) {
        let backwards =
            |from: Vec3| dot(Vec3::new(point.x - from.x, point.y - from.y, 0.0), way) <= 0.0;
        while kept.len() > 1 && backwards(kept[kept.len() - 1]) {
            kept.pop();
        }
        if !backwards(kept[kept.len() - 1]) || i == count - 1 {
            kept.push(point);
        }
    }
    let kept = distinct(kept);
    if kept.len() < 2 { line.to_vec() } else { kept }
}

/// A smooth curve that leaves `from` along `leaving` and reaches `to` along `reaching`.
fn curve(from: Vec3, leaving: Vec3, to: Vec3, reaching: Vec3) -> Vec<Vec3> {
    let cos = dot(leaving, reaching).clamp(-1.0, 1.0);
    // With handles this long, a cubic Bezier is close to the arc of a circle.
    let half = f32::midpoint(1.0, cos).sqrt();
    let reach = apart(from, to) / (1.5 * (1.0 + half));
    let one = Vec3::new(
        from.x + leaving.x * reach,
        from.y + leaving.y * reach,
        from.z,
    );
    let two = Vec3::new(to.x - reaching.x * reach, to.y - reaching.y * reach, to.z);
    // More pieces for a sharper turn.
    let pieces: u8 = match cos {
        0.95.. => 4,
        0.5.. => 6,
        -0.5.. => 8,
        _ => 12,
    };
    let inner = (1..pieces).map(|piece| {
        let share = f32::from(piece) / f32::from(pieces);
        let (a, b, c) = (
            mix(from, one, share),
            mix(one, two, share),
            mix(two, to, share),
        );
        mix(mix(a, b, share), mix(b, c, share), share)
    });
    let mut line = distinct(std::iter::once(from).chain(inner).collect());
    // The ends stay exact.
    while line.len() > 1 && apart(line[line.len() - 1], to) <= 0.01 {
        line.pop();
    }
    line.push(to);
    line
}

/// The speed that suits the tightest bend of a turn.
fn bend_speed(line: &[Vec3], leaving: Vec3, reaching: Vec3) -> f32 {
    let mut radius = f32::INFINITY;
    let mut bend = |one: Vec3, two: Vec3, length: f32| {
        let change = (one.x - two.x).hypot(one.y - two.y);
        if change > 1e-3 {
            radius = radius.min(length / change);
        }
    };
    let (mut before, mut length) = (leaving, 0.0);
    for ends in line.windows(2) {
        let (now, piece) = (heading(ends[0], ends[1]), apart(ends[0], ends[1]));
        bend(before, now, f32::midpoint(length, piece));
        (before, length) = (now, piece);
    }
    bend(before, reaching, length / 2.0);
    (SIDE * radius).sqrt().max(SLOWEST)
}

/// The shapes of the largest set of lanes that can all be reached from each other, renumbered.
fn connected(shapes: Vec<LaneShape>) -> Vec<LaneShape> {
    let next = |lane: usize| shapes[lane].next.iter().map(|id| id.0 as usize);
    // Kosaraju, without recursion: first the order in which a search leaves the lanes.
    let mut seen = vec![false; shapes.len()];
    let mut order = Vec::with_capacity(shapes.len());
    let mut stack = Vec::new();
    for start in 0..shapes.len() {
        if !std::mem::replace(&mut seen[start], true) {
            stack.push((start, next(start)));
        }
        while let Some((lane, rest)) = stack.last_mut() {
            if let Some(to) = rest.next() {
                if !std::mem::replace(&mut seen[to], true) {
                    stack.push((to, next(to)));
                }
            } else {
                order.push(*lane);
                stack.pop();
            }
        }
    }
    // Then each set is what leads to a lane, taken in the opposite order.
    let mut before = vec![Vec::new(); shapes.len()];
    for lane in 0..shapes.len() {
        for to in next(lane) {
            before[to].push(lane);
        }
    }
    let mut set = vec![None; shapes.len()];
    let mut sizes = Vec::new();
    let mut left = Vec::new();
    for &start in order.iter().rev() {
        if set[start].is_some() {
            continue;
        }
        let name = sizes.len();
        sizes.push(0);
        set[start] = Some(name);
        left.push(start);
        while let Some(lane) = left.pop() {
            sizes[name] += 1;
            for &from in &before[lane] {
                if set[from].is_none() {
                    set[from] = Some(name);
                    left.push(from);
                }
            }
        }
    }
    let Some(largest) = (0..sizes.len()).rev().max_by_key(|&name| sizes[name]) else {
        return Vec::new();
    };
    // A lane on its own leads nowhere.
    if sizes[largest] < 2 {
        return Vec::new();
    }
    let mut kept = 0;
    let renamed: Vec<Option<LaneId>> = set
        .iter()
        .map(|&name| {
            (name == Some(largest)).then(|| {
                kept += 1;
                id(kept - 1)
            })
        })
        .collect();
    shapes
        .into_iter()
        .zip(&renamed)
        .filter(|(_, new)| new.is_some())
        .map(|(mut shape, _)| {
            shape.next = shape
                .next
                .iter()
                .filter_map(|id| renamed[id.0 as usize])
                .collect();
            shape
        })
        .collect()
}

fn mix(from: Vec3, to: Vec3, share: f32) -> Vec3 {
    Vec3::new(
        from.x + (to.x - from.x) * share,
        from.y + (to.y - from.y) * share,
        from.z + (to.z - from.z) * share,
    )
}

/// The direction from one point to another seen from above, of length 1, or 0 if one is above the other.
fn heading(from: Vec3, to: Vec3) -> Vec3 {
    let (x, y) = (to.x - from.x, to.y - from.y);
    let length = x.hypot(y);
    if length > 0.0 {
        Vec3::new(x / length, y / length, 0.0)
    } else {
        Vec3::default()
    }
}

fn dot(one: Vec3, two: Vec3) -> f32 {
    one.x * two.x + one.y * two.y
}

/// The first point of a line, and where it heads there.
fn first(line: &[Vec3]) -> (Vec3, Vec3) {
    (line[0], heading(line[0], line[1]))
}

/// The last point of a line, and where it heads there.
fn last(line: &[Vec3]) -> (Vec3, Vec3) {
    let end = line.len() - 1;
    (line[end], heading(line[end - 1], line[end]))
}
