//! Stock-boundary classification and wall-to-part gap measurements.

use super::contour::norm;
use super::index::{BoundsIndex, segment_bounds};
use super::{Plane2dError, Region2, Result, Seg2, check_tolerance};
use crate::{GeomError, Point2, Vec2};
use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;
use std::ops::Range;

/// Whether the clearing boundary is accessible from the air side of the stock.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EdgeKind {
    /// On or outside stock, including the specified inside tolerance.
    Open,
    /// Inside stock beyond the specified tolerance.
    Closed,
}

/// A labelled span of one line or arc of the clearing boundary.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClassifiedEdge2 {
    /// Index in [Region2::components].
    pub component_index: usize,
    /// Zero for the outer ring, or one plus the hole index.
    pub boundary_index: usize,
    /// Index in the original ring's segments.
    pub segment_index: usize,
    /// The source geometry. Evaluate at the fraction limits to find the span endpoints.
    pub segment: Seg2,
    /// Traversal fractions on the source segment, in increasing order.
    pub fraction: Range<f64>,
    /// Accessibility at interior points of the span.
    pub kind: EdgeKind,
}

impl ClassifiedEdge2 {
    /// Returns the labelled line or arc portion as a standalone segment.
    pub fn subsegment(&self, tolerance_mm: f64) -> Result<Seg2> {
        self.segment
            .subsegment(self.fraction.start, self.fraction.end, tolerance_mm)
    }
}

/// Partitions the boundaries of `clearing` in component, ring, and traversal order.
///
/// A span is open where stock signed clearance is at most `tolerance_mm`,
/// up to floating-point roundoff. Adjacent spans share their transition
/// endpoint. An isolated tangency contributes no positive-length span. The
/// input lines and arcs are retained with their exact traversal parameter.
/// Classifying the centre path does not account for the cutter disk. To require
/// a complete disk in air, classify against stock expanded by the cutter radius.
pub fn classify_open_edges(
    clearing: &Region2,
    stock: &Region2,
    tolerance_mm: f64,
) -> Result<Vec<ClassifiedEdge2>> {
    check_tolerance(tolerance_mm)?;
    let partition = ClearancePartition::new(stock);
    let mut result = Vec::new();
    for (component_index, component) in clearing.components().iter().enumerate() {
        let rings = std::iter::once(&component.outer).chain(&component.holes);
        for (boundary_index, contour) in rings.enumerate() {
            for (segment_index, &segment) in contour.segments().iter().enumerate() {
                let query = QuerySegment::new(segment)?;
                let threshold = tolerance_mm + query.roundoff;
                for (fraction, open) in partition.intervals_for(&query, threshold)? {
                    result.push(ClassifiedEdge2 {
                        component_index,
                        boundary_index,
                        segment_index,
                        segment,
                        fraction,
                        kind: if open {
                            EdgeKind::Open
                        } else {
                            EdgeKind::Closed
                        },
                    });
                }
            }
        }
    }
    Ok(result)
}

/// Classify a single directed contour without normalizing its seam or winding.
/// Negative clearance asks for air outside stock by at least that distance.
pub fn classify_open_contour(
    contour: &super::Contour2,
    stock: &Region2,
    clearance_mm: f64,
) -> Result<Vec<ClassifiedEdge2>> {
    ContourClassifier::new(stock, clearance_mm)?.classify(contour)
}

/// Reuses the signed-clearance boundary index across directed contours.
pub struct ContourClassifier<'a> {
    partition: ClearancePartition<'a>,
    clearance_mm: f64,
}

impl<'a> ContourClassifier<'a> {
    /// Prepare classification against one fixed stock boundary and clearance.
    pub fn new(stock: &'a Region2, clearance_mm: f64) -> Result<Self> {
        if !clearance_mm.is_finite() {
            return Err(Plane2dError::Resolution("invalid stock clearance"));
        }
        Ok(Self {
            partition: ClearancePartition::new(stock),
            clearance_mm,
        })
    }

    /// Classify a directed contour, retaining its seam and winding.
    pub fn classify(&self, contour: &super::Contour2) -> Result<Vec<ClassifiedEdge2>> {
        let mut result = Vec::new();
        for (segment_index, &segment) in contour.segments().iter().enumerate() {
            let query = QuerySegment::new(segment)?;
            for (fraction, open) in self.partition.intervals_for(&query, self.clearance_mm)? {
                result.push(ClassifiedEdge2 {
                    component_index: 0,
                    boundary_index: 0,
                    segment_index,
                    segment,
                    fraction,
                    kind: if open {
                        EdgeKind::Open
                    } else {
                        EdgeKind::Closed
                    },
                });
            }
        }
        Ok(result)
    }
}

/// Bounds on the largest wall-to-part gap on a physical stock edge.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StockBandWidth {
    /// Lower bound in millimetres.
    pub lower_mm: f64,
    /// Upper bound in millimetres.
    pub upper_mm: f64,
}

/// Measures the maximum Euclidean gap from a physical stock edge to the retained part.
///
/// Pass a segment from the stock wall associated with the opening, or the
/// relevant subsegment. This uses the part including allowance, before any
/// cutter-radius offset. The local gap is zero where the wall touches or lies
/// within the retained part. For a straight or concentric uniform strip, the
/// gap is the strip width. In other geometry the nearest point need not be in
/// the direction of the stock normal. An empty part has no finite band width.
///
/// Bounds are for the represented geometry and differ by at most
/// `tolerance_mm` apart from floating-point roundoff. Input approximation
/// and cutter engagement are outside this measurement.
pub fn stock_band_width(
    stock_edge: Seg2,
    part_with_allowance: &Region2,
    tolerance_mm: f64,
) -> Result<Option<StockBandWidth>> {
    check_tolerance(tolerance_mm)?;
    let query = QuerySegment::new(stock_edge)?;
    if part_with_allowance.components().is_empty() {
        return Ok(None);
    }

    let partition = ClearancePartition::new(part_with_allowance);
    let width =
        |fraction| (-part_with_allowance.signed_clearance(stock_edge.point_at(fraction))).max(0.0);
    let mut lower = width(0.0).max(width(0.5)).max(width(1.0));
    // Signed distance is 1-Lipschitz. Every point is within a quarter of the
    // segment's arc length of one of the three samples.
    let mut upper = lower + query.length * 0.25;
    if !upper.is_finite() {
        return Err(Plane2dError::Resolution("stock band width overflow"));
    }
    let resolution = tolerance_mm.max(query.roundoff + partition.roundoff);
    while upper - lower > resolution {
        let mid = lower + (upper - lower) * 0.5;
        if mid == lower || mid == upper {
            break;
        }
        if partition.accepts(&query, -mid, f64::INFINITY)? {
            upper = mid;
        } else {
            lower = mid;
        }
    }

    let roundoff = query.roundoff + partition.roundoff;
    let upper_mm = upper + roundoff;
    if !upper_mm.is_finite() {
        return Err(Plane2dError::Resolution("stock band width overflow"));
    }
    Ok(Some(StockBandWidth {
        lower_mm: (lower - roundoff).max(0.0),
        upper_mm,
    }))
}

// Partition a line or arc at the signed-distance level sets of a region. A
// nearest point on a wall is either an endpoint, in the interior of a line,
// or in the interior of a circle. Therefore the level set is carried by
// endpoint circles, parallel lines and concentric circles. Intersect their
// full supports, then evaluate the actual signed clearance between events.
// Extraneous cuts from inactive supports disappear when merging labels.
pub(super) struct ClearancePartition<'a> {
    region: &'a Region2,
    edges: Vec<QuerySegment>,
    index: BoundsIndex,
    roundoff: f64,
}

impl<'a> ClearancePartition<'a> {
    pub(super) fn new(region: &'a Region2) -> Self {
        let edges: Vec<_> = region
            .contours()
            .flat_map(|contour| contour.segments())
            .map(|&segment| QuerySegment::from_valid(segment))
            .collect();
        let index = BoundsIndex::new(edges.iter().map(|edge| segment_bounds(edge.segment)));
        let roundoff = edges.iter().map(|edge| edge.roundoff).fold(0.0, f64::max);
        Self {
            region,
            edges,
            index,
            roundoff,
        }
    }

    pub(super) fn intervals(
        &self,
        segment: Seg2,
        threshold: f64,
    ) -> Result<Vec<(Range<f64>, bool)>> {
        self.intervals_for(&QuerySegment::new(segment)?, threshold)
    }

    fn intervals_for(
        &self,
        query: &QuerySegment,
        threshold: f64,
    ) -> Result<Vec<(Range<f64>, bool)>> {
        self.partition_by(query, threshold, |clearance| clearance <= threshold)
    }

    pub(super) fn closed_intervals(&self, segment: Seg2) -> Result<Vec<(Range<f64>, bool)>> {
        let query = QuerySegment::new(segment)?;
        // Intersect the actual contour. A tolerance on the intersection
        // distance would extend every clipped stroke past the boundary,
        // turning tangencies into strokes and destabilizing later joins.
        // Only the classification of a coincident span needs roundoff.
        let guard = query.roundoff + self.roundoff;
        self.partition_by(&query, 0.0, |clearance| clearance < -guard)
    }

    fn partition_by(
        &self,
        query: &QuerySegment,
        threshold: f64,
        is_open: impl Fn(f64) -> bool,
    ) -> Result<Vec<(Range<f64>, bool)>> {
        let cuts = self.cuts(query, [threshold])?;
        let mut spans: Vec<(Range<f64>, bool)> = Vec::new();
        for ends in cuts.windows(2) {
            let (a, b) = (ends[0], ends[1]);
            let open = is_open(self.clearance_at(query, a + (b - a) * 0.5));
            if let Some((fraction, previous)) = spans.last_mut()
                && *previous == open
            {
                fraction.end = b;
            } else {
                spans.push((a..b, open));
            }
        }
        Ok(spans)
    }

    fn accepts(&self, query: &QuerySegment, min: f64, max: f64) -> Result<bool> {
        let allowed = |fraction| {
            let clearance = self.clearance_at(query, fraction);
            min <= clearance && clearance <= max
        };
        let cuts = self.cuts(query, [min, max])?;
        Ok(cuts.iter().copied().all(allowed)
            && cuts
                .windows(2)
                .all(|ends| allowed(ends[0] + (ends[1] - ends[0]) * 0.5)))
    }

    fn clearance_at(&self, query: &QuerySegment, fraction: f64) -> f64 {
        self.region
            .signed_clearance(query.segment.point_at(fraction))
    }

    fn cuts(
        &self,
        query: &QuerySegment,
        thresholds: impl IntoIterator<Item = f64>,
    ) -> Result<Vec<f64>> {
        let mut cuts = vec![0.0, 1.0];
        let Some(seed) = self.edges.first() else {
            return Ok(cuts);
        };
        // No level-set events above this upper bound on absolute clearance.
        // This also avoids constructing enormous offset supports unnecessarily.
        let clearance_bound =
            norm(query.segment.from() - seed.segment.from()) + query.length + query.roundoff;
        for distance in thresholds.into_iter().filter(|value| value.is_finite()) {
            let distance = distance.abs();
            if distance > clearance_bound {
                continue;
            }
            let search = segment_bounds(query.segment).expanded(distance);
            let mut valid = true;
            self.index.visit_overlaps(search, |i| {
                valid = self.edges[i].offset_carriers(distance, |carrier| {
                    query.add_intersections(carrier, &mut cuts);
                });
                valid
            });
            if !valid {
                return Err(Plane2dError::Resolution("clearance carrier overflow"));
            }
        }
        cuts.sort_unstable_by(f64::total_cmp);
        cuts.dedup();
        Ok(cuts)
    }
}

/// Tests whether the entire segment's signed clearance satisfies both bounds.
pub(super) fn clearance_within(
    region: &Region2,
    segment: Seg2,
    minimum: f64,
    maximum: f64,
) -> Result<bool> {
    if minimum.is_nan() || maximum.is_nan() || minimum > maximum {
        return Err(Plane2dError::Resolution("invalid signed-clearance bounds"));
    }
    let query = QuerySegment::new(segment)?;
    let partition = ClearancePartition::new(region);
    let guard = query.roundoff + partition.roundoff;
    partition.accepts(&query, minimum - guard, maximum + guard)
}

#[derive(Clone, Copy)]
enum Carrier {
    Line {
        origin: Point2,
        normal: Vec2,
        offset: f64,
    },
    Circle {
        center: Point2,
        radius: f64,
    },
}

struct QuerySegment {
    segment: Seg2,
    carrier: Carrier,
    length: f64,
    roundoff: f64,
}

impl QuerySegment {
    fn from_valid(segment: Seg2) -> Self {
        let length = segment.length();
        let carrier = match segment {
            Seg2::Line { from, to } => Carrier::Line {
                origin: from,
                normal: (to - from).perp() / length,
                offset: 0.0,
            },
            Seg2::Arc { from, center, .. } => Carrier::Circle {
                center,
                radius: norm(from - center),
            },
        };
        let scale = segment
            .from()
            .abs()
            .max(segment.to().abs())
            .max_element()
            .max(length);
        Self {
            segment,
            carrier,
            length,
            roundoff: 64.0 * f64::EPSILON * scale,
        }
    }

    fn new(segment: Seg2) -> Result<Self> {
        let query = Self::from_valid(segment);
        if !segment.from().is_finite()
            || !segment.to().is_finite()
            || !query.length.is_finite()
            || !query.roundoff.is_finite()
        {
            return Err(GeomError::NonFinite {
                what: "clearance query segment",
            }
            .into());
        }
        if query.length == 0.0 {
            return Err(GeomError::Degenerate {
                what: "clearance query segment",
                value_mm: query.length,
            }
            .into());
        }
        if let Carrier::Circle { center, radius } = query.carrier {
            let end_radius = norm(segment.to() - center);
            if !(center.abs() + Vec2::splat(radius)).is_finite() || !end_radius.is_finite() {
                return Err(GeomError::NonFinite {
                    what: "clearance query arc",
                }
                .into());
            }
            let radius_roundoff = (64.0 * f64::EPSILON) * radius.max(center.abs().max_element());
            if end_radius == 0.0
                || (radius - end_radius).abs() > query.roundoff.max(radius_roundoff)
            {
                return Err(GeomError::RadiusMismatch {
                    start_mm: radius,
                    end_mm: end_radius,
                }
                .into());
            }
            // This check also catches shallow arcs whose radii appear to agree
            // only because their centers are very far from their endpoints.
            let near_end = segment.point_at(1.0_f64.next_down());
            if !near_end.is_finite() || norm(near_end - segment.to()) > query.roundoff {
                return Err(Plane2dError::Resolution(
                    "clearance query arc cannot resolve its endpoint",
                ));
            }
        }
        Ok(query)
    }

    fn offset_carriers(&self, distance: f64, mut visit: impl FnMut(Carrier)) -> bool {
        if distance > 0.0 {
            for center in [self.segment.from(), self.segment.to()] {
                visit(Carrier::Circle {
                    center,
                    radius: distance,
                });
            }
        }
        match self.carrier {
            Carrier::Line { origin, normal, .. } => {
                for offset in [-distance, distance] {
                    visit(Carrier::Line {
                        origin,
                        normal,
                        offset,
                    });
                    if distance == 0.0 {
                        break;
                    }
                }
            }
            Carrier::Circle { center, radius } => {
                for d in [-distance, distance] {
                    let radius = radius + d;
                    if !radius.is_finite() {
                        return false;
                    }
                    if radius >= 0.0 {
                        visit(Carrier::Circle { center, radius });
                    }
                    if distance == 0.0 {
                        break;
                    }
                }
            }
        }
        true
    }

    fn add_intersections(&self, other: Carrier, cuts: &mut Vec<f64>) {
        let mut add = |fraction: f64| {
            if 0.0 < fraction && fraction < 1.0 {
                cuts.push(fraction);
            }
        };
        match (self.carrier, other) {
            (
                Carrier::Line { origin, normal, .. },
                Carrier::Line {
                    origin: wall,
                    normal: wall_normal,
                    offset,
                },
            ) => {
                let direction = -normal.perp();
                let along = direction.dot(wall_normal);
                if along != 0.0 {
                    add((((wall - origin).dot(wall_normal) + offset) / along) / self.length);
                }
            }
            (Carrier::Line { origin, normal, .. }, Carrier::Circle { center, radius }) => {
                let relative = center - origin;
                let offset = relative.dot(normal).abs();
                if offset <= radius {
                    let along = relative.dot(-normal.perp());
                    let sum = radius + offset;
                    let factor = if sum.is_finite() {
                        sum.sqrt()
                    } else {
                        (radius * 0.5 + offset * 0.5).sqrt() * std::f64::consts::SQRT_2
                    };
                    let half_chord = (radius - offset).sqrt() * factor;
                    add((along - half_chord) / self.length);
                    add((along + half_chord) / self.length);
                }
            }
            (Carrier::Circle { center, radius }, other) => {
                let (axis, cosine) = match other {
                    Carrier::Line {
                        origin,
                        normal,
                        offset,
                    } => (normal, ((origin - center).dot(normal) + offset) / radius),
                    Carrier::Circle {
                        center: other,
                        radius: r,
                    } => {
                        let delta = other - center;
                        let distance = norm(delta);
                        let difference = radius - r;
                        if distance == 0.0 || distance < difference.abs() || distance > radius + r {
                            return;
                        }
                        // Factor the numerator around the larger of radius
                        // and distance. When the other circle is huge, this
                        // avoids subtracting large nearly equal squared radii.
                        let cosine = if distance >= radius {
                            ((distance - r) / radius) * (1.0 + r / distance) + radius / distance
                        } else {
                            (difference / distance) * (1.0 + r / radius) + distance / radius
                        } * 0.5;
                        (delta / distance, cosine.clamp(-1.0, 1.0))
                    }
                };
                if cosine.abs() <= 1.0 {
                    let sine = ((1.0 - cosine) * (1.0 + cosine)).sqrt();
                    let radial = (self.segment.from() - center) / radius;
                    let sweep = self.segment.sweep();
                    for intersection in [
                        axis * cosine + axis.perp() * sine,
                        axis * cosine - axis.perp() * sine,
                    ] {
                        let angle = (radial.perp_dot(intersection) * sweep.signum())
                            .atan2(radial.dot(intersection));
                        let directed = if angle < 0.0 { angle + TAU } else { angle };
                        add(directed / sweep.abs());
                    }
                }
            }
        }
    }
}
