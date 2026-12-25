//! Lanes made from ways: who can go where, on which side, and how fast round the bends.

#![expect(
    clippy::expect_used,
    reason = "lanes that cannot be made are a failed test"
)]

use std::collections::BTreeSet;

use worldsim_core::Vec3;
use worldsim_navigation::{BadLane, Lane, LaneId, LaneShape, Lanes, Way};

fn at(x: f32, y: f32) -> Vec3 {
    Vec3::new(x, y, 0.0)
}

fn way(ends: [u64; 2], points: &[(f32, f32)], both_ways: bool) -> Way {
    Way {
        line: points.iter().map(|&(x, y)| at(x, y)).collect(),
        ends,
        speed: 14.0,
        both_ways,
    }
}

fn along(ways: &[Way]) -> Lanes {
    Lanes::along(ways).expect("lanes")
}

fn start(lane: &Lane) -> Vec3 {
    lane.shape().line[0]
}

fn end(lane: &Lane) -> Vec3 {
    lane.shape().line[lane.shape().line.len() - 1]
}

fn near(one: Vec3, x: f32, y: f32) -> bool {
    (one.x - x).hypot(one.y - y) < 0.01
}

/// The lane that is no turn and starts there.
fn lane_from(lanes: &Lanes, x: f32, y: f32) -> LaneId {
    let found = (0..).map(LaneId).zip(lanes.iter());
    found
        .filter(|(_, lane)| !lane.is_turn() && near(start(lane), x, y))
        .map(|(id, _)| id)
        .next()
        .expect("a lane that starts there")
}

/// Where the lanes that one can take after the turns from `id` start.
fn onward(lanes: &Lanes, id: LaneId) -> Vec<(f32, f32)> {
    let mut reached: Vec<(f32, f32)> = lanes
        .lane(id)
        .shape()
        .next
        .iter()
        .map(|&turn| {
            let turn = lanes.lane(turn);
            assert!(turn.is_turn());
            let after = start(lanes.lane(turn.shape().next[0]));
            (after.x, after.y)
        })
        .collect();
    reached.sort_by(|a, b| a.partial_cmp(b).expect("numbers"));
    reached
}

fn assert_all_reach_all(lanes: &Lanes) {
    for from in 0..lanes.len() {
        let mut reached = BTreeSet::new();
        let mut left = vec![LaneId(u32::try_from(from).expect("few"))];
        while let Some(id) = left.pop() {
            for &next in &lanes.lane(id).shape().next {
                if reached.insert(next) {
                    left.push(next);
                }
            }
        }
        assert_eq!(reached.len(), lanes.len(), "from lane {from}");
    }
}

/// Four ways of 100 m from junction 0, to the east, north, west and south.
fn cross() -> Vec<Way> {
    [(100.0, 0.0), (0.0, 100.0), (-100.0, 0.0), (0.0, -100.0)]
        .into_iter()
        .zip(1..)
        .map(|(far, name)| way([0, name], &[(0.0, 0.0), far], true))
        .collect()
}

#[test]
fn a_lane_is_on_the_right_of_its_way_and_stops_short_of_the_junctions() {
    let lanes = along(&[way([0, 1], &[(0.0, 0.0), (100.0, 0.0)], true)]);
    // East on the south side, west on the north side.
    let east = lanes.lane(lane_from(&lanes, 6.0, -1.75));
    assert!(near(end(east), 94.0, -1.75));
    let west = lanes.lane(lane_from(&lanes, 94.0, 1.75));
    assert!(near(end(west), 6.0, 1.75));
}

#[test]
fn a_crossing_of_four_leads_everywhere_but_back() {
    let lanes = along(&cross());
    // Coming from the east, westwards on the north side of the way.
    let from_east = lane_from(&lanes, 94.0, 1.75);
    assert_eq!(
        onward(&lanes, from_east),
        [(-6.0, 1.75), (-1.75, -6.0), (1.75, 6.0)]
    );
    // Eight lanes, three turns from each of the four that arrive, and one turn round at each far end.
    assert_eq!(lanes.len(), 8 + 12 + 4);
    assert_all_reach_all(&lanes);
}

#[test]
fn turns_that_cross_each_other_know_it() {
    let lanes = along(&cross());
    let turn = |from: (f32, f32), to: (f32, f32)| {
        let id = lane_from(&lanes, from.0, from.1);
        let mut turns = lanes.lane(id).shape().next.iter().copied();
        turns
            .find(|&turn| {
                let next = lanes.lane(turn).shape().next[0];
                near(start(lanes.lane(next)), to.0, to.1)
            })
            .expect("a turn")
    };
    let westwards = turn((94.0, 1.75), (-6.0, 1.75));
    let eastwards = turn((-94.0, -1.75), (6.0, -1.75));
    let northwards = turn((1.75, -94.0), (1.75, 6.0));
    assert!(lanes.lane(northwards).crosses().contains(&westwards));
    assert!(lanes.lane(northwards).crosses().contains(&eastwards));
    assert!(!lanes.lane(westwards).crosses().contains(&eastwards));
}

#[test]
fn a_t_leads_both_sides_from_its_stem() {
    let lanes = along(&[
        way([0, 1], &[(0.0, 0.0), (100.0, 0.0)], true),
        way([0, 2], &[(0.0, 0.0), (-100.0, 0.0)], true),
        way([0, 3], &[(0.0, 0.0), (0.0, -100.0)], true),
    ]);
    let stem = lane_from(&lanes, 1.75, -94.0);
    assert_eq!(onward(&lanes, stem), [(-6.0, 1.75), (6.0, -1.75)]);
    assert_all_reach_all(&lanes);
}

#[test]
fn a_dead_end_turns_round_only_where_there_is_no_other_way() {
    let lanes = along(&[way([0, 1], &[(0.0, 0.0), (100.0, 0.0)], true)]);
    let east = lane_from(&lanes, 6.0, -1.75);
    assert_eq!(onward(&lanes, east), [(94.0, 1.75)]);
    assert_eq!(lanes.len(), 4);
    assert_all_reach_all(&lanes);
}

#[test]
fn nobody_turns_back_where_one_ways_part() {
    // A way to the north parts into one that goes south west and one that comes from the south east.
    let lanes = along(&[
        way([0, 1], &[(0.0, 0.0), (0.0, 100.0)], true),
        way([0, 2], &[(0.0, 0.0), (-36.0, -100.0)], false),
        way(
            [2, 0],
            &[(-36.0, -100.0), (36.0, -100.0), (0.0, 0.0)],
            false,
        ),
    ]);
    let arriving = lanes
        .iter()
        .find(|lane| {
            !lane.is_turn() && end(lane).x > 0.0 && end(lane).y < -5.0 && end(lane).y > -8.0
        })
        .expect("a lane from the south east");
    assert_eq!(arriving.shape().next.len(), 1, "{arriving:?}");
}

/// A square that goes one way round, anticlockwise.
fn ring() -> Vec<Way> {
    let corners = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
    (0..4)
        .map(|i| {
            let ends = [i as u64, (i as u64 + 1) % 4];
            way(ends, &[corners[i], corners[(i + 1) % 4]], false)
        })
        .collect()
}

#[test]
fn a_one_way_has_one_lane_on_its_line_and_no_dead_end() {
    let mut ways = ring();
    // Leads out, and nowhere back.
    ways.push(way([1, 9], &[(100.0, 0.0), (200.0, 0.0)], false));
    // Leads in from nowhere.
    ways.push(way([8, 2], &[(200.0, 100.0), (100.0, 100.0)], false));
    let lanes = along(&ways);
    assert_eq!(lanes.len(), 4 + 4);
    let south = lanes.lane(lane_from(&lanes, 6.0, 0.0));
    assert!(near(end(south), 94.0, 0.0));
    assert_all_reach_all(&lanes);
}

#[test]
fn only_the_largest_part_that_hangs_together_is_kept() {
    let mut ways = ring();
    ways.push(way([10, 11], &[(500.0, 0.0), (600.0, 0.0)], true));
    let lanes = along(&ways);
    assert!(lanes.iter().all(|lane| start(lane).x < 200.0));
    assert_eq!(lanes.len(), 8);
    assert!(along(&[way([0, 1], &[(0.0, 0.0), (100.0, 0.0)], false)]).is_empty());
    assert!(along(&[]).is_empty());
}

#[test]
fn a_way_that_closes_on_itself_goes_round() {
    let square = [
        (0.0, 0.0),
        (50.0, 0.0),
        (50.0, 50.0),
        (0.0, 50.0),
        (0.0, 0.0),
    ];
    let lanes = along(&[way([0, 0], &square, false)]);
    assert_eq!(lanes.len(), 2);
    assert_all_reach_all(&lanes);
}

#[test]
fn turns_are_smooth_and_slow_down_only_for_bends() {
    let lanes = along(&cross());
    let from_east = lane_from(&lanes, 94.0, 1.75);
    for &id in &lanes.lane(from_east).shape().next {
        let turn = lanes.lane(id).shape();
        let last = turn.line[turn.line.len() - 1];
        if near(last, -6.0, 1.75) {
            assert_eq!(turn.speed, 14.0, "straight on");
            continue;
        }
        // North is a right turn of 4.25 m radius, south a left turn of 7.75 m.
        let radius: f32 = if last.y > 0.0 { 4.25 } else { 7.75 };
        let expected = (2.5 * radius).sqrt();
        assert!((turn.speed - expected).abs() < 0.6, "{turn:?}");
        assert!(turn.line.len() > 4);
        let bends = turn.line.windows(3).map(|three| {
            let one = (three[1].y - three[0].y).atan2(three[1].x - three[0].x);
            let two = (three[2].y - three[1].y).atan2(three[2].x - three[1].x);
            (two - one).sin().asin().abs()
        });
        assert!(bends.fold(0.0, f32::max) < 0.3, "{turn:?}");
    }
}

#[test]
fn a_junction_of_two_ways_in_a_line_slows_nobody() {
    let lanes = along(&[
        way([0, 1], &[(0.0, 0.0), (100.0, 0.0)], true),
        way([1, 2], &[(100.0, 0.0), (200.0, 0.0)], true),
    ]);
    let east = lanes.lane(lane_from(&lanes, 6.0, -1.75));
    let [turn] = east.shape().next[..] else {
        panic!("one way on: {east:?}");
    };
    assert_eq!(lanes.lane(turn).shape().speed, 14.0);
}

#[test]
fn short_and_crowded_ways_still_make_lanes() {
    // A way of 1 m between two junctions, and one with points that nearly repeat.
    let lanes = along(&[
        way(
            [0, 1],
            &[(0.0, 0.0), (50.0, 0.0), (50.001, 0.0), (100.0, 0.0)],
            true,
        ),
        way([1, 2], &[(100.0, 0.0), (101.0, 0.0)], true),
        way([2, 3], &[(101.0, 0.0), (101.0, 0.1), (101.0, 100.0)], true),
    ]);
    assert_all_reach_all(&lanes);
    for lane in lanes.iter() {
        assert!(lane.length() > 0.05, "{lane:?}");
    }
}

#[test]
fn a_way_of_almost_no_length_is_no_trouble() {
    for length in [0.0, 0.005, 0.02, 0.031, 0.04, 0.3] {
        let mut ways = ring();
        let end = (8000.0 + length, 8000.0);
        ways.push(way([2, 3], &[(8000.0, 8000.0), end], true));
        along(&ways);
    }
}

#[test]
fn a_way_that_makes_no_sense_is_refused() {
    let mut far = way([0, 1], &[(0.0, 0.0), (2e5, 0.0)], true);
    assert_eq!(
        Lanes::along(std::slice::from_ref(&far)),
        Err(BadLane::Line { lane: 0 })
    );
    far = way([0, 1], &[(0.0, 0.0), (100.0, 0.0)], true);
    far.speed = f32::NAN;
    assert_eq!(Lanes::along(&[far]), Err(BadLane::Speed { lane: 0 }));
}

/// Two one-way streets that merge, a short way on, then the ways back.
fn merge(short: f32) -> Vec<Way> {
    let far = 100.0 + short;
    vec![
        way([1, 0], &[(0.0, 50.0), (100.0, 0.0)], false),
        way([1, 0], &[(0.0, 50.0), (0.0, -50.0), (100.0, 0.0)], false),
        way([0, 2], &[(100.0, 0.0), (far, 0.0)], false),
        way(
            [2, 1],
            &[(far, 0.0), (far, 100.0), (0.0, 100.0), (0.0, 50.0)],
            false,
        ),
    ]
}

#[test]
fn a_very_short_way_cuts_nothing_and_lanes_merge_through_turns() {
    for short in [0.02, 0.25, 0.9, 1.1, 3.0, 5.25] {
        let lanes = along(&merge(short));
        let ways = lanes.iter().filter(|lane| !lane.is_turn()).count();
        assert_eq!(ways, if short < 1.0 { 3 } else { 4 }, "{short} m");
        assert_all_reach_all(&lanes);
    }
}

#[test]
fn a_lane_ends_clear_of_a_way_at_a_narrow_angle() {
    for degrees in [20.0_f32, 30.0, 45.0] {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let lanes = along(&[
            way([0, 1], &[(0.0, 0.0), (90.0, 0.0)], true),
            way([0, 2], &[(0.0, 0.0), (90.0 * cos, 90.0 * sin)], true),
            way([0, 3], &[(0.0, 0.0), (-90.0, 0.0)], true),
        ]);
        let ways: Vec<&Lane> = lanes.iter().filter(|lane| !lane.is_turn()).collect();
        for (i, one) in ways.iter().enumerate() {
            for (j, other) in ways.iter().enumerate() {
                let close = (0..200_u8)
                    .map(|step| other.at(f32::from(step) * 0.5))
                    .any(|point| near_by(end(one), point, 2.4));
                assert!(i == j || !close, "{degrees} degrees: {:?}", end(one));
            }
        }
    }
}

fn near_by(one: Vec3, other: Vec3, meters: f32) -> bool {
    (one.x - other.x).hypot(one.y - other.y) < meters
}

#[test]
fn a_junction_with_too_many_turns_is_refused() {
    let star = |count: u64| -> Vec<Way> {
        (1..=count)
            .zip(1_u8..)
            .map(|(name, y)| way([0, name], &[(0.0, 0.0), (100.0, f32::from(y))], true))
            .collect()
    };
    assert!(Lanes::along(&star(20)).is_ok());
    assert!(matches!(
        Lanes::along(&star(40)),
        Err(BadLane::Crowded { .. })
    ));
}

#[test]
fn lanes_that_merge_without_a_junction_are_refused() {
    let lane = |points: [(f32, f32); 2], next: u32| LaneShape {
        line: points.map(|(x, y)| at(x, y)).to_vec(),
        speed: 10.0,
        next: vec![LaneId(next)],
        junction: None,
    };
    let shapes = vec![
        lane([(0.0, 0.0), (10.0, 0.0)], 1),
        lane([(10.0, 0.0), (0.0, 0.0)], 0),
        lane([(10.0, 10.0), (10.0, 0.0)], 1),
    ];
    assert_eq!(Lanes::new(shapes), Err(BadLane::Merge { lane: 1 }));
}
