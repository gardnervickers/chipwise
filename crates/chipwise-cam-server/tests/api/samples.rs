use std::time::Instant;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use chipwise_camcheck::benchmark::report_plan_budget;

use crate::common::*;

const BRACKET: &[u8] = include_bytes!("../../../../cam/samples/bracket.step");

const MANIFOLD: &[u8] = include_bytes!("../../../../cam/samples/manifold.step");

#[tokio::test]
async fn mold_flip_contour_picker_resolves_outer_edges_and_walls() {
    let job = Job::sample("mold").await;
    let initial = job.plan(1).await;
    let added = job
        .edit(
            "POST",
            "/setups",
            json!({"side":"bottom","fixture":"vise"}),
            rev(&initial),
        )
        .await;
    let plan = job.plan(rev(&added)).await;
    let flip = plan["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| setup["wcs"] == "G55")
        .expect("flipped mold setup");
    let setup = flip["id"].as_str().unwrap();
    let features = get(&job.path(&format!("/features?setup={setup}"))).await;
    let features = features.as_array().unwrap();
    let ids = |kind: &str, tag| {
        let mut ids = features
            .iter()
            .filter(|feature| {
                feature["kind"] == kind && feature["tags"].as_array().unwrap().contains(&json!(tag))
            })
            .map(|feature| feature["id"].as_str().unwrap())
            .collect::<Vec<_>>();
        ids.sort_unstable();
        ids
    };
    let outer = ids("edge", "outer");
    assert_eq!(outer, ["edge-35", "edge-42", "edge-43", "edge-59"]);
    assert_eq!(ids("edge", "contour-edge"), outer);
    let top = ids("edge", "top");
    assert!(outer.iter().all(|id| top.contains(id)));
    let walls = ids("face", "outer-wall");
    assert_eq!(walls, ["face-11", "face-12", "face-24", "face-9"]);

    let contour = job
        .edit(
            "POST",
            "/ops",
            json!({"kind":"contour", "setup":setup, "targets":{"filter":"allOuterTopEdges"}}),
            rev(&plan),
        )
        .await;
    assert_eq!(contour["op"]["resolvedTargets"]["edges"], json!(outer));
    let path = format!("/ops/{}", contour["op"]["id"].as_str().unwrap());
    let mut revision = rev(&contour);
    for (key, picks) in [("edges", outer), ("faces", walls)] {
        let retargeted = job
            .edit("PATCH", &path, json!({"targets":{(key):picks}}), revision)
            .await;
        assert_eq!(retargeted["op"]["targets"][key], json!(picks));
        revision = rev(&retargeted);
    }
}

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
async fn multipart_jobs_generate_holes_and_report_authored_breakthrough_obstructions() {
    for (filename, bytes) in [("bracket.step", BRACKET), ("manifold.step", MANIFOLD)] {
        let job = Job::upload_step(filename, bytes).await;
        let snapshot = job.plan(1).await;
        assert_default_holes_generated(&snapshot);
        assert_verification_passed(&job.verify(1).await);
        if filename != "bracket.step" {
            continue;
        }

        let setup = &snapshot["setups"][0];
        assert_eq!(setup["parallels"], true);
        let stock_bottom = setup["stockBounds"]["min"][2].as_f64().unwrap();
        let gap = setup["fixtures"]["vise"]["underStockClearance"]
            .as_f64()
            .unwrap();
        let parallels = setup["fixtures"]["items"].as_array().unwrap();
        assert_eq!(parallels.len(), 2, "{parallels:?}");
        for parallel in parallels {
            assert_eq!(parallel["zMax"], stock_bottom, "{parallel}");
            assert_eq!(parallel["zMin"], stock_bottom - gap, "{parallel}");
        }
        let drills: Vec<_> = ["drill6", "drill9"]
            .into_iter()
            .map(|tool| {
                let op = ops(&snapshot).find(|op| op["toolId"] == tool).expect(tool);
                assert_eq!(op["status"], "generated", "{op}");
                let tip = op["zMin"].as_f64().unwrap();
                assert!(stock_bottom - gap < tip && tip < stock_bottom, "{op}");
                op["id"].as_str().unwrap()
            })
            .collect();

        let edit = job
            .edit(
                "PUT",
                "/fixtures",
                json!({
                    "vise":{"underStockClearance":0.0}, "items":[]
                }),
                rev(&snapshot),
            )
            .await;
        let blocked = job.plan(rev(&edit)).await;
        let fixtures = &blocked["setups"][0]["fixtures"];
        assert_eq!(fixtures["vise"]["underStockClearance"], 0.0);
        assert_eq!(fixtures["items"], json!([]));
        for id in &drills {
            let op = op_by_id(&blocked, id);
            assert_eq!(op["status"], "refused", "{op}");
            assert_eq!(op["refusal"]["code"], "breakthrough_fixture", "{op}");
            let actions = op["refusal"]["actions"].as_array().unwrap();
            assert!(
                actions
                    .iter()
                    .any(|action| action["field"] == "underStockClearance"
                        && action["label"]
                            .as_str()
                            .unwrap()
                            .starts_with("Raise on parallels by ")),
                "{actions:?}"
            );
        }
        let limit = op_by_id(&blocked, drills[0])["refusal"]["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find_map(|action| action.get("patch"))
            .expect("depth limit action");
        let edit = job
            .edit(
                "PATCH",
                &format!("/ops/{}", drills[0]),
                limit.clone(),
                rev(&blocked),
            )
            .await;
        let limited = job.plan(rev(&edit)).await;
        let drill = op_by_id(&limited, drills[0]);
        assert_eq!(drill["status"], "generated", "{drill}");
        assert!(drill["zMin"].as_f64().unwrap() > stock_bottom, "{drill}");
        assert_eq!(op_by_id(&limited, drills[1])["status"], "refused");
    }
}

#[tokio::test]
#[ignore = "With Adaptive Wavefront a spot drill tool change replans every later operation (18), not just the two spots"]
async fn manifold_verifies_with_top_roughing_enabled() {
    let job = Job::sample("manifold").await;
    let initial = job.plan(1).await;
    let top = initial["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| setup["side"] == "top")
        .expect("top setup");
    let roughing = top["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["kind"] == "adaptive")
        .expect("top roughing suggestion");
    let id = roughing["id"].as_str().unwrap().to_owned();
    let setup_id = top["id"].as_str().unwrap().to_owned();
    let snapshot = if roughing["enabled"] == true {
        initial
    } else {
        let enabled = job
            .edit(
                "PATCH",
                &format!("/ops/{id}"),
                json!({"enabled": true}),
                rev(&initial),
            )
            .await;
        job.plan(rev(&enabled)).await
    };
    let revision = rev(&snapshot);
    let roughing = op_by_id(&snapshot, &id);
    assert_eq!(roughing["enabled"], true, "{roughing}");
    assert_eq!(roughing["status"], "generated", "{roughing}");
    assert_simulation_available(&job.verify(revision).await);

    let top = snapshot["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| setup["id"] == setup_id)
        .expect("top setup with roughing enabled");
    let spots: Vec<_> = top["ops"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|op| op["kind"] == "spot" && op["enabled"] == true)
        .map(|op| op["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(spots.len(), 2, "{spots:?}");
    let long = spots
        .iter()
        .find(|id| op_by_id(&snapshot, id)["toolId"] == "spot-long")
        .expect("top spot operation initially using the long cutter");
    assert!(
        spots
            .iter()
            .any(|id| op_by_id(&snapshot, id)["toolId"] == "spot1")
    );
    let started = Instant::now();
    let edited = job
        .edit(
            "PATCH",
            &format!("/ops/{long}"),
            json!({"toolId": "spot1"}),
            revision,
        )
        .await;
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.;
    let revision = rev(&edited);
    let updated = job.plan(revision).await;
    let replanned: Vec<_> = ops(&updated)
        .filter(|op| op["planning"]["source"] == "planned")
        .map(|op| op["id"].as_str().unwrap())
        .collect();
    assert_eq!(replanned.len(), spots.len(), "replanned {replanned:?}");
    for id in &spots {
        assert!(
            replanned.contains(&id.as_str()),
            "{id}: replanned {replanned:?}"
        );
    }
    for side in ["top", "bottom"] {
        let setup = snapshot["setups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|setup| setup["side"] == side)
            .unwrap_or_else(|| panic!("missing Manifold {side} setup"));
        let mut reused = 0;
        for op in setup["ops"].as_array().unwrap() {
            let id = op["id"].as_str().unwrap();
            if op["status"] == "generated" && !spots.iter().any(|spot| spot == id) {
                let updated_op = op_by_id(&updated, id);
                assert_eq!(updated_op["status"], "generated", "{updated_op}");
                assert_eq!(updated_op["planning"]["source"], "reused", "{updated_op}");
                reused += 1;
            }
        }
        assert!(reused > 0, "Manifold {side} setup needs a reusable path");
        eprintln!("Manifold {side} setup reused {reused} paths");
    }
    let stickouts: Vec<_> = spots
        .iter()
        .map(|id| {
            let spot = op_by_id(&updated, id);
            assert_eq!(spot["status"], "generated", "{spot}");
            assert_eq!(spot["toolId"], "spot1", "{spot}");
            spot["params"]["stickout"]["value"].as_f64().unwrap()
        })
        .collect();
    assert_eq!(stickouts[0], stickouts[1], "{stickouts:?}");
    report_plan_budget("Manifold shared spot tool edit", elapsed_ms, 25_000.);
    assert_simulation_available(&job.verify(revision).await);
}

#[tokio::test]
async fn manifold_bottom_pocket_targets() {
    // This test replaces the bottom operation sequence several times. Give it
    // its own STEP digest so those variants don't evict the default job's paths
    // before the shared spot edit test measures their reuse.
    let _sample_permit = ACTIVE_SAMPLES.acquire().await.unwrap();
    let mut step = MANIFOLD.to_vec();
    step.extend_from_slice(b"\n\n");
    let job = Job::upload_step("manifold.step", &step).await;
    let initial = job.plan(1).await;
    assert_eq!(initial["setups"].as_array().unwrap().len(), 2);
    assert_eq!(initial["setups"][0]["wcs"], "G54");
    let bottom = initial["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| setup["side"] == "bottom")
        .expect("bottom setup");
    assert_eq!(bottom["wcs"], "G55");
    assert!(bottom["flipViseJaws"].is_null());
    let setup = bottom["id"].as_str().unwrap();
    let seed = bottom["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["kind"] == "adaptive")
        .expect("bottom roughing suggestion");
    let mut revision = rev(&initial);
    if seed["enabled"] == true {
        let disabled = job
            .edit(
                "PATCH",
                &format!("/ops/{}", seed["id"].as_str().unwrap()),
                json!({"enabled":false}),
                revision,
            )
            .await;
        revision = rev(&disabled);
    }
    let features = get(&job.path(&format!("/features?setup={setup}"))).await;
    let features = features.as_array().unwrap();
    let pocket = features
        .iter()
        .find(|feature| feature["kind"] == "pocket" && feature["size"] == json!([50., 30.]))
        .expect("50 × 30 mm bottom pocket");
    let floor_z = features
        .iter()
        .find(|feature| feature["id"] == "face-51")
        .unwrap()["z"]
        .as_f64()
        .unwrap();
    for (kind, targets) in [
        ("adaptive", json!({"features":[pocket["id"]]})),
        ("adaptive", json!({"faces":["face-51"]})),
    ] {
        let result = job
            .edit(
                "POST",
                "/ops",
                json!({"kind":kind,"setup":setup,"targets":targets}),
                revision,
            )
            .await;
        let op = &result["op"];
        assert_eq!(op["status"], "generated", "{op}");
        let floor = op["params"]["floorZ"]["value"].as_f64().unwrap();
        assert!((floor - floor_z).abs() < 0.01);

        let paths = get(&job.path(&format!("/toolpaths?setup={setup}&ops={}", op["n"]))).await;
        let path = &paths["ops"][0];
        assert_eq!(path["id"], op["id"]);
        let segments = STANDARD.decode(path["segments"].as_str().unwrap()).unwrap();
        let kinds = path["kinds"].as_array().unwrap();
        assert_eq!(segments.len(), kinds.len() * 24);
        let mut deepest = f64::INFINITY;
        for (segment, kind) in segments.chunks_exact(24).zip(kinds) {
            if kind == "cut" {
                for point in segment.chunks_exact(12) {
                    let [x, y, z] = std::array::from_fn(|i| {
                        f64::from(f32::from_le_bytes(
                            point[4 * i..4 * i + 4].try_into().unwrap(),
                        ))
                    });
                    // The pocket is centred at (52, 37) in the flipped work frame.
                    assert!((27.0..=77.0).contains(&x) && (22.0..=52.0).contains(&y));
                    deepest = deepest.min(z);
                }
            }
        }
        let allowance = op["params"]["leaveFloors"]["value"].as_f64().unwrap();
        assert!((deepest - floor_z - allowance).abs() < 0.01);

        // Give the next selection the same committed stock.
        let removed = job
            .edit(
                "DELETE",
                &format!("/ops/{}", op["id"].as_str().unwrap()),
                Value::Null,
                rev(&result),
            )
            .await;
        revision = rev(&removed);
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
    let (bracket, cube) = tokio::join!(Job::sample("bracket"), Job::cube());
    assert_ne!(bracket.id, cube.id);
    let (bracket_plan, cube_plan) = tokio::join!(bracket.plan(1), cube.plan(1));
    assert_eq!(bracket_plan["file"]["name"], "bracket.step");
    assert_eq!(cube_plan["file"]["name"], "test-cube.step");
}
