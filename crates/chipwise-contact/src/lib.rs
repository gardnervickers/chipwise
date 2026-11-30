//! Cutter-to-mesh contact, gouge, and clearance queries.
//!
//! Owned by WP-10, WP-11, and WP-12.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

// WP-12
pub mod clearance;
pub use clearance::{
    AccessibilityOptions, BoundaryPoint, BoundaryTriangle, ClearanceChecker, ClearanceOptions,
    ClearanceReport, ClearanceScene, Contact, ContactError, DirectionAccess, DistanceSource,
    GougeReport, GougeTool, LinearMove, MeshSource, ObstacleClearance, ObstacleKind, PolylineMove,
    PoseCurve, PoseReport, SweepOptions, SweepStatus, SweptClearance, SweptGouge, SweptReport,
    ToolPose, accessibility, clearance, clearance_batch, clearance_with_options, gouge,
    gouge_batch, hemisphere, swept_clearance, swept_clearance_batch, swept_gouge,
};
