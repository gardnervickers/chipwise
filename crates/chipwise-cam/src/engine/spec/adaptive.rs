//! Adaptive Wavefront: the one roughing toolpath.
//!
//! Every roughing operation plans on the Wavefront planner, which the
//! application registers for the roughing kind. A build without it reports
//! roughing as unavailable instead of planning it some other way.

use crate::engine::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation};

/// The roughing toolpath's client kind.
pub const KIND: &str = "adaptive";
pub const LABEL: &str = "Adaptive Wavefront";
pub const UNAVAILABLE: &str = "Adaptive Wavefront is not available in this build.";

/// Roughing toolpaths of earlier builds. Jobs and requests that name one
/// load as Adaptive Wavefront.
pub const FORMER_KINDS: &[&str] = &[
    "rough3d",
    "adaptive_experimental",
    "adaptive_classic",
    "pocket",
    "pocket_roughing",
];

/// The client kind to show and save for `kind`: Adaptive Wavefront for any
/// former roughing toolpath, otherwise `kind` itself.
pub fn client_kind(kind: &str) -> &str {
    if FORMER_KINDS.contains(&kind) {
        KIND
    } else {
        kind
    }
}

/// Free width for the tool centre below which Adaptive Wavefront leaves a
/// pocket and reports it: cross passes in a narrower strip would all be
/// short moves. Shared by the planner and by the automatic job, which
/// sizes a follow-up tool to it.
pub fn min_clearing_width(radius: f64) -> f64 {
    (0.5 * radius).max(3.0)
}

/// Free width for the tool centre below which a straight strip is cut with
/// trochoidal loops instead of the ordinary passes. Above the minimum
/// clearing width the ordinary passes still fit, but in a strip barely
/// wider than that they shrink to short orbits joined by links.
pub fn trochoid_width(radius: f64) -> f64 {
    (1.25 * radius).max(min_clearing_width(radius))
}

/// Operation setting: cut narrow slots with trochoidal loops. On unless set
/// to `false`; off, narrow strips are left and reported.
pub const TROCHOIDAL_SLOTS: &str = "trochoidal_slots";

/// The largest tool diameter Adaptive Wavefront clears a pocket `span`
/// wide with, leaving `allowance` on each wall: the tool, the allowances
/// and [`min_clearing_width`] must fit across it.
pub fn largest_tool_for(span: f64, allowance: f64) -> f64 {
    let room = span - 2.0 * allowance;
    (room - 3.0).min(room / 1.25)
}

/// The roughing planner of a registry the application has not given
/// Adaptive Wavefront.
pub(crate) struct Unavailable;

impl NextPlanner for Unavailable {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        _: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        Err(crate::engine::input_error(input.operation, UNAVAILABLE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_largest_tool_for_a_pocket_leaves_the_minimum_clearing_width() {
        for span in [8.0, 13.4, 20.0, 60.0] {
            let diameter = largest_tool_for(span, 0.3);
            let free = span - 0.6 - diameter;
            assert!(
                (free - min_clearing_width(0.5 * diameter)).abs() < 1e-9,
                "{span}"
            );
        }
    }

    #[test]
    fn former_roughing_kinds_load_as_adaptive_wavefront() {
        for kind in FORMER_KINDS {
            assert_eq!(client_kind(kind), KIND);
            assert_eq!(
                super::super::spec_for_client(kind).map(|spec| spec.native_kind),
                Some(super::super::targets::ROUGHING),
                "{kind}"
            );
        }
        assert_eq!(client_kind("restRough"), "restRough");
    }
}
