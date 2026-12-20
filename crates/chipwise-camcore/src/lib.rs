//! Operation framework for charts, patterns, axis policies, linking, and ordering.
//!
//! Owned by WP-14, WP-15, and WP-17.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod axis;
pub mod chart;
pub mod feeds;
pub mod link;
mod motion;
pub mod pattern;
pub mod pipeline;
pub mod select;
