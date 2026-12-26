//! What every implementation of `Collisions` does.

#![expect(
    clippy::expect_used,
    reason = "the contract is in functions that each implementation calls from a test"
)]

mod common;

use common::{Random, block, cubes, flat, ground, plain, town};
use worldsim_core::Vec3;
use worldsim_navigation::{
    Ball, BruteForceCollisions, Collisions, Contact, Geometry, Hit, RapierCollisions,
};

type Build = fn(Geometry) -> Box<dyn Collisions>;

macro_rules! contract {
    ($($test:ident)*) => {
        mod rapier {
            $(#[test] fn $test() {
                super::$test(|geometry| Box::new(super::RapierCollisions::new(&geometry)));
            })*
        }
        mod brute_force {
            $(#[test] fn $test() {
                super::$test(|geometry| Box::new(super::BruteForceCollisions::new(geometry)));
            })*
        }
    };
}

contract! {
    a_wall_stops_a_ray
    a_ray_passes_beside_and_above_a_wall
    a_ray_ends_where_it_is_told
    a_ray_stops_at_the_nearest_wall
    a_ray_from_inside_stops_at_the_wall
    the_ground_stops_a_ray
    no_ray_slips_between_two_triangles
    a_ray_without_a_length_hits_nothing
    a_ball_touches_a_wall
    a_ball_touches_a_corner
    a_ball_inside_an_obstacle_is_pushed_out
    a_ball_deep_inside_a_tower_is_pushed_out
    a_ball_under_a_bridge_touches_nothing
    a_ball_in_a_courtyard_touches_nothing
    a_ball_above_a_roof_touches_nothing
    a_ball_in_a_hollow_touches_nothing
    a_ball_inside_two_obstacles_is_pushed_out_of_both
    every_triangle_belongs_to_its_obstacle
    contacts_follow_the_order_of_the_geometry
    a_ball_that_makes_no_sense_touches_nothing
    a_part_answers_as_the_whole_about_what_is_inside_it
    an_empty_world_has_nothing_to_hit
}

fn near(a: Vec3, b: Vec3) -> bool {
    (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3 && (a.z - b.z).abs() < 1e-3
}

fn assert_hit(hit: Option<Hit>, point: Vec3, normal: Vec3, distance: f32) {
    let hit = hit.expect("a hit");
    assert!(near(hit.point, point), "{hit:?}");
    assert!(near(hit.normal, normal), "{hit:?}");
    assert!((hit.distance - distance).abs() < 1e-3, "{hit:?}");
}

fn assert_contact(contact: Contact, obstacle: usize, point: Vec3, normal: Vec3, depth: f32) {
    assert_eq!(contact.obstacle, obstacle);
    assert!(near(contact.point, point), "{contact:?}");
    assert!(near(contact.normal, normal), "{contact:?}");
    assert!((contact.depth - depth).abs() < 1e-3, "{contact:?}");
}

/// A wall 3 m high, from 10 to 11 m east, and from 5 m south to 5 m north.
fn wall() -> Geometry {
    plain(50.0, vec![block([10.0, -5.0, -1.0], [11.0, 5.0, 3.0])])
}

const WEST: Vec3 = Vec3::new(-1.0, 0.0, 0.0);
const EAST: Vec3 = Vec3::new(1.0, 0.0, 0.0);
const UP: Vec3 = Vec3::new(0.0, 0.0, 1.0);

fn a_wall_stops_a_ray(build: Build) {
    let world = build(wall());
    let hit = world.first_hit(Vec3::new(0.0, 1.0, 1.5), Vec3::new(20.0, 1.0, 1.5));
    assert_hit(hit, Vec3::new(10.0, 1.0, 1.5), WEST, 10.0);
    let back = world.first_hit(Vec3::new(20.0, 1.0, 1.5), Vec3::new(0.0, 1.0, 1.5));
    assert_hit(back, Vec3::new(11.0, 1.0, 1.5), EAST, 9.0);
}

fn a_ray_passes_beside_and_above_a_wall(build: Build) {
    let world = build(wall());
    let beside = world.first_hit(Vec3::new(0.0, 5.1, 1.5), Vec3::new(20.0, 5.1, 1.5));
    assert_eq!(beside, None);
    let above = world.first_hit(Vec3::new(0.0, 0.0, 3.1), Vec3::new(20.0, 0.0, 3.1));
    assert_eq!(above, None);
}

fn a_ray_ends_where_it_is_told(build: Build) {
    let world = build(wall());
    let from = Vec3::new(0.0, 0.0, 1.5);
    assert_eq!(world.first_hit(from, Vec3::new(9.9, 0.0, 1.5)), None);
    assert!(world.first_hit(from, Vec3::new(10.1, 0.0, 1.5)).is_some());
    assert_eq!(world.first_hit(from, Vec3::new(-20.0, 0.0, 1.5)), None);
}

fn a_ray_stops_at_the_nearest_wall(build: Build) {
    let world = build(plain(
        50.0,
        vec![
            block([20.0, -5.0, -1.0], [21.0, 5.0, 3.0]),
            block([10.0, -5.0, -1.0], [11.0, 5.0, 3.0]),
        ],
    ));
    let hit = world.first_hit(Vec3::new(0.0, 1.0, 1.5), Vec3::new(40.0, 1.0, 1.5));
    assert_hit(hit, Vec3::new(10.0, 1.0, 1.5), WEST, 10.0);
}

fn a_ray_from_inside_stops_at_the_wall(build: Build) {
    let world = build(wall());
    let hit = world.first_hit(Vec3::new(10.4, 1.0, 1.5), Vec3::new(20.0, 1.0, 1.5));
    assert_hit(hit, Vec3::new(11.0, 1.0, 1.5), WEST, 0.6);
}

fn the_ground_stops_a_ray(build: Build) {
    let world = build(wall());
    let hit = world.first_hit(Vec3::new(1.0, 2.0, 5.0), Vec3::new(1.0, 2.0, -5.0));
    assert_hit(hit, Vec3::new(1.0, 2.0, 0.0), UP, 5.0);
}

/// Aims at the corners and at the diagonal of each face, where triangles meet, far from the origin.
fn no_ray_slips_between_two_triangles(build: Build) {
    let mut random = Random(1);
    for _ in 0..40 {
        let (x, y) = (random.between(-2e4, 2e4), random.between(-2e4, 2e4));
        let (width, height) = (random.between(3.0, 30.0), random.between(3.0, 30.0));
        let world = build(Geometry {
            ground: ground(&[]),
            obstacles: vec![block([x, y, 0.0], [x + width, y + width, height])],
        });
        for i in 1_u8..50 {
            let share = f32::from(i) / 50.0;
            for share_up in [share, 1.0 - share] {
                let target = Vec3::new(x, y + width * share, height * share_up);
                let from = Vec3::new(x - 7.0, y + random.between(-9.0, 9.0), 1.7);
                let to = Vec3::new(
                    2.0 * target.x - from.x,
                    2.0 * target.y - from.y,
                    2.0 * target.z - from.z,
                );
                let hit = world.first_hit(from, to).expect("the wall is in the way");
                assert!((hit.point.x - x).abs() < 0.02, "{hit:?} is behind {x}");
            }
        }
    }
}

fn a_ray_without_a_length_hits_nothing(build: Build) {
    let world = build(wall());
    let here = Vec3::new(10.0, 0.0, 1.0);
    assert_eq!(world.first_hit(here, here), None);
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX] {
        for point in [
            Vec3::new(bad, 0.0, 1.0),
            Vec3::new(0.0, bad, 1.0),
            Vec3::new(0.0, 0.0, bad),
        ] {
            assert_eq!(world.first_hit(here, point), None);
            assert_eq!(world.first_hit(point, here), None);
            assert_eq!(world.first_hit(point, point), None);
        }
    }
}

fn ball(x: f32, y: f32, z: f32) -> Ball {
    Ball {
        center: Vec3::new(x, y, z),
        radius: 0.5,
    }
}

fn a_ball_touches_a_wall(build: Build) {
    let world = build(wall());
    assert_eq!(world.contacts(ball(9.4, 0.0, 1.0)), []);
    let contacts = world.contacts(ball(9.6, 0.0, 1.0));
    assert_eq!(contacts.len(), 1);
    assert_contact(contacts[0], 0, Vec3::new(10.0, 0.0, 1.0), WEST, 0.1);
}

fn a_ball_touches_a_corner(build: Build) {
    let world = build(wall());
    assert_eq!(world.contacts(ball(9.6, 5.4, 1.0)), []);
    let contacts = world.contacts(ball(9.7, 5.3, 1.0));
    assert_eq!(contacts.len(), 1);
    let diagonal = std::f32::consts::FRAC_1_SQRT_2;
    assert_contact(
        contacts[0],
        0,
        Vec3::new(10.0, 5.0, 1.0),
        Vec3::new(-diagonal, diagonal, 0.0),
        0.5 - 0.3 * std::f32::consts::SQRT_2,
    );
}

fn a_ball_inside_an_obstacle_is_pushed_out(build: Build) {
    let world = build(plain(
        50.0,
        vec![block([10.0, 10.0, -9.0], [20.0, 20.0, 9.0])],
    ));
    let contacts = world.contacts(ball(10.2, 15.0, 0.0));
    assert_eq!(contacts.len(), 1);
    assert_contact(contacts[0], 0, Vec3::new(10.0, 15.0, 0.0), WEST, 0.7);
    // Deep inside, no surface is within the radius.
    let contacts = world.contacts(ball(13.0, 15.0, 0.0));
    assert_eq!(contacts.len(), 1);
    assert_contact(contacts[0], 0, Vec3::new(10.0, 15.0, 0.0), WEST, 3.5);
    // The center is on the surface.
    let contacts = world.contacts(ball(10.0, 15.0, 0.0));
    assert_eq!(contacts.len(), 1);
    assert_contact(contacts[0], 0, Vec3::new(10.0, 15.0, 0.0), WEST, 0.5);
}

/// 6 m wide and 60 m high, with its south-west corner at the origin.
fn tall([x, y, z]: [f32; 3]) -> Vec3 {
    Vec3::new(x, y, z * 10.0)
}

fn metric([x, y, z]: [f32; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

fn a_ball_deep_inside_a_tower_is_pushed_out(build: Build) {
    let world = build(plain(50.0, vec![cubes(|_| true, tall)]));
    // Under the inside of a triangle, under an edge, under a corner of the roof, and next to it.
    for (x, y) in [(2.3, 2.6), (2.5, 2.5), (2.0, 2.4), (2.0, 3.0), (2.0, 3.001)] {
        for z in [5.0, 20.0, 31.7, 50.0] {
            let contacts = world.contacts(ball(x, y, z));
            assert_eq!(contacts.len(), 1, "{x} {y} {z}");
            assert_contact(contacts[0], 0, Vec3::new(0.0, y, z), WEST, 0.5 + x);
        }
    }
}

fn a_ball_under_a_bridge_touches_nothing(build: Build) {
    // Two pillars, one cube wide, and a deck on top.
    let bridge = cubes(|[x, _, z]| x == 0 || x == 5 || z == 5, metric);
    let world = build(plain(50.0, vec![bridge]));
    for (x, y) in [(2.3, 2.6), (2.5, 2.5), (3.0, 3.0), (3.0, 2.2)] {
        assert_eq!(world.contacts(ball(x, y, 1.0)), [], "{x} {y}");
        assert_eq!(world.contacts(ball(x, y, 6.6)), [], "{x} {y}");
        let contacts = world.contacts(ball(x, y, 4.7));
        assert_eq!(contacts.len(), 1, "{x} {y}");
        let down = Vec3::new(0.0, 0.0, -1.0);
        assert_contact(contacts[0], 0, Vec3::new(x, y, 5.0), down, 0.2);
    }
    // In a pillar, with the deck above.
    let contacts = world.contacts(ball(0.3, 2.6, 2.4));
    assert_eq!(contacts.len(), 1);
    assert_contact(contacts[0], 0, Vec3::new(0.0, 2.6, 2.4), WEST, 0.8);
}

fn a_ball_in_a_courtyard_touches_nothing(build: Build) {
    let yard = |[x, y, _]: [i8; 3]| !((1..5).contains(&x) && (1..5).contains(&y));
    let world = build(plain(50.0, vec![cubes(yard, tall)]));
    for (x, y) in [(2.3, 2.6), (3.0, 3.0), (4.0, 2.0)] {
        assert_eq!(world.contacts(ball(x, y, 1.0)), [], "{x} {y}");
    }
    let contacts = world.contacts(ball(1.3, 2.6, 25.0));
    assert_eq!(contacts.len(), 1);
    assert_contact(contacts[0], 0, Vec3::new(1.0, 2.6, 25.0), EAST, 0.2);
    let contacts = world.contacts(ball(0.8, 2.6, 25.0));
    assert_eq!(contacts.len(), 1);
    assert_contact(contacts[0], 0, Vec3::new(1.0, 2.6, 25.0), EAST, 0.7);
}

fn a_ball_above_a_roof_touches_nothing(build: Build) {
    let world = build(plain(50.0, vec![cubes(|_| true, metric)]));
    for (x, y) in [(2.3, 2.6), (2.5, 2.5), (3.0, 3.0)] {
        assert_eq!(world.contacts(ball(x, y, 6.6)), [], "{x} {y}");
        let contacts = world.contacts(ball(x, y, 6.4));
        assert_eq!(contacts.len(), 1, "{x} {y}");
        assert_contact(contacts[0], 0, Vec3::new(x, y, 6.0), UP, 0.1);
    }
}

fn a_ball_in_a_hollow_touches_nothing(build: Build) {
    let shell = |cell: [i8; 3]| cell.iter().any(|&i| i == 0 || i == 5);
    let world = build(plain(50.0, vec![cubes(shell, metric)]));
    for (x, y) in [(2.3, 2.6), (3.0, 3.0)] {
        assert_eq!(world.contacts(ball(x, y, 3.0)), [], "{x} {y}");
        let contacts = world.contacts(ball(x, y, 0.8));
        assert_eq!(contacts.len(), 1, "{x} {y}");
        assert_contact(contacts[0], 0, Vec3::new(x, y, 1.0), UP, 0.7);
    }
}

fn a_ball_inside_two_obstacles_is_pushed_out_of_both(build: Build) {
    let world = build(plain(
        50.0,
        vec![
            block([0.0, 0.0, 0.0], [9.0, 9.0, 40.0]),
            block([2.0, -20.0, 0.0], [20.0, 20.0, 9.0]),
        ],
    ));
    let contacts = world.contacts(ball(3.0, 4.3, 4.5));
    assert_eq!(contacts.len(), 2);
    assert_contact(contacts[0], 0, Vec3::new(0.0, 4.3, 4.5), WEST, 3.5);
    assert_contact(contacts[1], 1, Vec3::new(2.0, 4.3, 4.5), WEST, 1.5);
}

fn every_triangle_belongs_to_its_obstacle(build: Build) {
    let geometry = plain(
        50.0,
        vec![
            block([-20.0, 0.0, 5.0], [-16.0, 4.0, 9.0]),
            block([0.0, 0.0, 5.0], [4.0, 4.0, 9.0]),
            block([20.0, 0.0, 5.0], [24.0, 4.0, 9.0]),
        ],
    );
    let world = build(geometry.clone());
    for (obstacle, solid) in geometry.obstacles.iter().enumerate() {
        let vertices = solid.mesh().vertices();
        for triangle in solid.mesh().triangles() {
            let [a, b, c] = triangle.map(|vertex| vertices[vertex as usize]);
            let center = Vec3::new(
                (a.x + b.x + c.x) / 3.0,
                (a.y + b.y + c.y) / 3.0,
                (a.z + b.z + c.z) / 3.0,
            );
            let ball = Ball {
                center,
                radius: 0.1,
            };
            let touched: Vec<_> = world.contacts(ball).iter().map(|c| c.obstacle).collect();
            assert_eq!(touched, [obstacle], "at {center:?}");
        }
    }
}

fn contacts_follow_the_order_of_the_geometry(build: Build) {
    let world = build(plain(
        50.0,
        vec![
            block([0.3, -9.0, -1.0], [1.0, 9.0, 3.0]),
            block([30.0, 30.0, -1.0], [31.0, 31.0, 3.0]),
            block([-1.0, -9.0, -1.0], [-0.2, 9.0, 3.0]),
        ],
    ));
    let contacts = world.contacts(ball(0.0, 0.0, 1.0));
    assert_eq!(contacts.len(), 2);
    assert_contact(contacts[0], 0, Vec3::new(0.3, 0.0, 1.0), WEST, 0.2);
    assert_contact(contacts[1], 2, Vec3::new(-0.2, 0.0, 1.0), EAST, 0.3);
}

fn a_ball_that_makes_no_sense_touches_nothing(build: Build) {
    let world = build(wall());
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(world.contacts(ball(bad, 0.0, 1.0)), []);
        assert_eq!(world.contacts(ball(10.0, 0.0, bad)), []);
        let center = Vec3::new(10.0, 0.0, 1.0);
        let radius = bad;
        assert_eq!(world.contacts(Ball { center, radius }), []);
    }
    let center = Vec3::new(10.0, 0.0, 1.0);
    let radius = -1.0;
    assert_eq!(world.contacts(Ball { center, radius }), []);
}

fn an_empty_world_has_nothing_to_hit(build: Build) {
    let world = build(Geometry::default());
    let hit = world.first_hit(Vec3::new(0.0, 0.0, 1.0), Vec3::new(9.0, 0.0, -1.0));
    assert_eq!(hit, None);
    assert_eq!(world.contacts(ball(0.0, 0.0, 0.0)), []);
}

/// Towns with floors overhead, a tower and a courtyard, seen from inside and outside of them.
fn a_part_answers_as_the_whole_about_what_is_inside_it(build: Build) {
    let mut random = Random(31);
    let (mut hits, mut contacts, mut held) = (0, 0, 0);
    for _ in 0..2 {
        let mut geometry = town(&mut random);
        geometry.obstacles.extend([
            cubes(|[x, _, z]| x == 0 || x == 5 || z == 5, metric),
            cubes(|[x, y, _]| x == 0 || x == 5 || y == 0 || y == 5, tall),
            cubes(|_| true, |[x, y, z]| Vec3::new(x - 9.0, y - 9.0, z * 7.0)),
        ]);
        let world = build(geometry);
        for _ in 0..60 {
            let whole = Ball {
                center: Vec3::new(
                    random.between(-17.0, 17.0),
                    random.between(-17.0, 17.0),
                    random.between(-0.5, 9.0),
                ),
                radius: random.between(0.5, 4.0),
            };
            let corner = |radius: f32| {
                let center = whole.center;
                Vec3::new(center.x + radius, center.y + radius, center.z + radius)
            };
            let part = world.part(corner(-whole.radius), corner(whole.radius));
            for _ in 0..12 {
                // Half the radius along each axis stays inside, and leaves room for a ball.
                let half = whole.radius / 2.0;
                let mut point = || {
                    Vec3::new(
                        whole.center.x + random.between(-half, half),
                        whole.center.y + random.between(-half, half),
                        whole.center.z + random.between(-half, half),
                    )
                };
                let (from, to) = (point(), point());
                let hit = world.first_hit(from, to);
                let part_hit = part.first_hit(from, to);
                // Two walls at the same place: rounding decides which one comes first.
                let same = match (part_hit, hit) {
                    (Some(a), Some(b)) => near(a.point, b.point),
                    (a, b) => a == b,
                };
                assert!(same, "{from:?} {to:?} in {whole:?}: {part_hit:?} {hit:?}");
                hits += u32::from(hit.is_some());
                let ball = Ball {
                    center: from,
                    radius: whole.radius * random.between(0.01, 0.13),
                };
                let touched = world.contacts(ball);
                assert_eq!(part.contacts(ball), touched, "{ball:?} in {whole:?}");
                contacts += touched.len();
                held += touched.iter().filter(|c| c.depth > ball.radius).count();
                assert_eq!(
                    part.part(corner(-0.1), corner(0.1)).contacts(ball),
                    touched,
                    "a part of a part"
                );
            }
        }
    }
    assert!(
        hits > 150 && contacts > 150 && held > 100,
        "{hits} hits, {contacts} contacts, {held} held"
    );
    // A box that makes no sense holds nothing, and asking about it does no harm.
    let world = build(wall());
    let nowhere = Vec3::new(f32::NAN, 0.0, 1.0);
    let part = world.part(nowhere, nowhere);
    assert_eq!(part.contacts(ball(f32::NAN, 0.0, 1.0)), []);
}

/// Whether a ray passes so close to an edge that moving it by 5 mm changes what it hits. Rounding
/// decides then, and both answers are right.
fn grazes(world: &dyn Collisions, from: Vec3, to: Vec3) -> bool {
    let distances = [(0.005, 0.0), (-0.005, 0.0), (0.0, 0.005), (0.0, -0.005)].map(|(x, y)| {
        let moved = |point: Vec3| Vec3::new(point.x + x, point.y + y, point.z + x + y);
        let hit = world.first_hit(moved(from), moved(to));
        hit.map_or(f32::MAX, |hit| hit.distance)
    });
    let nearest = distances.into_iter().fold(f32::INFINITY, f32::min);
    distances.iter().any(|distance| distance - nearest > 0.5)
}

#[test]
fn both_implementations_agree_on_random_towns() {
    let mut random = Random(7);
    let (mut hits, mut touches) = (0, 0);
    for _ in 0..10 {
        let town = town(&mut random);
        let rapier = RapierCollisions::new(&town);
        let brute_force = BruteForceCollisions::new(town);
        for _ in 0..300 {
            let mut point = || {
                Vec3::new(
                    random.between(-20.0, 20.0),
                    random.between(-20.0, 20.0),
                    random.between(0.1, 10.0),
                )
            };
            let (from, to) = (point(), point());
            let (fast, slow) = (rapier.first_hit(from, to), brute_force.first_hit(from, to));
            if grazes(&brute_force, from, to) {
                continue;
            }
            assert_eq!(fast.is_some(), slow.is_some(), "{from:?} {to:?}");
            if let (Some(fast), Some(slow)) = (fast, slow) {
                assert!(
                    (fast.distance - slow.distance).abs() < 0.01,
                    "{fast:?} {slow:?}"
                );
                hits += 1;
            }
            let ball = Ball {
                center: from,
                radius: 1.0,
            };
            let (fast, slow) = (rapier.contacts(ball), brute_force.contacts(ball));
            assert_eq!(fast.len(), slow.len(), "{fast:?} {slow:?}");
            for (fast, slow) in fast.iter().zip(&slow) {
                assert_eq!(fast.obstacle, slow.obstacle);
                assert!((fast.depth - slow.depth).abs() < 1e-3, "{fast:?} {slow:?}");
                touches += 1;
            }
        }
    }
    assert!(
        hits > 500 && touches > 500,
        "{hits} hits, {touches} touches"
    );
}

/// Shapes that are over a place without holding it, turned, leaning, and far from the origin.
#[test]
fn both_implementations_agree_around_bridges_courtyards_and_towers() {
    let shapes: [fn([i8; 3]) -> bool; 5] = [
        |_| true,
        |[x, _, z]| x == 0 || x == 5 || z == 5,
        |[x, y, _]| !((1..5).contains(&x) && (1..5).contains(&y)),
        |cell| cell.iter().any(|&i| i == 0 || i == 5),
        // Floors around a column, each one above the next.
        |[x, y, z]| z % 2 == 0 || (x == 2 && y == 2),
    ];
    let mut random = Random(23);
    // Center in the solid, center out of it but touching, nothing near.
    let (mut held, mut touched, mut clear) = (0, 0, 0);
    for round in 0..12 {
        let (west, south) = if round % 2 == 0 {
            (0.0, 0.0)
        } else {
            (7700.0, -7700.0)
        };
        let (sin, cos) = random.between(0.0, std::f32::consts::TAU).sin_cos();
        let (width, height) = (random.between(0.5, 4.0), random.between(0.5, 12.0));
        let lean = random.between(-0.3, 0.3);
        let place = |[x, y, z]: [f32; 3]| {
            let (x, y) = ((x - 3.0) * width + z * lean, (y - 3.0) * width);
            Vec3::new(
                west + x * cos - y * sin,
                south + x * sin + y * cos,
                z * height,
            )
        };
        let obstacles = shapes.map(|shape| cubes(shape, place)).to_vec();
        for solid in obstacles {
            let geometry = Geometry {
                ground: ground(&[]),
                obstacles: vec![solid],
            };
            let rapier = RapierCollisions::new(&geometry);
            let brute_force = BruteForceCollisions::new(geometry);
            for _ in 0..60 {
                let mut along = || random.between(-0.5, 6.5);
                let center = place([along(), along(), along()]);
                let radius = 0.4;
                let ball = Ball { center, radius };
                let (fast, slow) = (rapier.contacts(ball), brute_force.contacts(ball));
                assert_eq!(fast.len(), slow.len(), "{ball:?} {fast:?} {slow:?}");
                let (Some(fast), Some(slow)) = (fast.first(), slow.first()) else {
                    clear += 1;
                    continue;
                };
                assert!((fast.depth - slow.depth).abs() < 5e-3, "{fast:?} {slow:?}");
                if slow.depth > radius {
                    held += 1;
                } else {
                    touched += 1;
                }
            }
        }
    }
    assert!(
        held > 300 && touched > 60 && clear > 300,
        "{held} held, {touched} touched, {clear} clear"
    );
}

#[test]
fn a_flat_strip_is_no_wall() {
    let world = RapierCollisions::new(&Geometry {
        ground: ground(&[flat(0.0, 0.0, 9.0, 9.0, 0.0)]),
        obstacles: Vec::new(),
    });
    let hit = world.first_hit(Vec3::new(1.0, 1.0, 0.1), Vec3::new(8.0, 8.0, 0.1));
    assert_eq!(hit, None);
}
