use camlib::{
    motion::{Motion, MoveKind},
    operation::OperationPlan,
    pocket::Operation,
    roughing::RoughingClearing,
    stock::Stock,
    stream::StreamManifest,
};

fn rough(manifest: &StreamManifest, compact: bool) -> (Vec<Motion>, Stock, usize) {
    let cancel = || false;
    let mut stock = Stock::new(manifest.stock.height().unwrap().clone()).unwrap();
    let mut plan = OperationPlan::prepare_with_stock(
        manifest.operations[0].clone(),
        &manifest.tools[0],
        &stock,
        manifest.initial_position_mm,
        1,
        &cancel,
    )
    .unwrap();
    if compact {
        let OperationPlan::Roughing(plan) = &mut plan else {
            panic!("expected roughing");
        };
        plan.compact_cleared_adaptive_returns();
    }
    let tool = manifest.tools[0].prepare().unwrap();
    let mut motions = Vec::<Motion>::new();
    while let Some(motion) = plan.next_motion_with_stock(&stock, &cancel).unwrap() {
        assert_eq!(motion.id, motions.len() as u64 + 1);
        let expected_start = motions
            .last()
            .map_or(manifest.initial_position_mm, |last| last.curve.end());
        assert_eq!(motion.curve.start(), expected_start);
        let delta = stock
            .preview_sweep(&tool, &motion, 1., manifest.sweep, &cancel)
            .unwrap();
        stock.apply_delta(&delta).unwrap();
        motions.push(motion);
    }
    plan.finish_report(&cancel).unwrap();
    let OperationPlan::Roughing(plan) = plan else {
        panic!("expected roughing");
    };
    let mut returns = 0;
    for layer in &plan.report().layers {
        let report = &layer.clearing;
        assert!(
            report["max_bounded_engagement_deg"].as_f64().unwrap()
                <= report["max_engagement_deg"].as_f64().unwrap()
        );
        returns += report["committed_tube_advances"].as_u64().unwrap() as usize;
    }
    (motions, stock, returns)
}

#[test]
fn adaptive_returns_use_certified_tubes_without_recutting_the_guide() {
    let mut manifest: StreamManifest = serde_json::from_str(include_str!(
        "../../../cam/vendor/camlib/fixtures/operations/roughing-adaptive.json"
    ))
    .unwrap();
    let Operation::Roughing(op) = &mut manifest.operations[0] else {
        panic!("expected roughing");
    };
    op.omit_empty_cuts = true;
    let RoughingClearing::Adaptive {
        boundary_tolerance_mm,
        min_orbit_radius_mm,
        local_orbit_tolerance_mm,
        ..
    } = &mut op.clearing
    else {
        panic!("expected adaptive clearing");
    };
    *min_orbit_radius_mm = None;
    *local_orbit_tolerance_mm = None;
    let return_tolerance = *boundary_tolerance_mm + 3. * 16. * op.tolerance_mm;
    let (baseline, baseline_stock, original_returns) = rough(&manifest, false);
    let (compact, compact_stock, returns) = rough(&manifest, true);
    assert_eq!(original_returns, 0);
    assert!(returns > 0);
    let cuts = |motions: &[Motion]| {
        motions
            .iter()
            .filter(|motion| motion.kind == MoveKind::Cut)
            .count()
    };
    eprintln!(
        "{} -> {} moves, {} -> {} cutting orbits, {returns} compact returns",
        baseline.len(),
        compact.len(),
        cuts(&baseline),
        cuts(&compact)
    );
    assert!(compact.len() * 4 < baseline.len() * 3);
    assert!(cuts(&compact) < cuts(&baseline));
    let end = |motions: &[Motion]| motions.last().unwrap().curve.end();
    let ([x, y, z], [baseline_x, baseline_y, baseline_z]) = (end(&compact), end(&baseline));
    assert_eq!(z, baseline_z);
    assert!((x - baseline_x).hypot(y - baseline_y) <= return_tolerance + 1e-9);
    assert_eq!(compact_stock.cells(), baseline_stock.cells());
}
