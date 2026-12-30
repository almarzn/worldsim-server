//! Which zone drives the traffic where.

#![allow(
    clippy::expect_used,
    dead_code,
    reason = "a made-up world that is wrong fails the test, and other tests use the rest of it"
)]

#[path = "common/grid.rs"]
mod grid;
#[path = "common/shapes.rs"]
mod shapes;

use std::collections::{BTreeMap, BTreeSet};

use grid::{flat, grid};
use shapes::ring;
use worldsim_core::{Vec3, ZoneId};
use worldsim_navigation::{LaneId, Lanes};
use worldsim_zone_server::{Cuts, Part};

/// Four zones that meet at (7, 3).
fn quarters(at: Vec3) -> ZoneId {
    ZoneId(u32::from(at.x >= 7.0) + 2 * u32::from(at.y >= 3.0))
}

fn ends(part: Part) -> (ZoneId, ZoneId) {
    match part {
        Part::Whole(zone) => (zone, zone),
        Part::Cut(from, _, to) => (from, to),
    }
}

/// Checks what holds for any lanes, and gives back how many are cut.
fn check(lanes: &Lanes) -> usize {
    let cuts = Cuts::new(lanes, quarters);
    let mut junctions: BTreeMap<u32, BTreeSet<ZoneId>> = BTreeMap::new();
    let mut cut = 0;
    for (id, lane) in (0..).map(LaneId).zip(lanes.iter()) {
        let part = cuts.part(id);
        for &next in &lane.shape().next {
            assert_eq!(ends(part).1, ends(cuts.part(next)).0, "{id:?} to {next:?}");
        }
        if let Some(junction) = lane.shape().junction {
            assert!(matches!(part, Part::Whole(_)), "{id:?} is a turn");
            junctions.entry(junction).or_default().insert(ends(part).0);
        }
        if let Part::Cut(from, along, to) = part {
            assert_ne!(from, to);
            assert!((15.0..=lane.length() - 15.0).contains(&along));
            cut += 1;
        }
    }
    assert!(junctions.values().all(|zones| zones.len() == 1));
    cut
}

#[test]
fn each_junction_is_whole_in_one_zone() {
    // Of the 4 streets each way, 4 lanes cross each of the two lines.
    assert_eq!(check(&grid(4, &[120.0])), 8);
    assert_eq!(check(&grid(6, &[90.0, 200.0])), 12);
}

#[test]
fn a_lane_is_cut_in_its_middle_whatever_the_map() {
    let lanes = grid(4, &[200.0]);
    let mut cut = BTreeSet::new();
    for (east, north) in [(7.0, 3.0), (-150.0, 90.0), (210.0, -160.0)] {
        let owner = |at: Vec3| ZoneId(u32::from(at.x >= east) + 2 * u32::from(at.y >= north));
        let cuts = Cuts::new(&lanes, owner);
        for (id, lane) in (0..).map(LaneId).zip(lanes.iter()) {
            if let Part::Cut(_, along, _) = cuts.part(id) {
                assert!((along - lane.length() / 2.0).abs() < 0.01);
                cut.insert(id);
            }
        }
    }
    assert!(cut.len() > 16, "each map cuts others");
}

#[test]
fn junctions_too_close_for_a_cut_go_together() {
    let lanes = grid(4, &[40.0]);
    assert_eq!(check(&lanes), 0);
    // No junction at all: the parts of a ring are short, and one zone has all of them.
    assert_eq!(check(&ring(flat(0.0, 0.0), 30.0, 8, 10.0)), 0);
}
