use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    link::EntryStyle,
    pattern::TraceCurve,
    pipeline::{CollisionResponse, MoveFeeds, Projection},
};
use chipwise_geom::{
    Point2, Point3, Polyline2, Rigid, Unit3, glam::DQuat, tolerance::ToleranceBudget,
};
use chipwise_toolpath::{OpId, ToolId, ValidateOptions};
use serde_json::json;

use super::*;
use crate::{NO_TOOLPATHS, OperationTargets, Planner, analyse_step};

mod stock_timing;
mod surface;
mod timing;

const SAMPLE: &[u8] = include_bytes!("../../../../cam/fixtures/step-units/cube-mm.step");
const MOLD: &[u8] = include_bytes!("../../../../cam/samples/mold.step");

#[test]
fn production_registry_plans_the_mold_waterline_finish() {
    let part = analyse_step(MOLD).unwrap();
    let mut planner = Planner::default();
    let mut job = planner
        .plan_preview_with_registry(&part, Job::default(), &NextRegistry::default())
        .unwrap()
        .job;
    let finish = job
        .operations
        .iter_mut()
        .find(|op| op.kind == "waterline_finish")
        .unwrap();
    // Give the finishing regression the shallow band just below the part top.
    finish.overrides.insert("floor_z_mm".into(), json!(-1.25));
    let id = finish.id.clone();
    for operation in &mut job.operations {
        operation.enabled = operation.id == id;
    }
    let planned = planner.plan_preview(&part, job).unwrap();
    let registry = NextRegistry::production();
    assert!(registry.supports("parallel_finish"));
    let path = registry.plan_operation(&planned, &id).unwrap();
    assert!(path.cutting_length() > 0.0);
    path.validate(&ValidateOptions {
        budget: ToleranceBudget::finishing()
            .scaled_to(planned.job.finish_tolerance_mm)
            .unwrap(),
        ..ValidateOptions::default()
    })
    .unwrap();
}

#[test]
fn saved_engine_fields_are_ignored_in_an_empty_program() {
    let part = analyse_step(SAMPLE).unwrap();
    let mut planner = Planner::default();
    let registry = NextRegistry::default();
    let baseline = planner
        .plan_preview_with_registry(&part, Job::default(), &registry)
        .unwrap();
    let mut old = serde_json::to_value(&baseline.job).unwrap();
    old["engine"] = json!("next");
    // Both camlib and next used to be persisted as strings.
    old["operations"][0]["engine"] = json!("next");

    let planned = planner
        .plan_preview_with_registry(&part, serde_json::from_value(old).unwrap(), &registry)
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

struct TestPlanner;

impl NextPlanner for TestPlanner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        assert_eq!(input.operation.kind, "facing");
        assert_eq!(input.operation.setup, input.setup.id);
        assert_eq!(input.geometry["id"], input.operation.id);
        assert!(input.stock_bounds.max[2] > input.part.bbox.max[2]);
        assert!(!input.tools.is_empty());
        assert!(input.tool.is_some());
        assert!(input.operation.calculated.as_ref().unwrap()["feed_mm_min"].is_number());
        assert!(input.machine.max_feed_mm_min > 0.);
        let depth = input.part.bbox.max[2];
        let pattern = TraceCurve::new(
            Polyline2::new(vec![Point2::new(5., 10.), Point2::new(15., 10.)]).unwrap(),
            depth,
        );
        chain(
            &OpInput {
                op: OpId(input.operation.id.clone()),
                tool: ToolId(input.tool.unwrap()["id"].as_str().unwrap().into()),
                chart: &PlaneChart::new(
                    Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap(),
                ),
                region: None,
                pattern: &pattern,
                policy: &Fixed(Unit3::Z),
                projection: Default::default(),
                fit_located_arcs: false,
                collision_response: CollisionResponse::Fail,
                allowance: 0.1,
                depth,
                feeds: MoveFeeds {
                    cut: 120.,
                    lead: 100.,
                    plunge: 80.,
                    ramp: 100.,
                    link: 120.,
                    retract: 200.,
                    rapid: None,
                },
                clearance_margin: 4.,
                parameters: Default::default(),
            },
            LinkOptions {
                entry: vec![EntryStyle::RampAlongPass {
                    ramp_angle: 35_f64.to_radians(),
                }],
                ..LinkOptions::default()
            },
        )
    }
}

#[test]
fn registered_operations_contribute_canonical_toolpaths_in_job_order() {
    let part = analyse_step(SAMPLE).unwrap();
    let mut planner = Planner::default();
    let mut baseline = planner
        .plan_preview_with_registry(&part, Job::default(), &NextRegistry::default())
        .unwrap();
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

    let mut registry = NextRegistry::default();
    registry.register("facing", TestPlanner);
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
    assert_eq!(
        operation_ids,
        [&third, &first],
        "{:?}",
        planned.operation_outcomes
    );
    assert!(planned.has_toolpaths());
    let validation = ValidateOptions {
        budget: ToleranceBudget::finishing()
            .scaled_to(planned.job.finish_tolerance_mm)
            .unwrap(),
        ..ValidateOptions::default()
    };
    for path in &program.toolpaths {
        assert_eq!(path, registry.plan_operation(&planned, &path.op.0).unwrap());
        path.validate(&validation).unwrap();
    }
}
