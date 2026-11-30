use chipwise_camcore::{
    chart::CylinderChart,
    pattern::{DirectionHint, Pass, Pattern, PatternCtx},
    pipeline::CancellationToken,
};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{Aabb2, Point2, Point3, Unit3, tolerance::ToleranceBudget};
use chipwise_ops_surface::parallel::{CuttingDirection, ParallelFinish};
use chipwise_toolpath::OpId;

#[test]
fn parallel_uses_the_chart_metric_and_preserves_travel_direction() {
    let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, 2.0, Unit3::Y)
        .unwrap()
        .with_domain(Aabb2 {
            min: Point2::ZERO,
            max: Point2::new(2.0, 2.0),
        })
        .unwrap();
    let ctx = PatternCtx {
        op: &OpId("test-cylinder-rows".into()),
        chart: &chart,
        region: None,
        cutter: &Cutter::new(CutterShape::Ball { diameter: 1.0 }, 2.0).unwrap(),
        tolerance: &ToleranceBudget::finishing(),
        stock: None,
        depth: 1.0,
        cancellation: &CancellationToken::default(),
    };
    for (direction, expected) in [
        (CuttingDirection::Climb, [false, false, false]),
        (CuttingDirection::Conventional, [true, true, true]),
        (CuttingDirection::Zigzag, [false, true, false]),
    ] {
        let passes = ParallelFinish {
            angle: 0.0,
            stepover: 1.0,
            direction,
            slope: None,
            part: None,
            allowance: 0.0,
        }
        .generate(&ctx)
        .unwrap();
        // At radius 3 the circumferential chart coordinate has stretch 3/2.
        assert_eq!(passes.len(), expected.len());
        for (index, (pass, reverse)) in passes.iter().zip(expected).enumerate() {
            let Pass::Chart { info, path, .. } = pass else {
                panic!("expected a chart guide");
            };
            let [segment] = path.segments.as_slice() else {
                panic!("expected a single raster segment");
            };
            let (a, b) = (segment.from(), segment.to());
            assert!((a.y - (1.0 + (index as f64 - 1.0) / 1.5)).abs() < 1e-12);
            assert_eq!(a.y, b.y);
            assert_eq!(a.x > b.x, reverse);
            assert_eq!(info.direction == DirectionHint::Reverse, reverse);
        }
    }
}
