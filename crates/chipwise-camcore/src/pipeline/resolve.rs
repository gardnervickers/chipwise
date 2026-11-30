//! Convert generated passes to pieces with checked cutting chords.

use chipwise_contact::{
    AdaptiveInterval, AdaptiveOptions, ClearanceChecker, Guide, GuideAxes, GuideProjection,
    LinearMove, LocateContact, Locator, PoseCurve, PoseReport, SweepOptions, SweepStatus, ToolPose,
    gouge, swept_clearance, swept_gouge,
};
use chipwise_geom::{
    Aabb3, Point2, Point3, Polyline3, Unit3,
    tolerance::{ToleranceBudget, ToleranceStage, ToleranceUse},
};
use chipwise_toolpath::{Contact, MoveTag, PoseSample};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{
    axis::{AxisDecision, AxisFreedom, PassPoint},
    pattern::{Pass, PassInfo, PatternCtx},
};

use super::{
    OpInput, PlanEnv, PlanError, PlanErrorKind, PlanOptions, SmoothingOptions, Stage,
    collision::{Previous, Recovery, collision, validate_responses},
    orientation::{PolicyField, check_located_axes, orient_guide, slerp},
    precedence::{cast, displacement, iterate, request},
};

const POSE_GOUGE_RESOLUTION_MM: f64 = 1.0e-5;

/// Why two pieces of the same pass require a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum SplitReason {
    /// Contact entered a new phase, or the tool-tip locus jumped.
    ContactTransition {
        /// The contact solver identified a height jump within the same phase.
        height_jump: bool,
    },
    /// The contact solver could not certify the interval.
    ContactUnresolved,
    /// A sharp guide corner requires distinct incoming and outgoing tool axes.
    AxisCorner,
    /// A sampled pose failed gouge or collision clearance.
    PoseCollision,
    /// A cutting chord failed clearance or contact-deviation certification.
    SweepCollision,
}

/// A contiguous, checked piece of a pattern pass, in execution order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedPass {
    /// Metadata of the original pass, including its stable ID.
    pub info: PassInfo,
    /// Ordered canonical poses, with contact information where available.
    pub samples: Vec<PoseSample>,
    /// Arc length in mm along the original lifted guide, one value per pose.
    /// Explicit pose sources have no guide parameters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guide_parameters: Option<Vec<f64>>,
    /// Axis precedence at each guide sample. Explicit pose sources supply their own axes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub axis_decisions: Vec<AxisDecision>,
    /// Axial lift in mm at each sample when a lift occurred in this piece.
    /// A lifted sample has no contact witness. An empty vector means no lifts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub off_contact: Vec<Option<f64>>,
    /// Reason for a split before this piece, if applicable.
    pub split_before: Option<SplitReason>,
    /// Reason for a split after this piece, if applicable.
    pub split_after: Option<SplitReason>,
}

/// Result of the pipeline up to, and including, the smoothing hook.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedOperation {
    /// Checked pieces in pattern order.
    pub passes: Vec<ResolvedPass>,
    /// Bounds recorded in each planning stage, in mm.
    pub tolerance: ToleranceUse,
    /// Largest policy-to-machine projection angle, including flexible retargeting.
    pub max_projection_error_rad: f64,
}

/// Resolve a pattern into pieces for a linker. Passes resolve in parallel;
/// reductions and error selection follow input order.
pub fn resolve(job: &OpInput<'_>, env: &PlanEnv<'_>) -> Result<ResolvedOperation, PlanError> {
    resolve_with_options(job, env, &PlanOptions::default())
}

/// Resolve pattern pieces, optionally smoothing each piece after clearance.
pub fn resolve_with_options(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    options: &PlanOptions,
) -> Result<ResolvedOperation, PlanError> {
    let error =
        |stage, message| PlanError::new(&job.op, stage, None, PlanErrorKind::InvalidInput, message);
    env.progress(0.0, Stage::Pattern);
    env.cancellation.check(&job.op, Stage::Pattern)?;
    if env.pose_obstacles.is_some() {
        return Err(error(
            Stage::Clearance,
            "Pose-dependent obstacle providers are unsupported. Supply fixed part-frame obstacles in the clearance scene.",
        ));
    }
    if !std::ptr::eq(env.part, env.part_bvh.mesh()) || env.part.triangles().is_empty() {
        return Err(error(
            Stage::Contact,
            "Supply a nonempty part mesh and its matching BVH.",
        ));
    }
    if !job.allowance.is_finite() || job.allowance < 0.0 {
        return Err(error(
            Stage::Contact,
            "Supply a finite nonnegative machining allowance.",
        ));
    }
    if !job.clearance_margin.is_finite() || job.clearance_margin <= 0.0 {
        return Err(error(
            Stage::Clearance,
            "Supply a finite positive clearance margin.",
        ));
    }
    let stock_bounds = env.stock_bounds(&job.op, Stage::Clearance)?;
    if env.bound_vertices(stock_bounds).any(|p| !p.is_finite()) {
        return Err(error(
            Stage::Clearance,
            "Supply finite part and stock clearance bounds.",
        ));
    }
    validate_responses(job)?;
    if let Some(options) = options.smoothing
        && (!options.max_turn_per_mm.is_finite() || options.max_turn_per_mm < 0.0)
    {
        return Err(error(
            Stage::Smoothing,
            "Supply a finite nonnegative axis turn limit in radians per mm.",
        ));
    }
    let passes = job.pattern.generate(&PatternCtx {
        op: &job.op,
        chart: job.chart,
        region: job.region,
        cutter: env.assembly.cutter(),
        tolerance: &env.tolerance,
        stock: env.stock,
        depth: job.depth,
        cancellation: &env.cancellation,
    })?;
    if passes.is_empty() {
        return Err(empty(job));
    }
    let mut prepared = Vec::with_capacity(passes.len());
    let mut tolerance = ToleranceUse::default();
    let mut max_projection_error_rad: f64 = 0.0;
    env.progress(0.15, Stage::Chart);
    for pass in passes {
        env.cancellation.check(&job.op, Stage::Chart)?;
        prepared.push(prepare(pass, job, env, &mut tolerance)?);
    }

    let context = ResolveCtx {
        job,
        env,
        sweep: sweep_options(env),
    };
    let checker = ClearanceChecker::new(env.scene, env.assembly, context.sweep)
        .map_err(|err| PlanError::contact(&job.op, Stage::Clearance, None, err))?;
    let context = PassResolver {
        context,
        checker,
        stock_bounds,
    };
    let locator = prepared
        .iter()
        .any(|work| matches!(work.geometry, PreparedGeometry::Guide { .. }))
        .then(|| {
            Locator::new(
                env.part_bvh,
                env.assembly.cutter(),
                job.allowance,
                &env.tolerance,
            )
        })
        .transpose()
        .map_err(|err| PlanError::contact(&job.op, Stage::Contact, None, err))?;
    env.progress(0.3, Stage::AxisPolicy);
    let work: Vec<_> = prepared
        .into_par_iter()
        .map(|pass| context.orient(pass, locator.as_ref()))
        .collect();
    let work: Vec<_> = work
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect();
    env.progress(0.4, Stage::Admissibility);
    env.progress(0.5, Stage::Contact);
    let located: Vec<_> = work
        .into_par_iter()
        .map(|pass| context.locate(pass, locator.as_ref()))
        .collect();
    let located = located.into_iter().collect::<Result<Vec<_>, _>>()?;
    env.progress(0.65, Stage::Clearance);
    let checked: Vec<_> = located
        .into_par_iter()
        .map(|(work, located)| {
            let resolved = context.check(&work, located, locator.as_ref())?;
            Ok::<_, PlanError>((work, resolved))
        })
        .collect();
    let checked = checked.into_iter().collect::<Result<Vec<_>, _>>()?;
    env.progress(0.75, Stage::Smoothing);
    let checked = if let Some(options) = options.smoothing {
        checked
            .into_par_iter()
            .map(|(work, mut checked)| {
                for piece in &mut checked.passes {
                    context.smooth(
                        &work,
                        piece,
                        locator.as_ref(),
                        options,
                        &mut checked.tolerance,
                    )?;
                }
                Ok((work, checked))
            })
            .collect::<Vec<Result<_, PlanError>>>()
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?
    } else {
        checked
    };
    let mut passes = Vec::new();
    for (work, checked) in checked {
        env.cancellation.check(&job.op, Stage::Smoothing)?;
        tolerance.merge(&checked.tolerance);
        max_projection_error_rad = max_projection_error_rad
            .max(work.max_projection_rad)
            .max(checked.explicit_projection_rad);
        passes.extend(checked.passes);
    }
    if passes.is_empty() {
        return Err(empty(job));
    }
    tolerance.check(&env.tolerance).map_err(|err| {
        let stage = match err.stage {
            Some(ToleranceStage::Tessellation) => Stage::Chart,
            Some(ToleranceStage::Contact) => Stage::Contact,
            Some(ToleranceStage::Orientation) => Stage::Admissibility,
            _ => Stage::Validation,
        };
        PlanError::new(
            &job.op,
            stage,
            None,
            PlanErrorKind::ToleranceNotAchievable,
            err.to_string(),
        )
    })?;
    Ok(ResolvedOperation {
        passes,
        tolerance,
        max_projection_error_rad,
    })
}

enum PreparedGeometry {
    Guide {
        path: Polyline3,
        chart_coordinates: Option<Vec<Point2>>,
    },
    Explicit(Vec<PoseSample>),
}

struct PreparedPass {
    info: PassInfo,
    geometry: PreparedGeometry,
}

fn prepare(
    pass: Pass,
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    use_: &mut ToleranceUse,
) -> Result<PreparedPass, PlanError> {
    let info = pass.info();
    let error =
        |location, kind, message| PlanError::new(&job.op, Stage::Chart, location, kind, message);
    if !info.depth.is_finite() {
        return Err(error(
            None,
            PlanErrorKind::InvalidInput,
            "Supply a finite pass depth.".into(),
        ));
    }
    if !info.kind.is_cutting() {
        return Err(PlanError::new(
            &job.op,
            Stage::Pattern,
            None,
            PlanErrorKind::InvalidInput,
            "A pattern pass must use a cutting move kind. Supply traverses through the linker.",
        ));
    }
    let geometry = match pass {
        Pass::Chart { path, .. } => {
            let limit = env.tolerance.share(ToleranceStage::Tessellation);
            let lifted = job
                .chart
                .lift_polyline(&path, info.depth, limit)
                .map_err(|err| {
                    error(None, PlanErrorKind::ToleranceNotAchievable, err.to_string())
                })?;
            let mut chart_coordinates = Vec::new();
            let mut points = Vec::new();
            for (q, point) in lifted.vertices {
                env.cancellation.check(&job.op, Stage::Chart)?;
                if !q.is_finite() {
                    return Err(error(
                        Some(point.point),
                        PlanErrorKind::InvalidInput,
                        "Chart coordinates must be finite.".into(),
                    ));
                }
                if points.last() != Some(&point.point) {
                    points.push(point.point);
                    chart_coordinates.push(q);
                }
            }
            let path = Polyline3::new(points)
                .map_err(|err| error(None, PlanErrorKind::InvalidInput, err.to_string()))?;
            record(
                job,
                use_,
                ToleranceStage::Tessellation,
                Stage::Chart,
                Some(path.points()[0]),
                lifted.chord_bound_mm,
            )?;
            PreparedGeometry::Guide {
                path,
                chart_coordinates: Some(chart_coordinates),
            }
        }
        Pass::Guide { path, .. } => PreparedGeometry::Guide {
            path,
            chart_coordinates: None,
        },
        Pass::Poses { mut samples, .. } => {
            for sample in &mut samples {
                if !sample.tip.is_finite() {
                    return Err(error(
                        None,
                        PlanErrorKind::InvalidInput,
                        "Explicit poses require finite tool tips.".into(),
                    ));
                }
                if !sample.kind.is_cutting() {
                    return Err(PlanError::new(
                        &job.op,
                        Stage::Pattern,
                        Some(sample.tip),
                        PlanErrorKind::InvalidInput,
                        "Explicit poses must describe cutting moves. Supply traverses through the linker.",
                    ));
                }
                sample.tag.pass = Some(info.id);
            }
            PreparedGeometry::Explicit(samples)
        }
    };
    Ok(PreparedPass { info, geometry })
}

struct WorkPass {
    info: PassInfo,
    geometry: WorkGeometry,
    orientation_mm: f64,
    max_projection_rad: f64,
    split_before: Option<SplitReason>,
    split_after: Option<SplitReason>,
}

enum WorkGeometry {
    Guide {
        path: Polyline3,
        axes: Vec<Unit3>,
        original_start: f64,
        field: PolicyField,
    },
    Explicit(Vec<PoseSample>),
}

struct Located {
    samples: Vec<PoseSample>,
    guide_parameters: Option<Vec<f64>>,
    splits: Vec<Option<SplitReason>>,
    tolerance: ToleranceUse,
    explicit: bool,
}

struct Checked {
    passes: Vec<ResolvedPass>,
    tolerance: ToleranceUse,
    explicit_projection_rad: f64,
}

pub(super) struct ResolveCtx<'a, 'job, 'env> {
    pub job: &'a OpInput<'job>,
    pub env: &'a PlanEnv<'env>,
    sweep: SweepOptions,
}

pub(super) struct PassResolver<'a, 'job, 'env> {
    pub context: ResolveCtx<'a, 'job, 'env>,
    checker: ClearanceChecker<'a>,
    stock_bounds: Option<Aabb3>,
}

impl PassResolver<'_, '_, '_> {
    fn orient(
        &self,
        prepared: PreparedPass,
        locator: Option<&Locator<'_>>,
    ) -> Result<Vec<WorkPass>, PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        let info = prepared.info;
        match prepared.geometry {
            PreparedGeometry::Guide {
                path,
                chart_coordinates,
            } => {
                let oriented = orient_guide(path, chart_coordinates, info, job, env, locator)?;
                let count = oriented.pieces.len();
                let orientation_mm =
                    oriented.exact_projection_mm + oriented.policy_interpolation_mm;
                let max_projection_rad = oriented.max_projection_rad;
                Ok(oriented
                    .pieces
                    .into_iter()
                    .enumerate()
                    .map(|(i, piece)| WorkPass {
                        info,
                        geometry: WorkGeometry::Guide {
                            path: piece.path,
                            axes: piece.axes,
                            original_start: piece.original_start,
                            field: piece.field,
                        },
                        orientation_mm,
                        max_projection_rad,
                        split_before: (i > 0).then_some(SplitReason::AxisCorner),
                        split_after: (i + 1 < count).then_some(SplitReason::AxisCorner),
                    })
                    .collect())
            }
            PreparedGeometry::Explicit(samples) => Ok(vec![WorkPass {
                info,
                geometry: WorkGeometry::Explicit(samples),
                orientation_mm: 0.0,
                max_projection_rad: 0.0,
                split_before: None,
                split_after: None,
            }]),
        }
    }

    fn locate(
        &self,
        mut work: WorkPass,
        locator: Option<&Locator<'_>>,
    ) -> Result<(WorkPass, Located), PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        env.cancellation.check(&job.op, Stage::Contact)?;
        let located = match &mut work.geometry {
            WorkGeometry::Explicit(samples) => {
                let samples = std::mem::take(samples);
                Located {
                    splits: vec![None; samples.len().saturating_sub(1)],
                    samples,
                    guide_parameters: None,
                    tolerance: ToleranceUse::default(),
                    explicit: true,
                }
            }
            WorkGeometry::Guide {
                path,
                axes,
                original_start,
                ..
            } => {
                let first = path.points()[0];
                let error = |err| PlanError::contact(&job.op, Stage::Contact, Some(first), err);
                let Some(locator) = locator else {
                    return Err(PlanError::new(
                        &job.op,
                        Stage::Contact,
                        Some(first),
                        PlanErrorKind::InvalidInput,
                        "A cutting guide requires a cutter locator.",
                    ));
                };
                let Some(&first_axis) = axes.first().filter(|_| axes.len() == path.points().len())
                else {
                    return Err(PlanError::new(
                        &job.op,
                        Stage::AxisPolicy,
                        Some(first),
                        PlanErrorKind::InvalidInput,
                        "Supply one tool axis per guide vertex.",
                    ));
                };
                let fixed = axes.iter().all(|axis| *axis == first_axis);
                let above = if fixed {
                    let axis = first_axis.get();
                    let top = env
                        .bound_vertices(self.stock_bounds)
                        .map(|p| (p - first).dot(axis))
                        .fold(0.0, f64::max);
                    let bottom = path
                        .points()
                        .iter()
                        .map(|p| (*p - first).dot(axis))
                        .fold(0.0, f64::min);
                    top - bottom
                } else {
                    // A support bound for all interpolated directions and all
                    // guide points. Distance from the first point is convex.
                    let radius = env
                        .bound_vertices(self.stock_bounds)
                        .map(|p| p.distance(first))
                        .fold(0.0, f64::max);
                    let guide_radius = path
                        .points()
                        .iter()
                        .map(|p| p.distance(first))
                        .fold(0.0, f64::max);
                    radius + guide_radius
                };
                let guide = Guide {
                    path,
                    axes: if fixed {
                        GuideAxes::Fixed(first_axis)
                    } else {
                        GuideAxes::PerVertex(axes)
                    },
                    projection: GuideProjection::ToolAxis,
                    t_min: 0.0,
                    t_max: above + job.clearance_margin + job.allowance,
                };
                let options = AdaptiveOptions {
                    minimum_step: env.tolerance.share(ToleranceStage::Contact).min(0.001),
                    ..AdaptiveOptions::default()
                };
                let orientation_share = env.tolerance.share(ToleranceStage::Orientation);
                let already_used = work.orientation_mm;
                let mut budget = env.tolerance;
                if already_used > orientation_share || (!fixed && already_used >= orientation_share)
                {
                    return Err(orientation_budget_error(job, first));
                }
                if !fixed && already_used > 0.0 {
                    let mut shares = ToleranceStage::ALL.map(|stage| budget.share(stage));
                    shares[ToleranceStage::Orientation as usize] = orientation_share - already_used;
                    budget = ToleranceBudget::new(budget.total(), shares)
                        .map_err(|_| orientation_budget_error(job, first))?;
                }
                let path = locator
                    .sample_guide(&guide, &options, &budget)
                    .map_err(error)?;
                let mut tolerance = ToleranceUse::default();
                record(
                    job,
                    &mut tolerance,
                    ToleranceStage::Contact,
                    Stage::Contact,
                    Some(first),
                    path.stats.max_chord_deviation,
                )?;
                record(
                    job,
                    &mut tolerance,
                    ToleranceStage::Orientation,
                    Stage::Contact,
                    Some(first),
                    already_used + path.stats.max_orientation_deviation,
                )?;
                let kind = work.info.kind;
                let guide_parameters = Some(
                    path.samples
                        .iter()
                        .map(|sample| *original_start + sample.s)
                        .collect(),
                );
                let samples = path
                    .samples
                    .into_iter()
                    .map(|sample| PoseSample {
                        tip: sample.contact.tip,
                        axis: sample.axis,
                        kind,
                        feed: job.feeds.for_kind(kind),
                        tag: MoveTag {
                            pass: Some(work.info.id),
                            source: sample
                                .contact
                                .triangle
                                .and_then(|tri| env.part.face_of().get(tri as usize))
                                .map_or_else(Vec::new, |id| vec![id.0]),
                            ..MoveTag::default()
                        },
                        contact: witness(&sample.contact),
                    })
                    .collect();
                let splits = path
                    .intervals
                    .iter()
                    .enumerate()
                    .map(|(i, status)| match status {
                        AdaptiveInterval::Certified { .. } => None,
                        AdaptiveInterval::Transition => Some(SplitReason::ContactTransition {
                            height_jump: path.jump_intervals.binary_search(&i).is_ok(),
                        }),
                        AdaptiveInterval::Unresolved => Some(SplitReason::ContactUnresolved),
                    })
                    .collect();
                Located {
                    samples,
                    splits,
                    guide_parameters,
                    tolerance,
                    explicit: false,
                }
            }
        };
        Ok((work, located))
    }

    fn check(
        &self,
        work: &WorkPass,
        mut located: Located,
        locator: Option<&Locator<'_>>,
    ) -> Result<Checked, PlanError> {
        let ResolveCtx { job, env, sweep } = self.context;
        let (mut explicit_projection_rad, explicit_mm) =
            check_located_axes(job, env, &located.samples, located.explicit)?;
        if located.explicit {
            record(
                job,
                &mut located.tolerance,
                ToleranceStage::Orientation,
                Stage::Admissibility,
                located.samples.first().map(|sample| sample.tip),
                explicit_mm,
            )?;
        }
        let mut pieces = Pieces {
            info: work.info,
            passes: Vec::new(),
            samples: Vec::new(),
            guide_parameters: located.guide_parameters.as_ref().map(|_| Vec::new()),
            decisions: Vec::new(),
            off_contact: Vec::new(),
            last_recovered: false,
            last_contact_guide: None,
            before: work.split_before,
        };
        let orientation_certified =
            (located.tolerance.used(ToleranceStage::Orientation) - work.orientation_mm).max(0.0);
        for (i, mut sample) in located.samples.into_iter().enumerate() {
            env.cancellation.check(&job.op, Stage::Clearance)?;
            if let Some(reason) = i.checked_sub(1).and_then(|i| located.splits[i]) {
                pieces.split(reason);
            }
            let guide_s = located.guide_parameters.as_ref().map(|s| s[i]);
            let previous_axis = pieces.samples.last().map(|previous| previous.axis);
            let point = policy_point(work, job, guide_s, &sample, previous_axis)?;
            let mut axis_request = None;
            let mut decision = None;
            if let Some(point) = point {
                let selected = iterate(job, env, locator, point, Some(sample.axis))?;
                let request = selected.request;
                let mut actual = selected.decision;
                let residual = displacement(
                    env.assembly.reach(),
                    sample.axis.angle_to(&actual.final_axis),
                );
                let exact_mm = if request.freedom == AxisFreedom::Exact {
                    displacement(
                        env.assembly.reach(),
                        sample.axis.angle_to(&actual.requested),
                    )
                } else {
                    0.0
                };
                let share = env.tolerance.share(ToleranceStage::Orientation);
                if exact_mm > share {
                    return Err(PlanError::new(
                        &job.op,
                        Stage::Admissibility,
                        Some(sample.tip),
                        PlanErrorKind::UnreachableOrientation {
                            error_rad: sample.axis.angle_to(&actual.requested),
                        },
                        "The located chord exceeds the allowance for an exact policy axis.",
                    ));
                }
                if job.policy.needs_contact() {
                    let certified = orientation_certified;
                    if certified + (residual + selected.exact_mm).max(work.orientation_mm) > share {
                        return Err(orientation_budget_error(job, sample.tip));
                    }
                    record(
                        job,
                        &mut located.tolerance,
                        ToleranceStage::Orientation,
                        Stage::Admissibility,
                        Some(sample.tip),
                        certified + residual + selected.exact_mm,
                    )?;
                }
                explicit_projection_rad = explicit_projection_rad.max(selected.machine_error_rad);
                actual.final_axis = sample.axis;
                actual.error_rad = actual.requested.angle_to(&sample.axis);
                axis_request = Some(request);
                decision = Some(actual);
            }
            let report = self.pose_report(&sample, Stage::Clearance)?;
            let mut lift = None;
            let mut recovered = false;
            let mut incoming_contact = None;
            if !self.pose_clear(&report) {
                if let Some(outcome) = self.recover(Recovery {
                    locator,
                    sample: &sample,
                    point,
                    request: axis_request,
                    decision,
                    previous: pieces.samples.last().map(|sample| Previous {
                        sample,
                        contact_guide: pieces.last_contact_guide,
                    }),
                    report: &report,
                })? {
                    sample = outcome.sample;
                    decision = outcome.decision;
                    lift = outcome.lift;
                    incoming_contact = outcome.incoming_contact;
                    if outcome.split_before {
                        pieces.split(SplitReason::SweepCollision);
                    }
                    explicit_projection_rad =
                        explicit_projection_rad.max(outcome.machine_error_rad);
                    recovered = true;
                } else {
                    pieces.split(SplitReason::PoseCollision);
                    continue;
                }
            }
            if let Some(previous) = pieces.samples.last() {
                if previous.tip == sample.tip && previous.axis == sample.axis {
                    continue;
                }
                let motion =
                    linear_move(job, env, Stage::Clearance, pose(previous), pose(&sample))?;
                let checked =
                    swept_clearance(env.scene, env.assembly, &motion, sweep).map_err(|err| {
                        PlanError::contact(&job.op, Stage::Clearance, Some(sample.tip), err)
                    })?;
                let blocked = bad_parameter(checked.status);
                let modified = recovered || pieces.last_recovered;
                let blocked = if modified
                    && blocked.is_none()
                    && !chord_admissible(env, previous.axis, sample.axis)
                {
                    Some(0.5)
                } else {
                    blocked
                };
                let blocked = if (located.explicit || modified) && blocked.is_none() {
                    let report = swept_gouge(
                        env.scene,
                        env.assembly,
                        &motion,
                        SweepOptions {
                            tolerance: env.tolerance.total(),
                            ..sweep
                        },
                    )
                    .map_err(|err| {
                        PlanError::contact(&job.op, Stage::Clearance, Some(sample.tip), err)
                    })?;
                    bad_parameter(report.status)
                } else {
                    blocked
                };
                if let Some(s) = blocked {
                    collision(
                        job,
                        motion.pose(s).tip,
                        "A cutting chord could not be certified clear.",
                    )?;
                    pieces.split(SplitReason::SweepCollision);
                } else if let Some(bound) = incoming_contact {
                    located.tolerance.merge(&bound);
                } else if pieces.last_recovered
                    && !recovered
                    && let (Some(locator), Some(guide), Some(point)) =
                        (locator, pieces.last_contact_guide, point)
                {
                    let bound = self.recheck_contact_chord(
                        locator,
                        [guide, point.guide],
                        [previous, &sample],
                        Stage::Clearance,
                    )?;
                    if let Some(bound) = bound {
                        located.tolerance.merge(&bound);
                    } else {
                        collision(
                            job,
                            motion.pose(0.5).tip,
                            "The outgoing tilted cutting chord exceeds or could not certify the contact allowance.",
                        )?;
                        pieces.split(SplitReason::SweepCollision);
                    }
                }
            }
            pieces.samples.push(sample);
            if let Some(decision) = decision {
                pieces.decisions.push(decision);
            }
            pieces.off_contact.push(lift);
            pieces.last_recovered = recovered;
            pieces.last_contact_guide = point.filter(|_| lift.is_none()).map(|point| point.guide);
            if let (Some(piece), Some(original)) =
                (&mut pieces.guide_parameters, &located.guide_parameters)
            {
                piece.push(original[i]);
            }
        }
        pieces.finish(work.split_after);
        Ok(Checked {
            passes: pieces.passes,
            tolerance: located.tolerance,
            explicit_projection_rad,
        })
    }
    pub(super) fn pose_report(
        &self,
        sample: &PoseSample,
        stage: Stage,
    ) -> Result<PoseReport, PlanError> {
        self.checker
            .pose_report(sample.tip, sample.axis)
            .map_err(|error| {
                PlanError::contact(&self.context.job.op, stage, Some(sample.tip), error)
            })
    }

    pub(super) fn pose_clear(&self, report: &PoseReport) -> bool {
        report.clearance.ok && report.gouge.lower_bound >= -self.context.env.tolerance.total()
    }

    pub(super) fn try_relocate(
        &self,
        sample: &PoseSample,
        guide: Point3,
        axis: Unit3,
        locator: &Locator<'_>,
    ) -> Result<Option<PoseSample>, PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        let contact = match cast(job, env, locator, guide, axis) {
            Ok(contact) => contact,
            Err(error) => match &error.kind {
                PlanErrorKind::Contact(inner)
                    if matches!(
                        inner.as_ref(),
                        chipwise_contact::ContactError::Precision { .. }
                            | chipwise_contact::ContactError::StartInCollision { .. }
                    ) =>
                {
                    return Ok(None);
                }
                _ => return Err(error),
            },
        };
        let mut updated = sample.clone();
        updated.tip = contact.tip;
        updated.axis = axis;
        updated.contact = witness(&contact);
        updated.tag.source = contact
            .triangle
            .and_then(|tri| env.part.face_of().get(tri as usize))
            .map_or_else(Vec::new, |id| vec![id.0]);
        Ok(Some(updated))
    }

    pub(super) fn changed_chord_gouge_bound(
        &self,
        from: &PoseSample,
        to: &PoseSample,
        stage: Stage,
        gouge_tol: f64,
    ) -> Result<Option<f64>, PlanError> {
        let ResolveCtx { job, env, sweep } = self.context;
        // Projection is not closed under slerp for general travel bounds.
        // Apply the same interior orientation probes used on explicit poses.
        if !chord_admissible(env, from.axis, to.axis) {
            return Ok(None);
        }
        let motion = linear_move(job, env, stage, pose(from), pose(to))?;
        let error = |err| PlanError::contact(&job.op, stage, Some(to.tip), err);
        let collision = swept_clearance(env.scene, env.assembly, &motion, sweep).map_err(error)?;
        if !matches!(collision.status, SweepStatus::Clear) {
            return Ok(None);
        }
        let gouge = swept_gouge(
            env.scene,
            env.assembly,
            &motion,
            SweepOptions {
                tolerance: gouge_tol,
                ..sweep
            },
        )
        .map_err(error)?;
        // The sweep reports its lower bound after adding the permitted
        // penetration. Undo that offset to charge the certified depth.
        Ok(matches!(gouge.status, SweepStatus::Clear)
            .then(|| (gouge_tol - gouge.lower_bound).max(0.0)))
    }

    pub(super) fn recheck_contact_chord(
        &self,
        locator: &Locator<'_>,
        guide_points: [Point3; 2],
        samples: [&PoseSample; 2],
        stage: Stage,
    ) -> Result<Option<ToleranceUse>, PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        let [from, to] = samples;
        let [a, b] = guide_points;
        if a == b {
            return Ok(None);
        }
        let guide = Polyline3::new(vec![a, b]).map_err(|error| {
            PlanError::new(
                &job.op,
                stage,
                Some(a),
                PlanErrorKind::ToleranceNotAchievable,
                error.to_string(),
            )
        })?;
        let axes = [from.axis, to.axis];
        let bounds = env.part.bounds();
        let top = bounds.center().distance(a).max(bounds.center().distance(b))
            + bounds.extent().length() / 2.0;
        let contact = env.tolerance.share(ToleranceStage::Contact);
        let guide_query = Guide {
            path: &guide,
            axes: GuideAxes::PerVertex(&axes),
            projection: GuideProjection::ToolAxis,
            t_min: 0.0,
            t_max: top + job.clearance_margin + job.allowance,
        };
        for fraction in [1.0, 0.5, 0.25, 0.125] {
            let mut shares = ToleranceStage::ALL.map(|stage| env.tolerance.share(stage));
            shares[ToleranceStage::Contact as usize] *= fraction;
            let budget = if fraction == 1.0 {
                env.tolerance
            } else {
                ToleranceBudget::new(env.tolerance.total(), shares).map_err(|error| {
                    PlanError::new(
                        &job.op,
                        stage,
                        Some(a),
                        PlanErrorKind::ToleranceNotAchievable,
                        error.to_string(),
                    )
                })?
            };
            let options = AdaptiveOptions {
                minimum_step: (contact * fraction).min(0.001),
                ..AdaptiveOptions::default()
            };
            let adapted = match locator.sample_guide(&guide_query, &options, &budget) {
                Ok(path) => path,
                Err(
                    chipwise_contact::ContactError::Precision { .. }
                    | chipwise_contact::ContactError::StartInCollision { .. },
                ) => return Ok(None),
                Err(error) => return Err(PlanError::contact(&job.op, stage, Some(a), error)),
            };
            // Combine each subchord's own certificate with its own endpoint
            // residual. Further subdivision may reduce proof slack without
            // changing the chord being certified.
            let residual = |sample: &chipwise_contact::locate::LocatedSample| {
                sample
                    .contact
                    .tip
                    .distance(from.tip.lerp(to.tip, sample.s / guide.length()))
            };
            let mut deviation: f64 = 0.0;
            for (pair, status) in adapted.samples.windows(2).zip(&adapted.intervals) {
                let AdaptiveInterval::Certified { bound_mm } = *status else {
                    return Ok(None);
                };
                let observed = residual(&pair[0]).max(residual(&pair[1]));
                if observed > contact {
                    return Ok(None);
                }
                deviation = deviation.max(observed + bound_mm);
            }
            let orientation = adapted.stats.max_orientation_deviation;
            if deviation <= contact
                && orientation <= env.tolerance.share(ToleranceStage::Orientation)
            {
                let mut used = ToleranceUse::default();
                record(
                    job,
                    &mut used,
                    ToleranceStage::Contact,
                    stage,
                    Some(a),
                    deviation,
                )?;
                record(
                    job,
                    &mut used,
                    ToleranceStage::Orientation,
                    stage,
                    Some(a),
                    orientation,
                )?;
                return Ok(Some(used));
            }
        }
        Ok(None)
    }

    fn smooth(
        &self,
        work: &WorkPass,
        piece: &mut ResolvedPass,
        locator: Option<&Locator<'_>>,
        options: SmoothingOptions,
        tolerance: &mut ToleranceUse,
    ) -> Result<(), PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        let Some((parameters, locator)) = piece.guide_parameters.as_ref().zip(locator) else {
            return options.validate(&piece.samples, job, env);
        };
        let points = parameters
            .iter()
            .zip(&piece.samples)
            .enumerate()
            .map(|(i, (&s, sample))| {
                let previous_axis = i.checked_sub(1).map(|before| piece.samples[before].axis);
                policy_point(work, job, Some(s), sample, previous_axis)
            })
            .collect::<Result<Option<Vec<_>>, _>>()?;
        let Some(points) = points else {
            return options.validate(&piece.samples, job, env);
        };
        let pinned = points
            .iter()
            .enumerate()
            .map(|(i, point)| {
                let exact = request(job, env, point)?.freedom == AxisFreedom::Exact;
                Ok(exact || piece.off_contact.get(i).is_some_and(Option::is_some))
            })
            .collect::<Result<Vec<_>, PlanError>>()?;
        if pinned.iter().all(|&pin| pin) {
            return options.validate(&piece.samples, job, env);
        }
        let baseline = piece.samples.clone();
        let contact_share = env.tolerance.share(ToleranceStage::Contact);
        let clearance_numeric = contact_share / 3.0;
        let pose_gouge_numeric = locator.numerical_tolerance().max(POSE_GOUGE_RESOLUTION_MM);
        let comparison = ClearanceChecker::new(
            env.scene,
            env.assembly,
            SweepOptions {
                tolerance: clearance_numeric,
                ..self.context.sweep
            },
        )
        .map_err(|error| PlanError::contact(&job.op, Stage::Smoothing, None, error))?;
        let compare_pose = |sample: &PoseSample| {
            comparison
                .pose_report(sample.tip, sample.axis)
                .map_err(|error| {
                    PlanError::contact(&job.op, Stage::Smoothing, Some(sample.tip), error)
                })
        };
        let pose_depth = |sample: &PoseSample| {
            gouge(env.scene, env.assembly, pose(sample), pose_gouge_numeric)
                .map(|report| report.depth)
                .map_err(|error| {
                    PlanError::contact(&job.op, Stage::Smoothing, Some(sample.tip), error)
                })
        };
        let mut baseline_margins = vec![None; baseline.len()];
        let mut baseline_depths = vec![None; baseline.len()];
        let used = options.adjust(
            &mut piece.samples,
            &pinned,
            job,
            env,
            |i, axis| {
                let Some(sample) =
                    self.try_relocate(&baseline[i], points[i].guide, axis, locator)?
                else {
                    return Ok(None);
                };
                if sample.contact.is_some() != baseline[i].contact.is_some() {
                    return Ok(None);
                }
                Ok(Some(sample))
            },
            (
                |i, sample| {
                    let report = compare_pose(sample)?;
                    if !self.pose_clear(&report) {
                        return Ok(false);
                    }
                    let margin = report.clearance.min_margin;
                    if margin < job.clearance_margin - clearance_numeric {
                        let before = match baseline_margins[i] {
                            Some(before) => before,
                            None => {
                                let before = compare_pose(&baseline[i])?.clearance.min_margin;
                                baseline_margins[i] = Some(before);
                                before
                            }
                        };
                        if margin < before.min(job.clearance_margin) - clearance_numeric {
                            return Ok(false);
                        }
                    }
                    // Gouge depth is nonnegative. When the candidate's
                    // certified or tightly witnessed depth fits the numeric
                    // allowance, every possible baseline passes the comparison.
                    if report.gouge.lower_bound >= -pose_gouge_numeric {
                        return Ok(true);
                    }
                    let depth = pose_depth(sample)?;
                    if depth <= pose_gouge_numeric {
                        return Ok(true);
                    }
                    let before = match baseline_depths[i] {
                        Some(before) => before,
                        None => {
                            let before = pose_depth(&baseline[i])?;
                            baseline_depths[i] = Some(before);
                            before
                        }
                    };
                    Ok(depth <= before + pose_gouge_numeric)
                },
                |i, from, to| {
                    // Contact has a hard stage cap. Using the share also
                    // prevents any increase beyond that share on a changed chord.
                    let Some(gouge_bound) =
                        self.changed_chord_gouge_bound(from, to, Stage::Smoothing, contact_share)?
                    else {
                        return Ok(None);
                    };
                    // Lift intentionally leaves stock. Its checked chord has
                    // no intended contact locus to approximate.
                    let mut bound = ToleranceUse::default();
                    let lifted = piece
                        .off_contact
                        .get(i..=i + 1)
                        .is_some_and(|pair| pair.iter().any(Option::is_some));
                    if !lifted {
                        let Some(contact_bound) = self.recheck_contact_chord(
                            locator,
                            [points[i].guide, points[i + 1].guide],
                            [from, to],
                            Stage::Smoothing,
                        )?
                        else {
                            return Ok(None);
                        };
                        bound.merge(&contact_bound);
                    }
                    record(
                        job,
                        &mut bound,
                        ToleranceStage::Contact,
                        Stage::Smoothing,
                        Some(from.tip),
                        gouge_bound,
                    )?;
                    Ok(Some(bound))
                },
            ),
        )?;
        tolerance.merge(&used);
        for ((decision, sample), before) in piece
            .axis_decisions
            .iter_mut()
            .zip(&piece.samples)
            .zip(&baseline)
        {
            if sample.axis != before.axis {
                decision.final_axis = sample.axis;
                decision.error_rad = decision.requested.angle_to(&sample.axis);
            }
        }
        Ok(())
    }
}

fn policy_point(
    work: &WorkPass,
    job: &OpInput<'_>,
    s: Option<f64>,
    sample: &PoseSample,
    previous_axis: Option<Unit3>,
) -> Result<Option<PassPoint>, PlanError> {
    let (
        WorkGeometry::Guide {
            field,
            original_start,
            ..
        },
        Some(s),
    ) = (&work.geometry, s)
    else {
        return Ok(None);
    };
    let mut point = field.at(job, s - original_start)?;
    // Keep the reported arc length bit-for-bit, including at split boundaries.
    point.guide_parameter = s;
    point.previous_axis = previous_axis;
    point.tip = Some(sample.tip);
    point.contact_normal = sample.contact.as_ref().map(|contact| contact.normal);
    Ok(Some(point))
}

fn chord_admissible(env: &PlanEnv<'_>, from: Unit3, to: Unit3) -> bool {
    [0.25, 0.5, 0.75].into_iter().all(|t| {
        slerp(from, to, t).is_some_and(|axis| {
            let error = env.admissible.project(axis).error_rad;
            (0.0..=std::f64::consts::PI).contains(&error)
                && displacement(env.assembly.reach(), error)
                    <= env.tolerance.share(ToleranceStage::Orientation)
        })
    })
}

fn witness(contact: &LocateContact) -> Option<Contact> {
    contact.cc_normal.map(|normal| Contact {
        point: contact.cc_point,
        normal,
    })
}

struct Pieces {
    info: PassInfo,
    passes: Vec<ResolvedPass>,
    samples: Vec<PoseSample>,
    guide_parameters: Option<Vec<f64>>,
    decisions: Vec<AxisDecision>,
    off_contact: Vec<Option<f64>>,
    last_recovered: bool,
    last_contact_guide: Option<Point3>,
    before: Option<SplitReason>,
}

impl Pieces {
    fn split(&mut self, reason: SplitReason) {
        self.finish(Some(reason));
        self.before = Some(reason);
    }

    fn finish(&mut self, after: Option<SplitReason>) {
        let samples = std::mem::take(&mut self.samples);
        let guide_parameters = self.guide_parameters.as_mut().map(std::mem::take);
        let axis_decisions = std::mem::take(&mut self.decisions);
        let mut off_contact = std::mem::take(&mut self.off_contact);
        self.last_recovered = false;
        self.last_contact_guide = None;
        if off_contact.iter().all(Option::is_none) {
            off_contact.clear();
        }
        if samples.len() >= 2 {
            self.passes.push(ResolvedPass {
                info: self.info,
                samples,
                guide_parameters,
                axis_decisions,
                off_contact,
                split_before: self.before,
                split_after: after,
            });
        }
    }
}

fn orientation_budget_error(job: &OpInput<'_>, location: Point3) -> PlanError {
    PlanError::new(
        &job.op,
        Stage::AxisPolicy,
        Some(location),
        PlanErrorKind::ToleranceNotAchievable,
        "The policy and machine projection leave insufficient orientation tolerance for contact sampling.",
    )
}

fn record(
    job: &OpInput<'_>,
    use_: &mut ToleranceUse,
    tolerance_stage: ToleranceStage,
    stage: Stage,
    location: Option<Point3>,
    deviation: f64,
) -> Result<(), PlanError> {
    use_.record(tolerance_stage, deviation).map_err(|err| {
        PlanError::new(
            &job.op,
            stage,
            location,
            PlanErrorKind::ToleranceNotAchievable,
            err.to_string(),
        )
    })
}

fn empty(job: &OpInput<'_>) -> PlanError {
    PlanError::new(
        &job.op,
        Stage::Pattern,
        None,
        PlanErrorKind::RegionEmpty,
        "No continuous cutting motion remains in the selected region.",
    )
}

pub(super) fn pose(sample: &PoseSample) -> ToolPose {
    ToolPose {
        tip: sample.tip,
        axis: sample.axis,
    }
}

pub(super) fn sweep_options(env: &PlanEnv<'_>) -> SweepOptions {
    SweepOptions {
        tolerance: env.tolerance.share(ToleranceStage::Contact),
        ..SweepOptions::default()
    }
}

pub(super) fn linear_move(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    stage: Stage,
    start: ToolPose,
    end: ToolPose,
) -> Result<LinearMove, PlanError> {
    // Contact's sweep can choose an arbitrary great circle at antipodes.
    // Canonical simultaneous interpolation needs an explicit intermediate axis.
    if start.axis.angle_to(&end.axis) >= std::f64::consts::PI - 1.0e-12 {
        return Err(PlanError::new(
            &job.op,
            stage,
            Some(start.tip),
            PlanErrorKind::ToleranceNotAchievable,
            "Supply an intermediate direction to define the turn between opposite tool axes.",
        ));
    }
    LinearMove::new(start, end, env.assembly)
        .map_err(|err| PlanError::contact(&job.op, stage, Some(start.tip), err))
}

pub(super) fn bad_parameter<R>(status: SweepStatus<R>) -> Option<f64> {
    match status {
        SweepStatus::Clear => None,
        SweepStatus::Violation { s, .. } => Some(s),
        SweepStatus::Unknown { s_range: [lo, hi] } => Some(lo.midpoint(hi)),
    }
}
