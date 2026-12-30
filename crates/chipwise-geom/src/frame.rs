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

// A signed column records the destination axis (±1 through ±3) of
// one source axis. No approximate quaternion accompanies these columns.
// Only literal cardinal inputs can enter this representation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
enum Rotation {
    #[serde(rename = "signed_axes")]
    Cardinal([i8; 3]),
    #[serde(untagged)]
    Quaternion(DQuat),
}

#[inline]
fn cardinal(v: Vec3) -> Option<i8> {
    match v.to_array() {
        [1., 0., 0.] => Some(1),
        [-1., 0., 0.] => Some(-1),
        [0., 1., 0.] => Some(2),
        [0., -1., 0.] => Some(-2),
        [0., 0., 1.] => Some(3),
        [0., 0., -1.] => Some(-3),
        _ => None,
    }
}

fn index(axis: i8) -> usize {
    usize::from(axis.unsigned_abs()) - 1
}

fn basis(axis: i8) -> Vec3 {
    let mut v = Vec3::ZERO;
    v[index(axis)] = f64::from(axis.signum());
    v
}

impl Rotation {
    // Keep the identity's existing representation, including for a product
    // of signed permutations that returns to the original orientation.
    fn cardinal(signed_axes: [i8; 3]) -> Self {
        if signed_axes == [1, 2, 3] {
            Self::Quaternion(DQuat::IDENTITY)
        } else {
            Self::Cardinal(signed_axes)
        }
    }

    fn apply(self, v: Vec3) -> Vec3 {
        match self {
            Self::Quaternion(q) => q * v,
            Self::Cardinal(signed_axes) => {
                let mut result = Vec3::ZERO;
                for (axis, value) in signed_axes.into_iter().zip(v.to_array()) {
                    result[index(axis)] = if axis < 0 { -value } else { value };
                }
                result
            }
        }
    }

    fn inverse(self) -> Self {
        match self {
            Self::Quaternion(q) => Self::Quaternion(q.conjugate()),
            Self::Cardinal(signed_axes) => {
                let mut inverse = [0; 3];
                for (axis, column) in signed_axes.into_iter().zip(1..=3) {
                    inverse[index(axis)] = column * axis.signum();
                }
                Self::Cardinal(inverse)
            }
        }
    }

    fn quaternion(self) -> DQuat {
        match self {
            Self::Quaternion(q) => q,
            Self::Cardinal(signed_axes) => {
                let [x, y, z] = signed_axes.map(basis);
                DQuat::from_rotation_axes(x, y, z)
            }
        }
    }

    fn then(self, next: Self) -> Self {
        match (self, next) {
            (Self::Cardinal(a), Self::Cardinal(b)) => {
                Self::cardinal(a.map(|axis| axis.signum() * b[index(axis)]))
            }
            (Self::Cardinal(_), Self::Quaternion(q)) if q == DQuat::IDENTITY => self,
            (Self::Quaternion(q), Self::Cardinal(_)) if q == DQuat::IDENTITY => next,
            _ => Self::Quaternion(normalize_rotation(next.quaternion() * self.quaternion())),
        }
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
/// Literal signed basis frames from [Self::from_axes] retain their exact
/// permutation under inversion and composition. On the wire, `rotation`
/// is either a quaternion array or a `signed_axes` object giving the three
/// signed columns as ±1 (X), ±2 (Y), ±3 (Z). Identity uses the quaternion
/// form. Composition with a general rotation uses quaternion arithmetic.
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
    rotation: Rotation,
    translation: Vec3,
    #[serde(skip)]
    frames: PhantomData<(From, To)>,
}

impl<F: Frame> Rigid<F, F> {
    /// Returns the identity in frame `F`.
    pub const fn identity() -> Self {
        Self {
            rotation: Rotation::Quaternion(DQuat::IDENTITY),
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
            rotation: Rotation::Quaternion(normalize_rotation(rotation)),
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
        // Test the original inputs, before normalization or projection.
        // An arbitrarily small off-axis component must miss this branch.
        if let Some(i) = cardinal(x.get())
            && let Some(j) = cardinal(y.get())
            && let Some(k) = cardinal(x.get().cross(y.get()))
        {
            return Self::from_cardinal([i, j, k], origin);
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

    fn from_cardinal(axes: [i8; 3], translation: Vec3) -> Result<Self, GeomError> {
        if !translation.is_finite() {
            return Err(GeomError::NonFinite {
                what: "translation",
            });
        }
        Ok(Self {
            rotation: Rotation::cardinal(axes),
            translation,
            frames: PhantomData,
        })
    }

    /// Rotates a point and translates it into the destination frame.
    pub fn apply_point(&self, point: PointIn<From>) -> PointIn<To> {
        InFrame::new(self.rotation.apply(point.into_inner()) + self.translation)
    }

    /// Rotates a vector into the destination frame.
    pub fn apply_vec(&self, vector: VecIn<From>) -> VecIn<To> {
        InFrame::new(self.rotation.apply(vector.into_inner()))
    }

    /// Rotates a unit direction into the destination frame.
    pub fn apply_unit(&self, unit: UnitIn<From>) -> UnitIn<To> {
        let unit = unit.into_inner();
        InFrame::new(match self.rotation {
            Rotation::Quaternion(q) => unit.rotated(q),
            Rotation::Cardinal(_) => {
                let v = self.rotation.apply(unit.get());
                // An input on the length guard may just cross it when
                // permutation changes the order of the three additions.
                Unit3::from_unit(v)
                    .or_else(|| Unit3::new(v))
                    .expect("permuted unit")
            }
        })
    }

    /// Returns the transform in the reverse direction.
    pub fn inverse(&self) -> Rigid<To, From> {
        let rotation = self.rotation.inverse();
        Rigid {
            rotation,
            translation: rotation.apply(-self.translation),
            frames: PhantomData,
        }
    }

    /// Composes transforms in application order, so `a.then(b)` applies
    /// `a` first and `b` second.
    pub fn then<Next: Frame>(self, next: Rigid<To, Next>) -> Rigid<From, Next> {
        Rigid {
            rotation: self.rotation.then(next.rotation),
            translation: next.rotation.apply(self.translation) + next.translation,
            frames: PhantomData,
        }
    }

    /// Exact identity of the arithmetic used by this transform within a
    /// fixed pair of frames. Signed permutations and quaternion rotations
    /// may produce identical matrices yet round differently on a point.
    /// This key is for in-memory caches and includes signed zeros.
    pub fn representation_bits(&self) -> [u64; 8] {
        let [x, y, z] = self.translation.to_array().map(f64::to_bits);
        match self.rotation {
            Rotation::Quaternion(q) => {
                let [a, b, c, d] = q.to_array().map(f64::to_bits);
                [0, a, b, c, d, x, y, z]
            }
            Rotation::Cardinal(axes) => {
                let [a, b, c] = axes.map(|axis| u64::from(axis as u8));
                [1, a, b, c, 0, x, y, z]
            }
        }
    }

    /// Returns the column-major affine matrix for this transform.
    pub fn to_matrix(&self) -> DMat4 {
        match self.rotation {
            Rotation::Quaternion(q) => DMat4::from_rotation_translation(q, self.translation),
            Rotation::Cardinal(signed_axes) => {
                let [x, y, z] = signed_axes.map(|axis| basis(axis).extend(0.));
                DMat4::from_cols(x, y, z, self.translation.extend(1.))
            }
        }
    }
}

impl<'de, From: Frame, To: Frame> Deserialize<'de> for Rigid<From, To> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct TransformData {
            rotation: Rotation,
            translation: Vec3,
        }
        let data = TransformData::deserialize(deserializer)?;
        match data.rotation {
            Rotation::Quaternion(q) => Self::from_rotation_translation(q, data.translation),
            Rotation::Cardinal([i, j, k]) => {
                if ![i, j, k]
                    .into_iter()
                    .all(|axis| (1..=3).contains(&axis.unsigned_abs()))
                    || basis(i).cross(basis(j)) != basis(k)
                {
                    return Err(de::Error::custom("expected a proper signed permutation"));
                }
                Self::from_cardinal([i, j, k], data.translation)
            }
        }
        .map_err(de::Error::custom)
    }
}
