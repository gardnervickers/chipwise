//! Errors at the library boundary.

use std::fmt;

/// Why a library call did not produce its result.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The host canceled the call. Nothing from the interrupted work is kept.
    Canceled,
    /// The part geometry could not be read or analysed.
    InvalidPart(String),
    /// The job could not be read, or does not belong to this part.
    InvalidJob(String),
    /// Planning refused the job as a whole. A single operation that cannot
    /// be planned is reported on that operation, not here.
    Plan(String),
}

impl Error {
    /// A stable identifier for the kind of error. The wording of the message
    /// can change; this cannot.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Canceled => "canceled",
            Self::InvalidPart(_) => "invalid_part",
            Self::InvalidJob(_) => "invalid_job",
            Self::Plan(_) => "plan",
        }
    }

    pub(crate) fn plan(message: String) -> Self {
        if message == chipwise_cam::PLAN_CANCELED {
            Self::Canceled
        } else {
            Self::Plan(message)
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Canceled => formatter.write_str("Canceled."),
            Self::InvalidPart(message) | Self::InvalidJob(message) | Self::Plan(message) => {
                formatter.write_str(message)
            }
        }
    }
}

impl std::error::Error for Error {}
