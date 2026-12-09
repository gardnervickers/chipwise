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

    /// Length of the region's outline, holes included.
    fn perimeter_mm(&self) -> f64 {
        self.rings
            .iter()
            .map(|ring| {
                ring.iter()
                    .zip(ring.iter().cycle().skip(1))
                    .map(|(a, b)| chipwise_trig::hypot(b[0] - a[0], b[1] - a[1]))
                    .sum::<f64>()
            })
            .sum()
    }

    /// The short side of the rectangle with the region's area and outline
    /// length: the width of a slot, exactly when the region is a rectangle.
    pub fn width_mm(&self) -> Option<f64> {
        let half = 0.5 * self.perimeter_mm();
        let spread = half * half - 4.0 * self.area_mm2;
        (half > 0.0 && spread >= 0.0).then(|| 0.5 * (half - spread.sqrt()))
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

/// The largest region of a refusal's stock, which says more about why the
/// tool cut nothing than whichever sliver the kernel happened to list first.
pub(crate) fn largest(gaps: &[AdaptiveGap]) -> Option<&AdaptiveGap> {
    gaps.iter()
        .max_by(|a, b| a.area_mm2.total_cmp(&b.area_mm2))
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
    let perimeter = gap.perimeter_mm();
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

/// Gaps that lie over one another at several levels, as one place: the
/// largest gap there, and the depths of its levels.
pub struct GapPlace<'a> {
    pub gap: &'a AdaptiveGap,
    pub depths: Vec<f64>,
}

/// The places stock is left, each once however many levels leave it.
/// Gaps whose footprints overlap, within half a millimetre, are one place.
pub fn places(gaps: &[AdaptiveGap]) -> Vec<GapPlace<'_>> {
    let footprint = |gap: &AdaptiveGap| {
        let bounds =
            Aabb3::from_points(gap.rings.iter().flatten().copied().map(Point3::from_array));
        (!bounds.is_empty()).then(|| {
            [
                bounds.min.x - 0.5,
                bounds.min.y - 0.5,
                bounds.max.x + 0.5,
                bounds.max.y + 0.5,
            ]
        })
    };
    let boxes: Vec<_> = gaps.iter().map(footprint).collect();
    let mut place: Vec<usize> = (0..gaps.len()).collect();
    fn root(place: &mut [usize], mut i: usize) -> usize {
        while place[i] != i {
            place[i] = place[place[i]];
            i = place[i];
        }
        i
    }
    for i in 0..gaps.len() {
        for j in i + 1..gaps.len() {
            let (Some(a), Some(b)) = (boxes[i], boxes[j]) else {
                continue;
            };
            if a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3] {
                let (a, b) = (root(&mut place, i), root(&mut place, j));
                place[a.max(b)] = a.min(b);
            }
        }
    }
    let mut out: Vec<(usize, GapPlace<'_>)> = Vec::new();
    for (i, gap) in gaps.iter().enumerate() {
        let id = root(&mut place, i);
        match out.iter_mut().find(|(known, _)| *known == id) {
            Some((_, place)) => {
                if gap.area_mm2 > place.gap.area_mm2 {
                    place.gap = gap;
                }
                place.depths.push(gap.level_depth_mm);
            }
            None => out.push((
                id,
                GapPlace {
                    gap,
                    depths: vec![gap.level_depth_mm],
                },
            )),
        }
    }
    out.into_iter().map(|(_, place)| place).collect()
}

#[cfg(test)]
mod place_tests {
    use super::*;

    fn square(x: f64, y: f64, z: f64, area: f64) -> AdaptiveGap {
        AdaptiveGap {
            reason: AdaptiveGapReason::OutsideToolReach,
            area_mm2: area,
            rings: vec![vec![
                [x, y, z],
                [x + 2., y, z],
                [x + 2., y + 2., z],
                [x, y + 2., z],
            ]],
            level_depth_mm: z,
        }
    }

    /// A refusal names its largest region and how wide it is, so a slot
    /// too narrow for the tool reads as one; a slot's width is exact.
    #[test]
    fn the_largest_region_is_named_with_its_width() {
        let mut slot = square(0., 0., 5., 36.);
        slot.rings = vec![vec![[0., 0., 5.], [12., 0., 5.], [12., 3., 5.], [0., 3., 5.]]];
        let gaps = [square(14., 0., 5., 0.2), slot.clone()];
        assert_eq!(largest(&gaps), Some(&slot));
        let width = slot.width_mm().expect("a strip has a width");
        assert!((width - 3.0).abs() < 1e-9, "{width}");
    }

    /// Stock left in one corner at three levels is one place; stock left
    /// elsewhere is another.
    #[test]
    fn gaps_over_one_another_are_one_place() {
        let gaps = [
            square(0., 0., 9., 2.),
            square(0.2, 0., 6., 3.),
            square(0., 0.1, 3., 1.),
            square(20., 0., 6., 2.),
        ];
        let places = places(&gaps);
        assert_eq!(places.len(), 2);
        assert_eq!(places[0].depths, [9., 6., 3.]);
        assert_eq!(places[0].gap.area_mm2, 3.);
        assert_eq!(places[1].depths, [6.]);
    }
}
