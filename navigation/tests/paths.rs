//! What every implementation of `Paths` does.

#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "the contract is in functions that each implementation calls from a test"
)]

mod common;

use common::{Random, WALKER, block, flat, ground, plain, town};
use worldsim_core::Vec3;
use worldsim_navigation::{
    Agent, Ball, BruteForceCollisions, BuildError, Collisions, Geometry, GridPaths, Navmesh,
    NoPath, Paths,
};

type Build = fn(&Geometry) -> Box<dyn Paths>;

macro_rules! contract {
    ($($test:ident)*) => {
        mod navmesh {
            $(#[test] fn $test() {
                super::$test(|geometry| Box::new(super::navmesh(geometry)));
            })*
        }
        mod grid {
            $(#[test] fn $test() {
                super::$test(|geometry| Box::new(super::grid_paths(geometry)));
            })*
        }
    };
}

contract! {
    open_ground_is_crossed_in_a_straight_line
    a_path_goes_around_a_wall
    a_path_goes_through_a_door
    a_gap_too_narrow_is_closed
    a_closed_yard_cannot_be_left
    the_end_of_a_path_is_known_without_the_path
    a_gap_in_the_ground_is_not_crossed
    a_path_climbs_a_gentle_slope
    a_path_does_not_climb_a_steep_slope
    a_path_climbs_a_low_step_only
    a_path_does_not_go_under_a_low_ceiling
    a_bridge_and_the_ground_below_are_two_places
    a_point_far_from_the_ground_is_refused
    a_point_inside_an_obstacle_is_refused
    a_point_near_a_wall_is_moved_to_walkable_ground
    a_point_that_is_not_finite_is_refused
    a_path_to_the_same_place_stays_there
    nobody_walks_on_an_empty_world
    paths_through_a_town_keep_away_from_the_walls
    the_same_question_gets_the_same_answer
}

fn navmesh(geometry: &Geometry) -> Navmesh {
    Navmesh::new(geometry, &WALKER).expect("a navigation mesh")
}

fn grid_paths(geometry: &Geometry) -> GridPaths {
    GridPaths::new(geometry, &WALKER).expect("a grid")
}

fn at(x: f32, y: f32) -> Vec3 {
    Vec3::new(x, y, 0.0)
}

fn distance(a: Vec3, b: Vec3) -> f32 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

fn length(path: &[Vec3]) -> f32 {
    path.windows(2).map(|ends| distance(ends[0], ends[1])).sum()
}

/// Checks the ends, and that the length is at most 5% over the shortest one.
#[track_caller]
fn assert_path(path: &[Vec3], from: Vec3, to: Vec3, shortest: f32) {
    let (Some(first), Some(last)) = (path.first(), path.last()) else {
        panic!("a path without a point");
    };
    // The grid starts from the middle of a cell.
    assert!(distance(*first, from) < 0.2, "{first:?} is not {from:?}");
    assert!(distance(*last, to) < 0.2, "{last:?} is not {to:?}");
    let length = length(path);
    assert!(
        length > shortest - 0.4 && length < shortest * 1.05 + 0.4,
        "{length} m instead of {shortest} m: {path:?}"
    );
}

/// Checks that a walker of half the radius fits everywhere on the path.
#[track_caller]
fn assert_clear(world: &dyn Collisions, path: &[Vec3]) {
    for ends in path.windows(2) {
        for step in 0..=100_u8 {
            let share = f32::from(step) / 100.0;
            let center = Vec3::new(
                ends[0].x + (ends[1].x - ends[0].x) * share,
                ends[0].y + (ends[1].y - ends[0].y) * share,
                1.0,
            );
            let radius = WALKER.radius / 2.0;
            let contacts = world.contacts(Ball { center, radius });
            assert_eq!(contacts, [], "at {center:?} on {path:?}");
        }
    }
}

fn open_ground_is_crossed_in_a_straight_line(build: Build) {
    // Wider than two tiles of the navigation mesh, on both sides of the origin.
    let paths = build(&plain(75.0, Vec::new()));
    let (from, to) = (at(-73.0, -70.0), at(72.0, 65.0));
    let path = paths.path(from, to).expect("open ground");
    assert_path(&path, from, to, distance(from, to));
    assert_eq!(path.len(), 2, "{path:?}");
}

fn a_path_goes_around_a_wall(build: Build) {
    let geometry = plain(30.0, vec![block([-1.0, -10.0, -1.0], [1.0, 20.0, 3.0])]);
    let (from, to) = (at(-10.0, 0.0), at(10.0, 0.0));
    let path = build(&geometry).path(from, to).expect("a way around");
    // Around the south end, which is the closest, 0.4 m away from its corners.
    let shortest = 2.0 * 9.0_f32.hypot(10.4) + 2.0;
    assert_path(&path, from, to, shortest);
    assert!(path.iter().any(|point| point.y < -10.0), "{path:?}");
    assert_clear(&BruteForceCollisions::new(geometry), &path);
}

fn wall_with_a_gap(from: f32, to: f32) -> Geometry {
    plain(
        20.0,
        vec![
            block([-0.5, -20.0, -1.0], [0.5, from, 3.0]),
            block([-0.5, to, -1.0], [0.5, 20.0, 3.0]),
        ],
    )
}

fn a_path_goes_through_a_door(build: Build) {
    let geometry = wall_with_a_gap(4.0, 6.0);
    let (from, to) = (at(-10.0, 5.0), at(10.0, 5.0));
    let path = build(&geometry).path(from, to).expect("an open door");
    assert_path(&path, from, to, 20.0);
    assert_clear(&BruteForceCollisions::new(geometry), &path);
}

fn a_gap_too_narrow_is_closed(build: Build) {
    let paths = build(&wall_with_a_gap(4.0, 4.6));
    let path = paths.path(at(-10.0, 5.0), at(10.0, 5.0));
    assert_eq!(path, Err(NoPath::Unreachable));
}

fn a_closed_yard_cannot_be_left(build: Build) {
    let paths = build(&plain(
        20.0,
        vec![
            block([-6.0, -6.0, -1.0], [6.0, -5.0, 3.0]),
            block([-6.0, 5.0, -1.0], [6.0, 6.0, 3.0]),
            block([-6.0, -6.0, -1.0], [-5.0, 6.0, 3.0]),
            block([5.0, -6.0, -1.0], [6.0, 6.0, 3.0]),
        ],
    ));
    let path = paths.path(at(0.0, 0.0), at(15.0, 0.0));
    assert_eq!(path, Err(NoPath::Unreachable));
    assert!(paths.path(at(-3.0, 0.0), at(3.0, 0.0)).is_ok());
}

/// In a closed yard, around it, inside its walls and off the ground.
fn the_end_of_a_path_is_known_without_the_path(build: Build) {
    let paths = build(&plain(
        12.0,
        vec![
            block([-6.0, -6.0, -1.0], [6.0, -5.0, 3.0]),
            block([-6.0, 5.0, -1.0], [6.0, 6.0, 3.0]),
            block([-6.0, -6.0, -1.0], [-5.0, 6.0, 3.0]),
            block([5.0, -6.0, -1.0], [6.0, 6.0, 3.0]),
        ],
    ));
    let mut ends = 0;
    for from in [at(0.0, 0.0), at(9.0, 9.0), at(30.0, 0.0)] {
        for x in (-15_i8..=15).step_by(3) {
            for y in (-15_i8..=15).step_by(3) {
                let to = at(f32::from(x) + 0.3, f32::from(y) + 0.3);
                let last = paths.path(from, to).map(|path| path[path.len() - 1]);
                assert_eq!(paths.end(from, to), last, "{from:?} to {to:?}");
                ends += u32::from(last.is_ok());
            }
        }
    }
    assert!(ends > 30, "{ends}");
}

fn a_gap_in_the_ground_is_not_crossed(build: Build) {
    let banks = [
        flat(-20.0, -10.0, -2.0, 10.0, 0.0),
        flat(2.0, -10.0, 20.0, 10.0, 0.0),
    ];
    let bridge = flat(-2.0, 6.0, 2.0, 9.0, 0.0);
    let (from, to) = (at(-10.0, -5.0), at(10.0, -5.0));
    let split = build(&Geometry {
        ground: ground(&banks),
        obstacles: Vec::new(),
    });
    assert_eq!(split.path(from, to), Err(NoPath::Unreachable));
    let joined = build(&Geometry {
        ground: ground(&[banks[0], banks[1], bridge]),
        obstacles: Vec::new(),
    });
    let path = joined.path(from, to).expect("a bridge");
    assert!(path.iter().any(|point| point.y > 5.8), "{path:?}");
}

/// Two floors joined by a slope of 10 m.
fn hill(height: f32) -> Geometry {
    Geometry {
        ground: ground(&[
            flat(-20.0, -5.0, 0.0, 5.0, 0.0),
            [
                Vec3::new(0.0, -5.0, 0.0),
                Vec3::new(10.0, -5.0, height),
                Vec3::new(10.0, 5.0, height),
                Vec3::new(0.0, 5.0, 0.0),
            ],
            flat(10.0, -5.0, 30.0, 5.0, height),
        ]),
        obstacles: Vec::new(),
    }
}

fn a_path_climbs_a_gentle_slope(build: Build) {
    let paths = build(&hill(4.0));
    let (from, to) = (at(-10.0, 0.0), Vec3::new(5.0, 0.0, 2.0));
    let path = paths.path(from, to).expect("a gentle slope");
    assert_path(&path, from, to, distance(from, to));
    let top = Vec3::new(20.0, 0.0, 4.0);
    let path = paths.path(from, top).expect("a gentle slope");
    assert!(distance(path[path.len() - 1], top) < 0.2, "{path:?}");
}

fn a_path_does_not_climb_a_steep_slope(build: Build) {
    let path = build(&hill(14.0)).path(at(-10.0, 0.0), Vec3::new(20.0, 0.0, 14.0));
    assert_eq!(path, Err(NoPath::Unreachable));
}

fn a_path_climbs_a_low_step_only(build: Build) {
    let terrace = |height| Geometry {
        ground: ground(&[
            flat(-20.0, -5.0, 0.0, 5.0, 0.0),
            flat(0.0, -5.0, 20.0, 5.0, height),
        ]),
        obstacles: Vec::new(),
    };
    let from = at(-10.0, 0.0);
    let low = build(&terrace(0.2)).path(from, Vec3::new(10.0, 0.0, 0.2));
    assert!(low.is_ok());
    let high = build(&terrace(1.0)).path(from, Vec3::new(10.0, 0.0, 1.0));
    assert_eq!(high, Err(NoPath::Unreachable));
}

fn a_path_does_not_go_under_a_low_ceiling(build: Build) {
    let ceiling = |bottom| {
        let beam = block([-1.0, -20.0, bottom], [1.0, 20.0, 5.0]);
        plain(20.0, vec![beam])
    };
    let (from, to) = (at(-10.0, 0.0), at(10.0, 0.0));
    let low = build(&ceiling(1.5)).path(from, to);
    assert_eq!(low, Err(NoPath::Unreachable));
    assert!(build(&ceiling(2.5)).path(from, to).is_ok());
}

fn a_bridge_and_the_ground_below_are_two_places(build: Build) {
    // A bridge 5 m up, over the middle of the plain, with one ramp to the south.
    let paths = build(&Geometry {
        ground: ground(&[
            flat(-20.0, -30.0, 20.0, 30.0, 0.0),
            flat(-2.0, -5.0, 2.0, 5.0, 5.0),
            [
                Vec3::new(-2.0, -20.0, 0.0),
                Vec3::new(2.0, -20.0, 0.0),
                Vec3::new(2.0, -5.0, 5.0),
                Vec3::new(-2.0, -5.0, 5.0),
            ],
        ]),
        obstacles: Vec::new(),
    });
    let from = at(-10.0, 0.0);
    let below = paths.path(from, at(0.0, 0.0)).expect("the ground");
    assert_path(&below, from, at(0.0, 0.0), 10.0);
    let deck = Vec3::new(0.0, 0.0, 5.0);
    let above = paths.path(from, deck).expect("a ramp");
    assert!(distance(above[above.len() - 1], deck) < 0.2, "{above:?}");
    // Down to the foot of the ramp, 20 m south, and back up.
    assert!(length(&above) > 35.0, "{above:?}");
}

fn a_point_far_from_the_ground_is_refused(build: Build) {
    let paths = build(&plain(20.0, Vec::new()));
    let here = at(0.0, 0.0);
    for far in [
        at(25.0, 0.0),
        at(1e6, 1e6),
        Vec3::new(0.0, 0.0, 3.0),
        Vec3::new(0.0, 0.0, -3.0),
    ] {
        assert_eq!(paths.path(far, here), Err(NoPath::StartOffGround));
        assert_eq!(paths.path(here, far), Err(NoPath::EndOffGround));
    }
}

fn a_point_inside_an_obstacle_is_refused(build: Build) {
    let paths = build(&plain(
        20.0,
        vec![block([-5.0, -5.0, -1.0], [5.0, 5.0, 9.0])],
    ));
    let path = paths.path(at(0.0, 0.0), at(10.0, 0.0));
    assert_eq!(path, Err(NoPath::StartOffGround));
    let roof = paths.path(at(10.0, 0.0), Vec3::new(0.0, 0.0, 9.0));
    assert_eq!(roof, Err(NoPath::EndOffGround));
}

fn a_point_near_a_wall_is_moved_to_walkable_ground(build: Build) {
    let geometry = plain(20.0, vec![block([0.0, -20.0, -1.0], [5.0, 20.0, 9.0])]);
    let path = build(&geometry)
        .path(at(-0.05, 0.0), at(-10.0, 0.0))
        .expect("next to the wall");
    assert!((path[0].x + 0.4).abs() < 0.3, "{path:?}");
    assert_clear(&BruteForceCollisions::new(geometry), &path);
}

fn a_point_that_is_not_finite_is_refused(build: Build) {
    let paths = build(&plain(20.0, Vec::new()));
    let here = at(0.0, 0.0);
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for point in [at(bad, 0.0), at(0.0, bad), Vec3::new(0.0, 0.0, bad)] {
            assert_eq!(paths.path(point, here), Err(NoPath::StartOffGround));
            assert_eq!(paths.path(here, point), Err(NoPath::EndOffGround));
        }
    }
    let huge = at(f32::MAX, f32::MIN);
    assert_eq!(paths.path(huge, here), Err(NoPath::StartOffGround));
}

fn a_path_to_the_same_place_stays_there(build: Build) {
    let path = build(&plain(20.0, Vec::new()))
        .path(at(3.0, 4.0), at(3.0, 4.0))
        .expect("already there");
    assert_eq!(path.len(), 1, "{path:?}");
    assert!(distance(path[0], at(3.0, 4.0)) < 0.2, "{path:?}");
}

fn nobody_walks_on_an_empty_world(build: Build) {
    let path = build(&Geometry::default()).path(at(0.0, 0.0), at(1.0, 0.0));
    assert_eq!(path, Err(NoPath::StartOffGround));
}

fn paths_through_a_town_keep_away_from_the_walls(build: Build) {
    let mut random = Random(3);
    let mut found = 0;
    for _ in 0..5 {
        let town = town(&mut random);
        let paths = build(&town);
        let world = BruteForceCollisions::new(town);
        for _ in 0..15 {
            let mut point = || at(random.between(-15.0, 15.0), random.between(-15.0, 15.0));
            let (from, to) = (point(), point());
            if let Ok(path) = paths.path(from, to) {
                assert!(distance(path[0], from) <= 1.1, "{path:?}");
                assert!(distance(path[path.len() - 1], to) <= 1.1, "{path:?}");
                assert_clear(&world, &path);
                found += 1;
            }
        }
    }
    assert!(found > 30, "{found} paths");
}

fn the_same_question_gets_the_same_answer(build: Build) {
    let geometry = town(&mut Random(11));
    let (first, second) = (build(&geometry), build(&geometry));
    let mut random = Random(12);
    for _ in 0..15 {
        let mut point = || at(random.between(-15.0, 15.0), random.between(-15.0, 15.0));
        let (from, to) = (point(), point());
        assert_eq!(first.path(from, to), second.path(from, to));
        assert_eq!(first.path(from, to), first.path(from, to));
    }
}

#[test]
fn both_implementations_agree_on_random_towns() {
    let mut random = Random(5);
    let (mut found, mut refused) = (0, 0);
    let mut worst = 0.0_f32;
    for _ in 0..12 {
        let town = town(&mut random);
        let mesh = navmesh(&town);
        let grid = grid_paths(&town);
        for _ in 0..30 {
            // In the middle of a cell of the town, so never next to a wall.
            let mut point = || {
                let mut pick = || f32::from(random.below(8)) * 4.0 - 14.0;
                at(pick(), pick())
            };
            let (from, to) = (point(), point());
            match (mesh.path(from, to), grid.path(from, to)) {
                (Ok(fast), Ok(slow)) => {
                    let (fast, slow) = (length(&fast), length(&slow));
                    worst = worst.max((fast - 0.4) / slow.max(1.0));
                    found += 1;
                }
                (fast, slow) => {
                    assert_eq!(fast.err(), slow.err(), "{from:?} {to:?}");
                    refused += 1;
                }
            }
        }
    }
    assert!(
        found > 50 && refused > 50,
        "{found} found, {refused} refused"
    );
    assert!(worst < 1.25, "{worst} times the length on the grid");
}

#[test]
fn an_agent_that_makes_no_sense_is_refused() {
    let geometry = plain(20.0, Vec::new());
    for agent in [
        Agent {
            radius: 0.0,
            ..WALKER
        },
        Agent {
            radius: f32::NAN,
            ..WALKER
        },
        Agent {
            height: -1.0,
            ..WALKER
        },
        Agent {
            height: f32::INFINITY,
            ..WALKER
        },
        Agent {
            step: 5.0,
            ..WALKER
        },
        Agent {
            slope: 2.0,
            ..WALKER
        },
    ] {
        assert_eq!(
            Navmesh::new(&geometry, &agent).err(),
            Some(BuildError::Agent)
        );
        assert_eq!(
            GridPaths::new(&geometry, &agent).err(),
            Some(BuildError::Agent)
        );
    }
}
