//! Made-up worlds, and what a walker must never do in them.

#![allow(dead_code, reason = "each test file uses a part of it")]
#![allow(
    clippy::expect_used,
    reason = "a made-up world that is wrong fails the test"
)]

use worldsim_core::Vec3;
use worldsim_navigation::{Geometry, Mesh, Navmesh, NoPath, Paths, RapierCollisions, Solid};
use worldsim_zone_server::{Body, World};

pub fn walker() -> Body {
    Body::new(0.4, 1.8, 4.0).expect("a sensible body")
}

/// An upright prism over four corners, counterclockwise.
#[derive(Clone, Copy, Debug)]
pub struct Block(pub [(f32, f32); 4]);

impl Block {
    pub fn new(center: (f32, f32), half: (f32, f32), angle: f32) -> Self {
        let (sin, cos) = angle.sin_cos();
        Self(
            [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| {
                let (x, y) = (x * half.0, y * half.1);
                (center.0 + x * cos - y * sin, center.1 + x * sin + y * cos)
            }),
        )
    }

    fn edges(&self) -> impl Iterator<Item = ((f32, f32), (f32, f32))> + '_ {
        (0..4).map(|i| (self.0[i], self.0[(i + 1) % 4]))
    }

    /// How far a point is from the footprint: negative inside.
    pub fn distance(&self, point: Vec3) -> f32 {
        let inside = self
            .edges()
            .all(|(a, b)| turn(a, b, (point.x, point.y)) >= 0.0);
        let nearest = self
            .edges()
            .map(|(a, b)| {
                let (ex, ey) = (b.0 - a.0, b.1 - a.1);
                let share = ((point.x - a.0) * ex + (point.y - a.1) * ey) / (ex * ex + ey * ey);
                let share = share.clamp(0.0, 1.0);
                (point.x - a.0 - ex * share).hypot(point.y - a.1 - ey * share)
            })
            .fold(f32::INFINITY, f32::min);
        if inside { -nearest } else { nearest }
    }

    /// Whether the straight way from `from` to `to` goes through a side.
    pub fn crossed(&self, from: Vec3, to: Vec3) -> bool {
        let (p, q) = ((from.x, from.y), (to.x, to.y));
        self.edges().any(|(a, b)| {
            turn(a, b, p) * turn(a, b, q) < 0.0 && turn(p, q, a) * turn(p, q, b) < 0.0
        })
    }

    pub fn solid(&self) -> Solid {
        let vertices = [-0.5, 9.0]
            .into_iter()
            .flat_map(|z| self.0.map(|(x, y)| Vec3::new(x, y, z)))
            .collect();
        let faces = [
            [0, 3, 2, 1],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 0, 4, 7],
        ];
        let triangles = faces
            .iter()
            .flat_map(|&[a, b, c, d]| [[a, b, c], [a, c, d]])
            .collect();
        Solid::new(Mesh::new(vertices, triangles).expect("a mesh")).expect("a closed block")
    }
}

fn turn(a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> f32 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

/// Flat rectangles of ground, each as west, south, east, north, and blocks on them.
pub fn geometry(ground: &[[f32; 4]], blocks: &[Block]) -> Geometry {
    let vertices = ground
        .iter()
        .flat_map(|&[w, s, e, n]| [(w, s), (e, s), (e, n), (w, n)])
        .map(|(x, y)| Vec3::new(x, y, 0.0))
        .collect();
    let triangles = (0..u32::try_from(ground.len()).expect("few rectangles"))
        .map(|i| i * 4)
        .flat_map(|i| [[i, i + 1, i + 2], [i, i + 2, i + 3]])
        .collect();
    Geometry {
        ground: Mesh::new(vertices, triangles).expect("a mesh"),
        obstacles: blocks.iter().map(Block::solid).collect(),
    }
}

pub fn world(geometry: &Geometry, body: Body) -> World {
    let agent = worldsim_navigation::Agent {
        radius: body.radius(),
        height: body.height(),
        step: 0.4,
        slope: std::f32::consts::FRAC_PI_4,
    };
    World {
        notice: String::new(),
        collisions: Box::new(RapierCollisions::new(geometry)),
        paths: Box::new(Navmesh::new(geometry, &agent).expect("a navigation mesh")),
        start: Vec3::default(),
    }
}

/// Every way is straight, through anything.
struct Straight;

impl Paths for Straight {
    fn path(&self, from: Vec3, to: Vec3) -> Result<Vec<Vec3>, NoPath> {
        Ok(vec![from, to])
    }
}

/// A world for those whose characters walk nowhere: it takes no time to build, unlike a navigation mesh. Its ground is
/// wide enough to place every character.
pub fn still_world(blocks: &[Block]) -> World {
    let ground = geometry(&[[-160.0, -160.0, 160.0, 160.0]], blocks);
    World {
        notice: String::new(),
        collisions: Box::new(RapierCollisions::new(&ground)),
        paths: Box::new(Straight),
        start: Vec3::default(),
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

    pub fn direction(&mut self) -> (f32, f32) {
        let angle = self.between(0.0, std::f32::consts::TAU);
        (angle.cos(), angle.sin())
    }
}
