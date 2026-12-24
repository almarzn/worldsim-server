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
