//! Server behaviour that needs a planned job, on coupons with only the
//! operations each test names. Coupon dimensions are in
//! `cam/fixtures/coupons/make_coupons.py`.

use chipwise_cam::{engine::NextRegistry, spec::targets};
use serde_json::{Value, json};

use super::{Duration, call, create_job, sleep, timeout, upload};
use crate::{api::router_for, sessions::App};
use axum::{Router, http::StatusCode};

const HOLES: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/holes.step");
const SLOTS: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/slots.step");
const POCKET: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/pocket.step");
const BLIND_HOLE: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/blind-hole.step");
const BAR_CROSS_BORE: &[u8] =
    include_bytes!("../../../../../cam/fixtures/coupons/bar-cross-bore.step");

/// The coupon's suggested job as a saved draft that runs only the
/// operations `keep` accepts, in their suggested order.
async fn draft_running(filename: &str, step: &[u8], keep: impl Fn(&Value) -> bool) -> Value {
    // Recognize the suggested operations without planning their paths.
    let recognized =
        router_for(App::open_with_registry(None, Some(NextRegistry::default())).unwrap());
    let (job, _) = create_job(&recognized, filename, step).await;
    let mut draft = call(
        &recognized,
        "GET",
        &format!("{job}/file"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    draft["settings"]["prefs"]["keepOperationOrder"] = json!(true);
    let mut kept = 0;
    for op in draft["engine"]["operations"].as_array_mut().unwrap() {
        let enabled = keep(op);
        kept += usize::from(enabled);
        op["enabled"] = json!(enabled);
    }
    assert!(kept > 0, "{filename}: no operation kept");
    draft
}

/// The job once the plan and verification of `revision` have settled.
async fn settled(app: &Router, job: &str, revision: u64) -> Value {
    timeout(Duration::from_secs(120), async {
        loop {
            let snapshot = call(app, "GET", job, Value::Null, StatusCode::OK).await;
            if snapshot["rev"].as_u64().unwrap() >= revision
                && snapshot["planning"] == false
                && snapshot["planRevision"] == snapshot["rev"]
            {
                return snapshot;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("plan settled")
}

pub(super) async fn verified(app: &Router, job: &str, revision: u64) -> Value {
    timeout(Duration::from_secs(120), async {
        loop {
            let report = call(
                app,
                "GET",
                &format!("{job}/verify"),
                Value::Null,
                StatusCode::OK,
            )
            .await;
            if report["rev"] == revision && report["current"] == true {
                return report;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("verification settled")
}

pub(super) fn ops(snapshot: &Value) -> impl Iterator<Item = &Value> {
    snapshot["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|setup| setup["ops"].as_array().unwrap())
}

pub(super) fn op<'a>(snapshot: &'a Value, id: &str) -> &'a Value {
    ops(snapshot)
        .find(|op| op["id"] == id)
        .unwrap_or_else(|| panic!("{id} is not in the job"))
}

// In a vise the outside profile stops above the jaws, well short of the
// bottom of the part. The job says so in one line, with how much is left:
// a note, as in Fusion, since a one-setup vise job always leaves the bottom.
#[tokio::test]
async fn coupon_outside_profile_held_up_by_the_vise_says_what_is_left() {
    let draft = draft_running("blind-hole.step", BLIND_HOLE, |op| {
        op["name"] == "Mill outside profile"
    })
    .await;
    let app = router_for(App::open_with_registry(None, None).unwrap());
    let (job, snapshot) = upload(&app, "blind-hole.step", BLIND_HOLE, Some(&draft)).await;
    let setup = &snapshot["setups"][0];
    let bottom = setup["partBounds"]["min"][2].as_f64().unwrap();
    let limit = setup["viseLowestSideZ"]["value"].as_f64().unwrap();
    let profile = ops(&snapshot)
        .find(|op| op["name"] == "Mill outside profile")
        .unwrap();
    assert_eq!(profile["status"], "generated", "{profile}");
    assert_eq!(profile["zMin"], limit, "{profile}");
    assert!(limit > bottom + 1.0, "{setup}");
    let notes: Vec<&Value> = snapshot["readiness"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|note| note["kind"] == "vise")
        .collect();
    let [note] = notes.as_slice() else {
        panic!("{}", snapshot["readiness"]);
    };
    assert_eq!(note["target"]["op"], profile["id"], "{note}");
    assert_ne!(note["severity"], "warning", "{note}");
    assert_eq!(
        note["text"],
        format!(
            "Mill outside profile: stops at Z{limit:.1}, above the vise jaws. The lowest {:.1} mm of the part is left for another setup.",
            limit - bottom
        )
    );
    let revision = snapshot["rev"].as_u64().unwrap();
    verified(&app, &job, revision).await;
    let snapshot = call(&app, "GET", &job, Value::Null, StatusCode::OK).await;
    let readiness = &snapshot["readiness"];
    // The vise hold-up is a note. Only the switched-off suggestions leave
    // the job unfinished. The stock the one profile leaves (the walls below
    // the vise limit, the bottom, the top no toolpath faced and the hole no
    // toolpath drilled) is shown and counted, and holds nothing.
    assert_eq!(readiness["state"], "incomplete", "{readiness}");
    assert_eq!(
        readiness["unfinished"],
        json!(["5 operations switched off"]),
        "{readiness}"
    );
    assert_eq!(
        readiness["coverageNotes"],
        json!(["1 operation stopped above the vise"]),
        "{readiness}"
    );
    let left: Vec<_> = readiness["notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|note| note["kind"] == "left")
        .filter_map(|note| note["text"].as_str())
        .collect();
    assert!(left.contains(&"Ø5 hole is not machined"), "{left:?}");
    // The workbench's count is the same four places, in the same words.
    assert_eq!(readiness["stockLeft"]["count"], 4, "{readiness}");
    assert_eq!(
        readiness["stockLeft"]["text"], "4 places with material left",
        "{readiness}"
    );
    let issues = call(
        &app,
        "GET",
        &format!("{job}/issues"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let warnings: Vec<_> = issues["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|issue| issue["severity"] == "warn")
        .collect();
    // One warning, for the switched-off toolpaths. Each kind of face left
    // with stock is a note that carries its faces.
    let kinds: Vec<_> = warnings
        .iter()
        .filter_map(|issue| issue["kind"].as_str())
        .collect();
    assert_eq!(kinds, ["switchedOff"], "{issues:#}");
    let left: Vec<_> = issues["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|issue| issue["kind"] == "left" && issue["target"]["faces"].is_array())
        .collect();
    assert_eq!(left.len(), 4, "{issues:#}");
    assert!(
        left.iter().all(|issue| issue["severity"] == "info"
            && !issue["target"]["faces"].as_array().unwrap().is_empty()),
        "{issues:#}"
    );
    assert_eq!(readiness["warnings"], 1, "{readiness}");
    let vise = issues["issues"]
        .as_array()
        .unwrap()
        .iter()
        .find(|issue| issue["kind"] == "vise")
        .expect("the vise row");
    assert_eq!(vise["severity"], "info", "{vise}");
    assert_eq!(vise["op"]["id"], profile["id"], "{vise}");
}

// From #258: a pocket whose floor finish is switched off keeps the stock
// roughing leaves on its floor. With every suggested toolpath on, the pocket
// is clean; without the floor finish the job names the pocket and does not
// read ready.
#[tokio::test]
async fn coupon_pocket_without_its_floor_finish_keeps_stock_on_the_floor() {
    let pocket_rows = |issues: &Value| -> Vec<Value> {
        issues["issues"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|issue| {
                issue["kind"] == "left"
                    && issue["title"]
                        .as_str()
                        .is_some_and(|title| title.starts_with("Pocket"))
            })
            .cloned()
            .collect()
    };
    for (floor_finish, expected) in [(true, 0), (false, 1)] {
        let draft = draft_running("pocket.step", POCKET, |op| {
            floor_finish || op["name"] != "Finish floor Z-5"
        })
        .await;
        let app = router_for(App::open_with_registry(None, None).unwrap());
        let (job, snapshot) = upload(&app, "pocket.step", POCKET, Some(&draft)).await;
        verified(&app, &job, snapshot["rev"].as_u64().unwrap()).await;
        let issues = call(
            &app,
            "GET",
            &format!("{job}/issues"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        let rows = pocket_rows(&issues);
        assert_eq!(rows.len(), expected, "{floor_finish}: {issues:#}");
        if let [row] = rows.as_slice() {
            assert!(row["title"].as_str().unwrap().contains("of stock"), "{row}");
            assert!(!row["target"]["faces"].as_array().unwrap().is_empty(), "{row}");
            let snapshot = call(&app, "GET", &job, Value::Null, StatusCode::OK).await;
            // Shown and counted. The job reads incomplete for the toolpath
            // that is switched off, not for the stock.
            let readiness = &snapshot["readiness"];
            assert!(readiness["stockLeft"]["count"].as_u64().unwrap() > 0);
            let unfinished = readiness["unfinished"].as_array().unwrap();
            assert!(
                unfinished.len() == 1
                    && unfinished[0]
                        .as_str()
                        .is_some_and(|line| line.ends_with("switched off")),
                "{readiness}"
            );
        }
    }
}

// A 12 mm slot that ends square is milled with a 10 mm cutter, which leaves
// its 5 mm radius in the two end corners. The slot toolpath says so in a
// note; the stock in those rounds is the cutter's own shape and is not
// reported again as stock left on the slot's walls.
#[tokio::test]
async fn coupon_slot_corner_rounds_are_not_stock_left() {
    let draft = draft_running("slots.step", SLOTS, |_| true).await;
    let app = router_for(App::open_with_registry(None, None).unwrap());
    let (job, snapshot) = upload(&app, "slots.step", SLOTS, Some(&draft)).await;
    let report = verified(&app, &job, snapshot["rev"].as_u64().unwrap()).await;
    let problems = report["problems"].as_array().unwrap();
    let xy = |problem: &Value| {
        let [x, y, _]: [f64; 3] = serde_json::from_value(problem["xyz"].clone()).unwrap();
        (x, y)
    };
    let rounds: Vec<_> = problems
        .iter()
        .filter(|problem| problem["radiusMm"].is_number())
        .collect();
    assert!(!rounds.is_empty(), "{problems:#?}");
    for left in problems
        .iter()
        .filter(|problem| problem["source"] == "stockLeft")
    {
        for round in &rounds {
            let (a, b) = (xy(left), xy(round));
            let reach = round["radiusMm"].as_f64().unwrap() + 1.0;
            assert!(
                f64::hypot(a.0 - b.0, a.1 - b.1) > reach,
                "{left} within {round}"
            );
        }
    }
}

// From #286: the plate's Ø4.2 blind hole is a tap drill's size, so the part
// means it to be threaded M5. Bored to size and never threaded, it is not
// finished: the job names the thread and shows the hole. Nothing about which
// toolpaths the job has decides this, only the stock around the hole. The
// job still reads ready: material left may be meant, so it is shown and
// holds nothing.
#[tokio::test]
async fn coupon_tap_drill_hole_bored_but_not_threaded_is_not_finished() {
    let draft = draft_running("holes.step", HOLES, |_| true).await;
    let app = router_for(App::open_with_registry(None, None).unwrap());
    let (job, snapshot) = upload(&app, "holes.step", HOLES, Some(&draft)).await;
    assert!(
        ops(&snapshot).all(|op| !matches!(op["kind"].as_str(), Some("tap" | "threadMill"))),
        "the suggested job has no thread toolpath"
    );
    verified(&app, &job, snapshot["rev"].as_u64().unwrap()).await;
    let snapshot = call(&app, "GET", &job, Value::Null, StatusCode::OK).await;
    let readiness = &snapshot["readiness"];
    assert_eq!(readiness["state"], "ready", "{readiness}");
    assert_eq!(readiness["warnings"], 0, "{readiness}");
    let issues = call(
        &app,
        "GET",
        &format!("{job}/issues"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let thread = issues["issues"]
        .as_array()
        .unwrap()
        .iter()
        .find(|issue| issue["title"] == "M5×0.8 hole is not threaded")
        .unwrap_or_else(|| panic!("{issues:#}"));
    assert_eq!(thread["severity"], "info", "{thread}");
    assert!(thread["at"]["xyz"].is_array(), "{thread}");
    assert!(!thread["target"]["faces"].as_array().unwrap().is_empty());
    // One count: the places the Issues list shows are the count and the
    // words the workbench shows beside the status (#289).
    let places = issues["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|issue| issue["kind"] == "left" && issue["target"]["faces"].is_array())
        .count();
    assert_eq!(readiness["stockLeft"]["count"], places, "{readiness}");
    assert_eq!(
        readiness["stockLeft"]["text"],
        format!("{places} places with material left"),
        "{readiness}"
    );
    assert_eq!(readiness["unfinished"], json!([]), "{readiness}");
}

// From #260: a counterbore cuts only its own recess. With the drill for the
// hole under it switched off, that hole is still full of stock: the job says
// so by name and shows its faces, whatever toolpath names the hole.
#[tokio::test]
async fn coupon_counterbore_alone_leaves_its_through_hole_not_machined() {
    let draft = draft_running("holes.step", HOLES, |op| op["name"] != "Machine 1 × Ø5 mm").await;
    let app = router_for(App::open_with_registry(None, None).unwrap());
    let (job, snapshot) = upload(&app, "holes.step", HOLES, Some(&draft)).await;
    let counterbore = ops(&snapshot)
        .find(|op| op["kind"] == "counterbore")
        .expect("the counterbore");
    assert_eq!(counterbore["status"], "generated", "{counterbore}");
    let revision = snapshot["rev"].as_u64().unwrap();
    verified(&app, &job, revision).await;
    let snapshot = call(&app, "GET", &job, Value::Null, StatusCode::OK).await;
    let readiness = &snapshot["readiness"];
    assert_eq!(readiness["state"], "incomplete", "{readiness}");
    let issues = call(
        &app,
        "GET",
        &format!("{job}/issues"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let holes: Vec<_> = issues["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|issue| {
            issue["title"]
                .as_str()
                .is_some_and(|title| title.contains("not machined"))
        })
        .collect();
    // The two drilled through holes and the bored blind hole are clean.
    let [hole] = holes.as_slice() else {
        panic!("{issues:#}");
    };
    assert_eq!(hole["title"], "Ø5 hole is not machined", "{hole}");
    assert_eq!(hole["severity"], "info", "{hole}");
    assert!(hole["at"]["xyz"].is_array(), "{hole}");
    let faces = hole["target"]["faces"].as_array().unwrap();
    assert!(!faces.is_empty(), "{hole}");
    // The same faces are the ones the workbench outlines as not machined.
    let outlined = readiness["stockLeft"]["faces"].as_array().unwrap();
    assert!(faces.iter().all(|face| outlined.contains(face)), "{readiness}");
}

// A through drill breaks out under the stock, into the gap the parallels
// leave. With the stock seated on the vise bed each through hole is refused
// with the two ways out, and limiting the depth of one leaves the other
// refused.
#[tokio::test]
async fn coupon_through_drills_need_the_gap_under_the_stock() {
    let draft = draft_running("holes.step", HOLES, |op| {
        op["id"].as_str().unwrap().starts_with("top-holes-")
    })
    .await;
    let app = router_for(App::open_with_registry(None, None).unwrap());
    let (job, snapshot) = upload(&app, "holes.step", HOLES, Some(&draft)).await;
    let setup = &snapshot["setups"][0];
    assert_eq!(setup["parallels"], true, "{setup}");
    let stock_bottom = setup["stockBounds"]["min"][2].as_f64().unwrap();
    let gap = setup["fixtures"]["vise"]["underStockClearance"]
        .as_f64()
        .unwrap();
    assert!(gap > 0.0, "{setup}");
    let parallels = setup["fixtures"]["items"].as_array().unwrap();
    assert_eq!(parallels.len(), 2, "{parallels:?}");
    for parallel in parallels {
        assert_eq!(parallel["zMax"], stock_bottom, "{parallel}");
        assert_eq!(parallel["zMin"], stock_bottom - gap, "{parallel}");
    }
    let drills: Vec<&Value> = ops(&snapshot).filter(|op| op["enabled"] == true).collect();
    let summary: Vec<String> = drills
        .iter()
        .map(|op| format!("{} {} zMin {}", op["name"], op["status"], op["zMin"]))
        .collect();
    let mut through = Vec::new();
    for drill in drills {
        assert_eq!(drill["status"], "generated", "{summary:?}");
        let tip = drill["zMin"].as_f64().unwrap();
        if tip < stock_bottom {
            // The tip stops inside the gap.
            assert!(tip > stock_bottom - gap, "{summary:?}");
            through.push(drill["id"].as_str().unwrap());
        }
    }
    // The 4.2 mm hole is blind; the other two operations drill through.
    assert_eq!(through.len(), 2, "{summary:?}");

    let setup = snapshot["setups"][0]["id"].clone();
    let edit = call(
        &app,
        "POST",
        &format!("{job}/commands"),
        json!({"rev":snapshot["rev"], "commands":[{"action":"setupSettings","target":setup,
            "body":{"vise":{"underStockClearance":0.0}}}]}),
        StatusCode::OK,
    )
    .await;
    let blocked = settled(&app, &job, edit["rev"].as_u64().unwrap()).await;
    let fixtures = &blocked["setups"][0]["fixtures"];
    assert_eq!(fixtures["vise"]["underStockClearance"], 0.0);
    assert_eq!(fixtures["items"], json!([]));
    for drill in ops(&blocked).filter(|op| op["enabled"] == true) {
        let id = drill["id"].as_str().unwrap();
        if !through.contains(&id) {
            assert_eq!(drill["status"], "generated", "{drill}");
            continue;
        }
        assert_eq!(drill["status"], "refused", "{drill}");
        assert_eq!(drill["refusal"]["code"], "breakthrough_fixture", "{drill}");
        let actions = drill["refusal"]["actions"].as_array().unwrap();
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
    let limit = op(&blocked, through[0])["refusal"]["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|action| action.get("patch"))
        .expect("depth limit action")
        .clone();
    let mut patch = limit;
    patch["rev"] = blocked["rev"].clone();
    let edit = call(
        &app,
        "PATCH",
        &format!("{job}/ops/{}", through[0]),
        patch,
        StatusCode::OK,
    )
    .await;
    let limited = settled(&app, &job, edit["rev"].as_u64().unwrap()).await;
    let drill = op(&limited, through[0]);
    assert_eq!(drill["status"], "generated", "{drill}");
    assert!(drill["zMin"].as_f64().unwrap() > stock_bottom, "{drill}");
    assert_eq!(op(&limited, through[1])["status"], "refused");

    // The limited drill's full diameter stops above the exit of its 10 mm
    // deep hole, and that stays listed once verification has run.
    let depths = &drill["readouts"]["drillDepths"];
    let full = depths["fullDiameterMm"].as_f64().unwrap();
    let short = depths["leftovers"].as_array().unwrap();
    assert_eq!(short.len(), 1, "{depths}");
    let remaining = short[0]["remainingMm"].as_f64().unwrap();
    assert!(
        remaining > 0.0 && (remaining + full - 10.0).abs() < 1e-6,
        "{depths}"
    );
    verified(&app, &job, limited["rev"].as_u64().unwrap()).await;
    let issues = call(
        &app,
        "GET",
        &format!("{job}/issues"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let listed: Vec<_> = issues["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|issue| {
            issue["text"]
                .as_str()
                .unwrap()
                .contains("is not drilled through")
        })
        .collect();
    assert_eq!(listed.len(), 1, "{issues}");
    // One clear warning, not a note under a count of places (ux40 r2 S10).
    assert_eq!(listed[0]["severity"], "warn", "{issues}");
    assert!(
        !issues["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|issue| issue["title"].as_str().unwrap().contains("material left")),
        "{issues}"
    );
    assert_eq!(listed[0]["target"]["op"], through[0], "{issues}");
    assert_eq!(listed[0]["accepted"], false, "{issues}");
}

/// bar-cross-bore.step on round stock on the PM-728VT with nothing
/// suggested: the server, its router, the job path, the snapshot and the
/// part.
async fn bar_on_the_rotary() -> (
    std::sync::Arc<App>,
    Router,
    String,
    Value,
    std::sync::Arc<chipwise_cam::Part>,
) {
    let recognized =
        router_for(App::open_with_registry(None, Some(NextRegistry::default())).unwrap());
    let (draft_job, _) = create_job(&recognized, "bar-cross-bore.step", BAR_CROSS_BORE).await;
    call(
        &recognized,
        "PATCH",
        &format!("{draft_job}/settings"),
        json!({"stock":{"mode":"cylinder","axis":"x","diameter":12.4,"ends":0.5},
            "machine":{"profileId":"pm728vt"},"workholding":"none"}),
        StatusCode::OK,
    )
    .await;
    // The zero on the bar's axis at its left end.
    call(
        &recognized,
        "PATCH",
        &format!("{draft_job}/setups/top"),
        json!({"origin":{"custom":[0., 0., 0.]}}),
        StatusCode::OK,
    )
    .await;
    let mut draft = call(
        &recognized,
        "GET",
        &format!("{draft_job}/file"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    for op in draft["engine"]["operations"].as_array_mut().unwrap() {
        op["enabled"] = json!(false);
    }
    let server = App::open_with_registry(None, None).unwrap();
    let app = router_for(server.clone());
    let (job, snapshot) = upload(&app, "bar-cross-bore.step", BAR_CROSS_BORE, Some(&draft)).await;
    let part = server
        .find(job.rsplit('/').next().unwrap())
        .unwrap()
        .lock()
        .unwrap()
        .part
        .clone()
        .unwrap();
    (server, app, job, snapshot, part)
}

/// A rotary rough given only faces that do not run around the A axis (an
/// end face across the bar and a bore through it) refuses at once, naming
/// none it could turn, instead of planning a deep full turn. Which faces
/// are left out when some do run around it is in the planner's own test.
#[tokio::test]
async fn coupon_rotary_rough_refuses_faces_across_the_axis_at_once() {
    let (_server, app, job, snapshot, part) = bar_on_the_rotary().await;
    let setup = snapshot["setups"][0]["id"].clone();
    let faces = part.analysis["faces"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let face = |test: &dyn Fn(&Value) -> bool| {
        faces
            .iter()
            .find(|face| test(face))
            .and_then(|face| face["id"].as_u64())
            .map(|id| format!("face-{id}"))
            .expect("coupon face")
    };
    let bore = face(&|face: &Value| {
        face["kind"] == "cylinder"
            && face["radius"]
                .as_f64()
                .is_some_and(|r| (r - 2.).abs() < 1e-6)
    });
    let end = face(&|face: &Value| {
        face["kind"] == "plane" && face["centroid"][0].as_f64().is_some_and(|x| x.abs() < 1e-6)
    });
    let added = call(
        &app,
        "POST",
        &format!("{job}/ops"),
        json!({"kind":targets::ROTARY_ROUGH,"setup":setup,"targets":{"faces":[end, bore]},
            "toolId":"em6","rev":snapshot["rev"]}),
        StatusCode::OK,
    )
    .await;
    let id = added["op"]["id"].as_str().unwrap().to_owned();
    let snapshot = settled(&app, &job, added["rev"].as_u64().unwrap()).await;
    let refused = op(&snapshot, &id);
    assert_eq!(refused["status"], "refused", "{refused}");
    assert!(
        refused["reason"].as_str().is_some_and(|reason| {
            reason.contains("None of the picked faces runs around the rotary axis")
        }),
        "{refused}"
    );
}

/// A wrapped engraving round the bar at its end, on the bar's surface,
/// cuts the default depth into the bar and plunges straight in there
/// rather than spiralling down through air.
#[tokio::test]
async fn coupon_wrapped_engraving_on_the_bar_surface_cuts_below_it() {
    // The circle round the bar at its right-hand end.
    let deepest = engrave_on_the_bar(|p| (p[0] - 24.0).abs() < 1e-6).await;
    // 0.2 mm into the 6 mm bar.
    assert!((deepest - 5.8).abs() < 0.02, "deepest cut at R{deepest}");
}

#[tokio::test]
async fn coupon_wrapped_engraving_round_the_cross_bore_rim_cuts_below_it() {
    // Where the 4 mm cross hole along Y breaks out of the bar.
    let deepest = engrave_on_the_bar(|p| {
        (chipwise_trig::hypot(p[0] - 12.0, p[2]) - 2.0).abs() < 0.05 && p[1] > 0.0
    })
    .await;
    assert!(deepest < 5.95, "deepest cut at R{deepest}");
}

/// Engraves the edge on the bar's surface whose every point passes `pick`,
/// checks each entry starts at the stock and returns the deepest cut's
/// distance from the rotary axis.
async fn engrave_on_the_bar(pick: impl Fn(&[f64]) -> bool) -> f64 {
    let (server, app, job, snapshot, part) = bar_on_the_rotary().await;
    let setup = snapshot["setups"][0]["id"].clone();
    let on_bar = |p: &[f64]| chipwise_trig::hypot(p[1], p[2]);
    let edge = part.mesh["edges"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .find(|(_, edge)| {
            let flat: Vec<f64> = serde_json::from_value((*edge).clone()).unwrap_or_default();
            !flat.is_empty()
                && flat
                    .chunks(3)
                    .all(|p| (on_bar(p) - 6.0).abs() < 0.05 && pick(p))
        })
        .map(|(id, _)| format!("edge-{id}"))
        .expect("the edge on the bar");
    let added = call(
        &app,
        "POST",
        &format!("{job}/ops"),
        json!({"kind":targets::WRAPPED_TRACE,"setup":setup,"targets":{"edges":[edge]},
            "toolId":"em2","rev":snapshot["rev"]}),
        StatusCode::OK,
    )
    .await;
    let id = added["op"]["id"].as_str().unwrap().to_owned();
    let planned = settled(&app, &job, added["rev"].as_u64().unwrap()).await;
    assert_eq!(
        op(&planned, &id)["status"],
        "generated",
        "{}",
        op(&planned, &id)
    );
    let session = server.find(job.rsplit('/').next().unwrap()).unwrap();
    let plan = session.lock().unwrap().require_plan().unwrap();
    let path = plan.programs[0]
        .toolpaths
        .iter()
        .find(|path| path.op.0 == id)
        .unwrap();
    // Each level plunges straight in from the stock's surface: no entry
    // spirals down from the air above it.
    let off_axis = |tip: chipwise_geom::Point3| chipwise_trig::hypot(tip.y, tip.z);
    let mut deepest = f64::INFINITY;
    for span in &path.spans {
        let samples: Vec<(chipwise_toolpath::MoveKind, f64)> = match span {
            chipwise_toolpath::Span::Simultaneous { samples, .. } => samples
                .iter()
                .map(|sample| (sample.kind, off_axis(sample.tip)))
                .collect(),
            chipwise_toolpath::Span::ConstantAxis { moves, .. } => moves
                .iter()
                .flat_map(|motion| {
                    [motion.curve.start(), motion.curve.end()]
                        .map(|tip| (motion.kind, off_axis(tip)))
                })
                .collect(),
            _ => Vec::new(),
        };
        for (kind, radius) in samples {
            // The 12.4 mm bar stands 0.2 mm proud of the part.
            if kind == chipwise_toolpath::MoveKind::Ramp {
                assert!(radius < 6.35, "an entry starts in the air at R{radius}");
            }
            if kind == chipwise_toolpath::MoveKind::Cut {
                deepest = deepest.min(radius);
            }
        }
    }
    deepest
}

/// Rotary finish band ends taken from the stock and the part, as Fusion's
/// Front and Back modes: the start runs out to the bar stock's end, the end
/// stops an offset short of the part's end.
#[tokio::test]
async fn coupon_rotary_finish_band_ends_follow_the_stock_and_the_part() {
    let (server, app, job, snapshot, part) = bar_on_the_rotary().await;
    let setup = snapshot["setups"][0]["id"].clone();
    let bar = part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|face| {
            face["kind"] == "cylinder"
                && face["radius"]
                    .as_f64()
                    .is_some_and(|r| (r - 6.).abs() < 1e-6)
        })
        .and_then(|face| face["id"].as_u64())
        .map(|id| format!("face-{id}"))
        .expect("the bar's round face");
    let added = call(
        &app,
        "POST",
        &format!("{job}/ops"),
        json!({"kind":targets::ROTARY_FINISH,"setup":setup,"targets":{"faces":[bar]},
            "toolId":"bm3","rev":snapshot["rev"],
            "params":{"bandStartFrom":"stock","bandEndFrom":"model","bandEnd":-20.0,
                "feed":600.0,"plunge":200.0,"rpm":3000.0,"stepover":1.5}}),
        StatusCode::OK,
    )
    .await;
    let id = added["op"]["id"].as_str().unwrap().to_owned();
    let planned = settled(&app, &job, added["rev"].as_u64().unwrap()).await;
    assert_eq!(
        op(&planned, &id)["status"],
        "generated",
        "{}",
        op(&planned, &id)
    );
    let session = server.find(job.rsplit('/').next().unwrap()).unwrap();
    let plan = session.lock().unwrap().require_plan().unwrap();
    let path = plan.programs[0]
        .toolpaths
        .iter()
        .find(|path| path.op.0 == id)
        .unwrap();
    let mut along = [f64::INFINITY, f64::NEG_INFINITY];
    for span in &path.spans {
        let tips: Vec<chipwise_geom::Point3> = match span {
            chipwise_toolpath::Span::Simultaneous { samples, .. } => samples
                .iter()
                .filter(|sample| sample.kind == chipwise_toolpath::MoveKind::Cut)
                .map(|sample| sample.tip)
                .collect(),
            chipwise_toolpath::Span::ConstantAxis { moves, .. } => moves
                .iter()
                .filter(|motion| motion.kind == chipwise_toolpath::MoveKind::Cut)
                .flat_map(|motion| [motion.curve.start(), motion.curve.end()])
                .collect(),
            _ => Vec::new(),
        };
        for tip in tips {
            along = [along[0].min(tip.x), along[1].max(tip.x)];
        }
    }
    // The bar stock's left end is 0.5 mm past the part's.
    assert!((along[0] + 0.5).abs() < 0.3, "cuts start at x={}", along[0]);
    // 20 mm short of the part's right end at x=24.
    assert!((along[1] - 4.0).abs() < 0.3, "cuts end at x={}", along[1]);
}

// #287: a through drill added to a fresh job on the automatic vise seats
// the stock on parallels deep enough for its tip. The Ø5 drill's full
// diameter exits at the stock bottom (Z-12) and its 118° tip 1.50 mm
// lower, so the parallels leave a 2 mm gap and the tip stops above the
// vise bed at Z-14.
#[tokio::test]
async fn coupon_drill_added_to_a_fresh_job_seats_the_stock_on_parallels() {
    let app = router_for(App::open_with_registry(None, None).unwrap());
    let mut body =
        b"--test\r\nContent-Disposition: form-data; name=\"file\"; filename=\"holes.step\"\r\n\r\n"
            .to_vec();
    body.extend_from_slice(HOLES);
    body.extend_from_slice(b"\r\n--test--\r\n");
    let created = super::request(
        &app,
        "POST",
        "/api/jobs",
        "multipart/form-data; boundary=test",
        body,
        StatusCode::ACCEPTED,
    )
    .await;
    let created: Value = serde_json::from_slice(&created).unwrap();
    let job = format!("/api/jobs/{}", created["jobId"].as_str().unwrap());
    let opened = super::wait_for_plan(&app, &job).await;
    let edit = |method: &'static str, path: &'static str, body: Value| {
        let (app, job) = (&app, &job);
        async move {
            let edited = call(app, method, &format!("{job}{path}"), body, StatusCode::OK).await;
            let revision = edited["rev"].as_u64().unwrap();
            timeout(Duration::from_secs(60), async {
                loop {
                    let snapshot = call(app, "GET", job, Value::Null, StatusCode::OK).await;
                    if snapshot["rev"].as_u64().unwrap() >= revision
                        && snapshot["planning"] == false
                        // A job without setups has no plan to wait for.
                        && (snapshot["planRevision"] == snapshot["rev"]
                            || snapshot["setups"] == json!([]))
                    {
                        return snapshot;
                    }
                    sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("plan settled")
        }
    };
    let picked = edit(
        "PATCH",
        "/settings",
        json!({"rev":opened["rev"], "machine":{"profileId":"generic-mill"}}),
    )
    .await;
    let added = edit("POST", "/setups", json!({"rev":picked["rev"]})).await;
    let setup = &added["setups"][0];
    assert_eq!(
        setup["fixtures"]["vise"]["underStockClearance"], 0.0,
        "{setup}"
    );
    let drilled = edit(
        "POST",
        "/ops",
        json!({"rev":added["rev"], "kind":"drilling", "setup":setup["id"], "toolId":"drill5",
               "targets":{"features":["holes:6","holes:8","holes:9.10"]}}),
    )
    .await;
    let setup = &drilled["setups"][0];
    let fixtures = &setup["fixtures"];
    assert_eq!(setup["stockBounds"]["min"][2], -12.0, "{setup}");
    assert_eq!(fixtures["vise"]["underStockClearance"], 2.0, "{fixtures}");
    assert_eq!(
        fixtures["vise"]["underStockClearanceSource"], "auto",
        "{fixtures}"
    );
    assert_eq!(fixtures["items"].as_array().unwrap().len(), 2, "{fixtures}");
    let [drill] = ops(&drilled).collect::<Vec<_>>()[..] else {
        panic!("{drilled}");
    };
    assert_eq!(drill["status"], "generated", "{drill}");
    let tip = drill["zMin"].as_f64().unwrap();
    assert!((-14.0..-13.4).contains(&tip), "{drill}");
}
