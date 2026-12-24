//! A walker never ends inside an obstacle or off the ground, and never goes through either.

mod common;

use common::{Block, Random, geometry, walker};
use worldsim_core::Vec3;
use worldsim_navigation::{Collisions, RapierCollisions};
use worldsim_zone_server::{Body, walk};

/// How much closer than its radius a walker may come to a wall, in meters.
const SLACK: f32 = 2e-3;

fn collisions(ground: &[[f32; 4]], blocks: &[Block]) -> RapierCollisions {
    RapierCollisions::new(&geometry(ground, blocks))
}

fn assert_clear(blocks: &[Block], body: Body, at: Vec3, when: &str) {
    for (number, block) in blocks.iter().enumerate() {
        let distance = block.distance(at);
        assert!(
            distance >= body.radius() - SLACK,
            "{when}: {at:?} is {distance} m from block {number} {block:?}"
        );
    }
}

fn steer(world: &dyn Collisions, body: Body, from: Vec3, way: (f32, f32), ticks: u16) -> Vec3 {
    (0..ticks).fold(from, |at, _| walk(world, body, at, way.0, way.1))
}

#[test]
fn thousands_of_walks_among_blocks_never_end_inside_one() {
    let mut random = Random(7);
    let body = walker();
    let mut walks = 0;
    let mut ticks_against_a_wall = 0;
    for town in 0..40 {
        let blocks: Vec<Block> = (0..25)
            .map(|_| {
                Block::new(
                    (random.between(-18.0, 18.0), random.between(-18.0, 18.0)),
                    (random.between(0.05, 2.5), random.between(0.05, 2.5)),
                    random.between(0.0, std::f32::consts::PI),
                )
            })
            .collect();
        let world = collisions(&[[-20.0, -20.0, 20.0, 20.0]], &blocks);
        for walker_number in 0..50 {
            let mut at = loop {
                let spot = Vec3::new(
                    random.between(-19.0, 19.0),
                    random.between(-19.0, 19.0),
                    0.0,
                );
                if blocks
                    .iter()
                    .all(|b| b.distance(spot) > body.radius() + 0.01)
                {
                    break spot;
                }
            };
            // From a slow stroll to faster than any car in a city.
            let stride = [0.01, 0.07, 0.2, 0.39, 1.3, 5.0][usize::from(random.below(6))];
            let mut way = random.direction();
            walks += 1;
            for tick in 0..30 {
                if random.below(10) == 0 {
                    way = random.direction();
                }
                let from = at;
                at = walk(&world, body, from, way.0 * stride, way.1 * stride);
                let when =
                    format!("town {town} walker {walker_number} tick {tick} stride {stride}");
                assert_clear(&blocks, body, at, &when);
                assert!(
                    at.x.abs() <= 20.0 + SLACK && at.y.abs() <= 20.0 + SLACK,
                    "{when}: left the ground {at:?}"
                );
                assert!(at.z.abs() < 1e-3, "{when}: left the ground {at:?}");
                let moved = (at.x - from.x).hypot(at.y - from.y);
                assert!(moved <= stride + 0.01, "{when}: moved {moved}");
                // Over one radius, the straight way is close to the way walked.
                if stride < body.radius() {
                    for block in &blocks {
                        assert!(!block.crossed(from, at), "{when}: through {block:?}");
                    }
                }
                ticks_against_a_wall += u32::from(moved < stride * 0.9);
            }
        }
    }
    assert_eq!(walks, 2000);
    assert!(
        ticks_against_a_wall > 3000,
        "the walks met few walls: {ticks_against_a_wall}"
    );
}

#[test]
fn nobody_leaves_a_room_with_thin_walls_at_any_speed() {
    let mut random = Random(11);
    let body = walker();
    for room in 0..8 {
        let angle = random.between(0.0, std::f32::consts::FRAC_PI_2);
        let (sin, cos) = angle.sin_cos();
        let wall = |x: f32, y: f32, half: (f32, f32)| {
            Block::new((x * cos - y * sin, x * sin + y * cos), half, angle)
        };
        let blocks = [
            wall(3.0, 0.0, (0.01, 3.01)),
            wall(-3.0, 0.0, (0.01, 3.01)),
            wall(0.0, 3.0, (3.01, 0.01)),
            wall(0.0, -3.0, (3.01, 0.01)),
        ];
        let world = collisions(&[[-30.0, -30.0, 30.0, 30.0]], &blocks);
        for stride in [0.05, 0.39, 1.0, 5.0, 100.0] {
            let mut at = Vec3::default();
            let mut way = random.direction();
            for tick in 0..if stride < 1.0 { 200 } else { 30 } {
                if random.below(8) == 0 {
                    way = random.direction();
                }
                at = walk(&world, body, at, way.0 * stride, way.1 * stride);
                let (x, y) = (at.x * cos + at.y * sin, at.y * cos - at.x * sin);
                assert!(
                    x.abs() < 2.6 && y.abs() < 2.6,
                    "room {room} stride {stride} tick {tick}: out at {at:?}"
                );
            }
        }
    }
}

#[test]
fn a_river_stops_a_walker_as_a_wall_does() {
    let mut random = Random(3);
    let body = walker();
    // Two banks, with 0.5 m and then 6 m of water between them.
    for width in [0.5, 6.0] {
        let world = collisions(
            &[[-20.0, -20.0, 2.0, 20.0], [2.0 + width, -20.0, 30.0, 20.0]],
            &[],
        );
        for stride in [0.05, 0.3, 1.0, 7.0] {
            let mut at = Vec3::default();
            let mut way = (1.0, 0.0);
            let mut eastmost = 0.0_f32;
            for tick in 0..400 {
                if random.below(12) == 0 {
                    way = random.direction();
                }
                at = walk(&world, body, at, way.0 * stride, way.1 * stride);
                eastmost = eastmost.max(at.x);
                assert!(
                    at.x <= 2.001 && at.x >= -20.001 && at.y.abs() <= 20.001,
                    "width {width} stride {stride} tick {tick}: off the ground at {at:?}"
                );
            }
            assert!(
                eastmost > 1.5,
                "stride {stride} never came to the water: {eastmost}"
            );
        }
    }
}

#[test]
fn a_walker_slides_along_a_wall_and_a_bank() {
    let body = walker();
    let wall = [Block::new((5.0, 0.0), (1.0, 40.0), 0.0)];
    let cases = [
        (
            "a wall",
            collisions(&[[-50.0, -50.0, 50.0, 50.0]], &wall),
            3.6,
        ),
        (
            "a river",
            collisions(&[[-50.0, -50.0, 3.0, 50.0]], &[]),
            3.0,
        ),
    ];
    for (what, world, edge) in cases {
        for degrees in [5.0_f32, 30.0, 45.0, 60.0, 80.0] {
            let (sin, cos) = degrees.to_radians().sin_cos();
            let from = Vec3::new(edge - 0.5, 0.0, 0.0);
            let at = steer(&world, body, from, (cos * 0.2, sin * 0.2), 50);
            // The part of the way along the edge is 10 m times the sine.
            assert!(
                at.y > 10.0 * sin - 0.6,
                "{what} at {degrees} degrees: only {} of {}",
                at.y,
                10.0 * sin
            );
            assert!(at.x > edge - 0.25 && at.x <= edge + SLACK, "{what}: {at:?}");
        }
    }
}

#[test]
fn a_walker_slides_along_a_slanted_wall() {
    let body = walker();
    let angle = 0.6_f32;
    let (sin, cos) = angle.sin_cos();
    let wall = [Block::new((0.0, 0.0), (40.0, 0.5), angle)];
    let world = collisions(&[[-50.0, -50.0, 50.0, 50.0]], &wall);
    let from = Vec3::new(sin * 1.2, -cos * 1.2, 0.0);
    // Due north, so into the wall at a slant: what is left goes along it.
    let at = steer(&world, body, from, (0.0, 0.2), 50);
    let along = (at.x - from.x) * cos + (at.y - from.y) * sin;
    assert!(along > 10.0 * sin - 0.8, "only {along} of {}", 10.0 * sin);
    assert_clear(&wall, body, at, "slanted");
}

#[test]
fn a_walker_stops_in_a_corner_and_can_leave_it() {
    let body = walker();
    let corner = [
        Block::new((3.0, 0.0), (0.5, 3.0), 0.0),
        Block::new((0.0, 3.0), (3.0, 0.5), 0.0),
    ];
    let world = collisions(&[[-30.0, -30.0, 30.0, 30.0]], &corner);
    let stuck = steer(&world, body, Vec3::default(), (0.15, 0.15), 60);
    assert!(
        (stuck.x - 2.1).abs() < 0.05 && (stuck.y - 2.1).abs() < 0.05,
        "{stuck:?}"
    );
    assert_eq!(
        walk(&world, body, stuck, 0.2, 0.2),
        walk(&world, body, stuck, 0.2, 0.2)
    );
    let out = steer(&world, body, stuck, (-0.15, -0.15), 10);
    assert!(out.x < 0.7 && out.y < 0.7, "{out:?}");
}

#[test]
fn a_walker_takes_a_passage_that_is_just_wide_enough() {
    let body = walker();
    for (angle, width, passes) in [
        (0.0, 0.85, true),
        (0.7, 0.85, true),
        (2.3, 0.85, true),
        (0.0, 0.75, false),
    ] {
        let (sin, cos) = f32::sin_cos(angle);
        let side = width / 2.0 + 1.0;
        let walls = [
            Block::new((-sin * side, cos * side), (3.0, 1.0), angle),
            Block::new((sin * side, -cos * side), (3.0, 1.0), angle),
        ];
        let world = collisions(&[[-30.0, -30.0, 30.0, 30.0]], &walls);
        // From 5 m before the middle, a little off the axis, toward 5 m past it.
        let from = Vec3::new(-cos * 5.0 - sin * 0.02, -sin * 5.0 + cos * 0.02, 0.0);
        let at = steer(&world, body, from, (cos * 0.2, sin * 0.2), 60);
        let along = at.x * cos + at.y * sin;
        assert_eq!(
            along > 5.0,
            passes,
            "angle {angle} width {width}: got to {along}"
        );
        assert_clear(&walls, body, at, "passage");
    }
}

#[test]
fn a_walker_crosses_the_seams_of_the_ground_far_from_the_origin() {
    let body = walker();
    let (west, south) = (7700.0, -7700.0);
    let world = collisions(
        &[
            [west, south, west + 10.0, south + 20.0],
            [west + 10.0, south, west + 20.0, south + 20.0],
        ],
        &[Block::new((west + 15.0, south + 10.0), (1.0, 1.0), 0.0)],
    );
    let from = Vec3::new(west + 0.5, south + 0.5, 0.0);
    // Along the diagonal that splits each rectangle, then across the edge that joins them.
    let diagonal = steer(&world, body, from, (0.1, 0.2), 90);
    assert!(diagonal.y - from.y > 17.9, "stopped at {diagonal:?}");
    let across = steer(&world, body, from, (0.2, 0.0), 90);
    assert!(across.x - from.x > 17.9, "stopped at {across:?}");
    let into = steer(
        &world,
        body,
        Vec3::new(west + 2.0, south + 10.0, 0.0),
        (0.2, 0.0),
        90,
    );
    assert!((into.x - (west + 14.0 - 0.4)).abs() < 0.02, "{into:?}");
}
