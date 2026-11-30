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

// The WP-01 swap replaced the geom_shim re-export with the import below and
// removed the tolerance_serde re-export, `mod geom_shim;`, and `mod tolerance_serde;`.
// It removed `usage_serde` from model.rs's geometry import and
// `#[serde(with = "usage_serde")]` from Toolpath::tolerance.
// It also removed `#[serde(with = "crate::geometry::budget_serde")]` from
// ValidateOptions::budget and the shim's direct glam dependency in Cargo.toml.
mod geometry {
    pub(crate) use chipwise_geom::{Aabb3, Curve3, Point3, Unit3, Vec3};
}

#[cfg(feature = "camlib")]
pub use camlib_import::{ConvertError, from_camlib};
pub use document::{DocumentError, ToolpathDocument};
pub use model::*;
pub use validation::{ValidateOptions, ValidationCode, ValidationError};
