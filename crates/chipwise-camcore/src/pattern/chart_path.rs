//! Segment data and certified lifting into part-frame guide chords.

use chipwise_geom::{Curve3, GeomError, Point2, Polyline2, plane2d::Seg2};
use chipwise_toolpath::{Feed, MoveKind, OpId};
use serde::{Deserialize, Serialize};

use crate::{
    chart::{Chart, ChartPoint, OffsetModel},
    pipeline::{CancellationToken, PlanError, PlanErrorKind, Stage},
};

/// Optional overrides for a chart segment's motion.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SegmentIntent {
    /// Cutting move kind. Uses the pass kind when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<MoveKind>,
    /// Positive programmed feed. Uses the operation feed for the effective kind when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feed: Option<Feed>,
}

/// A directed chain in continuous chart coordinates, including across periodic seams.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "ChartPathData")]
pub struct ChartPath {
    /// Ordered lines and arcs. Adjacent ends must coincide in the same unwrapped branch.
    pub segments: Vec<Seg2>,
    /// Depths at both ends of the chain and at each join, one more than the segment count.
    /// Depth changes linearly in the segment parameter. A line at a
    /// fixed chart point must change depth and follows the local normal.
    /// Uses the pass depth when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depths: Option<Vec<f64>>,
    /// One set of optional overrides per segment. Uses pass defaults when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<Vec<SegmentIntent>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ChartPathData {
    Curves {
        segments: Vec<Seg2>,
        depths: Option<Vec<f64>>,
        intent: Option<Vec<SegmentIntent>>,
    },
    Polyline(Polyline2),
}

impl From<ChartPathData> for ChartPath {
    fn from(data: ChartPathData) -> Self {
        match data {
            ChartPathData::Curves {
                segments,
                depths,
                intent,
            } => Self {
                segments,
                depths,
                intent,
            },
            ChartPathData::Polyline(path) => path.into(),
        }
    }
}

impl From<Polyline2> for ChartPath {
    fn from(path: Polyline2) -> Self {
        Self::new(
            path.points()
                .windows(2)
                .map(|pair| Seg2::Line {
                    from: pair[0],
                    to: pair[1],
                })
                .collect(),
        )
    }
}

impl ChartPath {
    /// Make a path at the pass depth with default motion intent.
    pub const fn new(segments: Vec<Seg2>) -> Self {
        Self {
            segments,
            depths: None,
            intent: None,
        }
    }

    pub(crate) fn validate(
        &self,
        default_depth: f64,
        op: &OpId,
        cancellation: &CancellationToken,
    ) -> Result<(), PlanError> {
        let invalid =
            |message| PlanError::new(op, Stage::Chart, None, PlanErrorKind::InvalidInput, message);
        if self.segments.is_empty() {
            return Err(invalid("A chart path requires at least one segment."));
        }
        if !default_depth.is_finite()
            || self.depths.as_ref().is_some_and(|depths| {
                depths.len() != self.segments.len() + 1 || depths.iter().any(|d| !d.is_finite())
            })
        {
            return Err(invalid("Supply one finite depth per chart vertex."));
        }
        if self.intent.as_ref().is_some_and(|intents| {
            intents.len() != self.segments.len() || intents.iter().any(|intent| !intent.valid())
        }) {
            return Err(invalid(
                "Supply one intent per segment, with cutting move kinds and positive feeds.",
            ));
        }
        for (source, &segment) in self.segments.iter().enumerate() {
            cancellation.check(op, Stage::Chart)?;
            let changes_depth = self
                .depths
                .as_ref()
                .is_some_and(|d| d[source] != d[source + 1]);
            if !valid_segment(segment, changes_depth)
                || (source > 0 && self.segments[source - 1].to() != segment.from())
            {
                return Err(invalid(
                    "Supply finite, nondegenerate chart segments with exactly connected joins and consistent arc radii.",
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn lift(
        &self,
        chart: &dyn Chart,
        default_depth: f64,
        tolerance: f64,
        exact_planar: bool,
        op: &OpId,
        cancellation: &CancellationToken,
    ) -> Result<LiftedChartPath, PlanError> {
        self.validate(default_depth, op, cancellation)?;
        let mut lifted = LiftedChartPath::default();
        let model = chart.offset_model();
        let mut depth = self
            .depths
            .as_ref()
            .map_or(default_depth, |depths| depths[0]);
        for (source, &segment) in self.segments.iter().enumerate() {
            cancellation.check(op, Stage::Chart)?;
            let next_depth = self
                .depths
                .as_ref()
                .map_or(default_depth, |depths| depths[source + 1]);
            let error = |message: String| {
                PlanError::new(
                    op,
                    Stage::Chart,
                    lifted.vertices.last().map(|vertex| vertex.point.point),
                    PlanErrorKind::ToleranceNotAchievable,
                    message,
                )
            };
            let (samples, bound) = if matches!(segment, Seg2::Line { .. }) && depth == next_depth {
                if matches!(model, Some(OffsetModel::Plane)) {
                    affine_line(chart, segment, depth)
                } else {
                    lift_line(chart, segment, depth, tolerance)
                }
                .map_err(|err| error(err.to_string()))?
            } else {
                let model = model.ok_or_else(|| {
                    error("This chart has no analytic bound for a curve or varying depth.".into())
                })?;
                lift_curved(
                    chart,
                    model,
                    segment,
                    [depth, next_depth],
                    CurveAccuracy {
                        tolerance,
                        exact_planar,
                    },
                    op,
                    cancellation,
                )?
            };
            if !(bound.is_finite() && bound >= 0.0) {
                return Err(error("The chart supplied an invalid chord bound.".into()));
            }
            lifted.chord_bound_mm = lifted.chord_bound_mm.max(bound);
            for pair in samples.windows(2) {
                cancellation.check(op, Stage::Chart)?;
                let [(a, from), (b, to)] = [pair[0], pair[1]];
                if from.point.point == to.point.point || a >= b {
                    return Err(error(
                        "A chart chord is too small to represent at this position.".into(),
                    ));
                }
                let exact = if matches!(model, Some(OffsetModel::Plane)) {
                    planar_arc(chart, segment, [from, to]).map_err(|err| error(err.to_string()))?
                } else {
                    None
                };
                lifted.edges.push(LiftedEdge {
                    segment,
                    fractions: [a, b],
                    source,
                    exact,
                });
            }
            let skip = usize::from(!lifted.vertices.is_empty());
            lifted
                .vertices
                .extend(samples.into_iter().skip(skip).map(|(_, vertex)| vertex));
            depth = next_depth;
        }
        Ok(lifted)
    }
}

impl SegmentIntent {
    fn valid(self) -> bool {
        self.kind.is_none_or(MoveKind::is_cutting)
            && match self.feed {
                None => true,
                Some(Feed::PerMinute(f) | Feed::PerRevolution(f)) => f.is_finite() && f > 0.0,
                Some(Feed::Rapid) => false,
            }
    }
}

#[derive(Default)]
pub(crate) struct LiftedChartPath {
    pub vertices: Vec<LiftedVertex>,
    pub edges: Vec<LiftedEdge>,
    /// Excluded intervals by source segment. Empty for an unrestricted guide.
    pub excluded: Vec<bool>,
    pub chord_bound_mm: f64,
}

#[derive(Clone, Copy)]
pub(crate) struct LiftedVertex {
    pub q: Point2,
    pub point: ChartPoint,
    pub depth: f64,
}

#[derive(Clone, Copy)]
pub(crate) struct LiftedEdge {
    pub segment: Seg2,
    pub fractions: [f64; 2],
    pub source: usize,
    pub exact: Option<Curve3>,
}

type Samples = (Vec<(f64, LiftedVertex)>, f64);

fn vertex(chart: &dyn Chart, q: Point2, depth: f64) -> Result<LiftedVertex, GeomError> {
    let point = chart.lift(q, depth)?;
    Ok(LiftedVertex { q, point, depth })
}

fn affine_line(chart: &dyn Chart, segment: Seg2, depth: f64) -> Result<Samples, GeomError> {
    Ok((
        vec![
            (0.0, vertex(chart, segment.from(), depth)?),
            (1.0, vertex(chart, segment.to(), depth)?),
        ],
        0.0,
    ))
}

fn lift_line(
    chart: &dyn Chart,
    segment: Seg2,
    depth: f64,
    tolerance: f64,
) -> Result<Samples, GeomError> {
    let from = segment.from();
    let to = segment.to();
    let path = Polyline2::new(vec![from, to])?;
    let lifted = chart.lift_polyline(&path, depth, tolerance)?;
    if lifted.vertices.len() < 2 {
        return Err(GeomError::Degenerate {
            what: "lifted chart segment",
            value_mm: 0.0,
        });
    }
    let delta = to - from;
    let dim = usize::from(delta.y.abs() > delta.x.abs());
    let last = lifted.vertices.len() - 1;
    let roundoff = 128.0 * f64::EPSILON * from.abs().max(to.abs()).max_element().max(1.0);
    let samples = lifted
        .vertices
        .into_iter()
        .enumerate()
        .map(|(i, (q, point))| {
            let fraction = if i == 0 {
                0.0
            } else if i == last {
                1.0
            } else {
                (q[dim] - from[dim]) / delta[dim]
            };
            // A bound between paired points is useful only when they
            // traverse the requested segment, including both trim knots.
            let m = point.metric;
            if !(q.is_finite()
                && point.point.is_finite()
                && fraction.is_finite()
                && (q - segment.point_at(fraction)).abs().max_element() <= roundoff
                && m.uu.is_finite()
                && m.vv.is_finite()
                && m.uu > 0.0
                && m.vv > 0.0
                && m.uv.abs() / m.uu.sqrt() < m.vv.sqrt())
            {
                return Err(GeomError::Degenerate {
                    what: "lifted chart segment or metric",
                    value_mm: 0.0,
                });
            }
            Ok((fraction, LiftedVertex { q, point, depth }))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok((samples, lifted.chord_bound_mm))
}

struct CurveAccuracy {
    tolerance: f64,
    exact_planar: bool,
}

fn lift_curved(
    chart: &dyn Chart,
    model: OffsetModel,
    segment: Seg2,
    depths: [f64; 2],
    CurveAccuracy {
        tolerance,
        exact_planar,
    }: CurveAccuracy,
    op: &OpId,
    cancellation: &CancellationToken,
) -> Result<Samples, PlanError> {
    let [depth, next_depth] = depths;
    let error = |location, message: String| {
        PlanError::new(
            op,
            Stage::Chart,
            location,
            PlanErrorKind::ToleranceNotAchievable,
            message,
        )
    };
    let start = vertex(chart, segment.from(), depth).map_err(|err| error(None, err.to_string()))?;
    let location = Some(start.point.point);
    let sweep = segment.sweep().abs();
    let second = segment.length() * sweep;
    let bound = match model {
        OffsetModel::Plane if exact_planar => 0.0,
        OffsetModel::Plane => second / 8.0,
        OffsetModel::Cylinder { radius } => {
            let outer = radius + depth.max(next_depth);
            let angular_speed = match segment {
                Seg2::Line { from, to } => (to.y - from.y).abs(),
                Seg2::Arc { .. } => segment.length(),
            } / radius;
            // For (axial, radial * cos(theta), radial * sin(theta)), use
            // the maximum metric stretch for the chart acceleration, and
            // bound the mixed depth/angle and centripetal terms separately.
            (second * (outer / radius).max(1.0)
                + 2.0 * (next_depth - depth).abs() * angular_speed
                + outer * angular_speed.powi(2))
                / 8.0
        }
    };
    // The interpolation remainder is bounded by max |p''| / 8 on a unit
    // parameter interval, and scales with the square of the subdivision width.
    let minimum = if matches!(segment, Seg2::Arc { from, to, .. } if from == to) {
        4.0
    } else {
        1.0
    };
    let count = (bound / tolerance).sqrt().ceil().max(minimum);
    if !bound.is_finite() || !count.is_finite() || count >= 1_000_000.0 {
        return Err(error(
            location,
            GeomError::OutOfRange {
                what: "curve lift subdivisions",
                value: count,
                min: 1.0,
                max: 999_999.0,
            }
            .to_string(),
        ));
    }
    let mut samples = Vec::with_capacity(count as usize + 1);
    samples.push((0.0, start));
    for i in 1..=count as usize {
        cancellation.check(op, Stage::Chart)?;
        let t = i as f64 / count;
        let z = if i == count as usize || depth == next_depth {
            next_depth
        } else {
            depth * (1.0 - t) + next_depth * t
        };
        let at = vertex(chart, segment.point_at(t), z)
            .map_err(|err| error(location, err.to_string()))?;
        samples.push((t, at));
    }
    Ok((samples, (bound / count) / count))
}

fn valid_segment(segment: Seg2, changes_depth: bool) -> bool {
    let from = segment.from();
    let to = segment.to();
    if matches!(segment, Seg2::Line { .. }) && from == to {
        return changes_depth && from.is_finite();
    }
    let length = segment.length();
    if !from.is_finite() || !to.is_finite() || !length.is_finite() || length <= 0.0 {
        return false;
    }
    let Seg2::Arc { center, .. } = segment else {
        return true;
    };
    let start = from - center;
    let end = to - center;
    let scale = from.abs().max(to.abs()).max(center.abs()).max_element();
    center.is_finite()
        && (start.x.hypot(start.y) - end.x.hypot(end.y)).abs() <= 32.0 * f64::EPSILON * scale
}

fn planar_arc(
    chart: &dyn Chart,
    segment: Seg2,
    endpoints: [LiftedVertex; 2],
) -> Result<Option<Curve3>, GeomError> {
    let Seg2::Arc { center, ccw, .. } = segment else {
        return Ok(None);
    };
    let [from, to] = endpoints;
    let center = chart.lift(center, from.depth)?.point;
    let normal = if ccw {
        from.point.normal
    } else {
        -from.point.normal
    };
    let curve = if from.depth == to.depth {
        Curve3::Arc {
            from: from.point.point,
            to: to.point.point,
            center,
            normal,
        }
    } else {
        Curve3::Helix {
            from: from.point.point,
            to: to.point.point,
            center,
            normal,
            turns: 0,
        }
    };
    let scale = from
        .point
        .point
        .abs()
        .max(to.point.point.abs())
        .max(center.abs())
        .max_element();
    curve.validate(64.0 * f64::EPSILON * scale)?;
    Ok(Some(curve))
}
