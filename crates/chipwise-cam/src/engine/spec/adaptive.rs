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

/// The kernel's rule, which the roughing sections also leave room for.
pub use chipwise_adaptive::min_clearing_width;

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

/// Operation setting: leave every recognized hole along the tool axis for
/// its hole operation. Off unless set to `true`; off, the bores the tool
/// reaches are cleared like any other cavity.
pub const RESERVE_HOLES: &str = "reserve_holes";

/// Operation setting: every fresh entry approaches from outside the stock.
/// Off unless set to `true`; off, the planner chooses each entry.
pub const OUTSIDE_ONLY: &str = "outside_only";

/// How Adaptive Wavefront traverses roughing levels.
pub const TRAVERSAL: &str = "traversal";

/// Order of cuts within a pocket or across adjacent shelves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Traversal {
    #[default]
    LevelFirst,
    DepthFirst,
    Compare,
}

/// Orders actually committed in groups of levels with a depth-first proposal.
/// Each group counts once, even when a smaller core was tried before commit.
/// Two zeroes mean that only the ordinary level schedule was available.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraversalUse {
    pub level_first: usize,
    pub depth_first: usize,
}

impl Traversal {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LevelFirst => "levelFirst",
            Self::DepthFirst => "depthFirst",
            Self::Compare => "compare",
        }
    }

    /// Read the authored or resolved choice. An unset choice is level first.
    pub fn parse(value: Option<&serde_json::Value>) -> Result<Self, String> {
        let Some(value) = value else {
            return Ok(Self::default());
        };
        [Self::LevelFirst, Self::DepthFirst, Self::Compare]
            .into_iter()
            .find(|choice| value.as_str() == Some(choice.as_str()))
            .ok_or_else(|| "Choose a supported roughing order.".into())
    }
}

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
    fn unclaimed(&self) -> crate::engine::Unclaimed {
        crate::engine::Unclaimed::PLACEHOLDER
    }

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
    fn traversal_reads_the_three_exact_wire_values() {
        use serde_json::json;

        assert_eq!(Traversal::parse(None), Ok(Traversal::LevelFirst));
        for (choice, value) in [
            (Traversal::LevelFirst, "levelFirst"),
            (Traversal::DepthFirst, "depthFirst"),
            (Traversal::Compare, "compare"),
        ] {
            assert_eq!(Traversal::parse(Some(&json!(value))), Ok(choice));
            assert_eq!(choice.as_str(), value);
        }
        for invalid in [
            json!(null),
            json!(true),
            json!("depth_first"),
            json!("raster"),
        ] {
            assert!(Traversal::parse(Some(&invalid)).is_err(), "{invalid}");
        }
    }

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
}
