mod support;

use std::sync::Mutex;

use chipwise_camcheck::coupon::rest::channel;
use chipwise_camcore::{
    chart::{Chart, CylinderChart},
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::{PlanErrorKind, Stage},
};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{Bvh, Point2, Point3, Unit3};
use chipwise_ops_surface::{
    rest::{FinishPattern, RestFinish, RestSettings, RestSource},
    rest_rough::RestRough,
};

#[test]
fn shallow_raster_leaves_the_first_balls_track_alone() {
    let part = channel(0.3).unwrap();
    let bvh = Bvh::new(&part);
    let stock = support::prior_ball();
    let chart = support::chart();
    let cutter = Cutter::new(CutterShape::Ball { diameter: 1.0 }, 4.0).unwrap();
    let ctx = PatternCtx {
        stock: Some(&stock),
        ..support::context(&chart, &cutter)
    };
    let notes = Mutex::new(Vec::new());
    let pattern = RestFinish {
        part: &bvh,
        settings: RestSettings {
            source: RestSource::InProcess,
            ..support::reference()
        },
        pattern: FinishPattern::Parallel,
        stepdown_mm: 0.4,
        stepover_mm: 0.2,
        angle: 0.0,
        cut_feed: 100.0,
        notes: &notes,
    };
    let passes = pattern.generate(&ctx).unwrap();
    assert!(!passes.is_empty(), "{notes:?}");
    for pass in passes {
        let Pass::Chart { path, .. } = pass else {
            panic!("expected parallel guide");
        };
        for segment in path.segments {
            assert!(segment.from().y.abs() > 0.35);
            assert!(segment.to().y.abs() > 0.35);
        }
    }
}

/// Rest finishing and rest roughing read their residue in sections of a
/// named plane before their settings, so a cylinder chart is unsupported even
/// with a zero residue tolerance, which is invalid on the plane. Both are
/// located at the chart origin at the operation's depth.
#[test]
fn rest_unsupported_chart_before_invalid_parameters() {
    let part = channel(0.3).unwrap();
    let bvh = Bvh::new(&part);
    let plane = support::chart();
    let cylinder = CylinderChart::new(Point3::ZERO, Unit3::X, 2.0, 0.0).unwrap();
    let cutter = Cutter::new(CutterShape::Ball { diameter: 1.0 }, 4.0).unwrap();
    let notes = Mutex::new(Vec::new());
    let settings = |tolerance_mm| RestSettings {
        tolerance_mm,
        ..support::reference()
    };
    let finish = |tolerance_mm| RestFinish {
        part: &bvh,
        settings: settings(tolerance_mm),
        pattern: FinishPattern::Parallel,
        stepdown_mm: 0.4,
        stepover_mm: 0.2,
        angle: 0.0,
        cut_feed: 100.0,
        notes: &notes,
    };
    let rough = |tolerance_mm| RestRough {
        part: &bvh,
        settings: settings(tolerance_mm),
        stepdown_mm: 0.4,
        stepover_mm: 0.2,
        cut_feed: 100.0,
        notes: &notes,
    };
    let refusal = |chart: &dyn Chart, pattern: &dyn Pattern| {
        let error = pattern
            .generate(&PatternCtx {
                chart,
                ..support::context(&plane, &cutter)
            })
            .unwrap_err();
        (error.stage, error.kind, error.location)
    };
    let at = |chart: &dyn Chart| Some(chart.lift(Point2::ZERO, 0.0).unwrap().point);
    for pattern in [&finish(0.0) as &dyn Pattern, &rough(0.0)] {
        assert_eq!(
            refusal(&plane, pattern),
            (Stage::Pattern, PlanErrorKind::InvalidInput, at(&plane))
        );
        assert_eq!(
            refusal(&cylinder, pattern),
            (
                Stage::Pattern,
                PlanErrorKind::UnsupportedChart,
                at(&cylinder)
            )
        );
    }
    for pattern in [&finish(0.04) as &dyn Pattern, &rough(0.04)] {
        assert_eq!(
            refusal(&cylinder, pattern),
            (
                Stage::Pattern,
                PlanErrorKind::UnsupportedChart,
                at(&cylinder)
            )
        );
    }
}
