//! Nominal operation feeds, canonical assignment, and TCP rate-cap reporting.

mod assignment;
mod nominal;
pub mod rotary;
mod thread;
pub use thread::ThreadFeed;

pub use assignment::{AssignmentMode, AssignmentPolicy, assign_feeds, cycle_feed};
pub use chipwise_feeds::{SurfaceRates, SurfaceRatesInput, surface_rates};
pub use nominal::{
    CutReadouts, EngagementBounds, EngagementInput, FacingLimitBasis, FacingLimits, OperationClass,
    OperationFeeds, OperationInput, RadialEngagement, calculate_operation,
    calculate_operation_with_facing_limits, calculator_family,
};

use std::fmt;

/// A feed planning, input, or stock replay failure.
#[derive(Debug)]
#[non_exhaustive]
pub enum FeedsError {
    /// An input is outside its supported numerical range or is incompatible with the operation.
    InvalidInput(&'static str),
    /// The material is absent from the bundled calculator catalog.
    UnknownMaterial(String),
    /// The tool has no supported calculator family.
    UnknownToolFamily(String),
    /// Failure reported by the calculator, including its closest attempt when available.
    Calculator(chipwise_feeds::FeedsError),
    /// Canonical validation errors in deterministic source order.
    InvalidToolpath(Vec<chipwise_toolpath::ValidationError>),
}

impl fmt::Display for FeedsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(message) => f.write_str(message),
            Self::UnknownMaterial(name) => write!(f, "Unknown material profile {name:?}"),
            Self::UnknownToolFamily(name) => write!(f, "No calculator family for {name:?}"),
            Self::Calculator(error) => error.fmt(f),
            Self::InvalidToolpath(errors) => write!(f, "Toolpath validation failed: {errors:?}"),
        }
    }
}

impl std::error::Error for FeedsError {}

impl From<chipwise_feeds::FeedsError> for FeedsError {
    fn from(value: chipwise_feeds::FeedsError) -> Self {
        Self::Calculator(value)
    }
}

fn positive(value: f64, message: &'static str) -> Result<(), FeedsError> {
    if value.is_finite() && value > 0.0 {
        Ok(())
    } else {
        Err(FeedsError::InvalidInput(message))
    }
}
