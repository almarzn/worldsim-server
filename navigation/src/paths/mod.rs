mod grid;

use std::fmt;

use worldsim_core::Vec3;

pub use grid::GridPaths;

/// How far from walkable ground, in meters, a point can be and still count as on it.
pub const REACH: f32 = 1.0;

/// Who walks: a vertical cylinder that stands on the ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Agent {
    /// Meters.
    pub radius: f32,
    /// Meters.
    pub height: f32,
    /// The highest step it climbs, in meters.
    pub step: f32,
    /// The steepest slope it climbs, in radians.
    pub slope: f32,
}

impl Agent {
    pub(crate) fn check(&self) -> Result<(), BuildError> {
        let size = |value: f32| (0.1..=100.0).contains(&value);
        let makes_sense = size(self.radius)
            && size(self.height)
            && (0.0..=self.height).contains(&self.step)
            && (0.0..std::f32::consts::FRAC_PI_2).contains(&self.slope);
        makes_sense.then_some(()).ok_or(BuildError::Agent)
    }
}

/// Why there are no [`Paths`] over a geometry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuildError {
    /// A size of the agent is zero, negative, not finite, or much too large or small.
    Agent,
    /// The ground is too wide for an agent this small.
    TooManyTiles,
    /// Recast refused a tile.
    Recast(String),
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Agent => write!(f, "the size of the agent makes no sense"),
            Self::TooManyTiles => write!(f, "the ground is too wide for an agent this small"),
            Self::Recast(error) => write!(f, "Recast refused a tile: {error}"),
        }
    }
}

impl std::error::Error for BuildError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoPath {
    /// No walkable ground within [`REACH`] of the start.
    StartOffGround,
    /// No walkable ground within [`REACH`] of the end.
    EndOffGround,
    /// Both ends are on walkable ground, and nothing joins them.
    Unreachable,
}

/// Finds ways over the ground for one kind of [`Agent`].
pub trait Paths: Send + Sync {
    /// The points where a walker turns, from the walkable point nearest to `from` to the one
    /// nearest to `to`. Never empty.
    ///
    /// Each point is on the ground. Between two points the way is straight on the map and
    /// follows the ground up and down. It keeps at least half of the agent's radius away from
    /// every obstacle. It is short, not always the shortest.
    fn path(&self, from: Vec3, to: Vec3) -> Result<Vec<Vec3>, NoPath>;

    /// Where [`path`](Self::path) would end. Some answer without looking for the way, so the distance costs nothing.
    fn end(&self, from: Vec3, to: Vec3) -> Result<Vec3, NoPath> {
        self.path(from, to)?.pop().ok_or(NoPath::Unreachable)
    }
}
