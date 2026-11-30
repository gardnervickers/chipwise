//! Standard pass generation, axis selection, contact, clearance and linking.

mod env;
mod error;
mod linker;
mod orientation;
mod resolve;
mod smoothing;

pub use env::{
    CancellationToken, CollisionResponse, MoveFeeds, OpInput, PlanEnv, ProgressSink, StockSource,
    Strategy,
};
pub use error::{PlanError, PlanErrorKind, Stage};
pub(crate) use linker::simultaneous_spans;
pub use linker::{DirectRetractLinker, Linker};
pub use resolve::{ResolvedOperation, ResolvedPass, SplitReason, resolve};

use chipwise_toolpath::{Toolpath, ValidateOptions};

/// Run the standard pipeline and validate its canonical toolpath. The linker
/// supplies entries, exits and connections between independently checked passes.
pub fn plan(
    job: &OpInput<'_>,
    env: &mut PlanEnv<'_>,
    linker: &dyn Linker,
) -> Result<Toolpath, PlanError> {
    let resolved = resolve(job, env)?;
    env.progress(0.85, Stage::Linking);
    env.cancellation.check(&job.op, Stage::Linking)?;
    let spans = linker.link(&resolved.passes, job, env)?;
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
