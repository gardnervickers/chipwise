use chipwise_cam::{Part, Planned};
use chipwise_sim::stock::{PlaneGrid, Simulation};
use chipwise_toolpath::{MoveKind, Span};

use super::{
    BRACKET, Body, Duration, Request, ServiceExt,
    bottom_roughing::{canonical_replay, posted_replay},
    call, create_job, request, submit_step, timeout, to_bytes, upload, wait_for_plan_with_deadline,
};
use crate::{api::router_for, sessions::App};
use axum::{Router, http::StatusCode};
use chipwise_cam::engine::NextRegistry;
use serde_json::{Value, json};
use std::sync::Arc;

const MANIFOLD: &[u8] = include_bytes!("../../../../../cam/samples/manifold.step");

struct Pocket {
    filename: &'static str,
    step: &'static [u8],
    setup: &'static str,
    feature: &'static str,
    floor_face: &'static str,
    tool: &'static str,
    bounds: [[f64; 2]; 2],
    floor: f64,
    direction: f64,
}

const OPEN: Pocket = Pocket {
    filename: "bracket.step",
    step: BRACKET,
    setup: "top",
    feature: "pockets:4.8",
    floor_face: "face-6",
    tool: "em8",
    bounds: [[-62., -29.], [-6., 6.]],
    floor: 15.,
    direction: 1.,
};

const BOTTOM: Pocket = Pocket {
    filename: "manifold.step",
    step: MANIFOLD,
    setup: "bottom",
    feature: "pockets:33.36.37.40",
    floor_face: "face-51",
    tool: "em12",
    bounds: [[-25., 25.], [-15., 15.]],
    floor: 8.,
    direction: -1.,
};

const CLOSED: Pocket = Pocket {
    filename: "manifold.step",
    step: MANIFOLD,
    setup: "top",
    feature: "pockets:22.25.26.29",
    floor_face: "face-47",
    tool: "em8",
    bounds: [[25.5, 39.5], [-15., 15.]],
    floor: 25.,
    direction: 1.,
};

const DEEP: Pocket = Pocket {
    filename: "manifold.step",
    step: MANIFOLD,
    setup: "top",
    feature: "pockets:14.17.18.21",
    floor_face: "face-46",
    tool: "em8",
    bounds: [[-38., 18.], [-20., 20.]],
    floor: 18.,
    direction: 1.,
};

#[derive(Clone, Copy)]
struct Bore {
    feature: &'static str,
    wall: &'static str,
    center: [f64; 2],
    radius: f64,
    floor: f64,
    work_floor: f64,
}

// Bracket model coordinates, except for the work-coordinate floor readout.
const BORE_20: Bore = Bore {
    feature: "holes:20",
    wall: "face-20",
    center: [-25., 15.],
    radius: 10.,
    floor: 19.,
    work_floor: -7.,
};

const BORE_15: Bore = Bore {
    feature: "holes:16.35",
    wall: "face-35",
    center: [-30., -25.],
    radius: 7.5,
    floor: 17.,
    work_floor: -9.,
};

const BORE_THROUGH: Bore = Bore {
    feature: "holes:16.35",
    wall: "face-16",
    center: [-30., -25.],
    radius: 4.5,
    floor: -1.,
    work_floor: -27.,
};

#[derive(Clone, Copy, Debug)]
enum Prior {
    None,
    Facing,
    WholePart,
}

#[tokio::test]
async fn bracket_open_pocket_post_ops() {
    check_pocket(&OPEN, false).await;
}

#[tokio::test]
async fn manifold_bottom_pocket_post_ops() {
    check_pocket(&BOTTOM, false).await;
}

#[tokio::test]
async fn manifold_smoke_wb1_recovery_keeps_the_colliding_path_and_cuts_shallow_pocket() {
    // Leila's v4 save, reduced to the facing and two roughing operations.
    // The attempted pocket edit was rejected and did not alter the saved scope.
    const RECOVERY: &str = "c6d83f9d-14d7-4d95-8c19-8f7ce25af024";
    let draft: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/smoke-wb1-manifold-recovery.chipwise.json"
    ))
    .unwrap();
    let state = App::open_with_registry(None, None).unwrap();
    let app = router_for(state.clone());
    let job = submit_step(&app, DEEP.filename, DEEP.step, Some(&draft)).await;
    // Keeping this path re-plans the deep roughing with its holder collisions
    // trimmed, which checks every buried pose: several minutes of clearance.
    let plan = wait_for_plan_with_deadline(&app, &job, Duration::from_secs(900)).await;
    let top = plan["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| setup["id"] == DEEP.setup)
        .unwrap();
    let op = top["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == RECOVERY)
        .unwrap();
    assert_eq!(op["toolId"], "em6", "{op}");
    assert_eq!(op["params"]["stickout"]["value"], 28.0, "{op}");
    // A collision never rejects the whole toolpath: the path is kept with
    // the colliding stretches left out, each one an error, and posting is
    // blocked until it is resolved.
    assert_eq!(op["status"], "generated", "{op}");
    assert!(op["refusal"].is_null(), "{op}");
    let errors = op["errors"].as_array().expect("collision errors");
    assert!(
        errors.iter().any(|error| error["code"] == "collision"
            && error["text"]
                .as_str()
                .unwrap()
                .contains("the tool holder would hit the part")),
        "{op}"
    );
    for error in errors {
        assert_eq!(error["at"]["frame"], "setup", "{error}");
        assert!(error["t"].as_f64().is_some_and(|t| t >= 0.0), "{error}");
    }
    let blocker = plan["readiness"]["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|blocker| blocker["kind"] == "collision" && blocker["target"]["op"] == RECOVERY)
        .expect("collision blocks posting");
    // The blocker says how long a tool would clear the holder.
    assert!(
        blocker["text"]
            .as_str()
            .unwrap()
            .contains("would lift it clear; this tool allows 28.0 mm"),
        "{blocker}"
    );
    let (_, planned) = committed(&state, &job);
    assert!(
        planned
            .programs
            .iter()
            .flat_map(|setup| &setup.toolpaths)
            .any(|path| path.op.0 == RECOVERY)
    );

    let target = json!({"features":[CLOSED.feature]});
    let edited = call(
        &app,
        "PATCH",
        &format!("{job}/ops/{RECOVERY}"),
        json!({"rev":plan["rev"], "targets":target}),
        StatusCode::OK,
    )
    .await;
    let op = &edited["op"];
    assert_eq!(op["targets"], target, "{op}");
    assert_eq!(op["status"], "generated", "{op}");
    assert_eq!(op["params"]["floorZ"]["value"], -16.0, "{op}");
    assert_eq!(op["params"]["stickout"]["value"], 22.0, "{op}");
    let (part, planned) = committed(&state, &job);
    let program = planned
        .programs
        .iter()
        .find(|program| program.setup == DEEP.setup)
        .unwrap();
    let index = program
        .toolpaths
        .iter()
        .position(|path| path.op.0 == RECOVERY)
        .unwrap();
    let (_, replay) = posted_replay(&part, &planned, program, 0.25);
    check_bore_replay(&replay.sweep, index, "Manifold shallow-pocket recovery");
}

#[tokio::test]
async fn manifold_deep_pocket_chip_evacuation_posts_and_replays() {
    let mut draft = draft_without_cutting(&DEEP).await;
    draft["settings"]["coolant"] = json!("air");
    draft["engine"]["post_options"]["air_via_m7"] = json!(true);
    let state = App::open_with_registry(None, None).unwrap();
    let app = router_for(state.clone());
    let (job, plan) = upload(&app, DEEP.filename, DEEP.step, Some(&draft)).await;
    let created = call(
        &app,
        "POST",
        &format!("{job}/ops"),
        json!({
            "rev":plan["rev"], "kind":"adaptive", "setup":DEEP.setup,
            "targets":{"faces":[DEEP.floor_face]}, "toolId":DEEP.tool,
        }),
        StatusCode::OK,
    )
    .await;
    let id = created["op"]["id"].as_str().unwrap();
    let check = |result: &Value| {
        let op = &result["op"];
        assert_eq!(op["status"], "generated", "{op}");
        assert_eq!(op["params"]["floorZ"]["value"], -23.0, "{op}");
        let (part, planned) = committed(&state, &job);
        let program = planned
            .programs
            .iter()
            .find(|p| p.setup == DEEP.setup)
            .unwrap();
        let path = program.toolpaths.iter().find(|p| p.op.0 == id).unwrap();
        let retracts = path
            .spans
            .iter()
            .filter_map(|span| match span {
                Span::ConstantAxis { moves, .. } => Some(moves),
                _ => None,
            })
            .flatten()
            .filter(|motion| motion.tag.chip_clearance && motion.kind == MoveKind::Retract)
            .count();
        // Adaptive never withdraws periodically for chips.
        assert_eq!(retracts, 0, "chip evacuation retracts: {retracts}");
        let (_, replay) = posted_replay(&part, &planned, program, 0.35);
        check_bore_replay(&replay.sweep, 0, "Manifold Z−23 adaptive");
    };
    check(&created);
    let snapshot = call(&app, "GET", &job, Value::Null, StatusCode::OK).await;
    let note = snapshot["readiness"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|note| note["kind"] == "chip_evacuation" && note["target"]["op"] == id)
        .expect("chip evacuation readiness note");
    assert!(
        note["diagnostic"]["depthToDiameter"].as_f64().unwrap() > 2.5,
        "{note}"
    );
    assert_eq!(note["diagnostic"]["retracts"], 0, "{note}");
    assert_eq!(note["diagnostic"]["enabled"], false, "{note}");
    assert!(note["target"]["location"].is_array(), "{note}");
    assert!(note["text"].as_str().unwrap().contains("M7"), "{note}");

    let session = state.find(job.rsplit('/').next().unwrap()).unwrap();
    let verification = session.lock().unwrap().verification_run();
    assert!(state.start_verification(&session, created["rev"].as_u64().unwrap()));
    timeout(Duration::from_secs(60), verification.wait_for_report())
        .await
        .expect("Manifold chip evacuation verification");
    let verified = call(
        &app,
        "GET",
        &format!("{job}/verify"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(verified["current"], true, "{verified}");
    assert!(verified["deviationTolerance"].is_number(), "{verified}");
    assert!(
        verified["problems"]
            .as_array()
            .unwrap()
            .iter()
            .all(|problem| problem["severity"] != "error" && problem["blocksPost"] != true),
        "{verified}"
    );
    let posted = call(
        &app,
        "POST",
        &format!("{job}/post"),
        json!({}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(posted["export"]["eligible"], true, "{posted}");
    assert_eq!(posted["checks"][0]["status"], "pass", "{posted}");
    let file = &posted["files"][0];
    let response = app
        .clone()
        .oneshot(
            Request::get(file["url"].as_str().unwrap())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let nc = to_bytes(
        response.into_body(),
        file["bytes"].as_u64().unwrap() as usize,
    )
    .await
    .unwrap();
    assert!(
        std::str::from_utf8(&nc)
            .unwrap()
            .lines()
            .any(|line| line == "M7")
    );
    let sheet = request(
        &app,
        "GET",
        &format!("{job}/setup-sheet.txt"),
        "",
        "",
        StatusCode::OK,
    )
    .await;
    let sheet = std::str::from_utf8(&sheet).unwrap().to_lowercase();
    assert!(
        sheet.contains("chip evacuation") && sheet.contains("m7"),
        "{sheet}"
    );
}

#[tokio::test]
async fn manifold_closed_pocket_post_ops() {
    check_pocket(&CLOSED, false).await;
}

#[tokio::test]
#[ignore = "decoded posted stock sweep of all picked pockets"]
async fn picked_roughing_posted_replay() {
    for pocket in [OPEN, BOTTOM, CLOSED] {
        check_pocket(&pocket, true).await;
    }
}

#[tokio::test]
async fn bracket_picked_20_mm_bore_post_ops() {
    check_bore(BORE_20, Some("face-21")).await;
}

#[tokio::test]
async fn bracket_picked_15_mm_counterbore_post_ops() {
    check_bore(BORE_15, None).await;
}

#[tokio::test]
async fn bracket_picked_through_bore_clears_to_stock_bottom() {
    let bore = BORE_THROUGH;
    let mut draft = draft_without_cutting(&OPEN).await;
    draft["engine"]["tool_library"]["tools"] = json!([{
        "id":"em75-through", "name":"7.5 mm flat end mill", "type":"end_mill",
        "number":64, "diameter":7.5, "flute_length":29., "shank_diameter":7.5,
        "overall_length":65., "stickout":30., "flutes":3, "tool_material":"carbide",
        "holder_length":35., "holder_diameter":16.,
    }]);
    let state = App::open_with_registry(None, None).unwrap();
    let app = router_for(state.clone());
    let (job, plan) = upload(&app, OPEN.filename, OPEN.step, Some(&draft)).await;
    let result = call(
        &app,
        "POST",
        &format!("{job}/ops"),
        json!({
            "rev":plan["rev"], "kind":"pocket", "setup":OPEN.setup,
            "targets":{"faces":[bore.wall]}, "toolId":"em75-through",
        }),
        StatusCode::OK,
    )
    .await;
    let op = &result["op"];
    assert_eq!(op["status"], "generated", "{op}");
    assert_eq!(op["params"]["floorZ"]["value"], bore.work_floor, "{op}");
    let (part, planned) = committed(&state, &job);
    let program = planned
        .programs
        .iter()
        .find(|p| p.setup == OPEN.setup)
        .unwrap();
    let radial_allowance = op["params"]["leaveWalls"]["value"].as_f64().unwrap();
    let (_, replay) = posted_replay(&part, &planned, program, 0.35);
    let (stock, start) = check_bore_replay(&replay.sweep, 0, bore.feature);
    check_bore_stock(bore, stock, start, radial_allowance, None, bore.feature);
}

async fn check_bore(bore: Bore, floor_face: Option<&str>) {
    let draft = draft_without_cutting(&OPEN).await;
    let state = App::open_with_registry(None, None).unwrap();
    let app = router_for(state.clone());
    let mut picks = vec![
        json!({"features":[bore.feature]}),
        json!({"faces":[bore.wall]}),
    ];
    if let Some(face) = floor_face {
        picks.push(json!({"faces":[face]}));
    }
    for prior in [Prior::None, Prior::Facing] {
        for kind in ["adaptive", "pocket"] {
            for targets in &picks {
                let context = format!("{prior:?} {kind} {targets}");
                let (job, plan) = upload(&app, OPEN.filename, OPEN.step, Some(&draft)).await;
                let (revision, after) = prepare_stock(&app, &job, &plan, &OPEN, prior).await;
                let mut request = json!({
                    "rev":revision, "kind":kind, "setup":OPEN.setup,
                    "targets":targets, "after":after,
                });
                let automatic = bore.feature == BORE_20.feature
                    && kind == "adaptive"
                    && matches!(prior, Prior::Facing)
                    && targets["features"].is_array();
                if !automatic {
                    request["toolId"] = json!("em8");
                }
                let result =
                    call(&app, "POST", &format!("{job}/ops"), request, StatusCode::OK).await;
                let op = &result["op"];
                assert_eq!(op["status"], "generated", "{context}: {op}");
                let param = |key: &str| op["params"][key]["value"].as_f64().unwrap();
                assert!(
                    (param("floorZ") - bore.work_floor).abs() < 0.01,
                    "{context}: {op}"
                );
                let (part, planned) = committed(&state, &job);
                let program = planned
                    .programs
                    .iter()
                    .find(|p| p.setup == OPEN.setup)
                    .unwrap();
                let index = usize::from(after.is_some());
                assert_eq!(op["id"], program.toolpaths[index].op.0, "{context}");
                if let Some(after) = after {
                    assert_eq!(program.toolpaths[0].op.0, after, "{context}");
                }

                let (_, replay) = posted_replay(&part, &planned, program, 0.35);
                let (stock, start) = check_bore_replay(&replay.sweep, index, &context);
                check_bore_stock(
                    bore,
                    stock,
                    start,
                    param("leaveWalls"),
                    Some(param("leaveFloors")),
                    &context,
                );
            }
        }
    }
}

fn check_bore_replay<'a>(
    sweep: &'a chipwise_camcheck::sweep::Sweep,
    index: usize,
    context: &str,
) -> (&'a Simulation, f64) {
    let stock = &sweep.simulation;
    assert!(
        sweep.fixture_collisions.is_empty(),
        "{context}: {:?}",
        sweep.fixture_collisions
    );
    assert!(
        sweep.part_collisions.is_empty(),
        "{context}: {:?}",
        sweep.part_collisions
    );
    assert!(
        sweep.machine_collision.is_none(),
        "{context}: {:?}",
        sweep.machine_collision
    );
    // Stock collisions include rapid moves with the cutter through stock.
    assert!(
        stock.collisions.is_empty(),
        "{context}: {:?}",
        stock.collisions
    );
    assert_eq!(stock.summary.gouge_max_mm, 0., "{context}");
    let start = sweep
        .motion
        .moves
        .iter()
        .find(|motion| motion.op == Some(index))
        .unwrap()
        .t0;
    (stock, start)
}

#[tokio::test]
async fn bracket_refuses_tool_that_cannot_fit_picked_counterbore() {
    let draft = draft_without_cutting(&OPEN).await;
    let state = App::open_with_registry(None, None).unwrap();
    let app = router_for(state.clone());
    for kind in ["adaptive", "pocket"] {
        let (job, plan) = upload(&app, OPEN.filename, OPEN.step, Some(&draft)).await;
        let result = call(
            &app,
            "POST",
            &format!("{job}/ops"),
            json!({
                "rev":plan["rev"], "kind":kind, "setup":OPEN.setup,
                "targets":{"features":[BORE_15.feature]}, "toolId":"em12",
                "params":{"leaveWalls":1.5},
            }),
            StatusCode::OK,
        )
        .await;
        let op = &result["op"];
        assert_eq!(op["status"], "refused", "{kind}: {op}");
        let reason = op["reason"].as_str().unwrap().to_ascii_lowercase();
        assert!(
            reason.contains("tool") && reason.contains("bore"),
            "{kind}: {op}"
        );
        let (_, planned) = committed(&state, &job);
        assert!(
            planned
                .programs
                .iter()
                .all(|program| program.toolpaths.is_empty())
        );
    }
}

#[tokio::test]
async fn bracket_refuses_12_mm_tool_in_12_mm_open_pocket() {
    let draft = draft_without_cutting(&OPEN).await;
    let state = App::open_with_registry(None, None).unwrap();
    let app = router_for(state.clone());
    let (job, plan) = upload(&app, OPEN.filename, OPEN.step, Some(&draft)).await;
    let (mut revision, facing) = prepare_stock(&app, &job, &plan, &OPEN, Prior::Facing).await;
    for kind in ["adaptive", "pocket"] {
        let result = call(
            &app,
            "POST",
            &format!("{job}/ops"),
            json!({
                "rev":revision, "kind":kind, "setup":OPEN.setup,
                "targets":{"features":[OPEN.feature]}, "toolId":"em12", "after":facing,
            }),
            StatusCode::OK,
        )
        .await;
        let op = &result["op"];
        assert_eq!(op["status"], "refused", "{op}");
        assert!(
            op["reason"]
                .as_str()
                .unwrap()
                .contains("The selected tool cannot reach the picked roughing floor"),
            "{op}",
        );
        let (_, planned) = committed(&state, &job);
        assert!(
            planned
                .programs
                .iter()
                .flat_map(|setup| &setup.toolpaths)
                .all(|path| op["id"] != path.op.0)
        );
        let deleted = call(
            &app,
            "DELETE",
            &format!("{job}/ops/{}", op["id"].as_str().unwrap()),
            json!({}),
            StatusCode::OK,
        )
        .await;
        revision = deleted["rev"].as_u64().unwrap();
    }
}

async fn draft_without_cutting(pocket: &Pocket) -> Value {
    let recognized =
        router_for(App::open_with_registry(None, Some(NextRegistry::default())).unwrap());
    let (job, _) = create_job(&recognized, pocket.filename, pocket.step).await;
    let mut draft = call(
        &recognized,
        "GET",
        &format!("{job}/file"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    draft["settings"]["prefs"]["keepOperationOrder"] = json!(true);
    for op in draft["engine"]["operations"].as_array_mut().unwrap() {
        op["enabled"] = json!(false);
    }

    draft
}

async fn check_pocket(pocket: &Pocket, replay: bool) {
    let draft = draft_without_cutting(pocket).await;
    let state = App::open_with_registry(None, None).unwrap();
    let app = router_for(state.clone());
    for (prior, kind) in [
        (Prior::None, "adaptive"),
        (Prior::None, "pocket"),
        (Prior::Facing, "adaptive"),
        (Prior::Facing, "pocket"),
        (Prior::WholePart, "adaptive"),
        (Prior::WholePart, "pocket"),
    ] {
        let (job, plan) = upload(&app, pocket.filename, pocket.step, Some(&draft)).await;
        let features = call(
            &app,
            "GET",
            &format!("{job}/features?setup={}", pocket.setup),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        let features = features.as_array().unwrap();
        assert!(
            features
                .iter()
                .any(|feature| feature["id"] == pocket.feature)
        );
        let floor_z = features
            .iter()
            .find(|face| face["id"] == pocket.floor_face)
            .unwrap()["z"]
            .as_f64()
            .unwrap();
        // Exercise both kinds of picks with each clearing strategy.
        let pick_feature = if matches!(prior, Prior::WholePart) {
            kind == "pocket"
        } else {
            kind == "adaptive"
        };
        let targets = if pick_feature {
            json!({"features":[pocket.feature]})
        } else {
            json!({"faces":[pocket.floor_face]})
        };
        let (revision, prior_id) = prepare_stock(&app, &job, &plan, pocket, prior).await;
        let mut request = json!({
            "rev":revision, "kind":kind, "setup":pocket.setup, "targets":targets, "after":prior_id,
        });
        // Exercise the automatic fitting tool when a user selects the
        // open pocket after facing and leaves the tool choice unchanged.
        let automatic = pocket.filename == OPEN.filename
            && matches!(prior, Prior::Facing)
            && kind == "adaptive";
        if !automatic {
            request["toolId"] = json!(pocket.tool);
        }
        let result = call(&app, "POST", &format!("{job}/ops"), request, StatusCode::OK).await;
        let op = &result["op"];
        assert_eq!(
            op["status"], "generated",
            "{} {prior:?} {kind}: {op}",
            pocket.filename
        );
        assert!((op["params"]["floorZ"]["value"].as_f64().unwrap() - floor_z).abs() < 0.01);
        let (part, planned) = committed(&state, &job);
        let program = planned
            .programs
            .iter()
            .find(|p| p.setup == pocket.setup)
            .unwrap();
        let index = program
            .toolpaths
            .iter()
            .position(|path| op["id"] == path.op.0)
            .unwrap();
        assert_eq!(index, usize::from(prior_id.is_some()));
        if let Some(prior_id) = prior_id {
            assert_eq!(program.toolpaths[0].op.0, prior_id);
        }
        let deepest = program.toolpaths[index]
            .spans
            .iter()
            .filter_map(|span| match span {
                Span::ConstantAxis { moves, .. } => Some(moves),
                _ => None,
            })
            .flatten()
            .filter(|motion| motion.kind == MoveKind::Cut)
            .flat_map(|motion| [motion.curve.start(), motion.curve.end()])
            .map(|point| (point.z - pocket.floor) * pocket.direction)
            .fold(f64::INFINITY, f64::min);
        let allowance = op["params"]["leaveFloors"]["value"].as_f64().unwrap();
        assert!(
            (deepest - allowance).abs() < 0.01,
            "{} {prior:?} {kind}: {deepest}",
            pocket.filename
        );

        if replay {
            let (_, replay) = posted_replay(&part, &planned, program, 0.35);
            let sweep = &replay.sweep;
            let stock = &sweep.simulation;
            assert!(sweep.fixture_collisions.is_empty());
            assert!(sweep.part_collisions.is_empty());
            assert!(stock.collisions.is_empty(), "{:?}", stock.collisions);
            assert_eq!(stock.summary.gouge_max_mm, 0.);
            let start = sweep
                .motion
                .moves
                .iter()
                .find(|motion| motion.op == Some(index))
                .unwrap()
                .t0;
            let removed_samples = assert_confined_removal(pocket, stock, start);
            eprintln!(
                "{} {} {prior:?} {kind}: {} posted moves, {removed_samples} removal samples, no gouges or collisions",
                pocket.filename,
                pocket.setup,
                sweep.motion.moves.len(),
            );
        }
    }
}

async fn prepare_stock(
    app: &Router,
    job: &str,
    plan: &Value,
    pocket: &Pocket,
    prior: Prior,
) -> (u64, Option<String>) {
    let revision = plan["rev"].as_u64().unwrap();
    let result = match prior {
        Prior::None => return (revision, None),
        Prior::Facing => {
            let facing = plan["setups"]
                .as_array()
                .unwrap()
                .iter()
                .find(|setup| setup["id"] == pocket.setup)
                .unwrap()["ops"]
                .as_array()
                .unwrap()
                .iter()
                .find(|op| op["kind"] == "facing")
                .expect("setup facing operation");
            let id = facing["id"].as_str().unwrap();
            call(
                app,
                "PATCH",
                &format!("{job}/ops/{id}"),
                json!({"enabled":true, "rev":revision}),
                StatusCode::OK,
            )
            .await
        }
        Prior::WholePart => {
            // The full-width roughing pass ends above the picked floor,
            // leaving real work for the following operation.
            call(
                app,
                "POST",
                &format!("{job}/ops"),
                json!({
                    "rev":revision, "kind":"rough3d", "setup":pocket.setup, "toolId":"em12",
                    "params":{"floorZ":-3.}
                }),
                StatusCode::OK,
            )
            .await
        }
    };
    let op = &result["op"];
    assert_eq!(op["status"], "generated", "{prior:?}: {op}");
    (
        result["rev"].as_u64().unwrap(),
        Some(op["id"].as_str().unwrap().to_owned()),
    )
}

fn committed(app: &Arc<App>, job: &str) -> (Arc<Part>, Arc<Planned>) {
    let id = job.rsplit('/').next().unwrap();
    let job = app.find(id).unwrap();
    let state = job.lock().unwrap();
    (state.part.clone().unwrap(), state.require_plan().unwrap())
}

fn assert_confined_removal(pocket: &Pocket, stock: &Simulation, start: f64) -> usize {
    let grid = stock.sampling_grid();
    let [nx, ny, nz] = grid.dims;
    let [dx, dy, dz] = grid.pitch;
    let mut removed = 0;
    for layer in 0..nz {
        let z = grid.min[2] + (layer as f64 + 0.5) * dz;
        if (z - pocket.floor) * pocket.direction <= 0. {
            continue;
        }
        let plane = PlaneGrid {
            origin: [grid.min[0], grid.min[1], z],
            u: [grid.max[0] - grid.min[0], 0., 0.],
            v: [0., grid.max[1] - grid.min[1], 0.],
            dims: [nx, ny],
        };
        let before = stock.plane_section(plane, start).unwrap();
        let after = stock.plane_section(plane, f64::INFINITY).unwrap();
        for (index, (before, after)) in before.into_iter().zip(after).enumerate() {
            if before && !after {
                let x = grid.min[0] + (index % nx) as f64 * dx + dx * 0.5;
                let y = grid.min[1] + (index / nx) as f64 * dy + dy * 0.5;
                let [[xmin, xmax], [ymin, ymax]] = pocket.bounds;
                let margin = 0.5;
                assert!(
                    (xmin - margin..=xmax + margin).contains(&x)
                        && (ymin - margin..=ymax + margin).contains(&y),
                    "{} removes material at ({x}, {y}, {}) outside the picked pocket",
                    pocket.filename,
                    plane.origin[2],
                );
                removed += 1;
            }
        }
    }
    assert!(removed > 0, "{} had no material removal", pocket.filename);
    removed
}

fn check_bore_stock(
    bore: Bore,
    stock: &Simulation,
    start: f64,
    radial_allowance: f64,
    bottom_allowance: Option<f64>,
    context: &str,
) {
    check_bore_wall(
        bore,
        stock,
        start,
        radial_allowance,
        bottom_allowance,
        0.0,
        context,
    );
}

/// Like [check_bore_stock], allowing up to `scallop` mm more wall stock
/// than the allowance where clearing leaves its own scallop on the wall.
/// Returns the most wall stock found.
fn check_bore_wall(
    bore: Bore,
    stock: &Simulation,
    start: f64,
    radial_allowance: f64,
    bottom_allowance: Option<f64>,
    scallop: f64,
    context: &str,
) -> f64 {
    const TOL: f64 = 0.10;
    let mut most = f64::NEG_INFINITY;
    let grid = stock.sampling_grid();
    let [nx, ny, nz] = grid.dims;
    let [cx, cy] = bore.center;
    let floor = bore.floor + bottom_allowance.unwrap_or_default();
    let radius = bore.radius - radial_allowance;
    let coordinate =
        |axis: usize, index: usize| grid.min[axis] + (index as f64 + 0.5) * grid.pitch[axis];
    let center_index =
        |axis: usize| ((bore.center[axis] - grid.min[axis]) / grid.pitch[axis]) as usize;
    let vertical = stock
        .dexel_intervals(2, [center_index(0), center_index(1)])
        .unwrap();
    if bottom_allowance.is_some() {
        let bottom = vertical.last().unwrap()[1];
        assert!(
            (bottom - floor).abs() <= TOL,
            "{context}: stock floor {bottom}, expected {floor}"
        );
    } else {
        assert!(
            vertical.last().is_none(),
            "{context}: stock still plugs the through bore"
        );
    }

    let mut removed = 0;
    let mut checked_layers = 0;
    for layer in 0..nz {
        let z = coordinate(2, layer);
        let plane = PlaneGrid {
            origin: [grid.min[0], grid.min[1], z],
            u: [grid.max[0] - grid.min[0], 0., 0.],
            v: [0., grid.max[1] - grid.min[1], 0.],
            dims: [nx, ny],
        };
        let before = stock.plane_section(plane, start).unwrap();
        let after = stock.plane_section(plane, f64::INFINITY).unwrap();
        for (index, (before, after)) in before.into_iter().zip(after).enumerate() {
            if before && !after {
                let x = coordinate(0, index % nx);
                let y = coordinate(1, index / nx);
                assert!(
                    (x - cx).hypot(y - cy) <= bore.radius + TOL && z >= floor - TOL,
                    "{context}: removal outside the bore at ({x}, {y}, {z})",
                );
                removed += 1;
            }
        }
        if z <= floor + TOL || !stock.contains([cx, cy, z], start) {
            continue;
        }
        checked_layers += 1;
        // Native horizontal dexels measure the wall without rounding the
        // radial boundary to a voxel center. Together X and Y cover the circle.
        for axis in [0, 1] {
            let across = 1 - axis;
            for sample in 0..grid.dims[across] {
                let offset = coordinate(across, sample) - bore.center[across];
                if offset.abs()
                    > radius * std::f64::consts::FRAC_1_SQRT_2 + grid.pitch[across] * 0.5
                {
                    continue;
                }
                let indices = if axis == 0 {
                    [sample, layer]
                } else {
                    [layer, sample]
                };
                let center = bore.center[axis];
                let mut intervals = stock.dexel_intervals(axis, indices).unwrap();
                let left = intervals
                    .find(|interval| interval[1] >= center - radius - TOL)
                    .unwrap()[1];
                let right = intervals.next().unwrap()[0];
                assert!(
                    left < center && right > center,
                    "{context}: stock at the bore center on axis {axis} at Z{z}"
                );
                for boundary in [left, right] {
                    let remaining = bore.radius - (boundary - center).hypot(offset);
                    most = most.max(remaining);
                    assert!(
                        remaining >= radial_allowance - TOL
                            && remaining <= radial_allowance + scallop + TOL,
                        "{context}: {remaining:.3} mm radial stock at Z{z} (axis {axis}, offset {offset:.3}), expected {radial_allowance:.3} mm",
                    );
                }
            }
        }
    }
    assert!(
        removed > 0 && checked_layers > 0,
        "{context}: bore removed no stock"
    );
    most
}

/// The preview-only adaptives plan picks through the same region bound.
const PREVIEW_ADAPTIVES: [&str; 2] = [
    chipwise_cam::spec::adaptive::EXPERIMENTAL,
    chipwise_cam::spec::adaptive::CLASSIC,
];

#[tokio::test]
async fn preview_adaptives_rough_the_picked_closed_pocket() {
    let pocket = &CLOSED;
    let draft = draft_without_cutting(pocket).await;
    let state = App::open_with_registry(None, None).unwrap();
    let app = router_for(state.clone());
    for strategy in PREVIEW_ADAPTIVES {
        let (job, plan) = upload(&app, pocket.filename, pocket.step, Some(&draft)).await;
        let (revision, after) = prepare_stock(&app, &job, &plan, pocket, Prior::Facing).await;
        let result = call(
            &app,
            "POST",
            &format!("{job}/ops"),
            json!({
                "rev":revision, "kind":strategy, "setup":pocket.setup, "toolId":pocket.tool,
                "targets":{"features":[pocket.feature]}, "after":after,
            }),
            StatusCode::OK,
        )
        .await;
        let op = &result["op"];
        if !cfg!(feature = "prepared-native") {
            assert_eq!(op["status"], "refused", "{strategy}: {op}");
            continue;
        }
        assert_eq!(op["status"], "generated", "{strategy}: {op}");
        let (_, planned) = committed(&state, &job);
        let id = op["id"].as_str().unwrap();
        // An 8 mm tool in a closed pocket keeps every centre inside it.
        let (reach, depth) = cuts_within_region(&planned, pocket.setup, id);
        assert!(reach <= 0.05, "{strategy}: centre {reach} mm outside");
        let allowance = op["params"]["leaveFloors"]["value"].as_f64().unwrap();
        assert!(
            (depth - allowance).abs() < 0.01,
            "{strategy}: deepest cut {depth} mm above the picked floor"
        );
    }
}

#[tokio::test]
async fn preview_adaptives_rough_the_picked_20_mm_bore() {
    let bore = BORE_20;
    let draft = draft_without_cutting(&OPEN).await;
    let state = App::open_with_registry(None, None).unwrap();
    let app = router_for(state.clone());
    for strategy in PREVIEW_ADAPTIVES {
        let (job, plan) = upload(&app, OPEN.filename, OPEN.step, Some(&draft)).await;
        let (revision, after) = prepare_stock(&app, &job, &plan, &OPEN, Prior::Facing).await;
        let result = call(
            &app,
            "POST",
            &format!("{job}/ops"),
            json!({
                "rev":revision, "kind":strategy, "setup":OPEN.setup, "toolId":"em8",
                "targets":{"features":[bore.feature]}, "after":after,
            }),
            StatusCode::OK,
        )
        .await;
        let op = &result["op"];
        if !cfg!(feature = "prepared-native") {
            assert_eq!(op["status"], "refused", "{strategy}: {op}");
            continue;
        }
        assert_eq!(op["status"], "generated", "{strategy}: {op}");
        let param = |key: &str| op["params"][key]["value"].as_f64().unwrap();
        assert!((param("floorZ") - bore.work_floor).abs() < 0.01, "{op}");
        let (part, planned) = committed(&state, &job);
        let id = op["id"].as_str().unwrap();
        let (reach, depth) = cuts_within_region(&planned, OPEN.setup, id);
        assert!(
            reach <= 0.05,
            "{strategy}: centre {reach} mm outside the bore"
        );
        assert!(
            (depth - param("leaveFloors")).abs() < 0.01,
            "{strategy}: deepest cut {depth} mm above the bore floor"
        );
        let program = planned
            .programs
            .iter()
            .find(|p| p.setup == OPEN.setup)
            .unwrap();
        let index = program
            .toolpaths
            .iter()
            .position(|path| path.op.0 == id)
            .unwrap();
        // Preview-only toolpaths cannot be posted; replay them as planned.
        let sweep = canonical_replay(&part, &planned, program, 0.35);
        let (stock, start) = check_bore_replay(&sweep, index, strategy);
        // Neither follows the wall with a finishing pass. Wavefront's last
        // ring leaves up to about 0.35 mm over the allowance on this bore.
        let most = check_bore_wall(
            bore,
            stock,
            start,
            param("leaveWalls"),
            Some(param("leaveFloors")),
            0.4,
            strategy,
        );
        eprintln!("{strategy}: most wall stock {most:.3} mm");
    }
}

#[tokio::test]
async fn wavefront_roughs_the_generated_floor_rest() {
    let state = App::open_with_registry(None, None).unwrap();
    let app = router_for(state.clone());
    let (job, plan) = upload(&app, OPEN.filename, OPEN.step, None).await;
    let rest = plan["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|setup| setup["ops"].as_array().unwrap())
        .find(|op| {
            op["id"]
                .as_str()
                .is_some_and(|id| id.starts_with("top-roughing-rest-"))
        })
        .expect("generated floor rest roughing");
    let id = rest["id"].as_str().unwrap();
    let edited = call(
        &app,
        "PATCH",
        &format!("{job}/ops/{id}"),
        json!({
            "rev":plan["rev"],
            "params":{"strategy":chipwise_cam::spec::adaptive::EXPERIMENTAL},
        }),
        StatusCode::OK,
    )
    .await;
    let op = &edited["op"];
    if !cfg!(feature = "prepared-native") {
        assert_eq!(op["status"], "refused", "{op}");
        return;
    }
    assert_eq!(op["status"], "generated", "{op}");
    let (_, planned) = committed(&state, &job);
    let target = rest_target(&planned, "top", id);
    assert_eq!(target["generated_rest"], true, "{target}");
    let radius = target["max_tool_diameter"].as_f64().unwrap() / 2.0;
    let (reach, depth) = cuts_within_region(&planned, "top", id);
    assert!(reach <= radius + 0.05, "centre {reach} mm outside the rest");
    let allowance = op["params"]["leaveFloors"]["value"].as_f64().unwrap();
    assert!(
        (depth - allowance).abs() < 0.01,
        "deepest cut {depth} mm above the rest floor"
    );
}

fn rest_target<'a>(planned: &'a Planned, setup: &str, id: &str) -> &'a Value {
    crate::geometry::display_setup(planned, Some(setup)).unwrap()["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|target| target["id"] == id)
        .unwrap_or_else(|| panic!("{id} has no target geometry"))
}

/// How far, in mm, the farthest cutting centre lies outside the picked
/// footprint, and the height of the deepest cut above the picked floor,
/// both in the setup frame. Arc cuts are judged at their ends.
fn cuts_within_region(planned: &Planned, setup: &str, id: &str) -> (f64, f64) {
    use chipwise_geom::{Point2, Region2};
    let target = rest_target(planned, setup, id);
    let region: Region2 = serde_json::from_value(target["roughing_region"].clone()).unwrap();
    let floor = target["selected_floor_z"].as_f64().unwrap();
    let frame = crate::geometry::display_setup(planned, Some(setup)).unwrap();
    let origin: [f64; 3] = serde_json::from_value(frame["origin_model"].clone()).unwrap();
    let rotation: [[f64; 3]; 3] = serde_json::from_value(frame["rotation"].clone()).unwrap();
    let local = |p: chipwise_geom::Point3| {
        let d = [p.x - origin[0], p.y - origin[1], p.z - origin[2]];
        rotation.map(|row| row[0] * d[0] + row[1] * d[1] + row[2] * d[2])
    };
    let path = planned
        .programs
        .iter()
        .flat_map(|program| &program.toolpaths)
        .find(|path| path.op.0 == id)
        .unwrap_or_else(|| panic!("{id} has no toolpath"));
    let mut reach = f64::NEG_INFINITY;
    let mut depth = f64::INFINITY;
    let mut cuts = 0;
    for motion in path
        .spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .filter(|motion| motion.kind == MoveKind::Cut)
    {
        cuts += 1;
        for point in [motion.curve.start(), motion.curve.end()].map(local) {
            reach = reach.max(-region.signed_clearance(Point2::new(point[0], point[1])));
            depth = depth.min(point[2] - floor);
        }
    }
    assert!(cuts > 0, "{id} has no cutting moves");
    (reach.max(0.0), depth)
}
