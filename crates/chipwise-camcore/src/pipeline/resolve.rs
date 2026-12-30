//! Convert generated passes to pieces with checked cutting chords.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::time::Instant;

use chipwise_contact::{
    AdaptiveInterval, AdaptiveOptions, AdaptivePath, ClearanceChecker, Guide, GuideAxes,
    GuideProjection, LinearMove, LocateContact, Locator, ObstacleKind, PoseCurve, PoseReport,
    SweepOptions, SweepStatus, ToolPose, gouge, swept_clearance, swept_gouge,
};
use chipwise_cutter::{BoundingCylinder, ProfilePoint, SegmentRole};
use chipwise_geom::{
    Curve3, FaceId, Point2, Point3, Polyline3, TriMesh, Unit3,
    tolerance::{ToleranceBudget, ToleranceStage, ToleranceUse},
};
use chipwise_toolpath::{CompensationSide, Contact, Feed, MoveKind, MoveTag, PoseSample};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{
    axis::{AccessRefusal, AccessRefusalReason, AxisDecision, AxisFreedom, PassPoint},
    chart::StandardChart,
    pattern::{LiftedChartPath, Pass, PassInfo, PatternCtx, SchedulingConstraints, SegmentIntent},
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
mod chart_clip;
mod check;
mod curves;
mod explicit;
mod fixtures;
mod locate;
mod planar_clearance;
mod selection;
mod smooth;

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
    /// A directed surface witness track leaves its eligible domain.
    Trim(crate::select::TrackBreak),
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
    /// Number of chords whose continuous contact could not be decided.
    #[serde(default, skip_serializing_if = "zero")]
    pub uncertain_tracks: usize,
    /// First affected (pass, incoming chord index, reason), in pattern order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_uncertain_track: Option<(u32, usize, crate::select::TrackBreak)>,
}

fn zero(value: &usize) -> bool {
    *value == 0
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
    resolve_passes(job, env, options, false, None, stats)
}

/// Only the preview entry point may retain a blocked cut. It independently
/// sweeps the final linked cuts and attaches each witness to the emitted move.
pub(super) fn resolve_passes(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    options: &PlanOptions,
    preview_cuts: bool,
    scheduling: Option<SchedulingConstraints>,
    stats: Option<&mut PlanStats>,
) -> Result<ResolvedOperation, PlanError> {
    resolve_passes_with_joins(job, env, options, preview_cuts, scheduling, stats, None)
}

/// The fresh linker may use contact adjacency captured before any pieces are dropped.
pub(super) fn resolve_passes_with_joins(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    options: &PlanOptions,
    preview_cuts: bool,
    scheduling: Option<SchedulingConstraints>,
    mut stats: Option<&mut PlanStats>,
    mut joins: Option<&mut Vec<(usize, usize)>>,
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
    // Only pass generation, selection and contact location see the
    // drive surface. Keep the original scene for physical sweeps and
    // the physical faces for every avoid volume. Linking receives the
    // caller's unmodified environment.
    let physical_part = env.part;
    let drive_env;
    let env = if let Some(drive) = job.pattern.drive_surface() {
        if drive.mesh().triangles().is_empty() {
            return Err(error(Stage::Contact, "Supply a nonempty drive surface."));
        }
        drive_env = PlanEnv {
            part: drive.mesh(),
            part_bvh: drive,
            cancellation: env.cancellation.clone(),
            ..*env
        };
        &drive_env
    } else {
        env
    };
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
        || {
            job.pattern
                .generate_scene_poses(&pattern_ctx, job, env, scheduling)
        },
    );
    let explicit_targets = scene_poses.is_some();
    let mut regions = BTreeMap::new();
    if has_selection {
        regions.insert(
            level_key(job.depth),
            selected_level(job, env, job.depth, explicit_targets, &mut stats)?,
        );
    }
    if selection::slope_excludes_drive(job, env)? {
        return Err(PlanError::new(
            &job.op,
            Stage::Pattern,
            None,
            PlanErrorKind::RegionEmpty,
            "No selected drive facet is in the requested slope range.",
        ));
    }
    let crossover = if let Some((domain, width)) = job
        .pattern
        .contact_domain()
        .and_then(|d| Some((d, d.crossover_mm?)))
    {
        let Some(StandardChart::Plane(frame)) =
            job.chart.standard().filter(|_| job.policy.is_constant())
        else {
            return Err(error(
                Stage::Pattern,
                "Crossover needs a fixed tool axis and a plane chart.",
            ));
        };
        let axis = frame
            .apply_unit(chipwise_geom::UnitIn::new(Unit3::Z))
            .into_inner();
        let band =
            crate::select::Crossover::build(domain, env.part, selection, axis, width, || {
                env.cancellation.is_cancelled()
            });
        env.cancellation.check(&job.op, Stage::Pattern)?;
        Some(band.map_err(|e| error(Stage::Pattern, e))?)
    } else {
        None
    };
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
                    // Include all possible extension facets in pitch demand.
                    // Actual contacts still owe the narrow surface-distance proof.
                    let expanded = crossover.as_ref().map(|band| {
                        let mut extended = selection.clone();
                        extended.slope.as_mut().unwrap().1 = band.steepest;
                        extended
                    });
                    job.pattern.generate_selected(
                        &pattern_ctx,
                        expanded.as_ref().unwrap_or(selection),
                        job.region,
                    )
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
        return Err(empty(job, PlanErrorKind::RegionEmpty));
    }
    let mut prepared = Vec::with_capacity(passes.len());
    let mut trimmed = SelectionTrim::default();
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
    for mut pass in passes {
        env.cancellation.check(&job.op, Stage::Chart)?;
        let depth = pass.info().depth;
        let (deviation, footprint, selection) = if has_selection {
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
                Some(&*pass_region),
            )
        } else {
            (0.0, false, None)
        };
        let excluded = chart_clip::partition(job, env, selection, &mut pass, &mut trimmed)?;
        if !excluded.is_empty() && excluded.iter().all(|&x| x) {
            continue;
        }
        prepared.push(measure_stage(
            &mut stats,
            |times| &mut times.axis_ms,
            || {
                prepare(
                    (pass, excluded),
                    job,
                    env,
                    &mut tolerance,
                    deviation,
                    footprint,
                )
            },
        )?);
    }

    let avoid_meshes = if selection.avoid.is_empty() {
        None
    } else {
        measure_stage(
            &mut stats,
            |times| &mut times.selection_ms,
            || AvoidMeshes::for_job(job, physical_part, Stage::Clearance, env.tolerance.total()),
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
        crossover: crossover.as_ref(),
        context,
        preview_cuts,
        checker,
        planar_clearance: planar_clearance::Levels::default(),
        part_ball: PartBall::new(env.part),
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
    let work = work.into_iter().collect::<Result<Vec<_>, _>>()?;
    // Whether every generated pass is measured outside the selection, so
    // the operation had nothing to cut. A pass orientation dropped whole is
    // not.
    let mut outside_selection = work.iter().all(|pieces| !pieces.is_empty());
    let work: Vec<_> = work.into_iter().flatten().collect();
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
    for item in checked {
        let (work, mut checked) = item?;
        outside_selection &= checked.outside_selection;
        trimmed.boundary += checked.trimmed.boundary;
        trimmed.avoid += checked.trimmed.avoid;
        trimmed.faces += checked.trimmed.faces;
        trimmed.height += checked.trimmed.height;
        trimmed.slope += checked.trimmed.slope;
        trimmed.uncertain_tracks += checked.trimmed.uncertain_tracks;
        trimmed.first_uncertain_track = trimmed
            .first_uncertain_track
            .or(checked.trimmed.first_uncertain_track);
        access_refusals.append(&mut checked.access_refusals);
        avoidance.append(&mut checked.avoidance);
        tolerance.merge(&checked.tolerance);
        fixture_leftovers.append(&mut checked.fixture_leftovers);
        max_projection_error_rad = max_projection_error_rad
            .max(work.max_projection_rad)
            .max(checked.explicit_projection_rad);
        // Contact ordinals are local to one oriented source. An omitted
        // piece's neighbours retain distinct ordinals.
        let mut tail = None;
        let mut keep = |piece: ResolvedPass, before: Option<usize>, after: Option<usize>| {
            let length = piece_length(&piece.samples, &piece.curves);
            let previous = tail.take();
            if piece.has_fixture_split() && length < sliver_mm {
                slivers.push(piece);
            } else if min_length == 0.0 || length >= min_length {
                let index = passes.len();
                if let Some(joins) = joins.as_deref_mut()
                    && let Some((from, ordinal)) = previous
                    && before == Some(ordinal)
                {
                    joins.push((from, index));
                }
                tail = after.map(|ordinal| (index, ordinal));
                passes.push(piece);
            }
        };
        // Join a clipped cycle before testing each remaining stretch for
        // minimum length. A short tail may belong to the longest stretch.
        let collect_cycle = work.info.loop_seam.is_some()
            && (checked.trim_fixtures_after_selection || checked.passes.len() > 1);
        let mut cycle = Vec::new();
        let mut emit = |piece, before, after| {
            if collect_cycle {
                cycle.push(piece)
            } else {
                keep(piece, before, after)
            }
        };
        for CheckedPass {
            pass,
            contact_before,
            contact_after,
            ..
        } in checked.passes
        {
            if checked.trim_fixtures_after_selection {
                measure_stage(
                    &mut stats,
                    |times| &mut times.clearance_ms,
                    || {
                        trim_fixtures.clip_resolved(
                            context.context,
                            pass,
                            &mut fixture_leftovers,
                            |piece, unchanged| {
                                if unchanged {
                                    emit(piece, contact_before, contact_after);
                                } else {
                                    emit(piece, None, None);
                                }
                            },
                        )
                    },
                )?;
            } else {
                emit(pass, contact_before, contact_after);
            }
        }
        if collect_cycle {
            fixtures::join_cycle(&mut cycle);
            cycle.into_iter().for_each(|piece| keep(piece, None, None));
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
                PlanErrorKind::MotionRemoved,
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
        if let Some((pass, i, cause)) = trimmed.first_uncertain_track {
            return Err(PlanError::new(
                &job.op,
                Stage::Contact,
                None,
                PlanErrorKind::ToleranceNotAchievable,
                format!("Unresolved surface contact on pass {pass}, chord {i} ({cause:?})."),
            ));
        }
        let mut error = empty(job, PlanErrorKind::MotionRemoved);
        if outside_selection && avoidance.is_empty() {
            error.outside_selection = Some(trimmed);
        }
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
    (pass, excluded): (Pass, Vec<bool>),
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
            let mut lifted = path.lift(
                job.chart,
                info.depth,
                limit,
                exact,
                &job.op,
                &env.cancellation,
            )?;
            lifted.excluded = excluded;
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
    /// Every sample of the pass was measured outside the selection, and
    /// nothing else split it or kept a piece of it.
    outside_selection: bool,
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
    contact_before: Option<usize>,
    contact_after: Option<usize>,
}

#[derive(Clone, Copy)]
pub(super) struct ResolveCtx<'a, 'job, 'env> {
    pub job: &'a OpInput<'job>,
    pub env: &'a PlanEnv<'env>,
    pub(super) sweep: SweepOptions,
}

pub(super) struct PassResolver<'a, 'job, 'env> {
    pub context: ResolveCtx<'a, 'job, 'env>,
    crossover: Option<&'a crate::select::Crossover>,
    preview_cuts: bool,
    checker: ClearanceChecker<'a>,
    planar_clearance: planar_clearance::Levels,
    part_ball: PartBall,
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
        // Clear of the part from either end, in any direction and part frame.
        let top = self.part_ball.reach(a).max(self.part_ball.reach(b));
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

/// A ball round the part that turns and moves with it: centred on the mean
/// of its vertices, where the box of its coordinates grows as the part
/// frame turns. A locate interval is part of each certificate the sampler
/// gives, so one measured from that box samples the same work differently
/// on another mounting.
#[derive(Clone, Copy)]
struct PartBall {
    center: Point3,
    radius: f64,
}

impl PartBall {
    fn new(part: &TriMesh) -> Self {
        let vertices = part.vertices();
        let center = vertices.iter().sum::<Point3>() / vertices.len().max(1) as f64;
        let radius = vertices
            .iter()
            .map(|vertex| vertex.distance(center))
            .fold(0.0, f64::max);
        Self { center, radius }
    }

    /// No point of the part is farther than this from `point`.
    fn reach(self, point: Point3) -> f64 {
        self.center.distance(point) + self.radius
    }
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

/// No motion left: none generated ([PlanErrorKind::RegionEmpty]) or none
/// kept through resolution ([PlanErrorKind::MotionRemoved]).
fn empty(job: &OpInput<'_>, kind: PlanErrorKind) -> PlanError {
    PlanError::new(
        &job.op,
        Stage::Pattern,
        None,
        kind,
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

/// What a guide's sampling starts from is the same in every part frame.
#[cfg(test)]
mod guide {
    use chipwise_geom::{
        FaceInfo, MeshBuildOptions, Part, PointIn, Rigid, SurfaceHint, Vec3, glam::DQuat,
    };

    use super::*;

    /// One, two and many spacings, at the locator's millimetre and at the
    /// selection's quarter, read exactly and an ulp or so either side as
    /// moved coordinates give them. A stretch longer by a part in a million
    /// is longer, and takes one more.
    #[test]
    fn a_whole_number_of_spacings_starts_with_that_many_intervals() {
        for spacing in [1.0, 0.25] {
            for count in [1.0_f64, 2.0, 8.0, 1000.0] {
                let length = count * spacing;
                let ulps = length * 64.0 * f64::EPSILON;
                for read in [length - ulps, length.next_down(), length] {
                    assert_eq!(
                        AdaptiveOptions::initial_intervals(read, spacing),
                        count,
                        "{read} at {spacing}"
                    );
                }
                for read in [length.next_up(), length + ulps] {
                    assert_eq!(
                        AdaptiveOptions::initial_intervals(read, spacing),
                        count,
                        "{read} at {spacing}"
                    );
                }
                let longer = length * (1.0 + 1e-6);
                assert_eq!(
                    AdaptiveOptions::initial_intervals(longer, spacing),
                    count + 1.0,
                    "{longer}"
                );
            }
            // Between whole numbers nothing changes, and no stretch has none.
            assert_eq!(
                AdaptiveOptions::initial_intervals(2.5 * spacing, spacing),
                3.0
            );
            assert_eq!(
                AdaptiveOptions::initial_intervals(0.5 * spacing, spacing),
                1.0
            );
            assert_eq!(AdaptiveOptions::initial_intervals(0.0, spacing), 1.0);
        }
    }

    /// The corner cut off a block, off the origin: its ball holds every
    /// vertex from any point and goes where the part goes, while the box of
    /// its coordinates is another size in a turned frame.
    #[test]
    fn the_part_ball_moves_with_the_part() {
        let corner = Point3::new(30.0, -12.0, 5.0);
        let vertices = [
            Vec3::ZERO,
            Vec3::new(40.0, 0.0, 0.0),
            Vec3::new(0.0, 30.0, 0.0),
            Vec3::new(0.0, 0.0, 20.0),
        ];
        let id = FaceId(0);
        let triangles = vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
        let part = TriMesh::new(
            vertices.map(|vertex| corner + vertex).to_vec(),
            triangles.clone(),
            vec![id; triangles.len()],
            vec![FaceInfo {
                id,
                hint: SurfaceHint::Freeform,
            }],
            MeshBuildOptions::default(),
        )
        .unwrap();
        let ball = PartBall::new(&part);
        let probes = [
            Point3::ZERO,
            corner,
            Point3::new(-70.0, 20.0, 90.0),
            ball.center,
        ];
        for probe in probes {
            for vertex in part.vertices() {
                assert!(vertex.distance(probe) <= ball.reach(probe) + 1e-12);
            }
        }
        // The farthest vertex from the centre is on the ball.
        assert!((ball.reach(ball.center) - ball.radius).abs() < 1e-12);
        assert!(
            part.vertices()
                .iter()
                .any(|vertex| (vertex.distance(ball.center) - ball.radius).abs() < 1e-12)
        );

        let twin = Rigid::<Part, Part>::from_rotation_translation(
            DQuat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7),
            Vec3::new(12.5, -7.25, 3.0),
        )
        .unwrap();
        let moved = part.transformed(&twin).unwrap();
        let moved_ball = PartBall::new(&moved);
        for probe in probes {
            let there = twin.apply_point(PointIn::new(probe)).into_inner();
            let off = (moved_ball.reach(there) - ball.reach(probe)).abs();
            assert!(
                off < 1e-9,
                "the ball's reach moved {off:e} mm with the frame"
            );
        }
        let diagonal = |mesh: &TriMesh| mesh.bounds().extent().length();
        assert!((diagonal(&moved) - diagonal(&part)).abs() > 1.0);
    }
}
