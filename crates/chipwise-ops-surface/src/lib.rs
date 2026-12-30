//! Adaptive 3D, parallel, waterline, steep and shallow, scallop, pencil, and rest.
//!
//! Owned by WP-25 through WP-28.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod crest;
pub mod guided;
pub mod parallel;
pub mod pencil;
pub mod rest;
pub mod rest_rough;
pub mod ridge;
pub mod scallop;
mod smooth_guide;
pub mod steep_shallow;
pub mod waterline;
