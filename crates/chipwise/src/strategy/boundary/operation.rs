//! Adapt contact polylines to the selected parallel finish.
use super::{BallGuides, XY};
use crate::{
    Part,
    freeform::FaceId,
    strategy::{
        OpKind, PlanChain, PlannedOperation, Strategy, StrategyError, StrategyInput, builtin,
    },
};
use chipwise_geom::Unit3;
use std::sync::Arc;

/// Opt-in planner for one named parallel finish on one selected spline face.
///
/// Register with [Registry::register](crate::strategy::Registry::register)
/// under [OpKind::ParallelFinish] on a private engine. Supply new paths for
/// each changed authoring decision. This planner checks the imported part
/// and resolved face. The host owns the paths, including clipping, direction,
/// spacing, permission for extra cuts and final coverage measurement.
///
/// Other parallel operations use the built-in planner. The registry's
/// simultaneous-motion declaration applies to the entire *kind* before
/// planning. Use a tip field only when all parallel operations in the job
/// permit continuous dispatch. A fixed rotary index cannot coexist with
/// that declaration. For fixed or indexed work leave the field absent.
pub struct BallFinish {
    /// Clone of the part for which these paths were constructed.
    pub part: Part,
    /// Operation ID to receive the pattern.
    pub operation: String,
    /// Expected sole resolved target on that part.
    pub face: FaceId,
    /// Ordered part-frame contact paths in mm.
    pub paths: Vec<Vec<XY>>,
    /// Part Z interval for locating contacts in mm.
    pub z_range: [f64; 2],
    /// Maximum distance between XY contact samples in mm.
    pub step: f64,
    /// Total guide point budget.
    pub max_samples: usize,
    /// Explicit simultaneous spindle direction at tip XY, in the part frame.
    /// With None, both guides and projection use the resolved operation axis.
    pub tip_axis: Option<Arc<dyn Fn(XY) -> Unit3 + Send + Sync>>,
}

fn selected(faces: &[u64], expected: FaceId) -> bool {
    faces == [u64::from(expected.0)]
}

impl Strategy for BallFinish {
    fn requires_simultaneous_axes(&self) -> bool {
        self.tip_axis.is_some()
    }

    fn plan(
        &self,
        input: StrategyInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, StrategyError> {
        self.plan_with_tip_step(input, chain, None)
    }
}

impl BallFinish {
    /// Optionally limit XY chord length in mm on the part-frame guide
    /// plane in addition to the contact step. Height is resolved later, so
    /// 3D tool travel between poses can exceed this limit. The shared chain
    /// still resolves contact and orientation and checks the executable path.
    pub fn plan_with_tip_step(
        &self,
        input: StrategyInput<'_>,
        chain: &PlanChain<'_>,
        tip_step: Option<f64>,
    ) -> Result<PlannedOperation, StrategyError> {
        let invalid = |message: String| StrategyError::Input {
            operation: input.operation.id().to_owned(),
            message,
        };
        let kind = OpKind::ParallelFinish;
        if input.operation.kind() != kind {
            return Err(invalid("Ball finish requires a parallel finish".into()));
        }
        if input.operation.id() != self.operation {
            return builtin(kind).plan(input, chain);
        }
        if !std::ptr::eq(input.part, self.part.inner())
            || !input
                .operation
                .targets()
                .is_some_and(|t| selected(&t.faces, self.face))
        {
            return Err(invalid(
                "Ball paths require the original part and one matching spline face".into(),
            ));
        }
        if self.tip_axis.is_some() && input.operation.orientation().is_some() {
            return Err(invalid(
                "A tip direction field cannot override a fixed index".into(),
            ));
        }
        let face = input
            .part
            .freeform_face(self.face)
            .map_err(|e| invalid(e.to_string()))?;
        let direction = input.frame.clone().map_err(invalid)?.axis;
        let fixed = move |_: XY| direction;
        let guides = BallGuides {
            face: &face,
            paths: &self.paths,
            z_range: self.z_range,
            step: self.step,
            max_samples: self.max_samples,
            tip_axis: self.tip_axis.as_deref().unwrap_or(&fixed),
        };
        builtin(kind).plan(input, &|op, links| {
            let mut op = op.clone();
            if self.tip_axis.is_some() {
                op.policy = &guides;
            }
            if let Some(limit) = tip_step {
                chain(
                    &op.with_pattern(&super::ball::Spaced(&guides, limit))
                        .as_input(),
                    links,
                )
            } else {
                chain(&op.with_pattern(&guides).as_input(), links)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_face_must_match_without_truncation_or_ambiguity() {
        let id = FaceId(17);
        assert!(selected(&[17], id));
        for faces in [&[][..], &[0], &[17, 18], &[17 + (1u64 << 32)]] {
            assert!(!selected(faces, id));
        }
    }
}
