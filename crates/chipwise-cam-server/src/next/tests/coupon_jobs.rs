//! Server behaviour that needs a planned job, on coupons with only the
//! operations each test names. Coupon dimensions are in
//! `cam/fixtures/coupons/make_coupons.py`.

use std::collections::BTreeSet;

use chipwise_cam::{
    engine::NextRegistry,
    spec::{adaptive, targets},
};
use serde_json::{Value, json};

use super::{Duration, call, create_job, sleep, timeout, upload};
use crate::{api::router_for, sessions::App};
use axum::{Router, http::StatusCode};

const HOLES: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/holes.step");
const CUBE: &[u8] = include_bytes!("../../../../../cam/fixtures/step-units/cube-mm.step");
const POCKET: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/pocket.step");
const BLIND_HOLE: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/blind-hole.step");
const BORES: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/bores.step");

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

    let edit = call(
        &app,
        "PUT",
        &format!("{job}/fixtures"),
        json!({"rev":snapshot["rev"], "vise":{"underStockClearance":0.0}, "items":[]}),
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
}

// Roughing leaves its allowance in a bore. After the flip that skin is
// stock from the first setup: verification reports it once per feature, and
// drops what lies within the allowance the roughing was asked to leave.
#[tokio::test]
async fn coupon_bore_rough_skin_is_reported_once_per_feature_after_the_flip() {
    // The flip grips the walls the top outside profile cuts.
    let draft = draft_running("bores.step", BORES, |op| {
        op["kind"] == targets::FACING
            || op["kind"] == targets::OUTSIDE_PROFILE && op["setup"] == "top"
    })
    .await;
    let app = router_for(App::open_with_registry(None, None).unwrap());
    let (job, snapshot) = upload(&app, "bores.step", BORES, Some(&draft)).await;
    let facing = ops(&snapshot)
        .find(|op| op["kind"] == targets::FACING)
        .expect("top facing");
    let created = call(
        &app,
        "POST",
        &format!("{job}/ops"),
        json!({
            "rev":snapshot["rev"], "kind":adaptive::KIND, "setup":"top", "toolId":"em8",
            "targets":{"features":["holes:6"]}, "after":facing["id"],
        }),
        StatusCode::OK,
    )
    .await;
    assert_eq!(created["op"]["status"], "generated", "{}", created["op"]);
    let revision = created["rev"].as_u64().unwrap();
    let planned = settled(&app, &job, revision).await;
    for op in ops(&planned).filter(|op| op["enabled"] == true) {
        assert_eq!(op["status"], "generated", "{op}");
    }
    let report = verified(&app, &job, revision).await;
    let coverage = &report["finalStock"];
    assert_eq!(coverage["setup"], planned["setups"][1]["id"], "{report}");

    let mut features = BTreeSet::new();
    let mut warned_volume = 0.0;
    for warning in report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|issue| issue["code"] == "predecessor_residual")
    {
        assert_eq!(warning["severity"], "warning");
        let feature = warning["nearestFeature"]["id"].as_str().unwrap().to_owned();
        assert!(warning["regionCount"].as_u64().unwrap() >= 1);
        warned_volume += warning["volumeMm3"].as_f64().unwrap();
        assert!(features.insert(feature), "{warning}");
    }
    let suppressed = coverage["predecessorSuppressedMm3"].as_f64().unwrap();
    let raw_volume = coverage["predecessorResidualMm3"].as_f64().unwrap();
    let raw_regions = coverage["predecessorResidualRegions"].as_u64().unwrap();
    eprintln!(
        "bores coupon: {raw_regions} raw regions, {} warning groups, {suppressed:.3} mm³ suppressed, {warned_volume:.3} mm³ warned",
        features.len()
    );
    // Every cubic millimetre left by the first setup is either warned about
    // or inside the allowance.
    assert!(
        (raw_volume - warned_volume - suppressed).abs() < 1e-6,
        "{coverage}"
    );
    assert!(raw_volume > 0.0, "{coverage}");
    assert!(
        suppressed > 0.0,
        "no bore skin within the allowance: {coverage}"
    );
    assert!(features.len() as u64 <= raw_regions, "{coverage}");
}

// A new surface finish with no picks, where the plan suggests no surface for
// it, asks for a pick and blocks readiness; it never plans to nothing
// without a reason (#36).
#[tokio::test]
async fn coupon_untargeted_parallel_finish_asks_for_a_pick() {
    let draft = draft_running("pocket.step", POCKET, |op| op["kind"] == targets::FACING).await;
    let app = router_for(App::open_with_registry(None, None).unwrap());
    let (job, snapshot) = upload(&app, "pocket.step", POCKET, Some(&draft)).await;
    let parallel = chipwise_cam::spec::native_spec(targets::PARALLEL_FINISH)
        .unwrap()
        .client_kinds[0]
        .id;
    let added = call(
        &app,
        "POST",
        &format!("{job}/ops"),
        json!({"rev":snapshot["rev"], "kind":parallel, "setup":"top"}),
        StatusCode::OK,
    )
    .await;
    let id = added["op"]["id"].as_str().unwrap();
    let planned = settled(&app, &job, added["rev"].as_u64().unwrap()).await;
    let finish = op(&planned, id);
    assert_eq!(finish["status"], "refused", "{finish}");
    assert!(
        finish["reason"]
            .as_str()
            .unwrap()
            .starts_with("Pick what it should cut"),
        "{finish}"
    );
    assert!(
        planned["readiness"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|blocker| blocker["target"]["op"] == id),
        "{}",
        planned["readiness"]
    );
}

// A floor finish with a cutter too large for the pocket leaves a thin floor
// skin beside the walls. The wall finish starts its lead above that skin and
// cuts it on the way round; it is not refused for want of an entry (#148).
#[tokio::test]
async fn coupon_pocket_wall_finish_enters_over_the_floor_skin_a_larger_cutter_left() {
    let draft = draft_running("pocket.step", POCKET, |op| {
        op["kind"] != targets::OUTSIDE_PROFILE
    })
    .await;
    let app = router_for(App::open_with_registry(None, None).unwrap());
    let (job, snapshot) = upload(&app, "pocket.step", POCKET, Some(&draft)).await;
    let planned = settled(&app, &job, snapshot["rev"].as_u64().unwrap()).await;
    let wall = ops(&planned)
        .find(|op| op["name"].as_str().unwrap().contains("pocket wall"))
        .expect("the pocket's wall toolpath");
    assert_eq!(wall["status"], "generated", "{wall}");
    assert_eq!(wall["enabled"], true, "{wall}");
}

// The blind-hole coupon's 5 mm hole is flat-bottomed, 8 mm deep in the
// 12 mm plate: it is suggested as a bore, milled to its floor, and stays so
// when the stock gains material underneath.
#[tokio::test]
async fn coupon_flat_bottomed_blind_hole_is_milled_to_its_floor() {
    let draft = draft_running("blind-hole.step", BLIND_HOLE, |op| {
        // Without facing, the stock over the part keeps the short 3 mm
        // cutter's shank from reaching the floor.
        let id = op["id"].as_str().unwrap();
        ["top-facing-", "top-spot-", "top-holes-"]
            .iter()
            .any(|prefix| id.starts_with(prefix))
    })
    .await;
    let app = router_for(App::open_with_registry(None, None).unwrap());
    let (job, snapshot) = upload(&app, "blind-hole.step", BLIND_HOLE, Some(&draft)).await;
    let blind = |snapshot: &Value| {
        let hole = ops(snapshot)
            .find(|op| op["name"] == "Machine 1 × Ø5 mm")
            .expect("suggested Ø5 flat-bottomed blind hole")
            .clone();
        assert_eq!(hole["status"], "generated", "{hole}");
        assert_eq!(hole["enabled"], true, "{hole}");
        // The stock top is 1 mm over the part: the floor at part Z4 is 9 mm down.
        assert_eq!(hole["zMin"], -9.0, "{hole}");
        // A flat floor needs an end mill, and one that fits the hole.
        let tool = snapshot["toolLibrary"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["id"] == hole["toolId"])
            .unwrap_or_else(|| panic!("{hole}"));
        assert_eq!(tool["kind"], "flat", "{tool}");
        assert!(tool["diameter"].as_f64().unwrap() < 5.0, "{tool}");
        hole
    };
    let before = blind(&snapshot);
    let edit = call(
        &app,
        "PATCH",
        &format!("{job}/settings"),
        json!({"rev":snapshot["rev"], "stock":{"bottom":7}}),
        StatusCode::OK,
    )
    .await;
    let thicker = settled(&app, &job, edit["rev"].as_u64().unwrap()).await;
    let after = blind(&thicker);
    assert_eq!(after["toolId"], before["toolId"]);
}

// The authored options of `parallel_finish_keeps_picked_faces_and_authored_options`
// also plan: after facing, a one-way conventional flat finish and a parallel
// finish contained to part of the same face each generate a path that cuts.
#[tokio::test]
async fn coupon_one_way_flat_finish_and_contained_parallel_finish_generate() {
    let draft = draft_running("cube.step", CUBE, |op| {
        op["kind"] == targets::FACING || op["kind"] == targets::FLAT_FINISH
    })
    .await;
    let app = router_for(App::open_with_registry(None, None).unwrap());
    let (job, snapshot) = upload(&app, "cube.step", CUBE, Some(&draft)).await;
    let client = |native: &str| {
        chipwise_cam::spec::native_spec(native)
            .unwrap()
            .client_kinds[0]
            .id
    };
    let flat = ops(&snapshot)
        .find(|op| op["kind"] == client(targets::FLAT_FINISH))
        .expect("suggested flat finish");
    let id = flat["id"].as_str().unwrap();
    let picks = json!({"faces":[flat["targets"]["faces"][0]]});
    let cuts = |op: &Value| {
        assert_eq!(op["status"], "generated", "{op}");
        assert!(
            op["timeBreakdown"]["cutting"].as_f64().unwrap() > 0.0,
            "{op}"
        );
    };
    let edited = call(
        &app,
        "PATCH",
        &format!("{job}/ops/{id}"),
        json!({
            "rev":snapshot["rev"], "targets":picks,
            "params":{"linking":"oneWay","cutDirection":"conventional"}
        }),
        StatusCode::OK,
    )
    .await;
    let planned = settled(&app, &job, edited["rev"].as_u64().unwrap()).await;
    let flat = op(&planned, id);
    cuts(flat);
    assert_eq!(flat["params"]["linking"]["value"], "oneWay", "{flat}");
    assert_eq!(flat["params"]["cutDirection"]["value"], "conventional");

    let containment = json!({"minX": 0.0, "maxX": 10.0, "minY": 0.0, "maxY": 20.0});
    let added = call(
        &app,
        "POST",
        &format!("{job}/ops"),
        json!({
            "rev":planned["rev"], "kind":client(targets::PARALLEL_FINISH), "setup":"top",
            "targets":picks, "after":id, "toolId":"em6",
            "params":{"floorZ":-1.07,"stickout":25,"containment":containment}
        }),
        StatusCode::OK,
    )
    .await;
    let finish_id = added["op"]["id"].as_str().unwrap();
    let planned = settled(&app, &job, added["rev"].as_u64().unwrap()).await;
    let finish = op(&planned, finish_id);
    cuts(finish);
    assert_eq!(finish["params"]["containment"]["value"], containment);
    cuts(op(&planned, id));
}
