use chipwise_geom::{Aabb3, Point3};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Why an adaptive level left its recorded stock region in place.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub enum AdaptiveGapReason {
    #[serde(rename = "engagement_limited_slot")]
    EngagementLimitedSlot,
    #[serde(rename = "no_legal_helix_in_centre_domain")]
    NoLegalHelix,
    #[serde(rename = "bounded_pocket_front_stalled")]
    BoundedPocketFront,
    #[serde(rename = "bounded_open_front_residue")]
    BoundedOpenFront,
    #[serde(rename = "centre_clearance_margin")]
    CentreClearanceMargin,
    #[serde(rename = "outside_tool_reach")]
    OutsideToolReach,
    #[serde(rename = "no_certified_arrival")]
    NoCertifiedArrival,
    #[serde(rename = "narrower_than_minimum_clearing_width")]
    NarrowerThanMinimumClearingWidth,
}

impl AdaptiveGapReason {
    fn explanation(self) -> &'static str {
        match self {
            Self::EngagementLimitedSlot => "slot too narrow for the engagement setting",
            Self::NoLegalHelix => "pocket has no room for a helix entry",
            Self::BoundedPocketFront => "pocket could not be cleared within the engagement setting",
            Self::BoundedOpenFront => {
                "open area could not be cleared within the engagement setting"
            }
            Self::CentreClearanceMargin => "cutter clearance margin",
            Self::OutsideToolReach => "area outside tool reach",
            Self::NoCertifiedArrival => "no stock-checked arrival to the cutting pass",
            Self::NarrowerThanMinimumClearingWidth => "narrower than the minimum clearing width",
        }
    }
}

/// A level's uncut stock region in the part frame. Opposite ring winding denotes holes.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdaptiveGap {
    pub reason: AdaptiveGapReason,
    pub area_mm2: f64,
    pub rings: Vec<Vec<[f64; 3]>>,
    pub level_depth_mm: f64,
}

impl AdaptiveGap {
    /// Centre of the region's part-frame extents, used as a location witness.
    pub fn location(&self) -> Option<[f64; 3]> {
        let bounds =
            Aabb3::from_points(self.rings.iter().flatten().copied().map(Point3::from_array));
        (!bounds.is_empty()).then(|| bounds.center().to_array())
    }

    pub fn note(&self) -> String {
        let mut note = format!(
            "stock left: {} ({:.2} mm²)",
            self.reason.explanation(),
            self.area_mm2
        );
        if let Some([x, y, z]) = self.location() {
            note.push_str(&format!(" near part X {x:.2}, Y {y:.2}, Z {z:.2} mm"));
        }
        note
    }
}

/// One plain line about the stock an adaptive leaves, with where, for the
/// toolpath's row: the widest region it leaves, if any region is larger
/// than the corners a round tool always leaves. `tool_diameter` names the
/// tool the gaps are too narrow for.
pub(crate) fn stock_left_warning(
    gaps: &[AdaptiveGap],
    tool_diameter: Option<f64>,
) -> Option<Value> {
    // A round tool leaves a crescent in every inside corner; those are not
    // worth a line. A region the size of the tool's own footprint is.
    let least = tool_diameter.map_or(10.0, |diameter| (0.25 * diameter * diameter).max(10.0));
    let gap = gaps
        .iter()
        .filter(|gap| gap.area_mm2 >= least)
        .max_by(|a, b| a.area_mm2.total_cmp(&b.area_mm2))?;
    // A strip's width is close to twice its area over its outline length.
    let perimeter: f64 = gap
        .rings
        .iter()
        .map(|ring| {
            ring.iter()
                .zip(ring.iter().cycle().skip(1))
                .map(|(a, b)| chipwise_trig::hypot(b[0] - a[0], b[1] - a[1]))
                .sum::<f64>()
        })
        .sum();
    let width = (perimeter > 0.0).then(|| 2.0 * gap.area_mm2 / perimeter);
    let fit = matches!(
        gap.reason,
        AdaptiveGapReason::OutsideToolReach
            | AdaptiveGapReason::NarrowerThanMinimumClearingWidth
            | AdaptiveGapReason::CentreClearanceMargin
            | AdaptiveGapReason::NoLegalHelix
            | AdaptiveGapReason::EngagementLimitedSlot
    );
    let size = |mm: f64| {
        if mm >= 1.0 {
            format!("{mm:.0}")
        } else {
            format!("{mm:.1}")
        }
    };
    let text = match (fit, width, tool_diameter) {
        (true, Some(width), Some(diameter)) => format!(
            "Stock left: {} mm gaps too narrow for the {} mm tool",
            size(width),
            size(diameter)
        ),
        (true, Some(width), None) => {
            format!(
                "Stock left: {} mm gaps too narrow for the tool",
                size(width)
            )
        }
        _ => format!("Stock left: {}", gap.reason.explanation()),
    };
    Some(json!({"text": text, "xyzPart": gap.location()}))
}
