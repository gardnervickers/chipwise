//! Compare contact certificates with the distance between two parallel cylinders.
mod support;

use chipwise_contact::{ContactBackend, LinearMove, ToolPose, clearance_batch};
use chipwise_geom::{Unit3, Vec3};
use chipwise_stockview::{AnalyticStock, StockBlank, StockView, SweptSource, swept_stock_status};
use std::f64::consts::TAU;
use support::{axis, flat, p};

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
