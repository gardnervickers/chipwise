//! Sample a policy on the guide before feeding its orientation field to the locator.

use chipwise_contact::Locator;
use chipwise_geom::{
    Curve3, GeomError, Point2, Point3, Polyline3, Unit2, Unit3, tolerance::ToleranceStage,
};

use crate::{
    axis::{AxisFreedom, PassPoint, Projection as AxisProjection},
    pattern::{LiftedChartPath, LiftedEdge, PassInfo},
};

use super::{
    OpInput, PlanEnv, PlanError, PlanErrorKind, Projection, SplitReason, Stage,
    policy_normal::ContactNormals,
    precedence::{
        CONTACT_CONVERGENCE_FRACTION, GuideCast, PolicySolution, Solve, displacement, iterate,
    },
    stats,
};

const MAX_POLICY_DEPTH: usize = 16;
const PROBES: [f64; 3] = [0.25, 0.5, 0.75];

// A shallow turn can be a sample of a smooth curve. Sharper turns retain
// distinct incoming and outgoing directions for the policy to resolve.
const SMOOTH_TURN_RAD: f64 = 20.0_f64.to_radians();

pub(super) struct OrientedGuide {
    pub pieces: Vec<OrientedPiece>,
    pub max_projection_rad: f64,
    pub exact_projection_mm: f64,
    pub policy_interpolation_mm: f64,
}

pub(super) struct OrientedPiece {
    pub path: Polyline3,
    pub axes: Vec<Unit3>,
    pub original_start: f64,
    pub field: PolicyField,
    pub split_before: Option<SplitReason>,
    pub split_after: Option<SplitReason>,
}

/// The original chart and tangent interpolation on each refined guide edge.
pub(super) struct PolicyField {
    pass: PassInfo,
    segments: Vec<PolicySegment>,
    projection: ProjectionMode,
}

struct PolicySegment {
    end: f64,
    edge: Edge,
    fractions: [f64; 2],
}

impl PolicyField {
    fn segment_at(&self, s: f64) -> (&PolicySegment, f64) {
        let i = self
            .segments
            .partition_point(|segment| segment.end < s)
            .min(self.segments.len() - 1);
        let segment = &self.segments[i];
        let start = i.checked_sub(1).map_or(0.0, |prev| self.segments[prev].end);
        let t = ((s - start) / (segment.end - start)).clamp(0.0, 1.0);
        let [a, b] = segment.fractions;
        (segment, (b - a).mul_add(t, a))
    }

    pub fn at(&self, job: &OpInput<'_>, s: f64) -> Result<(PassPoint, GuideCast), PlanError> {
        let (segment, fraction) = self.segment_at(s);
        let edge = segment.edge;
        let vertex = edge.vertex(fraction);
        let [from, to] = edge.tangents;
        let tangent = from
            .interpolate(to, fraction)
            .ok_or_else(|| tangent_error(job, vertex))?;
        let point = pass_point(job, self.pass, vertex, tangent)?;
        Ok((point, self.projection.cast(point, vertex)))
    }

    pub fn source_at(&self, s: f64) -> Option<usize> {
        self.segment_at(s).0.edge.chart.map(|edge| edge.source)
    }

    pub fn curve_at(&self, from: f64, to: f64, tips: [Point3; 2]) -> Option<Curve3> {
        let (segment, _) = self.segment_at(from.midpoint(to));
        let exact = segment.edge.exact?;
        let [from, to] = tips;
        match exact {
            Curve3::Arc { center, normal, .. } => Some(Curve3::Arc {
                from,
                to,
                center,
                normal,
            }),
            Curve3::Helix { center, normal, .. } => Some(Curve3::Helix {
                from,
                to,
                center: center + normal.get() * (from - center).dot(normal.get()),
                normal,
                turns: 0,
            }),
            Curve3::Line { .. } => None,
        }
    }
}

#[derive(Clone, Copy)]
enum ProjectionMode {
    ToolAxis,
    Fixed(Unit3),
    PerVertex,
    ChartNormal,
    CheckOnly,
}

impl ProjectionMode {
    fn cast(self, point: PassPoint, vertex: Vertex) -> GuideCast {
        match self {
            Self::ToolAxis => GuideCast::ToolAxis,
            Self::Fixed(direction) => GuideCast::Direction(direction),
            Self::PerVertex => GuideCast::Direction(vertex.direction.unwrap_or(point.chart_normal)),
            Self::ChartNormal => GuideCast::Direction(point.chart_normal),
            Self::CheckOnly => GuideCast::CheckOnly,
        }
    }
}

pub(super) struct GuideSpec<'a> {
    pub chart: Option<&'a LiftedChartPath>,
    pub projection: &'a Projection,
}

#[derive(Clone, Copy)]
struct Vertex {
    point: Point3,
    chart_point: Option<Point2>,
    s: f64,
    depth: f64,
    direction: Option<Unit3>,
}

impl Vertex {
    fn lerp(self, other: Self, fraction: f64) -> Self {
        if fraction == 0.0 {
            return self;
        }
        if fraction == 1.0 {
            return other;
        }
        Self {
            point: self.point.lerp(other.point, fraction),
            s: (other.s - self.s).mul_add(fraction, self.s),
            chart_point: self
                .chart_point
                .zip(other.chart_point)
                .map(|(from, to)| from.lerp(to, fraction)),
            depth: (other.depth - self.depth).mul_add(fraction, self.depth),
            direction: self
                .direction
                .zip(other.direction)
                .and_then(|(from, to)| slerp(from, to, fraction)),
        }
    }
}

#[derive(Clone, Copy)]
enum Tangent {
    Chart(Unit2, f64),
    Part(Unit3),
}

impl Tangent {
    fn interpolate(self, other: Self, fraction: f64) -> Option<Self> {
        match (self, other) {
            (Self::Chart(a, a_slope), Self::Chart(b, b_slope)) => {
                let a = a.get();
                let b = b.get();
                let angle = a.perp_dot(b).atan2(a.dot(b));
                let (sin, cos) = (angle * fraction).sin_cos();
                Unit2::new(a * cos + a.perp() * sin)
                    .map(|unit| Self::Chart(unit, (b_slope - a_slope).mul_add(fraction, a_slope)))
            }
            (Self::Part(a), Self::Part(b)) => slerp(a, b, fraction).map(Self::Part),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
struct Edge {
    vertices: [Vertex; 2],
    tangents: [Tangent; 2],
    reserve: f64,
    chart: Option<LiftedEdge>,
    exact: Option<Curve3>,
}

impl Edge {
    fn vertex(self, fraction: f64) -> Vertex {
        let [a, b] = self.vertices;
        let mut at = a.lerp(b, fraction);
        if fraction > 0.0 && fraction < 1.0 {
            if let Some(chart) = self.chart {
                let [lo, hi] = chart.fractions;
                at.chart_point = Some(chart.segment.point_at((hi - lo).mul_add(fraction, lo)));
            }
            if let Some(exact) = self.exact {
                at.point = exact.point_at(exact.length() * fraction);
            }
        }
        at
    }
}

#[derive(Clone, Copy)]
struct Probe {
    fraction: f64,
    direction: PolicyAxis,
}

#[derive(Clone, Copy)]
struct PolicyAxis {
    axis: Unit3,
    residual_mm: f64,
}

impl From<PolicySolution> for PolicyAxis {
    fn from(solution: PolicySolution) -> Self {
        Self {
            axis: solution.axis,
            residual_mm: solution.residual_mm,
        }
    }
}

struct Joint {
    incoming: Tangent,
    outgoing: Tangent,
    in_axis: PolicyAxis,
    out_axis: PolicyAxis,
    split: bool,
    residual_mm: f64,
}

pub(super) fn orient_guide(
    path: Polyline3,
    spec: GuideSpec<'_>,
    pass: PassInfo,
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    locator: Option<&Locator<'_>>,
    normals: &ContactNormals,
) -> Result<OrientedGuide, PlanError> {
    let invalid_directions = || {
        PlanError::new(
            &job.op,
            Stage::Contact,
            Some(path.points()[0]),
            PlanErrorKind::InvalidInput,
            "Supply one projection direction per original guide vertex. Consecutive directions must not be antipodal.",
        )
    };
    let directions = match spec.projection {
        Projection::PerVertex(directions) => {
            let count = spec.chart.map_or(path.points().len(), |chart| {
                chart.edges.last().map_or(1, |edge| edge.source + 2)
            });
            if directions.len() != count
                || directions
                    .windows(2)
                    .any(|pair| slerp(pair[0], pair[1], 0.5).is_none())
            {
                return Err(invalid_directions());
            }
            Some(directions.as_slice())
        }
        _ => None,
    };
    let projection = match spec.projection {
        Projection::ToolAxis => ProjectionMode::ToolAxis,
        Projection::Fixed(direction) => ProjectionMode::Fixed(*direction),
        Projection::PerVertex(_) => ProjectionMode::PerVertex,
        Projection::ChartNormal => ProjectionMode::ChartNormal,
        Projection::CheckOnly | Projection::CheckOnlyAnalytic => ProjectionMode::CheckOnly,
    };
    if job.policy.guide_keys().iter().any(|key| !key.0.is_finite())
        || job
            .policy
            .guide_keys()
            .windows(2)
            .any(|pair| pair[0].0 >= pair[1].0)
    {
        return Err(PlanError::new(
            &job.op,
            Stage::AxisPolicy,
            Some(path.points()[0]),
            PlanErrorKind::InvalidInput,
            "Supply finite increasing guide orientation keys.",
        ));
    }
    let keys = job.policy.guide_keys();
    let vertices: Vec<_> = path
        .points()
        .iter()
        .enumerate()
        .map(|(i, &point)| {
            let s = path.param_of_vertex(i).unwrap_or_default();
            let after = keys.partition_point(|key| key.0 < s);
            let roundoff = 8.0 * f64::EPSILON * point.abs().max_element().max(s).max(1.0);
            // A keyed position made by the same decimal spacing can land a
            // few ulps from an existing vertex after length accumulation.
            // Coalesce them before inserting geometric breakpoints.
            let s = after
                .checked_sub(1)
                .and_then(|i| keys.get(i))
                .into_iter()
                .chain(keys.get(after))
                .min_by(|a, b| (a.0 - s).abs().total_cmp(&(b.0 - s).abs()))
                .filter(|key| (key.0 - s).abs() <= roundoff)
                .map_or(s, |key| key.0);
            let chart = spec.chart.map(|chart| chart.vertices[i]);
            let direction = directions.and_then(|directions| {
                let Some(chart) = spec.chart else {
                    return Some(directions[i]);
                };
                let Some(edge) = chart.edges.get(i) else {
                    return directions.last().copied();
                };
                slerp(
                    directions[edge.source],
                    directions[edge.source + 1],
                    edge.fractions[0],
                )
            });
            Vertex {
                point,
                s,
                chart_point: chart.map(|vertex| vertex.q),
                depth: chart.map_or(pass.depth, |vertex| vertex.depth),
                direction,
            }
        })
        .collect();
    let mut sampler = PolicySampler {
        job,
        env,
        locator,
        normals,
        projection,
        pass,
        reach: env.assembly.reach(),
        max_projection_rad: 0.0,
        exact_projection_mm: 0.0,
        policy_interpolation_mm: 0.0,
        sampled: Vec::with_capacity(vertices.len()),
        segments: Vec::new(),
        pieces: Vec::new(),
        original_start: 0.0,
        split_before: None,
        policy_gap: None,
    };
    let tangents = vertices
        .windows(2)
        .enumerate()
        .map(|(i, pair)| {
            if let Some(path) = spec.chart {
                let edge = path.edges[i];
                let length = edge.segment.length();
                if length > 0.0 {
                    let [a, b] = edge.fractions;
                    let slope = (pair[1].depth - pair[0].depth) / ((b - a) * length);
                    let tangent = |fraction| {
                        edge.segment
                            .tangent_at(fraction)
                            .map(|tangent| Tangent::Chart(tangent, slope))
                            .map_err(|_| tangent_error(job, pair[0]))
                    };
                    return Ok([tangent(a)?, tangent(b)?]);
                }
            }
            // Part-space guides and depth-only chart lines use the lifted
            // chord. The latter has no planar tangent or finite slope.
            let delta = pair[1].point - pair[0].point;
            Unit3::new(delta / delta.abs().max_element())
                .map(|direction| [Tangent::Part(direction); 2])
                .ok_or_else(|| tangent_error(job, pair[0]))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let Some(&last_tangent) = tangents.last() else {
        return Err(tangent_error(job, vertices[0]));
    };
    let orientation_share = env.tolerance.share(ToleranceStage::Orientation);
    let convergence = orientation_share * CONTACT_CONVERGENCE_FRACTION;
    let mut joints = Vec::<Joint>::with_capacity(vertices.len());
    for (i, &vertex) in vertices.iter().enumerate() {
        let seed = joints
            .last()
            .filter(|previous| previous.out_axis.residual_mm <= convergence)
            .map(|previous| previous.out_axis.axis);
        joints.push(
            sampler.joint(
                vertex,
                i.checked_sub(1)
                    .map(|previous| tangents[previous][1])
                    .unwrap_or(tangents[0][0]),
                tangents.get(i).map_or(last_tangent[1], |next| next[0]),
                seed,
            )?,
        );
    }

    let policy_share = if normals.uses_mesh_reference() {
        0.90
    } else {
        0.5
    };
    for (i, pair) in joints.windows(2).enumerate() {
        let [from, to] = [&pair[0], &pair[1]];
        let residual = from.residual_mm.max(to.residual_mm);
        // A shared axis at a small corner can itself cost just over half the
        // share in linear displacement. Reserve room above its exact error
        // for nearby probes, while leaving the rest to the contact locator.
        // Keep original guide arc lengths (including rejected intervals)
        // for policy keys. An excluded source segment cannot become a cut
        // even if both of its endpoints pass the later tip checks.
        if let Some(path) = spec.chart
            && !path.excluded.is_empty()
            && path.excluded[path.edges[i].source]
        {
            sampler.finish_piece(Some(SplitReason::OutsideContainment))?;
            continue;
        }
        let chart = spec.chart.map(|chart| chart.edges[i]);
        let edge = Edge {
            vertices: [vertices[i], vertices[i + 1]],
            tangents: [from.outgoing, to.incoming],
            reserve: (orientation_share * policy_share)
                .max(residual + (orientation_share - residual) / 4.0),
            chart,
            exact: chart
                .filter(|_| matches!(projection, ProjectionMode::CheckOnly))
                .and_then(|chart| chart.exact),
        };
        let mut previous = Probe {
            fraction: 0.0,
            direction: from.out_axis,
        };
        let [a, b] = edge.vertices;
        let start = keys.partition_point(|key| key.0 <= a.s);
        let end = keys.partition_point(|key| key.0 < b.s);
        let keys = keys.get(start..end).ok_or_else(|| {
            PlanError::new(
                &job.op,
                Stage::AxisPolicy,
                Some(a.point),
                PlanErrorKind::InvalidInput,
                "Supply finite increasing guide orientation keys.",
            )
        })?;
        for &(s, _) in keys {
            let fraction = (s - a.s) / (b.s - a.s);
            let mut at = edge.vertex(fraction);
            if at.point == a.point || at.point == b.point {
                continue;
            }
            at.s = s;
            let tangent = edge.tangents[0]
                .interpolate(edge.tangents[1], fraction)
                .ok_or_else(|| tangent_error(job, at))?;
            let key = Probe {
                fraction,
                direction: sampler.evaluate(at, tangent, Solve::Converge(None))?.into(),
            };
            sampler.refine(edge, previous, key, 0)?;
            previous = key;
        }
        sampler.refine(
            edge,
            previous,
            Probe {
                fraction: 1.0,
                direction: to.in_axis,
            },
            0,
        )?;
        if to.split {
            sampler.finish_piece(Some(SplitReason::AxisCorner))?;
        }
    }
    sampler.finish_piece(None)?;
    if sampler.pieces.is_empty()
        && let Some(at) = sampler.policy_gap
    {
        return Err(sampler.tolerance_error(
            at,
            "No guide interval satisfies the contact-dependent axis policy.",
        ));
    }
    Ok(OrientedGuide {
        pieces: sampler.pieces,
        max_projection_rad: sampler.max_projection_rad,
        exact_projection_mm: sampler.exact_projection_mm,
        policy_interpolation_mm: sampler.policy_interpolation_mm,
    })
}

struct PolicySampler<'a, 'job, 'env> {
    job: &'a OpInput<'job>,
    env: &'a PlanEnv<'env>,
    locator: Option<&'a Locator<'a>>,
    normals: &'a ContactNormals,
    projection: ProjectionMode,
    pass: PassInfo,
    reach: f64,
    max_projection_rad: f64,
    exact_projection_mm: f64,
    policy_interpolation_mm: f64,
    sampled: Vec<(Point3, Unit3)>,
    segments: Vec<(Edge, [f64; 2])>,
    pieces: Vec<OrientedPiece>,
    original_start: f64,
    split_before: Option<SplitReason>,
    policy_gap: Option<Point3>,
}

impl PolicySampler<'_, '_, '_> {
    fn chart_error(&self, vertex: Vertex, err: GeomError) -> PlanError {
        PlanError::new(
            &self.job.op,
            Stage::Chart,
            Some(vertex.point),
            PlanErrorKind::InvalidInput,
            err.to_string(),
        )
    }

    fn joint(
        &mut self,
        vertex: Vertex,
        mut incoming: Tangent,
        mut outgoing: Tangent,
        seed: Option<Unit3>,
    ) -> Result<Joint, PlanError> {
        let left = part_tangent(self.job, vertex, incoming)?;
        let right = part_tangent(self.job, vertex, outgoing)?;
        let smooth = left.angle_to(&right) <= SMOOTH_TURN_RAD;
        let in_axis: PolicyAxis = if smooth {
            let tangent = incoming
                .interpolate(outgoing, 0.5)
                .ok_or_else(|| tangent_error(self.job, vertex))?;
            incoming = tangent;
            outgoing = tangent;
            self.evaluate(vertex, tangent, Solve::Converge(seed))?
                .into()
        } else {
            self.evaluate(vertex, incoming, Solve::Converge(seed))?
                .into()
        };
        let out_axis = if smooth {
            in_axis
        } else {
            self.evaluate(vertex, outgoing, Solve::Converge(Some(in_axis.axis)))?
                .into()
        };
        let share = self.env.tolerance.share(ToleranceStage::Orientation);
        let split = displacement(self.reach, in_axis.axis.angle_to(&out_axis.axis)) > share;
        if split || smooth {
            return Ok(Joint {
                incoming,
                outgoing,
                in_axis,
                out_axis,
                split,
                residual_mm: 0.0,
            });
        }

        let [a, b] = [in_axis.axis, out_axis.axis];
        let shared = slerp(a, b, 0.5).unwrap_or_else(|| a.any_orthonormal_pair().0);
        let corner_mm = displacement(self.reach, a.angle_to(&shared).max(b.angle_to(&shared)));
        let shared = PolicyAxis {
            axis: shared,
            residual_mm: corner_mm + in_axis.residual_mm.max(out_axis.residual_mm),
        };
        Ok(Joint {
            incoming,
            outgoing,
            in_axis: shared,
            out_axis: shared,
            split,
            residual_mm: corner_mm,
        })
    }

    fn finish_piece(&mut self, after: Option<SplitReason>) -> Result<(), PlanError> {
        if self.segments.is_empty() {
            if self.split_before != Some(SplitReason::PolicyDiscontinuity) {
                self.split_before = after;
            }
            return Ok(());
        }
        let (points, axes): (Vec<_>, Vec<_>) = self.sampled.drain(..).unzip();
        let first = points.first().copied();
        let path = Polyline3::new(points).map_err(|err| {
            PlanError::new(
                &self.job.op,
                Stage::AxisPolicy,
                first,
                PlanErrorKind::ToleranceNotAchievable,
                err.to_string(),
            )
        })?;
        let segments = std::mem::take(&mut self.segments)
            .into_iter()
            .enumerate()
            .map(|(i, (edge, fractions))| {
                Ok(PolicySegment {
                    end: path
                        .param_of_vertex(i + 1)
                        .map_err(|err| self.chart_error(edge.vertices[0], err))?,
                    edge,
                    fractions,
                })
            })
            .collect::<Result<_, PlanError>>()?;
        self.pieces.push(OrientedPiece {
            path,
            axes,
            original_start: self.original_start,
            field: PolicyField {
                pass: self.pass,
                segments,
                projection: self.projection,
            },
            split_before: self.split_before,
            split_after: after,
        });
        self.split_before = after;
        Ok(())
    }

    fn tolerance_error(&self, at: Point3, message: impl Into<String>) -> PlanError {
        PlanError::new(
            &self.job.op,
            Stage::AxisPolicy,
            Some(at),
            PlanErrorKind::ToleranceNotAchievable,
            message,
        )
    }

    fn evaluate(
        &mut self,
        vertex: Vertex,
        tangent: Tangent,
        solve: Solve,
    ) -> Result<PolicySolution, PlanError> {
        self.env
            .cancellation
            .check(&self.job.op, Stage::AxisPolicy)?;
        let point = pass_point(self.job, self.pass, vertex, tangent)?;
        let solved = iterate(
            self.job,
            self.env,
            self.locator,
            self.normals,
            point,
            solve,
            self.projection.cast(point, vertex),
        )?;
        let selection = solved.selection;
        self.max_projection_rad = self.max_projection_rad.max(selection.machine_error_rad);
        self.exact_projection_mm = self.exact_projection_mm.max(selection.exact_mm);
        Ok(solved)
    }

    fn refine(
        &mut self,
        edge: Edge,
        start: Probe,
        end: Probe,
        depth: usize,
    ) -> Result<(), PlanError> {
        let fractions = PROBES.map(|t| (end.fraction - start.fraction).mul_add(t, start.fraction));
        let [left, middle, right] = fractions.map(|fraction| edge.vertex(fraction));
        let [incoming, outgoing] = edge.tangents;
        let contact = self.locator.is_some()
            && self.job.policy.needs_contact_normal()
            && !self.job.policy.controls_contact(self.env.assembly.cutter());
        let interpolated =
            PROBES.map(|fraction| slerp(start.direction.axis, end.direction.axis, fraction));
        let tangent = |vertex, fraction| {
            incoming
                .interpolate(outgoing, fraction)
                .ok_or_else(|| tangent_error(self.job, vertex))
        };
        let tangents = [
            tangent(left, fractions[0])?,
            tangent(middle, fractions[1])?,
            tangent(right, fractions[2])?,
        ];
        let vertices = [left, middle, right];
        let mut measured = [None; 3];
        let mut probe = |sampler: &mut Self, i: usize| {
            if let Some(trial) = measured[i] {
                return Ok(trial);
            }
            let axis = interpolated[i];
            let solve = if contact {
                axis.map_or(Solve::Converge(None), Solve::Probe)
            } else {
                Solve::Converge(axis)
            };
            let trial = sampler.evaluate(vertices[i], tangents[i], solve)?;
            measured[i] = Some(trial);
            Ok::<_, PlanError>(trial)
        };
        let mut deviation = start.direction.residual_mm.max(end.direction.residual_mm);
        let order = if contact { [1, 0, 2] } else { [0, 1, 2] };
        for i in order {
            if contact && deviation > edge.reserve {
                break;
            }
            let trial = probe(self, i)?;
            let error = interpolated[i].map_or(f64::INFINITY, |axis| {
                displacement(self.reach, axis.angle_to(&trial.axis)) + trial.residual_mm
            });
            deviation = deviation.max(error);
        }
        let a = edge.vertex(start.fraction);
        let to = edge.vertex(end.fraction).point;
        if deviation <= edge.reserve {
            self.policy_interpolation_mm = self.policy_interpolation_mm.max(deviation);
            if a.point == to {
                return Err(self.tolerance_error(
                    to,
                    "An orientation interval is below guide-coordinate precision.",
                ));
            }
            if self.sampled.is_empty() {
                self.original_start = a.s;
                self.sampled.push((a.point, start.direction.axis));
            }
            self.sampled.push((to, end.direction.axis));
            self.segments.push((edge, [start.fraction, end.fraction]));
            if contact
                && self.normals.uses_mesh_reference()
                && self.job.policy.guide_keys().is_empty()
            {
                self.compact_tail()?;
            }
        } else {
            let at_limit =
                depth == MAX_POLICY_DEPTH || middle.point == a.point || middle.point == to;
            // The midpoint becomes a vertex of the two child intervals.
            // Tighten its solve so the endpoint residual leaves room for
            // further interpolation on both sides.
            let resume = |trial| Solve::Resume {
                trial,
                target_mm: edge.reserve,
            };
            let mut mid = probe(self, 1)?;
            let target_mm = self.env.tolerance.share(ToleranceStage::Orientation)
                * CONTACT_CONVERGENCE_FRACTION;
            if contact && mid.residual_mm > target_mm {
                mid = self.evaluate(
                    middle,
                    tangents[1],
                    Solve::Resume {
                        trial: mid,
                        target_mm,
                    },
                )?;
            }
            let width = a.point.distance(to);
            let localized = width <= self.env.tolerance.share(ToleranceStage::Contact) / 8.0;
            let short = width <= self.env.tolerance.total();
            let unsolved = |residual_mm| residual_mm > edge.reserve;
            let all_anchors_unsolved = [
                start.direction.residual_mm,
                mid.residual_mm,
                end.direction.residual_mm,
            ]
            .into_iter()
            .all(unsolved);
            if contact && (localized || (short && (at_limit || all_anchors_unsolved))) {
                let left_trial = probe(self, 0)?;
                let right_trial = probe(self, 2)?;
                let requested = [
                    start.direction.axis,
                    left_trial.selection.decision.final_axis,
                    mid.axis,
                    right_trial.selection.decision.final_axis,
                    end.direction.axis,
                ];
                let jump = requested.windows(2).any(|pair| {
                    displacement(self.reach, pair[0].angle_to(&pair[1])) > edge.reserve
                });
                let residuals = [
                    start.direction.residual_mm,
                    left_trial.residual_mm,
                    mid.residual_mm,
                    right_trial.residual_mm,
                    end.direction.residual_mm,
                ];
                // Search wider intervals for usable subpieces before dropping
                // an interval whose endpoint and interior solves all failed.
                let localized_gap = (localized || (at_limit && short))
                    && (jump || residuals.into_iter().any(unsolved));
                let unresolved_interval = !localized_gap
                    && short
                    && residuals.into_iter().all(unsolved)
                    && unsolved(
                        self.evaluate(left, tangents[0], resume(left_trial))?
                            .residual_mm,
                    )
                    && unsolved(
                        self.evaluate(right, tangents[2], resume(right_trial))?
                            .residual_mm,
                    );
                if localized_gap || unresolved_interval {
                    // Omit the uncertified chord. Accepted intervals on either
                    // side retain their own one-sided contact solutions.
                    if self.split_before != Some(SplitReason::PolicyDiscontinuity)
                        || !self.segments.is_empty()
                    {
                        stats::record(|work| work.policy_splits += 1);
                    }
                    self.policy_gap.get_or_insert(a.point);
                    return self.finish_piece(Some(SplitReason::PolicyDiscontinuity));
                }
            }
            if at_limit {
                return Err(self.tolerance_error(
                    middle.point,
                    format!(
                        "The tool-axis policy cannot be interpolated within {:.6} mm at assembly reach.",
                        edge.reserve,
                    ),
                ));
            }
            let mid = Probe {
                fraction: fractions[1],
                direction: mid.into(),
            };
            self.refine(edge, start, mid, depth + 1)?;
            self.refine(edge, mid, end, depth + 1)?;
        }
        Ok(())
    }

    // Bisection can leave short adjacent intervals on either side of a
    // narrow change in the normal field. Keep an original guide edge and
    // its tangent definition intact. Remove a subdivision knot only after
    // rechecking that location and the usual probes on the longer chord.
    fn compact_tail(&mut self) -> Result<(), PlanError> {
        'merge: while let [.., (previous, [left, join]), (edge, [next, right])] =
            self.segments.as_slice()
        {
            let [left, join, next, right] = [*left, *join, *next, *right];
            let edge = *edge;
            if previous.vertices.map(|vertex| vertex.s) != edge.vertices.map(|vertex| vertex.s)
                || join != next
                || left >= join
                || join >= right
            {
                break;
            }
            let [.., (_, start_axis), _, (_, end_axis)] = self.sampled.as_slice() else {
                break;
            };
            let [start_axis, end_axis] = [*start_axis, *end_axis];
            let join_fraction = (join - left) / (right - left);
            let mut deviation: f64 = 0.0;
            for (index, t) in [join_fraction, 0.5, 0.25, 0.75].into_iter().enumerate() {
                if index != 0 && t == join_fraction {
                    continue;
                }
                let fraction = if index == 0 {
                    join
                } else {
                    (right - left).mul_add(t, left)
                };
                let vertex = edge.vertex(fraction);
                let tangent = edge.tangents[0]
                    .interpolate(edge.tangents[1], fraction)
                    .ok_or_else(|| tangent_error(self.job, vertex))?;
                let Some(axis) = slerp(start_axis, end_axis, t) else {
                    break 'merge;
                };
                let trial = match self.evaluate(vertex, tangent, Solve::Probe(axis)) {
                    Ok(trial) => trial,
                    // An inconclusive cast rejects this optional chord.
                    Err(error) if matches!(&error.kind, PlanErrorKind::Contact(_)) => break 'merge,
                    Err(error) => return Err(error),
                };
                let error =
                    displacement(self.reach, axis.angle_to(&trial.axis)) + trial.residual_mm;
                if error > edge.reserve {
                    break 'merge;
                }
                deviation = deviation.max(error);
            }
            // The endpoint residuals were checked on the original intervals.
            // Keep the recorded maximum, including any larger original error.
            self.policy_interpolation_mm = self.policy_interpolation_mm.max(deviation);
            let end = self.sampled.pop();
            self.sampled.pop();
            self.sampled.extend(end);
            self.segments.pop();
            self.segments.pop();
            self.segments.push((edge, [left, right]));
        }
        Ok(())
    }
}

fn project(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    reach: f64,
    tip: Point3,
    requested: Unit3,
    freedom: AxisFreedom,
    message: &str,
) -> Result<(AxisProjection, f64), PlanError> {
    let projection = env.admissible.project(requested);
    let error_rad = projection.error_rad;
    let linear = displacement(reach, error_rad);
    if !(0.0..=std::f64::consts::PI).contains(&error_rad)
        || (freedom == AxisFreedom::Exact
            && linear > env.tolerance.share(ToleranceStage::Orientation))
    {
        return Err(PlanError::new(
            &job.op,
            Stage::Admissibility,
            Some(tip),
            PlanErrorKind::UnreachableOrientation { error_rad },
            format!("{message} (nearest axis is {error_rad:.6} rad away)."),
        ));
    }
    Ok((projection, linear))
}

fn tangent_error(job: &OpInput<'_>, vertex: Vertex) -> PlanError {
    PlanError::new(
        &job.op,
        Stage::AxisPolicy,
        Some(vertex.point),
        PlanErrorKind::InvalidInput,
        "A cutting guide needs a valid tangent from distinct points.",
    )
}

fn part_tangent(job: &OpInput<'_>, vertex: Vertex, tangent: Tangent) -> Result<Unit3, PlanError> {
    match tangent {
        Tangent::Part(tangent) => Ok(tangent),
        Tangent::Chart(direction, slope) => {
            let q = vertex
                .chart_point
                .ok_or_else(|| tangent_error(job, vertex))?;
            let error = |err: GeomError| {
                PlanError::new(
                    &job.op,
                    Stage::Chart,
                    Some(vertex.point),
                    PlanErrorKind::InvalidInput,
                    err.to_string(),
                )
            };
            let tangent = job
                .chart
                .lift_tangent(q, vertex.depth, direction)
                .map_err(error)?;
            if slope == 0.0 {
                return Ok(tangent);
            }
            let metric = job.chart.metric(q, vertex.depth).map_err(error)?;
            let normal = job.chart.nominal_axis(q, vertex.depth).map_err(error)?;
            Unit3::new(tangent.get() * metric.length(direction.get()) + normal.get() * slope)
                .ok_or_else(|| tangent_error(job, vertex))
        }
    }
}

fn pass_point(
    job: &OpInput<'_>,
    pass: PassInfo,
    vertex: Vertex,
    tangent: Tangent,
) -> Result<PassPoint, PlanError> {
    let chart_error = |err: GeomError| {
        PlanError::new(
            &job.op,
            Stage::Chart,
            Some(vertex.point),
            PlanErrorKind::InvalidInput,
            err.to_string(),
        )
    };
    let q = match vertex.chart_point {
        Some(q) => q,
        None => job.chart.to_chart(vertex.point).map_err(chart_error)?,
    };
    Ok(PassPoint {
        guide: vertex.point,
        guide_parameter: vertex.s,
        pass,
        previous_axis: None,
        chart_point: Some(q),
        chart_normal: job
            .chart
            .nominal_axis(q, vertex.depth)
            .map_err(chart_error)?,
        feed_direction: part_tangent(job, vertex, tangent)?,
        contact_normal: None,
        tip: None,
    })
}

// Same shortest arc used by the contact sampler. Opposite axes require a
// policy-supplied intermediate direction before the motion is unambiguous.
pub(super) fn slerp(a: Unit3, b: Unit3, t: f64) -> Option<Unit3> {
    if a == b || t == 0.0 {
        return Some(a);
    }
    if t == 1.0 {
        return Some(b);
    }
    let u = a.get().normalize();
    let v = b.get().normalize();
    let cross = u.cross(v);
    let dot = u.dot(v);
    if cross.length() <= 16.0 * f64::EPSILON {
        return (dot > 0.0).then_some(a);
    }
    let tangent = cross.cross(u).normalize();
    let (sin, cos) = (cross.length().atan2(dot) * t).sin_cos();
    Unit3::new(u * cos + tangent * sin)
}

pub(super) fn check_located_axes(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    samples: &[chipwise_toolpath::PoseSample],
    explicit: bool,
) -> Result<(f64, f64), PlanError> {
    let reach = env.assembly.reach();
    let mut explicit_error_rad: f64 = 0.0;
    let mut explicit_error_mm: f64 = 0.0;
    let mut check = |tip, axis| {
        env.cancellation.check(&job.op, Stage::Admissibility)?;
        let (projection, linear) = project(
            job,
            env,
            reach,
            tip,
            axis,
            AxisFreedom::Exact,
            "The interpolated tool direction is outside the machine's reachable set",
        )?;
        if explicit {
            explicit_error_rad = explicit_error_rad.max(projection.error_rad);
            explicit_error_mm = explicit_error_mm.max(linear);
        }
        Ok::<_, PlanError>(())
    };
    for (i, sample) in samples.iter().enumerate() {
        check(sample.tip, sample.axis)?;
        // Pose sources supply their own interpolation and skip the guide
        // policy checks. Check their chord interiors as well as vertices.
        if explicit && let Some(next) = samples.get(i + 1).filter(|next| next.axis != sample.axis) {
            for fraction in PROBES {
                if let Some(axis) = slerp(sample.axis, next.axis, fraction) {
                    check(sample.tip.lerp(next.tip, fraction), axis)?;
                }
            }
        }
    }
    Ok((explicit_error_rad, explicit_error_mm))
}
