//! Adaptive Wavefront: the one roughing toolpath.
//!
//! Every roughing operation plans on the Wavefront planner, which the
//! application registers for the roughing kind. A build without it reports
//! roughing as unavailable instead of planning it some other way.

use crate::engine::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation};

/// The roughing toolpath's client kind.
pub const KIND: &str = "adaptive";
pub const LABEL: &str = "Adaptive Wavefront";
pub const UNAVAILABLE: &str = "Adaptive Wavefront is not available in this build.";

/// Roughing toolpaths of earlier builds. Jobs and requests that name one
/// load as Adaptive Wavefront.
pub const FORMER_KINDS: &[&str] = &[
    "rough3d",
    "adaptive_experimental",
    "adaptive_classic",
    "pocket",
    "pocket_roughing",
];

/// The client kind to show and save for `kind`: Adaptive Wavefront for any
/// former roughing toolpath, otherwise `kind` itself.
pub fn client_kind(kind: &str) -> &str {
    if FORMER_KINDS.contains(&kind) {
        KIND
    } else {
        kind
    }
}

/// The roughing planner of a registry the application has not given
/// Adaptive Wavefront.
pub(crate) struct Unavailable;

impl NextPlanner for Unavailable {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        _: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        Err(crate::engine::input_error(input.operation, UNAVAILABLE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn former_roughing_kinds_load_as_adaptive_wavefront() {
        for kind in FORMER_KINDS {
            assert_eq!(client_kind(kind), KIND);
            assert_eq!(
                super::super::spec_for_client(kind).map(|spec| spec.native_kind),
                Some(super::super::targets::ROUGHING),
                "{kind}"
            );
        }
        assert_eq!(client_kind("restRough"), "restRough");
    }
}
