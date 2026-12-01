//! Opt-in conservative GPU radial culling for the contact locator.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

#[cfg(feature = "gpu")]
mod encode;
#[cfg(feature = "gpu")]
mod gpu;
#[cfg(feature = "gpu")]
pub use gpu::{CullStats, GpuCull, InitError};
