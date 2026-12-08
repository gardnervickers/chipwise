use chipwise_geom::{Aabb3, Point3};
use serde::{Deserialize, Serialize};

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
    /// The region is too small or too tight for this cutter, rather than
    /// refused by an engagement, entry or linking limit.
    pub fn cutter_does_not_fit(self) -> bool {
        matches!(
            self,
            Self::OutsideToolReach
                | Self::NarrowerThanMinimumClearingWidth
                | Self::CentreClearanceMargin
        )
    }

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
