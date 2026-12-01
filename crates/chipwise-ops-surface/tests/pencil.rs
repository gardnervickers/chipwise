mod support;

use std::sync::Mutex;

use chipwise_camcheck::coupon::rest::channel;
use chipwise_camcore::pattern::{Pass, Pattern, PatternCtx};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{Bvh, Point3};
use chipwise_ops_surface::pencil::Pencil;

#[test]
fn pencil_traces_the_sharp_and_small_fillet_bisectors() {
    let stock = support::prior_ball();
    let chart = support::chart();
    let cutter = Cutter::new(CutterShape::Ball { diameter: 1.4 }, 3.0).unwrap();
    let ctx = PatternCtx {
        stock: Some(&stock),
        ..support::context(&chart, &cutter)
    };
    for fillet in [0.0, 0.3, 2.97] {
        let part = channel(fillet).unwrap();
        let bvh = Bvh::new(&part);
        let notes = Mutex::new(Vec::new());
        let pattern = Pencil {
            part: &bvh,
            settings: support::reference(),
            offset_passes: 0,
            stepover_mm: 0.2,
            cut_feed: 100.0,
            notes: &notes,
        };
        let passes = pattern.generate(&ctx).unwrap();
        let tips: Vec<Point3> = passes
            .into_iter()
            .filter_map(|pass| match pass {
                Pass::Poses { samples, .. } => Some(samples.into_iter().map(|sample| sample.tip)),
                _ => None,
            })
            .flatten()
            .filter(|tip| tip.x.abs() < 3.0)
            .collect();
        if fillet > 1.0 {
            assert!(tips.is_empty(), "{tips:?}");
        } else {
            assert!(tips.len() >= 25, "{fillet}: {tips:?} {notes:?}");
            assert!(
                tips.iter()
                    .all(|tip| (tip.y.abs() - 2.3).abs() < 0.015 && tip.z.abs() < 0.015)
            );
        }
    }
}
