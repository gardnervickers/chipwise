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
    depth_groups: Option<u64>,
    elapsed_s: f64,
    remaining_mm3: f64,
    max_left_mm: f64,
}

fn rough(bytes: &[u8], traversal: Option<&str>) -> Posted {
    let setup = Setup {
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
    // Exercise the deep, narrow roughing regime explicitly. A shallow
    // starting recipe can divide the draft into several separate slabs.
    let diameter = 6.0;
    settings.insert("stepdown_mm".into(), json!(1.75 * diameter));
    settings.insert("stepover_mm".into(), json!(0.08 * diameter));
    if let Some(traversal) = traversal {
        settings.insert("traversal".into(), json!(traversal));
    }
    let doc = Document::new(Part::from_step(bytes).unwrap(), job);
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&doc, &PlanControl::default()).unwrap();
    let used = &plan.job().operations[0].readouts["roughingOrder"];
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
        depth_groups: used["depthFirst"].as_u64(),
        elapsed_s: replay.motion().total,
        remaining_mm3: summary.remaining_mm3,
        max_left_mm: summary.leftover_max_mm,
    }
}

#[test]
fn compare_keeps_the_original_when_faster_cuts_leave_a_local_patch() {
    let top_down = rough(WIDE, None);
    let tried = rough(WIDE, Some("compare"));
    assert_eq!(top_down.depth_groups, None);
    // The direct traversal is faster with less aggregate stock (below),
    // but the intermediate shelf leaves extra material locally. Compare
    // requires coverage on every section, including that shelf.
    assert_eq!(tried.depth_groups, Some(0));
    assert_eq!(tried.text, top_down.text);
    assert_eq!(
        tried.remaining_mm3.to_bits(),
        top_down.remaining_mm3.to_bits()
    );
    assert_eq!(tried.max_left_mm.to_bits(), top_down.max_left_mm.to_bits());
}

#[test]
fn disappearing_pocket_keeps_the_top_down_program() {
    let top_down = rough(PINCHED, None);
    for choice in ["depthFirst", "compare"] {
        let tried = rough(PINCHED, Some(choice));
        assert_eq!(tried.depth_groups, Some(0));
        assert_eq!(tried.text, top_down.text);
        assert_eq!(
            tried.remaining_mm3.to_bits(),
            top_down.remaining_mm3.to_bits()
        );
    }
}

#[test]
fn direct_taper_releases_the_wide_pocket() {
    let top_down = rough(WIDE, Some("levelFirst"));
    let direct = rough(WIDE, Some("depthFirst"));
    assert!(direct.depth_groups.is_some_and(|n| n > 0));
    assert!(
        direct.text != top_down.text,
        "DepthFirst used the level-first program"
    );
    assert!(direct.elapsed_s < 0.95 * top_down.elapsed_s);
    assert!(direct.remaining_mm3 <= top_down.remaining_mm3);
    assert!(direct.max_left_mm <= top_down.max_left_mm);
}
