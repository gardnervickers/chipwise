//! Posted motion and stock acceptance for reordered drafted-pocket roughing.
use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl, PostRequest, SimControl,
    job::{Setup, Stock, Workholding},
};
use serde_json::json;

// Both coupons have an 11 mm deep circular pocket. The wide floor has a
// 9 mm radius. The pinched floor has a 2 mm radius and cannot take the mill.
const WIDE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/wide-drafted-pocket.step");
const PINCHED: &[u8] = include_bytes!("../../../cam/fixtures/coupons/pinched-drafted-pocket.step");

struct Posted {
    text: String,
    elapsed_s: f64,
    remaining_mm3: f64,
    max_left_mm: f64,
}

fn rough(bytes: &[u8], depth_first: bool) -> Posted {
    let setup = Setup {
        suggest: false,
        ..Default::default()
    };
    let setup_id = setup.id.clone();
    let mut job = Job {
        setups: vec![setup],
        stock: Stock::grown([2.0, 2.0, 1.0], [2.0, 2.0, 1.0]),
        workholding: Some(Workholding::None),
        ..Default::default()
    };
    job.add_operation(
        "roughing",
        &setup_id,
        Default::default(),
        None,
        Default::default(),
    )
    .unwrap();
    let settings = &mut job.operations[0].overrides;
    settings.insert("tool".into(), json!("em6"));
    if depth_first {
        settings.insert("depth_first_taper".into(), json!(true));
    }
    let doc = Document::new(Part::from_step(bytes).unwrap(), job);
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&doc, &PlanControl::default()).unwrap();
    let verified = engine.verify(&doc, &plan, &SimControl::default()).unwrap();
    let posted = engine
        .evaluate_post(&doc, &plan, &verified, &PostRequest::default())
        .unwrap();
    let [replay] = verified.setups() else {
        panic!("expected a single posted setup");
    };
    let [file] = posted.files.as_slice() else {
        panic!("expected a single released program");
    };
    assert!(posted.held.is_empty());
    assert!(replay.posted() && replay.stock_chain_complete());
    assert!(!verified.findings().any(|finding| finding.blocks_post()));
    let summary = &replay.stock().summary;
    assert_eq!(summary.collisions, 0);
    assert_eq!(summary.gouge_max_mm, 0.0);
    Posted {
        text: file.text.clone(),
        elapsed_s: replay.motion().total,
        remaining_mm3: summary.remaining_mm3,
        max_left_mm: summary.leftover_max_mm,
    }
}

#[test]
fn tapered_pocket_uses_the_faster_qualified_order() {
    let top_down = rough(WIDE, false);
    let tried = rough(WIDE, true);
    assert_ne!(tried.text, top_down.text);
    assert!(tried.elapsed_s < 0.95 * top_down.elapsed_s);
    assert!(tried.remaining_mm3 <= top_down.remaining_mm3);
    assert!(tried.max_left_mm <= top_down.max_left_mm);
}

#[test]
fn disappearing_pocket_keeps_the_top_down_program() {
    let top_down = rough(PINCHED, false);
    let tried = rough(PINCHED, true);
    assert_eq!(tried.text, top_down.text);
    assert_eq!(
        tried.remaining_mm3.to_bits(),
        top_down.remaining_mm3.to_bits()
    );
}
