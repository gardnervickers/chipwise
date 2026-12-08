use crate::common::*;

fn assert_default_holes_generated(snapshot: &Value) {
    for op in ops(snapshot).filter(|op| {
        matches!(
            op["kind"].as_str(),
            Some(
                "spot"
                    | "drill"
                    | "peck"
                    | "reaming"
                    | "bore"
                    | "counterbore"
                    | "tap"
                    | "threadMill"
            )
        )
    }) {
        if op["enabled"] == false {
            // A refused suggestion also appears disabled. Require evidence
            // that preceding operations already machined these holes.
            let notes = op["readouts"]["holeNotes"].as_array();
            assert!(
                notes.is_some_and(|notes| !notes.is_empty()
                    && notes.iter().all(|note| note["kind"] == "already_cleared")),
                "{op}"
            );
            assert_eq!(op["status"], "disabled", "{op}");
        } else {
            assert_eq!(op["status"], "generated", "{op}");
        }
    }
}

#[tokio::test]
async fn default_sample_jobs_generate_every_enabled_operation() {
    for (name, expected_thread) in [
        ("bracket", Some(("M5×0.8", 0.8))),
        ("manifold", Some(("M8×1.25", 1.25))),
        ("mold", None),
    ] {
        let job = Job::sample(name).await;
        let snapshot = job.plan(1).await;
        assert_no_rubbing(name, &snapshot);
        assert_eq!(snapshot["programEmpty"], false, "{name}");
        assert_default_holes_generated(&snapshot);
        let enabled: Vec<_> = ops(&snapshot).filter(|op| op["enabled"] == true).collect();
        assert!(!enabled.is_empty(), "{name}");
        for op in &enabled {
            assert_eq!(op["status"], "generated", "{name}: {op}");
        }
        for op in ops(&snapshot).filter(|op| op["enabled"] == false) {
            assert_eq!(op["status"], "disabled", "{name}: {op}");
        }
        let off: Vec<_> = ops(&snapshot).filter(|op| op["enabled"] == false).collect();
        for op in &off {
            let reason = op["switchedOff"].as_str().unwrap_or_default();
            assert!(!reason.is_empty(), "{name}: {op}");
            assert!(!reason.contains(op["name"].as_str().unwrap()), "{reason}");
        }
        let notes: Vec<_> = snapshot["readiness"]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|note| note["kind"] == "switchedOff")
            .collect();
        assert_eq!(notes.len(), usize::from(!off.is_empty()), "{name}");
        if let Some(note) = notes.first() {
            assert_eq!(note["severity"], "warning");
            assert_eq!(note["targets"].as_array().unwrap().len(), off.len());
            let text = note["text"].as_str().unwrap();
            for op in &off {
                assert!(text.contains(op["name"].as_str().unwrap()), "{text}");
            }
        }
        let spots: Vec<_> = enabled.iter().filter(|op| op["kind"] == "spot").collect();
        assert_eq!(!spots.is_empty(), expected_thread.is_some(), "{name}");
        if name == "bracket" {
            assert!(spots.iter().any(|op| op["toolId"] == "spot-long"), "{name}");
            for tool in ["drill6", "drill9"] {
                assert!(
                    enabled.iter().any(|op| op["toolId"] == tool),
                    "{name}: {tool}"
                );
            }
            let drill = enabled
                .iter()
                .find(|op| op["toolId"] == "drill4.2")
                .expect("bracket Ø4.2 blind drill");
            assert!(drill["zMin"].as_f64().is_some_and(|z| z < 0.), "{drill}");
        }
        let threads: Vec<_> = enabled
            .into_iter()
            .filter(|op| matches!(op["kind"].as_str(), Some("tap" | "threadMill")))
            .collect();
        if let Some((designation, pitch)) = expected_thread {
            assert_eq!(threads.len(), 1, "{name}: {threads:?}");
            let thread = threads[0];
            assert_eq!(thread["kind"], "threadMill", "{name}");
            assert_eq!(thread["params"]["rigidTap"]["value"], false, "{name}");
            assert_eq!(thread["params"]["thread"]["value"], designation, "{name}");
            assert_eq!(thread["params"]["pitch"]["value"], pitch, "{name}");
            assert!(
                snapshot["toolLibrary"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|tool| tool["id"] == thread["toolId"] && tool["kind"] == "threadMill"),
                "{name}: {thread}"
            );
        } else {
            assert!(threads.is_empty(), "{name}: {threads:?}");
        }
        let verification = job.verify(1).await;
        if expected_thread.is_some() {
            assert_verification_passed(&verification);
        } else {
            assert_simulation_available(&verification);
        }
    }
}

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
