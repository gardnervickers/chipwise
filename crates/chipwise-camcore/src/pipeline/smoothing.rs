//! Extension point for axis smoothing after the initial contact/clearance pass.

use chipwise_geom::{Polyline3, Unit3};

use super::{OpInput, PlanEnv, PlanError, ResolvedPass};

pub(super) struct SmoothingStage;

impl SmoothingStage {
    /// Return true after changing this guide's axes so the caller relocates
    /// and checks clearance again before any of the new geometry escapes.
    pub(super) fn adjust(
        &self,
        _guide: &mut Polyline3,
        _axes: &mut Vec<Unit3>,
        _resolved: &[ResolvedPass],
        _job: &OpInput<'_>,
        _env: &PlanEnv<'_>,
    ) -> Result<bool, PlanError> {
        Ok(false)
    }
}
