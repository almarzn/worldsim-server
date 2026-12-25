//! Shapes and random numbers for the tests.

#![allow(dead_code, reason = "each test file uses a part of it")]

use worldsim_core::Vec3;
use worldsim_navigation::{Agent, Geometry, Mesh, Solid};

pub const WALKER: Agent = Agent {
    radius: 0.4,
    height: 1.8,
    step: 0.4,
    slope: std::f32::consts::FRAC_PI_4,
};

pub fn mesh(vertices: Vec<Vec3>, triangles: Vec<[u32; 3]>) -> Mesh {
    Mesh::new(vertices, triangles).expect("a valid mesh")
}

/// Rectangles, each given by its corners in turn.
pub fn ground(rectangles: &[[Vec3; 4]]) -> Mesh {
    let triangles = (0..u32::try_from(rectangles.len()).expect("few rectangles"))
        .map(|i| i * 4)
        .flat_map(|i| [[i, i + 1, i + 2], [i, i + 2, i + 3]])
        .collect();
    mesh(rectangles.concat(), triangles)
}

/// A horizontal rectangle.
pub fn flat(west: f32, south: f32, east: f32, north: f32, z: f32) -> [Vec3; 4] {
    [
        Vec3::new(west, south, z),
        Vec3::new(east, south, z),
        Vec3::new(east, north, z),
        Vec3::new(west, north, z),
    ]
}

/// A box, by its lowest and highest corners.
pub fn block(low: [f32; 3], high: [f32; 3]) -> Solid {
    let vertices = (0..8_usize)
        .map(|i| {
            let pick = |axis: usize| {
                if i >> axis & 1 == 0 {
                    low[axis]
                } else {
                    high[axis]
                }
            };
            Vec3::new(pick(0), pick(1), pick(2))
        })
        .collect();
    let faces = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    let triangles = faces
        .iter()
        .flat_map(|&[a, b, c, d]| [[a, b, c], [a, c, d]])
        .collect();
    Solid::new(mesh(vertices, triangles)).expect("a closed box")
}

/// The cubes of a grid of 6 by 6 by 6 that `filled` picks, as one solid. `place` moves its corners.
///
/// Two cubes that only share an edge make no solid.
pub fn cubes(filled: impl Fn([i8; 3]) -> bool, place: impl Fn([f32; 3]) -> Vec3) -> Solid {
    const SIDE: i8 = 6;
    let cells =
        || (0..SIDE).flat_map(|x| (0..SIDE).flat_map(move |y| (0..SIDE).map(move |z| [x, y, z])));
    let is_filled = |cell: [i8; 3]| cell.iter().all(|i| (0..SIDE).contains(i)) && filled(cell);
    let mut corners: Vec<[i8; 3]> = Vec::new();
    let mut triangles = Vec::new();
    for cell in cells().filter(|&cell| is_filled(cell)) {
        for axis in 0..3 {
            for forward in [0, 1] {
                let mut next = cell;
                next[axis] += 2 * forward - 1;
                if is_filled(next) {
                    continue;
                }
                // Counterclockwise when seen from `next`.
                let turn = if forward == 1 {
                    [(0, 0), (1, 0), (1, 1), (0, 1)]
                } else {
                    [(0, 0), (0, 1), (1, 1), (1, 0)]
                };
                let [a, b, c, d] = turn.map(|(u, v)| {
                    let mut corner = cell;
                    corner[axis] += forward;
                    corner[(axis + 1) % 3] += u;
                    corner[(axis + 2) % 3] += v;
                    let known = corners.iter().position(|&known| known == corner);
                    let index = known.unwrap_or_else(|| {
                        corners.push(corner);
                        corners.len() - 1
                    });
                    u32::try_from(index).expect("few corners")
                });
                triangles.extend([[a, b, c], [a, c, d]]);
            }
        }
    }
    let vertices = corners
        .into_iter()
        .map(|corner| place(corner.map(f32::from)))
        .collect();
    Solid::new(mesh(vertices, triangles)).expect("closed cubes")
}

pub fn plain(half_side: f32, obstacles: Vec<Solid>) -> Geometry {
    Geometry {
        ground: ground(&[flat(-half_side, -half_side, half_side, half_side, 0.0)]),
        obstacles,
    }
}

/// `SplitMix64`.
pub struct Random(pub u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, limit: u16) -> u16 {
        u16::try_from(self.next() % u64::from(limit)).expect("below a u16")
    }

    pub fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * f32::from(self.below(u16::MAX)) / f32::from(u16::MAX)
    }
}

/// Blocks on a grid of 4 m over a plain of 32 m. The gap between two of them is 0 or at least 4 m,
/// so whether a walker fits is never a close call.
pub fn town(random: &mut Random) -> Geometry {
    let blocks = (0..20)
        .map(|_| {
            let west = f32::from(random.below(8)) * 4.0 - 16.0;
            let south = f32::from(random.below(8)) * 4.0 - 16.0;
            let top = random.between(2.0, 9.0);
            block([west, south, -1.0], [west + 4.0, south + 4.0, top])
        })
        .collect();
    plain(16.0, blocks)
}
