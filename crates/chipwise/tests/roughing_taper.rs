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
    upper_end: Option<usize>,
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
    // The WIDE draft spans Z5..16. With 0.2 mm floor leave, the
    // two equal 5.5 mm slabs meet at part Z10.7, G54 Z−6.3.
    // Match the last pocket cut there to within half a posted unit
    // before descending into the lower slab. Exclude the outside profile.
    const SPLIT: f64 = -6.3;
    const HALF_UNIT: f64 = 0.00005;
    let upper_end = replay
        .motion()
        .moves
        .iter()
        .take_while(|m| m.to[2] >= SPLIT - HALF_UNIT)
        .filter(|m| {
            !m.is_non_cutting()
                && (m.from[2] - SPLIT).abs() <= HALF_UNIT
                && (m.to[2] - SPLIT).abs() <= HALF_UNIT
                && (m.to[0] - 23.).hypot(m.to[1] - 20.) < 9.
        })
        .map(|m| m.line)
        .last();
    if bytes == WIDE {
        // Check both sides of the taper throughout the two slabs.
        // The 0.3 mm fine depth can leave at most 0.1 mm of radial
        // staircase on this 1:3 slope beyond the 0.3 mm wall leave.
        // Allow the job's 0.1 mm tolerance on either side.
        let stock = replay.stock();
        let grid = stock.sampling_grid();
        let ix = grid.dims[0] / 2;
        let x = grid.min[0] + (ix as f64 + 0.5) * grid.pitch[0] - 23.;
        let mut checked = [false; 2];
        for iz in 0..grid.dims[2] {
            let z = grid.min[2] + (iz as f64 + 0.5) * grid.pitch[2] + 17.;
            if !(5.2..16.).contains(&z) {
                continue;
            }
            let mut walls = stock.dexel_intervals(1, [iz, ix]).unwrap();
            let [_, near] = walls.next().unwrap();
            let [far, _] = walls.next().unwrap();
            assert!(walls.next().is_none() && near < 20. && far > 20.);
            for y in [near, far] {
                let left = 9. + (z - 5.) / 3. - x.hypot(y - 20.);
                assert!((0.2..=0.5).contains(&left), "Z{z}, Y{y} leaves {left}");
            }
            checked[usize::from(z > 10.7)] = true;
        }
        assert_eq!(checked, [true, true]);
    }
    Posted {
        upper_end,
        text: file.text.clone(),
        depth_groups: used["depthFirst"].as_u64(),
        elapsed_s: replay.motion().total,
        remaining_mm3: summary.remaining_mm3,
        max_left_mm: summary.leftover_max_mm,
    }
}

#[test]
fn compare_preserves_the_upper_slab_with_a_local_stock_patch() {
    let top_down = rough(WIDE, None);
    let tried = rough(WIDE, Some("compare"));
    assert_eq!(top_down.depth_groups, None);
    // Both faster upper orders leave an extra sampled patch near part
    // (0.17, -11.68, 14.27). Protect the whole rejected slab, independent
    // of which order qualifies below it.
    let end = top_down.upper_end.expect("upper cuts");
    assert_eq!(tried.upper_end, Some(end));
    assert!(
        tried
            .text
            .lines()
            .take(end)
            .eq(top_down.text.lines().take(end))
    );
    match tried.depth_groups {
        Some(0) => assert_eq!(tried.text, top_down.text),
        Some(1) => assert!(tried.elapsed_s < top_down.elapsed_s),
        other => panic!("expected at most one reordered slab, got {other:?}"),
    }
    assert!(tried.remaining_mm3 <= top_down.remaining_mm3);
    assert!(tried.max_left_mm <= top_down.max_left_mm);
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
