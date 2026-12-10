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
/// sizes a follow-up tool to it. Never under 3 mm for a tool of 8 mm and
/// up; a smaller tool takes strips down to three quarters of its radius,
/// such as the crescent a round bar leaves beside a small part.
pub fn min_clearing_width(radius: f64) -> f64 {
    (0.5 * radius).max((0.75 * radius).min(3.0))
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

/// Operation setting: the locked tool orientations one roughing operation
/// cuts from in turn, each against the stock the ones before it left (3+2
/// roughing, or 3+1 on a machine with one rotary axis). A list of
/// orientations as `Operation::orientation` takes them.
pub const ORIENTATIONS: &str = "orientations";
/// The [`ORIENTATIONS`] value that asks planning to choose them from the
/// stock each one reaches.
pub const AUTOMATIC_ORIENTATIONS: &str = "auto";

/// Where the tool keeps to a picked machining boundary: `"inside"` (the
/// default) keeps the whole tool inside it, `"center"` lets the tool centre
/// reach it and `"outside"` lets the whole tool pass it, with the wall
/// allowance and [`min_clearing_width`] of room to run beside a wall the
/// boundary was picked on. Read from the operation's resolved geometry, or
/// else from its settings.
pub const BOUNDARY_CONTAINMENT: &str = "boundary_containment";

/// Millimetres the machining boundary is moved outward (inward when
/// negative) after the tool containment is applied. Read from the
/// operation's resolved geometry, or else from its settings.
pub const BOUNDARY_OFFSET: &str = "boundary_offset_mm";

/// The largest tool diameter Adaptive Wavefront clears a pocket `span`
/// wide with, leaving `allowance` on each wall: the tool, the allowances
/// and [`min_clearing_width`] must fit across it.
pub fn largest_tool_for(span: f64, allowance: f64) -> f64 {
    let room = span - 2.0 * allowance;
    // The free width left beside the tool shrinks as the tool grows, and
    // the width it needs does not: the largest tool is where they meet.
    let fits = |tool: f64| room - tool >= min_clearing_width(0.5 * tool);
    let (mut low, mut high) = (0.0, room.max(0.0));
    if !fits(low) {
        return 0.0;
    }
    for _ in 0..60 {
        let mid = 0.5 * (low + high);
        if fits(mid) {
            low = mid;
        } else {
            high = mid;
        }
    }
    low
}

/// Room (mm) the kernel keeps between a proposed link and the stock, and
/// its helix entries from the walls, for a tool of `radius`.
pub fn link_clearance(radius: f64) -> f64 {
    0.05 + 2.5 * radius / 24.0
}

/// The largest tool diameter Adaptive Wavefront enters a round bore of
/// `diameter` with, leaving `allowance` on the wall: the tool-centre circle
/// must hold the kernel's smallest helix and its minimum clearing width.
pub fn largest_tool_for_bore(diameter: f64, allowance: f64) -> f64 {
    let fits = |tool: f64| {
        let radius = 0.5 * tool;
        let room = 0.5 * diameter - allowance - radius;
        room >= chipwise_adaptive::min_helix_room(radius, link_clearance(radius))
            && 2.0 * room >= min_clearing_width(radius)
    };
    let (mut low, mut high) = (0.0, diameter);
    if !fits(low) {
        return 0.0;
    }
    for _ in 0..60 {
        let mid = 0.5 * (low + high);
        if fits(mid) {
            low = mid;
        } else {
            high = mid;
        }
    }
    low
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

    // A 16 mm bore with 0.3 mm on the wall leaves a 12 mm tool's centre
    // 1.7 mm of radius, short of its 1.5 mm orbit inside a 0.675 mm wall
    // inset; an 8 mm tool has 3.7 mm.
    #[test]
    fn the_largest_tool_for_a_bore_leaves_room_for_a_helix() {
        let largest = largest_tool_for_bore(16.0, 0.3);
        assert!((8.0..12.0).contains(&largest), "{largest}");
        let radius = 0.5 * largest;
        let room = 8.0 - 0.3 - radius;
        let needed = chipwise_adaptive::min_helix_room(radius, link_clearance(radius));
        assert!((room - needed).abs() < 1e-6, "{room} {needed}");
        // A 2 mm bore with 0.3 mm on its wall fits no cutter of 1 mm.
        assert!(largest_tool_for_bore(2.0, 0.3) < 1.0);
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
