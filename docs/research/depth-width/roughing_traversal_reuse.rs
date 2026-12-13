//! Posted stock-history exercise for Adaptive traversal.
//!
//! Copy this file to `crates/chipwise/tests/` in a disposable checkout.
//! Run `CHIPWISE_CAM_TIMINGS=1 RAYON_NUM_THREADS=2 cargo test --profile quick
//! -p chipwise --test roughing_traversal_reuse -- --nocapture`.
//!
//! On NixOS, the final candidate (`native.rs` SHA-256 `2bd2d8288eb4`,
//! `taper.rs` `0995c30b0f22`) passed all nine runs in 136.20 s with
//! diagnostic logging enabled. Facing at model top +0.6 mm qualified
//! depth-first at chart depth −11.800 mm. Facing at model top changed
//! the incoming stock and also qualified −6.392 mm.
//! Undo recovered the original stock and result without rerunning either
//! operation. Warm and independently reimported fresh plans agreed on
//! incoming and final stock history, motion, gaps, and released programs.
//! Each revision kept some reordered work. The ordinary-path equality
//! check stays conditional so the driver also accepts a complete fallback.
use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl, PostRequest, SimControl,
    job::{Setup, Stock, Workholding},
};
use chipwise_stockview::StockSnapshot;
use serde_json::{Value, json};

const WIDE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/wide-drafted-pocket.step");

fn stock_record(stock: &dyn StockSnapshot) -> Value {
    json!([
        stock.material_fingerprint().expect("native material"),
        stock.cutting_fingerprint().expect("native cutting history"),
        stock.last_commit(),
    ])
}

struct Run {
    incoming: Value,
    final_stock: Value,
    roughing: Value,
    gaps: Value,
    replay: Value,
    posted: chipwise::Posted,
}

fn run(engine: &Engine, doc: &Document, rough: &str) -> Run {
    let mut control = PlanControl::default();
    control.record_stock = true;
    control.keep_final_stock = true;
    let plan = engine.plan(doc, &control).unwrap();
    let planned = plan.planned();
    let [program] = planned.programs.as_slice() else {
        panic!("expected one planned program");
    };
    let path = plan
        .toolpaths(&doc.job().setups[0].id)
        .iter()
        .find(|path| path.op.0 == rough)
        .expect("planned roughing operation");
    let verified = engine.verify(doc, &plan, &SimControl::default()).unwrap();
    let [setup] = verified.setups() else {
        panic!("expected one replayed setup");
    };
    assert!(setup.posted() && setup.stock_chain_complete());
    assert_eq!(setup.stock().summary.collisions, 0);
    assert_eq!(setup.stock().summary.gouge_max_mm, 0.0);
    let posted = engine
        .evaluate_post(doc, &plan, &verified, &PostRequest::default())
        .unwrap();
    assert!(posted.held.is_empty(), "{:?}", posted.held);
    assert_eq!(posted.files.len(), 1);
    let motion = setup.motion();
    let outcome = planned
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == rough)
        .expect("roughing operation outcome");
    Run {
        incoming: stock_record(program.stock_before[rough].as_ref()),
        final_stock: stock_record(planned.committed_stock().unwrap().as_ref()),
        roughing: json!(path),
        gaps: json!(outcome.adaptive_gaps()),
        replay: json!([
            setup.stock().summary,
            motion.total.to_bits(),
            motion
                .moves
                .iter()
                .map(|m| (m.to, m.source, m.op, m.t0.to_bits(), m.t1.to_bits()))
                .collect::<Vec<_>>()
        ]),
        posted,
    }
}

fn face_height(offset: f64) -> Value {
    json!({"bottom":{"from":"modelTop","offset":offset}})
}

#[test]
fn depth_first_matches_fresh_after_predecessor_edit() {
    let setup = Setup {
        suggest: false,
        ..Default::default()
    };
    let setup_id = setup.id.clone();
    let mut job = Job {
        setups: vec![setup],
        stock: Stock::grown([2., 2., 1.], [2., 2., 1.]),
        workholding: Some(Workholding::None),
        ..Default::default()
    };
    let face = job
        .add_operation(
            "facing",
            &setup_id,
            Default::default(),
            None,
            Default::default(),
        )
        .unwrap();
    let rough = job
        .add_operation(
            "roughing",
            &setup_id,
            Default::default(),
            Some(&face),
            Default::default(),
        )
        .unwrap();
    job.operations[0]
        .overrides
        .insert("tool".into(), json!("em6"));
    job.operations[1]
        .overrides
        .insert("tool".into(), json!("em6"));
    job.operations[1]
        .overrides
        .insert("traversal".into(), json!("depthFirst"));
    let mut doc = Document::new(Part::from_step(WIDE).unwrap(), job);
    let session = Engine::new(EngineOptions::default());
    let mut baseline_stock = None;
    let mut ordinary = Vec::new();
    for (index, offset) in [0.6, 0., 0.6].into_iter().enumerate() {
        doc.edit(|job| {
            assert_eq!(job.operations[0].id, face);
            job.operations[0]
                .overrides
                .insert("heights".into(), face_height(offset));
        });
        eprintln!("traversal reuse case {index} warm face height {offset}");
        let warm = run(&session, &doc, &rough);
        let reimport = |job| Document::new(Part::from_step(WIDE).unwrap(), job);
        let fresh = run(
            &Engine::new(EngineOptions::default()),
            &reimport(doc.job().clone()),
            &rough,
        );
        assert_eq!(warm.incoming, fresh.incoming);
        assert_eq!(warm.final_stock, fresh.final_stock);
        assert_eq!(warm.gaps, fresh.gaps);
        assert!(
            warm.roughing == fresh.roughing,
            "warm roughing path changed in case {index}"
        );
        assert!(
            warm.replay == fresh.replay,
            "warm replay changed in case {index}"
        );
        assert!(
            warm.posted == fresh.posted,
            "warm post changed in case {index}"
        );
        if let Some(baseline) = &baseline_stock {
            assert_eq!(warm.incoming == *baseline, index == 2);
        } else {
            baseline_stock = Some(warm.incoming.clone());
        }

        let mut level_first = doc.job().clone();
        level_first.operations[1]
            .overrides
            .insert("traversal".into(), json!("levelFirst"));
        let standard = run(
            &Engine::new(EngineOptions::default()),
            &reimport(level_first),
            &rough,
        );
        let kept_ordinary = warm.roughing == standard.roughing;
        if kept_ordinary {
            assert_eq!(warm.final_stock, standard.final_stock);
            assert_eq!(warm.gaps, standard.gaps);
            assert!(
                warm.replay == standard.replay,
                "rollback replay differs in case {index}"
            );
            assert_eq!(warm.posted.files, standard.posted.files);
        }
        ordinary.push(if kept_ordinary { '1' } else { '0' });
    }
    let ordinary: String = ordinary.into_iter().collect();
    eprintln!("traversal reuse ordinary sequence (1 = exact ordinary roughing path): {ordinary}");
}
