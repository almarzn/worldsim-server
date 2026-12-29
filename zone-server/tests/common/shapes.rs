//! Small made-up lanes, each for one thing to check.

#![allow(dead_code, reason = "each user takes a part of it")]
#![allow(clippy::expect_used, reason = "made-up lanes that are wrong fail")]

use std::f32::consts::TAU;

use worldsim_core::Vec3;
use worldsim_navigation::Lanes;

use crate::grid::{STREET, TURN, flat, lane};

/// A circle of `radius` meters around `center`, in `parts` lanes, counterclockwise.
pub fn ring(center: Vec3, radius: f32, parts: u32, speed: f32) -> Lanes {
    let shapes = (0..parts)
        .map(|part| {
            #[expect(clippy::cast_precision_loss, reason = "a few parts")]
            let angle = |step: u32| (part as f32 + step as f32 / 8.0) / parts as f32 * TAU;
            let line = (0..=8)
                .map(|step| {
                    let (sin, cos) = angle(step).sin_cos();
                    flat(center.x + radius * cos, center.y + radius * sin)
                })
                .collect();
            lane(line, speed, vec![(part + 1) % parts], None)
        })
        .collect();
    Lanes::new(shapes).expect("a ring")
}

/// Two circles of 50 m that cross twice, at (0, 40) and (0, -40), with the turns of two junctions there.
pub fn two_rings() -> Lanes {
    let mut shapes = Vec::new();
    for (side, speed) in [(-30.0_f32, STREET), (30.0, TURN)] {
        // The angles at which the ring goes through the junctions, counterclockwise from the east.
        let at = |y: f32| y.atan2(-side).rem_euclid(TAU);
        let mut cuts = [(at(-40.0), 0), (at(40.0), 1)];
        cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let half = 8.0 / 50.0;
        let arc = |from: f32, to: f32| {
            let to = if to < from { to + TAU } else { to };
            (0..=16u8)
                .map(|step| {
                    let angle = from + (to - from) * f32::from(step) / 16.0;
                    flat(side + 50.0 * angle.cos(), 50.0 * angle.sin())
                })
                .collect::<Vec<_>>()
        };
        let base = u32::try_from(shapes.len()).expect("few");
        for (number, &(cut, junction)) in (0..).zip(&cuts) {
            let next = cuts[usize::from(number == 0)].0;
            let first = base + 2 * number;
            let line = arc(cut - half, cut + half);
            shapes.push(lane(line, speed, vec![first + 1], Some(junction)));
            let line = arc(cut + half, next - half);
            let after = base + (2 * number + 2) % 4;
            shapes.push(lane(line, speed, vec![after], None));
        }
    }
    // Arcs computed from two sides meet only nearly.
    Lanes::new(shapes).expect("two rings")
}

/// A long straight street from west to east that loops back far to the north.
pub fn street() -> Lanes {
    let turn = |x: f32, from: f32| {
        (0..=16u8).map(move |step| {
            let angle = from + f32::from(step) / 16.0 * TAU / 2.0;
            flat(x + 20.0 * angle.cos(), 20.0 + 20.0 * angle.sin())
        })
    };
    let east = vec![flat(-80.0, 0.0), flat(80.0, 0.0)];
    let mut back: Vec<Vec3> = turn(80.0, -TAU / 4.0)
        .chain(turn(-80.0, TAU / 4.0))
        .collect();
    // Arcs meet the straight street only nearly.
    back[0] = east[1];
    if let Some(end) = back.last_mut() {
        *end = east[0];
    }
    let shapes = vec![
        lane(east, STREET, vec![1], None),
        lane(back, STREET, vec![0], None),
    ];
    Lanes::new(shapes).expect("a street")
}

/// A street that forks: straight on, or to the left. Both ways come back through a second junction.
pub fn fork() -> Lanes {
    let left = (0..=8u8)
        .map(|step| {
            let angle = TAU / 4.0 * (f32::from(step) / 8.0 - 1.0);
            flat(8.0 * angle.cos(), 8.0 + 8.0 * angle.sin())
        })
        .collect::<Vec<_>>();
    let mut left = left;
    left[0] = flat(0.0, 0.0);
    let end = left[left.len() - 1];
    let shapes = vec![
        lane(
            vec![flat(-60.0, 0.0), flat(0.0, 0.0)],
            STREET,
            vec![1, 2],
            None,
        ),
        lane(
            vec![flat(0.0, 0.0), flat(16.0, 0.0)],
            TURN,
            vec![3],
            Some(0),
        ),
        lane(left, TURN, vec![4], Some(0)),
        lane(
            vec![
                flat(16.0, 0.0),
                flat(60.0, 0.0),
                flat(60.0, 60.0),
                flat(-80.0, 60.0),
                flat(-80.0, 0.0),
                flat(-68.0, 0.0),
            ],
            STREET,
            vec![5],
            None,
        ),
        lane(
            vec![end, flat(8.0, 40.0), flat(-68.0, 40.0), flat(-68.0, 8.0)],
            STREET,
            vec![6],
            None,
        ),
        lane(
            vec![flat(-68.0, 0.0), flat(-60.0, 0.0)],
            TURN,
            vec![0],
            Some(1),
        ),
        lane(
            vec![flat(-68.0, 8.0), flat(-60.0, 0.0)],
            TURN,
            vec![0],
            Some(1),
        ),
    ];
    Lanes::new(shapes).expect("a fork")
}
