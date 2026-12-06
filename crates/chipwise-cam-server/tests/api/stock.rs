use crate::common::*;

#[tokio::test]
async fn bracket_adaptive_bore_pick_skips_after_the_default_bore() {
    let (job, initial) = bracket().await;
    let top = &initial["setups"][0];
    let bore = ops(&initial)
        .find(|op| op["name"] == "Machine 1 × Ø20 mm")
        .unwrap();
    assert_eq!(bore["status"], "generated", "{bore}");

    // The workbench appends a new operation to the current setup.
    let result = job
        .edit(
            "POST",
            "/ops",
            json!({"kind":"adaptive","setup":top["id"],"targets":{"features":["holes:20"]}}),
            rev(&initial),
        )
        .await;
    let plan = job.plan(rev(&result)).await;
    assert_eq!(
        op_by_id(&plan, bore["id"].as_str().unwrap())["status"],
        "generated"
    );
    assert_bracket_flip_plans_after_skip(&job, &plan, &result["op"]["id"]).await;
}

#[tokio::test]
#[ignore = "Adaptive Wavefront leaves stock in the Ø20 mm bore, so the default bore still cuts"]
async fn bracket_default_bore_skips_after_adaptive_clears_it() {
    let (job, initial) = bracket().await;
    let top = &initial["setups"][0];
    let operations = top["ops"].as_array().unwrap();
    let index = operations
        .iter()
        .position(|op| op["name"] == "Machine 1 × Ø20 mm")
        .unwrap();
    let bore = &operations[index];
    assert_eq!(bore["status"], "generated", "{bore}");

    // Clear to finished size. The default roughing allowances would leave
    // genuine floor and wall stock for the bore to finish.
    let result = job
        .edit(
            "POST",
            "/ops",
            json!({
                "kind":"adaptive", "setup":top["id"], "after":operations[index - 1]["id"],
                "targets":{"features":["holes:20"]},
                "params":{"leaveWalls":0.0,"leaveFloors":0.0}
            }),
            rev(&initial),
        )
        .await;
    assert_eq!(result["op"]["status"], "generated", "{}", result["op"]);
    let plan = job.plan(rev(&result)).await;
    assert_bracket_flip_plans_after_skip(&job, &plan, &bore["id"]).await;
}

#[tokio::test]
async fn bracket_adaptive_bore_stock_warnings_are_grouped() {
    let (job, initial) = bracket().await;
    let bore = ops(&initial)
        .find(|op| op["name"] == "Machine 1 × Ø20 mm")
        .unwrap();
    // Keep the adaptive allowance in the bore so replay sees its rough skin.
    let disabled = job
        .edit(
            "PATCH",
            &format!("/ops/{}", bore["id"].as_str().unwrap()),
            json!({"enabled":false}),
            rev(&initial),
        )
        .await;
    let result = job
        .edit(
            "POST",
            "/ops",
            json!({
                "kind":"adaptive", "setup":initial["setups"][0]["id"],
                "targets":{"features":["holes:20"]}
            }),
            rev(&disabled),
        )
        .await;
    assert_eq!(result["op"]["status"], "generated", "{}", result["op"]);
    let report = job.verify(rev(&result)).await;
    assert_verification_passed(&report);
    let coverage = &report["finalStock"];
    assert_eq!(coverage["setup"], initial["setups"][1]["id"]);
    assert_eq!(coverage["flipLeftoverMaxMm"], 0.0);

    let mut features = std::collections::BTreeSet::new();
    let mut warned_volume = 0.0;
    for warning in report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|issue| issue["code"] == "predecessor_residual")
    {
        assert_eq!(warning["severity"], "warning");
        let feature = warning["nearestFeature"]["id"].as_str().unwrap();
        assert!(features.insert(feature), "duplicate warning for {feature}");
        assert!(warning["regionCount"].as_u64().unwrap() >= 1);
        warned_volume += warning["volumeMm3"].as_f64().unwrap();
    }
    assert!(
        warned_volume > 0.0,
        "no genuine predecessor stock warnings: {coverage}"
    );
    let suppressed = coverage["predecessorSuppressedMm3"].as_f64().unwrap();
    assert!(
        suppressed > 0.0,
        "no isolated bore-pick specks removed: {coverage}"
    );
    let raw_volume = coverage["predecessorResidualMm3"].as_f64().unwrap();
    assert!((raw_volume - warned_volume - suppressed).abs() < 1e-6);
    let raw_regions = coverage["predecessorResidualRegions"].as_u64().unwrap();
    assert!(features.len() < raw_regions as usize, "{coverage}");
    eprintln!(
        "Bracket bore pick: {raw_regions} raw regions, {} stock warning groups, {:.3} mm³ of specks suppressed, {:.3} mm³ warned",
        features.len(),
        suppressed,
        warned_volume
    );
}

async fn assert_bracket_flip_plans_after_skip(job: &Job, plan: &Value, skipped: &Value) {
    let op = op_by_id(plan, skipped.as_str().unwrap());
    assert_eq!(op["status"], "skipped", "{op}");
    assert_eq!(op["enabled"], true, "{op}");
    assert_eq!(op["reason"], "No material remaining.", "{op}");
    assert!(op["refusal"].is_null(), "{op}");
    assert!(
        plan["readiness"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|blocker| blocker["target"]["op"] != *skipped
                && blocker["kind"] != "missing_predecessor_stock"),
        "{}",
        plan["readiness"]
    );
    let bottom = &plan["setups"][1];
    assert_eq!(bottom["side"], "bottom", "{bottom}");
    let enabled: Vec<_> = bottom["ops"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|op| op["enabled"] == true)
        .collect();
    assert!(!enabled.is_empty() && enabled.iter().all(|op| op["status"] == "generated"));

    let sheet = get(&job.path("/setup-sheet.json")).await;
    let row = sheet["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["n"] == op["n"])
        .expect("skipped operation appears on the setup sheet");
    assert!(
        row["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note["tag"] == "Note" && note["text"] == "Skipped: No material remaining."),
        "{row}"
    );
}

#[tokio::test]
async fn facing_already_machined_stock_is_skipped() {
    let job = Job::cube().await;
    let snapshot = job.plan(1).await;
    let facing = facing(&snapshot);
    let id = facing["id"].as_str().unwrap();
    assert_eq!(facing["status"], "generated", "{facing}");
    let duplicate = job
        .edit("POST", &format!("/ops/{id}/duplicate"), json!({}), 1)
        .await;
    assert_eq!(duplicate["op"]["status"], "skipped", "{}", duplicate["op"]);
    assert_eq!(duplicate["op"]["reason"], "No material remaining.");
    assert!(duplicate["op"]["refusal"].is_null());
}
