//! Errors from geometry construction and evaluation.

use serde::Serialize;
use std::fmt;

/// A resource limit that prevented construction of a boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[non_exhaustive]
pub enum BoundaryBudget {
    /// A sampled contour would require too many lattice points.
    LatticePoints {
        /// Maximum supported number of lattice points.
        limit: usize,
    },
    /// A contour would contain too many triangles.
    Triangles {
        /// Maximum supported number of triangles.
        limit: usize,
    },
}

impl BoundaryBudget {
    /// The maximum count for this boundary representation.
    pub const fn limit(self) -> usize {
        match self {
            Self::LatticePoints { limit } | Self::Triangles { limit } => limit,
        }
    }

    /// Stable name for the unit of the limit.
    pub const fn unit(self) -> &'static str {
        match self {
            Self::LatticePoints { .. } => "lattice_points",
            Self::Triangles { .. } => "triangles",
        }
    }
}

impl fmt::Display for BoundaryBudget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let unit = match self {
            Self::LatticePoints { .. } => "lattice points",
            Self::Triangles { .. } => "triangles",
        };
        write!(
            f,
            "Geometry exceeds the planning boundary budget of {} {unit}",
            self.limit()
        )
    }
}

impl std::error::Error for BoundaryBudget {}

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
    /// A rotation or vector has an invalid unit length.
    NotUnit {
        /// The rotation or vector being checked.
        what: &'static str,
        /// The measured length.
        length: f64,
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
    /// Two directions do not span a plane.
    Parallel {
        /// The directions being checked.
        what: &'static str,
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
            Self::NotUnit { what, length } => {
                write!(f, "{what} must have unit length, got {length}")
            }
            Self::OffPlane { what, distance_mm } => {
                write!(f, "{what} is {distance_mm} mm off its plane")
            }
            Self::RadiusMismatch { start_mm, end_mm } => write!(
                f,
                "start radius {start_mm} mm and end radius {end_mm} mm differ by {} mm",
                (start_mm - end_mm).abs()
            ),
            Self::Parallel { what } => write!(f, "{what} are parallel"),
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
