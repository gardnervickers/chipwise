use std::fmt;

use serde::{Deserialize, Serialize};

/// Invalid geometry, catalog data, or arguments to a profile operation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CutterError {
    /// No segments define the cutter.
    EmptyProfile,
    /// The first segment must begin on the tool axis.
    OffAxisStart {
        /// Start radius in millimetres.
        radius: f64,
    },
    /// Consecutive segments must meet within the profile join tolerance.
    Gap {
        /// Index of the segment whose start is disconnected.
        segment: usize,
    },
    /// A segment coordinate is NaN or infinite.
    NonFiniteCoordinate {
        /// Index of the affected segment.
        segment: usize,
        /// Coordinate within the segment.
        field: String,
    },
    /// The meridian passes outside the radial half-plane.
    NegativeRadius {
        /// Index of the affected segment.
        segment: usize,
    },
    /// The meridian reverses axial direction.
    DecreasingZ {
        /// Index of the affected segment.
        segment: usize,
    },
    /// Segment endpoints coincide.
    DegenerateSegment {
        /// Index of the affected segment.
        segment: usize,
    },
    /// Arc endpoints must lie on the same positive-radius circle.
    InvalidArcRadius {
        /// Index of the affected arc.
        segment: usize,
    },
    /// The profile has no radius or no axial extent.
    DegenerateProfile,
    /// A required catalog dimension is absent.
    MissingDimension {
        /// Qualified field name.
        field: String,
    },
    /// A supplied dimension or angle was unusable.
    InvalidDimension {
        /// Field name.
        field: String,
        /// Machinist-readable reason.
        message: String,
    },
    /// A holder ID could not be resolved.
    UnresolvedHolder {
        /// Holder ID from the tool definition.
        id: String,
    },
    /// A Minkowski allowance must be finite and non-negative.
    InvalidAllowance {
        /// Supplied allowance in millimetres.
        allowance: f64,
    },
    /// The allowance operation could not represent the resulting geometry.
    OffsetGeometry {
        /// Machinist-readable reason.
        message: String,
    },
    /// The requested chordal tolerance is unusable at this scale.
    InvalidTolerance {
        /// Requested chordal deviation in millimetres.
        tolerance: f64,
    },
}

impl fmt::Display for CutterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyProfile => f.write_str("The cutter profile has no segments."),
            Self::OffAxisStart { radius } => {
                write!(
                    f,
                    "The cutter profile must start on the tool axis (radius {radius} mm)."
                )
            }
            Self::Gap { segment } => {
                write!(
                    f,
                    "Profile segment {segment} does not meet the preceding segment."
                )
            }
            Self::NonFiniteCoordinate { segment, field } => {
                write!(
                    f,
                    "Profile segment {segment} has a non-finite {field} coordinate."
                )
            }
            Self::NegativeRadius { segment } => {
                write!(f, "Profile segment {segment} crosses into negative radius.")
            }
            Self::DecreasingZ { segment } => {
                write!(
                    f,
                    "Profile segment {segment} reverses direction along the tool axis."
                )
            }
            Self::DegenerateSegment { segment } => {
                write!(f, "Profile segment {segment} has coincident endpoints.")
            }
            Self::InvalidArcRadius { segment } => {
                write!(
                    f,
                    "The endpoints of arc {segment} are not on the same nonzero circle."
                )
            }
            Self::DegenerateProfile => {
                f.write_str("The cutter profile must have positive radius and axial extent.")
            }
            Self::MissingDimension { field } => write!(f, "Enter the tool dimension {field}."),
            Self::InvalidDimension { field, message } => write!(f, "{field}: {message}"),
            Self::UnresolvedHolder { id } => write!(f, "The tool's holder '{id}' is missing."),
            Self::InvalidAllowance { allowance } => {
                write!(
                    f,
                    "Allowance {allowance} mm must be finite and non-negative."
                )
            }
            Self::OffsetGeometry { message } => write!(f, "Cannot offset the profile: {message}"),
            Self::InvalidTolerance { tolerance } => {
                write!(
                    f,
                    "Chordal tolerance {tolerance} mm cannot be used on this profile."
                )
            }
        }
    }
}

impl std::error::Error for CutterError {}
