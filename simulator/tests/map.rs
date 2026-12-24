//! The importer, on a made-up village: `data/sample.osm` says what is in it.

#![expect(
    clippy::expect_used,
    reason = "a sample that does not load is a failed test"
)]

use std::path::{Path, PathBuf};

use worldsim_core::Vec3;
use worldsim_navigation::{Agent, Collisions, Geometry, Navmesh, NoPath, Paths, RapierCollisions};
use worldsim_simulator::map::{self, Area, Import, MapError, NOTICE};

const VILLAGE: Area = Area {
    west: -80.0,
    south: -80.0,
    east: 80.0,
    north: 80.0,
};

const PEDESTRIAN: Agent = Agent {
    radius: 0.4,
    height: 1.8,
    step: 0.4,
    slope: std::f32::consts::FRAC_PI_4,
};

fn sample() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/sample.osm.pbf")
}

fn village() -> Import {
    map::import(&sample(), VILLAGE).expect("the sample")
}

fn paths() -> Navmesh {
    Navmesh::new(&village().geometry, &PEDESTRIAN).expect("a navigation mesh")
}

fn at(x: f32, y: f32) -> Vec3 {
    Vec3::new(x, y, 0.0)
}

#[test]
fn every_shape_is_read() {
    let village = village();
    // Two with a courtyard, and the roof. The one under the ground does not count.
    assert_eq!(village.buildings, 3);
    // One on each side of the gate.
    assert_eq!(village.walls, 2);
    assert_eq!(village.water, 2);
    assert_eq!(village.bridges, 1);
    assert_eq!(village.broken, 0);
}

#[test]
fn a_building_stops_a_ray_up_to_its_height() {
    let world = RapierCollisions::new(&village().geometry);
    let west = |z| world.first_hit(Vec3::new(0.0, -5.0, z), Vec3::new(-60.0, -5.0, z));
    let hit = west(1.5).expect("the building");
    assert!((hit.distance - 16.1).abs() < 0.1, "{hit:?}");
    assert!(west(11.9).is_some());
    assert_eq!(west(12.1), None);
}

#[test]
fn a_river_is_crossed_on_its_bridge() {
    let path = paths().path(at(0.0, 0.0), at(45.0, 0.0)).expect("a bridge");
    let length: f32 = path
        .windows(2)
        .map(|ends| (ends[0].x - ends[1].x).hypot(ends[0].y - ends[1].y))
        .sum();
    // Straight to the south side of the bridge, 32 m north, across the river, and straight back.
    let shortest = 16.1_f32.hypot(32.0) + 16.1 + 12.8_f32.hypot(32.0);
    assert!((length - shortest).abs() < 2.0, "{length} m: {path:?}");
}

#[test]
fn water_over_water_is_still_water() {
    let path = paths()
        .path(at(0.0, -44.0), at(45.0, -44.0))
        .expect("a bridge");
    assert!(path.iter().any(|point| point.y > 30.0), "{path:?}");
}

#[test]
fn a_courtyard_can_touch_the_outline() {
    let world = RapierCollisions::new(&village().geometry);
    let hit = world
        .first_hit(Vec3::new(80.0, 25.0, 1.5), Vec3::new(40.0, 25.0, 1.5))
        .expect("the building");
    assert!((hit.point.x - 72.5).abs() < 0.1, "{hit:?}");
    // Inside the courtyard, up to its east side.
    let hit = world
        .first_hit(Vec3::new(60.0, 38.9, 1.5), Vec3::new(80.0, 38.9, 1.5))
        .expect("the building");
    assert!((hit.point.x - 64.4).abs() < 0.1, "{hit:?}");
}

#[test]
fn a_courtyard_is_closed() {
    let path = paths().path(at(0.0, 0.0), at(-32.0, -11.0));
    assert_eq!(path, Err(NoPath::Unreachable));
}

#[test]
fn a_wall_opens_at_its_gate() {
    let geometry = village().geometry;
    let world = RapierCollisions::new(&geometry);
    let through = |x| world.first_hit(Vec3::new(x, 50.0, 1.0), Vec3::new(x, 60.0, 1.0));
    assert!(through(-30.0).is_some());
    assert_eq!(through(-24.15), None);
    let path = paths()
        .path(at(-30.0, 53.0), at(-30.0, 58.0))
        .expect("a gate");
    assert!(
        path.iter().any(|point| (point.x + 24.15).abs() < 1.0),
        "{path:?}"
    );
}

#[test]
fn one_walks_under_a_roof() {
    let path = paths()
        .path(at(35.0, -11.0), at(55.0, -11.0))
        .expect("no wall");
    assert_eq!(path.len(), 2, "{path:?}");
}

#[test]
fn an_area_with_a_coast_is_refused() {
    let wide = Area {
        east: 900.0,
        ..VILLAGE
    };
    let import = map::import(&sample(), wide);
    assert!(matches!(import, Err(MapError::Coast)), "{import:?}");
}

#[test]
fn a_saved_map_credits_openstreetmap_and_loads_again() {
    let geometry = village().geometry;
    let mut file = Vec::new();
    map::save(&geometry, &mut file).expect("written in memory");
    assert!(file.starts_with(NOTICE.as_bytes()));
    assert!(NOTICE.contains("© OpenStreetMap contributors"));
    assert!(NOTICE.contains("Open Database License"));
    assert_eq!(map::load(&file).expect("the same map"), geometry);
}

#[test]
fn a_damaged_map_is_refused() {
    let mut file = Vec::new();
    map::save(&village().geometry, &mut file).expect("written in memory");
    let cut = map::load(&file[..file.len() / 2]);
    assert!(matches!(cut, Err(MapError::Damaged(_))), "{cut:?}");
    let without_credit = map::load(&file[NOTICE.len()..]);
    assert!(
        matches!(without_credit, Err(MapError::NotAMap)),
        "{without_credit:?}"
    );
    assert!(map::load(b"").is_err());
    let _: Geometry = map::load(&file).expect("the whole file");
}
