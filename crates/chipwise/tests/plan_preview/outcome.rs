//! One wall stop, optionally a deeper interior, and one physically separate
//! finish with linked and omitted strokes.
use chipwise::{Document, Engine, Part, Plan, intent::Target};
use serde_json::{Value, json};

const ID: &str = "7739fe1e-f244-4df5-86d7-3bcd84fe7f00";

fn document(model: &[u8], op: &str, overrides: Value) -> Document {
    let part = Part::from_step(model).unwrap();
    let stock = if op == "roughing" { 2 } else { 0 };
    let mut job = json!({
        "schema_version":2,"step":{"filename":"coupon.step","sha256":part.sha256()},
        "units":"mm","material":"aluminum","machine":"generic-mill",
        "postprocessor":"linuxcnc","post_options":{"g28":false,"units":"mm","pathMode":"off"},
        "stock":{"kind":"relative","xMin":stock,"xMax":stock,"yMin":stock,"yMax":stock,"zMin":0,"zMax":0},
        "setups":[{"id":"top","work_offset":"G54","fixture":"none",
            "axes":{"x":{"direction":[1,0,0]},"z":{"direction":[0,0,1]}},
            "origin":{"reference":"stock","xy":"min_min","z":"top"}}],
        "operations":[{"id":ID,"setup":"top","enabled":true,"kind":op,"name":"Coupon",
            "order":0,"targets":{},"overrides":overrides}],
    });
    if op == "roughing" {
        job["setups"][0]["fixture"] = json!("vise");
        job["setups"][0]["vise"] = json!({"gripDepth":6.145});
        job["operations"][0]["command"] = json!("clear_material");
        job["operations"][0]["method"] = json!("adaptive");
    }
    Document::load(part, &serde_json::to_vec(&job).unwrap()).unwrap()
}

fn rough(model: &[u8]) -> Document {
    document(
        model,
        "roughing",
        json!({
            "tool":"em4","floor_z_mm":-6,"bottom_allowance_mm":0.25,"radial_allowance_mm":0.25,
            "stepover_mm":0.6,"stepdown_mm":1.5,"feed_mm_min":450,"plunge_mm_min":120,"spindle_rpm":7000
        }),
    )
}

fn inspect(engine: &Engine, doc: &Document, side: f64, deepest: f64) -> (Plan, String) {
    let plan = engine.plan(doc, &Default::default()).unwrap();
    let result = plan.outcome("top", ID).unwrap();
    let Target::Roughing(goal) = &result.intent.unwrap().target else {
        panic!()
    };
    let stop = goal.exterior_stop().unwrap();
    assert_eq!(stop.requested_floor, -6.);
    assert_eq!(stop.bottom_allowance, 0.25);
    assert_eq!(stop.vise_limited(), side > -6.);
    assert!((stop.floor - side).abs() < 1e-8);
    assert!((stop.tip_z() - (side + 0.25)).abs() < 1e-8);
    assert_eq!(result.path, Some(&plan.toolpaths("top")[0]));
    assert!(result.omitted.unwrap().is_empty());
    let verified = engine.verify(doc, &plan, &Default::default()).unwrap();
    let simulation = &verified.setups()[0];
    assert!(simulation.posted());
    // This three-axis job's work Z coincides with operation Z. An exterior
    // pass travels outside the plate (2 mm stock margin on all four sides).
    let feed = simulation
        .motion()
        .moves
        .iter()
        .filter(|m| m.op == Some(0) && m.feed.is_some());
    let bottom = feed.clone().map(|m| m.to[2]).reduce(f64::min).unwrap();
    let outside = feed
        .filter(|m| m.to[0] < 2. || m.to[1] < 2. || m.to[0] > 42. || m.to[1] > 32.)
        .map(|m| m.to[2])
        .reduce(f64::min)
        .unwrap();
    assert!((outside - stop.tip_z()).abs() < 0.0001, "{outside}");
    assert!((bottom - deepest).abs() < 0.0001, "{bottom}");
    let posted = engine
        .post(doc, &plan, &verified, &Default::default())
        .unwrap();
    (plan, posted.files[0].text.clone())
}

#[test]
fn exterior_is_independent_of_a_deeper_pocket_and_tracks_grip_edits() {
    let engine = Engine::new(Default::default());
    let mut doc = rough(include_bytes!(
        "../../../../cam/fixtures/coupons/drilled-plate.step"
    ));
    let (first, original) = inspect(&engine, &doc, -2.855, -2.605);
    for (grip, side) in [(0.5, -6.), (6.145, -2.855)] {
        doc.edit(|job| job.setups[0].vise.as_mut().unwrap().grip_depth = Some(grip));
        let (warm, text) = inspect(&engine, &doc, side, side + 0.25);
        let reopened = Document::load(doc.part().clone(), &doc.save()).unwrap();
        let (fresh, expected) = inspect(
            &Engine::new(Default::default()),
            &reopened,
            side,
            side + 0.25,
        );
        assert_eq!(warm.intent("top", ID), fresh.intent("top", ID));
        assert_eq!(text, expected);
        assert_eq!(text == original, grip == 6.145);
        assert_eq!(
            first.intent("top", ID) == warm.intent("top", ID),
            grip == 6.145
        );
    }
    let pocket = rough(include_bytes!(
        "../../../../cam/fixtures/coupons/pocket.step"
    ));
    inspect(&engine, &pocket, -2.855, -3.75);
}

#[test]
fn a_matching_tip_can_be_intentional_and_a_picked_floor_has_no_exterior_goal() {
    let engine = Engine::new(Default::default());
    let mut doc = rough(include_bytes!(
        "../../../../cam/fixtures/coupons/drilled-plate.step"
    ));
    doc.edit(|job| {
        job.setups[0].vise.as_mut().unwrap().grip_depth = Some(0.5);
        job.operations[0]
            .overrides
            .insert("bottom_allowance_mm".into(), json!(3.395));
    });
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    let Target::Roughing(goal) = &plan.intent("top", ID).unwrap().target else {
        panic!()
    };
    let stop = goal.exterior_stop().unwrap();
    assert!(!stop.vise_limited());
    assert!((stop.tip_z() + 2.605).abs() < 1e-8);
    assert_eq!(stop.bottom_allowance, 3.395);
    let mut doc = rough(include_bytes!(
        "../../../../cam/fixtures/coupons/pocket.step"
    ));
    doc.edit(|job| {
        job.operations[0].targets.get_or_insert_default().faces = vec![14];
        job.operations[0]
            .overrides
            .insert("floor_z_mm".into(), json!(-4));
    });
    let picked = engine.plan(&doc, &Default::default()).unwrap();
    let Target::Roughing(goal) = &picked.intent("top", ID).unwrap().target else {
        panic!()
    };
    assert!(goal.exterior_stop().is_none());
    assert_eq!(
        goal.picks.as_ref().unwrap().floors().collect::<Vec<_>>(),
        [-3.75]
    );
}

#[test]
fn partial_finish_keeps_the_missing_strokes_on_the_retained_operation() {
    let doc = document(
        include_bytes!("../../../../cam/fixtures/coupons/deep-pocket.step"),
        "parallel_finish",
        json!({
            "tool":"bm6","stepover_mm":1.0,"feed_mm_min":450,"plunge_mm_min":120,"spindle_rpm":7000
        }),
    );
    let engine = Engine::new(Default::default());
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    let kept = plan.outcome("top", ID).unwrap();
    assert!(!kept.no_material_remaining);
    assert!(kept.path.unwrap().cutting_length() > 0.);
    let gaps = kept.omitted.unwrap();
    assert!(
        gaps.iter()
            .any(|cut| cut.finding.code.as_str() == "plan.entry_blocked" && !cut.traces.is_empty())
    );
    let warm = engine.plan(&doc, &Default::default()).unwrap();
    assert_eq!(warm.outcome("top", ID).unwrap().omitted, Some(gaps));
    assert!(warm.outcome("other", ID).is_none());
}
