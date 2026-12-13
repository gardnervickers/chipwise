//! Errors reported by cutter-to-mesh queries.

use std::fmt;

use chipwise_geom::{BoundaryBudget, GeomError, Point3};
use serde::Serialize;

/// A failed contact query or invalid contact configuration.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub enum ContactError {
    /// A chart lift or axis evaluation failed.
    Chart(GeomError),
    /// A coordinate, length, or search limit is not finite.
    NonFinite {
        /// Input or intermediate value that could not be represented.
        what: &'static str,
        /// Part-frame location, when known and finite.
        location: Option<Point3>,
    },
    /// A direction is too short to normalize.
    ZeroDirection {
        /// Name of the direction.
        what: &'static str,
        /// Part-frame reference point.
        location: Point3,
    },
    /// Allowance must be nonnegative.
    InvalidAllowance(f64),
    /// The cutter envelope could not be prepared.
    InvalidCutter(String),
    /// The search limits are reversed or have an unrepresentable span.
    InvalidInterval {
        /// Part-frame guide point.
        location: Point3,
        /// End parameter of the descent.
        t_min: f64,
        /// Start parameter of the descent.
        t_max: f64,
    },
    /// Grid dimensions, spacing or orientation are invalid.
    InvalidGrid {
        /// Part-frame grid origin.
        location: Point3,
        /// Description of the invalid grid argument.
        what: &'static str,
    },
    /// The push direction is not perpendicular to the tool axis.
    InvalidPushDirection {
        /// Part-frame location on the first fibre, when available.
        location: Option<Point3>,
    },
    /// A guide or its refinement options are invalid.
    InvalidGuide {
        /// Part-frame guide location.
        location: Point3,
        /// Description of the invalid input.
        what: &'static str,
    },
    /// The requested contact mode has no implementation in this increment.
    Unsupported {
        /// Part-frame location.
        location: Point3,
        /// Description of the requested mode.
        what: &'static str,
    },
    /// The tool already intersects the mesh at the start of the descent.
    StartInCollision {
        /// Part-frame tool tip at the start limit.
        location: Point3,
        /// Index of a triangle intersecting the tool.
        triangle: u32,
    },
    /// The requested numerical bound cannot be resolved at this scale.
    Precision {
        /// Part-frame guide point.
        location: Point3,
    },
    /// Refining one guide took more steps than any guide should. A surface
    /// that needs more is refused rather than left to run without end.
    WorkLimit {
        /// Part-frame start of the guide.
        location: Point3,
        /// Refinement steps taken.
        steps: usize,
    },
    /// The caller asked the refinement to stop.
    Stopped {
        /// Part-frame query location or start of the guide.
        location: Point3,
    },
    /// A source could not build the boundary needed by the contact query.
    BoundaryBudget {
        /// Part-frame location of the query, when known and finite.
        location: Option<Point3>,
        /// The limit that prevented boundary construction.
        budget: BoundaryBudget,
    },
    /// Invalid clearance input or unrepresentable geometry (WP-12).
    Clearance {
        /// Part-frame location associated with the query.
        location: Point3,
        /// Explanation suitable for a planning error.
        message: String,
    },
}

impl fmt::Display for ContactError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Chart(error) => error.fmt(f),
            Self::NonFinite { what, location } => {
                write!(f, "{what} must be finite")?;
                if let Some(p) = location {
                    write!(f, " at {p}")?;
                }
                Ok(())
            }
            Self::ZeroDirection { what, location } => {
                write!(f, "Give {what} a nonzero direction at {location}")
            }
            Self::InvalidAllowance(s) => {
                write!(f, "Machining allowance must be nonnegative, got {s} mm")
            }
            Self::InvalidCutter(message) => {
                write!(f, "Cannot prepare the cutter profile. {message}")
            }
            Self::InvalidInterval {
                location,
                t_min,
                t_max,
            } => {
                write!(
                    f,
                    "Invalid locate range [{t_min}, {t_max}] mm at {location}"
                )
            }
            Self::InvalidGrid { location, what } => {
                write!(f, "Invalid locate grid at {location}. {what}")
            }
            Self::InvalidPushDirection { location } => {
                write!(f, "Push direction must be perpendicular to the tool axis")?;
                if let Some(p) = location {
                    write!(f, " at {p}")?;
                }
                Ok(())
            }
            Self::InvalidGuide { location, what } => {
                write!(f, "Invalid adaptive guide at {location}. {what}")
            }
            Self::Unsupported { location, what } => write!(f, "{what} at {location}"),
            Self::StartInCollision { location, triangle } => {
                write!(
                    f,
                    "The tool already intersects triangle {triangle} at the start of the descent, tip {location}"
                )
            }
            Self::Precision { location } => {
                write!(
                    f,
                    "Cannot resolve contact within the requested tolerance at {location}"
                )
            }
            Self::WorkLimit { location, steps } => write!(
                f,
                "Contact along one pass needed more than {steps} refinement steps from {location}. \
                 Loosen the tolerance or limit the region"
            ),
            Self::Stopped { location } => write!(f, "Contact sampling stopped at {location}"),
            Self::BoundaryBudget { location, budget } => {
                budget.fmt(f)?;
                if let Some(location) = location {
                    write!(f, " at {location} mm")?;
                }
                Ok(())
            }
            Self::Clearance { location, message } => write!(f, "{message} at {location} mm"),
        }
    }
}

impl std::error::Error for ContactError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Chart(error) => Some(error),
            Self::BoundaryBudget { budget, .. } => Some(budget),
            _ => None,
        }
    }
}

impl From<GeomError> for ContactError {
    fn from(error: GeomError) -> Self {
        Self::Chart(error)
    }
}
