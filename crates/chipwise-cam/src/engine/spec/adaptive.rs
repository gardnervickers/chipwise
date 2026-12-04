//! Stable experimental adaptive strategy and application export policy.

use crate::{Job, Operation};

pub const EXPERIMENTAL: &str = "adaptive_experimental";
pub const EXPERIMENTAL_LABEL: &str = "Adaptive (new, experimental)";
pub const EXPERIMENTAL_EXPORT_BLOCKER: &str =
    "Experimental adaptive is preview only. Select Adaptive or disable this operation to post.";

pub(crate) fn selected(op: &Operation) -> bool {
    if !super::targets::is_roughing(&op.kind) {
        return false;
    }
    let strategy = &super::params::STRATEGY;
    let resolved = strategy.decode(strategy.get_resolved(&op.params));
    let authored = strategy.decode(op.overrides.get(strategy.key()));
    authored.or(resolved) == Some(EXPERIMENTAL)
}

/// Reject posting any application job that enables the preview-only setting.
pub fn export_blocker(job: &Job) -> Option<&'static str> {
    job.operations
        .iter()
        .any(|op| op.enabled && selected(op))
        .then_some(EXPERIMENTAL_EXPORT_BLOCKER)
}
