//! Stable experimental adaptive strategy and application export policy.

use crate::{Job, Operation};

pub const EXPERIMENTAL: &str = "adaptive_experimental";
pub const EXPERIMENTAL_LABEL: &str = "Wavefront Adaptive";
/// FreeCAD's adaptive, ported, kept beside the new planner for comparison.
pub const CLASSIC: &str = "adaptive_classic";
pub const CLASSIC_LABEL: &str = "Classic Adaptive";
pub const EXPERIMENTAL_EXPORT_BLOCKER: &str =
    "Experimental adaptive is preview only. Select Adaptive or disable this operation to post.";

fn strategy(op: &Operation) -> Option<&str> {
    if !super::targets::is_roughing(&op.kind) {
        return None;
    }
    let strategy = &super::params::STRATEGY;
    let resolved = strategy.decode(strategy.get_resolved(&op.params));
    let authored = strategy.decode(op.overrides.get(strategy.key()));
    authored.or(resolved)
}

/// Whether the operation uses either preview-only adaptive.
pub(crate) fn selected(op: &Operation) -> bool {
    matches!(strategy(op), Some(EXPERIMENTAL | CLASSIC))
}

/// The toolpath a roughing operation is shown as when its strategy is one of
/// the two that are toolpaths of their own.
pub fn display_kind(op: &Operation) -> Option<&'static str> {
    match strategy(op)? {
        EXPERIMENTAL => Some(EXPERIMENTAL),
        CLASSIC => Some(CLASSIC),
        _ => None,
    }
}

/// The strategy a toolpath kind fixes, for the two kinds that fix one.
pub fn kind_strategy(kind: &str) -> Option<&'static str> {
    match kind {
        EXPERIMENTAL => Some(EXPERIMENTAL),
        CLASSIC => Some(CLASSIC),
        _ => None,
    }
}

/// The settings for a new operation of `kind`, without a strategy carried
/// over from Wavefront or Classic Adaptive. A toolpath changed from one of
/// them to another kind arrives with their fixed strategy, which no other
/// toolpath offers. `None` when there is nothing to drop.
pub fn without_carried_strategy(
    kind: &str,
    params: &serde_json::Value,
) -> Option<serde_json::Value> {
    let key = super::settings::STRATEGY.client;
    let carried = params.get(key)?.as_str().and_then(kind_strategy)?;
    if kind_strategy(kind) == Some(carried) {
        return None;
    }
    let mut params = params.clone();
    params.as_object_mut()?.remove(key);
    Some(params)
}

/// Whether the operation asks for Classic Adaptive, not the new planner.
pub fn classic(op: &Operation) -> bool {
    strategy(op) == Some(CLASSIC)
}

/// Reject posting any application job that enables the preview-only setting.
pub fn export_blocker(job: &Job) -> Option<&'static str> {
    job.operations
        .iter()
        .any(|op| op.enabled && selected(op))
        .then_some(EXPERIMENTAL_EXPORT_BLOCKER)
}
