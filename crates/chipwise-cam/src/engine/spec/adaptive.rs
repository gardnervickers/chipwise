//! Fixed-axis adaptive roughing.

use crate::engine::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation};

/// The adaptive roughing toolpath's client kind.
pub const KIND: &str = "adaptive";
pub const LABEL: &str = "Adaptive Roughing";
pub const UNAVAILABLE: &str = "Adaptive Roughing is not available in this build.";

/// Conservative room for automatic tool selection and section sizing.
pub use chipwise_adaptive::min_clearing_width;

/// Operation setting: leave every recognized hole along the tool axis for
/// its hole operation. Off unless set to `true`; off, the bores the tool
/// reaches are cleared like any other cavity.
pub const RESERVE_HOLES: &str = "reserve_holes";

/// Operation setting: every fresh entry approaches from outside the stock.
/// Off unless set to `true`; off, the planner chooses each entry.
pub const OUTSIDE_ONLY: &str = "outside_only";

/// Rate for an unretracted, clear return in mm/min. Adaptive currently
/// rolls into and out of each cut at cutting feed. In particular, neither
/// the plunge nor the ramp rate is a lead rate.
pub fn default_no_engagement_feed(cutting: f64, lead_in: f64, lead_out: f64) -> f64 {
    cutting.max(lead_in).max(lead_out)
}

/// Maximum length along a low route, in mm. Automatic limits detours to
/// five cutter diameters. The explicit policies either seek all low
/// returns or require a lift, so neither needs an inferred length.
pub fn default_stay_down_distance(
    diameter: f64,
    policy: Option<super::heights::Retraction>,
) -> Option<f64> {
    policy.is_none().then_some(5.0 * diameter)
}

/// What happened at a selected opening, in operation coordinates (mm).
/// An absent fallback reason means that both approach and cut were accepted.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartUse {
    pub site: [f64; 3],
    pub fallback_reason: Option<String>,
}

/// Order of roughing levels.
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
/// reach it and `"overhang"` lets the center pass it by one radius.
/// `"exterior_only"` selects the complement within the stock domain.
pub const BOUNDARY_CONTAINMENT: &str = "boundary_containment";

/// Additional millimetres applied to the boundary. Positive moves inward
/// for Inside and expands the outline for the other modes.
pub const BOUNDARY_OFFSET: &str = "boundary_offset_mm";

/// Estimated maximum tool diameter for a pocket of width `span`.
/// Reserve `allowance` at each wall and [`min_clearing_width`] for entry.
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

/// Estimated maximum tool diameter for a round bore of `diameter`.
/// Reserve `allowance` at the wall and room for the smallest helix and
/// minimum clearing width.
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

/// Placeholder until the application registers the adaptive planner.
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
    fn automatic_return_uses_the_fastest_stroke_and_five_diameters() {
        use crate::engine::spec::heights::Retraction;
        for (cut, enter, exit) in [(900., 60., 400.), (400., 900., 60.), (60., 400., 900.)] {
            assert_eq!(default_no_engagement_feed(cut, enter, exit), 900.);
        }
        for (diameter, limit) in [(6., 30.), (3.175, 15.875)] {
            assert_eq!(default_stay_down_distance(diameter, None), Some(limit));
            for policy in [Retraction::Minimum, Retraction::Full] {
                assert_eq!(default_stay_down_distance(diameter, Some(policy)), None);
            }
        }
    }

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
