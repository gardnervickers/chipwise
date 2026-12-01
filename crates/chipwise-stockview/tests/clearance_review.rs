mod support;

use chipwise_contact::{
    ClearanceScene, DistanceSource, LinearMove, ObstacleKind, ToolPose, clearance_batch,
};
use chipwise_geom::{Point3, Unit3};
use chipwise_stockview::{
    AnalyticStock, DexelStock, LocalClearanceStats, LocalStockClearance, StockBlank, StockView,
    swept_stock_clear,
};
use std::f64::consts::TAU;
use support::*;

struct Draw(u64);

#[test]
fn tilted_cylinder_entry_height_uses_the_shape_and_native_grid_allowance() {
    let axis = Unit3::new(p(1.0, -2.0, 3.0)).unwrap();
    let end = axis.get() * 0.5;
    let blank = StockBlank::Cylinder {
        start: -axis.get(),
        end,
        radius: 5.0,
    };
    let original = AnalyticStock::new(blank, 0.05).unwrap();
    let mesh_free = original.entry_support_height(axis).unwrap();
    assert!((mesh_free - 0.5).abs() <= 1e-12);
    let stock = DexelStock::new(blank, settings(0.08)).unwrap();
    let sampled = stock.entry_support_height(axis).unwrap();
    let pitch = stock.spacing().into_iter().fold(0.0, f64::max);
    assert!((sampled - mesh_free - pitch / 2.0_f64.sqrt()).abs() <= 1e-12);
}

impl Draw {
    fn between(&mut self, low: f64, high: f64) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        low + (high - low) * (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn direction(&mut self) -> Point3 {
        let z = self.between(-1.0, 1.0);
        let r = (1.0 - z * z).sqrt();
        let (sin, cos) = self.between(0.0, TAU).sin_cos();
        p(r * cos, r * sin, z)
    }

    fn point(&mut self, a: Point3, b: Point3) -> Point3 {
        p(
            self.between(a.x, b.x),
            self.between(a.y, b.y),
            self.between(a.z, b.z),
        )
    }
}

#[test]
fn local_sweeps_use_the_committed_opening_and_distinguish_tool_roles() {
    let stock = prism(0.1);
    let tool = flat(0.4, 0.5);
    let pose = |tip, axis| ToolPose { tip, axis };
    let clear = |from, to, axis, cutting, margin| {
        let motion = LinearMove::new(pose(from, axis), pose(to, axis), &tool).unwrap();
        swept_stock_clear(&stock, &motion, &tool, cutting, margin)
    };
    assert!(clear(
        p(4.0, 5.0, 5.0),
        p(10.0, 8.0, 5.0),
        Unit3::Z,
        false,
        0.1
    ));
    assert!(!clear(
        p(2.0, 5.0, 5.0),
        p(2.0, 8.0, 5.0),
        Unit3::Z,
        false,
        0.0
    ));
    assert!(!clear(
        p(4.0, 5.0, 3.8),
        p(10.0, 8.0, 3.8),
        Unit3::Z,
        false,
        0.0
    ));
    assert!(clear(
        p(4.0, 5.0, 3.8),
        p(10.0, 8.0, 3.8),
        Unit3::Z,
        true,
        0.0
    ));
    let (normal, _) = tilted();
    assert!(clear(
        p(5.0, 5.0, 5.0),
        p(8.0, 6.0, 5.0),
        normal,
        false,
        0.1
    ));
}

#[test]
fn local_clearance_reuses_exact_boxes_only_for_its_snapshot_and_scope() {
    let blank = bounds(Point3::ZERO, p(12.0, 12.0, 8.0));
    let stock = DexelStock::new(StockBlank::Box(blank), settings(0.1)).unwrap();
    let scope = bounds(p(3.0, 4.0, 3.0), p(9.0, 6.0, 8.0));
    let in_scope = bounds(p(4.0, 4.8, 5.0), p(8.0, 5.2, 6.0));
    let outside = bounds(p(4.0, 7.0, 5.0), p(8.0, 8.0, 6.0));
    let cleared = LocalStockClearance::new(&stock, scope).unwrap();
    assert_eq!(cleared.bounds(), blank);
    for _ in 0..3 {
        assert!(!cleared.excludes_box(in_scope));
        assert!(!cleared.excludes_box(outside));
    }
    assert_eq!(
        cleared.stats(),
        LocalClearanceStats {
            cache_hits: 2,
            cache_misses: 1,
            outside_scope: 3,
        }
    );

    let tools = table(&[("flat", flat(1.0, 4.0))]);
    let cut = path(
        "slot",
        "flat",
        vec![lines(Unit3::Z, &[p(3.0, 5.0, 4.0), p(9.0, 5.0, 4.0)])],
    );
    let successor = commit(&stock, &cut, &tools);
    let local = LocalStockClearance::new(&successor, scope).unwrap();
    assert_eq!(local.stats(), LocalClearanceStats::default());
    assert!(!cleared.point_is_air(in_scope.center()));
    assert!(local.point_is_air(in_scope.center()));
    assert!(!local.point_is_air(outside.center()));
    assert!(local.excludes_box(in_scope));
    assert!(!local.excludes_box(outside));
    assert!(!cleared.excludes_box(in_scope));

    let tool = flat(0.4, 0.5);
    for (y, expected) in [(5.0, true), (7.5, false)] {
        let pose = |x| ToolPose {
            tip: p(x, y, 5.0),
            axis: Unit3::Z,
        };
        let motion = LinearMove::new(pose(4.0), pose(8.0), &tool).unwrap();
        assert_eq!(local.swept_clear(&motion, &tool, false, 0.1), expected);
        assert_eq!(
            local.swept_clear(&motion, &tool, false, 0.1),
            swept_stock_clear(&successor, &motion, &tool, false, 0.1)
        );
    }
}

#[test]
fn proximity_and_outside_radius_follow_native_sign_changes() {
    for h in [0.2, 0.1] {
        let stock = prism(h);
        let source = stock.distance_source().unwrap();
        let occupied = |point| stock.occupied(point).unwrap().inside;
        let mut draw = Draw(0x7d88_d8a6_7351_94f1);
        // Voxel-centre contour error is compared against native sign, so
        // only the mesh lattice diagonal belongs in this error budget.
        let mesh_bound = 3.0_f64.sqrt() * h + 5e-6;
        let mut certificates = 0;
        let mut inside_count = 0;
        for _ in 0..12_000 {
            let point = draw.point(p(-1.0, -1.0, -1.0), p(27.0, 17.0, 9.0));
            let inside = occupied(point);
            assert_eq!(source.contains(point), inside);
            inside_count += usize::from(inside);
            let boundary = source.nearest_boundary(point).unwrap().point;
            let distance = point.distance(boundary);
            let inner = (distance - mesh_bound).max(0.0);
            for _ in 0..12 {
                let candidate = point + draw.direction() * draw.between(0.0, inner);
                assert_eq!(
                    occupied(candidate),
                    inside,
                    "stock changes sign in the inner ball at h={h}: point {point:?}, tip {candidate:?}, distance {distance}"
                );
            }

            // Look for an opposite native sign in the outer ball near
            // the boundary witness. Also sample independent local headings
            // to cover edges where the point-to-witness direction is tangent.
            let samples = [0.125, 0.25, 0.5, 0.75, 0.999];
            let toward = (boundary - point).normalize_or_zero();
            let change = occupied(boundary) != inside
                || samples.into_iter().any(|fraction| {
                    occupied(boundary + toward * (fraction * mesh_bound)) != inside
                })
                || (0..48).any(|_| {
                    occupied(boundary + draw.direction() * (0.999 * mesh_bound)) != inside
                });
            assert!(
                change,
                "no native sign change near {boundary:?} at h={h} from {point:?}"
            );

            if !inside {
                let limit = [distance, 0.5, 3.0][certificates % 3];
                let exterior = source.outside_radius(point, limit);
                assert!((0.0..=limit).contains(&exterior));
                if exterior > 0.0 {
                    certificates += 1;
                    for _ in 0..12 {
                        let candidate =
                            point + draw.direction() * draw.between(0.0, 0.999 * exterior);
                        assert!(!occupied(candidate), "invalid exterior sphere at {point:?}");
                    }
                }
            }
        }
        assert!(inside_count > 3_000 && certificates > 2_000);
    }
}

#[test]
fn tilted_shank_clearance_matches_dense_native_occupancy() {
    const RADIUS: f64 = 0.4;
    const FROM: f64 = 0.5;
    const TO: f64 = 2.5;
    const Z_STEPS: u32 = 24;
    const R_STEPS: u32 = 4;
    const ANGLES: u32 = 32;
    const QUERY_TOL: f64 = 0.02;

    for h in [0.2, 0.1] {
        let stock = prism(h);
        let mut scene = ClearanceScene::new();
        scene
            .add_source(
                "coupon",
                ObstacleKind::Stock,
                stock.distance_source().unwrap(),
                0.0,
                0.0,
            )
            .unwrap();
        let tool = flat(RADIUS, FROM);
        let mut draw = Draw(0xc3a5_c85c_97cb_3127);
        let poses: Vec<_> = (0..400)
            .map(|i| {
                let (lo, hi) = match i % 4 {
                    0 => (p(-1.0, -1.0, -1.0), p(27.0, 17.0, 9.0)),
                    1 => (p(2.0, 2.0, 1.5), p(12.0, 12.0, 8.3)),
                    2 => (p(13.0, 2.5, 3.5), p(24.0, 7.5, 8.3)),
                    _ => (p(15.0, 9.0, 2.5), p(25.0, 15.0, 8.3)),
                };
                ToolPose {
                    tip: draw.point(lo, hi),
                    axis: axis(p(draw.between(-0.5, 0.5), draw.between(-0.5, 0.5), 1.0)),
                }
            })
            .collect();
        let mut occupied_poses = 0;
        let mut clear_poses = 0;
        for (&pose, report) in poses
            .iter()
            .zip(clearance_batch(&scene, &tool, &poses, QUERY_TOL))
        {
            let report = report.unwrap();
            let (u, v) = pose.axis.any_orthonormal_pair();
            let hits = (0..=Z_STEPS).any(|iz| {
                let z = FROM + (TO - FROM) * f64::from(iz) / f64::from(Z_STEPS);
                (0..=R_STEPS).any(|ir| {
                    let r = RADIUS * f64::from(ir) / f64::from(R_STEPS);
                    (0..ANGLES).any(|i| {
                        let (sin, cos) = (TAU * f64::from(i) / f64::from(ANGLES)).sin_cos();
                        let point =
                            pose.tip + pose.axis.get() * z + r * (u.get() * cos + v.get() * sin);
                        stock.occupied(point).unwrap().inside
                    })
                })
            });
            if hits {
                occupied_poses += 1;
                assert!(!report.ok, "false clear at h={h} for {pose:?}: {report:?}");
            } else {
                clear_poses += 1;
                let cover = ((TO - FROM) / (2.0 * f64::from(Z_STEPS))).hypot(
                    RADIUS / (2.0 * f64::from(R_STEPS)) + RADIUS * TAU / (2.0 * f64::from(ANGLES)),
                );
                let bound = 3.0_f64.sqrt() * h + cover + QUERY_TOL;
                assert!(
                    report.min_margin >= -bound,
                    "false block beyond {bound} at h={h} for {pose:?}: {report:?}"
                );
            }
        }
        assert!(occupied_poses > 100 && clear_poses > 100);
    }
}
