use camlib::motion::MoveKind;
use chipwise_cam::{Job, OperationTargets, Planned, Planner, analyse_step, operation_catalog};
use serde_json::{Value, json};

const CUBE: &[u8] = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
const MOLD: &[u8] = include_bytes!("../../../cam/samples/mold.step");
const MANIFOLD: &[u8] = include_bytes!("../../../cam/samples/manifold.step");

fn outcome<'a>(planned: &'a Planned, id: &str) -> &'a Value {
    planned
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == id)
        .expect("operation outcome")
}

fn post(planned: &Planned) -> String {
    let processor = chipwise_post::lookup("linuxcnc").unwrap();
    processor
        .post(
            &planned.programs[0].program,
            &planned.effective_post_options,
        )
        .unwrap()
        .text
}

#[test]
fn every_editable_facing_parameter_changes_the_plan_or_explains_its_refusal() {
    let part = analyse_step(CUBE).unwrap();
    let mut planner = Planner::default();
    let job: Job = serde_json::from_value(json!({
        "stock":{"kind":"offset","sides":2,"top":3},
        "setups":[{"id":"top","side":"top"}]
    }))
    .unwrap();
    let mut job = planner.plan_preview(&part, job).unwrap().job;
    let facing = job
        .operations
        .iter()
        .find(|op| op.kind == "facing")
        .unwrap()
        .id
        .clone();
    for op in &mut job.operations {
        op.enabled = op.id == facing;
    }
    let baseline = planner.plan_preview(&part, job.clone()).unwrap();
    let before = post(&baseline);
    let catalog = operation_catalog();
    let fields = catalog
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == "facing")
        .unwrap()["editable_params"]
        .as_array()
        .unwrap();
    for field in fields.iter().map(|name| name.as_str().unwrap()) {
        let value = match field {
            "spindle_rpm" => json!(4200),
            "feed_mm_min" => json!(321.),
            // Stickout changes the assembly envelope. A requested projection
            // shorter than the facing cut must be rejected during planning.
            "stickout_mm" => json!(0.5),
            "tool" => json!("em8"),
            "plunge_mm_min" => json!(173.),
            "stepdown_mm" => json!(0.31),
            "stepover_mm" => json!(0.71),
            "floor_z_mm" => json!(-1.9),
            "surface_finish_ra" => json!(0.001),
            "pattern" => json!("offset"),
            "pass_angle_deg" => json!(23.),
            "linking" => json!("one-way"),
            "cut_direction" => json!("conventional"),
            "clearance_z_mm" => json!(14.),
            _ => panic!("add a test edit for {field}"),
        };
        let mut edited = job.clone();
        edited
            .operations
            .iter_mut()
            .find(|op| op.id == facing)
            .unwrap()
            .overrides
            .insert(field.into(), value);
        let changed = planner.plan_preview(&part, edited).unwrap();
        let result = outcome(&changed, &facing);
        match result["status"].as_str() {
            Some("generated") => {
                assert!(
                    changed.programs[0].program.events != baseline.programs[0].program.events,
                    "ignored {field}"
                );
                assert_ne!(post(&changed), before, "post ignored {field}");
            }
            Some("refused" | "noTool") => assert!(
                result["reason"]
                    .as_str()
                    .is_some_and(|reason| !reason.is_empty()),
                "unexplained refusal of {field}: {result}"
            ),
            status => panic!("unexpected outcome for {field}: {status:?}, {result}"),
        }
    }
}

#[test]
fn mold_finish_depth_edit_requires_the_tool_to_reach() {
    let part = analyse_step(MOLD).unwrap();
    let mut planner = Planner::default();
    let mut job: Job = serde_json::from_value(json!({
        "machine_overrides":{"powerKw":0.8,"rpmMin":6000,"rpmMax":24000},
    }))
    .unwrap();
    let baseline = planner.plan_preview(&part, job.clone()).unwrap();
    let target = baseline.plan["setups"][0]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|geometry| geometry["ball_rest"] == true)
        .expect("mold has a ball rest finishing pass");
    let id = target["id"].as_str().unwrap();
    job = baseline.job.clone();
    let rest = job.operations.iter_mut().find(|op| op.id == id).unwrap();
    rest.overrides.insert("tool".into(), json!("bm3"));
    rest.overrides.insert("floor_z_mm".into(), json!(-13.));
    let edited = planner.plan_preview(&part, job).unwrap();
    let result = outcome(&edited, id);
    assert_eq!(result["status"], "refused", "{result}");
    let reason = result["reason"].as_str().unwrap();
    assert!(
        reason.contains("Z -13.00") && reason.contains("usable reach"),
        "{reason}"
    );
    let rest = edited.job.operations.iter().find(|op| op.id == id).unwrap();
    assert_eq!(rest.params["floor_z_mm"]["valid"], false);
    assert!(!edited.export.eligible);
    assert!(
        !edited
            .programs
            .iter()
            .flat_map(|setup| &setup.motions)
            .any(|motion| motion.operation == id)
    );
    assert!(post(&baseline).lines().any(|line| line == "M2"));
}

#[test]
fn edited_chamfer_edges_and_cutting_parameters_survive_replanning() {
    let part = analyse_step(MANIFOLD).unwrap();
    let mut planner = Planner::default();
    let job: Job = serde_json::from_value(json!({
        "prefs":{"autoChamfer":true},
    }))
    .unwrap();
    let baseline = planner.plan_preview(&part, job).unwrap();
    let geometries = baseline.plan["setups"][0]["operations"].as_array().unwrap();
    let deburr = geometries
        .iter()
        .find(|op| op["kind"] == "edge_chamfer" && op["target_key"] == "job-deburr")
        .expect("manifold offers edge deburring");
    let id = deburr["id"].as_str().unwrap();
    let edges: Vec<String> = deburr["regions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|region| region["target_filter"] == "allOuterTopEdges")
        .flat_map(|region| region["edge_ids"].as_array().unwrap())
        .take(2)
        .map(|edge| edge.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(edges.len(), 2);
    let mut job = baseline.job;
    let op = job.operations.iter_mut().find(|op| op.id == id).unwrap();
    op.overrides.insert("tool".into(), json!("cm6"));
    op.overrides.insert("width_mm".into(), json!(0.35));
    op.set_targets(OperationTargets {
        edges: vec![edges[0].clone()],
        ..Default::default()
    });
    let selected = planner.plan_preview(&part, job).unwrap();
    let cuts = |planned: &Planned| {
        planned
            .programs
            .iter()
            .flat_map(|setup| &setup.motions)
            .filter(|motion| motion.operation == id && motion.kind == MoveKind::Cut)
            .count()
    };
    let first_cut_count = cuts(&selected);
    assert!(first_cut_count > 0);
    let mut job = selected.job;
    job.operations
        .iter_mut()
        .find(|op| op.id == id)
        .unwrap()
        .set_targets(OperationTargets {
            edges: edges.clone(),
            ..Default::default()
        });
    let edited = planner.plan_preview(&part, job).unwrap();
    let reopened_job = serde_json::from_value(serde_json::to_value(&edited.job).unwrap()).unwrap();
    let reopened = planner.plan_preview(&part, reopened_job).unwrap();
    for planned in [&edited, &reopened] {
        let op = planned
            .job
            .operations
            .iter()
            .find(|op| op.id == id)
            .unwrap();
        assert_eq!(op.overrides["width_mm"], 0.35);
        assert_eq!(op.overrides["tool"], "cm6");
        assert_eq!(outcome(planned, id)["status"], "generated", "{op:?}");
        assert_eq!(op.params["width_mm"]["value"], 0.35);
        assert_eq!(op.calculated.as_ref().unwrap()["effective"]["tool"], "cm6");
        let geometry = planned.plan["setups"][0]["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["id"] == id)
            .unwrap();
        assert_eq!(geometry["edge_ids"], json!(edges));
        assert!(
            cuts(planned) > first_cut_count,
            "added edge generates no cuts"
        );
        assert!(post(planned).contains("T11"));
    }
}
