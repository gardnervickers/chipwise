//! Cutter-to-mesh contact, gouge, and clearance queries.
//!
//! Owned by WP-10, WP-11, and WP-12.
//!
//! WP-10 provides axial cutter locate at arbitrary orientations, including
//! contact attribution on cutting and non-cutting profile bands.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

// WP-10
pub mod error;
pub mod locate;
pub mod pose;

pub use {
    error::ContactError,
    locate::{Contact, ContactFeature, LocateGrid, LocateQuery, Locator},
    pose::ToolPose,
};
