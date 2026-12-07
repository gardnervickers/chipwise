//! Outside profiles honour arc lead settings on their finishing pass.

use chipwise_toolpath::{MoveKind, Span};

use super::*;
use crate::api::router_for;

const MANIFOLD: &[u8] = include_bytes!("../../../../../cam/samples/manifold.step");

#[tokio::test]
async fn manifold_outside_profile_uses_its_arc_leads() {
    // Plan only the top outside profile; its own roughing rings clear the
    // band outside the finishing skin.
    let recognized =
        router_for(App::open_with_registry(None, Some(NextRegistry::default())).unwrap());
    let (draft_job, _) = create_job(&recognized, "manifold.step", MANIFOLD).await;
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
        op["enabled"] = json!(op["setup"] == "top" && op["name"] == "Mill outside profile");
    }
    let state = App::open_with_registry(None, None).unwrap();
    let app = router_for(state.clone());
    let (job, snapshot) = upload(&app, "manifold.step", MANIFOLD, Some(&draft)).await;
    let contour = snapshot["setups"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|setup| setup["id"] == "top")
        .flat_map(|setup| setup["ops"].as_array().unwrap())
        .find(|op| op["name"] == "Mill outside profile")
        .expect("default top outside profile");
    let id = contour["id"].as_str().unwrap().to_owned();
    assert_eq!(
        crate::draft::native_param(chipwise_cam::spec::targets::OUTSIDE_PROFILE, "side"),
        Some("side")
    );
    let edited = call(
        &app,
        "PATCH",
        &format!("{job}/ops/{id}"),
        json!({"rev":snapshot["rev"], "params":{
            "side":"outside", "leadInType":"arc", "leadInSize":4.0, "leadOutType":"arc", "leadOutSize":4.0,
        }}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(edited["op"]["status"], "generated", "{}", edited["op"]);

    let session = state.find(job.rsplit('/').next().unwrap()).unwrap();
    let planned = session.lock().unwrap().require_plan().unwrap();
    let authored = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    assert_eq!(
        authored.overrides["side"], "outside",
        "The inspector side must reach the native planner."
    );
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
    assert_eq!(moves[start - 1], MoveKind::Lead, "{moves:?}");
    assert_eq!(moves[last + 1], MoveKind::Lead, "{moves:?}");
}
