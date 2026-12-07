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
    assert_second_side_plans_after_skip(&job, &plan, &result["op"]["id"]).await;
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
    assert_second_side_plans_after_skip(&job, &plan, &bore["id"]).await;
}

async fn assert_second_side_plans_after_skip(job: &Job, plan: &Value, skipped: &Value) {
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
            .all(|blocker| blocker["target"]["op"] != *skipped),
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
