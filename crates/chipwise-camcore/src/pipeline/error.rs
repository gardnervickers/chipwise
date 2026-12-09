//! Planning failure diagnostics.

use std::fmt;

use chipwise_contact::{Contact, ContactError};
use chipwise_geom::Point3;
use chipwise_toolpath::OpId;

use super::PoseHit;
use crate::axis::AccessRefusal;

/// The stage that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Stage {
    /// Chart mapping or lift.
    Chart,
    /// Pass generation.
    Pattern,
    /// Desired tool-axis selection.
    AxisPolicy,
    /// Reachable-axis projection.
    Admissibility,
    /// Cutter contact.
    Contact,
    /// Assembly and cutter clearance.
    Clearance,
    /// Axis smoothing and re-resolution.
    Smoothing,
    /// Optional fitting of checked cutting curves.
    Fitting,
    /// Entry, exit and inter-pass motion.
    Linking,
    /// Canonical toolpath validation.
    Validation,
}

/// Stable classification of a planning error.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum PlanErrorKind {
    /// The operation or one of its inputs is invalid.
    InvalidInput,
    /// The cutter pitch cannot produce the selected thread.
    ThreadPitchMismatch {
        /// Catalog cutter pitch in millimetres per revolution.
        tool_pitch_mm: f64,
        /// Feature thread pitch in millimetres per revolution.
        thread_pitch_mm: f64,
    },
    /// The requested region has no usable motion.
    RegionEmpty,
    /// No incoming stock in the selected removal region within the planning tolerance.
    NoMaterialRemaining,
    /// Required tolerance could not be met.
    ToleranceNotAchievable,
    /// Holding tabs could not be placed on the contour.
    HoldingTabPlacement,
    /// The requested planar stock section exceeds the sampling budget.
    StockSectionLimit,
    /// The operation was cancelled.
    Cancelled,
    /// The requested orientation cannot be reached.
    UnreachableOrientation {
        /// Angular distance to the nearest reachable axis, in radians.
        error_rad: f64,
    },
    /// Accessibility search left no traversable cutting piece.
    AccessiblePath(Box<AccessRefusal>),
    /// A pose or sweep did not meet or could not certify clearance.
    CollisionUnresolved,
    /// A fixture witness blocked an axial hole cycle.
    HoleFixtureCollision {
        /// Scene obstacle name.
        fixture: String,
        /// Contact witness on the fixture in the part frame.
        contact_at: Point3,
        /// Axial withdrawal that would place the entire assembly above this fixture.
        lift_mm: Option<f64>,
    },
    /// No allowed entry could be certified for the start of this cut.
    NoAdmissibleEntry,
    /// Incoming stock exceeds the operation's finishing limits.
    ExcessFinishStock,
    /// The underlying contact query failed.
    Contact(Box<ContactError>),
    /// Canonical toolpath validation failed.
    Validation,
}

/// The dimension of a finishing stock limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinishStockLimit {
    /// Axial stock depth above the programmed floor.
    Depth,
    /// Radial stock engagement on the cutter's flank.
    Width,
}

/// An operation failure with the stage, part-frame location and a readable reason.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanError {
    /// Operation that owns the failed work.
    pub op: OpId,
    /// Stage that detected the failure.
    pub stage: Stage,
    /// Part-frame location in mm, where available.
    pub location: Option<Point3>,
    /// Stable reason for programmatic handling.
    pub kind: PlanErrorKind,
    /// Finishing limit involved in a stock refusal, when known.
    pub finish_stock_limit: Option<FinishStockLimit>,
    /// Contact that proves an assembly clearance violation at this pose.
    pub assembly_contact: Option<Box<Contact>>,
    /// Machine body or travel finding that blocked this pose or chord.
    pub pose_hit: Option<Box<PoseHit>>,
    /// Explanation suitable for a machinist.
    pub message: String,
}

impl PlanError {
    /// Build an error in the context of an operation.
    pub fn new(
        op: &OpId,
        stage: Stage,
        location: Option<Point3>,
        kind: PlanErrorKind,
        message: impl Into<String>,
    ) -> Self {
        Self {
            op: op.clone(),
            stage,
            location,
            kind,
            finish_stock_limit: None,
            assembly_contact: None,
            pose_hit: None,
            message: message.into(),
        }
    }

    /// A pose or chord the machine cannot make, with the provider's finding.
    pub fn machine(op: &OpId, stage: Stage, hit: PoseHit) -> Self {
        let mut error = Self::new(
            op,
            stage,
            Some(hit.location),
            PlanErrorKind::CollisionUnresolved,
            format!("The machine cannot make this move: {hit}."),
        );
        error.pose_hit = Some(Box::new(hit));
        error
    }

    pub(super) fn contact(
        op: &OpId,
        stage: Stage,
        fallback: Option<Point3>,
        error: ContactError,
    ) -> Self {
        if let ContactError::Stopped { location } = error {
            return Self::new(
                op,
                stage,
                Some(location),
                PlanErrorKind::Cancelled,
                "Planning was cancelled.",
            );
        }
        let location = match &error {
            ContactError::NonFinite { location, .. }
            | ContactError::InvalidPushDirection { location, .. } => *location,
            ContactError::ZeroDirection { location, .. }
            | ContactError::InvalidInterval { location, .. }
            | ContactError::InvalidGrid { location, .. }
            | ContactError::InvalidGuide { location, .. }
            | ContactError::Unsupported { location, .. }
            | ContactError::StartInCollision { location, .. }
            | ContactError::Precision { location, .. }
            | ContactError::WorkLimit { location, .. }
            | ContactError::Clearance { location, .. } => Some(*location),
            _ => None,
        };
        let message = error.to_string();
        Self::new(
            op,
            stage,
            location.or(fallback),
            PlanErrorKind::Contact(Box::new(error)),
            message,
        )
    }
}

impl fmt::Display for PlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({:?})", self.op.0, self.stage)?;
        if let Some(location) = self.location {
            write!(f, " at {location} mm")?;
        }
        write!(f, " — {}", self.message)
    }
}

impl std::error::Error for PlanError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.kind {
            PlanErrorKind::Contact(error) => Some(error.as_ref()),
            _ => None,
        }
    }
}
