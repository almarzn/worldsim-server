//! A world file gives back the world that was written, and nothing else.

#![expect(
    clippy::expect_used,
    reason = "a world that does not load is a failed test"
)]

mod common;

use common::{Random, WALKER, block, flat, ground, plain, town};
use worldsim_core::Vec3;
use worldsim_navigation::{
    Collisions, Geometry, Lanes, Navmesh, Paths, RapierCollisions, ReadError, Way, World,
    WriteError,
};

const NOTICE: &str = "Data from somewhere.\nUnder some license.\n\n";

fn navmesh(geometry: &Geometry) -> Navmesh {
    Navmesh::new(geometry, &WALKER).expect("a navigation mesh")
}

fn written(geometry: &Geometry, navmesh: Option<&Navmesh>) -> Vec<u8> {
    World::write(NOTICE, geometry, &lanes(), navmesh).expect("a world file")
}

/// A crossing, so that there are turns and lanes that are none.
fn lanes() -> Lanes {
    let way = |name, x, y| Way {
        line: vec![Vec3::default(), Vec3::new(x, y, 0.0)],
        ends: [0, name],
        speed: 8.0,
        both_ways: true,
    };
    let ways = [way(1, 40.0, 0.0), way(2, 0.0, 40.0), way(3, -40.0, -5.0)];
    Lanes::along(&ways).expect("lanes")
}

/// Small, so that the tests can damage it at every byte.
fn yard() -> Geometry {
    plain(6.0, vec![block([-1.0, -1.0, -1.0], [1.0, 1.0, 3.0])])
}

/// Several tiles of the mesh on each side, with blocks in some and nothing in others.
fn suburb(random: &mut Random) -> Geometry {
    let mut geometry = town(random);
    geometry.ground = ground(&[flat(-150.0, -150.0, 150.0, 150.0, 0.0)]);
    geometry
        .obstacles
        .push(block([70.0, -90.0, -1.0], [75.0, 90.0, 5.0]));
    geometry
}

#[test]
fn a_loaded_world_answers_as_the_one_that_was_written() {
    let mut random = Random(7);
    let geometry = suburb(&mut random);
    let built = navmesh(&geometry);
    let file = written(&geometry, Some(&built));
    let world = World::read(&file).expect("the same world");
    let loaded = world.navmesh.expect("a navigation mesh");

    assert_eq!(world.geometry, geometry);
    assert_eq!(world.lanes, lanes());
    assert_eq!(world.notice, NOTICE);
    assert_eq!(loaded.agent(), WALKER);
    assert_eq!(loaded.polygon_count(), built.polygon_count());
    assert_eq!(loaded.tile_count(), built.tile_count());
    let collisions = RapierCollisions::new(&geometry);
    let mut found = 0;
    for i in 0..600 {
        // Half of the questions go across the suburb, half across the town in its middle.
        let reach = if i % 2 == 0 { 160.0 } else { 18.0 };
        let mut point = || {
            let x = random.between(-reach, reach);
            Vec3::new(x, random.between(-reach, reach), 0.5)
        };
        let (from, to) = (point(), point());
        let path = built.path(from, to);
        found += usize::from(path.is_ok());
        assert_eq!(loaded.path(from, to), path, "{from:?} to {to:?}");
        assert_eq!(
            world.collisions.first_hit(from, to),
            collisions.first_hit(from, to),
            "{from:?} to {to:?}"
        );
    }
    assert!(found > 200, "only {found} paths");
}

#[test]
fn a_world_without_a_mesh_says_so() {
    let geometry = yard();
    let world = World::read(&written(&geometry, None)).expect("a world");
    assert!(world.navmesh.is_none());
    assert_eq!(world.geometry, geometry);
}

#[test]
fn an_empty_world_loads() {
    let geometry = Geometry::default();
    let file = written(&geometry, Some(&navmesh(&geometry)));
    let world = World::read(&file).expect("a world");
    assert!(
        world
            .navmesh
            .expect("a mesh")
            .path(at(0.0), at(1.0))
            .is_err()
    );
}

fn at(x: f32) -> Vec3 {
    Vec3::new(x, 0.0, 0.0)
}

#[test]
fn a_world_file_starts_with_its_notice() {
    assert!(written(&yard(), None).starts_with(NOTICE.as_bytes()));
}

#[test]
fn a_file_cut_short_anywhere_is_refused() {
    let geometry = yard();
    let file = written(&geometry, Some(&navmesh(&geometry)));
    for length in 0..file.len() {
        let error = World::read(&file[..length]).err();
        let expected = if length <= NOTICE.len() {
            ReadError::NotAWorld
        } else {
            ReadError::Truncated
        };
        assert_eq!(error, Some(expected), "cut to {length}");
    }
}

#[test]
fn a_file_with_one_altered_byte_is_refused() {
    let geometry = yard();
    let file = written(&geometry, Some(&navmesh(&geometry)));
    for i in 0..file.len() {
        for flip in [0x01, 0x80, 0xff] {
            let mut altered = file.clone();
            altered[i] ^= flip;
            assert!(World::read(&altered).is_err(), "byte {i} with {flip:#x}");
        }
    }
}

#[test]
fn a_file_with_more_bytes_is_refused() {
    let mut file = written(&yard(), None);
    file.push(0);
    assert_eq!(World::read(&file).err(), Some(ReadError::Altered));
}

#[test]
fn foreign_and_older_files_are_told_apart() {
    let refused = |file: &[u8]| World::read(file).err().expect("refused");
    assert_eq!(refused(b""), ReadError::NotAWorld);
    assert_eq!(refused(&[7; 10_000]), ReadError::NotAWorld);
    assert_eq!(refused(&[0; 10_000]), ReadError::NotAWorld);
    // A map from before this format: the notice, then the shapes.
    let old = [NOTICE.as_bytes(), &[4, 0, 0, 128, 63, 0, 0]].concat();
    assert_eq!(refused(&old), ReadError::NotAWorld);

    let mut file = written(&yard(), None);
    let version = NOTICE.len() + 1 + 8;
    file[version] = 0;
    let error = refused(&file);
    assert_eq!(error, ReadError::Version { found: 0, read: 2 });
    assert!(error.to_string().contains("prepare it again"), "{error}");
}

#[test]
fn what_cannot_be_read_back_is_not_written() {
    let geometry = yard();
    let error = |notice: &str, navmesh: Option<&Navmesh>| {
        World::write(notice, &geometry, &lanes(), navmesh).err()
    };
    assert_eq!(error("two\0parts", None), Some(WriteError::Notice));
    assert_eq!(error(&"a".repeat(5_000), None), Some(WriteError::Notice));
    let other = navmesh(&plain(7.0, Vec::new()));
    assert_eq!(error(NOTICE, Some(&other)), Some(WriteError::OtherGround));
}
