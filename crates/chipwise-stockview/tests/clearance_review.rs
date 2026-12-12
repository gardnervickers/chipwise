mod support;

use chipwise_contact::{
    ClearanceScene, ContactBackend, DistanceSource, LinearMove, ObstacleKind, PoseCurve, ToolPose,
    clearance_batch,
};
use chipwise_cutter::CutterShape;
use chipwise_geom::{Aabb3, Curve3, Point3, Unit3, Vec3, glam::DQuat};
use chipwise_stockview::{
    AnalyticStock, DexelStock, LocalClearanceStats, LocalStockClearance, Region, StockAbove,
    StockBlank, StockView, swept_stock_above, swept_stock_clear,
};
use chipwise_toolpath::{CycleKind, Feed, HoleCycle, HoleTarget, Span};
use std::{f64::consts::TAU, sync::Arc};
use support::*;

struct Draw(u64);

struct AboveArc(Curve3);

#[test]
fn clearance_scenes_are_shared_until_stock_changes() {
    let blank = DexelStock::new(
        StockBlank::Box(bounds(Point3::ZERO, p(8.0, 8.0, 4.0))),
        settings(0.25),
    )
    .unwrap();
    let view = blank.fresh_query_view();
    let original = view.clearance_scenes(ContactBackend::Simd).unwrap();
    let another = blank.with_clearance_cache_from(&view).unwrap();
    assert!(Arc::ptr_eq(
        &original,
        &another.clearance_scenes(ContactBackend::Simd).unwrap(),
    ));
    let scalar = another.clearance_scenes(ContactBackend::Scalar).unwrap();
    assert_eq!(scalar.solid.backend(), ContactBackend::Scalar);

    let tools = table(&[("flat", flat(1.0, 3.0))]);
    let cut = path(
        "slot",
        "flat",
        vec![lines(Unit3::Z, &[p(2.0, 4.0, 2.0), p(6.0, 4.0, 2.0)])],
    );
    let changed = commit(&blank, &cut, &tools);
    assert!(changed.with_clearance_cache_from(&view).is_none());
    let changed = changed.clearance_scenes(ContactBackend::Simd).unwrap();
    let point = p(4.0, 4.0, 3.0);
    assert!(original.source.contains(point));
    assert!(!changed.source.contains(point));
}

/// A segment's span in a blank is the closed stretch of it inside, the same
/// read from either end and in any frame. A tangent segment meets the blank
/// at a point, and a grown blank holds everything within its growth.
#[test]
fn blank_segment_span_is_closed_and_turns_with_the_blank() {
    let (start, end, radius) = (p(1.0, -2.0, 0.5), p(3.0, 1.0, 4.0), 1.3);
    let length = (end - start).length();
    let axis = (end - start).normalize();
    let across = axis.any_orthonormal_vector();
    let third = axis.cross(across);
    let middle = start.midpoint(end);
    let close = |a: f64, b: f64| (a - b).abs() <= 1e-12 * (1.0 + length);
    for rotation in [
        DQuat::IDENTITY,
        DQuat::from_axis_angle(Vec3::new(1.0, -2.0, 3.0).normalize(), 1.1),
    ] {
        let blank = StockBlank::Cylinder {
            start: rotation * start,
            end: rotation * end,
            radius,
        };
        let span = |from: Point3, to: Point3| blank.segment_span(rotation * from, rotation * to);
        // Along the axis from a millimetre before one cap to two past the other.
        let (from, to) = (start - axis, end + axis * 2.0);
        let [a, b] = span(from, to).unwrap();
        assert!(close(a, 1.0) && close(b, 1.0 + length), "{a} {b}");
        let [c, d] = span(to, from).unwrap();
        assert!(close(c, 2.0) && close(d, 2.0 + length), "{c} {d}");
        // Grazing the side at its middle, and a nanometre clear of it.
        // Exact tangency is decided by rounding; callers pad for it.
        let rim = middle + across * radius;
        let graze = rim - across * 1e-12;
        let [a, b] = span(graze - third * 2.0, graze + third * 2.0).unwrap();
        assert!(
            (a - 2.0).abs() <= 1e-5 && (b - 2.0).abs() <= 1e-5,
            "{a} {b}"
        );
        let clear = rim + across * 1e-9;
        assert!(span(clear - third * 2.0, clear + third * 2.0).is_none());
        // Across the end cap just inside it, and a nanometre beyond it.
        let cap = end - axis * 1e-12;
        let [a, b] = span(cap - across * 2.0, cap + across * 2.0).unwrap();
        assert!(
            (a - (2.0 - radius)).abs() <= 1e-9 && (b - (2.0 + radius)).abs() <= 1e-9,
            "{a} {b}"
        );
        let beyond = end + axis * 1e-9;
        assert!(span(beyond - across * 2.0, beyond + across * 2.0).is_none());
        // Ending short of the blank, and a point segment inside it.
        assert!(span(rim + across * 2.0, rim + across * 1e-9).is_none());
        assert_eq!(span(middle, middle), Some([0.0, 0.0]));
        // Grown by 0.25 mm, it holds the points that far beyond its side,
        // its caps and its rim, and not the points just past them.
        let grown = blank.expanded(0.25);
        let rim_out = (across + axis).normalize() * 0.25;
        for outside in [
            rim + across * 0.25,
            end + axis * 0.25,
            start - axis * 0.25,
            end + across * radius + rim_out,
        ] {
            let point = rotation * outside;
            assert!(grown.segment_span(point, point).is_some(), "{outside}");
            assert!(blank.segment_span(point, point).is_none(), "{outside}");
        }
        let past = rotation * (rim + across * 0.2501);
        assert!(grown.segment_span(past, past).is_none());
    }
    // A box blank spans the same way, closed at its faces.
    let block = StockBlank::Box(Aabb3 {
        min: p(0.0, 0.0, 0.0),
        max: p(1.0, 2.0, 3.0),
    });
    assert_eq!(
        block.segment_span(p(-1.0, 1.0, 3.0), p(2.0, 1.0, 3.0)),
        Some([1.0, 2.0])
    );
    assert!(
        block
            .segment_span(p(-1.0, 1.0, 3.0 + 1e-9), p(2.0, 1.0, 3.0 + 1e-9))
            .is_none()
    );
    assert!(
        block
            .expanded(0.5)
            .segment_span(p(1.5, 2.5, 3.5), p(1.5, 2.5, 3.5))
            .is_some()
    );
}

/// An exact blank's extent is its own support: attained on the blank and
/// turning with it. Its boundary mesh, here an octagon, is inscribed and
/// phased from the part axes, so it falls short by up to 0.1 mm.
#[test]
fn analytic_extent_is_the_blank_support_in_any_frame() {
    let (start, end, radius) = (p(1.0, -2.0, 0.5), p(3.0, 1.0, 4.0), 1.3);
    let axis = (end - start).normalize();
    let across = axis.any_orthonormal_vector();
    let rotation = DQuat::from_axis_angle(Vec3::new(1.0, -2.0, 3.0).normalize(), 1.1);
    let cylinder = |rotation: DQuat| {
        AnalyticStock::new(
            StockBlank::Cylinder {
                start: rotation * start,
                end: rotation * end,
                radius,
            },
            0.2,
        )
        .unwrap()
    };
    let (upright, turned) = (cylinder(DQuat::IDENTITY), cylinder(rotation));
    let oblique = Vec3::new(-0.3, 0.8, 0.52).normalize();
    for direction in [axis, -axis, across, -across, Vec3::Z, oblique, -oblique] {
        let extent = upright
            .material_extent(Unit3::new(direction).unwrap())
            .unwrap()
            .unwrap();
        let radial = direction - axis * direction.dot(axis);
        let [near, far] = if direction.dot(end) >= direction.dot(start) {
            [start, end]
        } else {
            [end, start]
        };
        let expected = [
            direction.dot(near) - radius * radial.length(),
            direction.dot(far) + radius * radial.length(),
        ];
        // The farthest material: the far cap's rim on the radial through
        // the direction, a nanometre inside.
        let rim =
            far + radial.normalize_or_zero() * (radius - 1e-9) + (near - far).normalize() * 1e-9;
        assert!(upright.occupied(rim).unwrap().inside);
        assert!(extent[1] >= direction.dot(rim), "{direction} {extent:?}");
        let along_turned = turned
            .material_extent(Unit3::new(rotation * direction).unwrap())
            .unwrap()
            .unwrap();
        for i in 0..2 {
            assert!(
                (extent[i] - expected[i]).abs() <= 1e-12
                    && (along_turned[i] - extent[i]).abs() <= 1e-12,
                "{direction}: {extent:?}, turned {along_turned:?}, closed form {expected:?}"
            );
        }
    }

    let block = bounds(p(-1.0, 2.0, 0.5), p(2.5, 3.0, 4.0));
    let stock = AnalyticStock::new(StockBlank::Box(block), 0.2).unwrap();
    for direction in [Vec3::X, Vec3::NEG_Z, Vec3::new(0.6, -0.48, 0.64)] {
        let corners = (0..8).map(|i| {
            direction.dot(p(
                if i & 1 == 0 { block.min.x } else { block.max.x },
                if i & 2 == 0 { block.min.y } else { block.max.y },
                if i & 4 == 0 { block.min.z } else { block.max.z },
            ))
        });
        let expected = [
            corners.clone().fold(f64::INFINITY, f64::min),
            corners.fold(f64::NEG_INFINITY, f64::max),
        ];
        let extent = stock
            .material_extent(Unit3::new(direction).unwrap())
            .unwrap()
            .unwrap();
        assert!(
            (0..2).all(|i| (extent[i] - expected[i]).abs() <= 1e-12),
            "{direction}: {extent:?} != {expected:?}"
        );
    }
}

impl PoseCurve for AboveArc {
    fn pose(&self, fraction: f64) -> ToolPose {
        ToolPose {
            tip: self.0.point_at(fraction * self.0.length()),
            axis: Unit3::Z,
        }
    }

    fn displacement_bound(&self, a: f64, b: f64) -> f64 {
        // The tested arc's endpoint correction is under one millimeter.
        (b - a).abs() * (self.0.length() + 1.0) + 1e-9
    }

    fn fixed_curve(&self) -> Option<(Curve3, Unit3)> {
        Some((self.0, Unit3::Z))
    }

    fn fixed_axis_bounds(&self) -> Option<(Aabb3, Unit3)> {
        Some((self.0.bounds().expanded(1e-9), Unit3::Z))
    }
}

#[test]
fn planar_arc_stock_certificate_covers_endpoint_correction() {
    let arc = Curve3::arc_from_center(
        p(20.0, 0.0, 0.0),
        p(0.0, 20.05, 0.0),
        Point3::ZERO,
        Unit3::Z,
        0.1,
    )
    .unwrap();
    let stock = |lo, hi| AnalyticStock::new(StockBlank::Box(bounds(lo, hi)), 0.005).unwrap();
    let inside_arc = stock(p(10.0, 10.0, -1.0), p(11.0, 11.0, 0.4));
    // This stock intersects the corrected endpoint sweep and lies outside
    // the nominal radius's sweep.
    let at_endpoint = stock(p(-0.01, 20.048, 0.3), p(0.01, 20.052, 0.4));
    for curve in [arc, arc.reversed()] {
        let path = AboveArc(curve);
        assert!(matches!(
            swept_stock_above(&inside_arc, &path, 0.2, 0.03),
            StockAbove::Clear { .. }
        ));
        let result = swept_stock_above(&at_endpoint, &path, 0.2, 0.03);
        let StockAbove::Occupied { tip, point } = result else {
            panic!("expected stock at the corrected endpoint, got {result:?}");
        };
        assert!(at_endpoint.occupied(point).unwrap().inside);
        assert!((point - tip.tip).truncate().length() <= 0.03);
    }
}

/// Stock above a tilted finishing row is reported past a stretch the sweep
/// cannot settle (#278), and stock the band only touches stays unresolved.
/// The band's lowest rim point at `HEIGHT` meets the top of an exact block
/// when the tip sits at `limit`; rows run above, at and down through it.
#[test]
fn stock_above_a_tilted_row_is_found_past_a_grazing_start() {
    const HEIGHT: f64 = 0.1;
    const RADIUS: f64 = 0.5;
    let stock = AnalyticStock::new(
        StockBlank::Box(bounds(p(-10.0, -10.0, -10.0), p(10.0, 10.0, 0.0))),
        0.005,
    )
    .unwrap();
    let tool = flat(RADIUS, 2.0);
    let (normal, _) = tilted();
    let axis = normal.get();
    let limit = RADIUS * (1.0 - axis.z * axis.z).sqrt() - HEIGHT * axis.z;
    let row = |from: f64, to: f64| {
        let pose = |x, z| ToolPose {
            tip: p(x, 0.0, z),
            axis: normal,
        };
        LinearMove::new(pose(0.0, from), pose(4.0, to), &tool).unwrap()
    };
    let above = |from, to| swept_stock_above(&stock, &row(from, to), HEIGHT, RADIUS);

    let below = above(limit + 0.01, limit + 0.01);
    assert!(!matches!(below, StockAbove::Occupied { .. }), "{below:?}");
    // Touching stock can be neither proved clear nor shown inside the band.
    assert_eq!(above(limit, limit), StockAbove::Unresolved);

    let result = above(limit, limit - 0.05);
    let StockAbove::Occupied { tip, point } = result else {
        panic!("expected stock below the descending row's rim, got {result:?}");
    };
    assert!(stock.occupied(point).unwrap().inside);
    assert!(tip.axis == normal && tip.tip.y.abs() <= 1e-12 && (0.0..=4.0).contains(&tip.tip.x));
    let local = point - tip.tip;
    let z = local.dot(axis);
    assert!(
        z >= HEIGHT && (local - axis * z).length() <= RADIUS,
        "witness {point:?} above {tip:?}"
    );
}

#[test]
fn finishing_sweep_certifies_a_cut_above_the_native_cell_center() {
    let blank = DexelStock::new(
        StockBlank::Box(bounds(Point3::ZERO, p(8.0, 8.0, 4.0))),
        settings(0.25),
    )
    .unwrap();
    let tool = flat(2.0, 3.0);
    let tools = table(&[("flat", tool.clone())]);
    let cut = path(
        "rough skin",
        "flat",
        vec![lines(Unit3::Z, &[p(2.0, 4.0, 2.19), p(6.0, 4.0, 2.19)])],
    );
    let stock = commit(&blank, &cut, &tools);
    let point = p(4.0, 4.0, 2.215);
    assert!(stock.occupied(point).unwrap().inside);
    let probe = |y| {
        let pose = |x| ToolPose {
            tip: p(x, y, 2.11),
            axis: Unit3::Z,
        };
        LinearMove::new(pose(3.0), pose(5.0), &tool).unwrap()
    };
    assert!(matches!(
        swept_stock_above(&stock, &probe(4.0), 0.10, 0.25),
        StockAbove::Clear { .. }
    ));
    assert!(matches!(
        swept_stock_above(&stock, &probe(7.0), 0.10, 0.25),
        StockAbove::Occupied { .. }
    ));
}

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

#[test]
fn local_stock_clearance_remains_available_above_the_boundary_budget() {
    let stock = DexelStock::new(
        StockBlank::Cylinder {
            start: Point3::ZERO,
            end: p(401.0, 0.0, 0.0),
            radius: 200.5,
        },
        settings(1.0),
    )
    .unwrap();
    let enclosure = bounds(p(0.0, -200.5, -200.5), p(401.0, 200.5, 200.5));
    let empty_corner = bounds(p(10.0, 180.0, 180.0), p(11.0, 181.0, 181.0));
    assert!(enclosure.contains_point(empty_corner.center()));
    assert_eq!(stock.material_bounds(), Some(enclosure));
    let clear = |bounds| stock.probe(&Region::Box(bounds), 0.0).is_clear();
    assert!(clear(empty_corner));
    assert!(!clear(bounds(p(10.0, 0.0, 0.0), p(11.0, 1.0, 1.0))));
    assert!(!clear(bounds(Point3::ZERO, Point3::ZERO)));
    let coarse = stock.distance_source().unwrap();
    assert!(coarse.contains(p(10.0, 0.0, 0.0)));
    assert!(!coarse.contains(empty_corner.center()));
}

#[test]
fn axial_cylinder_certificate_uses_the_round_shape_of_a_prior_cut() {
    let original = DexelStock::new(
        StockBlank::Box(bounds(Point3::ZERO, p(20.0, 20.0, 8.0))),
        settings(0.125),
    )
    .unwrap();
    let tools = table(&[("endmill", flat(3.0, 5.0))]);
    let bore = lines(Unit3::Z, &[p(10.0, 10.0, 8.5), p(10.0, 10.0, 4.0)]);
    let stock = commit(&original, &path("bore", "endmill", vec![bore]), &tools);
    let high = p(10.0, 10.0, 8.5);
    let low = p(10.0, 10.0, 4.25);
    let radius = 2.5;
    let clear = |stock: &DexelStock, start, end, radius| {
        let cylinder = Region::Cylinder { start, end, radius };
        stock.probe(&cylinder, 0.0).is_clear()
    };
    assert!(!clear(&original, high, low, radius));
    assert!(clear(&stock, high, low, radius));
    assert!(clear(&stock, low, high, radius));
    let around = Region::Box(bounds(p(7.5, 7.5, 4.25), p(12.5, 12.5, 8.5)));
    assert!(!stock.probe(&around, 0.0).is_clear());
    assert!(!clear(&stock, high, p(10.0, 10.0, 3.99), radius));
    assert!(!clear(&stock, high, low, 3.01));
    assert!(!clear(&stock, high, p(10.01, 10.0, 4.25), radius));
}

#[test]
fn axial_cycle_retraction_does_not_cut_again_on_a_tangent_ray() {
    let original = DexelStock::new(
        StockBlank::Box(bounds(p(-50.0, -35.0, 0.0), p(50.0, 35.0, 40.0))),
        settings(0.1 * 2.0_f64.sqrt()),
    )
    .unwrap();
    let tool = assembly(
        CutterShape::Drill {
            diameter: 5.0,
            point_angle: 118.0_f64.to_radians(),
        },
        32.0,
        2.5,
    );
    let tools = table(&[("drill", tool)]);
    let cycle = HoleCycle {
        kind: CycleKind::ChipBreak,
        feed: Feed::PerMinute(500.0),
        dwell_s: None,
        peck: Some(2.0),
        reentry: None,
        lift: Some(0.254),
        shift: None,
        shift_angle: None,
        pitch: None,
    };
    let replay = |r_plane| Span::Cycle {
        axis: Unit3::Z,
        cycle,
        holes: vec![HoleTarget {
            top: p(-10.0, 0.0, r_plane),
            depth: r_plane - 18.0,
            retract: 42.0 - r_plane,
        }],
    };
    let stock = commit(
        &original,
        &path("pilot", "drill", vec![replay(40.5)]),
        &tools,
    );
    let record = stock.last_commit().unwrap();
    assert!(record.collisions.is_empty(), "{:?}", record.collisions);
    assert_eq!(record.move_count, 3);
    check(record.time_s[1], 3.21, 1e-10);
    assert!(!stock.occupied(p(-10.0, 0.0, 20.0)).unwrap().inside);

    let unsafe_r_plane = commit(
        &original,
        &path("pilot", "drill", vec![replay(39.5)]),
        &tools,
    );
    assert!(
        unsafe_r_plane
            .last_commit()
            .unwrap()
            .collisions
            .iter()
            .any(|hit| hit.line == 1)
    );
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
fn a_stock_with_no_material_left_has_no_box_and_nothing_to_meet() {
    let blank = bounds(Point3::ZERO, p(2.0, 2.0, 2.0));
    let stock = DexelStock::new(StockBlank::Box(blank), settings(0.25)).unwrap();
    assert_eq!(stock.material_bounds(), Some(blank));
    let tools = table(&[("flat", flat(8.0, 4.0))]);
    let cut = path(
        "all of it",
        "flat",
        vec![lines(Unit3::Z, &[p(-6.0, 1.0, -0.5), p(8.0, 1.0, -0.5)])],
    );
    let gone = commit(&stock, &cut, &tools);
    assert_eq!(gone.material_bounds(), None);
    assert!(!gone.boundary_within_bounds());
    assert!(LocalStockClearance::new(&gone, blank).is_none());

    let tool = flat(0.4, 0.5);
    let pose = |x| ToolPose {
        tip: p(x, 1.0, 1.0),
        axis: Unit3::Z,
    };
    let motion = LinearMove::new(pose(0.5), pose(1.5), &tool).unwrap();
    assert!(swept_stock_clear(&gone, &motion, &tool, false, 0.1));
    // No enclosure is left to measure a top from.
    assert_eq!(
        swept_stock_above(&gone, &motion, 0.1, 0.4),
        StockAbove::Unresolved
    );
    // The blank it was cut from still answers for itself.
    assert!(!swept_stock_clear(&stock, &motion, &tool, false, 0.1));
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
        let above = local.swept_above(&motion, 0.1, 0.4);
        assert_eq!(above, swept_stock_above(&successor, &motion, 0.1, 0.4));
        if expected {
            assert_eq!(above, StockAbove::Clear { top_bound_mm: 3.0 });
        } else {
            let StockAbove::Occupied { tip, point } = above else {
                panic!("expected an occupied witness, saw {above:?}");
            };
            assert!(point.z - tip.tip.z >= 0.1);
            assert!(successor.occupied(point).unwrap().inside);
        }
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

#[test]
fn boxes_just_outside_a_curved_dexel_blank_are_excluded() {
    // Rays sample the bar only at cell centres. A small box just outside its
    // surface, between rays, is still outside the blank (#58).
    let radius = 12.0;
    let stock = DexelStock::new(
        StockBlank::Cylinder {
            start: Point3::ZERO,
            end: p(60.0, 0.0, 0.0),
            radius,
        },
        settings(0.25),
    )
    .unwrap();
    let outside = 0.05;
    let mut missed = 0;
    for step in 0..64 {
        let angle = TAU * f64::from(step) / 64.0;
        let (sin, cos) = angle.sin_cos();
        let at = p(30.0, cos * (radius + outside), sin * (radius + outside));
        let half = p(0.001, 0.001, 0.001);
        assert!(
            stock
                .probe(&Region::Box(bounds(at - half, at + half)), 0.0)
                .is_clear(),
            "box outside the bar at {at:?}"
        );
        let inside = p(30.0, cos * (radius - outside), sin * (radius - outside));
        if !stock
            .probe(&Region::Box(bounds(inside - half, inside + half)), 0.0)
            .is_clear()
        {
            missed += 1;
        }
    }
    // Uncut stock inside the blank is never excluded.
    assert_eq!(missed, 64);
}

/// A level row along a diagonal under a compound tilt is swept whole: a
/// speck of stock 5 µm outside the swept cylinder, halfway along, is proved
/// clear, and the same speck just inside it is found.
#[test]
fn diagonal_row_under_a_compound_tilt_is_swept_whole() {
    const HEIGHT: f64 = 0.1;
    const RADIUS: f64 = 0.5;
    const LENGTH: f64 = 4.0;
    const HALF: f64 = 0.0005;
    let normal = axis(p(1.0, -1.0, 2.0));
    let (a, d) = (normal.get(), p(1.0, 1.0, 0.0).normalize());
    // Unit normal to both the row and the tool axis; the row stays level.
    let w = a.cross(d);
    assert!(a.dot(d).abs() < 1e-15 && (w.length() - 1.0).abs() < 1e-12);
    let tool = flat(RADIUS, 2.0);
    let pose = |tip| ToolPose { tip, axis: normal };
    let from = p(1.0, 2.0, 3.0);
    let to = from + d * LENGTH;
    // The axis-aligned speck spans HALF * (|w.x| + |w.y| + |w.z|) across the
    // row and HALF * (|a.x| + |a.y| + |a.z|) along the axis.
    let across = HALF * w.abs().element_sum();
    let along = HALF * a.abs().element_sum();
    let at = 0.3;
    assert!(at - along > HEIGHT);
    for (lateral, clear) in [(RADIUS + 0.006, true), (RADIUS - 0.006, false)] {
        // Known distance from the row's axis line: wholly outside or wholly
        // inside the radius by more than 5 µm.
        let gap = if clear {
            lateral - across - RADIUS
        } else {
            RADIUS - lateral - across
        };
        assert!(gap > 0.005, "{gap}");
        let center = from + d * (0.5 * LENGTH) + a * at + w * lateral;
        let half = p(HALF, HALF, HALF);
        let stock =
            AnalyticStock::new(StockBlank::Box(bounds(center - half, center + half)), 0.005)
                .unwrap();
        for (start, end) in [(from, to), (to, from)] {
            let row = LinearMove::new(pose(start), pose(end), &tool).unwrap();
            let result = swept_stock_above(&stock, &row, HEIGHT, RADIUS);
            if clear {
                assert!(matches!(result, StockAbove::Clear { .. }), "{result:?}");
                continue;
            }
            let StockAbove::Occupied { tip, point } = result else {
                panic!("expected the speck inside the row's sweep, got {result:?}");
            };
            assert!(stock.occupied(point).unwrap().inside);
            let local = point - tip.tip;
            let z = local.dot(a);
            assert!(
                tip.axis == normal && z >= HEIGHT && (local - a * z).length() <= RADIUS,
                "witness {point:?} above {tip:?}"
            );
        }
    }
}
