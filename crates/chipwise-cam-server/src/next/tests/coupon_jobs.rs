//! Server behaviour that needs a planned job, on coupons with only the
//! operations each test names. Coupon dimensions are in
//! `cam/fixtures/coupons/make_coupons.py`.

use chipwise_cam::{engine::NextRegistry, spec::targets};
use serde_json::{Value, json};

use super::{Duration, call, create_job, sleep, timeout, upload};
use crate::{api::router_for, sessions::App};
use axum::{Router, http::StatusCode};

const HOLES: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/holes.step");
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

// A known corner independent of the linker's choice of route. The blind-hole
// plate ends at X20 Y15. Each leg clears it by 1.4 mm after the cutter
// radius, but a fast, unbounded corner can take the cutter inside it.
struct FastCorner;

impl super::NextPlanner for FastCorner {
    fn plan(
        &self,
        input: super::NextPlanInput<'_>,
        _: &super::PlanChain<'_>,
    ) -> Result<super::PlannedOperation, super::NextPlanError> {
        use chipwise_geom::{Curve3, Point3, Unit3};
        use chipwise_toolpath::{Feed, Move, MoveKind, OpId, Span, ToolId, Toolpath};
        let entry = Point3::new(5., 19.4, 11.);
        let corner = Point3::new(24.4, 19.4, 11.);
        let exit = Point3::new(24.4, 1., 11.);
        // Enter from above the blank rather than starting inside its allowance.
        let moves = [
            (Point3::new(5., 19.4, 17.), entry, MoveKind::Plunge, 300.),
            (entry, corner, MoveKind::Cut, 5000.),
            (corner, exit, MoveKind::Cut, 5000.),
            (exit, Point3::new(24.4, 1., 17.), MoveKind::Retract, 300.),
        ]
        .map(|(from, to, kind, feed)| Move {
            curve: Curve3::Line { from, to },
            kind,
            feed: Feed::PerMinute(feed),
            tag: Default::default(),
        });
        let path = Toolpath {
            op: OpId(input.operation.id().to_owned()),
            tool: ToolId("em6".into()),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: moves.into(),
            }],
            tolerance: Default::default(),
        };
        let planned: super::PlannedOperation =
            serde_json::from_value(json!({"path":path, "allowance":0.})).unwrap();
        Ok(planned.with_spindle_rpm(10000.))
    }
}

#[tokio::test]
async fn coupon_corner_blending_without_a_limit_is_warned_where_it_could_reach_the_part() {
    let mut draft = draft_running("blind-hole.step", BLIND_HOLE, |op| {
        op["name"] == "Mill outside profile"
    })
    .await;
    for (fixed, limit, warn) in [
        // The current production route clears all its rounded corners.
        (false, Value::Null, false),
        (true, Value::Null, true),
        (true, json!("unbounded"), true),
        (true, json!(0.05), false),
    ] {
        draft["settings"]["machine"]["cornerBlendMm"] = limit.clone();
        let registry = fixed.then(|| {
            let mut registry = NextRegistry::default();
            registry.register(targets::OUTSIDE_PROFILE, FastCorner);
            registry
        });
        let app = router_for(App::open_with_registry(None, registry).unwrap());
        let (job, snapshot) = upload(&app, "blind-hole.step", BLIND_HOLE, Some(&draft)).await;
        let profile = ops(&snapshot)
            .find(|op| op["name"] == "Mill outside profile")
            .unwrap();
        assert_eq!(profile["status"], "generated", "{profile}");
        let report = verified(&app, &job, snapshot["rev"].as_u64().unwrap()).await;
        let snapshot = call(&app, "GET", &job, Value::Null, StatusCode::OK).await;
        assert!(report["programs"]["top"].is_string(), "{report}");
        let notes: Vec<_> = snapshot["readiness"]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|note| {
                note["text"]
                    .as_str()
                    .is_some_and(|text| text.starts_with("Controller corner blending is unchecked"))
            })
            .map(|note| note["target"]["op"].clone())
            .collect();
        let expected: Vec<_> = warn.then(|| profile["id"].clone()).into_iter().collect();
        assert_eq!(notes, expected, "fixed {fixed}, limit {limit}, {report}");
    }
}

// In a vise the outside profile stops above the jaws, well short of the
// bottom of the part. The job says so in one line, with how much is left:
// a note, as in Fusion, since a one-setup vise job always leaves the bottom.
#[tokio::test]
async fn coupon_outside_profile_reports_the_vise_limit() {
    let mut draft = draft_running("blind-hole.step", BLIND_HOLE, |op| {
        op["name"] == "Mill outside profile"
    })
    .await;
    // Only the outside profile runs. Check the disabled count against the
    // actual input, independent of which other operations the fixture includes.
    let operations = draft["engine"]["operations"].as_array().unwrap();
    let disabled = operations
        .iter()
        .filter(|op| op["enabled"] == false)
        .count();
    assert_eq!(operations.len() - disabled, 1);
    assert!(disabled > 1, "exercise the plural unfinished summary");
    // A controller with a set corner tolerance, so the job's only warning is
    // the one this test is about.
    draft["settings"]["machine"]["cornerBlendMm"] = json!(0.05);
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
        format!("Mill outside profile: stops at Z{limit:.1}, above the vise jaws.")
    );
    let revision = snapshot["rev"].as_u64().unwrap();
    verified(&app, &job, revision).await;
    let snapshot = call(&app, "GET", &job, Value::Null, StatusCode::OK).await;
    let readiness = &snapshot["readiness"];
    // The vise hold-up is a note. Only the switched-off suggestions leave
    // the job unfinished. The stock the one profile leaves is not reported:
    // the stock view shows it.
    assert_eq!(readiness["state"], "incomplete", "{readiness}");
    assert_eq!(
        readiness["unfinished"],
        json!([format!("{disabled} operations switched off")]),
        "{readiness}"
    );
    assert_eq!(
        readiness["coverageNotes"],
        json!(["1 operation stopped above the vise"]),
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
    let rows = issues["issues"].as_array().unwrap();
    let warnings: Vec<_> = rows
        .iter()
        .filter(|issue| issue["severity"] == "warn")
        .filter_map(|issue| issue["kind"].as_str())
        .collect();
    assert_eq!(warnings, ["switchedOff"], "{issues:#}");
    assert!(
        rows.iter().all(|issue| {
            let title = issue["title"].as_str().unwrap_or_default();
            !title.contains("of stock") && !title.contains("not machined")
        }),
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

// From #286 and #468: the plate's Ø4.2 blind hole, its wall named as an M5
// cosmetic thread, is meant to be threaded. Bored to size and never
// threaded, it is not finished: the job names the thread and shows the
// hole. Nothing about which toolpaths the job has decides this, only the
// stock around the hole, so it is a note and can be accepted. A tap drill's
// diameter alone does not mean a thread (see
// `verification::tests::only_explicit_intent_means_a_hole_is_threaded`).
// Stock left on the part's faces is not listed at all; the stock view
// shows it.
#[tokio::test]
async fn coupon_tap_drill_hole_bored_but_not_threaded_is_not_finished() {
    let named = String::from_utf8(HOLES.to_vec()).unwrap().replace(
        "#579 = ADVANCED_FACE('',",
        "#579 = ADVANCED_FACE('THREAD: M5x0.8',",
    );
    let step = named.as_bytes();
    assert_ne!(step, HOLES);
    let mut draft = draft_running("holes.step", step, |op| !threading(op)).await;
    draft["settings"]["machine"]["cornerBlendMm"] = json!(0.05);
    check_unthreaded_hole(step, &draft, false).await;
    // Hold the job, stock and machine constant. Explicit G61 removes
    // the rounding uncertainty without changing the unfinished feature.
    draft["engine"]["post_options"]["pathMode"] = json!("exact");
    check_unthreaded_hole(step, &draft, true).await;
}

fn threading(op: &Value) -> bool {
    matches!(op["kind"].as_str(), Some("tap" | "thread" | "threadMill"))
}

async fn check_unthreaded_hole(step: &[u8], draft: &Value, exact: bool) {
    let app = router_for(App::open_with_registry(None, None).unwrap());
    let (job, snapshot) = upload(&app, "holes.step", step, Some(draft)).await;
    let threads: Vec<_> = ops(&snapshot).filter(|op| threading(op)).collect();
    assert!(
        !threads.is_empty() && threads.iter().all(|op| op["enabled"] == false),
        "the suggested thread toolpath is switched off: {threads:?}"
    );
    let revision = snapshot["rev"].as_u64().unwrap();
    let report = verified(&app, &job, revision).await;
    let snapshot = call(&app, "GET", &job, Value::Null, StatusCode::OK).await;
    let readiness = &snapshot["readiness"];
    // Only the switched-off thread toolpath leaves the job unfinished.
    assert_eq!(readiness["state"], "incomplete", "{readiness}");
    let warnings = if exact { 1 } else { 2 };
    assert_eq!(readiness["warnings"], warnings, "{readiness}");
    assert_eq!(readiness["blockers"], json!([]), "{readiness}");
    let off: Vec<_> = readiness["notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|note| note["kind"] == "switchedOff" && note["severity"] == "warning")
        .collect();
    assert_eq!(off.len(), 1, "{readiness}");
    assert!(threads.iter().any(|op| op["id"] == off[0]["target"]["op"]));
    // At present the controller gives a displacement limit only. Its
    // feed link can round into the nominally coplanar roughing floor.
    // The same-height commands alone cannot certify that corner. The
    // approach to each drilled hole, above the faced stock, must clear.
    let blends: Vec<_> = report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["code"] == "post.blend_unchecked")
        .collect();
    assert_eq!(blends.len(), usize::from(!exact), "{report}");
    if !exact {
        let roughing = ops(&snapshot)
            .find(|op| op["name"] == "Rough stock")
            .unwrap();
        assert_eq!(blends[0]["op"], roughing["id"]);
        assert_eq!(blends[0]["severity"], "warning");
        assert!(blends[0]["xyz"].is_array());
    }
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
    // The plate's sides and bottom, still in the stock after one setup,
    // are not listed.
    assert!(
        issues["issues"].as_array().unwrap().iter().all(|issue| {
            let title = issue["title"].as_str().unwrap_or_default();
            !title.contains("of stock") && !title.contains("not machined")
        }),
        "{issues:#}"
    );
    assert!(readiness.get("stockLeft").is_none(), "{readiness}");
    assert_eq!(
        readiness["unfinished"],
        json!(["1 operation switched off"]),
        "{readiness}"
    );

    let finding = report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|problem| problem["code"] == chipwise_finding::code::THREAD_NOT_CUT.as_str())
        .expect("thread finding in verification");
    let key = finding["finding"].as_str().expect("thread finding ID");
    assert_eq!(thread["acceptable"], true, "{thread}");
    assert_eq!(thread["accept"], key, "{thread}");
    let accept = format!("{job}/verify/problems/{key}/accept");
    let edit = call(
        &app,
        "POST",
        &accept,
        json!({"rev":revision}),
        StatusCode::OK,
    )
    .await;
    let next_revision = edit["rev"].as_u64().unwrap();
    assert_eq!(next_revision, revision + 1);
    let saved = call(
        &app,
        "GET",
        &format!("{job}/file"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(saved["accepted"], json!([key]));
    let updated = verified(&app, &job, next_revision).await;
    assert!(
        updated["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|problem| problem["finding"] == key && problem["accepted"] == true),
        "{updated}"
    );
    call(
        &app,
        "POST",
        &accept,
        json!({"rev":revision}),
        StatusCode::CONFLICT,
    )
    .await;
}

// A through drill breaks out under the stock, into the gap the parallels
// leave. On the vise bed each through hole remains visible with a fixture
// collision that blocks export. Limiting one clears only its own collision.
#[tokio::test]
async fn coupon_through_drills_need_the_gap_under_the_stock() {
    let mut draft = draft_running("holes.step", HOLES, |op| {
        op["id"].as_str().unwrap().starts_with("top-holes-")
    })
    .await;
    // Drill the blind control as well as the through holes. A flat-end
    // helical bore is a different process with different reach limits.
    for op in draft["engine"]["operations"].as_array_mut().unwrap() {
        if op["enabled"] == true && op["name"] == "Machine 1 × Ø4.2 mm" {
            op["overrides"]["tool"] = json!("drill4.2");
            op.as_object_mut().unwrap().remove("recipe");
        }
    }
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
        .map(|op| {
            format!(
                "{} {} {} zMin {} {} mounting {} cycle {}",
                op["name"],
                op["toolId"],
                op["status"],
                op["zMin"],
                op["reason"],
                op["params"]["stickout"],
                op["params"]["cycle"]
            )
        })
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
        // A blocked stroke remains drawable at the drill's actual depth.
        // Every contact must still prevent NC release.
        assert_eq!(drill["status"], "generated", "{drill}");
        assert_eq!(drill["refusal"]["code"], "breakthrough_fixture", "{drill}");
        let hit = &drill["errors"][0];
        assert_eq!(hit["code"], "collision", "{drill}");
        assert!(hit["span"].is_number() && hit["item"].is_number());
        assert_eq!(hit["at"]["frame"], "setup");
        assert!(hit["at"]["xyz"][2].as_f64().unwrap() < stock_bottom);
        assert!(hit["t"].as_f64().unwrap() > 0.);
        assert!(
            blocked["readiness"]["blockers"]
                .as_array()
                .unwrap()
                .iter()
                .any(|blocker| blocker["kind"] == "collision" && blocker["target"]["op"] == id),
            "{}",
            blocked["readiness"]
        );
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
    verified(&app, &job, blocked["rev"].as_u64().unwrap()).await;
    let posted = call(
        &app,
        "POST",
        &format!("{job}/post"),
        json!({}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(posted["export"]["eligible"], false, "{posted}");
    assert!(posted["files"].as_array().unwrap().is_empty(), "{posted}");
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
    assert!(
        drill["errors"].as_array().is_none_or(Vec::is_empty),
        "{drill}"
    );
    let unsafe_drill = op(&limited, through[1]);
    assert_eq!(unsafe_drill["status"], "generated");
    assert_eq!(unsafe_drill["errors"][0]["code"], "collision");
    assert_eq!(unsafe_drill["refusal"]["code"], "breakthrough_fixture");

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

/// bar-cross-bore.step on round stock on a rotary table with nothing
/// suggested: the server, its router, the job path, the snapshot and the
/// part.
async fn bar_on_the_rotary(
    profile: &str,
) -> (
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
            "machine":{"profileId":profile},"workholding":"none"}),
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
        super::disable_by_hand(op);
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

/// A wrapped engraving round the bar at its end, on the bar's surface,
/// cuts the default depth into the bar and plunges straight in there
/// rather than spiralling down through air.
#[tokio::test]
async fn coupon_wrapped_engraving_on_the_bar_surface_cuts_below_it() {
    // The circle round the bar at its right-hand end.
    let (deepest, _) = engrave_on_the_bar("pm728vt", |p| (p[0] - 24.0).abs() < 1e-6).await;
    // 0.2 mm into the 6 mm bar.
    assert!((deepest - 5.8).abs() < 0.02, "deepest cut at R{deepest}");
}

#[tokio::test]
async fn coupon_wrapped_engraving_round_the_cross_bore_rim_cuts_below_it() {
    // Where the 4 mm cross hole along Y breaks out of the bar.
    let (deepest, _) = engrave_on_the_bar("pm728vt", |p| {
        (chipwise_trig::hypot(p[0] - 12.0, p[2]) - 2.0).abs() < 0.05 && p[1] > 0.0
    })
    .await;
    assert!(deepest < 5.95, "deepest cut at R{deepest}");
}

#[tokio::test]
async fn coupon_wrapped_engraving_turns_the_xyza_table_during_the_cut() {
    let (deepest, turn) = engrave_on_the_bar("xyza-table", |p| (p[0] - 24.0).abs() < 1e-6).await;
    assert!((deepest - 5.8).abs() < 0.02, "deepest cut at R{deepest}");
    assert!(
        (turn.abs() - 360.0).abs() < 0.1,
        "cut turned A by {turn} degrees"
    );
}

/// Engraves the edge on the bar's surface whose every point passes `pick`,
/// checks each entry starts at the stock and returns the deepest cut's
/// distance from the rotary axis and the signed A travel during cuts.
async fn engrave_on_the_bar(profile: &str, pick: impl Fn(&[f64]) -> bool) -> (f64, f64) {
    let (server, app, job, snapshot, part) = bar_on_the_rotary(profile).await;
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
    let lowering = crate::program::LoweredSetup::build(&part, &plan, &plan.programs[0], None)
        .unwrap()
        .lowering;
    assert_eq!(lowering.machine.machine().name, profile);
    let turn = lowering
        .lowered
        .moves()
        .filter(|m| m.semantic == chipwise_toolpath::MoveKind::Cut)
        .map(|m| m.to[3] - m.from[3])
        .sum();
    (deepest, turn)
}

/// Rotary finish band ends taken from the stock and the part, as Fusion's
/// Front and Back modes: the start runs out to the bar stock's end, the end
/// stops an offset short of the part's end.
#[tokio::test]
async fn coupon_rotary_finish_band_ends_follow_the_stock_and_the_part() {
    let (server, app, job, snapshot, part) = bar_on_the_rotary("pm728vt").await;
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

    // #269: follow the actual fix offered for the same drill with an
    // explicit bare bed. Clearance alone would leave no contact patches.
    let bare = edit("POST", "/commands", json!({"rev":drilled["rev"], "commands":[
        {"action":"setupSettings","target":setup["id"],"body":{"vise":{"underStockClearance":0.}}}
    ]})).await;
    let issues = call(
        &app,
        "GET",
        &format!("{job}/issues"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let fix = issues["issues"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|issue| issue["fixes"].as_array().into_iter().flatten())
        .find(|fix| {
            fix["label"]
                .as_str()
                .is_some_and(|s| s.starts_with("Raise on parallels,"))
        })
        .unwrap_or_else(|| panic!("{issues}"));
    let raised = edit(
        "POST",
        "/commands",
        json!({"rev":bare["rev"], "commands":fix["commands"]}),
    )
    .await;
    assert_eq!(
        ops(&raised).next().unwrap()["status"],
        "generated",
        "{raised}"
    );
    let setup = &raised["setups"][0];
    assert_eq!(setup["fixtures"]["items"].as_array().unwrap().len(), 2);
    let assessment = &setup["workholdingAdequacy"];
    assert_eq!(
        assessment["seatSource"], "resolved supports",
        "{assessment}"
    );
    assert_eq!(
        assessment["supportPercent"],
        drilled["setups"][0]["workholdingAdequacy"]["supportPercent"]
    );
    assert!(assessment["supportPercent"].as_f64().unwrap() >= 8.);
}

#[tokio::test]
async fn coupon_thread_mill_runs_after_an_explicit_pilot_before_the_m5_thread() {
    let draft = draft_running("holes.step", HOLES, |op| {
        op["id"].as_str().unwrap().starts_with("top-facing-")
    })
    .await;
    let app = router_for(App::open_with_registry(None, None).unwrap());
    let (job, snapshot) = upload(&app, "holes.step", HOLES, Some(&draft)).await;
    let edit = call(
        &app,
        "POST",
        &format!("{job}/ops"),
        json!({
            "rev":snapshot["rev"], "kind":"threadMill", "setup":"top", "toolId":"tm3",
            "targets":{"features":["holes:7"]}
        }),
        StatusCode::OK,
    )
    .await;
    let blocked = settled(&app, &job, edit["rev"].as_u64().unwrap()).await;
    let thread = ops(&blocked).find(|op| op["kind"] == "threadMill").unwrap();
    assert_eq!(
        thread["refusal"]["code"], "thread_pilot_missing",
        "{thread}"
    );
    let refusal = &thread["refusal"];
    assert!(refusal["finding"].is_string());
    assert_eq!(refusal["findingCode"], "plan.thread_pilot_missing");
    let issues = crate::api::workbench::collect_issues(&blocked, None);
    assert!(issues.iter().any(|row| {
        row["code"] == refusal["findingCode"] && row["target"]["op"] == thread["id"]
    }));
    assert_eq!(thread["params"]["pitch"]["value"], 0.8);
    assert_eq!(thread["params"]["threadMajor"]["value"], 5.0);
    assert!(
        thread["refusal"]["detail"]
            .as_str()
            .unwrap()
            .contains("setup X"),
        "{thread}"
    );
    assert!(!refusal["actions"].as_array().is_some_and(|actions| {
        actions
            .iter()
            .any(|action| action["commands"][0]["action"] == "add")
    }));
    let edit = call(
        &app,
        "POST",
        &format!("{job}/commands"),
        json!({
            "rev":blocked["rev"], "commands":[{"action":"add","body":{
                "kind":"drilling","setup":"top","toolId":"drill4.2","before":thread["id"],
                "targets":{"features":["holes:7"]},"params":{"pilotDiameter":4.2}
            }}]
        }),
        StatusCode::OK,
    )
    .await;
    let updated = settled(&app, &job, edit["rev"].as_u64().unwrap()).await;
    let running = ops(&updated)
        .filter(|op| op["enabled"] == true)
        .collect::<Vec<_>>();
    assert_eq!(running.len(), 3);
    assert_eq!(running[2]["id"], thread["id"]);
    assert_eq!(running[1]["status"], "generated", "{}", running[1]);
    assert_eq!(running[2]["status"], "generated", "{}", running[2]);
}
