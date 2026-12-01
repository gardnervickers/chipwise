mod support;

use std::sync::Mutex;

use chipwise_camcheck::coupon::rest::channel;
use chipwise_camcore::pattern::{Pass, Pattern, PatternCtx};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::Bvh;
use chipwise_ops_surface::rest::{FinishPattern, RestFinish, RestSettings, RestSource};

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
