use camlib::{
    motion::MoveKind, operation::OperationPlan, pocket::Operation, stock::Stock,
    stream::StreamManifest,
};

struct RoughingRun {
    stock: Stock,
    end: [f64; 3],
    feed_seconds: f64,
    fast_link_mm: f64,
    cutting_feed_link_mm: f64,
}

fn rough(manifest: &StreamManifest) -> RoughingRun {
    let cancel = || false;
    let mut stock = Stock::new(manifest.stock.height().unwrap().clone()).unwrap();
    let Operation::Roughing(op) = &manifest.operations[0] else {
        panic!("expected roughing");
    };
    let mut plan = OperationPlan::prepare_with_stock(
        manifest.operations[0].clone(),
        &manifest.tools[0],
        &stock,
        manifest.initial_position_mm,
        1,
        &cancel,
    )
    .unwrap();
    let tool = manifest.tools[0].prepare().unwrap();
    let mut end = manifest.initial_position_mm;
    let mut move_id = 1;
    let mut feed_seconds = 0.;
    let mut fast_link_mm = 0.;
    let mut cutting_feed_link_mm = 0.;
    while let Some(motion) = plan.next_motion_with_stock(&stock, &cancel).unwrap() {
        assert_eq!(motion.id, move_id);
        assert_eq!(motion.curve.start(), end);
        end = motion.curve.end();
        move_id += 1;
        let delta = stock
            .preview_sweep(&tool, &motion, 1., manifest.sweep, &cancel)
            .unwrap();
        if let Some(feed) = motion.feed_mm_min {
            let length = motion.curve.prepare(op.tolerance_mm).unwrap().length_mm();
            feed_seconds += 60. * length / feed;
            if motion.kind == MoveKind::Link {
                if feed > op.feed_mm_min {
                    assert_eq!(Some(feed), op.link_feed_mm_min);
                    assert!(
                        delta.changes().is_empty(),
                        "fast link {} changes the stock",
                        motion.id
                    );
                    fast_link_mm += length;
                } else {
                    assert_eq!(feed, op.feed_mm_min);
                    cutting_feed_link_mm += length;
                }
            }
        }
        stock.apply_delta(&delta).unwrap();
    }
    plan.finish_report(&cancel).unwrap();
    let OperationPlan::Roughing(plan) = plan else {
        panic!("expected roughing");
    };
    assert_eq!(plan.report().completed_layers, plan.report().layers.len());
    for layer in &plan.report().layers {
        let report = &layer.clearing;
        assert!(report["engagement_proved_strokes"].as_u64().unwrap() > 0);
        assert!(
            report["proven_max_engagement_deg"].as_f64().unwrap()
                <= report["engagement_limit_deg"].as_f64().unwrap() + 1e-8
        );
    }
    RoughingRun {
        stock,
        end,
        feed_seconds,
        fast_link_mm,
        cutting_feed_link_mm,
    }
}

#[test]
fn faster_adaptive_returns_preserve_committed_stock() {
    let mut manifest: StreamManifest = serde_json::from_str(include_str!(
        "../../../cam/vendor/camlib/fixtures/operations/roughing-adaptive.json"
    ))
    .unwrap();
    let baseline = rough(&manifest);
    let Operation::Roughing(op) = &mut manifest.operations[0] else {
        panic!("expected roughing");
    };
    op.link_feed_mm_min = Some(5000.);
    let faster = rough(&manifest);
    assert_eq!(baseline.fast_link_mm, 0.);
    assert!(faster.fast_link_mm > 0. && faster.cutting_feed_link_mm > 0.);
    assert!(faster.feed_seconds < baseline.feed_seconds);
    assert_eq!(faster.end, baseline.end);
    assert_eq!(faster.stock.cells(), baseline.stock.cells());
}
