//! A plan owns the checked rotary realization that admitted its schedule.
//! The posting certificate, controller timing and decoded program are separate.
use super::*;
use chipwise_kinematics::LoweringError;

pub(crate) enum Qualification {
    Accepted(RotaryBindings),
    Retry { setup: String, operation: String },
    Incomplete,
    Canceled,
}

pub(crate) fn qualify_rotary(
    part: &Part,
    planned: &Planned,
    cancel: &AtomicBool,
    memo: &ReplayMemo,
) -> Qualification {
    use Qualification::*;
    let mut bindings = RotaryBindings::default();
    for program in &planned.programs {
        if program.toolpaths.is_empty() {
            continue;
        }
        if has_collision(planned, &program.setup)
            || program.omitted.values().any(|gaps| !gaps.is_empty())
        {
            return Incomplete;
        }
        let result = (|| {
            let prepared = Prepared::prepare(part, planned, program, None, true)?;
            let meshes: Vec<_> = prepared.fixtures.iter().map(|f| f.as_mesh()).collect();
            prepared
                .inputs(&meshes, false)
                .request(true)
                .select(cancel, memo.is_enabled().then(|| motion_memo(memo)))
        })();
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Canceled;
        }
        match result {
            Ok(selected) => {
                if !bindings.insert(program.setup.clone(), selected) {
                    return Incomplete;
                }
            }
            Err(ChainError::Lowering(LoweringError::Canceled)) => return Canceled,
            Err(ChainError::Lowering(
                LoweringError::MachineCollision { at, .. }
                | LoweringError::TravelExceeded { at, .. }
                | LoweringError::WindingExhausted { at }
                | LoweringError::Singular { at }
                | LoweringError::OrientationTolerance { at }
                | LoweringError::RepositionBlocked { at },
            )) => {
                return Retry {
                    setup: program.setup.clone(),
                    operation: at.op_id.0,
                };
            }
            Err(_) => return Incomplete,
        }
    }
    Accepted(bindings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Document, Engine, EngineOptions, PlanControl, PostRequest, SimControl};
    use serde_json::json;

    fn indexed(angle: f64) -> Document {
        let job = serde_json::from_value(json!({
            "machine":"xyza-table", "material":"aluminum", "workholding":"none",
            "stock":{"kind":"relative","xMin":0., "xMax":0., "yMin":1., "yMax":1., "zMin":1., "zMax":1.},
            "setups":[{"id":"top","work_offset":"G54",
                "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
                "origin":{"reference":"part","x":"center","y":"center","z":"partTop"}}],
            "operations":[{"id":"47c64c77-c46b-4f1d-94c1-b5fe700bb133","setup":"top","kind":"facing","enabled":true,
                "orientation":{"kind":"rotary","a":angle},
                "targets":{},"overrides":{"tool":"em4"}}]
        })).unwrap();
        Document::new(
            crate::Part::from_step(include_bytes!(
                "../../../../cam/fixtures/step-units/cube-mm.step"
            ))
            .unwrap(),
            job,
        )
    }

    #[test]
    fn bound_index_is_used_for_replay_and_export_and_rejected_on_other_inputs() {
        let engine = Engine::new(EngineOptions::default());
        let doc = indexed(90.);
        let plan = engine.plan(&doc, &PlanControl::default()).unwrap();
        let cancel = AtomicBool::new(false);
        let Qualification::Accepted(bindings) =
            qualify_rotary(doc.part().inner(), plan.planned(), &cancel, &engine.replay)
        else {
            panic!("indexed schedule not qualified")
        };
        let bound = plan
            .planned()
            .checked_selection("top")
            .unwrap()
            .expect("real setup motion");
        let before = engine.replay.lowering_counts();
        let verification = engine.verify(&doc, &plan, &SimControl::default()).unwrap();
        let posted = engine
            .evaluate_post(&doc, &plan, &verification, &PostRequest::default())
            .unwrap();
        assert_eq!(engine.replay.lowering_counts(), before);
        assert_eq!(posted.files.len(), 1, "{:?}", posted.decisions);
        assert!(bound.checked(None).is_err());
        let lowering = verification.setups()[0].replay().lowering.as_ref().unwrap();
        assert_eq!(
            lowering.evidence.motion.is_some(),
            engine.replay.is_enabled()
        );
        let other = indexed(-90.);
        let mut changed = chipwise_cam::Planner::default()
            .plan_with_stock_checks(
                other.part().inner(),
                other.job().clone(),
                engine.strategies(),
            )
            .unwrap();
        changed.bind_motion(bindings).unwrap();
        let result = LoweredSetup::build(
            other.part().inner(),
            &changed,
            &changed.programs[0],
            Some(&cancel),
        );
        assert!(
            matches!(result,Err(ChainError::Input(reason)) if reason.contains("no longer matches"))
        );
        let fresh = Engine::new(EngineOptions::default());
        let independent = fresh.plan(&doc, &PlanControl::default()).unwrap();
        let verification = fresh
            .verify(&doc, &independent, &SimControl::default())
            .unwrap();
        assert_eq!(
            fresh
                .evaluate_post(&doc, &independent, &verification, &PostRequest::default())
                .unwrap(),
            posted
        );
    }
}
