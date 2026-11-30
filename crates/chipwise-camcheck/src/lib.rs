//! Independent part-frame CAM acceptance harness.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod case;
pub mod coupon;
pub mod cusp;
pub mod gate;
pub mod metrics;
pub mod mutation;
pub mod report;
pub mod run;
pub mod sweep;

pub use case::{Case, DisplayBundle, Fixture, NamedTransform, Operation, ToolDefinition};
pub use coupon::cases;
pub use report::CaseReport;
pub use run::{RunOptions, Tier, run_case};

/// Failure to configure or execute an oracle run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The supplied case or options cannot be executed.
    Invalid(String),
    /// A lower-layer oracle could not complete.
    Oracle(String),
    /// Posted replay is waiting for lowering and posting.
    LevelUnavailable,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(message) => write!(f, "Invalid case or options: {message}"),
            Self::Oracle(message) => write!(f, "Oracle error: {message}"),
            Self::LevelUnavailable => f.write_str("L4 is not available until WP-04/WP-16"),
        }
    }
}

impl std::error::Error for Error {}
