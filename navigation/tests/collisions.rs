//! What every implementation of `Collisions` does.

#![expect(
    clippy::expect_used,
    reason = "the contract is in functions that each implementation calls from a test"
)]

mod common;

use common::{Random, block, flat, ground, plain, town};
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
    every_triangle_belongs_to_its_obstacle
    contacts_follow_the_order_of_the_geometry
    a_ball_that_makes_no_sense_touches_nothing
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

#[test]
fn a_flat_strip_is_no_wall() {
    let world = RapierCollisions::new(&Geometry {
        ground: ground(&[flat(0.0, 0.0, 9.0, 9.0, 0.0)]),
        obstacles: Vec::new(),
    });
    let hit = world.first_hit(Vec3::new(1.0, 1.0, 0.1), Vec3::new(8.0, 8.0, 0.1));
    assert_eq!(hit, None);
}
