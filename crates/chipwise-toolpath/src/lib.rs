//! Canonical part-frame toolpath, validation, and serialization.
//!
//! Owned by WP-02.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod clearance;
pub mod composition;
mod document;
mod model;
mod spline;
mod validation;

mod geometry {
    pub(crate) use chipwise_geom::{Aabb3, Curve3, Point3, Unit3, Vec3};
}

pub use document::{DocumentError, ToolpathDocument};
pub use model::*;
pub use spline::{CubicSpline, SplineError, SplinePolyline};
pub use validation::{ValidateOptions, ValidationCode, ValidationError};
