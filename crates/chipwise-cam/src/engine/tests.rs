use chipwise_toolpath::ToolpathDocument;
use serde_json::json;

use super::*;
use crate::{NO_TOOLPATHS, OperationTargets, Planner, analyse_step};

const SAMPLE: &[u8] = include_bytes!("../../../../cam/fixtures/step-units/cube-mm.step");

#[test]
fn saved_engine_fields_are_ignored_in_an_empty_program() {
    let part = analyse_step(SAMPLE).unwrap();
    let mut planner = Planner::default();
    let baseline = planner.plan_preview(&part, Job::default()).unwrap();
    let mut old = serde_json::to_value(&baseline.job).unwrap();
    old["engine"] = json!("next");
    // Both camlib and next used to be persisted as strings.
    old["operations"][0]["engine"] = json!("next");

    let planned = planner
        .plan_preview(&part, serde_json::from_value(old).unwrap())
        .unwrap();
    let saved = serde_json::to_value(&planned.job).unwrap();
    assert!(saved.get("engine").is_none());
    assert!(saved["operations"][0].get("engine").is_none());
    assert_eq!(planned.operation_outcomes, baseline.operation_outcomes);
    assert!(!planned.has_toolpaths());
    assert_eq!(planned.export.blocking_reasons, [NO_TOOLPATHS]);
    assert_eq!(planned.readiness["state"], "empty");
    assert_eq!(planned.readiness["blockers"], json!([]));
    for op in &planned.job.operations {
        assert_eq!(op.status.as_deref(), Some("unavailable"));
        assert_eq!(
            op.reason.as_deref(),
            Some(format!("no strategy available yet for {}", op.kind).as_str())
        );
    }
}

struct TestPlanner(Toolpath);

impl NextPlanner for TestPlanner {
    fn plan(&self, input: NextPlanInput<'_>) -> Result<Toolpath, NextPlanError> {
        assert_eq!(input.operation.kind, "facing");
        assert_eq!(input.operation.setup, input.setup.id);
        assert_eq!(input.geometry["id"], input.operation.id);
        assert!(input.stock_bounds.max[2] > input.part.bbox.max[2]);
        assert!(!input.tools.is_empty());
        assert!(input.tool.is_some());
        assert!(input.operation.calculated.as_ref().unwrap()["feed_mm_min"].is_number());
        assert!(input.machine.max_feed_mm_min > 0.);
        let mut path = self.0.clone();
        path.op.0.clone_from(&input.operation.id);
        Ok(path)
    }
}

#[test]
fn registered_operations_contribute_canonical_toolpaths_in_job_order() {
    let part = analyse_step(SAMPLE).unwrap();
    let mut planner = Planner::default();
    let mut baseline = planner.plan_preview(&part, Job::default()).unwrap();
    let facing = baseline
        .job
        .operations
        .iter()
        .find(|op| op.kind == "facing")
        .unwrap();
    let first = facing.id.clone();
    let setup = facing.setup.clone();
    let second = baseline.job.duplicate_operation(&first).unwrap();
    let third = baseline
        .job
        .add_operation(
            "facing",
            &setup,
            OperationTargets::default(),
            Some(&second),
            Default::default(),
        )
        .unwrap();

    let local = baseline
        .job
        .operations
        .iter()
        .filter(|op| op.setup == setup)
        .map(|op| op.id.clone())
        .rev()
        .collect::<Vec<_>>();
    baseline.job.reorder_operations(&setup, &local).unwrap();
    baseline
        .job
        .operations
        .iter_mut()
        .find(|op| op.id == second)
        .unwrap()
        .enabled = false;

    let mut fixture = ToolpathDocument::from_json_str(include_str!(
        "../../../chipwise-toolpath/tests/fixtures/valid/contour.json"
    ))
    .unwrap();
    let mut registry = NextRegistry::default();
    registry.register("facing", TestPlanner(fixture.toolpaths.remove(0)));
    let planned = planner
        .plan_preview_with_registry(&part, baseline.job, &registry)
        .unwrap();
    let program = planned
        .programs
        .iter()
        .find(|program| program.setup == setup)
        .unwrap();
    let operation_ids = program
        .toolpaths
        .iter()
        .map(|toolpath| toolpath.op.0.as_str())
        .collect::<Vec<_>>();
    assert_eq!(operation_ids, [&third, &first]);
    assert!(planned.has_toolpaths());
    for path in &program.toolpaths {
        assert_eq!(
            path,
            &registry
                .plan_operation(&part, &planned, &path.op.0)
                .unwrap()
        );
        path.validate(&ValidateOptions::default()).unwrap();
    }
}
