//! Whether rides of the made-up grid overlap.

#![allow(dead_code, reason = "each test file uses a part of it")]

use std::{collections::BTreeMap, f32::consts::TAU};

use worldsim_core::{EntityState, Vec3};

use crate::grid::{WIDTH, length_of};

pub fn apart(a: Vec3, b: Vec3) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}

/// Whether the boxes of two rides overlap: no side of either has all of the other past it.
pub fn overlap(one: &EntityState, other: &EntityState) -> bool {
    if apart(one.position, other.position) > 6.0 {
        return false;
    }
    let corners = |state: &EntityState| {
        let (sin, cos) = state.heading.sin_cos();
        let (long, wide) = (length_of(state.kind) / 2.0, WIDTH / 2.0);
        [(long, wide), (-long, wide), (-long, -wide), (long, -wide)].map(|(x, y)| {
            (
                state.position.x + x * cos - y * sin,
                state.position.y + x * sin + y * cos,
            )
        })
    };
    let (a, b) = (corners(one), corners(other));
    [one.heading, other.heading]
        .into_iter()
        .flat_map(|heading| [heading, heading + TAU / 4.0])
        .all(|axis| {
            let (sin, cos) = axis.sin_cos();
            let span = |corners: &[(f32, f32); 4]| {
                corners
                    .iter()
                    .map(|(x, y)| x * cos + y * sin)
                    .fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), v| {
                        (low.min(v), high.max(v))
                    })
            };
            let (a, b) = (span(&a), span(&b));
            a.0 < b.1 && b.0 < a.1
        })
}

pub fn assert_apart(states: &[EntityState], when: usize) {
    let mut cells: BTreeMap<(i32, i32), Vec<&EntityState>> = BTreeMap::new();
    for state in states {
        #[expect(clippy::cast_possible_truncation, reason = "small")]
        let (x, y) = (
            (state.position.x / 8.0).floor() as i32,
            (state.position.y / 8.0).floor() as i32,
        );
        for near in (x - 1..=x + 1).flat_map(|x| (y - 1..=y + 1).map(move |y| (x, y))) {
            for other in cells.get(&near).into_iter().flatten() {
                assert!(
                    !overlap(state, other),
                    "tick {when}: {state:?} and {other:?}"
                );
            }
        }
        cells.entry((x, y)).or_default().push(state);
    }
}
