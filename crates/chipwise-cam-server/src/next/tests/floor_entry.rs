//! How a flat finish reaches the floor of a closed pocket is the user's to
//! choose (#177).

use chipwise_toolpath::{Move, MoveKind, Span};

use super::*;
use crate::api::router_for;

const POCKET: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/pocket.step");
const FLOOR: &str = "Finish floor Z-5";

/// The pocket coupon's floor finish after its roughing, with `params` set:
/// its moves and the operation as the job shows it.
async fn floor_with(params: Value) -> (Vec<Move>, Value) {
    let recognized =
        router_for(App::open_with_registry(None, Some(NextRegistry::default())).unwrap());
    let (draft_job, _) = create_job(&recognized, "pocket.step", POCKET).await;
    let mut draft = call(
        &recognized,
        "GET",
        &format!("{draft_job}/file"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    draft["settings"]["prefs"]["keepOperationOrder"] = json!(true);
    for op in draft["engine"]["operations"].as_array_mut().unwrap() {
        op["enabled"] = json!(
            matches!(op["kind"].as_str(), Some("roughing" | "adaptive")) || op["name"] == FLOOR
        );
    }
    let state = App::open_with_registry(None, None).unwrap();
    let app = router_for(state.clone());
    let (job, snapshot) = upload(&app, "pocket.step", POCKET, Some(&draft)).await;
    let rough = snapshot["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|op| op["enabled"] == true && op["name"] != FLOOR)
        .collect::<Vec<_>>();
    assert!(!rough.is_empty());
    for op in rough {
        assert_eq!(
            op["status"], "generated",
            "{} {} {}",
            op["name"], op["toolId"], op["reason"]
        );
    }
    let floor = snapshot["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|setup| setup["ops"].as_array().unwrap())
        .find(|op| op["name"] == FLOOR)
        .expect("the pocket's floor finish");
    let id = floor["id"].as_str().unwrap().to_owned();
    let edited = call(
        &app,
        "PATCH",
        &format!("{job}/ops/{id}"),
        json!({"rev":snapshot["rev"], "params":params}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(edited["op"]["status"], "generated", "{}", edited["op"]);

    let session = state.find(job.rsplit('/').next().unwrap()).unwrap();
    let planned = session.lock().unwrap().require_plan().unwrap();
    let path = planned
        .programs
        .iter()
        .flat_map(|program| &program.toolpaths)
        .find(|path| path.op.0 == id)
        .unwrap();
    let moves = path
        .spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .cloned()
        .collect();
    (moves, edited["op"].clone())
}

/// The move that brings the cutter to the depth of its first cut.
fn arrival(moves: &[Move]) -> (MoveKind, f64) {
    let first = moves
        .iter()
        .position(|motion| motion.kind == MoveKind::Cut)
        .expect("a cut");
    let motion = &moves[first - 1];
    let travel = (motion.curve.end() - motion.curve.start())
        .truncate()
        .length();
    (motion.kind, travel)
}

#[tokio::test]
async fn coupon_floor_finish_ramps_through_the_skin_when_asked_to() {
    // Left on automatic it drops beside the wall and plunges the last of
    // the way, straight down through the floor skin.
    let (moves, op) = floor_with(json!({"floorEntry":"auto"})).await;
    let (kind, travel) = arrival(&moves);
    assert_eq!(kind, MoveKind::Plunge, "{moves:?}");
    assert!(travel < 1e-6, "{moves:?}");
    let time = &op["timeBreakdown"];
    assert!(moves.iter().all(|m| m.kind != MoveKind::Ramp));
    assert_eq!(time["ramps"], 0.0, "{time}");
    assert!(time["plunges"].as_f64().unwrap() > 0.0, "{time}");
    assert!(op["readouts"]["operationNotes"].is_null(), "{op}");

    // Asked to ramp, it comes down along the row.
    let (moves, op) = floor_with(json!({"floorEntry":"ramp"})).await;
    let (kind, travel) = arrival(&moves);
    assert_eq!(kind, MoveKind::Ramp, "{moves:?}");
    assert!(travel > 1.0, "the ramp travels {travel} mm: {moves:?}");
    let time = &op["timeBreakdown"];
    assert!(time["ramps"].as_f64().unwrap() > 0.0, "{time}");
    assert!(op["readouts"]["operationNotes"].is_null(), "{op}");
}

#[tokio::test]
async fn ramp_keeps_every_directed_finish_stroke_of_an_enclosed_floor() {
    for (angle, direction, spacing) in [
        (90_f64, "climb", 1.5),
        (35., "conventional", 1.5),
        (35., "conventional", 0.75),
    ] {
        let params = |entry: &str| {
            json!({
                "pattern":"parallel", "passAngle":angle, "cutDirection":direction, "stepover":spacing,
                "boundaryCleanup":false, "floorEntry":entry
            })
        };
        let strokes = |moves: &[Move]| {
            moves
                .iter()
                .filter(|m| m.kind == MoveKind::Cut)
                .map(|m| (m.curve.start(), m.curve.end()))
                .collect::<Vec<_>>()
        };
        let (automatic, _) = floor_with(params("auto")).await;
        let expected = strokes(&automatic);
        assert!(expected.len() >= 2);
        // Diagonal rows clip to short segments at the corners. Those
        // need a ramped entry and the same complete stroke as long rows.
        assert!(expected.iter().any(|(a, b)| (*b - *a).length() > 1.));
        if angle == 35. && spacing == 1.5 {
            assert!(expected.iter().any(|(a, b)| (*b - *a).length() < 1.));
        }
        let (sin, cos) = chipwise_trig::sin_cos(angle.to_radians());
        for &(a, b) in &expected {
            let delta = b - a;
            assert!(delta.length() > 1e-6, "{angle}°: {a:?} to {b:?}");
            assert!((delta.x * sin - delta.y * cos).abs() < 1e-7);
            assert_eq!(delta.x * cos + delta.y * sin < 0., direction == "climb");
        }
        let (ramped, op) = floor_with(params("ramp")).await;
        assert_eq!(strokes(&ramped), expected, "{angle}° {direction}");
        assert!(op["readouts"]["operationNotes"].is_null(), "{op}");
        assert!(ramped.iter().any(|m| m.kind == MoveKind::Ramp));
        for m in &ramped {
            let from = m.curve.start();
            let to = m.curve.end();
            if to.z < from.z && (to.z - expected[0].0.z).abs() < 1e-7 {
                assert_eq!(m.kind, MoveKind::Ramp, "{m:?}");
                assert!((to - from).truncate().length() > 1e-6);
            }
        }
    }
}
