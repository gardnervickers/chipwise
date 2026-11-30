//! Sample a policy on the guide before feeding its orientation field to the locator.

use chipwise_contact::Locator;
use chipwise_geom::{
    GeomError, Point2, Point3, Polyline3, Unit2, Unit3, tolerance::ToleranceStage,
};

use crate::{
    axis::{AxisFreedom, PassPoint, Projection},
    pattern::PassInfo,
};

use super::{
    OpInput, PlanEnv, PlanError, PlanErrorKind, Stage,
    precedence::{displacement, iterate},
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
}

/// The original chart and tangent interpolation on each refined guide edge.
pub(super) struct PolicyField {
    pass: PassInfo,
    segments: Vec<PolicySegment>,
}

struct PolicySegment {
    end: f64,
    edge: Edge,
    fractions: [f64; 2],
}

impl PolicyField {
    pub fn at(&self, job: &OpInput<'_>, s: f64) -> Result<PassPoint, PlanError> {
        let i = self
            .segments
            .partition_point(|segment| segment.end < s)
            .min(self.segments.len() - 1);
        let segment = &self.segments[i];
        let start = i.checked_sub(1).map_or(0.0, |prev| self.segments[prev].end);
        let t = ((s - start) / (segment.end - start)).clamp(0.0, 1.0);
        let [a, b] = segment.fractions;
        let fraction = (b - a).mul_add(t, a);
        let edge = segment.edge;
        let vertex = edge.vertices[0].lerp(edge.vertices[1], fraction);
        let [from, to] = edge.tangents;
        let tangent = from
            .interpolate(to, fraction)
            .ok_or_else(|| tangent_error(job, vertex))?;
        pass_point(job, self.pass, vertex, tangent)
    }
}

#[derive(Clone, Copy)]
struct Vertex {
    point: Point3,
    chart_point: Option<Point2>,
    s: f64,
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
        }
    }
}

#[derive(Clone, Copy)]
enum Tangent {
    Chart(Unit2),
    Part(Unit3),
}

impl Tangent {
    fn between(from: Vertex, to: Vertex) -> Option<Self> {
        if let Some((a, b)) = from.chart_point.zip(to.chart_point) {
            let delta = b - a;
            Unit2::new(delta / delta.abs().max_element()).map(Self::Chart)
        } else {
            let delta = to.point - from.point;
            Unit3::new(delta / delta.abs().max_element()).map(Self::Part)
        }
    }

    fn interpolate(self, other: Self, fraction: f64) -> Option<Self> {
        match (self, other) {
            (Self::Chart(a), Self::Chart(b)) => {
                let a = a.get();
                let b = b.get();
                let angle = a.perp_dot(b).atan2(a.dot(b));
                let (sin, cos) = (angle * fraction).sin_cos();
                Unit2::new(a * cos + a.perp() * sin).map(Self::Chart)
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
}

#[derive(Clone, Copy)]
struct Probe {
    fraction: f64,
    axis: Unit3,
}

struct Joint {
    incoming: Tangent,
    outgoing: Tangent,
    in_axis: Unit3,
    out_axis: Unit3,
    split: bool,
    residual_mm: f64,
}

pub(super) fn orient_guide(
    path: Polyline3,
    chart_coordinates: Option<Vec<Point2>>,
    pass: PassInfo,
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    locator: Option<&Locator<'_>>,
) -> Result<OrientedGuide, PlanError> {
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
            Vertex {
                point,
                s,
                chart_point: chart_coordinates.as_ref().map(|coords| coords[i]),
            }
        })
        .collect();
    let mut sampler = PolicySampler {
        job,
        env,
        locator,
        pass,
        reach: env.assembly.reach(),
        max_projection_rad: 0.0,
        exact_projection_mm: 0.0,
        policy_interpolation_mm: 0.0,
        sampled: Vec::with_capacity(vertices.len()),
        segments: Vec::new(),
    };
    let tangents = vertices
        .windows(2)
        .map(|pair| Tangent::between(pair[0], pair[1]).ok_or_else(|| tangent_error(job, pair[0])))
        .collect::<Result<Vec<_>, _>>()?;
    let Some(&last_tangent) = tangents.last() else {
        return Err(tangent_error(job, vertices[0]));
    };
    let joints = vertices
        .iter()
        .enumerate()
        .map(|(i, &vertex)| {
            sampler.joint(
                vertex,
                i.checked_sub(1)
                    .map(|previous| tangents[previous])
                    .unwrap_or(tangents[0]),
                tangents.get(i).copied().unwrap_or(last_tangent),
            )
        })
        .collect::<Result<Vec<_>, _>>()?;

    let orientation_share = env.tolerance.share(ToleranceStage::Orientation);
    let mut pieces = Vec::new();
    let mut original_start = 0.0;
    sampler
        .sampled
        .push((vertices[0].point, joints[0].out_axis));
    for (i, pair) in joints.windows(2).enumerate() {
        let [from, to] = [&pair[0], &pair[1]];
        let residual = from.residual_mm.max(to.residual_mm);
        sampler.policy_interpolation_mm = sampler.policy_interpolation_mm.max(residual);
        // A shared axis at a small corner can itself cost just over half the
        // share in linear displacement. Reserve room above its exact error
        // for nearby probes, while leaving the rest to the contact locator.
        let edge = Edge {
            vertices: [vertices[i], vertices[i + 1]],
            tangents: [from.outgoing, to.incoming],
            reserve: (orientation_share / 2.0).max(residual + (orientation_share - residual) / 4.0),
        };
        let mut previous = Probe {
            fraction: 0.0,
            axis: from.out_axis,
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
            let mut at = a.lerp(b, fraction);
            if at.point == a.point || at.point == b.point {
                continue;
            }
            at.s = s;
            let tangent = edge.tangents[0]
                .interpolate(edge.tangents[1], fraction)
                .ok_or_else(|| tangent_error(job, at))?;
            let key = Probe {
                fraction,
                axis: sampler.evaluate(at, tangent, None)?,
            };
            sampler.refine(edge, previous, key, 0)?;
            previous = key;
        }
        sampler.refine(
            edge,
            previous,
            Probe {
                fraction: 1.0,
                axis: to.in_axis,
            },
            0,
        )?;
        if to.split {
            pieces.push(sampler.finish_piece(original_start)?);
            original_start = path
                .param_of_vertex(i + 1)
                .map_err(|err| sampler.chart_error(vertices[i + 1], err))?;
            sampler.sampled.push((vertices[i + 1].point, to.out_axis));
        }
    }
    pieces.push(sampler.finish_piece(original_start)?);
    Ok(OrientedGuide {
        pieces,
        max_projection_rad: sampler.max_projection_rad,
        exact_projection_mm: sampler.exact_projection_mm,
        policy_interpolation_mm: sampler.policy_interpolation_mm,
    })
}

struct PolicySampler<'a, 'job, 'env> {
    job: &'a OpInput<'job>,
    env: &'a PlanEnv<'env>,
    locator: Option<&'a Locator<'a>>,
    pass: PassInfo,
    reach: f64,
    max_projection_rad: f64,
    exact_projection_mm: f64,
    policy_interpolation_mm: f64,
    sampled: Vec<(Point3, Unit3)>,
    segments: Vec<(Edge, [f64; 2])>,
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
    ) -> Result<Joint, PlanError> {
        let left = part_tangent(self.job, self.pass.depth, vertex, incoming)?;
        let right = part_tangent(self.job, self.pass.depth, vertex, outgoing)?;
        let smooth = left.angle_to(&right) <= SMOOTH_TURN_RAD;
        let in_axis = if smooth {
            let tangent = incoming
                .interpolate(outgoing, 0.5)
                .ok_or_else(|| tangent_error(self.job, vertex))?;
            incoming = tangent;
            outgoing = tangent;
            self.evaluate(vertex, tangent, None)?
        } else {
            self.evaluate(vertex, incoming, None)?
        };
        let out_axis = if smooth {
            in_axis
        } else {
            self.evaluate(vertex, outgoing, None)?
        };
        let share = self.env.tolerance.share(ToleranceStage::Orientation);
        let split = displacement(self.reach, in_axis.angle_to(&out_axis)) > share;
        if split {
            return Ok(Joint {
                incoming,
                outgoing,
                in_axis,
                out_axis,
                split,
                residual_mm: 0.0,
            });
        }

        let shared =
            slerp(in_axis, out_axis, 0.5).unwrap_or_else(|| in_axis.any_orthonormal_pair().0);
        let residual_mm = displacement(
            self.reach,
            in_axis.angle_to(&shared).max(out_axis.angle_to(&shared)),
        );
        Ok(Joint {
            incoming,
            outgoing,
            in_axis: shared,
            out_axis: shared,
            split,
            residual_mm,
        })
    }

    fn finish_piece(&mut self, original_start: f64) -> Result<OrientedPiece, PlanError> {
        let (points, axes): (Vec<_>, Vec<_>) = self.sampled.drain(..).unzip();
        let path = Polyline3::new(points).map_err(|err| {
            PlanError::new(
                &self.job.op,
                Stage::AxisPolicy,
                None,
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
        Ok(OrientedPiece {
            path,
            axes,
            original_start,
            field: PolicyField {
                pass: self.pass,
                segments,
            },
        })
    }

    fn evaluate(
        &mut self,
        vertex: Vertex,
        tangent: Tangent,
        seed: Option<Unit3>,
    ) -> Result<Unit3, PlanError> {
        self.env
            .cancellation
            .check(&self.job.op, Stage::AxisPolicy)?;
        let point = pass_point(self.job, self.pass, vertex, tangent)?;
        let selection = iterate(self.job, self.env, self.locator, point, seed)?;
        self.max_projection_rad = self.max_projection_rad.max(selection.machine_error_rad);
        self.exact_projection_mm = self.exact_projection_mm.max(selection.exact_mm);
        Ok(selection.decision.final_axis)
    }

    fn refine(
        &mut self,
        edge: Edge,
        start: Probe,
        end: Probe,
        depth: usize,
    ) -> Result<(), PlanError> {
        let [a, b] = edge.vertices;
        let fractions = PROBES.map(|t| (end.fraction - start.fraction).mul_add(t, start.fraction));
        let [left, middle, right] = fractions.map(|fraction| a.lerp(b, fraction));
        let [incoming, outgoing] = edge.tangents;
        let mut evaluate = |vertex, fraction| {
            let tangent = incoming
                .interpolate(outgoing, fraction)
                .ok_or_else(|| tangent_error(self.job, vertex))?;
            self.evaluate(
                vertex,
                tangent,
                slerp(
                    start.axis,
                    end.axis,
                    (fraction - start.fraction) / (end.fraction - start.fraction),
                ),
            )
        };
        let directions = [
            evaluate(left, fractions[0])?,
            evaluate(middle, fractions[1])?,
            evaluate(right, fractions[2])?,
        ];
        let mut deviation: f64 = 0.0;
        for (fraction, requested) in PROBES.into_iter().zip(directions) {
            let error = slerp(start.axis, end.axis, fraction).map_or(f64::INFINITY, |axis| {
                displacement(self.reach, axis.angle_to(&requested))
            });
            deviation = deviation.max(error);
        }
        let to = a.lerp(b, end.fraction).point;
        if deviation <= edge.reserve {
            self.policy_interpolation_mm = self.policy_interpolation_mm.max(deviation);
            if self.sampled.last().is_some_and(|&(point, _)| point == to) {
                return Err(PlanError::new(
                    &self.job.op,
                    Stage::AxisPolicy,
                    Some(to),
                    PlanErrorKind::ToleranceNotAchievable,
                    "An orientation interval is below guide-coordinate precision.",
                ));
            }
            self.sampled.push((to, end.axis));
            self.segments.push((edge, [start.fraction, end.fraction]));
        } else {
            let from = a.lerp(b, start.fraction).point;
            if depth == MAX_POLICY_DEPTH || middle.point == from || middle.point == to {
                return Err(PlanError::new(
                    &self.job.op,
                    Stage::AxisPolicy,
                    Some(middle.point),
                    PlanErrorKind::ToleranceNotAchievable,
                    format!(
                        "The tool-axis policy cannot be interpolated within {:.6} mm at assembly reach.",
                        edge.reserve,
                    ),
                ));
            }
            let mid = Probe {
                fraction: fractions[1],
                axis: directions[1],
            };
            self.refine(edge, start, mid, depth + 1)?;
            self.refine(edge, mid, end, depth + 1)?;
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
) -> Result<(Projection, f64), PlanError> {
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

fn part_tangent(
    job: &OpInput<'_>,
    depth: f64,
    vertex: Vertex,
    tangent: Tangent,
) -> Result<Unit3, PlanError> {
    match tangent {
        Tangent::Part(tangent) => Ok(tangent),
        Tangent::Chart(direction) => {
            let q = vertex
                .chart_point
                .ok_or_else(|| tangent_error(job, vertex))?;
            job.chart.lift_tangent(q, depth, direction).map_err(|err| {
                PlanError::new(
                    &job.op,
                    Stage::Chart,
                    Some(vertex.point),
                    PlanErrorKind::InvalidInput,
                    err.to_string(),
                )
            })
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
        chart_normal: job.chart.nominal_axis(q, pass.depth).map_err(chart_error)?,
        feed_direction: part_tangent(job, pass.depth, vertex, tangent)?,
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
