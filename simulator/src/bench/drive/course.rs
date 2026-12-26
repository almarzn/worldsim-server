//! Where the drivers go round: two straights and two bends, on ground of several kinds.

use std::f32::consts::PI;

use worldsim_core::Vec3;
use worldsim_navigation::{Geometry, Lanes, Mesh, RapierCollisions, Solid, Way};
use worldsim_zone_server::World;

use crate::bench::scene::OpenGround;

/// Half of a straight, and the radius of a bend, in meters.
const HALF: f32 = 120.0;
const BEND: f32 = 40.0;
/// The ground is only uneven this far from the middle of a straight.
const UNEVEN: f32 = 100.0;
/// Between two rows of corners of the ground, in meters.
const GRAIN: f32 = 0.25;
/// Ways that the lanes follow, all the way round.
const WAYS: u16 = 12;
const AROUND: f32 = 4.0 * HALF + 2.0 * PI * BEND;

/// What a lap is like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Course {
    /// Even ground, all in one direction.
    Flat,
    /// Hills of 6 m, up to 19% steep.
    Hills,
    /// A ridge of 10 cm every 8 m.
    Bumps,
    /// A ramp up to 1.2 m, then a sheer drop.
    Jumps,
    /// Swerves from side to side, at the limit of the tires.
    Swerves,
    /// Walls that the drivers scrape along.
    Walls,
    /// Every second driver goes the wrong way.
    Crashes,
}

impl Course {
    pub const NAMED: [(&str, Self); 7] = [
        ("flat", Self::Flat),
        ("hills", Self::Hills),
        ("bumps", Self::Bumps),
        ("jumps", Self::Jumps),
        ("swerves", Self::Swerves),
        ("walls", Self::Walls),
        ("crashes", Self::Crashes),
    ];

    pub fn named(name: &str) -> Option<Self> {
        let named = Self::NAMED.iter().find(|(other, _)| *other == name);
        named.map(|&(_, course)| course)
    }

    /// How high the ground is, `along` meters past the middle of a straight.
    fn height(self, along: f32) -> f32 {
        if along.abs() >= UNEVEN {
            return 0.0;
        }
        match self {
            Self::Hills => 3.0 * (1.0 - (along * 2.0 * PI / UNEVEN).cos()),
            Self::Bumps => {
                let ridge = along.rem_euclid(8.0);
                if ridge < 1.0 {
                    0.05 * (1.0 - (ridge * 2.0 * PI).cos())
                } else {
                    0.0
                }
            }
            Self::Jumps => {
                let ramp = (along + UNEVEN).rem_euclid(100.0) - 40.0;
                if (0.0..12.0).contains(&ramp) {
                    ramp * 0.1
                } else {
                    0.0
                }
            }
            Self::Flat | Self::Swerves | Self::Walls | Self::Crashes => 0.0,
        }
    }

    /// The point `along` meters from the start of a lap, `aside` meters to the left of the line, and the way that it
    /// goes there.
    pub(crate) fn line(self, along: f32, aside: f32) -> ([f32; 2], f32) {
        let along = along.rem_euclid(AROUND);
        let half = along.rem_euclid(AROUND / 2.0);
        let aside = if self == Self::Swerves && half < 2.0 * HALF {
            let fades = (half.min(2.0 * HALF - half) / 20.0).min(1.0);
            aside + 2.0 * fades * (half * 2.0 * PI / 80.0).sin()
        } else {
            aside
        };
        // From the first half of the lap, which starts at the south west. The other half is the same, turned around.
        let ([x, y], way) = if half < 2.0 * HALF {
            ([half - HALF, -BEND + aside], 0.0)
        } else {
            let turned = (half - 2.0 * HALF) / BEND;
            let out = BEND - aside;
            ([HALF + out * turned.sin(), -out * turned.cos()], turned)
        };
        if along < AROUND / 2.0 {
            ([x, y], way)
        } else {
            ([-x, -y], way + PI)
        }
    }

    /// How far round the point of the line nearest to `at` is, near `around`.
    pub(crate) fn nearest(self, at: [f32; 2], around: f32) -> f32 {
        let away = |along: f32| {
            let ([x, y], _) = self.line(along, 0.0);
            (x - at[0]).hypot(y - at[1])
        };
        (-20_i16..=20)
            .map(|step| around + f32::from(step) * 0.5)
            .min_by(|&a, &b| away(a).total_cmp(&away(b)))
            .unwrap_or(around)
    }

    /// Whether a bend is `along` meters from the start of a lap.
    pub(crate) fn bends(along: f32) -> bool {
        along.rem_euclid(AROUND / 2.0) >= 2.0 * HALF
    }

    pub(crate) fn around() -> f32 {
        AROUND
    }

    pub(crate) fn geometry(self) -> Result<Geometry, String> {
        // Each straight has its own ground, which is uneven in the direction that one goes. They meet in the middle.
        let rows = [-300.0, -10.0, 10.0, 300.0];
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        let mut columns = 0_u32;
        let mut x = -400.0;
        while x <= 400.0 {
            for y in rows {
                let along = if y < 0.0 { -x } else { x };
                vertices.push(Vec3::new(x, y, self.height(along)));
            }
            columns += 1;
            x += GRAIN;
        }
        for column in 0..columns - 1 {
            for row in 0..3 {
                let corner = column * 4 + row;
                let across = corner + 4;
                triangles.push([corner, across, across + 1]);
                triangles.push([corner, across + 1, corner + 1]);
            }
        }
        let ground = Mesh::new(vertices, triangles).map_err(|error| format!("{error:?}"))?;
        let mut obstacles = Vec::new();
        if self == Self::Walls {
            for side in [-1.0, 1.0] {
                for (near, far) in [(BEND - 7.0, BEND - 6.0), (BEND + 6.0, BEND + 7.0)] {
                    let (south, north) = (
                        f32::min(side * near, side * far),
                        f32::max(side * near, side * far),
                    );
                    obstacles.push(block([-UNEVEN, south], [UNEVEN, north], 3.0)?);
                }
            }
        }
        Ok(Geometry { ground, obstacles })
    }

    pub(crate) fn world(self, geometry: &Geometry) -> Result<World, String> {
        let ways: Vec<Way> = (0..WAYS)
            .map(|way| {
                let long = AROUND / f32::from(WAYS);
                let line = (0..=20_u16).map(|step| {
                    let along = (f32::from(way) + f32::from(step) / 20.0) * long;
                    // The line itself, without the swerves.
                    let ([x, y], _) = Self::Flat.line(along, 0.0);
                    Vec3::new(x, y, self.height(if y < 0.0 { -x } else { x }))
                });
                Way {
                    line: line.collect(),
                    ends: [way, (way + 1) % WAYS].map(u64::from),
                    speed: 14.0,
                    both_ways: true,
                }
            })
            .collect();
        Ok(World {
            notice: String::new(),
            collisions: Box::new(RapierCollisions::new(geometry)),
            paths: Box::new(OpenGround),
            lanes: Lanes::along(&ways).map_err(|error| format!("{error:?}"))?,
            start: Vec3::new(0.0, -BEND, 0.0),
        })
    }
}

/// A block that stands on the ground, from its south west to its north east corner.
fn block([west, south]: [f32; 2], [east, north]: [f32; 2], top: f32) -> Result<Solid, String> {
    let vertices = [-1.0, top]
        .into_iter()
        .flat_map(|z| {
            [(west, south), (east, south), (east, north), (west, north)]
                .map(|(x, y)| Vec3::new(x, y, z))
        })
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
    Mesh::new(vertices, triangles)
        .and_then(Solid::new)
        .map_err(|error| format!("{error:?}"))
}
