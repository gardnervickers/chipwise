//! Independent part-frame CAM acceptance harness.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod benchmark;
pub mod case;
pub mod coupon;
pub mod cusp;
pub mod engagement;
pub mod envelope;
pub mod finding;
pub mod gate;
pub mod lab; // WP-07 Lab
pub mod metrics;
pub mod mutation;
pub mod posted;
pub mod report;
pub mod roughing;
pub mod run;
pub mod sweep;

pub use case::{Case, DisplayBundle, Fixture, NamedTransform, Operation, ToolDefinition};
pub use coupon::cases;
pub use posted::L4Options;
pub use report::CaseReport;
pub use run::{RunOptions, Tier, check_case_with_l4, run_case, run_case_with_l4};

/// Failure to configure or execute an oracle run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The supplied case or options cannot be executed.
    Invalid(String),
    /// A lower-layer oracle could not complete.
    Oracle(String),
    /// The path could not be lowered for the selected mounting.
    Lowering(String),
    /// Posted replay requires a machine profile.
    LevelUnavailable,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(message) => write!(f, "Invalid case or options: {message}"),
            Self::Oracle(message) => write!(f, "Oracle error: {message}"),
            Self::Lowering(message) => write!(f, "Lowering failed: {message}"),
            Self::LevelUnavailable => f.write_str("L4 requires a machine profile"),
        }
    }
}

impl std::error::Error for Error {}
