//! A made-up grid of one-way streets, and rides to put on it. Shared with the `traffic` example.

#![allow(dead_code, reason = "each user takes a part of it")]
#![allow(clippy::expect_used, reason = "made-up lanes that are wrong fail")]

use worldsim_core::{
    Ability, Character, Driving, EntityState, KindId, Ride, Signs, StanceId, Universe, Vec3,
};
use worldsim_navigation::{LaneId, LaneShape, Lanes};

/// From the middle of a junction to where its streets end, in meters.
const JUNCTION: f32 = 8.0;
/// Meters per second.
pub const STREET: f32 = 14.0;
pub const TURN: f32 = 8.0;

/// The lengths of the rides, by their kind, which starts at 10.
pub const LENGTHS: [f32; 3] = [3.8, 4.3, 4.8];
pub const WIDTH: f32 = 1.8;
pub const TOP_SPEED: f32 = 30.0;

pub fn ride(seed: u64) -> Ride {
    let which = usize::try_from(seed % 3).expect("below 3");
    Ride {
        kind: KindId(10 + u16::try_from(which).expect("below 3")),
        length: LENGTHS[which],
        width: WIDTH,
        top_speed: TOP_SPEED,
        gains: 2.0,
        brakes: 3.0,
        most_gains: 6.0,
        driving: Driving {
            boards_from: 3.0,
            boards_below: 1.0,
            leaves_below: 3.0,
            harms_from: 3.0,
            kills_from: 15.0,
        },
        height: 1.5,
    }
}

pub fn length_of(kind: KindId) -> f32 {
    LENGTHS[usize::from(kind.0 - 10)]
}

/// A universe with rides, and nobody who lives in it.
pub struct Roads;

impl Universe for Roads {
    fn player(&self) -> KindId {
        KindId(1)
    }

    fn player_stance(&self, _: StanceId) -> StanceId {
        StanceId(0)
    }

    fn ability(&self, _: &EntityState) -> Option<Ability> {
        None
    }

    fn character(&self, _: u64) -> Box<dyn Character> {
        unreachable!("no character lives here")
    }

    fn ride(&self, seed: u64) -> Option<Ride> {
        Some(ride(seed))
    }

    fn signs(&self, _: &EntityState) -> Signs {
        Signs::default()
    }
}

pub fn lane(line: Vec<Vec3>, speed: f32, next: Vec<u32>, junction: Option<u32>) -> LaneShape {
    LaneShape {
        line,
        speed,
        next: next.into_iter().map(LaneId).collect(),
        junction,
    }
}

pub fn flat(x: f32, y: f32) -> Vec3 {
    Vec3::new(x, y, 0.0)
}

/// `across` streets each way around the origin, the distances between them taken from `blocks` in turn. They take turns to lead one way and the
/// other, so that the outer ones go around and everything can be reached. `across` must be even.
pub fn grid(across: u16, blocks: &[f32]) -> Lanes {
    let mut places = vec![0.0];
    for block in blocks.iter().cycle().take(usize::from(across) - 1) {
        places.push(places.last().copied().unwrap_or(0.0) + block);
    }
    let middle = places.last().copied().unwrap_or(0.0) / 2.0;
    let at = |(column, row): (u16, u16)| {
        flat(
            places[usize::from(column)] - middle,
            places[usize::from(row)] - middle,
        )
    };
    let mut streets: Vec<((u16, u16), (u16, u16))> = Vec::new();
    for line in 0..across {
        for step in 0..across - 1 {
            let (mut from, mut to) = ((step, line), (step + 1, line));
            if line % 2 == 1 {
                std::mem::swap(&mut from, &mut to);
            }
            streets.push((from, to));
            let (mut from, mut to) = ((line, step), (line, step + 1));
            if line % 2 == 0 {
                std::mem::swap(&mut from, &mut to);
            }
            streets.push((from, to));
        }
    }
    // A point of a street, `inward` meters from the node at one of its ends.
    let toward = |from: Vec3, to: Vec3, inward: f32| {
        let share = inward / (to.x - from.x).hypot(to.y - from.y);
        flat(
            from.x + (to.x - from.x) * share,
            from.y + (to.y - from.y) * share,
        )
    };
    let mut shapes: Vec<LaneShape> = streets
        .iter()
        .map(|&(from, to)| {
            let (from, to) = (at(from), at(to));
            let line = vec![toward(from, to, JUNCTION), toward(to, from, JUNCTION)];
            lane(line, STREET, Vec::new(), None)
        })
        .collect();
    for (incoming, &(from, node)) in streets.iter().enumerate() {
        for (outgoing, &(start, to)) in streets.iter().enumerate() {
            if start != node || to == from {
                continue;
            }
            let (a, b, c) = (shapes[incoming].line[1], at(node), shapes[outgoing].line[0]);
            let line = (0..=8u8)
                .map(|step| {
                    let t = f32::from(step) / 8.0;
                    let mix = |a: f32, b: f32, c: f32| {
                        (1.0 - t) * (1.0 - t) * a + 2.0 * t * (1.0 - t) * b + t * t * c
                    };
                    flat(mix(a.x, b.x, c.x), mix(a.y, b.y, c.y))
                })
                .collect();
            let id = u32::try_from(shapes.len()).expect("few lanes");
            let junction = u32::from(node.1) * u32::from(across) + u32::from(node.0);
            let outgoing = u32::try_from(outgoing).expect("few lanes");
            shapes.push(lane(line, TURN, vec![outgoing], Some(junction)));
            shapes[incoming].next.push(LaneId(id));
        }
    }
    Lanes::new(shapes).expect("a grid")
}

/// The length of all lanes that are not turns, in meters.
pub fn street_length(lanes: &Lanes) -> f32 {
    lanes
        .iter()
        .filter(|lane| !lane.is_turn())
        .map(worldsim_navigation::Lane::length)
        .sum()
}
