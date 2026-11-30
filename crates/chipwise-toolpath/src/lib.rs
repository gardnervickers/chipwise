//! Canonical part-frame toolpath, validation, and serialization.
//!
//! Owned by WP-02.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

#[cfg(feature = "camlib")]
pub mod camlib_import;
mod document;
mod model;
mod validation;

mod geometry {
    pub(crate) use chipwise_geom::{Aabb3, Curve3, Point3, Unit3, Vec3};
}

#[cfg(feature = "camlib")]
pub use camlib_import::{ConvertError, from_camlib};
pub use document::{DocumentError, ToolpathDocument};
pub use model::*;
pub use validation::{ValidateOptions, ValidationCode, ValidationError};
