//! Conversions between the vectors of the core and those of Rapier and Recast.

use rapier3d::math::Vector;
use worldsim_core::Vec3;

pub(crate) fn vector(v: Vec3) -> Vector {
    Vector::new(v.x, v.y, v.z)
}

pub(crate) fn vec3(v: Vector) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

pub(crate) fn is_finite(v: Vec3) -> bool {
    vector(v).is_finite()
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "`MAX_COORDINATE` divided by the smallest cell fits, and `as` saturates"
)]
pub(crate) fn floor(value: f32) -> i32 {
    value.floor() as i32
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a cell number stays below 2^24, where f32 is exact"
)]
pub(crate) fn float(value: i32) -> f32 {
    value as f32
}
