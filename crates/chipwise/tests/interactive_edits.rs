//! Edit one dependency at a time, including sibling documents with equal
//! revision numbers. Each fresh oracle starts without the session's caches.
#[allow(dead_code)]
#[path = "../examples/slicer_client.rs"]
mod slicer_client;

use chipwise::{Document, Engine, EngineOptions, Error, Part, PostRequest, SimControl, job::Stock};
use chipwise_stockview::StockSnapshot;
use serde_json::json;
use slicer_client::*;
use std::sync::Arc;

fn identity(snapshot: &Arc<dyn StockSnapshot>) -> ([u8; 32], [u8; 32]) {
    (
        snapshot.material_fingerprint().expect("native material"),
        snapshot
            .cutting_fingerprint()
            .expect("native cutting history"),
    )
}

fn compare(label: &str, warm: &Outcome, fresh: &Outcome) {
    let delta = differences(warm, fresh);
    assert!(delta.is_empty(), "{label} {delta:?}");
    let (a, b) = (warm.plan.planned(), fresh.plan.planned());
    assert_eq!(
        json!(a.programs),
        json!(b.programs),
        "{label} published motions"
    );
    assert_eq!(
        a.committed_stock().map(identity),
        b.committed_stock().map(identity),
        "{label} final"
    );
    for (a, b) in a.programs.iter().zip(&b.programs) {
        assert_eq!(
            a.entry_stock.as_ref().map(identity),
            b.entry_stock.as_ref().map(identity),
            "{label} entry"
        );
        for (x, y) in [
            (&a.stock_before, &b.stock_before),
            (&a.incoming_stock, &b.incoming_stock),
        ] {
            assert!(x.keys().eq(y.keys()));
            for (op, stock) in x {
                assert_eq!(identity(stock), identity(&y[op]), "{label} before {op}");
            }
        }
    }
    let replay = |out: &Outcome| {
        out.verification
            .setups()
            .iter()
            .map(|setup| {
                let r = setup.replay();
                json!([
                    setup.setup(),
                    setup.stock_chain_complete(),
                    r.program_findings,
                    r.stock_findings,
                    r.stock.summary,
                    r.stock.regions,
                    r.stock.collisions,
                    r.motion.findings,
                    r.motion
                        .moves
                        .iter()
                        .map(|m| (m.to, m.source))
                        .collect::<Vec<_>>()
                ])
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(replay(warm), replay(fresh), "{label} replay");
}

const POCKET: &[u8] = include_bytes!("../../../cam/fixtures/coupons/small-pocket.step");
const BLOCK: &[u8] = include_bytes!("../../../cam/fixtures/coupons/tall-block.step");

fn job_for(name: &str, bytes: &[u8]) -> Document {
    document(
        &Part::from_step(bytes).unwrap(),
        name,
        &Choices::new(PROFILES[0]),
    )
    .unwrap()
}

#[test]
fn edits_match_fresh_motion_stock_and_release() {
    let base = job_for("small-pocket.step", POCKET);
    // A host can reimport the same source with a tighter mesh ceiling.
    // Nothing in the saved job or revision number distinguishes these inputs.
    let tighter = || Part::from_step_with_mesh_limit(POCKET, 0.0005).unwrap();
    let refined = Document::new(tighter(), base.job().clone());
    assert_eq!(base.rev(), refined.rev());
    assert_eq!(base.part().bounds(), refined.part().bounds());
    assert!(base.save() == refined.save());
    assert!(base.part().inner().mesh != refined.part().inner().mesh);
    let changed = |edit: fn(&mut chipwise::Job)| {
        let mut doc = base.clone();
        doc.edit(edit);
        doc
    };
    let cases = [
        ("baseline", base.clone()),
        ("refined", refined),
        ("original mesh", base.clone()),
        (
            "stock",
            changed(|j| {
                let Stock::Relative { z_max, .. } = &mut j.stock else {
                    panic!()
                };
                *z_max += 0.5;
            }),
        ),
        (
            "tool",
            changed(|j| {
                j.operations[0]
                    .overrides
                    .insert("tool".into(), json!("em6"));
            }),
        ),
        (
            "order",
            changed(|j| {
                j.reorder_operations(ROTARY, &[FACE_SIDE.into(), FACE_TOP.into(), ROUGH.into()])
                    .unwrap()
            }),
        ),
        ("machine", changed(|j| j.machine = PROFILES[1].into())),
        ("unsupported", changed(|j| j.machine = "xyz".into())),
        ("geometry", job_for("tall-block.step", BLOCK)),
        ("return", base),
    ];
    let mut options = EngineOptions::default();
    options.section_cache_bytes = 8 * 1024 * 1024;
    let engine = Engine::new(options.clone());
    let independent = Engine::new(options.clone());
    let enabled = chipwise_cam::traces::reuse_enabled();
    let empty = independent.section_cache_stats();
    assert_eq!(empty.is_some(), enabled);
    assert_eq!(empty.unwrap_or_default().entries, 0);
    options.stock_cache_bytes = Some(0);
    assert!(Engine::new(options).section_cache_stats().is_none());
    assert!(
        Engine::new(EngineOptions::default())
            .section_cache_stats()
            .is_none()
    );
    let mut prev: Option<Outcome> = None;
    for (label, doc) in cases {
        let warm = run(&engine, &doc).unwrap();
        // Rebuild the analysis as well as the engine. Cloning the authored
        // job preserves all choices without load-time normalization.
        let part = match label {
            "refined" => tighter(),
            "geometry" => Part::from_step(BLOCK).unwrap(),
            _ => Part::from_step(POCKET).unwrap(),
        };
        let oracle = Document::new(part, doc.job().clone());
        assert!(oracle.save() == doc.save(), "{label} changed authored job");
        let fresh = run(&Engine::new(EngineOptions::default()), &oracle).unwrap();
        eprintln!(
            "{label} session {:?} fresh {:?} emitted {}",
            warm.timing,
            fresh.timing,
            warm.posted.files.len()
        );
        compare(label, &warm, &fresh);
        match label {
            "tool" => assert_eq!(warm.plan.toolpaths(ROTARY)[0].tool.0, "em6"),
            "order" => assert_eq!(warm.operations(ROTARY), [FACE_SIDE, FACE_TOP, ROUGH]),
            "machine" => assert_eq!(warm.plan.job().machine, PROFILES[1]),
            "unsupported" => assert!(!warm.operations(ROTARY).iter().any(|id| id == FACE_SIDE)),
            _ => {}
        }
        if label != "unsupported" {
            assert_eq!(warm.posted.files.len(), 2, "{label}");
        }
        if let Some(old) = prev {
            if matches!(label, "refined" | "original mesh") {
                assert!(old.plan.toolpaths(ROTARY) != warm.plan.toolpaths(ROTARY));
                assert!(old.posted.files != warm.posted.files);
            }
            assert!(matches!(
                engine.verify(&doc, &old.plan, &SimControl::default()),
                Err(Error::Stale)
            ));
            assert!(matches!(
                engine.evaluate_post(&doc, &warm.plan, &old.verification, &PostRequest::default()),
                Err(Error::Stale)
            ));
        }
        assert_eq!(independent.section_cache_stats(), empty);
        let before = engine.section_cache_stats();
        assert_eq!(before.is_some(), enabled);
        assert!(before.unwrap_or_default().bytes <= 8 * 1024 * 1024);
        if label == "return" {
            assert_eq!(before.unwrap_or_default().hits > 0, enabled);
            let second = run(&independent, &doc).unwrap();
            compare("second engine", &second, &fresh);
            assert_eq!(
                independent
                    .section_cache_stats()
                    .unwrap_or_default()
                    .entries
                    > 0,
                enabled
            );
            assert_eq!(engine.section_cache_stats(), before);
        }
        prev = Some(warm);
    }
}

#[test]
#[ignore = "dense boundary through two setups and independent verification"]
fn a_changed_history_and_bottom_pass_match_an_independent_plan() {
    let name = "tall-block.step";
    let part = Part::from_step(include_bytes!(
        "../../../cam/fixtures/coupons/tall-block.step"
    ))
    .unwrap();
    let mut doc = document(&part, name, &Choices::new(PROFILES[1])).unwrap();
    let mut options = EngineOptions::default();
    options.section_cache_bytes = 8 * 1024 * 1024;
    let engine = Engine::new(options);
    let first = run(&engine, &doc).unwrap();
    doc.edit(|job| {
        set_top_pass_angle(job, 90.);
        job.operations
            .iter_mut()
            .find(|op| op.id == FACE_BOTTOM)
            .unwrap()
            .overrides
            .insert("pass_angle_deg".into(), json!(90));
    });
    let warm = run(&engine, &doc).unwrap();
    let fresh = run(&Engine::new(EngineOptions::default()), &doc).unwrap();
    compare("changed history and bottom traversal", &warm, &fresh);
    let incoming = |out: &Outcome| {
        let bottom = &out.plan.planned().programs[1];
        identity(&bottom.stock_before[FACE_BOTTOM])
    };
    let (material, history) = incoming(&first);
    let (now, updated) = incoming(&warm);
    assert_eq!(material, now);
    assert_ne!(history, updated);
    assert_ne!(first.plan.toolpaths(VISE), warm.plan.toolpaths(VISE));
    assert_eq!(warm.posted.files.len(), 2);
    assert!(matches!(
        engine.evaluate_post(
            &doc,
            &warm.plan,
            &first.verification,
            &PostRequest::default()
        ),
        Err(Error::Stale)
    ));
}
