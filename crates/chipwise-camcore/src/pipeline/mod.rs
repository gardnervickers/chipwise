//! Standard pass generation, axis selection, contact, clearance and linking.

mod collision;
mod env;
mod error;
mod levels;
mod linker;
mod orientation;
mod precedence;
mod resolve;
mod smoothing;

pub use crate::axis::AxisDecision;
pub use env::{
    CancellationToken, CollisionResponse, MoveFeeds, OpInput, PlanEnv, PoseObstacles, ProgressSink,
    Strategy,
};
pub use error::{PlanError, PlanErrorKind, Stage};
pub use levels::{PlannedLevels, plan_levels};
pub(crate) use linker::simultaneous_spans;
pub use linker::{DirectRetractLinker, Linker, ResolvedPasses};
pub use resolve::{ResolvedOperation, ResolvedPass, SplitReason, resolve, resolve_with_options};
pub use smoothing::SmoothingOptions;

use chipwise_toolpath::{Toolpath, ValidateOptions};

/// Optional stages of the shared pipeline.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PlanOptions {
    /// Smooth each resolved pass piece at the unchanged programmed feed.
    pub smoothing: Option<SmoothingOptions>,
}

/// Run the standard pipeline and validate its canonical toolpath. The linker
/// supplies entries, exits and connections between independently checked passes.
pub fn plan(
    job: &OpInput<'_>,
    env: &mut PlanEnv<'_>,
    linker: &dyn Linker,
) -> Result<Toolpath, PlanError> {
    plan_with_options(job, env, linker, &PlanOptions::default())
}

/// Run the standard pipeline and linker with optional smoothing.
pub fn plan_with_options(
    job: &OpInput<'_>,
    env: &mut PlanEnv<'_>,
    linker: &dyn Linker,
    options: &PlanOptions,
) -> Result<Toolpath, PlanError> {
    let resolved = resolve_with_options(job, env, options)?;
    env.progress(0.85, Stage::Linking);
    env.cancellation.check(&job.op, Stage::Linking)?;
    let spans = if options.smoothing.is_none() && !job.fit_located_arcs {
        // Unmodified chart curves were swept during clearance and any joined
        // curves were checked again. Keep that evidence with the passes.
        linker.link_resolved(ResolvedPasses::new(&resolved.passes, env), job, env)?
    } else {
        linker.link(&resolved.passes, job, env)?
    };
    env.progress(0.95, Stage::Validation);
    env.cancellation.check(&job.op, Stage::Validation)?;
    let path = Toolpath {
        op: job.op.clone(),
        tool: job.tool.clone(),
        spans,
        tolerance: resolved.tolerance,
    };
    path.validate(&validation_options(env)).map_err(|errors| {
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
    env.progress(1.0, Stage::Validation);
    Ok(path)
}

pub(crate) fn validation_options(env: &PlanEnv<'_>) -> ValidateOptions {
    ValidateOptions {
        budget: env.tolerance,
        axis_lever: env.assembly.reach(),
        ..ValidateOptions::default()
    }
}

pub(crate) use linker::{FixedAxisCurve, resolved_curve, resolved_spans, validate_resolved_curves};

pub use env::Projection;
