use chipwise_toolpath::ToolpathDocument;

use super::*;
use crate::{Planner, analyse_step, simulate};

const SAMPLE: &[u8] = include_bytes!("../../../../cam/fixtures/step-units/cube-mm.step");

#[test]
fn operation_choice_overrides_the_job_default() {
    let mut job = Job::default();
    let mut operation = Operation::default();
    assert_eq!(job.effective_engine(&operation), Engine::Camlib);
    job.engine = Some(Engine::Next);
    assert_eq!(job.effective_engine(&operation), Engine::Next);
    operation.engine = Some(Engine::Camlib);
    assert_eq!(job.effective_engine(&operation), Engine::Camlib);
    job.engine = Some(Engine::Camlib);
    operation.engine = Some(Engine::Next);
    assert_eq!(job.effective_engine(&operation), Engine::Next);
}

#[test]
fn legacy_jobs_and_unavailable_next_keep_the_same_camlib_motion() {
    let part = analyse_step(SAMPLE).unwrap();
    let mut planner = Planner::default();
    let old: Job = serde_json::from_str("{}").unwrap();
    let recognized = planner.plan_preview(&part, old).unwrap();
    let old_job = serde_json::to_value(&recognized.job).unwrap();
    assert!(old_job.get("engine").is_none());
    let baseline = planner
        .plan_preview(&part, serde_json::from_value(old_job.clone()).unwrap())
        .unwrap();
    assert!(baseline.job.operations.iter().any(|op| op.kind == "facing"));
    let mut explicit_camlib = old_job.clone();
    explicit_camlib["engine"] = json!("camlib");
    explicit_camlib["operations"][0]["engine"] = json!("camlib");
    let explicit = planner
        .plan_preview(&part, serde_json::from_value(explicit_camlib).unwrap())
        .unwrap();
    assert!(
        serde_json::to_vec(&baseline.plan).unwrap() == serde_json::to_vec(&explicit.plan).unwrap(),
        "an explicit camlib choice changed the legacy plan"
    );
    assert!(
        program_bytes(&baseline) == program_bytes(&explicit),
        "an explicit camlib choice changed the legacy program"
    );

    let mut next_job: Job = serde_json::from_value(old_job).unwrap();
    next_job.engine = Some(Engine::Next);
    let fallback = planner.plan_preview(&part, next_job).unwrap();
    assert!(
        program_bytes(&baseline) == program_bytes(&fallback),
        "the unavailable Next choice changed the legacy program"
    );
    assert_eq!(baseline.export.eligible, fallback.export.eligible);
    for ((operation, former), outcome) in fallback
        .job
        .operations
        .iter()
        .zip(&baseline.job.operations)
        .zip(&fallback.operation_outcomes)
    {
        assert_eq!(operation.status, former.status);
        assert_eq!(operation.reason, former.reason);
        assert_eq!(
            outcome["engineNote"],
            format!(
                "Next is unavailable for operation kind {}. Using camlib.",
                operation.kind
            )
        );
    }
    simulate(&fallback);
    let mut cache = Vec::new();
    fallback.write_cache(&mut cache).unwrap();
    let restored = Planned::read_cache(&cache).unwrap();
    assert_eq!(restored.job.engine, Some(Engine::Next));
    assert_eq!(restored.operation_outcomes, fallback.operation_outcomes);
    assert_eq!(program_bytes(&restored), program_bytes(&fallback));
}

fn program_bytes(planned: &Planned) -> Vec<Vec<u8>> {
    planned
        .programs
        .iter()
        .map(|setup| serde_json::to_vec(&setup.program).unwrap())
        .collect()
}

struct TestPlanner(Toolpath);

impl NextPlanner for TestPlanner {
    fn plan(&self, input: NextPlanInput<'_>) -> Result<Toolpath, NextPlanError> {
        assert_eq!(input.operation.kind, "facing");
        assert_eq!(input.operation.setup, input.setup.id);
        assert!(input.stock_bounds.max[2] > input.part.bbox.max[2]);
        assert!(!input.tools.is_empty());
        assert!(input.machine.max_feed_mm_min > 0.);
        let mut path = self.0.clone();
        path.op.0.clone_from(&input.operation.id);
        Ok(path)
    }
}

#[test]
fn registered_operation_is_planned_with_next_and_kept_out_of_camlib_motion() {
    let part = analyse_step(SAMPLE).unwrap();
    let mut planner = Planner::default();
    let baseline = planner.plan_preview(&part, Job::default()).unwrap();
    let mut job = baseline.job;
    let facing = job
        .operations
        .iter_mut()
        .find(|op| op.kind == "facing")
        .unwrap();
    facing.engine = Some(Engine::Next);
    let id = facing.id.clone();
    let mut fixture = ToolpathDocument::from_json_str(include_str!(
        "../../../chipwise-toolpath/tests/fixtures/valid/contour.json"
    ))
    .unwrap();
    let mut registry = NextRegistry::default();
    registry.register("facing", TestPlanner(fixture.toolpaths.remove(0)));
    let planned = planner
        .plan_preview_with_registry(&part, job, &registry)
        .unwrap();
    let outcome = planned
        .operation_outcomes
        .iter()
        .find(|op| op["id"] == id)
        .unwrap();
    assert_eq!(outcome["status"], "preview");
    let toolpath: Toolpath = serde_json::from_value(outcome["toolpath"].clone()).unwrap();
    assert_eq!(toolpath.op.0, id);
    assert_eq!(
        toolpath,
        registry.plan_operation(&part, &planned, &id).unwrap()
    );
    toolpath.validate(&ValidateOptions::default()).unwrap();
    assert!(!planned.export.eligible);
    assert!(
        planned
            .programs
            .iter()
            .flat_map(|setup| &setup.motions)
            .all(|motion| motion.operation != id)
    );
}
