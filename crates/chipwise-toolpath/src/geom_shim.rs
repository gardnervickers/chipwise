// TODO(WP-01): replace with chipwise_geom::{Aabb3, Curve3, Point3, Unit3, Vec3}.
// This temporary copy follows WP-01's vector, curve, bounds, and error implementations.
use glam::DVec3;
use serde::{Deserialize, Deserializer, Serialize, de};
use std::{
    f64::consts::{PI, TAU},
    fmt,
    ops::Neg,
};

/// A three-dimensional vector in the part frame by convention.
pub type Vec3 = DVec3;
/// A three-dimensional point in the part frame by convention.
pub type Point3 = DVec3;
// These guards constrain the unit-direction representation, independent of
// any geometric tolerance supplied by a caller.
const MIN_DIRECTION_LENGTH: f64 = 1e-12;
const UNIT_LENGTH_ERROR: f64 = 1e-9;

/// A dimensionless part-frame unit direction serialized as `[x, y, z]`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(transparent)]
#[repr(transparent)]
pub struct Unit3(DVec3);

impl Unit3 {
    /// The positive X direction.
    pub const X: Self = Self(DVec3::X);
    /// The positive Y direction.
    pub const Y: Self = Self(DVec3::Y);

    /// Normalizes a finite vector of length at least `1e-12`.
    ///
    /// The minimum length guards the unit-vector representation.
    pub fn new(vector: DVec3) -> Option<Self> {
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
    pub fn from_unit(vector: DVec3) -> Option<Self> {
        if vector.is_finite() && (vector.length() - 1.0).abs() <= UNIT_LENGTH_ERROR {
            Some(Self(vector))
        } else {
            None
        }
    }

    /// Returns the stored vector.
    pub const fn get(self) -> DVec3 {
        self.0
    }
}

impl From<Unit3> for DVec3 {
    fn from(unit: Unit3) -> Self {
        unit.get()
    }
}

impl Neg for Unit3 {
    type Output = Self;

    fn neg(self) -> Self {
        Self(-self.0)
    }
}

impl<'de> Deserialize<'de> for Unit3 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::from_unit(DVec3::deserialize(deserializer)?)
            .ok_or_else(|| de::Error::custom("expected a finite direction of unit length"))
    }
}

impl Unit3 {
    /// The positive Z direction.
    pub const Z: Self = Self(DVec3::Z);
    /// The negative X direction.
    pub const NEG_X: Self = Self(DVec3::NEG_X);
    /// The negative Y direction.
    pub const NEG_Y: Self = Self(DVec3::NEG_Y);
    /// The negative Z direction.
    pub const NEG_Z: Self = Self(DVec3::NEG_Z);
}

/// A part-frame axis-aligned box in millimetres.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Aabb3 {
    /// The componentwise minimum in millimetres.
    pub min: Point3,
    /// The componentwise maximum in millimetres.
    pub max: Point3,
}

impl Aabb3 {
    /// Returns an empty box with finite, inverted limits.
    pub const fn empty() -> Self {
        Self {
            min: Point3::splat(f64::MAX),
            max: Point3::splat(-f64::MAX),
        }
    }

    /// Returns the tight box of all finite input points.
    pub fn from_points(points: impl IntoIterator<Item = Point3>) -> Self {
        let mut bounds = Self::empty();
        for point in points {
            bounds.include_point(point);
        }
        bounds
    }

    /// Includes a finite point. Non-finite points leave the box unchanged.
    pub fn include_point(&mut self, point: Point3) {
        if !point.is_finite() {
            return;
        }
        if self.is_empty() {
            self.min = point;
            self.max = point;
        } else {
            self.min = self.min.min(point);
            self.max = self.max.max(point);
        }
    }

    /// Returns the tight box containing both nonempty inputs.
    pub fn union(&self, other: &Self) -> Self {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    /// Tests for inverted or non-finite limits on any axis.
    pub fn is_empty(&self) -> bool {
        !self.min.is_finite() || !self.max.is_finite() || !self.min.cmple(self.max).all()
    }
}

/// A geometry input or result outside the supported range.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum GeomError {
    /// An input or computed value is not finite.
    NonFinite {
        /// The geometry or quantity being checked.
        what: &'static str,
    },
    /// A length cannot define the requested geometry.
    Degenerate {
        /// The dimension being checked.
        what: &'static str,
        /// The length in millimetres.
        value_mm: f64,
    },
    /// A point lies outside the allowed distance from its plane.
    OffPlane {
        /// A description naming the point and its expected plane.
        what: &'static str,
        /// The absolute distance from the plane in millimetres.
        distance_mm: f64,
    },
    /// Circular endpoints have incompatible radii.
    RadiusMismatch {
        /// The radius at the start in millimetres.
        start_mm: f64,
        /// The radius at the end in millimetres.
        end_mm: f64,
    },
    /// An argument is outside the supported interval.
    OutOfRange {
        /// The argument being checked.
        what: &'static str,
        /// The rejected value.
        value: f64,
        /// The lower limit.
        min: f64,
        /// The upper limit.
        max: f64,
    },
}

impl fmt::Display for GeomError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::NonFinite { what } => write!(f, "{what} must be finite"),
            Self::Degenerate { what, value_mm } => {
                write!(f, "{what} is degenerate at {value_mm} mm")
            }
            Self::OffPlane { what, distance_mm } => {
                write!(f, "{what} is {distance_mm} mm off its plane")
            }
            Self::RadiusMismatch { start_mm, end_mm } => write!(
                f,
                "start radius {start_mm} mm and end radius {end_mm} mm differ by {} mm",
                (start_mm - end_mm).abs()
            ),
            Self::OutOfRange {
                what,
                value,
                min,
                max,
            } => write!(f, "{what} is {value}, outside the range {min} to {max}"),
        }
    }
}

impl std::error::Error for GeomError {}

/// A directed 3D curve parameterized by arc length in millimetres.
///
/// Call [`Self::validate`] when reading literal or deserialized curves.
/// Queries assume validated geometry. The stored points
/// are the exact endpoints, even when validation allows small deviations from
/// the nominal circle defined by the start, center and normal.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Curve3 {
    /// A straight segment.
    Line {
        /// Start point.
        from: Point3,
        /// End point.
        to: Point3,
    },
    /// A circular arc sweeping right-handed about its normal.
    Arc {
        /// Start point.
        from: Point3,
        /// End point. An endpoint equal to `from` represents a full circle.
        to: Point3,
        /// Circle center.
        center: Point3,
        /// Positive sweep axis.
        normal: Unit3,
    },
    /// A constant-pitch circular helix sweeping right-handed about its normal.
    Helix {
        /// Start point.
        from: Point3,
        /// End point, with signed axial rise measured along `normal`.
        to: Point3,
        /// Helix axis point in the plane of `from`.
        center: Point3,
        /// Positive sweep axis.
        normal: Unit3,
        /// Full turns added to the planar sweep in `(0, 2π]`.
        turns: u32,
    },
}

impl Curve3 {
    /// Returns the stored start point.
    pub fn start(&self) -> Point3 {
        match *self {
            Self::Line { from, .. } | Self::Arc { from, .. } | Self::Helix { from, .. } => from,
        }
    }

    /// Returns the stored end point.
    pub fn end(&self) -> Point3 {
        match *self {
            Self::Line { to, .. } | Self::Arc { to, .. } | Self::Helix { to, .. } => to,
        }
    }

    /// Returns the length in millimetres.
    ///
    /// Returns `NaN` if a malformed circular curve has no representable length.
    pub fn length(&self) -> f64 {
        match self.circular(None) {
            Ok(None) => self.line_length(),
            Ok(Some(geometry)) => geometry.length(),
            Err(_) => f64::NAN,
        }
    }

    /// Returns the positive total sweep in radians, or `None` for a line.
    ///
    /// Malformed circular curves without a defined sweep yield `Some(NaN)`.
    pub fn sweep(&self) -> Option<f64> {
        match self.circular(None) {
            Ok(None) => None,
            Ok(Some(geometry)) => Some(geometry.sweep),
            Err(_) => Some(f64::NAN),
        }
    }

    /// Evaluates the point at arc length `s` in millimetres.
    ///
    /// Clamps `s` to the endpoints, with `NaN` treated as the start. Returns
    /// the start if a malformed curve has no representable length.
    pub fn point_at(&self, s: f64) -> Point3 {
        let Ok(circular) = self.circular(None) else {
            return self.start();
        };
        let length = circular.map_or_else(|| self.line_length(), |geometry| geometry.length());
        let fraction = arc_fraction(s, length);
        match (fraction, circular) {
            (0.0, _) => self.start(),
            (1.0, _) => self.end(),
            (_, None) => self.start().lerp(self.end(), fraction),
            (_, Some(geometry)) => geometry.point(fraction),
        }
    }

    /// Returns the forward unit tangent at arc length `s` in millimetres.
    ///
    /// Clamps `s` to the endpoints, with `NaN` treated as the start. If a
    /// malformed curve has no defined tangent, returns [`Unit3::X`].
    pub fn tangent_at(&self, s: f64) -> Unit3 {
        let direction = match self.circular(None) {
            Ok(None) => self.end() - self.start(),
            Ok(Some(geometry)) => geometry.tangent(arc_fraction(s, geometry.length())),
            Err(_) => return Unit3::X,
        };
        let scale = direction.abs().max_element();
        Unit3::new(direction / scale).unwrap_or(Unit3::X)
    }

    /// Traverses the curve in reverse, flipping the normal for arcs and helices.
    pub fn reversed(&self) -> Self {
        match *self {
            Self::Line { from, to } => Self::Line { from: to, to: from },
            Self::Arc {
                from,
                to,
                center,
                normal,
            } => Self::Arc {
                from: to,
                to: from,
                center,
                normal: -normal,
            },
            Self::Helix {
                from,
                to,
                center,
                normal,
                turns,
            } => {
                // Translate the axis point to the new start plane.
                let axis = normal.get().normalize();
                let center = center + axis * (to - from).dot(axis);
                Self::Helix {
                    from: to,
                    to: from,
                    center,
                    normal: -normal,
                    turns,
                }
            }
        }
    }

    /// Returns the axis-aligned bounds, exact for lines and arcs and
    /// conservative for helices.
    pub fn bounds(&self) -> Aabb3 {
        let endpoints = Aabb3::from_points([self.start(), self.end()]);
        if let Ok(Some(geometry)) = self.circular(None)
            && let Ok(bounds) = geometry.bounds(matches!(self, Self::Helix { .. }))
        {
            return endpoints.union(&bounds);
        }
        endpoints
    }

    /// Checks finite coordinates, nonzero length, and circular plane and
    /// radius errors against a finite, nonnegative tolerance in millimetres.
    /// The length and bounding box must be representable as finite values.
    ///
    /// Validation leaves the stored geometry intact.
    pub fn validate(&self, tol: f64) -> Result<(), GeomError> {
        check_tolerance(tol)?;
        match self.circular(Some(tol))? {
            None => {
                check_finite(self.start().is_finite(), "line start point")?;
                check_finite(self.end().is_finite(), "line end point")?;
                check_length(self.line_length(), "line")
            }
            Some(_) => Ok(()),
        }
    }

    fn line_length(&self) -> f64 {
        vector_length(self.end() - self.start())
    }

    fn circular(&self, tol: Option<f64>) -> Result<Option<Circular>, GeomError> {
        match *self {
            Self::Line { .. } => Ok(None),
            Self::Arc {
                from,
                to,
                center,
                normal,
            } => Circular::new(from, to, center, normal, None, tol).map(Some),
            Self::Helix {
                from,
                to,
                center,
                normal,
                turns,
            } => Circular::new(from, to, center, normal, Some(turns), tol).map(Some),
        }
    }
}

#[derive(Clone, Copy)]
struct Circular {
    center: Point3,
    normal: Vec3,
    radial: Vec3,
    quadrature: Vec3,
    radius: f64,
    rise: f64,
    sweep: f64,
}

impl Circular {
    fn new(
        from: Point3,
        to: Point3,
        center: Point3,
        normal: Unit3,
        turns: Option<u32>,
        tol: Option<f64>,
    ) -> Result<Self, GeomError> {
        let (start_name, end_name) = if turns.is_some() {
            ("helix start point", "helix end point")
        } else {
            ("arc start point", "arc end point")
        };
        check_finite(from.is_finite(), start_name)?;
        check_finite(to.is_finite(), end_name)?;
        check_finite(center.is_finite(), "circular curve center")?;

        // Unit3 preserves imported values within a unit-length guard.
        let normal = normal.get().normalize();
        let start_offset = from - center;
        let end_offset = to - center;
        let start_height = start_offset.dot(normal);
        let end_height = end_offset.dot(normal);
        check_finite(
            start_height.is_finite(),
            "circular curve start plane offset",
        )?;
        check_finite(end_height.is_finite(), "circular curve end plane offset")?;

        let radial = start_offset - normal * start_height;
        let end_radial = end_offset - normal * end_height;
        let radius = vector_length(radial);
        let end_radius = vector_length(end_radial);
        check_length(radius, "circular curve start radius")?;
        check_length(end_radius, "circular curve end radius")?;
        if let Some(tol) = tol {
            check_plane(start_height, tol, start_name)?;
            if turns.is_none() {
                check_plane(end_height, tol, end_name)?;
            }
            if (radius - end_radius).abs() > tol {
                return Err(GeomError::RadiusMismatch {
                    start_mm: radius,
                    end_mm: end_radius,
                });
            }
        }

        let rise = if turns.is_some() {
            (to - from).dot(normal)
        } else {
            0.0
        };
        let start_direction = radial / radius;
        let end_direction = end_radial / end_radius;
        let signed_angle = normal
            .dot(start_direction.cross(end_direction))
            .atan2(start_direction.dot(end_direction));
        // A tilted axial move can leave a projected lateral component at the
        // precision of the supplied coordinates. Treat that as coincident so
        // changing frame or traversal direction preserves a full turn.
        let closes = if turns.is_some() {
            let coordinate_scale = from
                .abs()
                .max_element()
                .max(to.abs().max_element())
                .max(center.abs().max_element());
            let roundoff = (f64::EPSILON * coordinate_scale) * 4.0;
            vector_length((to - from) - normal * rise) <= tol.unwrap_or(0.0).max(roundoff)
        } else {
            from == to || tol.is_some_and(|tol| vector_length(to - from) <= tol)
        };
        let planar_sweep = if closes || signed_angle == 0.0 {
            TAU
        } else if signed_angle < 0.0 {
            TAU + signed_angle
        } else {
            signed_angle
        };
        let geometry = Self {
            center: center + normal * start_height,
            normal,
            radial,
            quadrature: normal.cross(start_direction) * radius,
            radius,
            rise,
            sweep: planar_sweep + TAU * f64::from(turns.unwrap_or(0)),
        };
        check_length(geometry.length(), "circular curve")?;
        if tol.is_some() {
            geometry.bounds(turns.is_some())?;
        }
        Ok(geometry)
    }

    fn length(&self) -> f64 {
        (self.radius * self.sweep).hypot(self.rise)
    }

    fn point(&self, fraction: f64) -> Point3 {
        let (sin, cos) = (self.sweep * fraction).sin_cos();
        let axis_point = self.center + self.normal * (self.rise * fraction);
        axis_point + (self.radial * cos + self.quadrature * sin)
    }

    fn tangent(&self, fraction: f64) -> Vec3 {
        let (sin, cos) = (self.sweep * fraction).sin_cos();
        let length = self.length();
        let arc_run = self.radius * self.sweep;
        let radial_tangent =
            (self.quadrature / self.radius) * cos - (self.radial / self.radius) * sin;
        radial_tangent * (arc_run / length) + self.normal * (self.rise / length)
    }

    fn extent(&self, axis: usize) -> f64 {
        self.radial[axis].hypot(self.quadrature[axis])
    }

    fn bounds(&self, helical: bool) -> Result<Aabb3, GeomError> {
        let bounds = if helical {
            let extent = Vec3::from_array(std::array::from_fn(|axis| self.extent(axis)));
            let far_center = self.center + self.normal * self.rise;
            check_finite(
                self.center.is_finite() && far_center.is_finite(),
                "helix axis endpoints",
            )?;
            Aabb3 {
                min: self.center.min(far_center) - extent,
                max: self.center.max(far_center) + extent,
            }
        } else {
            let start = self.point(0.0);
            let end = self.point(1.0);
            check_finite(start.is_finite() && end.is_finite(), "arc bounds")?;
            let mut bounds = Aabb3::from_points([start, end]);
            for axis in 0..3 {
                let maximum = self.quadrature[axis].atan2(self.radial[axis]);
                let minimum = maximum + PI;
                let extent = self.extent(axis);
                if maximum.rem_euclid(TAU) <= self.sweep {
                    bounds.max[axis] = bounds.max[axis].max(self.center[axis] + extent);
                }
                if minimum.rem_euclid(TAU) <= self.sweep {
                    bounds.min[axis] = bounds.min[axis].min(self.center[axis] - extent);
                }
            }
            bounds
        };
        check_finite(!bounds.is_empty(), "circular curve bounds")?;
        Ok(bounds)
    }
}

fn vector_length(vector: Vec3) -> f64 {
    vector.x.hypot(vector.y).hypot(vector.z)
}

fn arc_fraction(s: f64, length: f64) -> f64 {
    if !length.is_finite() || length <= 0.0 || s.is_nan() {
        return 0.0;
    }
    (s / length).clamp(0.0, 1.0)
}

fn check_finite(finite: bool, what: &'static str) -> Result<(), GeomError> {
    if finite {
        Ok(())
    } else {
        Err(GeomError::NonFinite { what })
    }
}

fn check_length(length: f64, what: &'static str) -> Result<(), GeomError> {
    check_finite(length.is_finite(), what)?;
    if length > 0.0 {
        Ok(())
    } else {
        Err(GeomError::Degenerate {
            what,
            value_mm: length,
        })
    }
}

fn check_tolerance(tol: f64) -> Result<(), GeomError> {
    let what = "curve tolerance";
    check_finite(tol.is_finite(), what)?;
    if tol >= 0.0 {
        Ok(())
    } else {
        Err(GeomError::OutOfRange {
            what,
            value: tol,
            min: 0.0,
            max: f64::MAX,
        })
    }
}

fn check_plane(height: f64, tol: f64, what: &'static str) -> Result<(), GeomError> {
    let distance_mm = height.abs();
    if distance_mm <= tol {
        Ok(())
    } else {
        Err(GeomError::OffPlane { what, distance_mm })
    }
}
