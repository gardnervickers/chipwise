//! Coordinate frames and typed rigid transformations.

use crate::vector::UNIT_LENGTH_ERROR;
use crate::{GeomError, Point3, Unit3, Vec3};
use glam::{DMat4, DQuat};
use serde::{Deserialize, Deserializer, Serialize, de};
use std::marker::PhantomData;

fn normalize_rotation(rotation: DQuat) -> DQuat {
    // Leave unit quaternions untouched within floating-point roundoff so
    // deserializing a stored rotation preserves its representation.
    if (rotation.length_squared() - 1.0).abs() <= 8.0 * f64::EPSILON {
        rotation
    } else {
        rotation.normalize()
    }
}

mod sealed {
    pub trait Sealed {}
}

/// A named coordinate frame. The available frames are defined by this crate.
pub trait Frame: sealed::Sealed + Copy + std::fmt::Debug + Eq {
    /// The lowercase name of this frame.
    const NAME: &str;
}

macro_rules! frames {
    ($(($frame:ident, $name:literal, $docs:literal)),* $(,)?) => {
        $(
            #[doc = $docs]
            #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
            pub struct $frame;

            impl sealed::Sealed for $frame {}

            impl Frame for $frame {
                const NAME: &str = $name;
            }
        )*
    };
}

frames!(
    (Part, "part", "The part coordinate frame used for planning."),
    (Work, "work", "A work coordinate frame."),
    (Tool, "tool", "The tool coordinate frame."),
    (Chart, "chart", "A local chart coordinate frame."),
);

/// A value expressed in frame `F`. Its serialized form is that of the value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
#[repr(transparent)]
pub struct InFrame<F: Frame, T> {
    value: T,
    #[serde(skip)]
    marker: PhantomData<F>,
}

impl<F: Frame, T> InFrame<F, T> {
    /// Wraps a value already expressed in frame `F`.
    pub const fn new(value: T) -> Self {
        Self {
            value,
            marker: PhantomData,
        }
    }

    /// Borrows the value in frame `F`.
    pub const fn value(&self) -> &T {
        &self.value
    }

    /// Unwraps the value, dropping its frame type.
    pub fn into_inner(self) -> T {
        self.value
    }
}

/// A point expressed in frame `F`.
pub type PointIn<F> = InFrame<F, Point3>;
/// A vector expressed in frame `F`.
pub type VecIn<F> = InFrame<F, Vec3>;
/// A unit direction expressed in frame `F`.
pub type UnitIn<F> = InFrame<F, Unit3>;

/// A proper rigid transform from frame `From` to frame `To`.
///
/// Points are rotated and then translated. Vectors are only rotated. The
/// source and destination types prevent accidental application in the wrong
/// frame.
///
/// ```compile_fail
/// use chipwise_geom::{Part, Point3, PointIn, Rigid, Vec3, Work, glam::DQuat};
/// let map = Rigid::<Part, Work>::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap();
/// let point = map.apply_point(PointIn::new(Point3::ZERO));
/// map.apply_point(point);
/// ```
///
/// ```compile_fail
/// use chipwise_geom::{Part, Rigid, Tool, Vec3, Work, glam::DQuat};
/// let a = Rigid::<Part, Work>::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap();
/// let b = Rigid::<Work, Tool>::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap();
/// b.then(a);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Rigid<From: Frame, To: Frame> {
    rotation: DQuat,
    translation: Vec3,
    #[serde(skip)]
    frames: PhantomData<(From, To)>,
}

impl<F: Frame> Rigid<F, F> {
    /// Returns the identity in frame `F`.
    pub const fn identity() -> Self {
        Self {
            rotation: DQuat::IDENTITY,
            translation: Vec3::ZERO,
            frames: PhantomData,
        }
    }
}

impl<From: Frame, To: Frame> Rigid<From, To> {
    /// Builds a transform from a unit quaternion and a translation in millimetres.
    ///
    /// Both inputs must be finite. The quaternion length must be within
    /// `1e-9` of one, a representation guard. The accepted value is normalized
    /// unless its squared length is already within `8 * f64::EPSILON` of one.
    /// This roundoff allowance preserves the stored rotation through decoding.
    pub fn from_rotation_translation(
        rotation: DQuat,
        translation: Vec3,
    ) -> Result<Self, GeomError> {
        if !rotation.is_finite() {
            return Err(GeomError::NonFinite { what: "rotation" });
        }
        if !translation.is_finite() {
            return Err(GeomError::NonFinite {
                what: "translation",
            });
        }
        let length = rotation.length();
        if (length - 1.0).abs() > UNIT_LENGTH_ERROR {
            return Err(GeomError::NotUnit {
                what: "rotation quaternion",
                length,
            });
        }
        Ok(Self {
            rotation: normalize_rotation(rotation),
            translation,
            frames: PhantomData,
        })
    }

    /// Builds a frame from the source origin and source X and Y directions
    /// expressed in the destination frame.
    ///
    /// `tol` is the maximum absolute dot product of the normalized input
    /// directions. The resulting Y is orthogonalized against X, and Z is
    /// their right-handed cross product. Parallel directions are rejected.
    pub fn from_axes(origin: Point3, x: Unit3, y: Unit3, tol: f64) -> Result<Self, GeomError> {
        if !tol.is_finite() {
            return Err(GeomError::NonFinite {
                what: "axis tolerance",
            });
        }
        if tol < 0.0 {
            return Err(GeomError::OutOfRange {
                what: "axis tolerance",
                value: tol,
                min: 0.0,
                max: f64::MAX,
            });
        }
        let x = x.get().normalize();
        let y = y.get().normalize();
        let z = Unit3::new(x.cross(y))
            .ok_or(GeomError::Parallel { what: "frame axes" })?
            .get();
        let dot = x.dot(y).abs();
        if dot > tol {
            return Err(GeomError::OutOfRange {
                what: "absolute dot product of frame axes",
                value: dot,
                min: 0.0,
                max: tol,
            });
        }
        let y = z.cross(x).normalize();
        Self::from_rotation_translation(DQuat::from_rotation_axes(x, y, z), origin)
    }

    /// Rotates a point and translates it into the destination frame.
    pub fn apply_point(&self, point: PointIn<From>) -> PointIn<To> {
        InFrame::new(self.rotation * point.into_inner() + self.translation)
    }

    /// Rotates a vector into the destination frame.
    pub fn apply_vec(&self, vector: VecIn<From>) -> VecIn<To> {
        InFrame::new(self.rotation * vector.into_inner())
    }

    /// Rotates a unit direction into the destination frame.
    pub fn apply_unit(&self, unit: UnitIn<From>) -> UnitIn<To> {
        InFrame::new(unit.into_inner().rotated(self.rotation))
    }

    /// Returns the transform in the reverse direction.
    pub fn inverse(&self) -> Rigid<To, From> {
        let rotation = self.rotation.conjugate();
        Rigid {
            rotation,
            translation: rotation * -self.translation,
            frames: PhantomData,
        }
    }

    /// Composes transforms in application order, so `a.then(b)` applies
    /// `a` first and `b` second.
    pub fn then<Next: Frame>(self, next: Rigid<To, Next>) -> Rigid<From, Next> {
        Rigid {
            rotation: normalize_rotation(next.rotation * self.rotation),
            translation: next.rotation * self.translation + next.translation,
            frames: PhantomData,
        }
    }

    /// Returns the column-major affine matrix for this transform.
    pub fn to_matrix(&self) -> DMat4 {
        DMat4::from_rotation_translation(self.rotation, self.translation)
    }
}

impl<'de, From: Frame, To: Frame> Deserialize<'de> for Rigid<From, To> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct TransformData {
            rotation: DQuat,
            translation: Vec3,
        }
        let data = TransformData::deserialize(deserializer)?;
        Self::from_rotation_translation(data.rotation, data.translation).map_err(de::Error::custom)
    }
}
