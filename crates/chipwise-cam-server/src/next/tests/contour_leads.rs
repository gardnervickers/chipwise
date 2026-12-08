//! Outside profiles enter and leave their finishing pass on the leads of the
//! shared lead block.

use chipwise_toolpath::{MoveKind, Span};

use super::*;
use crate::api::router_for;

const PROFILE: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/profile.step");

#[tokio::test]
async fn coupon_outside_profile_enters_and_leaves_on_its_arc_leads() {
    // Plan only the outside profile; its own roughing rings clear the band
    // outside the finishing skin.
    let recognized =
        router_for(App::open_with_registry(None, Some(NextRegistry::default())).unwrap());
    let (draft_job, _) = create_job(&recognized, "profile.step", PROFILE).await;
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
        op["enabled"] = json!(op["name"] == "Mill outside profile");
    }
    let state = App::open_with_registry(None, None).unwrap();
    let app = router_for(state.clone());
    let (job, snapshot) = upload(&app, "profile.step", PROFILE, Some(&draft)).await;
    let contour = snapshot["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|setup| setup["ops"].as_array().unwrap())
        .find(|op| op["name"] == "Mill outside profile")
        .expect("default outside profile");
    let id = contour["id"].as_str().unwrap().to_owned();
    // The default lead is a quarter arc; a larger one with a line, and an
    // overlap past the start of the loop, are the user's to set.
    let edited = call(
        &app,
        "PATCH",
        &format!("{job}/ops/{id}"),
        json!({"rev":snapshot["rev"], "params":{"leadInRadius":3.0, "leadInLine":1.0, "leadOverlap":1.0}}),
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
    let moves: Vec<_> = path
        .spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .map(|motion| motion.kind)
        .collect();
    // Roughing rings may ramp on their own track, which keeps the wall
    // allowance. The finishing loop enters and leaves along its arc leads,
    // so nothing ramps or withdraws on the finished contour.
    let first = moves
        .iter()
        .position(|&kind| kind == MoveKind::Cut)
        .unwrap();
    let last = moves
        .iter()
        .rposition(|&kind| kind == MoveKind::Cut)
        .unwrap();
    let start = moves[first..=last]
        .iter()
        .rposition(|&kind| kind != MoveKind::Cut)
        .map_or(first, |index| first + index + 1);
    // An arc and its line on each end.
    assert_eq!(moves[start - 2..start], [MoveKind::Lead; 2], "{moves:?}");
    assert_eq!(moves[last + 1..=last + 2], [MoveKind::Lead; 2], "{moves:?}");
}
