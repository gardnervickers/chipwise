//! Clearance and gouge against fixed part-frame obstacles.
//!
//! | Tool surface | Part | Stock | Fixture or machine |
//! | --- | --- | --- | --- |
//! | Cutting | Gouge below allowance minus tolerance | May cut | Collision below required clearance |
//! | Non-cutting | Collision below required clearance | Collision below required clearance | Collision below required clearance |
//!
//! [clearance] and [swept_clearance] apply the collision cells. [gouge] and
//! [swept_gouge] apply the cutting-part cell. [ClearanceChecker] applies both.
//! All positions and witnesses are in the part frame, lengths are in
//! millimetres, and angles are in radians. The tool axis points from the
//! programmed tip toward the spindle.
//!
//! # Signed distance and tolerance
//!
//! Positive signed distance is a gap. Negative distance witnesses penetration.
//! The boundary measure is the minimum signed point-to-tool distance over the
//! obstacle triangles. The magnitude for a hit describes local penetration
//! into the tool, which can differ from the programmed overtravel at an
//! oblique edge. An interior tool probe and generalized winding also detect
//! burial without a triangle crossing. The reported buried depth is a lower
//! bound witnessed by that probe.
//!
//! Consecutive meridian segments checked against the same obstacle rule are
//! joined through component interfaces and closed on the axis with radial end
//! faces. Fixture and machine checks use the full assembly. Part and stock
//! checks close the queried role at each transition. A standalone disc retains its annular
//! bounds. This gives each queried sub-solid its own boundary, sign, and
//! material probe, including at the ends of a flute or shank. Boundary-point
//! distance uses the nearest meridian projection, equivalent to
//! [chipwise_cutter::Profile::signed_distance]. Cylinder and disc queries
//! specialize the projection and solve constant-height triangle slices
//! directly.
//!
//! Near a tilted ball tip, a triangle's supporting plane may pass close to
//! the tool even when the closest point on the triangle is on an edge or
//! vertex. The enclosing cylinders also overestimate the rounded tip.
//! Projecting the sphere center onto the triangle supplies a candidate
//! witness and a direction for a tighter support plane. For an oblique
//! capped cylinder, alternating projections between the triangle and the
//! cylinder supply candidates and support directions at its side, cap or
//! rim. These projections run in the tool frame and apply at any tilt.
//!
//! In each direction, the smallest triangle vertex projection minus the
//! tool support, with a roundoff allowance, bounds signed distance from
//! below. This holds inside the tool too, since crossing the support plane
//! exits the solid. The full solid supplies the support and measures each
//! witness. A spherical tip on a longer cutter therefore retains its
//! cylinder and cap geometry. If a bound cannot meet the query precision,
//! subdivision uses it alongside the centroid minus covering radius and
//! enclosing-cylinder bounds.
//!
//! Reports include a sampled witness and a lower bound. The separation between
//! them is normally at most the query tolerance, plus floating-point roundoff.
//! Near the decision threshold the narrow phase refines to at most one sixteenth
//! of the requested tolerance, or until it can classify the result. Motion
//! queries also refine around the margin needed to account for interval travel.
//! The narrow phase retains its lower bound at the numerical or work limit.
//! A pose with insufficient evidence of clearance is treated as blocked.
//! For Boolean checks, [ClearanceChecker::pose_clear],
//! [ClearanceChecker::move_clear], and [ClearanceChecker::path_clear] can
//! certify separated bodies directly from their bounds. An inconclusive
//! bound leaves the decision to the distance solver.
//! Tolerance also sets the permitted cutting penetration below allowance and
//! twice the minimum swept subdivision travel. Small distances retain their sign
//! and magnitude, including distances below the tessellation tolerance.
//! For plan-level checks, use the contact share of a
//! [chipwise_geom::tolerance::ToleranceBudget].
//!
//! # Swept certificate
//!
//! The minimum of a family of 1-Lipschitz distances is 1-Lipschitz under
//! maximum material-point travel. If a pose splits a span into prefix and
//! suffix travel bounds whose actual travel for each point sums to at most
//! `D`, the corresponding endpoint lower bounds `c0` and `c1` give
//! `(c0 + c1 - D) / 2`. The same argument applies to the boundary field
//! using the same rigid correspondence for each material point. This requires
//! [PoseCurve] to bound pointwise path length over the span. A bound on
//! endpoint separation alone does not cover motion that turns back.
//!
//! With open meshes, winding occupancy can change across a gap without
//! crossing a triangle. The mesh source bounds winding variation using the
//! oriented boundary edges. If the exterior certificates from both endpoints
//! cannot cover the span, the sweep bounds possible burial with the negative
//! unsigned probe distance. Subdivision or an `Unknown` result preserves
//! conservativeness at the evaluation and travel limits.
//!
//! Motion samples can reuse the obstacle's support planes perpendicular to a
//! tilted tool axis. A plane through the extreme mesh vertices bounds every
//! triangle by convexity. A ray toward the plane can supply a boundary witness
//! close enough to that bound to finish the distance query without visiting
//! triangle candidates. Probe occupancy is still checked independently.
//! For a Cartesian axis and a body beyond an axial end of a filled solid,
//! the closest axial face and transverse radius of the body box bound
//! distance together. A mesh witness can close that gap without subdivision.
//! Sweeps retain the original refinement when the tighter bound could change
//! an interval decision at the classification threshold.
//!
//! # Integration
//!
//! WP-04 can declare this trait below contact's layer and forward each method
//! directly to the matching inherent method on [ClearanceChecker]. An
//! unproved span returns its start index. For adaptive lowering, implement
//! [PoseCurve] with the bound from the actual joint-space interpolation.
//!
//! ```text
//! trait PoseClearance: Send + Sync {
//!     fn pose_margin(&self, tip: Point3, axis: Unit3) -> f64;
//!     fn path_clear(&self, poses: &[(Point3, Unit3)], bounds: &[f64]) -> Result<(), usize>;
//! }
//! ```
//!
//! WP-13 can register a [DistanceSource] adapter as [ObstacleKind::Stock].
//! The adapter supplies occupancy, closest boundary points and conservative
//! triangle candidates for its modeled occupied cells or surface. It can
//! generate those candidates directly from its local stock representation.
//! Source order and the reported face IDs are preserved for diagnostics.

mod access;
pub mod access_map;
mod axial;
mod axial_gouge;
mod body;
mod candidates;
mod checker;
mod extended;
mod level_certificate;
mod narrow;
mod pose_query;
mod removal;
mod removal_cylinder;
mod scene;
mod solid;
mod support;
mod sweep;
mod threshold;

#[cfg(test)]
mod profile;
#[cfg(test)]
#[path = "../tests/clearance_sweep_pruning/mod.rs"]
mod sweep_pruning_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod threshold_tests;

#[cfg(test)]
fn without_motion_pruning<T>(run: impl FnOnce() -> T) -> T {
    axial::without_pruning(run)
}

pub use access::{
    AccessPose, AccessibilityOptions, DirectionAccess, accessibility, accessibility_poses,
    hemisphere,
};
pub use access_map::{
    AccessCell, AccessCellId, AccessMap, AccessPoint, AccessStatus, MapCounters, MapOptions,
    accessibility_map,
};
pub use body::{BodyAssembly, BodyMesh};
pub use checker::ClearanceChecker;
pub use level_certificate::LevelCertificate;
pub use pose_query::{
    ClearanceOptions, ClearanceReport, Contact, GougeReport, GougeTool, ObstacleClearance,
    PoseReport, clearance, clearance_batch, clearance_with_options, gouge, gouge_batch,
};
pub use scene::{
    BoundaryPoint, BoundaryTriangle, ClearanceScene, DistanceSource, MeshSource, ObstacleKind,
    SceneObstacle,
};
pub use sweep::{
    LinearMove, PolylineMove, PoseCurve, SweepOptions, SweepStatus, SweptClearance, SweptGouge,
    SweptReport, swept_clearance, swept_clearance_batch, swept_clearance_status,
    swept_clearance_status_until, swept_gouge, swept_gouge_batch,
};

// WP-11 prepares the complete offset solid instead of splitting by role.
#[path = "level/pose_distance.rs"]
mod level_distance;
pub(crate) use level_distance::{LevelDistance, PreparedLevelDistance, level_probe_span};
