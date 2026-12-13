//! Cutter-to-mesh contact, gouge, and clearance queries.
//!
//! Owned by WP-10, WP-11, and WP-12.
//!
//! WP-10 provides axial cutter locate at arbitrary orientations, including
//! contact attribution on cutting and non-cutting profile bands.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

// Lets the shared clearance test fixtures name this crate the same way
// from unit tests and integration tests.
#[cfg(test)]
extern crate self as chipwise_contact;

pub mod backend;
pub use backend::ContactBackend;

// WP-12
pub mod clearance;
pub use clearance::{
    AccessPose, AccessibilityOptions, BoundaryPoint, BoundaryTriangle, ClearanceChecker,
    ClearanceOptions, ClearanceReport, ClearanceScene, Contact, DirectionAccess, DistanceSource,
    GougeReport, GougeTool, LevelCertificate, LinearMove, MeshSource, ObstacleClearance,
    ObstacleKind, PolylineMove, PoseCurve, PoseReport, SweepOptions, SweepStatus, SweptClearance,
    SweptGouge, SweptReport, accessibility, accessibility_poses, clearance, clearance_batch,
    clearance_with_options, gouge, gouge_batch, hemisphere, swept_clearance, swept_clearance_batch,
    swept_clearance_status, swept_clearance_status_until, swept_gouge, swept_gouge_batch,
};

// WP-10
pub mod error;
pub mod locate;
pub mod pose;

pub use {
    error::ContactError,
    // `Contact` at the crate root is the clearance witness (WP-12); the
    // locate result is `locate::Contact`, also exported as `LocateContact`.
    locate::{
        AdaptiveInterval, AdaptiveOptions, AdaptivePath, AdaptiveStats, CandidateCull,
        Contact as LocateContact, ContactFeature, Guide, GuideAxes, GuideProjection, LocateGrid,
        LocateQuery, LocatedSample, Locator, PushFibre, RadialMatch, RadialPacket, ScalarCull,
        SimdCull,
    },
    pose::ToolPose,
};

// WP-11
pub mod level;
pub use level::{
    AxisField, ChartLevel, CylinderLevel, Fibre, FibreDirection, LevelChart, LevelContact,
    LevelLoop, LevelOptions, LevelResult, LevelStats, PlanarLevel, UnresolvedReason,
    UnresolvedSpot, build_level, build_level_stack, build_level_stack_with_domains,
};
