//! Convert generated passes to pieces with checked cutting chords.

use chipwise_contact::{
    AdaptiveInterval, AdaptiveOptions, ClearanceChecker, Guide, GuideAxes, GuideProjection,
    LinearMove, Locator, PoseCurve, SweepOptions, SweepStatus, ToolPose, swept_clearance,
    swept_gouge,
};
use chipwise_geom::{
    Aabb3, Point2, Point3, Polyline3, Unit3,
    tolerance::{ToleranceBudget, ToleranceStage, ToleranceUse},
};
use chipwise_toolpath::{Contact, MoveTag, PoseSample};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::pattern::{Pass, PassInfo, PatternCtx};

use super::{
    CollisionResponse, OpInput, PlanEnv, PlanError, PlanErrorKind, Stage,
    orientation::{check_located_axes, orient_guide},
    smoothing::SmoothingStage,
};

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
    /// A chord could not be certified clear.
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
    let error =
        |stage, message| PlanError::new(&job.op, stage, None, PlanErrorKind::InvalidInput, message);
    env.progress(0.0, Stage::Pattern);
    env.cancellation.check(&job.op, Stage::Pattern)?;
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
    env.progress(0.3, Stage::AxisPolicy);
    let work: Vec<_> = prepared
        .into_par_iter()
        .map(|pass| context.orient(pass))
        .collect();
    let work: Vec<_> = work
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect();
    env.progress(0.4, Stage::Admissibility);
    let locator = work
        .iter()
        .any(|work| matches!(work.geometry, WorkGeometry::Guide { .. }))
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
            let resolved = context.check(&work, located)?;
            Ok::<_, PlanError>((work, resolved))
        })
        .collect();
    let checked = checked.into_iter().collect::<Result<Vec<_>, _>>()?;
    env.progress(0.75, Stage::Smoothing);
    let mut passes = Vec::new();
    for (mut work, mut checked) in checked {
        env.cancellation.check(&job.op, Stage::Smoothing)?;
        if let WorkGeometry::Guide { path, axes, .. } = &mut work.geometry
            && SmoothingStage.adjust(path, axes, &checked.passes, job, env)?
        {
            let (updated, located) = context.locate(work, locator.as_ref())?;
            work = updated;
            checked = context.check(&work, located)?;
        }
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

struct ResolveCtx<'a, 'job, 'env> {
    job: &'a OpInput<'job>,
    env: &'a PlanEnv<'env>,
    sweep: SweepOptions,
}

struct PassResolver<'a, 'job, 'env> {
    context: ResolveCtx<'a, 'job, 'env>,
    checker: ClearanceChecker<'a>,
    stock_bounds: Option<Aabb3>,
}

impl PassResolver<'_, '_, '_> {
    fn orient(&self, prepared: PreparedPass) -> Result<Vec<WorkPass>, PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        let info = prepared.info;
        match prepared.geometry {
            PreparedGeometry::Guide {
                path,
                chart_coordinates,
            } => {
                let oriented = orient_guide(path, chart_coordinates, info.depth, job, env)?;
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
                        contact: sample.contact.cc_normal.map(|normal| Contact {
                            point: sample.contact.cc_point,
                            normal,
                        }),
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

    fn check(&self, work: &WorkPass, mut located: Located) -> Result<Checked, PlanError> {
        let ResolveCtx { job, env, sweep } = self.context;
        let (explicit_projection_rad, explicit_mm) =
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
            before: work.split_before,
        };
        for (i, sample) in located.samples.into_iter().enumerate() {
            env.cancellation.check(&job.op, Stage::Clearance)?;
            if let Some(reason) = i.checked_sub(1).and_then(|i| located.splits[i]) {
                pieces.split(reason);
            }
            let report = self
                .checker
                .pose_report(sample.tip, sample.axis)
                .map_err(|err| {
                    PlanError::contact(&job.op, Stage::Clearance, Some(sample.tip), err)
                })?;
            if !report.clearance.ok || report.gouge.lower_bound < -env.tolerance.total() {
                let message = if report.clearance.ok {
                    "The cutting edge cannot be certified clear of the part and its allowance."
                        .into()
                } else {
                    report.clearance.worst.as_ref().map_or_else(
                        || "Tool assembly clearance could not be certified at this pose.".into(),
                        |hit| format!("The tool assembly cannot clear {}.", hit.obstacle_name),
                    )
                };
                collision(job, sample.tip, message)?;
                pieces.split(SplitReason::PoseCollision);
                continue;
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
                let blocked = if located.explicit && blocked.is_none() {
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
                }
            }
            pieces.samples.push(sample);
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
}

struct Pieces {
    info: PassInfo,
    passes: Vec<ResolvedPass>,
    samples: Vec<PoseSample>,
    guide_parameters: Option<Vec<f64>>,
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
        if samples.len() >= 2 {
            self.passes.push(ResolvedPass {
                info: self.info,
                samples,
                guide_parameters,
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

fn collision(
    job: &OpInput<'_>,
    location: Point3,
    message: impl Into<String>,
) -> Result<(), PlanError> {
    match job.collision_response {
        CollisionResponse::Trim => Ok(()),
        CollisionResponse::Fail => Err(PlanError::new(
            &job.op,
            Stage::Clearance,
            Some(location),
            PlanErrorKind::CollisionUnresolved,
            message,
        )),
    }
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
