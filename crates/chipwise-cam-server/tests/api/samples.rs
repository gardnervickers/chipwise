use crate::common::*;

#[tokio::test]
async fn parallel_finishing_plans_selected_faces_with_authored_options() {
    let catalog = get("/api/operation-kinds").await;
    let parallel = catalog
        .as_array()
        .unwrap()
        .iter()
        .find(|kind| kind["id"] == "parallel")
        .unwrap();
    assert!(
        parallel["editableParams"]
            .as_array()
            .unwrap()
            .contains(&json!("floorZ"))
    );

    assert!(
        parallel["editableParams"]
            .as_array()
            .unwrap()
            .contains(&json!("containment"))
    );

    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let flat = ops(&initial).find(|op| op["kind"] == "flatFinish").unwrap();
    let id = flat["id"].as_str().unwrap();
    let face = flat["targets"]["faces"][0].clone();
    let targets = json!({"faces":[face]});
    let patched = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({
                "enabled":true, "targets":targets,
                "params":{"linking":"oneWay","cutDirection":"conventional"}
            }),
            1,
        )
        .await;
    let selected = job.plan(rev(&patched)).await;
    let flat = op_by_id(&selected, id);
    assert_eq!(flat["targets"], targets);
    assert_floor_generated(flat);
    assert_eq!(flat["targetsAuthored"], true);
    assert_eq!(flat["params"]["cutDirection"]["source"], "override");

    let containment = json!({"minX": 0.0, "maxX": 10.0, "minY": 0.0, "maxY": 20.0});
    let added = job
        .edit(
            "POST",
            "/ops",
            json!({
                "kind":"parallel", "setup":selected["setups"][0]["id"], "targets":targets,
                "after":id, "toolId":"em6", "params":{"floorZ":-1.07,"stickout":25,"containment":containment}
            }),
            rev(&selected),
        )
        .await;
    let finish_id = added["op"]["id"].as_str().unwrap();
    assert!(uuid::Uuid::parse_str(finish_id).is_ok());
    let overlapping = job.plan(rev(&added)).await;
    // An explicit face selection is an intended refinish, even when an
    // enabled flat finish also owns that face.
    let finish = op_by_id(&overlapping, finish_id);
    assert_eq!(finish["status"], "generated", "{finish}");
    let disabled = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"enabled":false}),
            rev(&overlapping),
        )
        .await;
    let planned = job.plan(rev(&disabled)).await;
    let finish = op_by_id(&planned, finish_id);
    assert_eq!(finish["status"], "generated", "{finish}");
    assert_eq!(finish["targets"], targets);
    assert_eq!(finish["targetsAuthored"], true);
    assert_eq!(finish["planFaces"], targets["faces"]);
    assert_eq!(finish["params"]["containment"]["value"], containment);
    assert_eq!(finish["params"]["containment"]["source"], "override");
    assert_eq!(finish["toolId"], "em6");
    assert_eq!(finish["params"]["floorZ"]["value"], -1.07);
    assert_eq!(finish["params"]["floorZ"]["source"], "override");
    let reset = job
        .edit(
            "PATCH",
            &format!("/ops/{finish_id}"),
            json!({"reset":["floorZ","stickout"]}),
            rev(&planned),
        )
        .await;
    let restored = job.plan(rev(&reset)).await;
    let restored = op_by_id(&restored, finish_id);
    for key in ["floorZ", "stickout"] {
        assert!(restored["params"][key]["value"].is_number(), "{restored}");
        assert_ne!(
            finish["params"][key]["value"],
            restored["params"][key]["value"]
        );
        assert_eq!(
            finish["params"][key]["calc"],
            restored["params"][key]["value"]
        );
    }
}

#[tokio::test]
async fn trial_challenge_plans_the_suggested_five_mm_blind_hole() {
    // Persona round goal-r1 used generator seed 20261201, yielding this part.
    let job = Job::upload_step(
        "challenge-16653068502039449290.step",
        include_bytes!("../../../../cam/fixtures/challenge-16653068502039449290.step"),
    )
    .await;
    let imported = job.plan(1).await;
    let hole = ops(&imported)
        .find(|op| op["name"] == "Machine 1 × Ø5 mm")
        .expect("suggested Ø5 flat-bottom blind hole");
    assert_eq!(hole["status"], "generated", "{hole}");
    assert_eq!(hole["enabled"], true, "{hole}");
    let id = hole["id"].as_str().unwrap();

    let setup = job
        .settings(json!({"stock": {"bottom": 7}}), rev(&imported))
        .await;
    let result = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"enabled": true}),
            rev(&setup),
        )
        .await;
    assert_eq!(result["op"]["status"], "generated", "{}", result["op"]);
    assert_eq!(result["op"]["toolId"], "em4");
    assert_eq!(result["op"]["zMin"], -12.0);
}

#[tokio::test]
async fn overlapping_imports_are_accepted_and_each_job_finishes() {
    let block = include_bytes!("../../../../cam/fixtures/coupons/tall-block.step");
    let (block, cube) = tokio::join!(Job::upload_step("tall-block.step", block), Job::cube());
    assert_ne!(block.id, cube.id);
    let (block_plan, cube_plan) = tokio::join!(block.plan(1), cube.plan(1));
    assert_eq!(block_plan["file"]["name"], "tall-block.step");
    assert_eq!(cube_plan["file"]["name"], "test-cube.step");
    for plan in [&block_plan, &cube_plan] {
        assert_eq!(plan["programEmpty"], false, "{}", plan["file"]);
    }
}
