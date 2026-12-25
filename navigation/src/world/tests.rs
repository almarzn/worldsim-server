//! A file whose checksum is right and whose contents are not: each check on the contents has to
//! hold by itself.

use worldsim_core::Vec3;

use super::*;
use crate::{Agent, Collisions, Paths};

const WALKER: Agent = Agent {
    radius: 0.4,
    height: 1.8,
    step: 0.4,
    slope: std::f32::consts::FRAC_PI_4,
};

const NOTICE: &str = "notice\n";

/// A square of 80 m with a box in it, over 4 tiles.
fn file() -> Vec<u8> {
    let corner = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
    let ground = Mesh::new(
        vec![
            corner(-40.0, -40.0, 0.0),
            corner(40.0, -40.0, 0.0),
            corner(40.0, 40.0, 0.0),
            corner(-40.0, 40.0, 0.0),
        ],
        vec![[0, 1, 2], [0, 2, 3]],
    )
    .unwrap();
    let tetrahedron = Mesh::new(
        vec![
            corner(2.0, 2.0, -1.0),
            corner(8.0, 2.0, -1.0),
            corner(2.0, 8.0, -1.0),
            corner(2.0, 2.0, 6.0),
        ],
        vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
    )
    .unwrap();
    let geometry = Geometry {
        ground,
        obstacles: vec![Solid::new(tetrahedron).unwrap()],
    };
    let navmesh = Navmesh::new(&geometry, &WALKER).unwrap();
    World::write(NOTICE, &geometry, Some(&navmesh)).unwrap()
}

fn body(file: &[u8]) -> Vec<u8> {
    open(file).unwrap().1.to_vec()
}

/// Reads it, and if it is accepted, asks questions that go through all of it.
fn try_out(body: &[u8]) -> Result<(), ReadError> {
    let world = World::read(&seal(NOTICE, body))?;
    let navmesh = world.navmesh;
    for (from, to) in [
        ((-30.0, -30.0), (30.0, 30.0)),
        ((-30.0, 30.0), (30.0, -30.0)),
        ((1.0, 1.0), (9.0, 9.0)),
        ((0.0, 0.0), (0.0, 0.0)),
    ] {
        let (from, to) = (Vec3::new(from.0, from.1, 0.0), Vec3::new(to.0, to.1, 0.0));
        if let Some(navmesh) = &navmesh {
            drop(navmesh.path(from, to));
        }
        world.collisions.first_hit(from, to);
    }
    Ok(())
}

#[test]
fn any_word_of_the_contents_can_be_wrong_without_a_crash() {
    let body = body(&file());
    assert_eq!(try_out(&body), Ok(()));
    let words = [
        0,
        1,
        3,
        1_000,
        u32::MAX / 2,
        u32::MAX,
        f32::NAN.to_bits(),
        f32::INFINITY.to_bits(),
        1e30_f32.to_bits(),
        (-1.0_f32).to_bits(),
    ];
    let refused_from = &|first: usize, step: usize| {
        let mut refused = 0;
        for start in (first..body.len() - 3).step_by(step) {
            for word in words {
                let mut altered = body.clone();
                altered[start..start + 4].copy_from_slice(&word.to_le_bytes());
                refused += u32::from(try_out(&altered).is_err());
            }
        }
        refused
    };
    // Tens of thousands of worlds to read, so every core takes its share.
    let threads = thread::available_parallelism().map_or(1, usize::from);
    let refused: u32 = thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|first| scope.spawn(move || refused_from(first, threads)))
            .collect();
        workers.into_iter().map(|w| w.join().unwrap()).sum()
    });
    assert!(refused > 1_000, "only {refused} refused");
}

#[test]
fn contents_cut_short_or_longer_are_refused() {
    let body = body(&file());
    for length in 0..body.len() {
        assert!(try_out(&body[..length]).is_err(), "cut to {length}");
    }
    let longer = [body.as_slice(), &[0]].concat();
    assert_eq!(
        try_out(&longer),
        Err(ReadError::Invalid("bytes follow the world"))
    );
}

#[test]
fn a_length_is_checked_before_anything_is_reserved() {
    let mut body = body(&file());
    // The number of vertices of the ground.
    body[..4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(
        try_out(&body),
        Err(ReadError::Invalid("a list is longer than what is left"))
    );
}
