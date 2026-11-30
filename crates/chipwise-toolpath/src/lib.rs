//! Canonical part-frame toolpath, validation, and serialization.
//!
//! Owned by WP-02.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

#[cfg(feature = "camlib")]
pub mod camlib_import;
mod document;
mod geom_shim;
mod model;
mod tolerance_serde;
mod validation;

mod geometry {
    pub(crate) use crate::geom_shim::{Aabb3, Curve3, Point3, Unit3, Vec3};
    pub(crate) use crate::tolerance_serde::{budget_serde, usage_serde};
}

#[cfg(feature = "camlib")]
pub use camlib_import::{ConvertError, from_camlib};
pub use document::{DocumentError, ToolpathDocument};
pub use model::*;
pub use validation::{ValidateOptions, ValidationCode, ValidationError};
