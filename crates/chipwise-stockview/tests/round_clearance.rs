//! Compare contact certificates with the distance between two parallel cylinders.
mod support;

use chipwise_contact::{ContactBackend, LinearMove, ToolPose, clearance_batch};
use chipwise_geom::{Unit3, Vec3};
use chipwise_stockview::{AnalyticStock, StockBlank, StockView, SweptSource, swept_stock_status};
use std::f64::consts::TAU;
use support::{axis, flat, p};

#[test]
fn round_material_stays_enclosed_after_cutting_in_any_frame() {
    use chipwise_stockview::DexelStock;
    use support::{commit, lines, path, settings, table};

    // Exercise both an indexed approach to a distant feature and a blank
    // whose end caps and curved side all run obliquely through the grid.
    for (center, bar, pitch) in [
        (Vec3::ZERO, Unit3::X, 0.125),
        (p(-7.25, 1.5, 12.), axis(p(-2., 1., 3.)), 0.31),
    ] {
        let (u, v) = bar.any_orthonormal_pair();
        let blank = StockBlank::Cylinder {
            start: center - bar.get() * 7.,
            end: center + bar.get() * 7.,
            radius: 5.,
        };
        let stock = DexelStock::new(blank, settings(pitch)).unwrap();
        let near = center - bar.get() * 4.;
        let bore = path(
            "bore",
            "mill",
            vec![lines(u, &[near + u.get() * 6., near + u.get() * 2.])],
        );
        let cut = commit(&stock, &bore, &table(&[("mill", flat(1., 6.))]));
        let envelope = cut.enclosing_blank().expect("round seed survives a cut");
        assert_eq!(stock.enclosing_blank(), Some(envelope));
        let mesh = chipwise_stockview::StockModel::mesh(&cut).unwrap().unwrap();
        let StockBlank::Cylinder { start, end, radius } = envelope else {
            panic!("missing cylindrical enclosure");
        };
        for &vertex in mesh.vertices() {
            let along = (vertex - start).dot(bar.get());
            let radial = (vertex - start).cross(bar.get()).length();
            assert!(
                along >= -1e-10 && along <= start.distance(end) + 1e-10,
                "{along}"
            );
            assert!(radial <= radius + 1e-10, "{radial} > {radius}");
        }
        let mut extends_past_seed = false;
        for i in 0..24 {
            let (s, c) = (TAU * (i as f64 + 0.25) / 24.).sin_cos();
            let radial = axis(u.get() * c + v.get() * s);
            let far = center + bar.get() * 4. + radial.get() * 5.75;
            // The tip has a 0.4 mm clearance even allowing for ray width.
            assert!(envelope.support_from(far, radial) < -0.4);
            for direction in [radial, bar, -bar, axis(radial.get() + bar.get() * s)] {
                // The independent oracle scans all remaining ray intervals,
                // including each cell's transverse extent.
                let [_, upper] = cut.material_extent(direction).unwrap().unwrap();
                assert!(upper <= envelope.support_from(Vec3::ZERO, direction) + 1e-10);
                extends_past_seed |= upper > blank.support_from(Vec3::ZERO, direction) + 1e-4;
            }
        }
        assert!(
            extends_past_seed,
            "the nominal cylinder alone would be unsafe"
        );
    }
}

#[test]
fn round_stock_clearance_covers_the_whole_circumference_and_sweep() {
    for (center, normal, radius, tolerance) in [
        (Vec3::ZERO, Unit3::Z, 10.0, 0.05),
        (p(-9.0, 3.0, 1.25), axis(p(-2.0, 3.0, 4.0)), 4.5, 0.012),
    ] {
        let (u, v) = normal.any_orthonormal_pair();
        let stock = AnalyticStock::new(
            StockBlank::Cylinder {
                start: center - normal.get() * 2.0,
                end: center + normal.get() * 2.0,
                radius,
            },
            tolerance,
        )
        .unwrap();
        let cutter = 1.0;
        let tool = flat(cutter, 4.0);
        for backend in [ContactBackend::Scalar, ContactBackend::Simd] {
            let scenes = stock.clearance_scenes(backend).unwrap();
            for gap in [-0.01, 0.08] {
                let offset = radius + cutter + gap;
                let poses: Vec<_> = (0..128)
                    .map(|i| {
                        let (sin, cos) = (TAU * f64::from(i) / 128.0).sin_cos();
                        ToolPose {
                            tip: center + (u.get() * cos + v.get() * sin) * offset,
                            axis: normal,
                        }
                    })
                    .collect();
                let reports = clearance_batch(&scenes.solid, &tool, &poses, 0.0001);
                assert_eq!(reports.len(), poses.len());
                for (i, report) in reports.into_iter().enumerate() {
                    let report = report.unwrap();
                    assert_eq!(report.ok, gap > 0.0, "{backend:?} pose {i} gap {gap}");
                    assert!(
                        report.lower_bound <= gap + 1e-9,
                        "{backend:?} pose {i} lower bound {} exceeds gap {gap}",
                        report.lower_bound
                    );
                }
                // A tangent line at each midpoint. Even the interfering moves
                // start and finish clear, so endpoint tests alone cannot pass.
                for &pose in poses.iter().take(16) {
                    let step = (pose.tip - center).normalize().cross(normal.get()) * 0.75;
                    assert!(offset.hypot(step.length()) > radius + cutter);
                    let path = LinearMove::new(
                        ToolPose {
                            tip: pose.tip - step,
                            ..pose
                        },
                        ToolPose {
                            tip: pose.tip + step,
                            ..pose
                        },
                        &tool,
                    )
                    .unwrap();
                    let result = swept_stock_status(
                        SweptSource::Scenes(&scenes),
                        &path,
                        &tool,
                        false,
                        Default::default(),
                    )
                    .unwrap();
                    assert_eq!(
                        result.clear,
                        gap > 0.0,
                        "{backend:?} sweep {pose:?} gap {gap}"
                    );
                }
            }
        }
    }
}

/// At a large offset a tessellation that ignores vertex rounding would
/// consume more than the requested tolerance. Fail closed at that scale.
#[test]
fn clearance_refuses_a_mesh_when_rounding_exhausts_the_budget() {
    use chipwise_contact::DistanceSource;
    let center = p(1.0e9, 0.0, 0.0);
    let stock = AnalyticStock::new(
        StockBlank::Cylinder {
            start: center - Vec3::Z,
            end: center + Vec3::Z,
            radius: 1.0,
        },
        1.0e-6,
    )
    .unwrap();
    let source = stock.distance_source().unwrap();
    let at = center + Vec3::X * 1.1;
    assert!(source.contains(center));
    assert!(!source.contains(at));
    assert_eq!(source.nearest_boundary(at).unwrap().point, at);
    assert!(
        source
            .boundary_candidates(&source.bounds().unwrap(), &mut |_| {})
            .is_err()
    );
}
