//! Standard pass generation, axis selection, contact, clearance and linking.

mod avoidance;
mod collision;
mod env;
mod error;
mod evidence;
mod fingerprint;
mod levels;
mod linker;
mod machine_obstacles;
mod orientation;
mod phong;
mod policy_normal;
mod precedence;
mod prepared;
mod preview;
pub use preview::preview_linked_cuts;
mod resolve;
mod selection;
mod smoothing;
pub(crate) mod stats;
pub(crate) mod sweeps;

pub use crate::axis::AxisDecision;
pub use avoidance::{Avoidance, AvoidanceAction};
pub use env::{
    CancellationToken, CollisionResponse, MoveFeeds, OpInput, PlanEnv, PoseHit, PoseHitKind,
    PoseObstacles, ProgressSink,
};
pub use error::{
    EntryAttempt, EntryBlock, FinishStockEvidence, FinishStockLimit, LinkRefusal, PlanError,
    PlanErrorKind, Stage, StockMotionFailure, plan_code, point_text,
};
pub use evidence::CheckedPasses;
pub use fingerprint::{
    CAMCORE_FINGERPRINT_VERSION, Fingerprint, FingerprintHasher, StockFingerprint, op_fingerprint,
    op_fingerprint_with_options, plan_fingerprint,
};
pub use levels::{PlannedLevels, plan_levels};
pub(crate) use linker::simultaneous_spans;
pub use linker::{
    DirectRetractLinker, Linked, Linker, Omission, OmissionTrace, OmittedCut, OmittedInterval,
    ResolvedPasses,
};
pub use machine_obstacles::{LazyStockDistance, MachineObstacles};
pub use prepared::{PathCollision, PreparedPreview, preview_prepared};
pub use resolve::{
    ResolvedOperation, ResolvedPass, SelectionTrim, SplitReason, resolve, resolve_with_options,
    resolve_with_stats,
};
pub use selection::SelectedOpInput;
pub use smoothing::SmoothingOptions;
pub use stats::{PlanStats, PlanTimings, PlanWork};

use chipwise_geom::tolerance::ToleranceUse;
use chipwise_toolpath::{Span, Toolpath, ValidateOptions};
use std::time::Instant;

/// Ask an operation pattern for its material-removal authorization using the
/// same initial selection and stock snapshot as pass generation.
pub fn authorized_removal(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
) -> Result<chipwise_geom::removal::RemovalVolumes, PlanError> {
    let selection = job.selection();
    let selected = (selection.has_filters() || !selection.avoid.is_empty())
        .then(|| crate::select::derive_region(job, env, job.depth, false))
        .transpose()?;
    job.pattern.authorized_removal(&crate::pattern::PatternCtx {
        op: &job.op,
        chart: job.chart,
        region: selected
            .as_ref()
            .and_then(|selection| selection.region.as_ref())
            .or(job.region),
        cutter: env.assembly.cutter(),
        tolerance: &env.tolerance,
        stock: env.stock,
        depth: job.depth,
        cancellation: &env.cancellation,
    })
}

/// Optional stages of the shared pipeline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanOptions {
    /// Smooth each resolved pass piece at the unchanged programmed feed.
    pub smoothing: Option<SmoothingOptions>,
    /// Use the model's conservative stock enclosure when one is available
    /// without building a sampled stock boundary.
    pub local_stock_bounds: bool,
    /// Clip fixed-axis cutting motion on planar charts against setup fixtures.
    /// Tilt, lift and explicit recovery sequences keep their ordered policy.
    pub trim_setup_fixtures: bool,
    /// Smooth contact-policy normals across dihedrals below this angle in radians.
    ///
    /// Defaults to 30 degrees. Use `None` to retain the cutter normal where
    /// no verified analytic source normal is available.
    pub contact_normal_crease_rad: Option<f64>,
}

impl Default for PlanOptions {
    fn default() -> Self {
        Self {
            smoothing: None,
            local_stock_bounds: false,
            trim_setup_fixtures: false,
            contact_normal_crease_rad: Some(std::f64::consts::FRAC_PI_6),
        }
    }
}

impl PlanOptions {
    /// Default planning options for operations in a fixtured setup.
    pub fn for_setup() -> Self {
        Self {
            trim_setup_fixtures: true,
            ..Self::default()
        }
    }
}

/// Run the standard pipeline and validate its canonical toolpath. The linker
/// supplies entries, exits and connections between independently checked passes.
pub fn plan(
    job: &OpInput<'_>,
    env: &mut PlanEnv<'_>,
    linker: &dyn Linker,
) -> Result<Linked<Toolpath>, PlanError> {
    plan_with_options(job, env, linker, &PlanOptions::default())
}

/// Plan with the standard pipeline and report the fixtures that trimmed cutting motion.
pub fn plan_with_fixture_leftovers(
    job: &OpInput<'_>,
    env: &mut PlanEnv<'_>,
    linker: &dyn Linker,
    options: &PlanOptions,
) -> Result<(Linked<Toolpath>, Vec<String>), PlanError> {
    if let Some(posted_step) = job.pattern.prepared_posted_step() {
        return prepared::finish(job, env, posted_step)
            .map(|path| (Linked::whole(path), Vec::new()));
    }
    resolve_and_link(job, env, linker, options)
        .map(|(path, resolved)| (path, resolved.fixture_leftovers))
}

/// Resolve ordinary passes and link them in the same environment. The caller
/// receives the resolved geometry for diagnostics only after linking. Prepared
/// motion has no separate resolved passes and uses [plan_with_options].
pub fn resolve_and_link(
    job: &OpInput<'_>,
    env: &mut PlanEnv<'_>,
    linker: &dyn Linker,
    options: &PlanOptions,
) -> Result<(Linked<Toolpath>, ResolvedOperation), PlanError> {
    stats::log_timings(&job.op, "pipeline", |stats| {
        resolve_and_link_inner(job, env, linker, options, stats)
    })
}

fn resolve_and_link_inner(
    job: &OpInput<'_>,
    env: &mut PlanEnv<'_>,
    linker: &dyn Linker,
    options: &PlanOptions,
    mut stats: Option<&mut PlanStats>,
) -> Result<(Linked<Toolpath>, ResolvedOperation), PlanError> {
    let scheduling = linker.scheduling_constraints();
    let mut prepared_joins = Vec::new();
    let resolved = resolve::resolve_passes_with_joins(
        job,
        env,
        options,
        false,
        scheduling,
        stats.as_deref_mut(),
        Some(&mut prepared_joins),
    )?;
    let shortcuts = resolution_shortcuts(job, options);
    let path = finish_plan(job, env, resolved.tolerance, stats, |env| {
        // Resolution swept every cutting move it returns, smoothed, fitted
        // and joined ones too, in this scene and the job's avoid zones.
        let passes = ResolvedPasses::new(&resolved.passes, job, env, shortcuts)
            .with_prepared_contacts(&prepared_joins);
        linker.link_resolved(passes, job, env)
    })?;
    Ok((path, resolved))
}

/// Whether linking may screen entries and skip retraced cuts on the
/// strength of resolution's own check. Smoothed and fitted motion, and
/// avoid zones, keep the linker's own entry screen and link sweeps.
fn resolution_shortcuts(job: &OpInput<'_>, options: &PlanOptions) -> bool {
    options.smoothing.is_none() && !job.fit_located_arcs && job.selection().avoid.is_empty()
}

/// Run the standard pipeline and linker with optional smoothing.
pub fn plan_with_options(
    job: &OpInput<'_>,
    env: &mut PlanEnv<'_>,
    linker: &dyn Linker,
    options: &PlanOptions,
) -> Result<Linked<Toolpath>, PlanError> {
    if std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() {
        let (path, stats) = plan_with_stats(job, env, linker, options)?;
        eprintln!(
            "camcore {}: {:?}, {:?}",
            job.op.0, stats.timings, stats.work
        );
        return Ok(path);
    }
    plan_with_fixture_leftovers(job, env, linker, options).map(|(path, _)| path)
}

/// Plan and link an operation, returning stage times and deterministic work counts.
pub fn plan_with_stats(
    job: &OpInput<'_>,
    env: &mut PlanEnv<'_>,
    linker: &dyn Linker,
    options: &PlanOptions,
) -> Result<(Linked<Toolpath>, PlanStats), PlanError> {
    let mut stats = PlanStats::default();
    if let Some(posted_step) = job.pattern.prepared_posted_step() {
        let start = Instant::now();
        let path = prepared::finish(job, env, posted_step)?;
        stats.timings.linking_ms = start.elapsed().as_secs_f64() * 1_000.0;
        return Ok((Linked::whole(path), stats));
    }
    let (path, _) = resolve_and_link_inner(job, env, linker, options, Some(&mut stats))?;
    Ok((path, stats))
}

/// Link caller-supplied pieces. Every cutting move, straight or curved, is
/// rechecked against this environment's fixed scene and the job's avoid
/// zones before any linker sees it. Pieces edited or resolved in another
/// scene link when they pass and are refused at linking only when a move is
/// malformed, collides or gouges. The linker keeps its own stock and
/// connector checks.
pub fn link_resolved(
    job: &OpInput<'_>,
    env: &mut PlanEnv<'_>,
    linker: &dyn Linker,
    resolved: &ResolvedOperation,
) -> Result<Linked<Toolpath>, PlanError> {
    stats::log_timings(&job.op, "link", |stats| {
        finish_plan(job, env, resolved.tolerance, stats, |env| {
            // Supplied pieces may be edited or come from another scene.
            linker::check_supplied_cuts(&resolved.passes, job, env)?;
            let passes = ResolvedPasses::new(&resolved.passes, job, env, true);
            linker.link_resolved(passes, job, env)
        })
    })
}

/// Link through `link`, then validate the canonical path it makes.
fn finish_plan<'e>(
    job: &OpInput<'_>,
    env: &mut PlanEnv<'e>,
    tolerance: ToleranceUse,
    mut stats: Option<&mut PlanStats>,
    link: impl FnOnce(&mut PlanEnv<'e>) -> Result<Linked<Vec<Span>>, PlanError>,
) -> Result<Linked<Toolpath>, PlanError> {
    env.progress(0.85, Stage::Linking);
    env.cancellation.check(&job.op, Stage::Linking)?;
    // Bind the decision to the supplied environment before entering any
    // extension. A custom linker can borrow the environment mutably.
    let stock = env.stock;
    let assembly = env.assembly;
    let budget = env.tolerance;
    let cancellation = env.cancellation.clone();
    let limits = validation_options(env);
    let needs_stock = env
        .scene
        .obstacles()
        .any(|body| body.kind == chipwise_contact::ObstacleKind::Stock);
    let linked = measure_stage(&mut stats, |times| &mut times.linking_ms, || link(env))?;
    env.progress(0.95, Stage::Validation);
    cancellation.check(&job.op, Stage::Validation)?;
    let linked = linked.map(|spans| Toolpath {
        op: job.op.clone(),
        tool: job.tool.clone(),
        spans,
        tolerance,
    });
    let path = &linked.path;
    let validation = measure_stage(
        &mut stats,
        |times| &mut times.validation_ms,
        || path.validate(&limits),
    );
    validation.map_err(|errors| {
        let first = errors.first();
        PlanError::new(
            &job.op,
            Stage::Validation,
            first.and_then(|error| error.location),
            PlanErrorKind::Validation,
            first.map_or_else(
                || "Canonical toolpath validation failed.".into(),
                ToString::to_string,
            ),
        )
    })?;
    if let Some(stock) = stock {
        crate::link::certify_stock_path(stock, assembly, path, budget, &cancellation)?;
    } else if needs_stock {
        return Err(PlanError::new(
            &job.op,
            Stage::Linking,
            None,
            PlanErrorKind::CollisionUnresolved,
            "A stock obstacle needs its incoming stock view.",
        ));
    }
    env.progress(1.0, Stage::Validation);
    Ok(linked)
}

fn measure_stage<T>(
    stats: &mut Option<&mut PlanStats>,
    timing: fn(&mut PlanTimings) -> &mut f64,
    run: impl FnOnce() -> T,
) -> T {
    let Some(stats) = stats.as_deref_mut() else {
        return run();
    };
    let start = Instant::now();
    let (result, work) = stats::measure(true, run);
    *timing(&mut stats.timings) += start.elapsed().as_secs_f64() * 1_000.0;
    stats.work.merge(work);
    result
}

/// The structural limits for one operation, shared by planning and
/// publication. Angular errors are measured at the assembly's full reach.
pub fn operation_limits(
    budget: chipwise_geom::tolerance::ToleranceBudget,
    assembly: &chipwise_cutter::Assembly,
) -> ValidateOptions {
    ValidateOptions {
        budget,
        axis_lever: assembly.reach(),
        ..ValidateOptions::default()
    }
}

pub(crate) fn validation_options(env: &PlanEnv<'_>) -> ValidateOptions {
    operation_limits(env.tolerance, env.assembly)
}

pub(crate) use linker::{
    CutAudit, FixedAxisCurve, Owed, audit_cuts, resolved_curve, resolved_spans,
    validate_resolved_curves,
};

pub use env::Projection;

/// Run a strategy's direct gouge-at-a-pose query and include it in the
/// current planning work counters when statistics are enabled.
pub fn measure_pose_gouge<T>(query: impl FnOnce() -> T) -> T {
    stats::record(|work| work.pose_gouge_checks += 1);
    query()
}
