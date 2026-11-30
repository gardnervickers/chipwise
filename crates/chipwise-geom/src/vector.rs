//! Double-precision vectors, points, and validated unit directions.

use glam::{DVec2, DVec3};
use serde::{Deserialize, Deserializer, Serialize, de};
use std::ops::Neg;

/// A three-dimensional vector in the part frame by convention.
pub type Vec3 = DVec3;
/// A three-dimensional point in the part frame by convention.
pub type Point3 = DVec3;
/// A two-dimensional vector.
pub type Vec2 = DVec2;
/// A two-dimensional point.
pub type Point2 = DVec2;

// These guards constrain the unit-direction representation, independent of
// any geometric tolerance supplied by a caller.
const MIN_DIRECTION_LENGTH: f64 = 1e-12;
pub(crate) const UNIT_LENGTH_ERROR: f64 = 1e-9;

macro_rules! unit_vector {
    ($unit:ident, $vec:ident, $docs:literal) => {
        #[doc = $docs]
        #[derive(Debug, Clone, Copy, PartialEq, Serialize)]
        #[serde(transparent)]
        #[repr(transparent)]
        pub struct $unit($vec);

        impl $unit {
            /// The positive X direction.
            pub const X: Self = Self($vec::X);
            /// The positive Y direction.
            pub const Y: Self = Self($vec::Y);

            /// Normalizes a finite vector of length at least `1e-12`.
            ///
            /// The minimum length guards the unit-vector representation.
            pub fn new(vector: $vec) -> Option<Self> {
                let scale = vector.abs().max_element();
                if !vector.is_finite() || scale < MIN_DIRECTION_LENGTH / 2.0 {
                    return None;
                }
                let scaled = vector / scale;
                let length = scaled.length();
                if scale < MIN_DIRECTION_LENGTH / length {
                    return None;
                }
                Some(Self(scaled / length))
            }

            /// Stores a finite vector unchanged if its length is within `1e-9`
            /// of one. Deserialization applies the same representation guard.
            pub fn from_unit(vector: $vec) -> Option<Self> {
                if vector.is_finite() && (vector.length() - 1.0).abs() <= UNIT_LENGTH_ERROR {
                    Some(Self(vector))
                } else {
                    None
                }
            }

            /// Returns the stored vector.
            pub const fn get(self) -> $vec {
                self.0
            }
        }

        impl From<$unit> for $vec {
            fn from(unit: $unit) -> Self {
                unit.get()
            }
        }

        impl Neg for $unit {
            type Output = Self;

            fn neg(self) -> Self {
                Self(-self.0)
            }
        }

        impl<'de> Deserialize<'de> for $unit {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                Self::from_unit($vec::deserialize(deserializer)?)
                    .ok_or_else(|| de::Error::custom("expected a finite direction of unit length"))
            }
        }
    };
}

unit_vector!(
    Unit3,
    DVec3,
    "A three-dimensional unit direction, serialized as `[x, y, z]`."
);
unit_vector!(
    Unit2,
    DVec2,
    "A two-dimensional unit direction, serialized as `[x, y]`."
);

impl Unit3 {
    pub(crate) fn rotated(self, rotation: glam::DQuat) -> Self {
        Self((rotation * self.0).normalize())
    }

    /// The positive Z direction.
    pub const Z: Self = Self(DVec3::Z);
    /// The negative X direction.
    pub const NEG_X: Self = Self(DVec3::NEG_X);
    /// The negative Y direction.
    pub const NEG_Y: Self = Self(DVec3::NEG_Y);
    /// The negative Z direction.
    pub const NEG_Z: Self = Self(DVec3::NEG_Z);

    /// Returns the smaller angle between the directions, in radians.
    pub fn angle_to(&self, other: &Self) -> f64 {
        self.0.cross(other.0).length().atan2(self.0.dot(other.0))
    }

    /// Returns a deterministic pair perpendicular to this direction.
    ///
    /// The pair is ordered so its cross product points along this direction.
    pub fn any_orthonormal_pair(&self) -> (Self, Self) {
        let axis = self.0.normalize();
        let reference = if axis.x.abs() > axis.z.abs() {
            DVec3::Z
        } else {
            DVec3::X
        };
        let first = axis.cross(reference).normalize();
        (Self(first), Self(axis.cross(first).normalize()))
    }
}

impl Unit2 {
    /// Returns this direction rotated counterclockwise by a quarter turn.
    pub fn perp(&self) -> Self {
        Self(self.0.perp())
    }

    /// Returns the smaller angle between the directions, in radians.
    pub fn angle_to(&self, other: &Self) -> f64 {
        self.0.perp_dot(other.0).abs().atan2(self.0.dot(other.0))
    }
}
