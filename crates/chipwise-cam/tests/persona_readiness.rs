mod common;

use chipwise_cam::{
    Job, OperationTargets, Planner, Setup, Workholding, analyse_step, plan, simulate,
};
use serde_json::{Value, json};

#[test]
fn verified_manifold_residual_is_a_readiness_warning_with_a_repair() {
    let part = analyse_step(include_bytes!("../../../cam/samples/manifold.step")).unwrap();
    let planned = plan(&part, common::with_manifold_cutter(Job::default())).unwrap();
    assert!(planned.programs.iter().any(|setup| setup.posted.is_some()));
    let warnings = planned.readiness["warnings"].as_array().unwrap();
    assert!(
        warnings.iter().any(|issue| {
            issue["kind"] == "left"
                && issue["severity"] == "warning"
                && issue["depth_mm"].as_f64().is_some_and(|depth| depth > 0.1)
                && issue["fix"]["patch"]["kind"].is_string()
        }),
        "{warnings:?}"
    );
    for id in ["rest", "restRough", "pencil"] {
        let reason = chipwise_cam::unavailable_operation_reason(id).unwrap();
        assert!(
            chipwise_cam::operation_catalog()
                .as_array()
                .unwrap()
                .iter()
                .any(|kind| kind["id"] == id
                    && kind["available"] == false
                    && kind["reason"] == reason)
        );
    }
}

#[test]
fn flat_bottom_drill_suggests_and_accepts_a_following_helical_cleanup() {
    let part = analyse_step(include_bytes!("../../../cam/samples/bracket.step")).unwrap();
    let library = chipwise_cam::cutting::default_library();
    let tools = library["tools"].as_array().unwrap();
    let mut mill = tools
        .iter()
        .find(|tool| tool["id"] == "em6")
        .unwrap()
        .clone();
    mill["id"] = json!("flat-floor-mill");
    mill["number"] = json!(79);
    mill["length_register"] = json!(79);
    mill["diameter"] = json!(3.5);
    mill["flute_length"] = json!(30.0);
    mill["stickout"] = json!(35.0);
    let drill = tools
        .iter()
        .find(|tool| tool["type"] == "drill" && tool["diameter"] == 4.2)
        .unwrap();
    let mut planner = Planner::default();
    let base = planner
        .plan_preview(
            &part,
            Job {
                workholding: Some(Workholding::None),
                setups: vec![Setup::default()],
                ..Job::default()
            },
        )
        .unwrap();
    let group = base.plan["setups"][0]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["kind"] == "holes" && op["bottom"] == "flat" && op["diameter"] == 4.2)
        .unwrap();
    let id = group["id"].as_str().unwrap();
    let mut job = base.job.clone();
    let drill_order = job.operations.iter().find(|op| op.id == id).unwrap().order;
    job.tool_library.tools.push(mill);
    for op in &mut job.operations {
        op.enabled = op.setup == "top" && op.order <= drill_order;
        if op.id == id {
            op.overrides.insert("tool".into(), drill["id"].clone());
        }
    }
    let drilled = planner.plan_preview(&part, job).unwrap();
    let report = simulate(&drilled);
    let repair = report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|issue| {
            let fix = &issue["fix"]["patch"];
            (issue["severity"] == "warning"
                && fix["kind"] == "bore"
                && fix["toolId"] == "flat-floor-mill")
                .then_some(fix)
        })
        .expect("verified stock needs a drill-then-bore repair");
    assert_eq!(repair["after"], id);
    let targets: OperationTargets = serde_json::from_value(repair["targets"].clone()).unwrap();
    let feature = repair["targets"]["features"][0].as_str().unwrap();
    let mut job = drilled.job;
    let cleanup = job
        .add_operation(
            "bore",
            "top",
            targets,
            Some(id),
            [("tool".into(), repair["toolId"].clone())]
                .into_iter()
                .collect(),
        )
        .unwrap();
    let finished = plan(&part, job).unwrap();
    let op = finished
        .job
        .operations
        .iter()
        .find(|op| op.id == cleanup)
        .unwrap();
    assert_eq!(op.status.as_deref(), Some("generated"), "{:?}", op.reason);
    let program = finished.programs[0].posted.as_ref().unwrap();
    assert!(program.text.contains("G81"));
    assert!(program.text.contains("T79"));
    assert!(
        program
            .text
            .lines()
            .any(|line| line.starts_with("G2 ") || line.starts_with("G3 "))
    );
    assert_eq!(
        op.calculated.as_ref().and_then(|data| data.get("tool")),
        Some(&Value::String("flat-floor-mill".into()))
    );
    assert!(
        finished.readiness["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|issue| { issue["op"] != id || issue["feature"] != feature })
    );
}
