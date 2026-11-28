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
    for id in ["rest", "restRough"] {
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

#[test]
fn adding_t38_reports_the_auto_strategy_change_and_duplicate_bore() {
    let part = analyse_step(include_bytes!("../../../cam/samples/bracket.step")).unwrap();
    let mut planner = Planner::default();
    let base = planner.plan_preview(&part, Job {
        workholding: Some(Workholding::None),
        setups: vec![Setup::default()],
        ..Job::default()
    }).unwrap();
    let group = base.plan["setups"][0]["operations"].as_array().unwrap().iter()
        .find(|op| op["kind"] == "holes" && op["bottom"] == "flat" && op["diameter"] == 4.2)
        .unwrap();
    let id = group["id"].as_str().unwrap();
    let targets: OperationTargets = serde_json::from_value(json!({"features":group["features"]})).unwrap();
    fn find<'a>(planned: &'a chipwise_cam::Planned, id: &str) -> &'a chipwise_cam::Operation {
        planned.job.operations.iter().find(|op| op.id == id).unwrap()
    }
    let mut job = base.job.clone();
    let drill = find(&base, id).calculated.as_ref().unwrap()["tool"].clone();
    assert_eq!(find(&base, id).calculated.as_ref().unwrap()["operation_kind"], "drilling");
    let drill_order = find(&base, id).order;
    for op in &mut job.operations {
        op.enabled = op.setup == "top" && op.order <= drill_order;
    }
    let library = chipwise_cam::cutting::default_library();
    let mut mill = library["tools"].as_array().unwrap().iter()
        .find(|tool| tool["id"] == "em6").unwrap().clone();
    mill["id"] = json!("long-reach-4");
    mill["number"] = json!(38);
    mill["length_register"] = json!(38);
    mill["diameter"] = json!(4.);
    mill["flute_length"] = json!(30.);
    mill["stickout"] = json!(35.);
    job.tool_library.tools.push(mill);
    let extra = job.add_operation("bore", "top", targets, Some(id),
        [("tool".into(), json!("long-reach-4"))].into_iter().collect()).unwrap();
    let mut locked = job.clone();
    locked.operations.iter_mut().find(|op| op.id == id).unwrap()
        .overrides.insert("tool".into(), drill.clone());
    let locked = planner.plan_preview(&part, locked).unwrap();
    assert_eq!(find(&locked, id).params["tool"]["source"], "override");
    assert_eq!(find(&locked, id).calculated.as_ref().unwrap()["operation_kind"], "drilling");
    assert_eq!(find(&locked, id).calculated.as_ref().unwrap()["tool"], drill);
    assert!(simulate(&locked)["problems"].as_array().unwrap().iter()
        .all(|problem| problem["kind"] != "duplicateCut"));
    let switched = planner.plan_preview(&part, job).unwrap();
    let op = find(&switched, id);
    let calc = op.calculated.as_ref().unwrap();
    assert_eq!(calc["operation_kind"], "bore");
    assert!(calc["notes"].as_array().unwrap().iter().any(|note| {
        let note = note.as_str().unwrap();
        note.contains("Switched from drill to helical boring") && note.contains("T38")
    }));
    let report = simulate(&switched);
    let posted = chipwise_post::lookup("linuxcnc").unwrap()
        .post(&switched.programs[0].program, &switched.effective_post_options).unwrap();
    assert!(posted.text.contains("T38"));
    assert!(posted.text.lines().any(|line| line.starts_with("G2 ") || line.starts_with("G3 ")));
    assert!(report["problems"].as_array().unwrap().iter().any(|problem| {
        problem["kind"] == "duplicateCut"
            && problem["severity"] == "warning"
            && problem["op"] == extra
            && problem["with"] == id
    }), "{report}");
}
