//! How a flat finish reaches the floor of a closed pocket is the user's to
//! choose (#177).

use chipwise_toolpath::{MoveKind, Span};

use super::*;
use crate::api::router_for;

const POCKET: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/pocket.step");
const FLOOR: &str = "Finish floor Z-5";

/// A move's kind, how far it travels across the floor and the height it
/// ends at.
type Reach = (MoveKind, f64, f64);

/// The pocket coupon's floor finish after its roughing, with `params` set:
/// its moves and the operation as the job shows it.
async fn floor_with(params: Value) -> (Vec<Reach>, Value) {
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
        let name = op["name"].as_str().unwrap_or_default();
        op["enabled"] = json!(name.starts_with("Rough ") || name == FLOOR);
    }
    let state = App::open_with_registry(None, None).unwrap();
    let app = router_for(state.clone());
    let (job, snapshot) = upload(&app, "pocket.step", POCKET, Some(&draft)).await;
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
        .map(|motion| {
            let (from, to) = (motion.curve.start(), motion.curve.end());
            (motion.kind, (to - from).truncate().length(), to.z)
        })
        .collect();
    (moves, edited["op"].clone())
}

/// The move that brings the cutter to the depth of its first cut.
fn arrival(moves: &[Reach]) -> Reach {
    let first = moves
        .iter()
        .position(|&(kind, ..)| kind == MoveKind::Cut)
        .expect("a cut");
    moves[first - 1]
}

#[tokio::test]
async fn coupon_floor_finish_ramps_through_the_skin_when_asked_to() {
    // Left on automatic it drops beside the wall and plunges the last of
    // the way, straight down through the floor skin.
    let (moves, op) = floor_with(json!({"floorEntry":"auto"})).await;
    let (kind, travel, _) = arrival(&moves);
    assert_eq!(kind, MoveKind::Plunge, "{moves:?}");
    assert!(travel < 1e-6, "{moves:?}");
    assert!(op["readouts"]["operationNotes"].is_null(), "{op}");

    // Asked to ramp, it comes down along the row.
    let (moves, op) = floor_with(json!({"floorEntry":"ramp"})).await;
    let (kind, travel, _) = arrival(&moves);
    assert_eq!(kind, MoveKind::Ramp, "{moves:?}");
    assert!(travel > 1.0, "the ramp travels {travel} mm: {moves:?}");
    assert!(op["readouts"]["operationNotes"].is_null(), "{op}");
}

// A 12 mm cutter in a 20 x 14 mm pocket has no room to helix at the start
// of a row. The toolpath ramps in and says that it did.
#[tokio::test]
async fn coupon_floor_finish_says_when_its_helix_did_not_fit() {
    let (moves, op) = floor_with(json!({"floorEntry":"helix"})).await;
    let (kind, travel, _) = arrival(&moves);
    assert_eq!(kind, MoveKind::Ramp, "{moves:?}");
    assert!(travel > 1.0, "{moves:?}");
    let notes = op["readouts"]["operationNotes"]
        .as_array()
        .expect("a note on the toolpath");
    assert_eq!(
        notes.as_slice(),
        [json!(
            "A helix entry did not fit on 1 pass: it ramps in instead. There is no room for the helix at the start of the row."
        )],
        "{op}"
    );
}
