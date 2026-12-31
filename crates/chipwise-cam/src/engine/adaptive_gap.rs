use chipwise_geom::{Aabb3, Point3};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Why an adaptive level left its recorded stock region in place.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub enum AdaptiveGapReason {
    /// A reachable stock component received no opening or cutting sweep.
    #[serde(rename = "no_cutting_front")]
    NoCuttingFront,
    /// The enclosed centre domain is too small for either ramp shape.
    #[serde(rename = "no_ramp_room")]
    NoRampRoom,
    #[serde(rename = "engagement_limited_slot")]
    EngagementLimitedSlot,
    #[serde(rename = "bounded_pocket_front_stalled")]
    BoundedPocketFront,
    #[serde(rename = "outside_tool_reach")]
    OutsideToolReach,
    #[serde(rename = "no_certified_arrival")]
    NoCertifiedArrival,
}

impl AdaptiveGapReason {
    fn explanation(self) -> &'static str {
        match self {
            Self::NoCuttingFront => "no entry or first cut found in this region",
            Self::NoRampRoom => "no entry here because the ramp needs more room",
            Self::EngagementLimitedSlot => {
                "no further cut found within the radial engagement setting"
            }
            Self::BoundedPocketFront => "pocket could not be cleared within the engagement setting",
            Self::OutsideToolReach => "area outside tool reach",
            Self::NoCertifiedArrival => "no stock-checked arrival to the cutting pass",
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
    /// Recognized axial opening containing this patch, in operation coordinates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bore: Option<crate::intent::PlanarBore>,
}

impl AdaptiveGap {
    /// A location on the remaining stock. The bounding-box centre alone
    /// can land inside a protected island or outside a concave region.
    pub fn location(&self) -> Option<[f64; 3]> {
        let longest = |bounds: Aabb3| {
            let span = bounds.extent();
            (0..3).max_by(|&i, &j| span[i].total_cmp(&span[j])).unwrap()
        };
        let bounds =
            Aabb3::from_points(self.rings.iter().flatten().copied().map(Point3::from_array));
        let axis = longest(bounds);
        let middle = bounds.center()[axis];
        let mut crossings = Vec::new();
        // The slice through the longest dimension intersects the level
        // plane in a line, including on tilted setups. Half-open edges
        // count a crossing at a shared vertex only once.
        for ring in &self.rings {
            for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                if (a[axis] < middle) != (b[axis] < middle) {
                    let t = (middle - a[axis]) / (b[axis] - a[axis]);
                    crossings.push(Point3::from_array(*a).lerp(Point3::from_array(*b), t));
                }
            }
        }
        // Sort along the line and pair crossings by parity to exclude holes.
        let along = longest(Aabb3::from_points(crossings.iter().copied()));
        crossings.sort_unstable_by(|a, b| a[along].total_cmp(&b[along]));
        let length = |pair: &[Point3]| pair[1][along] - pair[0][along];
        crossings
            .chunks_exact(2)
            .max_by(|a, b| length(a).total_cmp(&length(b)))
            .map(|pair| pair[0].lerp(pair[1], 0.5).to_array())
    }

    /// Measure the short side of a rectangular residue in its own plane.
    /// A region with holes or an irregular outline has no single slot width.
    pub fn width_mm(&self) -> Option<f64> {
        let [ring] = self.rings.as_slice() else {
            return None;
        };
        let corners = match ring.as_slice() {
            [a, b, c, d] => [*a, *b, *c, *d],
            [a, b, c, d, end] if a == end => [*a, *b, *c, *d],
            _ => return None,
        };
        let [a, b, c, d] = corners.map(Point3::from_array);
        let (u, v) = (b - a, d - a);
        let (length, height) = (u.length(), v.length());
        let width = length.min(height);
        // Check both parallelogram closure and the right angle in 3D.
        let tolerance = 1e-9 * width;
        (width > 0.0
            && width.is_finite()
            && (c - b - v).length() <= tolerance
            && u.dot(v).abs() <= 1e-9 * length * height)
            .then_some(width)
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
    gaps.iter().max_by(|a, b| a.area_mm2.total_cmp(&b.area_mm2))
}

/// Show millimetres to the nearest micron without rounding a thin strip to zero.
pub(super) fn width_text(mm: f64) -> String {
    if mm < 0.001 {
        return mm.to_string();
    }
    format!("{mm:.3}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

// Bound the operation summary on jobs with many islands or levels.
// OperationOutcome::adaptive_gaps retains the full planner evidence.
const MAX_WARNING_REGIONS: usize = 128;

/// Report significant regions in descending area order, with the largest
/// one on the operation row. Each marker is in part coordinates, while
/// each depth is in the operation chart, including on indexed work.
pub(crate) fn stock_left_warning(
    gaps: &[AdaptiveGap],
    tool_diameter: Option<f64>,
) -> Option<Value> {
    // A round tool leaves a crescent in every inside corner; those are not
    // worth a line. A region the size of the tool's own footprint is.
    let least = tool_diameter.map_or(10.0, |diameter| (0.25 * diameter * diameter).max(10.0));
    let mut significant: Vec<_> = gaps
        .iter()
        .rev()
        .filter(|gap| gap.area_mm2 >= least)
        .collect();
    significant.sort_by(|a, b| b.area_mm2.total_cmp(&a.area_mm2));
    let additional = significant.len().saturating_sub(MAX_WARNING_REGIONS);
    significant.truncate(MAX_WARNING_REGIONS);
    let regions: Vec<_> = significant
        .into_iter()
        .map(|gap| {
            let mut text = gap.reason.explanation().to_owned();
            // The strip is remaining stock, not the opening between walls.
            if let Some(width) = gap.width_mm() {
                text.push_str(&format!(" (strip {} mm wide)", width_text(width)));
            }
            json!({
                "text": text, "xyzPart": gap.location(), "reason": gap.reason,
                "areaMm2": gap.area_mm2, "levelZMm": gap.level_depth_mm,
                "bore": gap.bore.as_ref().map(|bore| json!({
                    "center": bore.centre.to_array(), "diameterMm": 2. * bore.radius,
                })),
            })
        })
        .collect();
    let first = regions.first()?;
    Some(json!({
        "text": format!("Stock left: {}", first["text"].as_str()?),
        "xyzPart": first["xyzPart"], "reason": first["reason"],
        "regions": regions, "additionalRegions": additional,
    }))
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
            bore: None,
        }
    }

    /// A refusal names its largest region and how wide it is, so a slot
    /// too narrow for the tool reads as one; a slot's width is exact.
    #[test]
    fn the_largest_region_is_named_with_its_width() {
        let mut slot = square(0., 0., 5., 36.);
        slot.rings = vec![vec![
            [0., 0., 5.],
            [12., 0., 5.],
            [12., 3., 5.],
            [0., 3., 5.],
        ]];
        let gaps = [square(14., 0., 5., 0.2), slot.clone()];
        assert_eq!(largest(&gaps), Some(&slot));
        let width = slot.width_mm().expect("a strip has a width");
        assert!((width - 3.0).abs() < 1e-9, "{width}");
    }

    #[test]
    fn warning_keeps_each_significant_level_and_its_own_cause() {
        let mut pocket = square(4., 6., 12., 24.);
        pocket.reason = AdaptiveGapReason::NoCuttingFront;
        pocket.level_depth_mm = -4.;
        let mut low = square(4., 6., 10., 16.);
        low.level_depth_mm = -6.;
        let gaps = [low, square(-4., 0., 8., 9.), pocket];
        let warning = stock_left_warning(&gaps, Some(6.)).unwrap();
        let regions = warning["regions"].as_array().unwrap();
        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0]["reason"], "no_cutting_front");
        assert_eq!(regions[0]["levelZMm"], -4.);
        assert_eq!(regions[0]["areaMm2"], 24.);
        assert_eq!(regions[0]["xyzPart"], json!([5., 7., 12.]));
        assert_eq!(regions[0]["xyzPart"], warning["xyzPart"]);
        assert_eq!(regions[1]["reason"], "outside_tool_reach");
        assert_eq!(regions[1]["levelZMm"], -6.);
        assert_eq!(regions[1]["xyzPart"], json!([5., 7., 10.]));
    }

    #[test]
    fn bounds_the_summary_without_losing_the_largest_site_or_count() {
        let mut gaps = vec![square(0., 0., 5., 20.); MAX_WARNING_REGIONS + 1];
        gaps.push(square(6., 0., 1., 30.));
        let warning = stock_left_warning(&gaps, None).unwrap();
        let regions = warning["regions"].as_array().unwrap();
        assert_eq!(regions.len(), MAX_WARNING_REGIONS);
        assert_eq!(regions[0]["areaMm2"], 30.);
        assert_eq!(warning["additionalRegions"], 2);
    }

    #[test]
    fn thin_skin_reports_engagement_without_inventing_a_slot() {
        let mut skin = square(0., 0., 5., 300. * 200. - 299.976 * 199.976);
        skin.reason = AdaptiveGapReason::EngagementLimitedSlot;
        skin.rings = vec![
            vec![
                [0., 0., 5.],
                [300., 0., 5.],
                [300., 200., 5.],
                [0., 200., 5.],
            ],
            vec![
                [0.012, 0.012, 5.],
                [0.012, 199.988, 5.],
                [299.988, 199.988, 5.],
                [299.988, 0.012, 5.],
            ],
        ];
        assert_eq!(skin.width_mm(), None);
        for tool in [None, Some(6.)] {
            let warning = stock_left_warning(std::slice::from_ref(&skin), tool).unwrap();
            assert_eq!(
                warning["text"],
                "Stock left: no further cut found within the radial engagement setting"
            );
            let [x, y, z]: [f64; 3] = serde_json::from_value(warning["xyzPart"].clone()).unwrap();
            assert_eq!([x, z], [150., 5.]);
            assert!((0. ..0.012).contains(&y) || (199.988..200.).contains(&y));
        }
    }

    #[test]
    fn rectangular_stock_is_measured_in_the_cutting_plane() {
        let mut slot = square(0., 0., 5., 36.);
        let a = Point3::new(-4., 7., 19.);
        for (u, v) in [
            (Point3::Y, Point3::Z),
            (
                Point3::new(1., 2., 3.).normalize(),
                Point3::new(1., 1., -1.).normalize(),
            ),
        ] {
            let (b, d) = (a + 12. * u, a + 3. * v);
            slot.rings = vec![
                [a, b, b + 3. * v, d, a]
                    .map(|point| point.to_array())
                    .to_vec(),
            ];
            assert!((slot.width_mm().unwrap() - 3.).abs() < 1e-9);
            let marker = Point3::from_array(slot.location().unwrap());
            assert!(marker.distance(a + 6. * u + 1.5 * v) < 1e-9);
            let warning = stock_left_warning(std::slice::from_ref(&slot), Some(6.35)).unwrap();
            assert_eq!(
                warning["text"],
                "Stock left: area outside tool reach (strip 3 mm wide)"
            );
            slot.rings[0][2] = (b + 2. * v).to_array();
            assert_eq!(slot.width_mm(), None);
            slot.rings[0][2] = (b + 3. * v + u).to_array();
            slot.rings[0][3] = (d + u).to_array();
            assert_eq!(slot.width_mm(), None);
        }
    }

    #[test]
    fn narrow_strip_retains_its_width_and_the_entry_refusal() {
        let mut strip = square(0., 0., 5., 12.);
        strip.reason = AdaptiveGapReason::NoCertifiedArrival;
        strip.rings = vec![vec![
            [0., 0., 5.],
            [1000., 0., 5.],
            [1000., 0.012, 5.],
            [0., 0.012, 5.],
        ]];
        let warning = stock_left_warning(std::slice::from_ref(&strip), Some(6.)).unwrap();
        assert_eq!(
            warning["text"],
            "Stock left: no stock-checked arrival to the cutting pass (strip 0.012 mm wide)"
        );
        assert_eq!(warning["reason"], "no_certified_arrival");
        let error = super::super::NextPlanError::NoAdaptiveCuts {
            operation: "rough".into(),
            gaps: vec![strip],
        };
        assert!(error.to_string().contains("about 0.012 mm wide"));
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
