//! Bounded manual corrections must reach real camlib generation without changing
//! the authoritative plan. All geometry and cutting data here are frozen examples.
use chipwise_project::ProjectDocument;
use serde_json::{Value, json};
use std::{fs, path::PathBuf};
use step2cam::{job, manual_geometry::resolve_feature_inputs, runtime};

fn fixture(path: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(path);
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn hole_definition(center: [f64; 2]) -> Value {
    json!({"kind":"hole","units":"mm","space":"setup","setupId":"top",
        "center":center,"diameter":6.6,"top_z":-1.,"bottom_z":-11.,"bottom":"through","exit_clear_mm":9.})
}

fn feature(id: &str, definition: Value) -> Value {
    json!({"id":id,"kind":"hole","fieldOrigins":{"kind":"user"},
        "geometry":{"selection":"manual","definition":definition,"resolution":{"status":"resolved"}}})
}

fn manual_hole() -> Value {
    json!({"id":"manual-hole-operation","kind":"holes","toolId":"drill6.6",
        "featureIds":["manual-hole-A"],"features":[],"fieldOrigins":{"kind":"user","toolId":"user"},
        "featureDefinitions":[feature("manual-hole-A",hole_definition([22.108792822,17.]))]})
}

fn plan(operation: Value) -> Value {
    let sample = fixture("tests/fixtures/browser-cam/vise-plate.json");
    let mut setup = sample["setup"].clone();
    setup["operations"] = json!([operation]);
    json!({"format":"specify-cam-plan","version":1,"units":"mm","source":sample["source"],
        "part":{"min":[-50.,-30.,-5.],"max":[50.,30.,5.]},"setups":[setup],
        "covered_by_roughing":[],"skipped":[],"warnings":[]})
}

fn generate(plan: &Value) -> Value {
    let analysis = fixture("tests/fixtures/plate.analysis.json");
    let mesh = fixture("tests/fixtures/plate.mesh.json");
    let library = fixture("examples/tools.example.json");
    let original = plan.clone();
    let prepared = runtime::create_job(&analysis, &mesh, &library, &json!({"plan":plan})).unwrap();
    let results: Vec<_> = prepared["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|task| runtime::run_task(task).unwrap())
        .collect();
    let result = runtime::finish_job(&prepared, &results).unwrap();
    assert_eq!(plan, &original);
    assert_eq!(result["plan"], original);
    result
}

#[test]
fn explicit_missed_hole_replaces_all_geometry_and_reaches_selected_drill() {
    let operation = manual_hole();
    let original = operation.clone();
    let resolved = resolve_feature_inputs(&operation, "top").unwrap();
    assert_eq!(operation, original);
    assert_eq!(resolved["centers"], json!([[22.108792822, 17.]]));
    assert_eq!(resolved["diameter"], 6.6);
    let (jobs, notes) =
        job::jobs(&plan(operation), &fixture("examples/tools.example.json")).unwrap();
    assert_eq!(jobs.len(), 1, "{notes:?}");
    let built = &jobs[0].manifest["operations"][0];
    assert_eq!(built["id"], "manual-hole-operation");
    assert_eq!(built["kind"], "drilling");
    assert_eq!(built["tool"], "drill6.6");
    assert_eq!(built["centers_mm"], json!([[22.108792822, 17.]]));
}

#[test]
fn manual_hole_generates_checked_nc_on_real_plate_with_same_fixture_solids() {
    let result = generate(&plan(manual_hole()));
    assert_eq!(
        result["operationOutcomes"][0]["status"], "generated",
        "{result}"
    );
    assert_eq!(
        result["operationOutcomes"][0]["featureIds"][0],
        "manual-hole-A"
    );
    let program = &result["programs"][0];
    let nc = program["nc"].as_str().unwrap();
    assert!(nc.contains("X22.109 Y17"), "{nc}");
    assert_eq!(
        program["checks"]["restricted_linuxcnc_modal_readback"],
        "passed"
    );
}

#[test]
fn user_operation_values_win_over_feature_defaults_and_feature_layers_win_over_manual_definition() {
    let mut operation = manual_hole();
    operation["featureDefinitions"][0]["diameter"] = json!(8.);
    operation["featureDefinitions"][0]["fieldOrigins"]["diameter"] = json!("user");
    assert_eq!(
        resolve_feature_inputs(&operation, "top").unwrap()["diameter"],
        8.
    );
    operation["diameter"] = json!(4.2);
    operation["fieldOrigins"]["diameter"] = json!("user");
    operation["centers"] = json!([[30., 25.]]);
    operation["fieldOrigins"]["centers"] = json!("tool");
    operation["exit_clear_mm"] = json!(9.);
    operation["fieldOrigins"]["exit_clear_mm"] = json!("user");
    let resolved = resolve_feature_inputs(&operation, "top").unwrap();
    assert_eq!(resolved["diameter"], 4.2);
    assert_eq!(resolved["centers"], json!([[30., 25.]]));
}

#[test]
fn incomplete_wrong_frame_and_ambiguous_manual_selections_refuse_instead_of_reusing_old_inputs() {
    let operation = manual_hole();
    for field in ["center", "diameter", "top_z", "bottom_z", "bottom"] {
        let mut broken = operation.clone();
        broken["featureDefinitions"][0]["geometry"]["definition"]
            .as_object_mut()
            .unwrap()
            .remove(field);
        assert!(
            resolve_feature_inputs(&broken, "top").is_err(),
            "missing {field}"
        );
    }
    let mut wrong = operation.clone();
    wrong["featureDefinitions"][0]["geometry"]["definition"]["setupId"] = json!("other-side");
    assert!(resolve_feature_inputs(&wrong, "top").is_err());
    wrong = operation.clone();
    wrong["featureDefinitions"][0]["geometry"]["resolution"]["status"] = json!("ambiguous");
    assert!(resolve_feature_inputs(&wrong, "top").is_err());
    wrong = operation;
    wrong["featureDefinitions"][0]["geometry"]["definition"]["top_z"] = json!(-20.);
    assert!(resolve_feature_inputs(&wrong, "top").is_err());
    let result = generate(&plan(wrong));
    assert_eq!(result["operationOutcomes"][0]["status"], "refused");
    assert_eq!(result["export"]["eligible"], false);
}

#[test]
fn grouped_holes_require_consistent_parameters_and_explicit_center_association() {
    let mut operation = manual_hole();
    operation["featureDefinitions"]
        .as_array_mut()
        .unwrap()
        .push(feature("manual-hole-B", hole_definition([82., 47.])));
    let resolved = resolve_feature_inputs(&operation, "top").unwrap();
    assert_eq!(
        resolved["centers"],
        json!([[22.108792822, 17.], [82., 47.]])
    );
    operation["featureDefinitions"][1]["geometry"]["definition"]["diameter"] = json!(5.);
    assert!(
        resolve_feature_inputs(&operation, "top")
            .unwrap_err()
            .contains("split")
    );
    operation["featureDefinitions"][1] = json!({"id":"uncorrected-B","geometry":{"selection":"automatic","resolution":{"status":"resolved"}}});
    assert!(resolve_feature_inputs(&operation, "top").is_err());
}

#[test]
fn stale_exit_clearance_from_an_old_center_is_not_reused_for_a_manual_hole() {
    let mut operation = manual_hole();
    operation["exit_clear_mm"] = json!(0.01);
    operation["featureDefinitions"][0]["geometry"]["definition"]
        .as_object_mut()
        .unwrap()
        .remove("exit_clear_mm");
    assert!(
        resolve_feature_inputs(&operation, "top")
            .unwrap_err()
            .contains("exit_clear_mm")
    );
    operation["featureDefinitions"][0]["geometry"]["definition"]["exit_clear_mm"] = json!(4.);
    assert_eq!(
        resolve_feature_inputs(&operation, "top").unwrap()["exit_clear_mm"],
        4.
    );
}

#[test]
fn changed_detected_geometry_cannot_reuse_old_exit_evidence_even_without_feature_definitions() {
    let base = json!({"id":"corrected-operation","kind":"holes","diameter":6.6,"top_z":-1.,"bottom_z":-11.,"bottom":"through","centers":[[22.,17.]],"exit_clear_mm":9.});
    for field in ["centers", "diameter", "top_z", "bottom_z", "bottom"] {
        let mut operation = base.clone();
        operation["fieldOrigins"][field] = json!("user");
        assert!(
            resolve_feature_inputs(&operation, "top")
                .unwrap_err()
                .contains("old detected clearance")
        );
        operation["fieldOrigins"]["exit_clear_mm"] = json!("user");
        assert!(resolve_feature_inputs(&operation, "top").is_ok());
    }
}

fn polygon_operation(kind: &str) -> Value {
    json!({"id":format!("manual-{kind}-operation"),"kind":kind,"toolId":"em6","top_z":0.,"floor_z":-3.,
        "featureIds":[],"regionIds":["manual-region-A"],"regions":[{"id":"manual-region-A","geometry":{
            "selection":"manual","resolution":{"status":"resolved"},"definition":{
                "kind":"polygon","units":"mm","space":"setup","setupId":"top",
                "outer":[[40.,20.],[64.,20.],[64.,44.],[40.,44.]],"holes":[]}}}]})
}

#[test]
fn explicit_polygon_pocket_and_contour_both_generate_paths_with_selected_tool() {
    for kind in ["pocket", "contour"] {
        let planned = plan(polygon_operation(kind));
        let (jobs, notes) = job::jobs(&planned, &fixture("examples/tools.example.json")).unwrap();
        assert_eq!(jobs.len(), 1, "{kind}: {notes:?}");
        assert_eq!(jobs[0].manifest["operations"][0]["kind"], kind);
        assert_eq!(jobs[0].manifest["operations"][0]["tool"], "em6");
        let result = generate(&planned);
        assert_eq!(
            result["operationOutcomes"][0]["status"], "generated",
            "{kind}: {result}"
        );
        assert!(result["programs"][0]["nc"].as_str().unwrap().contains("G1"));
    }
}

#[test]
fn manual_project_save_reopen_resolve_and_generate_keeps_durable_targets() {
    let mut document = fixture("packages/project/example-project.json");
    let sample = fixture("tests/fixtures/browser-cam/vise-plate.json");
    document["features"][0]["id"] = json!("manual-hole-A");
    document["features"][0]["origin"] = json!("manual");
    document["features"][0]["geometry"]["selection"] = json!("manual");
    document["features"][0]["geometry"]["definition"] = hole_definition([22.108792822, 17.]);
    document["features"][0]["values"] = json!({"kind":{"user":"hole"}});
    document["setups"][0]["id"] = json!("top");
    document["setups"][0]["fixtures"] = sample["setup"]["fixtures"].clone();
    document["setups"][0]["frame"]["origin"] = sample["setup"]["origin_model"].clone();
    for field in ["stock", "rotation", "origin_model", "zero"] {
        document["setups"][0]["values"][field] = json!({"auto":sample["setup"][field]});
    }
    document["operations"][0]["id"] = json!("manual-hole-operation");
    document["operations"][0]["origin"] = json!("manual");
    document["operations"][0]["setupId"] = json!("top");
    document["operations"][0]["featureIds"] = json!(["manual-hole-A"]);
    document["operations"][0]["values"] =
        json!({"kind":{"user":"holes"},"toolId":{"user":"drill6.6"}});
    let project = ProjectDocument::from_json(&document.to_string()).unwrap();
    let saved = project.to_json().unwrap();
    let reopened = ProjectDocument::from_json(&saved).unwrap();
    assert_eq!(
        project.fingerprint().unwrap(),
        reopened.fingerprint().unwrap()
    );
    let result = generate(&reopened.resolved_plan().unwrap());
    assert_eq!(
        result["operationOutcomes"][0]["status"], "generated",
        "{result}"
    );
    assert_eq!(
        result["operationOutcomes"][0]["featureIds"][0],
        "manual-hole-A"
    );
    assert_eq!(reopened.to_json().unwrap(), saved);
}
