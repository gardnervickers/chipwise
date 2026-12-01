mod support;

use std::sync::Mutex;

use chipwise_camcheck::coupon::rest::channel;
use chipwise_camcore::pattern::{Pass, Pattern, PatternCtx};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::Bvh;
use chipwise_ops_surface::{rest::RestSource, rest_rough::RestRough};

#[test]
fn roughing_levels_stop_at_the_allowance() {
    let part = channel(0.3).unwrap();
    let bvh = Bvh::new(&part);
    let stock = support::prior_ball();
    let chart = support::chart();
    let cutter = Cutter::new(CutterShape::Flat { diameter: 1.0 }, 4.0).unwrap();
    let ctx = PatternCtx {
        stock: Some(&stock),
        depth: 0.15,
        ..support::context(&chart, &cutter)
    };
    let notes = Mutex::new(Vec::new());
    let pattern = RestRough {
        part: &bvh,
        settings: chipwise_ops_surface::rest::RestSettings {
            source: RestSource::InProcess,
            allowance_mm: 0.15,
            ..support::reference()
        },
        stepdown_mm: 0.5,
        stepover_mm: 0.2,
        cut_feed: 100.0,
        notes: &notes,
    };
    let passes = pattern.generate(&ctx).unwrap();
    assert!(!passes.is_empty(), "{notes:?}");
    assert!(passes.iter().all(|pass| pass.info().depth >= 0.15));
    assert!(passes.iter().any(|pass| matches!(pass, Pass::Chart { .. })));
}
