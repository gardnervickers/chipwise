//! Convert generated passes to pieces with checked cutting chords.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::time::Instant;

use chipwise_contact::{
    AdaptiveInterval, AdaptiveOptions, AdaptivePath, ClearanceChecker, Guide, GuideAxes,
    GuideProjection, LinearMove, LocateContact, Locator, ObstacleKind, PoseCurve, PoseReport,
    SweepOptions, SweepStatus, ToolPose, gouge, swept_clearance, swept_gouge,
};
use chipwise_cutter::{BoundingCylinder, ProfilePoint, SegmentRole};
use chipwise_geom::{
    Aabb3, Curve3, FaceId, Point2, Point3, Polyline3, Unit3,
    tolerance::{ToleranceBudget, ToleranceStage, ToleranceUse},
};
use chipwise_toolpath::{CompensationSide, Contact, Feed, MoveKind, MoveTag, PoseSample};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{
    axis::{AccessRefusal, AccessRefusalReason, AxisDecision, AxisFreedom, PassPoint},
    chart::StandardChart,
    pattern::{LiftedChartPath, Pass, PassInfo, PatternCtx, SegmentIntent},
    select::{
        SelectionRegion, derive_region,
        obstacles::{AvoidMeshes, AvoidScenes},
    },
};

use super::{
    CancellationToken, CollisionResponse, FixedAxisCurve, OpInput, PlanEnv, PlanError,
    PlanErrorKind, PlanOptions, PlanStats, PlanTimings, PlanWork, PoseHit, Projection,
    SmoothingOptions, Stage,
    avoidance::{Avoidance, AvoidanceAction, Blame, Ledger, Note},
    collision::{Previous, Recovery, collision, validate_responses},
    linker::KnownMotion,
    measure_stage,
    orientation::{GuideSpec, PolicyField, check_located_axes, orient_guide, slerp},
    policy_normal::ContactNormals,
    precedence::{GuideCast, cast, contact_floor, displacement, request, select},
    stats,
    sweeps::scene_sweeps,
};

mod accessible;
mod curves;
mod explicit;
mod fixtures;
mod planar_clearance;
mod selection;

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
    /// The contact-dependent policy could not be certified across a guide interval.
    PolicyDiscontinuity,
    /// The accessibility graph could not continue at a guide sample.
    Accessibility {
        /// Reason the sample or incoming edge was refused.
        reason: AccessRefusalReason,
    },
    /// A sampled pose failed gouge or collision clearance.
    PoseCollision,
    /// A cutting chord failed clearance or contact-deviation certification.
    SweepCollision,
    /// The pose or chord entered an avoid zone.
    Avoid,
    /// A setup fixture blocked an interval of the programmed path.
    FixtureAvoid,
    /// The tool centre or compensated cutter footprint left chart containment.
    OutsideContainment,
    /// A located witness is absent or lies on an unselected face.
    OffTarget,
    /// The contact normal is absent or outside the selected slope band.
    SlopeLimit,
    /// The chart depth is outside the selected height band.
    HeightLimit,
}

impl SplitReason {
    /// Whether the pass stops here at an obstacle, so no lateral lead can
    /// continue past this end.
    pub fn at_obstacle(self) -> bool {
        matches!(
            self,
            Self::PoseCollision | Self::SweepCollision | Self::Avoid | Self::FixtureAvoid
        )
    }
}

/// A contiguous, checked piece of a pattern pass, in execution order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedPass {
    /// Metadata of the original pass, including its stable ID.
    pub info: PassInfo,
    /// Ordered canonical poses, with contact information where available.
    pub samples: Vec<PoseSample>,
    /// Motion curves in travel order, one between each pair of samples.
    /// An empty vector represents implicit lines. Each arriving sample's
    /// kind and feed apply to its incoming chord.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub curves: Vec<Curve3>,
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

impl ResolvedPass {
    /// The poses `range` of this piece, with their curves and per-pose
    /// records. A cut end is a split at an obstacle, as a trim makes.
    pub(crate) fn slice(&self, range: std::ops::Range<usize>) -> Self {
        fn per_pose<T: Clone>(values: &[T], range: &std::ops::Range<usize>) -> Vec<T> {
            if values.is_empty() {
                Vec::new()
            } else {
                values[range.clone()].to_vec()
            }
        }
        let cut = |kept: bool, reason: Option<SplitReason>| {
            if kept {
                reason
            } else {
                Some(SplitReason::PoseCollision)
            }
        };
        Self {
            info: self.info,
            samples: self.samples[range.clone()].to_vec(),
            curves: if self.curves.is_empty() {
                Vec::new()
            } else {
                self.curves[range.start..range.end - 1].to_vec()
            },
            guide_parameters: self
                .guide_parameters
                .as_ref()
                .map(|values| values[range.clone()].to_vec()),
            axis_decisions: per_pose(&self.axis_decisions, &range),
            off_contact: per_pose(&self.off_contact, &range),
            split_before: cut(range.start == 0, self.split_before),
            split_after: cut(range.end == self.samples.len(), self.split_after),
        }
    }

    /// This piece stopped `back` mm short of each end trimmed at an
    /// obstacle, or `None` when it has no such end or too little is left.
    /// A straight piece ends partway along its line; one with curves ends
    /// at the first pose past the distance.
    pub(crate) fn stopped_short(&self, back: f64) -> Option<Self> {
        let mut piece = Cow::Borrowed(self);
        for front in [true, false] {
            let split = if front {
                piece.split_before
            } else {
                piece.split_after
            };
            if split.is_some_and(SplitReason::at_obstacle) {
                piece = Cow::Owned(piece.shortened(back, front)?);
            }
        }
        match piece {
            Cow::Owned(piece) => Some(piece),
            Cow::Borrowed(_) => None,
        }
    }

    fn shortened(&self, back: f64, front: bool) -> Option<Self> {
        let count = self.samples.len();
        // Poses counted from the end being shortened.
        let pose = |k: usize| if front { k } else { count - 1 - k };
        let mut run = 0.0;
        for k in 0..count - 1 {
            let (near, far) = (pose(k), pose(k + 1));
            let step = self.samples[near].tip.distance(self.samples[far].tip);
            if run + step <= back {
                run += step;
                continue;
            }
            let rest = if front { far..count } else { 0..far + 1 };
            if !self.curves.is_empty() || run + step - back < 1e-6 {
                return (rest.len() >= 2).then(|| self.slice(rest));
            }
            // A new end on the line between the two poses.
            let t = (back - run) / step;
            let mut piece = self.slice(rest);
            let arriving = if front { far } else { near };
            let mut end = self.samples[arriving].clone();
            end.tip = self.samples[near].tip.lerp(self.samples[far].tip, t);
            end.contact = None;
            let at = if front { 0 } else { piece.samples.len() };
            piece.samples.insert(at, end);
            if let (Some(parameters), Some(original)) =
                (&mut piece.guide_parameters, &self.guide_parameters)
            {
                let value = original[near] + (original[far] - original[near]) * t;
                parameters.insert(at, value);
            }
            if !piece.axis_decisions.is_empty() {
                piece.axis_decisions.insert(at, self.axis_decisions[arriving]);
            }
            if !piece.off_contact.is_empty() {
                piece.off_contact.insert(at, None);
            }
            return Some(piece);
        }
        None
    }

    pub(crate) fn has_fixture_split(&self) -> bool {
        self.split_before == Some(SplitReason::FixtureAvoid)
            || self.split_after == Some(SplitReason::FixtureAvoid)
    }
}

/// Sample and chord rejections while resolving generated passes. Geometry
/// already clipped by the pattern never reaches this stage.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectionTrim {
    /// Projected tip or cutter footprint failed the chart-region check.
    pub boundary: usize,
    /// A pose or chord entered a physical avoid zone.
    pub avoid: usize,
    /// No eligible target-face witness, including missing cutting contact.
    pub faces: usize,
    /// Contact or tip failed the chart-height check.
    pub height: usize,
    /// Contact failed the chart-slope check.
    pub slope: usize,
}

/// Checked output of the pipeline before linking.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedOperation {
    /// Selection rejections, including those on fully discarded passes.
    #[serde(default)]
    pub trimmed: SelectionTrim,
    /// Checked pieces in pattern order.
    pub passes: Vec<ResolvedPass>,
    /// Setup fixture IDs that blocked otherwise programmed cutting motion.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fixture_leftovers: Vec<String>,
    /// Bounds recorded in each planning stage, in mm.
    pub tolerance: ToleranceUse,
    /// Largest policy-to-machine projection angle, including flexible retargeting.
    pub max_projection_error_rad: f64,
    /// Upper bound on the Phong reference's angle to the wound mesh facet
    /// containing a witness, in radians. Covers the prepared mesh, including
    /// unused facets. Independent of the error used to certify the axis field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smoothed_normal_facet_bound_rad: Option<f64>,
    /// Located refusals from an accessibility graph, in pass order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub access_refusals: Vec<AccessRefusal>,
    /// Stretches where a collision tilted, lifted or trimmed the path, in
    /// pass order. Fixture clipping on planar cuts is in `fixture_leftovers`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub avoidance: Vec<Avoidance>,
}

/// Resolve a pattern into pieces for a linker. Passes resolve in parallel;
/// reductions and error selection follow input order.
pub fn resolve(job: &OpInput<'_>, env: &PlanEnv<'_>) -> Result<ResolvedOperation, PlanError> {
    resolve_with_options(job, env, &PlanOptions::default())
}

/// Resolve pattern pieces, with optional smoothing and arc fitting after clearance.
pub fn resolve_with_options(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    options: &PlanOptions,
) -> Result<ResolvedOperation, PlanError> {
    stats::log_timings(&job.op, "resolve", |stats| {
        resolve_inner(job, env, options, stats)
    })
}

/// Resolve an operation and collect stage times and deterministic work counts.
pub fn resolve_with_stats(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    options: &PlanOptions,
) -> Result<(ResolvedOperation, PlanStats), PlanError> {
    let mut stats = PlanStats::default();
    let resolved = resolve_inner(job, env, options, Some(&mut stats))?;
    Ok((resolved, stats))
}

pub(super) fn resolve_inner(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    options: &PlanOptions,
    stats: Option<&mut PlanStats>,
) -> Result<ResolvedOperation, PlanError> {
    resolve_passes(job, env, options, false, stats)
}

/// Only the preview entry point may retain a blocked cut. It independently
/// sweeps the final linked cuts and attaches each witness to the emitted move.
pub(super) fn resolve_passes(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    options: &PlanOptions,
    preview_cuts: bool,
    mut stats: Option<&mut PlanStats>,
) -> Result<ResolvedOperation, PlanError> {
    let error =
        |stage, message| PlanError::new(&job.op, stage, None, PlanErrorKind::InvalidInput, message);
    if job.pattern.prepared_posted_step().is_some() {
        return Err(error(
            Stage::Pattern,
            "Prepared motion requires the assembled-path audit.",
        ));
    }
    env.progress(0.0, Stage::Pattern);
    env.cancellation.check(&job.op, Stage::Pattern)?;
    if !std::ptr::eq(env.part, env.part_bvh.mesh()) || env.part.triangles().is_empty() {
        return Err(error(
            Stage::Contact,
            "Supply a nonempty part mesh and its matching BVH.",
        ));
    }
    if let Some(options) = job.policy.accessible_options() {
        options.validate().map_err(|reason| {
            PlanError::new(
                &job.op,
                Stage::AxisPolicy,
                Some(env.part.bounds().center()),
                PlanErrorKind::InvalidInput,
                reason.to_string(),
            )
        })?;
        options
            .map
            .validate(env.part.bounds().center())
            .map_err(|reason| {
                PlanError::contact(
                    &job.op,
                    Stage::AxisPolicy,
                    Some(env.part.bounds().center()),
                    reason,
                )
            })?;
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
    if let Some(angle) = options.contact_normal_crease_rad
        && (!angle.is_finite() || angle <= 0.0 || angle > std::f64::consts::PI)
    {
        return Err(error(
            Stage::AxisPolicy,
            "Supply a positive mesh-normal crease angle at most pi radians.",
        ));
    }
    let stock_bounds = env.stock_bounds();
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
    let selection = job.selection();
    let has_filters = selection.has_filters();
    let has_selection = has_filters || !selection.avoid.is_empty();
    let mut pattern_ctx = PatternCtx {
        op: &job.op,
        chart: job.chart,
        region: job.region,
        cutter: env.assembly.cutter(),
        tolerance: &env.tolerance,
        stock: env.stock,
        depth: job.depth,
        cancellation: &env.cancellation,
    };
    let scene_poses = measure_stage(
        &mut stats,
        |times| &mut times.pattern_ms,
        || job.pattern.generate_scene_poses(&pattern_ctx, job, env),
    );
    let explicit_targets = scene_poses.is_some();
    let mut regions = BTreeMap::new();
    if has_selection {
        regions.insert(
            level_key(job.depth),
            selected_level(job, env, job.depth, explicit_targets, &mut stats)?,
        );
    }
    let region = regions.get(&level_key(job.depth));
    pattern_ctx.region = region
        .and_then(|selection| selection.region.as_ref())
        .or(job.region);
    let passes = scene_poses.unwrap_or_else(|| {
        measure_stage(
            &mut stats,
            |times| &mut times.pattern_ms,
            || {
                if let Some(region) = region.filter(|region| !region.on.is_empty()) {
                    job.pattern.generate_on(&pattern_ctx, &region.on)
                } else if has_selection {
                    job.pattern
                        .generate_selected(&pattern_ctx, selection, job.region)
                } else {
                    job.pattern.generate(&pattern_ctx)
                }
            },
        )
    })?;
    if let Some(stats) = stats.as_deref_mut() {
        stats.work.passes = passes.len();
    }
    if passes.is_empty() {
        return Err(empty(job));
    }
    let mut prepared = Vec::with_capacity(passes.len());
    let pattern_deviation = region.map_or(0.0, |region| region.deviation_mm);
    let mut tolerance = ToleranceUse::default();
    record(
        job,
        &mut tolerance,
        ToleranceStage::Tessellation,
        Stage::Pattern,
        None,
        pattern_deviation,
    )?;
    let mut max_projection_error_rad: f64 = 0.0;
    env.progress(0.15, Stage::Chart);
    for pass in passes {
        env.cancellation.check(&job.op, Stage::Chart)?;
        let depth = pass.info().depth;
        let (deviation, footprint) = if has_selection {
            let pass_region =
                match regions.entry(level_key(depth)) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::btree_map::Entry::Vacant(entry) => entry.insert(
                        selected_level(job, env, depth, explicit_targets, &mut stats)?,
                    ),
                };
            (
                pattern_deviation.max(pass_region.deviation_mm),
                pass_region.has_footprints(),
            )
        } else {
            (0.0, false)
        };
        prepared.push(measure_stage(
            &mut stats,
            |times| &mut times.axis_ms,
            || prepare(pass, job, env, &mut tolerance, deviation, footprint),
        )?);
    }

    let avoid_meshes = if selection.avoid.is_empty() {
        None
    } else {
        measure_stage(
            &mut stats,
            |times| &mut times.selection_ms,
            || AvoidMeshes::for_job(job, env.part, Stage::Clearance, env.tolerance.total()),
        )?
    };
    let avoids = avoid_meshes
        .as_ref()
        .map(|meshes| {
            measure_stage(
                &mut stats,
                |times| &mut times.selection_ms,
                || meshes.scenes(job, Stage::Clearance, env.scene.backend()),
            )
        })
        .transpose()?;
    let context = ResolveCtx {
        job,
        env,
        sweep: sweep_options(env),
    };
    let checker = ClearanceChecker::new(env.scene, env.assembly, context.sweep)
        .map_err(|err| PlanError::contact(&job.op, Stage::Clearance, None, err))?;
    let trim_fixtures = if options.trim_setup_fixtures
        && matches!(job.chart.standard(), Some(StandardChart::Plane(_)))
        && matches!(
            job.collision_response,
            CollisionResponse::Fail | CollisionResponse::Trim
        ) {
        fixtures::TrimFixtures::new(context)?
    } else {
        fixtures::TrimFixtures::default()
    };
    let has_located_guides = prepared.iter().any(|work| {
        matches!(&work.geometry, PreparedGeometry::Guide(guide) if guide.projection != Projection::CheckOnly)
    });
    let used_tessellation = tolerance.used(ToleranceStage::Tessellation);
    let normals = measure_stage(
        &mut stats,
        |times| &mut times.axis_ms,
        || {
            if has_located_guides {
                ContactNormals::prepare(
                    job,
                    env,
                    env.tolerance.share(ToleranceStage::Tessellation) - used_tessellation,
                    options.contact_normal_crease_rad,
                )
            } else {
                ContactNormals::default()
            }
        },
    );
    record(
        job,
        &mut tolerance,
        ToleranceStage::Tessellation,
        Stage::AxisPolicy,
        None,
        used_tessellation + normals.deviation_mm,
    )?;
    let cutter_bands = if regions.values().any(SelectionRegion::has_footprints) {
        env.assembly.cutter().profile().bounding_cylinders()
    } else {
        Vec::new()
    };
    let context = PassResolver {
        context,
        preview_cuts,
        checker,
        planar_clearance: planar_clearance::Levels::default(),
        stock_bounds,
        avoids: avoids.as_ref(),
        trim_fixtures: &trim_fixtures,
        has_filters,
        regions: &regions,
        normals: &normals,
        keep_policy_normals: options.smoothing.is_some() && job.policy.needs_contact_normal(),
        reuse_clearance_margins: env
            .scene
            .obstacles()
            .all(|obstacle| obstacle.source.signed_distance_is_lipschitz()),
        cutter_bands: &cutter_bands,
    };
    let contact_selection = context.contact_selection();
    let late_trim_scene = (!trim_fixtures.is_empty()
        && job.policy.is_constant()
        && !job.policy.needs_contact()
        && job.policy.accessible_options().is_none()
        && (has_located_guides
            || contact_selection
                && prepared.iter().any(|work| {
                    matches!(&work.geometry, PreparedGeometry::Explicit(samples) if samples.iter().any(|sample| sample.contact.is_some()))
                })))
    .then(|| env.scene.without_kind(ObstacleKind::Fixture));
    let late_trim_env = late_trim_scene.as_ref().map(|scene| PlanEnv {
        scene,
        cancellation: env.cancellation.clone(),
        ..*env
    });
    let no_trim = fixtures::TrimFixtures::default();
    let late_trim_context = late_trim_env
        .as_ref()
        .map(|env| {
            let sweep = context.context.sweep;
            let checker = ClearanceChecker::new(env.scene, env.assembly, sweep)
                .map_err(|error| PlanError::contact(&job.op, Stage::Clearance, None, error))?;
            Ok::<_, PlanError>(PassResolver {
                context: ResolveCtx { job, env, sweep },
                checker,
                planar_clearance: planar_clearance::Levels::default(),
                trim_fixtures: &no_trim,
                reuse_clearance_margins: env
                    .scene
                    .obstacles()
                    .all(|body| body.source.signed_distance_is_lipschitz()),
                ..context
            })
        })
        .transpose()?;
    let locator = measure_stage(
        &mut stats,
        |times| &mut times.contact_ms,
        || {
            has_located_guides
                .then(|| {
                    Locator::new(
                        env.part_bvh,
                        env.assembly.cutter(),
                        job.allowance,
                        &env.tolerance,
                    )
                    .map(|locator| locator.with_backend(env.scene.backend()))
                })
                .transpose()
        },
    )
    .map_err(|err| PlanError::contact(&job.op, Stage::Contact, None, err))?;
    env.progress(0.3, Stage::AxisPolicy);
    let work = collect_stage(
        prepared,
        &mut stats,
        |times| &mut times.axis_ms,
        |pass| context.orient(pass, locator.as_ref()),
    );
    let work: Vec<_> = work
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect();
    env.progress(0.4, Stage::Admissibility);
    env.progress(0.5, Stage::Contact);
    let located = collect_stage(
        work,
        &mut stats,
        |times| &mut times.contact_ms,
        |pass| context.locate(pass, locator.as_ref()),
    );
    let located = located.into_iter().collect::<Result<Vec<_>, _>>()?;
    let mut access_refusals = Vec::new();
    let mut avoidance = Vec::new();
    let located = if let Some(options) = job.policy.accessible_options() {
        let located = collect_stage(
            located,
            &mut stats,
            |times| &mut times.accessibility_ms,
            |(work, mut located)| {
                let map_ms = context.access(&work, &mut located, locator.as_ref(), *options)?;
                Ok::<_, PlanError>(((work, located), map_ms))
            },
        )
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?;
        if let Some(stats) = &mut stats {
            stats.timings.accessibility_map_ms = located.iter().map(|(_, map_ms)| map_ms).sum();
        }
        located.into_iter().map(|(pass, _)| pass).collect()
    } else {
        located
    };
    env.progress(0.65, Stage::Clearance);
    let checked = collect_stage(
        located,
        &mut stats,
        |times| &mut times.clearance_ms,
        |(work, located)| {
            stats::record(|counters| counters.guide_samples += located.samples.len());
            // Keep the original contact and selection checks on the chord.
            // Clipping can then shorten it without inventing a contact witness
            // for the new endpoint or trimming off-target cuts.
            let late_trim = late_trim_context.as_ref().filter(|_| {
                let has_contact = match &work.geometry {
                    WorkGeometry::Guide(guide) => guide.projection != Projection::CheckOnly,
                    WorkGeometry::Explicit(_) => {
                        contact_selection
                            && located
                                .samples
                                .iter()
                                .any(|sample| sample.contact.is_some())
                    }
                };
                has_contact
                    && located
                        .samples
                        .windows(2)
                        .all(|pair| pair[0].axis == pair[1].axis)
            });
            let mut resolved =
                late_trim
                    .unwrap_or(&context)
                    .check(&work, located, locator.as_ref())?;
            resolved.trim_fixtures_after_selection = late_trim.is_some();
            Ok::<_, PlanError>((work, resolved))
        },
    );
    let checked = checked.into_iter().collect::<Result<Vec<_>, _>>()?;
    env.progress(0.75, Stage::Smoothing);
    let checked = if let Some(options) = options.smoothing {
        collect_stage(
            checked,
            &mut stats,
            |times| &mut times.smoothing_ms,
            |(work, mut checked)| {
                for piece in &mut checked.passes {
                    if checked.trim_fixtures_after_selection {
                        options.validate(&piece.pass.samples, job, env)?;
                    } else {
                        context.smooth(
                            &work,
                            piece,
                            locator.as_ref(),
                            options,
                            &mut checked.tolerance,
                        )?;
                    }
                }
                Ok((work, checked))
            },
        )
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?
    } else {
        checked
    };
    let checked = if job.fit_located_arcs && !context.contact_selection() {
        env.progress(0.8, Stage::Fitting);
        collect_stage(
            checked,
            &mut stats,
            |times| &mut times.smoothing_ms,
            |(work, mut checked)| {
                if let WorkGeometry::Guide(guide) = &work.geometry
                    && guide.projection != Projection::CheckOnly
                {
                    for piece in &mut checked.passes {
                        context.fit(&mut piece.pass, &mut checked.tolerance)?;
                    }
                }
                Ok((work, checked))
            },
        )
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?
    } else {
        checked
    };
    let checked = collect_stage(
        checked,
        &mut stats,
        |times| &mut times.smoothing_ms,
        |(work, mut checked)| {
            env.cancellation.check(&job.op, Stage::Smoothing)?;
            if let WorkGeometry::Guide(guide) = &work.geometry
                && guide.projection == Projection::CheckOnly
            {
                for piece in &mut checked.passes {
                    context.join_chart_arcs(&mut piece.pass, guide)?;
                }
            }
            Ok::<_, PlanError>((work, checked))
        },
    );
    let mut passes = Vec::new();
    let min_length = context.selection_min_length();
    // A piece a fixture trim cut shorter than the relief that trim leaves
    // uncut removes less than the stock already left beside the fixture, yet
    // needs its own entry and retract. It is left out with the trimmed cut,
    // which the fixture's leftover already names, unless nothing else is cut.
    let sliver_mm = fixtures::relief_mm(context.context);
    let mut slivers = Vec::new();
    let mut fixture_leftovers = BTreeSet::new();
    let mut trimmed = SelectionTrim::default();
    for item in checked {
        let (work, mut checked) = item?;
        trimmed.boundary += checked.trimmed.boundary;
        trimmed.avoid += checked.trimmed.avoid;
        trimmed.faces += checked.trimmed.faces;
        trimmed.height += checked.trimmed.height;
        trimmed.slope += checked.trimmed.slope;
        access_refusals.append(&mut checked.access_refusals);
        avoidance.append(&mut checked.avoidance);
        tolerance.merge(&checked.tolerance);
        fixture_leftovers.append(&mut checked.fixture_leftovers);
        max_projection_error_rad = max_projection_error_rad
            .max(work.max_projection_rad)
            .max(checked.explicit_projection_rad);
        let mut keep = |piece: ResolvedPass| {
            let length = piece_length(&piece.samples, &piece.curves);
            if piece.has_fixture_split() && length < sliver_mm {
                slivers.push(piece);
            } else if min_length == 0.0 || length >= min_length {
                passes.push(piece);
            }
        };
        for piece in checked.passes.into_iter().map(|piece| piece.pass) {
            if checked.trim_fixtures_after_selection {
                measure_stage(
                    &mut stats,
                    |times| &mut times.clearance_ms,
                    || {
                        trim_fixtures.clip_resolved(
                            context.context,
                            piece,
                            &mut fixture_leftovers,
                            &mut keep,
                        )
                    },
                )?;
            } else {
                keep(piece);
            }
        }
    }
    if passes.is_empty() {
        passes = slivers;
    }
    if passes.is_empty() {
        if !fixture_leftovers.is_empty() {
            return Err(PlanError::new(
                &job.op,
                Stage::Clearance,
                None,
                PlanErrorKind::RegionEmpty,
                format!(
                    "No continuous cutting motion can be certified clear of setup fixtures: {}.",
                    fixture_leftovers.into_iter().collect::<Vec<_>>().join(", ")
                ),
            ));
        }
        if let Some(&refusal) = access_refusals.first() {
            return Err(PlanError::new(
                &job.op,
                Stage::AxisPolicy,
                Some(refusal.location),
                PlanErrorKind::AccessiblePath(Box::new(refusal)),
                format!(
                    "No cutting piece survived the accessibility search. At guide sample {}, {}.",
                    refusal.sample, refusal.reason
                ),
            ));
        }
        let mut error = empty(job);
        if let Some(witness) = avoidance.first() {
            error.location = Some(witness.start);
            let component = witness
                .component
                .map(|c| format!("{c:?}"))
                .unwrap_or_else(|| "Tool sweep".into());
            let obstacle = if !witness.obstacle_name.is_empty() {
                witness.obstacle_name.clone()
            } else {
                witness
                    .obstacle
                    .map(|o| format!("{o:?}"))
                    .unwrap_or_else(|| "the clearance boundary".into())
            };
            error.message = format!(
                "Cut clearance: {component} could not be certified clear of {obstacle} on pass {} ({} affected samples).",
                witness.pass + 1,
                witness.samples
            );
        }
        return Err(error);
    }
    tolerance.check(&env.tolerance).map_err(|err| {
        let stage = match err.stage {
            Some(ToleranceStage::Tessellation) => Stage::Chart,
            Some(ToleranceStage::Contact) => Stage::Contact,
            Some(ToleranceStage::Orientation) => Stage::Admissibility,
            Some(ToleranceStage::Fitting) => Stage::Fitting,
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
        fixture_leftovers: fixture_leftovers.into_iter().collect(),
        trimmed,
        tolerance,
        max_projection_error_rad,
        smoothed_normal_facet_bound_rad: context.normals.smoothed_facet_bound_rad(),
        access_refusals,
        avoidance,
    })
}

fn selected_level(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    depth: f64,
    explicit_targets: bool,
    stats: &mut Option<&mut PlanStats>,
) -> Result<SelectionRegion, PlanError> {
    measure_stage(
        stats,
        |times| &mut times.selection_ms,
        || {
            stats::record(|work| work.selection_derivations += 1);
            derive_region(job, env, depth, explicit_targets)
        },
    )
}

fn collect_stage<T: Send, U: Send>(
    input: Vec<T>,
    stats: &mut Option<&mut PlanStats>,
    timing: fn(&mut PlanTimings) -> &mut f64,
    run: impl Fn(T) -> U + Send + Sync,
) -> Vec<U> {
    let Some(stats) = stats.as_deref_mut() else {
        return input.into_par_iter().map(run).collect();
    };
    let start = Instant::now();
    let passes: Vec<_> = input
        .into_par_iter()
        .map(|pass| stats::measure(true, || run(pass)))
        .collect();
    *timing(&mut stats.timings) += start.elapsed().as_secs_f64() * 1_000.0;
    passes
        .into_iter()
        .map(|(result, work)| {
            stats.work.merge(work);
            result
        })
        .collect()
}

enum PreparedGeometry {
    Guide(PreparedGuide),
    Explicit(Vec<PoseSample>),
}

fn level_key(depth: f64) -> u64 {
    if depth == 0.0 { 0 } else { depth.to_bits() }
}

struct PreparedGuide {
    path: Polyline3,
    chart: Option<LiftedChartPath>,
    intent: Option<Vec<SegmentIntent>>,
    projection: Projection,
    certify_sparse: bool,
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
    selection_deviation: f64,
    tool_edge_containment: bool,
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
        Pass::Chart {
            path, projection, ..
        } => {
            let mut limit = env.tolerance.share(ToleranceStage::Tessellation) - selection_deviation;
            if tool_edge_containment
                && matches!(job.chart.standard(), Some(StandardChart::Cylinder { .. }))
            {
                // A rotary chord moves the tip off its nominal level and can
                // enlarge the projected cutter. Leave room for both errors.
                limit *= 0.25;
            }
            let projection = projection.unwrap_or_else(|| job.projection.clone());
            let exact = projection == Projection::CheckOnlyAnalytic
                && job.policy.is_constant()
                && matches!(job.collision_response, CollisionResponse::Fail);
            let certify_sparse = projection == Projection::CheckOnlyAnalytic
                && job.policy.is_constant()
                && matches!(job.chart.standard(), Some(StandardChart::Plane(_)))
                && matches!(job.collision_response, CollisionResponse::Trim)
                && job.selection().height.is_none()
                && job.selection().avoid.is_empty()
                // A fixture trim can rebuild the sample indices on a pass.
                && !env
                    .scene
                    .obstacles()
                    .any(|body| body.kind == chipwise_contact::ObstacleKind::Fixture);
            let lifted = path.lift(
                job.chart,
                info.depth,
                limit,
                exact,
                &job.op,
                &env.cancellation,
            )?;
            let guide = Polyline3::new(
                lifted
                    .vertices
                    .iter()
                    .map(|vertex| vertex.point.point)
                    .collect(),
            )
            .map_err(|err| error(None, PlanErrorKind::InvalidInput, err.to_string()))?;
            if guide.points().len() != lifted.vertices.len() {
                return Err(error(
                    Some(guide.points()[0]),
                    PlanErrorKind::ToleranceNotAchievable,
                    "A chart segment collapsed at part-frame coordinate precision.".into(),
                ));
            }
            record(
                job,
                use_,
                ToleranceStage::Tessellation,
                Stage::Chart,
                Some(guide.points()[0]),
                selection_deviation + lifted.chord_bound_mm,
            )?;
            PreparedGeometry::Guide(PreparedGuide {
                path: guide,
                chart: Some(lifted),
                intent: path.intent,
                projection: if projection == Projection::CheckOnlyAnalytic {
                    Projection::CheckOnly
                } else {
                    projection
                },
                certify_sparse,
            })
        }
        Pass::Guide {
            path, projection, ..
        } => PreparedGeometry::Guide(PreparedGuide {
            path,
            chart: None,
            intent: None,
            projection: match projection.unwrap_or_else(|| job.projection.clone()) {
                Projection::CheckOnlyAnalytic => Projection::CheckOnly,
                projection => projection,
            },
            certify_sparse: false,
        }),
        Pass::Poses { mut samples, .. } => {
            for (index, sample) in samples.iter_mut().enumerate() {
                if !sample.tip.is_finite() {
                    return Err(error(
                        None,
                        PlanErrorKind::InvalidInput,
                        "Explicit poses require finite tool tips.".into(),
                    ));
                }
                if !sample.kind.is_cutting() {
                    match (index, sample.kind, sample.feed) {
                        (
                            1..,
                            MoveKind::Link,
                            Feed::PerMinute(rate) | Feed::PerRevolution(rate),
                        ) if rate.is_finite()
                            && rate > 0.0
                            && sample.tag.compensation == CompensationSide::Off => {}
                        _ => {
                            return Err(PlanError::new(
                                &job.op,
                                Stage::Pattern,
                                Some(sample.tip),
                                PlanErrorKind::InvalidInput,
                                "Explicit poses require cutting moves or fed links without cutter compensation after the first pose.",
                            ));
                        }
                    }
                }
                job.check_explicit_axis(sample.tip, sample.axis)?;
                sample.tag.pass = Some(info.id);
            }
            PreparedGeometry::Explicit(samples)
        }
    };
    if let PreparedGeometry::Guide(guide) = &geometry
        && !job.policy.supports_guides()
    {
        return Err(PlanError::new(
            &job.op,
            Stage::AxisPolicy,
            Some(guide.path.points()[0]),
            PlanErrorKind::AxisPolicyConflict,
            "This pass needs an axis policy that can evaluate guides.",
        ));
    }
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
    Guide(WorkGuide),
    Explicit(Vec<PoseSample>),
}

struct WorkGuide {
    path: Polyline3,
    axes: Vec<Unit3>,
    original_start: f64,
    field: PolicyField,
    projection: Projection,
    intent: Option<Vec<SegmentIntent>>,
    certify_sparse: bool,
}

impl WorkGuide {
    fn cast_at(&self, job: &OpInput<'_>, s: f64) -> Result<GuideCast, PlanError> {
        match self.projection {
            Projection::ToolAxis => Ok(GuideCast::ToolAxis),
            Projection::Fixed(direction) => Ok(GuideCast::Direction(direction)),
            Projection::CheckOnly | Projection::CheckOnlyAnalytic => Ok(GuideCast::CheckOnly),
            _ => self.field.at(job, s).map(|(_, cast)| cast),
        }
    }
}

// The locator parameterizes the transformed tip floors by arc length. Keep
// the original guide parameterization for policy and pass attribution.
struct SeededGuide {
    path: Polyline3,
    parameters: Vec<(f64, f64)>,
    directions: Vec<Unit3>,
}

impl SeededGuide {
    fn new(guide: &WorkGuide, job: &OpInput<'_>, env: &PlanEnv<'_>) -> Result<Self, PlanError> {
        let origin = guide.path.points()[0];
        let invalid = |err: chipwise_geom::GeomError| {
            PlanError::new(
                &job.op,
                Stage::Contact,
                Some(origin),
                PlanErrorKind::InvalidInput,
                err.to_string(),
            )
        };
        let mut floors = Vec::with_capacity(guide.axes.len());
        let mut directions = Vec::with_capacity(guide.axes.len());
        let mut parameters = Vec::with_capacity(guide.axes.len());
        for (i, axis) in guide.axes.iter().copied().enumerate() {
            let s = guide.path.param_of_vertex(i).map_err(invalid)?;
            let (point, projection) = guide.field.at(job, s)?;
            let (floor, cast) = contact_floor(job, env, &point, axis, projection)?;
            let direction = match cast {
                GuideCast::Direction(direction) => direction,
                _ => axis,
            };
            floors.push(floor);
            directions.push(direction);
            parameters.push((0.0, s));
        }
        let path = Polyline3::new(floors).map_err(invalid)?;
        if path.points().len() < 2 || path.points().len() != parameters.len() {
            return Err(PlanError::new(
                &job.op,
                Stage::Contact,
                Some(origin),
                PlanErrorKind::InvalidInput,
                "Two consecutive contact guides seed the same tool tip.",
            ));
        }
        for (i, (s, _)) in parameters.iter_mut().enumerate() {
            *s = path.param_of_vertex(i).map_err(invalid)?;
        }
        if parameters.windows(2).any(|pair| pair[0].0 >= pair[1].0) {
            return Err(PlanError::new(
                &job.op,
                Stage::Contact,
                Some(origin),
                PlanErrorKind::ToleranceNotAchievable,
                "Contact guide arc lengths are not strictly increasing.",
            ));
        }
        Ok(Self {
            path,
            parameters,
            directions,
        })
    }

    fn guide_parameter(&self, s: f64) -> f64 {
        let i = self.parameters.partition_point(|(tip_s, _)| *tip_s < s);
        let i = i.clamp(1, self.parameters.len() - 1);
        let [(ta, a), (tb, b)] = [self.parameters[i - 1], self.parameters[i]];
        let fraction = ((s - ta) / (tb - ta)).clamp(0.0, 1.0);
        (b - a).mul_add(fraction, a)
    }
}

struct Located {
    samples: Vec<PoseSample>,
    policy_normals: Vec<Option<Unit3>>,
    guide_parameters: Option<Vec<f64>>,
    certified_chords: Vec<usize>,
    splits: Vec<Option<SplitReason>>,
    tolerance: ToleranceUse,
    explicit: bool,
    access: Option<accessible::AccessChanges>,
}

struct PrefetchedChecks {
    pose: Option<(Result<PoseReport, PlanError>, PlanWork)>,
    pose_certified: bool,
    sweep: Option<(Result<Option<f64>, PlanError>, PlanWork)>,
}

fn chart_curve(
    guide: &WorkGuide,
    from: f64,
    to: f64,
    previous: &PoseSample,
    sample: &PoseSample,
) -> Option<Curve3> {
    if previous.axis != sample.axis {
        return None;
    }
    guide.field.curve_at(
        from - guide.original_start,
        to - guide.original_start,
        [previous.tip, sample.tip],
    )
}

struct Checked {
    trimmed: SelectionTrim,
    passes: Vec<CheckedPass>,
    tolerance: ToleranceUse,
    explicit_projection_rad: f64,
    fixture_leftovers: BTreeSet<String>,
    access_refusals: Vec<AccessRefusal>,
    avoidance: Vec<Avoidance>,
    trim_fixtures_after_selection: bool,
}

struct CheckedPass {
    pass: ResolvedPass,
    policy_normals: Vec<Option<Unit3>>,
}

#[derive(Clone, Copy)]
pub(super) struct ResolveCtx<'a, 'job, 'env> {
    pub job: &'a OpInput<'job>,
    pub env: &'a PlanEnv<'env>,
    pub(super) sweep: SweepOptions,
}

pub(super) struct PassResolver<'a, 'job, 'env> {
    pub context: ResolveCtx<'a, 'job, 'env>,
    preview_cuts: bool,
    checker: ClearanceChecker<'a>,
    planar_clearance: planar_clearance::Levels,
    stock_bounds: Option<Aabb3>,
    pub(super) avoids: Option<&'a AvoidScenes<'a>>,
    trim_fixtures: &'a fixtures::TrimFixtures<'a>,
    has_filters: bool,
    regions: &'a BTreeMap<u64, SelectionRegion>,
    normals: &'a ContactNormals,
    keep_policy_normals: bool,
    reuse_clearance_margins: bool,
    cutter_bands: &'a [BoundingCylinder],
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
            PreparedGeometry::Guide(guide) => {
                let locator = locator.filter(|_| guide.projection != Projection::CheckOnly);
                let oriented = orient_guide(
                    guide.path,
                    GuideSpec {
                        chart: guide.chart.as_ref(),
                        projection: &guide.projection,
                    },
                    info,
                    job,
                    env,
                    locator,
                    self.normals,
                )?;
                let orientation_mm =
                    oriented.exact_projection_mm + oriented.policy_interpolation_mm;
                let max_projection_rad = oriented.max_projection_rad;
                Ok(oriented
                    .pieces
                    .into_iter()
                    .map(|piece| WorkPass {
                        info,
                        geometry: WorkGeometry::Guide(WorkGuide {
                            path: piece.path,
                            axes: piece.axes,
                            original_start: piece.original_start,
                            field: piece.field,
                            projection: guide.projection.clone(),
                            intent: guide.intent.clone(),
                            certify_sparse: guide.certify_sparse,
                        }),
                        orientation_mm,
                        max_projection_rad,
                        split_before: piece.split_before,
                        split_after: piece.split_after,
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
                    policy_normals: Vec::new(),
                    guide_parameters: None,
                    certified_chords: Vec::new(),
                    tolerance: ToleranceUse::default(),
                    explicit: true,
                    access: None,
                }
            }
            WorkGeometry::Guide(guide) if guide.projection == Projection::CheckOnly => {
                let (samples, guide_parameters, certified_chords) =
                    self.check_only_samples(guide, work.info)?;
                let mut tolerance = ToleranceUse::default();
                record(
                    job,
                    &mut tolerance,
                    ToleranceStage::Orientation,
                    Stage::Admissibility,
                    Some(guide.path.points()[0]),
                    work.orientation_mm,
                )?;
                Located {
                    splits: vec![None; samples.len().saturating_sub(1)],
                    samples,
                    policy_normals: Vec::new(),
                    guide_parameters: Some(guide_parameters),
                    certified_chords,
                    tolerance,
                    explicit: false,
                    access: None,
                }
            }
            WorkGeometry::Guide(work_guide) => {
                let WorkGuide {
                    path,
                    axes,
                    original_start,
                    ..
                } = &*work_guide;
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
                let seeded = job
                    .policy
                    .controls_contact(env.assembly.cutter())
                    .then(|| SeededGuide::new(work_guide, job, env))
                    .transpose()?;
                let path = seeded.as_ref().map_or(path, |seeded| &seeded.path);
                let first = path.points()[0];
                let directions = match (&seeded, &work_guide.projection) {
                    (None, Projection::PerVertex(_) | Projection::ChartNormal) => {
                        (0..path.points().len())
                            .map(|i| {
                                let s = path.param_of_vertex(i).map_err(|err| {
                                    PlanError::new(
                                        &job.op,
                                        Stage::Contact,
                                        Some(first),
                                        PlanErrorKind::InvalidInput,
                                        err.to_string(),
                                    )
                                })?;
                                match work_guide.cast_at(job, s)? {
                                    GuideCast::Direction(direction) => Ok(direction),
                                    _ => Err(PlanError::new(
                                        &job.op,
                                        Stage::Contact,
                                        Some(first),
                                        PlanErrorKind::InvalidInput,
                                        "Missing guide projection direction.",
                                    )),
                                }
                            })
                            .collect::<Result<Vec<_>, _>>()?
                    }
                    _ => Vec::new(),
                };
                let projection = if let Some(seeded) = &seeded {
                    GuideProjection::PerVertex(&seeded.directions)
                } else {
                    match work_guide.projection {
                        Projection::Fixed(direction) => GuideProjection::Fixed(direction),
                        Projection::PerVertex(_) | Projection::ChartNormal => {
                            GuideProjection::PerVertex(&directions)
                        }
                        _ => GuideProjection::ToolAxis,
                    }
                };
                let constant_direction = match projection {
                    GuideProjection::ToolAxis => fixed.then_some(first_axis),
                    GuideProjection::Fixed(direction) => Some(direction),
                    _ => directions
                        .first()
                        .copied()
                        .filter(|first| directions.iter().all(|d| d == first)),
                };
                let above = if let Some(direction) = constant_direction {
                    let axis = direction.get();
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
                    projection,
                    t_min: 0.0,
                    t_max: above
                        + job.clearance_margin
                        + job.allowance
                        + seeded.as_ref().map_or(0.0, |_| env.assembly.reach()),
                };
                let options = AdaptiveOptions {
                    initial_spacing: if self.contact_selection() {
                        selection::CONTACT_SPACING_MM
                    } else {
                        AdaptiveOptions::default().initial_spacing
                    },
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
                let path = sample_guide(locator, &guide, &options, &budget, &env.cancellation)
                    .map_err(error)?;
                if seeded.is_some() {
                    for sample in &path.samples {
                        if !valid_contact(job, env, locator, sample.axis, &sample.contact) {
                            return Err(PlanError::new(
                                &job.op,
                                Stage::Contact,
                                Some(sample.contact.cc_point),
                                PlanErrorKind::ToleranceNotAchievable,
                                "The located contact is outside the active cutter contact zone.",
                            ));
                        }
                    }
                }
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
                        .map(|sample| {
                            *original_start
                                + seeded
                                    .as_ref()
                                    .map_or(sample.s, |seeded| seeded.guide_parameter(sample.s))
                        })
                        .collect(),
                );
                let policy_normals = if job.policy.needs_contact_normal() && seeded.is_none() {
                    path.samples
                        .iter()
                        .map(|sample| self.normals.at(env.part, sample.axis, &sample.contact))
                        .collect()
                } else {
                    Vec::new()
                };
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
                    policy_normals,
                    splits,
                    guide_parameters,
                    certified_chords: Vec::new(),
                    tolerance,
                    explicit: false,
                    access: None,
                }
            }
        };
        Ok((work, located))
    }

    fn check(
        &self,
        work: &WorkPass,
        located: Located,
        locator: Option<&Locator<'_>>,
    ) -> Result<Checked, PlanError> {
        let mut checked = match (self.has_filters, self.avoids.is_some()) {
            (false, false) => self.check_samples::<false, false>(work, located, locator),
            (true, false) => self.check_samples::<true, false>(work, located, locator),
            (false, true) => self.check_samples::<false, true>(work, located, locator),
            (true, true) => self.check_samples::<true, true>(work, located, locator),
        }?;
        self.rejoin_trim_stations(work, &mut checked)?;
        Ok(checked)
    }

    /// Drop the stations a trim search added inside each kept stretch of a
    /// pass's original lines, so the cut keeps the pattern's vertices plus
    /// the ends of each piece. Every station's chord was checked, and the
    /// line through them sweeps the same space.
    fn rejoin_trim_stations(&self, work: &WorkPass, checked: &mut Checked) -> Result<(), PlanError> {
        let WorkGeometry::Guide(guide) = &work.geometry else {
            return Ok(());
        };
        if guide.projection != Projection::CheckOnly || !self.densifies_to_trim(work.info.depth) {
            return Ok(());
        }
        let vertices = guide_parameters(guide, self.context.job)?;
        for piece in &mut checked.passes {
            let pass = &mut piece.pass;
            let Some(parameters) = &pass.guide_parameters else {
                continue;
            };
            if pass.off_contact.iter().any(Option::is_some)
                || pass.samples.windows(2).any(|pair| pair[0].axis != pair[1].axis)
            {
                continue;
            }
            let last = parameters.len() - 1;
            let keep: Vec<bool> = parameters
                .iter()
                .enumerate()
                .map(|(index, parameter)| {
                    index == 0 || index == last || vertices.contains(parameter)
                })
                .collect();
            fn kept<T>(values: &mut Vec<T>, keep: &[bool]) {
                if values.len() == keep.len() {
                    let mut flags = keep.iter();
                    values.retain(|_| *flags.next().expect("one flag per pose"));
                }
            }
            if !pass.curves.is_empty() {
                // One curve of the guide between each pair of kept poses.
                let kept_poses: Vec<_> = (0..keep.len()).filter(|&index| keep[index]).collect();
                pass.curves = kept_poses
                    .windows(2)
                    .map(|pair| {
                        let [a, b] = [pair[0], pair[1]];
                        let (from, to) = (&pass.samples[a], &pass.samples[b]);
                        chart_curve(guide, parameters[a], parameters[b], from, to).unwrap_or(
                            Curve3::Line {
                                from: from.tip,
                                to: to.tip,
                            },
                        )
                    })
                    .collect();
            }
            kept(&mut pass.samples, &keep);
            kept(&mut pass.axis_decisions, &keep);
            kept(&mut pass.off_contact, &keep);
            kept(&mut piece.policy_normals, &keep);
            if let Some(parameters) = &mut pass.guide_parameters {
                kept(parameters, &keep);
            }
        }
        Ok(())
    }

    fn check_samples<const FILTER: bool, const AVOID: bool>(
        &self,
        work: &WorkPass,
        mut located: Located,
        locator: Option<&Locator<'_>>,
    ) -> Result<Checked, PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        let guide = match &work.geometry {
            WorkGeometry::Guide(guide) => Some(guide),
            WorkGeometry::Explicit(_) => None,
        };
        let check_only = guide.is_some_and(|guide| guide.projection == Projection::CheckOnly);
        let locator = locator.filter(|_| !check_only);
        let requires_contact = FILTER
            && guide.is_some()
            && locator.is_some()
            && !job.selection().containment.is_empty();
        let (mut explicit_projection_rad, explicit_mm) = check_located_axes(
            job,
            env,
            &located.samples,
            located.explicit || (check_only && located.access.is_none()),
        )?;
        if located.explicit || check_only {
            record(
                job,
                &mut located.tolerance,
                ToleranceStage::Orientation,
                Stage::Admissibility,
                located.samples.first().map(|sample| sample.tip),
                explicit_mm.max(work.orientation_mm),
            )?;
        }
        let at_planar_level = || {
            job.chart
                .lift(Point2::ZERO, work.info.depth)
                .is_ok_and(|level| {
                    located.samples.iter().all(|sample| {
                        (sample.tip - level.point).dot(level.normal.get()).abs()
                            <= env.tolerance.share(ToleranceStage::Contact)
                    })
                })
        };
        // Accessibility changes are indexed by the located samples, which
        // fixture trimming would rebuild.
        let trim_fixtures = !self.trim_fixtures.is_empty()
            && located.access.is_none()
            && located
                .samples
                .windows(2)
                .all(|pair| pair[0].axis == pair[1].axis)
            && (located.explicit
                || check_only
                || (!FILTER && !job.policy.needs_contact() && at_planar_level()));
        let trim = if trim_fixtures {
            self.trim_fixtures.clip(self.context, work, &mut located)?
        } else {
            fixtures::TrimResult::default()
        };
        let mut pieces = Pieces {
            trimmed: SelectionTrim::default(),
            info: work.info,
            passes: Vec::new(),
            samples: Vec::new(),
            curves: Vec::new(),
            guide_parameters: located.guide_parameters.as_ref().map(|_| Vec::new()),
            decisions: Vec::new(),
            policy_normals: Vec::new(),
            off_contact: Vec::new(),
            last_recovered: false,
            last_contact_guide: None,
            last_clearance_margin: f64::NEG_INFINITY,
            before: trim.before.or(work.split_before),
            min_length: self.selection_min_length(),
        };
        let orientation_certified =
            (located.tolerance.used(ToleranceStage::Orientation) - work.orientation_mm).max(0.0);
        let fixed_path = matches!(job.collision_response, super::CollisionResponse::Fail)
            && work.split_before.is_none()
            && work.split_after.is_none()
            && located.splits.iter().all(Option::is_none)
            && located.samples.first().is_some_and(|first| {
                located
                    .samples
                    .iter()
                    .all(|sample| sample.axis == first.axis)
            });
        let fixed_poses = fixed_path && located.explicit;
        let path_axis = located
            .samples
            .first()
            .map_or(Unit3::Z, |sample| sample.axis);
        let planar_guide = if fixed_path && check_only && !FILTER && !AVOID {
            self.planar_clearance.for_path(env, &located.samples)
        } else {
            None
        };
        let mut open_probes_clear = self.checker.open_probe_checker(path_axis);
        let mut unresolved_policy = None;
        let mut clearance_anchor: Option<PoseMargins> = None;
        // On open meshes the endpoint-margin shortcut is unavailable.
        // An unmodified fixed-axis sweep can prove both of its endpoint
        // poses using the same clearance and gouge limits.
        let certify_endpoints = check_only
            && !self.reuse_clearance_margins
            && !AVOID
            && located.access.is_none()
            && located
                .samples
                .windows(2)
                .all(|pair| pair[0].axis == pair[1].axis);
        let mut prefetched = guide
            .filter(|_| {
                planar_guide.is_none()
                    && check_only
                    && matches!(
                        job.collision_response,
                        CollisionResponse::Fail | CollisionResponse::Trim
                    )
                    && located.samples.len() >= 8
                    && (certify_endpoints || rayon::current_num_threads() > 1)
            })
            .map(|guide| self.prefetch_checks(&located, guide, certify_endpoints))
            .unwrap_or_default()
            .into_iter();
        let mut previous_index = None;
        let bounded = if fixed_poses && !FILTER && !AVOID {
            self.bound_explicit_path(&located.samples)?
        } else {
            Vec::new()
        };
        let mut cut_chords = (fixed_poses
            && located
                .samples
                .iter()
                .skip(1)
                .any(|sample| sample.kind == MoveKind::Link))
        .then(HashSet::new);
        let mut access = located.access.take();
        let mut ledger = Ledger::default();
        let mut last_located: Option<Point3> = None;
        let gouge_tolerance = env.tolerance.total();
        for (i, mut sample) in located.samples.into_iter().enumerate() {
            let prefetched = prefetched.next();
            let located_tip = sample.tip;
            let located_axis = sample.axis;
            let incoming_mm = last_located
                .replace(located_tip)
                .map_or(0.0, |previous| previous.distance(located_tip));
            let note = |action, blame, tilt_rad, lift_mm| Note {
                sample: i,
                action,
                blame,
                tip: located_tip,
                incoming_mm,
                tilt_rad,
                lift_mm,
            };
            env.cancellation.check(&job.op, Stage::Clearance)?;
            if let Some(reason) = i.checked_sub(1).and_then(|i| located.splits[i]) {
                pieces.split(reason);
            }
            if let Some(reason) = access.as_ref().and_then(|changes| changes.skipped[i]) {
                pieces.split(SplitReason::Accessibility { reason });
                continue;
            }
            let graph_changed = access.as_ref().is_some_and(|changes| changes.changed[i]);
            if !graph_changed
                && sample.kind == MoveKind::Link
                && sample.feed != Feed::Rapid
                && pieces.before.is_none()
                && !pieces.last_recovered
                && let Some(cuts) = &cut_chords
                && let Some(previous) = pieces.samples.last()
                && let Some(key) = fixed_cut_chord(previous, &sample)
                && cuts.contains(&key)
            {
                // The earlier unchanged cut checked both endpoints and this
                // entire fixed-axis line against the same scene. The linker
                // separately checks the remaining stock and execution order.
                pieces.retain_curve(None, sample.tip);
                pieces.samples.push(sample);
                pieces.off_contact.push(None);
                pieces.last_clearance_margin = f64::NEG_INFINITY;
                continue;
            }
            // A fixed-scene certificate says nothing about the machine.
            let certified = !graph_changed
                && bounded.get(i.max(1) - 1) == Some(&true)
                && self.machine_pose(&sample).is_none()
                && pieces
                    .samples
                    .last()
                    .is_none_or(|previous| self.machine_chord(previous, &sample).is_none());
            if certified {
                // A continuous certificate includes the endpoints. Retain
                // the input chords for the separate remaining-stock checks.
                if let Some(previous) = pieces.samples.last() {
                    if previous.tip == sample.tip {
                        continue;
                    }
                    if sample.kind.is_cutting()
                        && let Some(cuts) = &mut cut_chords
                        && let Some(key) = fixed_cut_chord(previous, &sample)
                    {
                        cuts.insert(key);
                    }
                    pieces.retain_curve(None, sample.tip);
                }
                pieces.samples.push(sample);
                pieces.off_contact.push(None);
                pieces.last_clearance_margin = f64::NEG_INFINITY;
                continue;
            }
            let guide_s = located.guide_parameters.as_ref().map(|s| s[i]);
            let incoming_s = i
                .checked_sub(1)
                .and_then(|j| located.guide_parameters.as_ref().map(|s| s[j]));
            if let (Some(guide), Some(s)) = (guide, guide_s)
                && let Some(intent) = &guide.intent
                && let Some(source) = guide
                    .field
                    .source_at(incoming_s.map_or(s, |a| a.midpoint(s)) - guide.original_start)
                && let Some(intent) = intent.get(source)
            {
                sample.kind = intent.kind.unwrap_or(work.info.kind);
                sample.feed = intent
                    .feed
                    .unwrap_or_else(|| job.feeds.for_kind(sample.kind));
            }
            // A locate miss leaves the tip at the search floor. Split before
            // clearance recovery so no cutting chord reaches that floor.
            if requires_contact && sample.tag.source.is_empty() {
                pieces.split(SplitReason::OffTarget);
                continue;
            }
            if AVOID
                && !located.explicit
                && sample.contact.is_some()
                && let [face] = sample.tag.source.as_slice()
                && self
                    .avoids
                    .is_some_and(|zones| zones.protects_contact(FaceId(*face)))
            {
                pieces.split(SplitReason::Avoid);
                continue;
            }
            let tip_only = FILTER && (check_only || (located.explicit && sample.contact.is_none()));
            if FILTER
                && let Some(reason) =
                    self.selection_reason(&sample, work.info.depth, tip_only, located.explicit)
            {
                pieces.split(reason);
                continue;
            }
            let previous_axis = pieces.samples.last().map(|previous| previous.axis);
            let mut normal = located.policy_normals.get(i).copied().flatten();
            let query = policy_point(work, job, guide_s, &sample, previous_axis, normal)?;
            let point = query.map(|(point, _)| point);
            let projection = query.map_or(GuideCast::ToolAxis, |(_, projection)| projection);
            let mut axis_request = None;
            let mut decision = None;
            if let Some(point) = point {
                // The saved witness was located with this very axis. Test the
                // emitted pose against that request, including at branch boundaries.
                let selected = select(
                    job,
                    env,
                    point.guide,
                    request(job, env, &point)?,
                    graph_changed.then_some(sample.axis),
                )?;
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
                if job.policy.needs_contact() && !job.policy.controls_contact(env.assembly.cutter())
                {
                    let certified = orientation_certified;
                    if certified + (residual + selected.exact_mm).max(work.orientation_mm) > share {
                        if locator.is_some()
                            && job.policy.needs_contact_normal()
                            && request.freedom == AxisFreedom::Flexible
                        {
                            if pieces.before != Some(SplitReason::PolicyDiscontinuity)
                                || !pieces.samples.is_empty()
                            {
                                stats::record(|work| work.policy_splits += 1);
                            }
                            pieces.split(SplitReason::PolicyDiscontinuity);
                            unresolved_policy.get_or_insert(point.guide);
                            continue;
                        }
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
            let from_parameter = pieces
                .guide_parameters
                .as_ref()
                .and_then(|s| s.last().copied());
            let incoming_curve = |previous: &PoseSample, sample: &PoseSample| {
                if check_only {
                    guide
                        .zip(guide_s)
                        .zip(from_parameter)
                        .and_then(|((guide, to), from)| {
                            chart_curve(guide, from, to, previous, sample)
                        })
                } else {
                    None
                }
            };
            // A planar proof for the complete fixed-axis chord also covers
            // its arriving pose. Keep the original fallback for any
            // changed axis, recovered state or undecidable chord.
            let guide_certified = !graph_changed
                && planar_guide.as_ref().is_some_and(|level| {
                    let previous = pieces.samples.last().unwrap_or(&sample);
                    if pieces.last_recovered
                        || previous.axis != path_axis
                        || sample.axis != path_axis
                    {
                        return false;
                    }
                    let curve = incoming_curve(previous, &sample).unwrap_or(Curve3::Line {
                        from: previous.tip,
                        to: sample.tip,
                    });
                    level.curve_clear(curve).is_some_and(|(midpoint, travel)| {
                        !level.has_open_boundary || open_probes_clear(midpoint, travel)
                    })
                });
            let (prefetched_pose, prefetched_sweep, pose_certified) = prefetched
                .map_or((None, None, false), |checks| {
                    (checks.pose, checks.sweep, checks.pose_certified)
                });
            let avoid = if AVOID {
                self.avoid_pose(&sample, Stage::Clearance)?
            } else {
                None
            };
            if avoid.is_some_and(|hit| hit.trim_pass) {
                pieces.split(SplitReason::Avoid);
                continue;
            }
            let mut lift = None;
            let mut recovered = false;
            let mut incoming_contact = None;
            let (mut clearance_margin, report) =
                if guide_certified || (pose_certified && !graph_changed) {
                    // The planar proof supplies no endpoint margin for another chord.
                    (f64::NEG_INFINITY, None)
                } else {
                    match clearance_anchor
                        .filter(|_| avoid.is_none())
                        .and_then(|anchor| anchor.clear_at(pose(&sample), env))
                    {
                        Some(margin) => (margin, None),
                        None => {
                            let report = if let Some((result, work)) = prefetched_pose {
                                stats::record(|total| total.merge(work));
                                result?
                            } else {
                                self.pose_report(&sample, Stage::Clearance)?
                            };
                            if self.reuse_clearance_margins && self.pose_clear(&report) {
                                clearance_anchor = Some(PoseMargins {
                                    pose: pose(&sample),
                                    clearance: report.clearance.lower_bound,
                                    gouge: report.gouge.lower_bound,
                                });
                            }
                            (report.clearance.lower_bound, Some(report))
                        }
                    }
                };
            let machine = self.machine_pose(&sample);
            let report = match report {
                None if machine.is_some() => Some(self.pose_report(&sample, Stage::Clearance)?),
                report => report,
            };
            if let Some(report) = report.as_ref().filter(|report| {
                let witnessed = report.clearance.min_margin < 0.0
                    || report.gouge.min_distance < -gouge_tolerance
                    || machine.is_some();
                let defer = self.preview_cuts
                    && sample.kind.is_cutting()
                    && witnessed
                    && machine.as_ref().is_none_or(confirmed_body_collision);
                avoid.is_some() || !defer && (machine.is_some() || !self.pose_clear(report))
            }) {
                // A pose between two contact gaps cannot contribute a
                // cutting chord. Ignore setup fixture blockage there.
                if trim_fixtures
                    && avoid.is_none()
                    && machine.is_none()
                    && i.checked_sub(1).is_none_or(|j| located.splits[j].is_some())
                    && located.splits.get(i).is_none_or(Option::is_some)
                    && report.gouge.lower_bound >= -env.tolerance.total()
                    && report.clearance.per_obstacle.iter().all(|body| {
                        body.obstacle_kind == ObstacleKind::Fixture || body.lower_bound >= 0.0
                    })
                {
                    continue;
                }
                let reason = if avoid.is_some() {
                    SplitReason::Avoid
                } else {
                    SplitReason::PoseCollision
                };
                if let Some(outcome) = self.recover(Recovery {
                    pass_id: work.info.id,
                    avoid,
                    machine: machine.as_ref(),
                    accept: &|candidate| {
                        !FILTER
                            || self
                                .selection_reason(
                                    candidate,
                                    work.info.depth,
                                    tip_only,
                                    located.explicit,
                                )
                                .is_none()
                    },
                    locator,
                    sample: &sample,
                    point,
                    projection,
                    request: axis_request,
                    decision,
                    previous: pieces.samples.last().map(|sample| Previous {
                        sample,
                        contact_guide: pieces.last_contact_guide,
                    }),
                    report,
                })? {
                    sample = outcome.sample;
                    normal = outcome.policy_normal;
                    decision = outcome.decision;
                    lift = outcome.lift;
                    incoming_contact = outcome.incoming_contact;
                    if outcome.split_before {
                        pieces.split(if reason == SplitReason::Avoid {
                            reason
                        } else {
                            SplitReason::SweepCollision
                        });
                    }
                    explicit_projection_rad =
                        explicit_projection_rad.max(outcome.machine_error_rad);
                    recovered = true;
                    clearance_margin = f64::NEG_INFINITY;
                    ledger.note(
                        work.info.id,
                        note(
                            if lift.is_some() {
                                AvoidanceAction::Lifted
                            } else {
                                AvoidanceAction::Tilted
                            },
                            Blame::at_pose(
                                avoid.is_some(),
                                report,
                                machine.as_ref(),
                                gouge_tolerance,
                            ),
                            located_axis.angle_to(&sample.axis),
                            lift.unwrap_or(0.0),
                        ),
                    );
                } else {
                    ledger.note(
                        work.info.id,
                        note(
                            AvoidanceAction::Trimmed,
                            Blame::at_pose(
                                avoid.is_some(),
                                report,
                                machine.as_ref(),
                                gouge_tolerance,
                            ),
                            0.0,
                            0.0,
                        ),
                    );
                    pieces.split(reason);
                    continue;
                }
            }
            if let (Some(access), Some(options), Some(point), Some(previous), Some(from)) = (
                &mut access,
                job.policy.accessible_options(),
                point,
                pieces.samples.last(),
                pieces
                    .guide_parameters
                    .as_ref()
                    .and_then(|s| s.last().copied()),
            ) && !options.can_turn(
                previous.axis,
                sample.axis,
                point.guide_parameter - from,
                previous.tip.distance(sample.tip),
            ) {
                pieces.split(access.refuse_edge(
                    work.info.id,
                    i,
                    point,
                    AccessRefusalReason::RateLimit,
                ));
            }
            if let Some(previous) = pieces.samples.last() {
                let modified = recovered || graph_changed || pieces.last_recovered;
                let curve = incoming_curve(previous, &sample);
                if curve.is_none() && previous.tip == sample.tip && previous.axis == sample.axis {
                    continue;
                }
                let chord;
                let circular;
                let motion: &dyn PoseCurve = if let Some(curve) = curve {
                    circular = FixedAxisCurve::new(curve, sample.axis);
                    &circular
                } else {
                    chord = linear_move(job, env, Stage::Clearance, pose(previous), pose(&sample))?;
                    &chord
                };
                let clearance_certified =
                    if !guide_certified && self.reuse_clearance_margins && !modified {
                        stats::record(|work| work.bounded_path_checks += 1);
                        endpoint_clearance(
                            pieces.last_clearance_margin,
                            clearance_margin,
                            motion.displacement_bound(0.0, 1.0),
                            self.context.sweep.required_margin,
                        )
                    } else {
                        false
                    };
                // A prefetched result includes the clearance check for the
                // original chord. Reuse it only when that check is needed.
                let adjacent = previous_index == i.checked_sub(1) && !modified;
                let certified = adjacent && located.certified_chords.binary_search(&i).is_ok();
                let blocked = if guide_certified && !modified {
                    stats::record(|work| work.planar_path_chords += 1);
                    None
                } else if certified {
                    None
                } else if !clearance_certified
                    && adjacent
                    && let Some((result, work)) = prefetched_sweep
                {
                    stats::record(|total| total.merge(work));
                    result?
                } else {
                    self.check_sweep(
                        motion,
                        previous,
                        &sample,
                        modified,
                        located.explicit || check_only,
                        clearance_certified,
                    )?
                };
                let avoid = if AVOID {
                    self.avoid_sweep(motion, Stage::Clearance)?
                } else {
                    None
                };
                let machine_chord = if blocked.is_none() && avoid.is_none() {
                    self.machine_chord(previous, &sample)
                } else {
                    None
                };
                // The preview checks fixed and machine collisions on the
                // emitted cutting curves, after linking and reordering.
                let preview_cut = self.preview_cuts && sample.kind.is_cutting();
                if let Some(hit) =
                    machine_chord.filter(|hit| !preview_cut || !confirmed_body_collision(hit))
                {
                    if let (Some(access), Some(point)) = (&mut access, point) {
                        pieces.split(access.refuse_edge(
                            work.info.id,
                            i,
                            point,
                            AccessRefusalReason::NoAccess,
                        ));
                    } else {
                        let blame = Blame::machine(&hit);
                        super::collision::machine_collision(job, hit)?;
                        ledger.note(
                            work.info.id,
                            note(AvoidanceAction::Trimmed, blame, 0.0, 0.0),
                        );
                        pieces.split(SplitReason::SweepCollision);
                    }
                } else if let Some(hit) = avoid {
                    if !hit.trim_pass && !super::collision::trims(job) {
                        return Err(hit.error(job, Stage::Clearance, Some(work.info.id)));
                    }
                    pieces.split(SplitReason::Avoid);
                } else if let Some(s) = blocked.filter(|_| !preview_cut) {
                    if let (Some(access), Some(point)) = (&mut access, point) {
                        pieces.split(access.refuse_edge(
                            work.info.id,
                            i,
                            point,
                            AccessRefusalReason::NoAccess,
                        ));
                    } else {
                        collision(
                            job,
                            motion.pose(s).tip,
                            "A cutting chord could not be certified clear.",
                        )?;
                        ledger.note(
                            work.info.id,
                            note(AvoidanceAction::Trimmed, Blame::default(), 0.0, 0.0),
                        );
                        pieces.split(SplitReason::SweepCollision);
                    }
                } else if FILTER
                    && !certified
                    && let Some(reason) = self.selection_chord(
                        motion,
                        work.info.depth,
                        tip_only && previous.contact.is_none(),
                    )
                {
                    pieces.split(reason);
                } else if let Some(bound) = incoming_contact {
                    located.tolerance.merge(&bound);
                } else if (pieces.last_recovered || graph_changed)
                    && !recovered
                    && let (Some(locator), Some(prior), Some(point)) =
                        (locator, pieces.last_contact_guide, point)
                {
                    let bound = self.recheck_contact_chord(
                        locator,
                        [
                            prior,
                            contact_floor(job, env, &point, sample.axis, projection)?,
                        ],
                        [previous, &sample],
                        Stage::Clearance,
                    )?;
                    if let Some(bound) = bound {
                        located.tolerance.merge(&bound);
                    } else {
                        if let Some(access) = &mut access {
                            pieces.split(access.refuse_edge(
                                work.info.id,
                                i,
                                point,
                                AccessRefusalReason::NoAccess,
                            ));
                        } else {
                            collision(
                                job,
                                motion.pose(0.5).tip,
                                "The outgoing tilted cutting chord exceeds or could not certify the contact allowance.",
                            )?;
                            ledger.note(
                                work.info.id,
                                note(AvoidanceAction::Trimmed, Blame::default(), 0.0, 0.0),
                            );
                            pieces.split(SplitReason::SweepCollision);
                        }
                    }
                } else if sample.kind.is_cutting()
                    && !modified
                    && curve.is_none()
                    && pieces.before.is_none()
                    && let Some(cuts) = &mut cut_chords
                    && let Some(key) = fixed_cut_chord(previous, &sample)
                {
                    cuts.insert(key);
                }
                pieces.retain_curve(curve, sample.tip);
            }
            let contact_guide = query
                .filter(|_| lift.is_none())
                .map(|(point, projection)| contact_floor(job, env, &point, sample.axis, projection))
                .transpose()?;
            pieces.samples.push(sample);
            previous_index = Some(i);
            if self.keep_policy_normals && !located.policy_normals.is_empty() {
                pieces.policy_normals.push(normal);
            }
            if let Some(decision) = decision {
                pieces.decisions.push(decision);
            }
            pieces.off_contact.push(lift);
            pieces.last_recovered = recovered || graph_changed;
            pieces.last_clearance_margin = clearance_margin;
            pieces.last_contact_guide = contact_guide;
            if let (Some(piece), Some(original)) =
                (&mut pieces.guide_parameters, &located.guide_parameters)
            {
                piece.push(original[i]);
            }
        }
        pieces.finish(trim.after.or(work.split_after));
        if pieces.passes.is_empty()
            && let Some(at) = unresolved_policy
        {
            return Err(orientation_budget_error(job, at));
        }
        Ok(Checked {
            trimmed: pieces.trimmed,
            passes: pieces.passes,
            tolerance: located.tolerance,
            explicit_projection_rad,
            fixture_leftovers: trim.leftovers,
            avoidance: ledger.finish(),
            trim_fixtures_after_selection: false,
            access_refusals: access.map_or_else(Vec::new, |mut changes| {
                changes.refusals.sort_by_key(|refusal| refusal.sample);
                changes.refusals
            }),
        })
    }

    fn prefetched_pose(
        &self,
        sample: &PoseSample,
        report: Result<PoseReport, chipwise_contact::ContactError>,
        measure: bool,
    ) -> (Result<PoseReport, PlanError>, PlanWork) {
        (
            report.map_err(|error| {
                PlanError::contact(
                    &self.context.job.op,
                    Stage::Clearance,
                    Some(sample.tip),
                    error,
                )
            }),
            PlanWork {
                pose_clearance_checks: usize::from(measure),
                pose_gouge_checks: usize::from(measure),
                ..PlanWork::default()
            },
        )
    }

    // Fail and Trim preserve each accepted pose. Selection and avoid
    // predicates still run in order. Consume cached chords only when both
    // poses are adjacent in the current piece after trimming.
    fn prefetch_checks(
        &self,
        located: &Located,
        guide: &WorkGuide,
        certify_endpoints: bool,
    ) -> Vec<PrefetchedChecks> {
        let ResolveCtx { job, env, sweep } = self.context;
        let parameters = located.guide_parameters.as_deref().unwrap_or_default();
        let measure = stats::enabled();
        const PACKET: usize = 16;
        let canceled = || env.cancellation.check(&job.op, Stage::Clearance).is_err();
        let mut results: Vec<_> = located
            .samples
            .iter()
            .map(|_| PrefetchedChecks {
                pose: None,
                pose_certified: false,
                sweep: None,
            })
            .collect();
        let mut poses = Vec::with_capacity(PACKET);
        let mut prefetch_poses = |results: &mut [PrefetchedChecks]| {
            let mut indices = Vec::with_capacity(PACKET);
            for (packet, checks) in results.chunks_mut(PACKET).enumerate() {
                if canceled() {
                    return false;
                }
                poses.clear();
                indices.clear();
                for (i, check) in checks.iter().enumerate() {
                    if !check.pose_certified {
                        indices.push(i);
                        poses.push(pose(&located.samples[packet * PACKET + i]));
                    }
                }
                for (&i, report) in indices.iter().zip(self.checker.pose_report_batch(&poses)) {
                    checks[i].pose = Some(self.prefetched_pose(
                        &located.samples[packet * PACKET + i],
                        report,
                        measure,
                    ));
                }
            }
            true
        };
        if !certify_endpoints && !prefetch_poses(&mut results) {
            return Vec::new();
        }
        let mut pending = Vec::new();
        for (i, to) in located.samples.iter().enumerate().skip(1) {
            let prior = i - 1;
            if located.certified_chords.binary_search(&i).is_ok() {
                if certify_endpoints {
                    results[prior].pose_certified = true;
                    results[i].pose_certified = true;
                }
                continue;
            }
            results[i].sweep = (|| {
                if canceled()
                    || located.splits[prior].is_some()
                    || results[i].pose.as_ref().is_some_and(|(report, _)| {
                        !report.as_ref().is_ok_and(|report| self.pose_clear(report))
                    })
                {
                    return None;
                }
                let from = &located.samples[prior];
                let curve = parameters
                    .get(prior)
                    .zip(parameters.get(i))
                    .and_then(|(&a, &b)| chart_curve(guide, a, b, from, to));
                if curve.is_none() && from.tip == to.tip && from.axis == to.axis {
                    return None;
                }
                let motion = match curve {
                    Some(curve) => KnownMotion::Fixed(FixedAxisCurve::new(curve, to.axis)),
                    None => match linear_move(job, env, Stage::Clearance, pose(from), pose(to)) {
                        Ok(motion) => KnownMotion::Linear(motion),
                        Err(error) => return Some((Err(error), PlanWork::default())),
                    },
                };
                if self
                    .checker
                    .sweep_bounds_clear(motion.curve(), env.tolerance.total())
                {
                    return Some((
                        Ok(None),
                        PlanWork {
                            bounded_path_checks: usize::from(measure),
                            ..PlanWork::default()
                        },
                    ));
                }
                pending.push((i, motion));
                None
            })();
        }
        for packet in pending.chunks(PACKET) {
            if canceled() {
                return Vec::new();
            }
            let curves: Vec<_> = packet.iter().map(|(_, motion)| motion.curve()).collect();
            // Match check_sweep: record evaluations from completed queries,
            // and check cutting gouge only once assembly clearance succeeds.
            let checked = scene_sweeps(
                env.scene,
                env.assembly,
                &curves,
                sweep,
                env.tolerance.total(),
            );
            for (&(i, _), (result, work)) in packet.iter().zip(checked) {
                if certify_endpoints && matches!(result, Ok(None)) {
                    results[i - 1].pose_certified = true;
                    results[i].pose_certified = true;
                }
                let error = |error| {
                    PlanError::contact(
                        &job.op,
                        Stage::Clearance,
                        Some(located.samples[i].tip),
                        error,
                    )
                };
                results[i].sweep = Some((
                    result
                        .map(|block| block.map(|b| b.parameter()))
                        .map_err(error),
                    if measure { work } else { PlanWork::default() },
                ));
            }
        }
        if certify_endpoints && !prefetch_poses(&mut results) {
            return Vec::new();
        }
        results
    }

    fn check_sweep(
        &self,
        motion: &dyn PoseCurve,
        from: &PoseSample,
        to: &PoseSample,
        modified: bool,
        check_gouge: bool,
        clearance_certified: bool,
    ) -> Result<Option<f64>, PlanError> {
        let ResolveCtx { job, env, sweep } = self.context;
        if clearance_certified && !check_gouge {
            return Ok(None);
        }
        if !modified
            && self
                .checker
                .sweep_bounds_clear(motion, env.tolerance.total())
        {
            stats::record(|work| work.bounded_path_checks += 1);
            return Ok(None);
        }
        let error = |err| PlanError::contact(&job.op, Stage::Clearance, Some(to.tip), err);
        if !clearance_certified {
            let report = swept_clearance(env.scene, env.assembly, motion, sweep).map_err(error)?;
            stats::sweep_evaluations(report.evaluations);
            if let Some(at) = bad_parameter(report.status) {
                return Ok(Some(at));
            }
        }
        if modified && !chord_admissible(env, from.axis, to.axis) {
            return Ok(Some(0.5));
        }
        if check_gouge || modified {
            let report = swept_gouge(
                env.scene,
                env.assembly,
                motion,
                SweepOptions {
                    tolerance: env.tolerance.total(),
                    ..sweep
                },
            )
            .map_err(error)?;
            stats::sweep_evaluations(report.evaluations);
            return Ok(bad_parameter(report.status));
        }
        Ok(None)
    }

    pub(super) fn pose_report(
        &self,
        sample: &PoseSample,
        stage: Stage,
    ) -> Result<PoseReport, PlanError> {
        stats::record(|work| {
            work.pose_clearance_checks += 1;
            work.pose_gouge_checks += 1;
        });
        self.checker
            .pose_report(sample.tip, sample.axis)
            .map_err(|error| {
                PlanError::contact(&self.context.job.op, stage, Some(sample.tip), error)
            })
    }

    /// Whether a boundary point proves that [Self::pose_report] at this sample
    /// fails [Self::pose_clear], without reading the report. A miss proves
    /// nothing. Counted as the pose check it stands in for.
    pub(super) fn proves_blocked(&self, sample: &PoseSample) -> bool {
        let blocked = self
            .checker
            .proves_blocked(pose(sample), self.context.env.tolerance.total());
        if blocked {
            stats::record(|work| {
                work.pose_clearance_checks += 1;
                work.pose_gouge_checks += 1;
            });
        }
        blocked
    }

    /// The machine's finding at a sample, when the environment models it.
    pub(super) fn machine_pose(&self, sample: &PoseSample) -> Option<PoseHit> {
        let obstacles = self.context.env.pose_obstacles?;
        stats::record(|work| work.machine_pose_checks += 1);
        obstacles.pose_hit(sample.tip, sample.axis)
    }

    /// The machine's finding on the chord between two samples.
    pub(super) fn machine_chord(&self, from: &PoseSample, to: &PoseSample) -> Option<PoseHit> {
        let obstacles = self.context.env.pose_obstacles?;
        stats::record(|work| work.machine_chord_checks += 1);
        obstacles.motion_hit(pose(from), pose(to))
    }

    pub(super) fn pose_clear(&self, report: &PoseReport) -> bool {
        report.clearance.ok && report.gouge.lower_bound >= -self.context.env.tolerance.total()
    }

    pub(super) fn try_relocate(
        &self,
        sample: &PoseSample,
        point: &PassPoint,
        axis: Unit3,
        locator: Option<&Locator<'_>>,
        projection: GuideCast,
    ) -> Result<Option<(PoseSample, Option<Unit3>)>, PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        if matches!(projection, GuideCast::CheckOnly) {
            let mut updated = sample.clone();
            updated.axis = axis;
            return Ok(Some((updated, None)));
        }
        let Some(locator) = locator else {
            return Ok(None);
        };
        let Ok((guide, projection)) = contact_floor(job, env, point, axis, projection) else {
            return Ok(None);
        };
        let contact = match cast(job, env, locator, guide, axis, projection) {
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
        if !valid_contact(job, env, locator, axis, &contact) {
            return Ok(None);
        }
        let mut updated = sample.clone();
        updated.tip = contact.tip;
        updated.axis = axis;
        updated.contact = witness(&contact);
        updated.tag.source = contact
            .triangle
            .and_then(|tri| env.part.face_of().get(tri as usize))
            .map_or_else(Vec::new, |id| vec![id.0]);
        Ok(Some((updated, self.normals.at(env.part, axis, &contact))))
    }

    pub(super) fn changed_chord_gouge_bound(
        &self,
        from: &PoseSample,
        to: &PoseSample,
        stage: Stage,
        gouge_tol: f64,
    ) -> Result<Option<f64>, PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        // Projection is not closed under slerp for general travel bounds.
        // Apply the same interior orientation probes used on explicit poses.
        if !chord_admissible(env, from.axis, to.axis) {
            return Ok(None);
        }
        let motion = linear_move(job, env, stage, pose(from), pose(to))?;
        self.motion_gouge_bound(&motion, stage, gouge_tol)
    }

    fn motion_gouge_bound(
        &self,
        motion: &dyn PoseCurve,
        stage: Stage,
        gouge_tol: f64,
    ) -> Result<Option<f64>, PlanError> {
        let ResolveCtx { job, env, sweep } = self.context;
        let error = |err| PlanError::contact(&job.op, stage, Some(motion.pose(1.0).tip), err);
        let collision = swept_clearance(env.scene, env.assembly, motion, sweep).map_err(error)?;
        stats::sweep_evaluations(collision.evaluations);
        if !matches!(collision.status, SweepStatus::Clear)
            || (self.avoids.is_some() && self.avoid_sweep(motion, stage)?.is_some())
        {
            return Ok(None);
        }
        let gouge = swept_gouge(
            env.scene,
            env.assembly,
            motion,
            SweepOptions {
                tolerance: gouge_tol,
                ..sweep
            },
        )
        .map_err(error)?;
        stats::sweep_evaluations(gouge.evaluations);
        // The sweep reports its lower bound after adding the permitted
        // penetration. Undo that offset to charge the certified depth.
        Ok(matches!(gouge.status, SweepStatus::Clear)
            .then(|| (gouge_tol - gouge.lower_bound).max(0.0)))
    }

    pub(super) fn recheck_contact_chord(
        &self,
        locator: &Locator<'_>,
        guide_points: [(Point3, GuideCast); 2],
        samples: [&PoseSample; 2],
        stage: Stage,
    ) -> Result<Option<ToleranceUse>, PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        let [from, to] = samples;
        let [(a, d0), (b, d1)] = guide_points;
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
        let directions;
        let projection = match (d0, d1) {
            (GuideCast::Direction(a), GuideCast::Direction(b)) if a == b => {
                GuideProjection::Fixed(a)
            }
            (GuideCast::Direction(a), GuideCast::Direction(b)) => {
                directions = [a, b];
                GuideProjection::PerVertex(&directions)
            }
            _ => GuideProjection::ToolAxis,
        };
        let controls_contact = job.policy.controls_contact(env.assembly.cutter());
        let guide_query = Guide {
            path: &guide,
            axes: GuideAxes::PerVertex(&axes),
            projection,
            t_min: 0.0,
            t_max: top
                + job.clearance_margin
                + job.allowance
                + if controls_contact {
                    env.assembly.reach()
                } else {
                    0.0
                },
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
            let adapted =
                match sample_guide(locator, &guide_query, &options, &budget, &env.cancellation) {
                    Ok(path) => path,
                    Err(
                        chipwise_contact::ContactError::Precision { .. }
                        | chipwise_contact::ContactError::StartInCollision { .. },
                    ) => return Ok(None),
                    Err(error) => return Err(PlanError::contact(&job.op, stage, Some(a), error)),
                };
            if controls_contact
                && adapted
                    .samples
                    .iter()
                    .any(|sample| !valid_contact(job, env, locator, sample.axis, &sample.contact))
            {
                return Ok(None);
            }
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
        piece: &mut CheckedPass,
        locator: Option<&Locator<'_>>,
        options: SmoothingOptions,
        tolerance: &mut ToleranceUse,
    ) -> Result<(), PlanError> {
        match (self.has_filters, self.avoids.is_some()) {
            (false, false) => {
                self.smooth_piece::<false, false>(work, piece, locator, options, tolerance)
            }
            (true, false) => {
                self.smooth_piece::<true, false>(work, piece, locator, options, tolerance)
            }
            (false, true) => {
                self.smooth_piece::<false, true>(work, piece, locator, options, tolerance)
            }
            (true, true) => {
                self.smooth_piece::<true, true>(work, piece, locator, options, tolerance)
            }
        }
    }

    fn smooth_piece<const FILTER: bool, const AVOID: bool>(
        &self,
        work: &WorkPass,
        checked: &mut CheckedPass,
        locator: Option<&Locator<'_>>,
        options: SmoothingOptions,
        tolerance: &mut ToleranceUse,
    ) -> Result<(), PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        let CheckedPass {
            pass: piece,
            policy_normals,
        } = checked;
        let Some(parameters) = &piece.guide_parameters else {
            return options.validate(&piece.samples, job, env);
        };
        let graph = job.policy.accessible_options().filter(|_| {
            piece.axis_decisions.iter().any(|axis| {
                axis.binding == crate::axis::AxisPriority::CollisionAvoidance
                    && axis.collision_obstacle.is_none()
            })
        });
        let options = if let Some(graph) = graph {
            SmoothingOptions {
                max_turn_per_mm: options.max_turn_per_mm.min(graph.max_turn_per_mm),
            }
        } else {
            options
        };
        let locator = locator.filter(|_| !matches!(&work.geometry, WorkGeometry::Guide(guide) if guide.projection == Projection::CheckOnly));
        let points = parameters
            .iter()
            .zip(&piece.samples)
            .enumerate()
            .map(|(i, (&s, sample))| {
                let previous_axis = i.checked_sub(1).map(|before| piece.samples[before].axis);
                policy_point(
                    work,
                    job,
                    Some(s),
                    sample,
                    previous_axis,
                    policy_normals.get(i).copied().flatten(),
                )
            })
            .collect::<Result<Option<Vec<_>>, _>>()?;
        let Some(points) = points else {
            return options.validate(&piece.samples, job, env);
        };
        let pinned = points
            .iter()
            .enumerate()
            .map(|(i, (point, _))| {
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
        let pose_gouge_numeric = locator.map_or(POSE_GOUGE_RESOLUTION_MM, |locator| {
            locator.numerical_tolerance().max(POSE_GOUGE_RESOLUTION_MM)
        });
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
            stats::record(|work| {
                work.pose_clearance_checks += 1;
                work.pose_gouge_checks += 1;
            });
            comparison
                .pose_report(sample.tip, sample.axis)
                .map_err(|error| {
                    PlanError::contact(&job.op, Stage::Smoothing, Some(sample.tip), error)
                })
        };
        let pose_depth = |sample: &PoseSample| {
            stats::record(|work| work.pose_gouge_checks += 1);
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
                let Some((sample, _)) =
                    self.try_relocate(&baseline[i], &points[i].0, axis, locator, points[i].1)?
                else {
                    return Ok(None);
                };
                if sample.contact.is_some() != baseline[i].contact.is_some() {
                    return Ok(None);
                }
                if graph.is_some_and(|graph| {
                    let normal = sample
                        .contact
                        .as_ref()
                        .map_or(points[i].0.chart_normal, |contact| contact.normal);
                    normal.angle_to(&sample.axis) > graph.map.max_angle
                }) {
                    return Ok(None);
                }
                if (FILTER
                    && self
                        .selection_reason(
                            &sample,
                            work.info.depth,
                            matches!(points[i].1, GuideCast::CheckOnly),
                            false,
                        )
                        .is_some())
                    || (AVOID && self.avoid_pose(&sample, Stage::Smoothing)?.is_some())
                {
                    return Ok(None);
                }
                Ok(Some(sample))
            },
            (
                |i, sample| {
                    let report = compare_pose(sample)?;
                    if !self.pose_clear(&report) || self.machine_pose(sample).is_some() {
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
                    if graph.is_some_and(|graph| {
                        !graph.can_turn(
                            from.axis,
                            to.axis,
                            parameters[i + 1] - parameters[i],
                            from.tip.distance(to.tip),
                        )
                    }) {
                        return Ok(None);
                    }
                    let check_only = matches!(points[i].1, GuideCast::CheckOnly);
                    // Contact has a hard stage cap. Using the share also
                    // prevents any increase beyond that share on a changed chord.
                    let bound = if let Some(&curve) = piece.curves.get(i)
                        && !matches!(curve, Curve3::Line { .. })
                        && from.axis == to.axis
                    {
                        let motion = FixedAxisCurve::new(curve, from.axis);
                        if FILTER
                            && self
                                .selection_chord(&motion, work.info.depth, check_only)
                                .is_some()
                        {
                            return Ok(None);
                        }
                        self.motion_gouge_bound(&motion, Stage::Smoothing, contact_share)?
                    } else {
                        if FILTER && self.selects_tip_motion(work.info.depth, check_only) {
                            let motion =
                                linear_move(job, env, Stage::Smoothing, pose(from), pose(to))?;
                            if self
                                .selection_chord(&motion, work.info.depth, check_only)
                                .is_some()
                            {
                                return Ok(None);
                            }
                        }
                        self.changed_chord_gouge_bound(from, to, Stage::Smoothing, contact_share)?
                    };
                    let Some(gouge_bound) = bound else {
                        return Ok(None);
                    };
                    // Lift intentionally leaves stock. Its checked chord has
                    // no intended contact locus to approximate.
                    let mut bound = ToleranceUse::default();
                    let lifted = piece
                        .off_contact
                        .get(i..=i + 1)
                        .is_some_and(|pair| pair.iter().any(Option::is_some));
                    if !lifted && let Some(locator) = locator {
                        let Some(contact_bound) = self.recheck_contact_chord(
                            locator,
                            [
                                contact_floor(job, env, &points[i].0, from.axis, points[i].1)?,
                                contact_floor(
                                    job,
                                    env,
                                    &points[i + 1].0,
                                    to.axis,
                                    points[i + 1].1,
                                )?,
                            ],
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
        for (i, curve) in piece.curves.iter_mut().enumerate() {
            let from = &piece.samples[i];
            let to = &piece.samples[i + 1];
            if from.axis != to.axis || matches!(curve, Curve3::Line { .. }) {
                *curve = Curve3::Line {
                    from: from.tip,
                    to: to.tip,
                };
            }
        }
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

fn fixed_cut_chord(from: &PoseSample, to: &PoseSample) -> Option<[[u64; 3]; 2]> {
    if from.axis != to.axis || from.tip == to.tip || to.tag.compensation != CompensationSide::Off {
        return None;
    }
    let mut ends = [from.tip, to.tip].map(|p| p.to_array().map(f64::to_bits));
    ends.sort_unstable();
    Some(ends)
}

fn policy_point(
    work: &WorkPass,
    job: &OpInput<'_>,
    s: Option<f64>,
    sample: &PoseSample,
    previous_axis: Option<Unit3>,
    policy_normal: Option<Unit3>,
) -> Result<Option<(PassPoint, GuideCast)>, PlanError> {
    let (WorkGeometry::Guide(guide), Some(s)) = (&work.geometry, s) else {
        return Ok(None);
    };
    let (mut point, projection) = guide.field.at(job, s - guide.original_start)?;
    // Keep the reported arc length bit-for-bit, including at split boundaries.
    point.guide_parameter = s;
    point.previous_axis = previous_axis;
    point.tip = Some(sample.tip);
    point.contact_normal = policy_normal;
    Ok(Some((point, projection)))
}

fn guide_parameters(guide: &WorkGuide, job: &OpInput<'_>) -> Result<Vec<f64>, PlanError> {
    (0..guide.path.points().len())
        .map(|i| {
            guide
                .path
                .param_of_vertex(i)
                .map(|s| guide.original_start + s)
                .map_err(|err| {
                    PlanError::new(
                        &job.op,
                        Stage::Chart,
                        Some(guide.path.points()[i]),
                        PlanErrorKind::ToleranceNotAchievable,
                        err.to_string(),
                    )
                })
        })
        .collect()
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

fn endpoint_clearance(a: f64, b: f64, travel: f64, required_margin: f64) -> bool {
    // A closed obstacle's signed clearance can decrease by at most the
    // assembly's material-point travel. Combine the two one-sided bounds
    // in the same way as the adaptive sweep.
    if !travel.is_finite() || a.is_nan() || b.is_nan() {
        return false;
    }
    if a == f64::INFINITY || b == f64::INFINITY {
        return true;
    }
    let one_sided = a.max(b) - travel;
    let bound = one_sided.max(a.midpoint(b) - travel / 2.0);
    let pad = 16.0 * f64::EPSILON * a.abs().max(b.abs()).min(f64::MAX).max(travel);
    bound - pad >= required_margin
}

#[derive(Clone, Copy)]
struct PoseMargins {
    pose: ToolPose,
    clearance: f64,
    gouge: f64,
}

impl PoseMargins {
    fn clear_at(self, pose: ToolPose, env: &PlanEnv<'_>) -> Option<f64> {
        let motion = LinearMove::new(self.pose, pose, env.assembly).ok()?;
        let travel = motion.displacement_bound(0.0, 1.0);
        let lower = |margin: f64| {
            let pad = 16.0 * f64::EPSILON * margin.abs().min(f64::MAX).max(travel);
            margin - travel - pad
        };
        let clearance = lower(self.clearance);
        (clearance >= 0.0 && lower(self.gouge) >= -env.tolerance.total()).then_some(clearance)
    }
}

fn valid_contact(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    locator: &Locator<'_>,
    axis: Unit3,
    contact: &LocateContact,
) -> bool {
    let cutter = env.assembly.cutter();
    if !job.policy.controls_contact(cutter) {
        return true;
    }
    let Some(normal) = contact.tool_normal else {
        return false;
    };
    if !contact.touched || contact.role != SegmentRole::Cutting {
        return false;
    }
    let offset = contact.cc_point - contact.tip - job.allowance * normal.get();
    let z = offset.dot(axis.get());
    let r = (offset - z * axis.get()).length();
    job.policy.permits_contact(
        cutter,
        ProfilePoint::new(r, z),
        2.0 * locator.numerical_tolerance(),
    )
}

fn witness(contact: &LocateContact) -> Option<Contact> {
    contact.cc_normal.map(|normal| Contact {
        point: contact.cc_point,
        normal,
    })
}

struct Pieces {
    trimmed: SelectionTrim,
    info: PassInfo,
    passes: Vec<CheckedPass>,
    samples: Vec<PoseSample>,
    curves: Vec<Curve3>,
    guide_parameters: Option<Vec<f64>>,
    decisions: Vec<AxisDecision>,
    policy_normals: Vec<Option<Unit3>>,
    off_contact: Vec<Option<f64>>,
    last_recovered: bool,
    last_contact_guide: Option<(Point3, GuideCast)>,
    last_clearance_margin: f64,
    before: Option<SplitReason>,
    min_length: f64,
}

impl Pieces {
    fn retain_curve(&mut self, curve: Option<Curve3>, tip: Point3) {
        let Some(previous) = self.samples.last() else {
            return;
        };
        if let Some(curve) = curve {
            if self.curves.is_empty() {
                self.curves
                    .extend(self.samples.windows(2).map(|pair| Curve3::Line {
                        from: pair[0].tip,
                        to: pair[1].tip,
                    }));
            }
            self.curves.push(curve);
        } else if !self.curves.is_empty() {
            self.curves.push(Curve3::Line {
                from: previous.tip,
                to: tip,
            });
        }
    }

    fn split(&mut self, reason: SplitReason) {
        match reason {
            SplitReason::OutsideContainment => self.trimmed.boundary += 1,
            SplitReason::Avoid => self.trimmed.avoid += 1,
            SplitReason::OffTarget => self.trimmed.faces += 1,
            SplitReason::HeightLimit => self.trimmed.height += 1,
            SplitReason::SlopeLimit => self.trimmed.slope += 1,
            _ => {}
        }
        self.finish(Some(reason));
        self.before = Some(reason);
    }

    fn finish(&mut self, after: Option<SplitReason>) {
        let samples = std::mem::take(&mut self.samples);
        let curves = std::mem::take(&mut self.curves);
        let guide_parameters = self.guide_parameters.as_mut().map(std::mem::take);
        let axis_decisions = std::mem::take(&mut self.decisions);
        let policy_normals = std::mem::take(&mut self.policy_normals);
        let mut off_contact = std::mem::take(&mut self.off_contact);
        self.last_recovered = false;
        self.last_contact_guide = None;
        self.last_clearance_margin = f64::NEG_INFINITY;
        if off_contact.iter().all(Option::is_none) {
            off_contact.clear();
        }
        if samples.len() >= 2
            && (self.min_length == 0.0 || piece_length(&samples, &curves) >= self.min_length)
        {
            let mut info = self.info;
            if self.before == Some(SplitReason::FixtureAvoid) {
                info.prepared_entry = false;
            }
            self.passes.push(CheckedPass {
                pass: ResolvedPass {
                    info,
                    samples,
                    curves,
                    guide_parameters,
                    axis_decisions,
                    off_contact,
                    split_before: self.before,
                    split_after: after,
                },
                policy_normals,
            });
        }
    }
}

fn piece_length(samples: &[PoseSample], curves: &[Curve3]) -> f64 {
    if curves.is_empty() {
        samples
            .windows(2)
            .map(|pair| pair[0].tip.distance(pair[1].tip))
            .sum()
    } else {
        curves.iter().map(|curve| curve.length()).sum()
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

/// Sample a guide, stopping soon after the plan is cancelled: one guide can
/// refine for many seconds.
fn sample_guide(
    locator: &Locator<'_>,
    guide: &Guide<'_>,
    options: &AdaptiveOptions,
    budget: &ToleranceBudget,
    cancellation: &CancellationToken,
) -> Result<AdaptivePath, chipwise_contact::ContactError> {
    let stop = cancellation.flag();
    if !stats::enabled() {
        return locator.sample_guide_until(guide, options, budget, stop, None);
    }
    let mut queries = 0;
    let path = locator.sample_guide_until(guide, options, budget, stop, Some(&mut queries));
    stats::record(|work| work.locate_calls += queries);
    path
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

pub(super) fn confirmed_body_collision(hit: &PoseHit) -> bool {
    hit.kind == super::PoseHitKind::Body && !hit.unresolved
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
