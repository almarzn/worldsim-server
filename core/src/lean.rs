//! How a ride leans on a slope, on its springs and in the air.

/// Turned by the heading first, then by the pitch, then by the roll. In radians.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lean {
    /// How far the front points up, at most a quarter of a turn either way.
    pub pitch: f32,
    /// How far the left side is up. Half a turn is on the roof.
    pub roll: f32,
}
