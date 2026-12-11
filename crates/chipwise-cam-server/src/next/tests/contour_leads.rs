//! Outside profiles enter and leave their finishing pass on the leads of the
//! shared lead block.

use chipwise_toolpath::{MoveKind, Span};

use super::*;
use crate::api::router_for;

const PROFILE: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/profile.step");

/// The profile coupon's outside profile, planned alone with `params` set.
/// Its own roughing rings clear the band outside the finishing skin.
async fn profile_with(params: Value) -> (Vec<MoveKind>, Value) {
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
    // Until a lead-in radius is set, its field shows the cutter-sized arc
    // the profile leads in on.
    let radius = &contour["params"]["leadInRadius"];
    assert_eq!(radius["source"], "calc", "{contour}");
    assert!(
        radius["value"].as_f64().is_some_and(|radius| radius > 0.0),
        "{contour}"
    );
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
    (moves, edited["op"].clone())
}

#[tokio::test]
async fn coupon_outside_profile_enters_and_leaves_on_its_arc_leads() {
    // The default lead is a quarter arc; a larger one with a line, and an
    // overlap past the start of the loop, are the user's to set.
    let (moves, op) =
        profile_with(json!({"leadInRadius":3.0, "leadInLine":1.0, "leadOverlap":1.0})).await;
    // Leads that go in as set leave nothing to say.
    assert!(op["readouts"]["limitNotes"].is_null(), "{op}");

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

// A lead that cannot go in as set is replaced, and the toolpath says so in
// one plain line for each end, with what was in the way (#178).
#[tokio::test]
async fn coupon_outside_profile_says_when_its_lead_was_replaced() {
    // A square line off a 10 degree arc runs into the part.
    let (_, op) = profile_with(json!({
        "leadInRadius":5.0, "leadInSweep":10.0, "leadInLine":8.0, "leadInPerpendicular":true,
    }))
    .await;
    let notes: Vec<_> = op["readouts"]["limitNotes"]
        .as_array()
        .expect("lead notes")
        .iter()
        .map(|note| note.as_str().unwrap())
        .collect();
    let [lead_in, lead_out] = notes.as_slice() else {
        panic!("{notes:?}");
    };
    // Each line says where the first such pass is, in the setup frame,
    // and what was in the way of its lead: the outer end of the long lead
    // stands in the stock outside the finishing skin.
    assert!(
        lead_in.starts_with("Lead-in did not fit as set on ")
            && lead_in.contains("near setup X")
            && lead_in.contains("a different lead")
            && lead_in.ends_with("The outer end of the lead would start in stock."),
        "{lead_in}"
    );
    assert!(
        lead_out.starts_with("Lead-out did not fit as set on ")
            && lead_out.contains("near setup X"),
        "{lead_out}"
    );
    let record = &op["readouts"]["planningRecord"]["leads"];
    assert!(
        record.as_array().is_some_and(|leads| !leads.is_empty()),
        "{op}"
    );
    assert_eq!(record[0]["obstacle"], "stock", "{record}");
    assert!(record[0]["at"].is_array(), "{record}");
}
