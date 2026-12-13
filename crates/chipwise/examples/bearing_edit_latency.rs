//! Compare a local edit on the complete saved bearing-block job to a
//! separate engine and import. Run from the workspace root. The single
//! argument is record, final, both (default), or neither. Plan timings
//! include synchronous logging. This example emits no NC files.
#[allow(dead_code)]
mod slicer_client;
use chipwise::{
    Document, Engine, EngineOptions, Error, Part, PlanControl, PostRequest, SimControl,
};
use slicer_client::*;
use std::{sync::Arc, time::Instant};

fn observe(engine: &Engine, doc: &Document, label: &'static str) -> Result<Outcome, Error> {
    let mut control = PlanControl::default();
    let mode = std::env::args().nth(1).unwrap_or_else(|| "both".into());
    control.record_stock = matches!(mode.as_str(), "record" | "both");
    control.keep_final_stock = matches!(mode.as_str(), "final" | "both");
    let at = Instant::now();
    control.preview = Some(Arc::new(move |p| {
        eprintln!(
            "PATH {label} {} {} {} {}",
            at.elapsed().as_millis(),
            p.pass,
            p.operation,
            p.path.is_some()
        )
    }));
    control.draft_geometry = Some(Arc::new(move |p| {
        eprintln!(
            "DRAFT {label} {} {} {} {}",
            at.elapsed().as_millis(),
            p.pass,
            p.operation,
            p.pieces.len()
        )
    }));
    let plan = engine.plan(doc, &control)?;
    let planned = at.elapsed();
    eprintln!("PLAN {label} {planned:?}");
    let verification = engine.verify(doc, &plan, &SimControl::default())?;
    let verified = at.elapsed();
    eprintln!("VERIFY {label} {verified:?}");
    let posted = engine.evaluate_post(doc, &plan, &verification, &PostRequest::default())?;
    let timing = Timing {
        plan: planned,
        verify: verified - planned,
        post: at.elapsed() - verified,
    };
    eprintln!(
        "DONE {label} {timing:?} emitted {} sections {:?}",
        posted.files.len(),
        engine.section_cache_stats()
    );
    let out = Outcome {
        plan,
        verification,
        posted,
        timing,
    };
    assert!(out.shortfalls().is_empty());
    assert_eq!(out.posted.files.len(), 1);
    Ok(out)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if !matches!(
        std::env::args().nth(1).as_deref(),
        None | Some("record" | "final" | "both" | "neither")
    ) {
        return Err("expected record, final, both or neither".into());
    }
    let step = std::fs::read("cam/samples/bearing-block.step")?;
    let json: serde_json::Value =
        serde_json::from_slice(&std::fs::read("cam/samples/bearing-block.job.json")?)?;
    let part = Part::from_step(&step)?;
    let draft = chipwise::config::read_draft(json)?;
    assert!(draft.limitations_details().is_empty());
    let job = draft.prepare_for_plan(part.inner())?;
    let mut doc = Document::new(part, job);
    let mut options = EngineOptions::default();
    options.section_cache_bytes = 0;
    let engine = Engine::new(options);
    let first = observe(&engine, &doc, "initial")?;
    let noop = observe(&engine, &doc, "noop")?;
    assert!(differences(&first, &noop).is_empty());
    // Drop the newer owner first. The original plan remains live.
    drop(noop);
    doc.edit(|j| {
        j.operations
            .last_mut()
            .unwrap()
            .overrides
            .insert("feed_mm_min".into(), serde_json::json!(600.0));
    });
    let edit = observe(&engine, &doc, "feed")?;
    assert!(first.posted.files != edit.posted.files);
    assert!(first.plan.toolpaths("top") != edit.plan.toolpaths("top"));
    assert!(matches!(
        engine.verify(&doc, &first.plan, &SimControl::default()),
        Err(Error::Stale)
    ));
    assert!(matches!(
        engine.evaluate_post(
            &doc,
            &edit.plan,
            &first.verification,
            &PostRequest::default()
        ),
        Err(Error::Stale)
    ));
    drop(first);
    let fresh = Document::new(Part::from_step(&step)?, doc.job().clone());
    let reference = observe(&Engine::new(EngineOptions::default()), &fresh, "fresh")?;
    assert_eq!(differences(&edit, &reference), Vec::<String>::new());
    // In this saved job one setup carries all twelve operations.
    let evidence = |out: &Outcome| {
        assert_eq!(out.verification.setups().len(), 1);
        let replay = out.verification.setups()[0].replay();
        serde_json::json!([
            replay.ops,
            replay.stock.regions,
            replay.stock.summary,
            replay.stock.collisions,
            replay
                .motion
                .moves
                .iter()
                .map(|m| (m.op, m.source, m.t0.to_bits(), m.t1.to_bits()))
                .collect::<Vec<_>>()
        ])
    };
    assert!(evidence(&edit) == evidence(&reference));
    let stock = |out: &Outcome| {
        let plan = out.plan.planned();
        assert_eq!(plan.programs.len(), 1);
        let identity = |s: &Arc<dyn chipwise_stockview::StockSnapshot>| {
            (
                s.material_fingerprint(),
                s.cutting_fingerprint(),
                s.clock_s().map(f64::to_bits),
                s.spindle_rpm().map(f64::to_bits),
                serde_json::json!(s.last_commit()),
            )
        };
        (
            plan.programs[0]
                .stock_before
                .iter()
                .map(|(k, v)| (k.clone(), identity(v)))
                .collect::<std::collections::BTreeMap<_, _>>(),
            plan.committed_stock().map(identity),
        )
    };
    assert!(stock(&edit) == stock(&reference));
    eprintln!("MATCH");
    Ok(())
}
