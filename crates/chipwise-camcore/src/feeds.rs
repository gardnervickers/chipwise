//! Nominal operation feeds, canonical assignment, and stock and TCP reporting.

mod assignment;
pub mod engagement;
mod nominal;
pub mod rotary;

pub use assignment::{AssignmentMode, AssignmentPolicy, CornerReduction, assign_feeds};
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
    /// Stock replay or sampling failed.
    Stock(chipwise_stockview::StockError),
    /// The candidate collides with stock and its successor cannot be accepted.
    Collisions(Vec<chipwise_sim::stock::Collision>),
}

impl fmt::Display for FeedsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(message) => f.write_str(message),
            Self::UnknownMaterial(name) => write!(f, "Unknown material profile {name:?}"),
            Self::UnknownToolFamily(name) => write!(f, "No calculator family for {name:?}"),
            Self::Calculator(error) => error.fmt(f),
            Self::InvalidToolpath(errors) => write!(f, "Toolpath validation failed: {errors:?}"),
            Self::Stock(error) => error.fmt(f),
            Self::Collisions(collisions) => {
                write!(f, "Stock replay found {} collisions", collisions.len())
            }
        }
    }
}

impl std::error::Error for FeedsError {}

impl From<chipwise_feeds::FeedsError> for FeedsError {
    fn from(value: chipwise_feeds::FeedsError) -> Self {
        Self::Calculator(value)
    }
}

impl From<chipwise_stockview::StockError> for FeedsError {
    fn from(value: chipwise_stockview::StockError) -> Self {
        Self::Stock(value)
    }
}

fn positive(value: f64, message: &'static str) -> Result<(), FeedsError> {
    if value.is_finite() && value > 0.0 {
        Ok(())
    } else {
        Err(FeedsError::InvalidInput(message))
    }
}
