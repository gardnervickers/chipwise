//! Errors at the library boundary.

use std::fmt;

use chipwise_finding::Finding;

/// Why a library call did not produce its result.
#[derive(Clone, Debug, PartialEq)]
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
    /// The machines a host supplied could not be installed.
    Catalog(String),
    /// A result was made from another document snapshot or another plan.
    Stale,
    /// A setup could not be replayed. Each finding says why, located where
    /// the layer that failed knows the place.
    Simulation(Vec<Finding>),
    /// Posting is refused while these stand: each is a blocking finding or
    /// a plan-level reason, as one line.
    Blocked(Vec<String>),
    /// The post could not write a verified program.
    Post(String),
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
            Self::Catalog(_) => "catalog",
            Self::Stale => "stale",
            Self::Simulation(_) => "simulation",
            Self::Blocked(_) => "blocked",
            Self::Post(_) => "post",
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
            Self::Stale => {
                formatter.write_str("The result does not match this document snapshot or plan.")
            }
            Self::Blocked(reasons) => {
                write!(formatter, "Posting is blocked: {}", reasons.join("; "))
            }
            Self::Simulation(findings) => {
                for (index, finding) in findings.iter().enumerate() {
                    if index > 0 {
                        formatter.write_str("; ")?;
                    }
                    formatter.write_str(&finding.text())?;
                    if let Some(op) = &finding.op {
                        write!(formatter, " in {op}")?;
                    }
                    if let Some(line) = finding.line {
                        write!(formatter, " on line {line}")?;
                    }
                }
                Ok(())
            }
            Self::InvalidPart(message)
            | Self::InvalidJob(message)
            | Self::Plan(message)
            | Self::Catalog(message)
            | Self::Post(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for Error {}
