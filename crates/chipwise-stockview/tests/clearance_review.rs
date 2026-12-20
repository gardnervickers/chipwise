mod support;

use chipwise_contact::{
    ClearanceScene, ContactBackend, DistanceSource, LinearMove, ObstacleKind, PoseCurve,
    SweepOptions, ToolPose, clearance_batch,
};
use chipwise_cutter::CutterShape;
use chipwise_geom::{Aabb3, Curve3, Point3, Unit3, Vec3, glam::DQuat};
use chipwise_stockview::{
    AnalyticStock, DexelStock, LocalClearanceStats, LocalStockClearance, Region, StockAbove,
    StockBlank, StockView, SweptSource, swept_stock_above, swept_stock_clear, swept_stock_status,
};
use chipwise_toolpath::{CycleKind, Feed, HoleCycle, HoleTarget, Span};
use std::{
    f64::consts::{PI, TAU},
    sync::Arc,
};
use support::*;

struct Draw(u64);

/// An arc swept on a fixed tool axis.
struct AboveArc(Curve3, Unit3);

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
/// turning with it. Its boundary mesh, here an octagon, circumscribes it
/// and is phased from the part axes, so it reaches up to 0.2 mm beyond.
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
            axis: self.1,
        }
    }

    fn displacement_bound(&self, a: f64, b: f64) -> f64 {
        // The tested arc's endpoint correction is under one millimeter.
        (b - a).abs() * (self.0.length() + 1.0) + 1e-9
    }

    fn fixed_curve(&self) -> Option<(Curve3, Unit3)> {
        Some((self.0, self.1))
    }

    fn fixed_axis_bounds(&self) -> Option<(Aabb3, Unit3)> {
        Some((self.0.bounds().expanded(1e-9), self.1))
    }
}

/// The tilts the inclined-arc tests turn through: 18° about X, as the slot
/// matrix probes, and a compound tilt.
fn inclinations() -> [Unit3; 2] {
    [
        Unit3::new(DQuat::from_rotation_x(18.0_f64.to_radians()) * Vec3::Z).unwrap(),
        axis(p(1.0, -1.0, 2.0)),
    ]
}

/// The plane across `axis`: `u`, and `v` a right-handed quarter turn on.
fn across(axis: Unit3) -> (Vec3, Vec3) {
    let u = axis.get().any_orthonormal_vector();
    (u, axis.get().cross(u))
}

/// A level arc of `rho` about `axis` through `center` from angle 0 to
/// `sweep` (from `u` toward `v`), with `normal` as its own turning axis.
fn level_arc(axis: Unit3, normal: Unit3, center: Point3, rho: f64, sweep: f64) -> Curve3 {
    let (u, v) = across(axis);
    let at = |angle: f64| center + (u * angle.cos() + v * angle.sin()) * rho;
    Curve3::arc_from_center(at(0.0), at(sweep), center, normal, 1e-9).unwrap()
}

const ARC_HEIGHT: f64 = 0.1;
const ARC_RADIUS: f64 = 0.5;
const SPECK: f64 = 0.0005;

/// Sweep `curve` both ways on `axis` past a speck of stock centred at
/// `speck`, and require it proved clear, or found with a witness inside the
/// band and the stock.
fn swept_past_speck(curve: Curve3, axis: Unit3, speck: Point3, clear: bool, case: &str) {
    let half = p(SPECK, SPECK, SPECK);
    let stock =
        AnalyticStock::new(StockBlank::Box(bounds(speck - half, speck + half)), 0.005).unwrap();
    let a = axis.get();
    for curve in [curve, curve.reversed()] {
        let result = swept_stock_above(&stock, &AboveArc(curve, axis), ARC_HEIGHT, ARC_RADIUS);
        if clear {
            assert!(
                matches!(result, StockAbove::Clear { .. }),
                "{case}: {result:?}"
            );
            continue;
        }
        let StockAbove::Occupied { tip, point } = result else {
            panic!("{case}: expected the speck inside the band, got {result:?}");
        };
        assert!(stock.occupied(point).unwrap().inside);
        let local = point - tip.tip;
        let z = local.dot(a);
        assert!(
            tip.axis == axis && z >= ARC_HEIGHT && (local - a * z).length() <= ARC_RADIUS,
            "{case}: witness {point:?} above {tip:?}"
        );
    }
}

/// A level arc on an inclined axis is swept whole (#495): a speck of stock
/// 6 µm outside the swept band, beside the arc on either side, below its
/// bottom, past either end or in the quarter it does not turn through, is
/// proved clear, and the same speck as far inside the band is found. It
/// holds near the origin and 10 m from it. Distances are closed form from
/// the arc's circle and ends; the speck reaches at most `SPECK·√3` across.
#[test]
fn level_arc_on_an_inclined_axis_is_swept_whole() {
    const RHO: f64 = 2.0;
    let (height, radius) = (ARC_HEIGHT, ARC_RADIUS);
    let gap = 0.006 + SPECK * 3.0_f64.sqrt();
    for normal in inclinations() {
        let a = normal.get();
        let (u, v) = across(normal);
        let radial = |angle: f64| u * angle.cos() + v * angle.sin();
        for center in [p(1.0, 2.0, 3.0), p(1.0e4, -7.0e3, 5.0e3)] {
            let arc = level_arc(normal, normal, center, RHO, 1.5 * PI);
            let on =
                |angle: f64, distance: f64, up: f64| center + radial(angle) * distance + a * up;
            // The arc leaves its start along v and its end along u.
            let (first, last) = (arc.start(), arc.end());
            let cases = [
                (on(0.5 * PI, RHO + radius + gap, 0.3), true),
                (on(0.5 * PI, RHO + radius - gap, 0.3), false),
                (on(PI, RHO - radius - gap, 0.3), true),
                (on(PI, RHO - radius + gap, 0.3), false),
                (on(0.75 * PI, RHO, height - gap), true),
                (on(0.75 * PI, RHO, height + gap), false),
                // The untraversed quarter: the ends are 2ρ·sin(π/8) away.
                (on(1.75 * PI, RHO, 0.3), true),
                (first - v * (radius + gap) + a * 0.3, true),
                (first - v * (radius - gap) + a * 0.3, false),
                (last + u * (radius + gap) + a * 0.3, true),
                (last + u * (radius - gap) + a * 0.3, false),
            ];
            assert!(2.0 * RHO * (PI / 8.0).sin() > radius + gap);
            for (i, (speck, clear)) in cases.into_iter().enumerate() {
                swept_past_speck(arc, normal, speck, clear, &format!("{a} {center} case {i}"));
            }
        }
    }
}

/// The inclined whole sweep covers a full circle, ends of unequal radius
/// and a normal a few ulps off the tool axis. On the circle a speck at the
/// seam and in the ring's middle is settled as on the open arc. With the
/// end 0.05 mm further out than the start, the sweep reaches a speck past
/// the stored end that the start radius's band misses. A normal off the
/// axis by rounding is settled as the axis itself.
#[test]
fn inclined_full_circles_corrected_ends_and_rounded_normals_are_swept_whole() {
    const RHO: f64 = 2.0;
    let radius = ARC_RADIUS;
    let gap = 0.006 + SPECK * 3.0_f64.sqrt();
    for normal in inclinations() {
        let a = normal.get();
        let (u, v) = across(normal);
        let center = p(1.0, 2.0, 3.0);
        let circle = level_arc(normal, normal, center, RHO, 0.0);
        assert_eq!(circle.start(), circle.end());
        for (speck, clear) in [
            (center + u * (RHO + radius + gap) + a * 0.3, true),
            (center + u * (RHO + radius - gap) + a * 0.3, false),
            (center + a * 0.3, true),
        ] {
            swept_past_speck(circle, normal, speck, clear, &format!("{a} circle"));
        }

        let wide = center + v * (RHO + 0.05);
        let corrected =
            Curve3::arc_from_center(center + u * RHO, wide, center, normal, 0.1).unwrap();
        assert!(RHO + 0.05 + radius - gap > RHO + radius);
        for (speck, clear) in [
            (wide + v * (radius - gap) + a * 0.3, false),
            (wide + v * (radius + gap) + a * 0.3, true),
        ] {
            swept_past_speck(corrected, normal, speck, clear, &format!("{a} wide end"));
        }

        let rounded = Unit3::new(a + u * (4.0 * f64::EPSILON)).unwrap();
        assert_ne!(rounded, normal);
        let arc = level_arc(normal, rounded, center, RHO, 1.5 * PI);
        for (speck, clear) in [
            (center + v * (RHO + radius + gap) + a * 0.3, true),
            (center + v * (RHO + radius - gap) + a * 0.3, false),
        ] {
            swept_past_speck(arc, normal, speck, clear, &format!("{a} rounded normal"));
        }
    }
}

/// A long inclined arc beside a coaxial boss. A band 0.05 mm into the wall
/// all the way round is found as stock. A band 0.05 mm clear of it stays
/// unresolved, never clear or found: world-aligned cells across a tilted
/// wall that close need more boxes than the budget, about 6,400 for each
/// 1.6 mm of this arc.
#[test]
fn long_inclined_arc_beside_a_coaxial_wall_is_found_or_left_unresolved() {
    const RHO: f64 = 8.0;
    for normal in inclinations() {
        let a = normal.get();
        let center = p(1.0, 2.0, 3.0);
        let arc = level_arc(normal, normal, center, RHO, PI);
        for (offset, clear) in [(0.05, true), (-0.05, false)] {
            let boss = AnalyticStock::new(
                StockBlank::Cylinder {
                    start: center - a * 3.0,
                    end: center + a * 1.0,
                    radius: RHO - ARC_RADIUS - offset,
                },
                0.005,
            )
            .unwrap();
            for curve in [arc, arc.reversed()] {
                let result =
                    swept_stock_above(&boss, &AboveArc(curve, normal), ARC_HEIGHT, ARC_RADIUS);
                assert!(
                    if clear {
                        result == StockAbove::Unresolved
                    } else {
                        matches!(result, StockAbove::Occupied { .. })
                    },
                    "{a}, wall {offset:+} mm: {result:?}"
                );
            }
        }
    }
}

/// The same inclined arcs over a dexel block whose top lies 0.02 mm below
/// or above the band's lowest point, on grids shifted by fractions of the
/// pitch. The lowest point is closed form: the band's bottom rim dips
/// `RADIUS·sin(tilt)` below its centre, and the centre's height along the
/// arc is a sinusoid whose minimum is at an end or at its trough. Below is
/// proved clear and above is found, whatever the grid's phase.
#[test]
fn inclined_arc_over_a_dexel_floor_is_settled_on_any_grid() {
    const HEIGHT: f64 = ARC_HEIGHT;
    const RADIUS: f64 = ARC_RADIUS;
    const RHO: f64 = 2.0;
    const PITCH: f64 = 0.05;
    for normal in inclinations() {
        let a = normal.get();
        let center = p(0.0, 0.0, 1.0);
        let arc = level_arc(normal, normal, center, RHO, 1.5 * PI);
        let (u, v) = across(normal);
        let trough = (-v.z).atan2(-u.z).rem_euclid(TAU);
        let lowest_tip = [0.0, 1.5 * PI]
            .into_iter()
            .chain((trough <= 1.5 * PI).then_some(trough))
            .map(|angle| center.z + RHO * (u.z * angle.cos() + v.z * angle.sin()))
            .fold(f64::INFINITY, f64::min);
        let lowest = lowest_tip + a.z * HEIGHT - RADIUS * (1.0 - a.z * a.z).sqrt();
        for shift in [0.0, 0.37 * PITCH, 0.81 * PITCH] {
            for (offset, clear) in [(-0.02, true), (0.02, false)] {
                let top = lowest + offset;
                let blank = StockBlank::Box(bounds(
                    p(-4.0 + shift, -4.0 + 0.6 * shift, -2.0 + 0.3 * shift),
                    p(4.0 + shift, 4.0 + 0.6 * shift, top),
                ));
                let stock = DexelStock::new(blank, settings(PITCH)).unwrap();
                for curve in [arc, arc.reversed()] {
                    let result =
                        swept_stock_above(&stock, &AboveArc(curve, normal), HEIGHT, RADIUS);
                    let case = format!("{a}, shift {shift}, top {offset:+} mm");
                    if clear {
                        assert!(
                            matches!(result, StockAbove::Clear { .. }),
                            "{case}: {result:?}"
                        );
                        continue;
                    }
                    let StockAbove::Occupied { tip, point } = result else {
                        panic!(
                            "{case}: expected stock above the band's lowest point, got {result:?}"
                        );
                    };
                    let local = point - tip.tip;
                    let z = local.dot(a);
                    assert!(
                        point.z <= top + 1e-9 && z >= HEIGHT && (local - a * z).length() <= RADIUS,
                        "{case}: witness {point:?} above {tip:?}"
                    );
                }
            }
        }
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
        let path = AboveArc(curve, Unit3::Z);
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
fn finishing_sweep_follows_a_tilted_slot_through_ramps_and_turns() {
    // One flat pass swept a straight slot with 2.5 mm radius. The
    // finishing core stays 0.14 mm inside that slot throughout the ramp
    // and the return turn. Its lowest checked plane is 0.12 mm above
    // the earlier floor, less than one grid cell in both runs.
    let blank = bounds(Point3::splat(-7.0), Point3::splat(7.0));
    let tool = flat(2.5, 18.0);
    let tools = table(&[("flat", tool.clone())]);
    for (axis, pitch) in inclinations().into_iter().zip([0.24, 0.31]) {
        let base = DexelStock::new(StockBlank::Box(blank), settings(pitch)).unwrap();
        let (u, v) = across(axis);
        let a = axis.get();
        let previous = path("slot", "flat", vec![lines(axis, &[-u * 4.0, u * 4.0])]);
        let slot = commit(&base, &previous, &tools);
        let local = LocalStockClearance::new(&slot, blank).unwrap();
        let pose = |tip| ToolPose { tip, axis };
        let start = -u * 3.8 + v * 0.36 + a * 0.54;
        let end = u * 3.8 + v * 0.36 - a * 0.18;
        let forward = LinearMove::new(pose(start), pose(end), &tool).unwrap();
        let reverse = LinearMove::new(pose(end), pose(start), &tool).unwrap();
        let turn = AboveArc(level_arc(axis, axis, -a * 0.18, 0.36, PI), axis);
        for motion in [&forward as &dyn PoseCurve, &reverse, &turn] {
            let answer = swept_stock_above(&slot, motion, 0.30, 2.0);
            assert!(
                matches!(answer, StockAbove::Clear { .. }),
                "{axis:?}: {answer:?}"
            );
            assert_eq!(local.swept_above(motion, 0.30, 2.0), answer);
            // Neither the same path over uncut stock nor a wider cut
            // reaching beyond the slot may borrow that certificate.
            for (stock, radius) in [(&base, 2.0), (&slot, 2.65)] {
                let answer = swept_stock_above(stock, motion, 0.30, radius);
                assert!(
                    !matches!(answer, StockAbove::Clear { .. }),
                    "{axis:?}: {answer:?}"
                );
            }
        }
    }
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
    let mesh_free = original.entry_support_height(Point3::ZERO, axis).unwrap();
    assert!((mesh_free - 0.5).abs() <= 1e-12);
    let stock = DexelStock::new(blank, settings(0.08)).unwrap();
    let sampled = stock.entry_support_height(Point3::ZERO, axis).unwrap();
    let pitch = stock.spacing().into_iter().fold(0.0, f64::max);
    assert!((sampled - mesh_free - pitch / 2.0_f64.sqrt()).abs() <= 1e-12);
    let tip = p(3.25, -1.0, 0.25);
    let relative = original.entry_support_height(tip, axis).unwrap();
    assert!((relative - (end - tip).dot(axis.get())).abs() <= 1e-12);
    assert_eq!(
        stock.entry_support_height(tip, axis),
        Some(relative + pitch / 2.0_f64.sqrt())
    );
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

/// A round bar as an exact blank, with its closed-form distance and a frame
/// of its own, unrelated to the phase of any tessellation.
#[derive(Clone, Copy, Debug)]
struct Bar {
    start: Point3,
    end: Point3,
    radius: f64,
    tolerance: f64,
}

impl Bar {
    /// Along X, along a compound tilt, and a short coarse bar whose boundary
    /// is the eight-sided minimum.
    fn all() -> [Self; 3] {
        let turn = DQuat::from_axis_angle(Vec3::new(1.0, -2.0, 3.0).normalize(), 1.1);
        let shift = p(1.0, -2.0, 0.5);
        [
            Self {
                start: Point3::ZERO,
                end: p(20.0, 0.0, 0.0),
                radius: 6.0,
                tolerance: 0.05,
            },
            Self {
                start: shift,
                end: shift + turn * p(20.0, 0.0, 0.0),
                radius: 6.0,
                tolerance: 0.05,
            },
            Self {
                start: p(-3.0, 4.0, 2.0),
                end: p(2.0, 1.0, 6.0),
                radius: 1.5,
                tolerance: 0.2,
            },
        ]
    }

    fn stock(self) -> AnalyticStock {
        AnalyticStock::new(
            StockBlank::Cylinder {
                start: self.start,
                end: self.end,
                radius: self.radius,
            },
            self.tolerance,
        )
        .unwrap()
    }

    fn axis(self) -> Vec3 {
        (self.end - self.start).normalize()
    }

    fn length(self) -> f64 {
        (self.end - self.start).length()
    }

    fn across(self, angle: f64) -> Vec3 {
        let a = self.axis();
        let u = a.cross(Vec3::new(0.3, -0.5, 0.81)).normalize();
        let (sin, cos) = angle.sin_cos();
        u * cos + a.cross(u) * sin
    }

    /// `out` beyond the side, `along` from the start.
    fn at(self, along: f64, angle: f64, out: f64) -> Point3 {
        self.start + self.axis() * along + self.across(angle) * (self.radius + out)
    }

    /// Signed distance to the exact bar, negative inside.
    fn distance(self, point: Point3) -> f64 {
        let a = self.axis();
        let v = point - self.start;
        let z = v.dot(a);
        let radial = (v - a * z).length() - self.radius;
        let axial = (-z).max(z - self.length());
        radial.max(0.0).hypot(axial.max(0.0)) + radial.max(axial).min(0.0)
    }

    /// The greatest `direction · (q - origin)` over the exact bar.
    fn support(self, origin: Point3, direction: Vec3) -> f64 {
        (self.start - origin)
            .dot(direction)
            .max((self.end - origin).dot(direction))
            + self.radius * self.axis().cross(direction).length()
    }

    /// Angles that sample every phase of any tessellation many times over.
    fn angles(count: u32) -> impl Iterator<Item = f64> {
        (0..count).map(move |i| TAU * f64::from(i) / f64::from(count) + 0.013)
    }
}

/// The clearance source of an exact round bar holds all of the bar, its
/// occupancy changes only at its boundary, and it reaches no further beyond
/// the bar than the tessellation tolerance. Distances to it never exceed
/// those to the bar, so no clearance is claimed that the bar does not have,
/// at a facet's middle or its corner, on the side, at a cap or at a rim.
#[test]
fn an_analytic_bar_source_holds_the_bar_and_changes_occupancy_only_at_its_boundary() {
    const EPS: f64 = 1e-9;
    for bar in Bar::all() {
        let stock = bar.stock();
        let source = stock.distance_source().unwrap();
        let tol = bar.tolerance;
        let (a, length) = (bar.axis(), bar.length());
        let mut points = Vec::new();
        for angle in Bar::angles(61) {
            for along in [0.4, length / 2.0, length - 0.01] {
                for out in [-0.6, -0.2, -0.02, 0.02, 0.3, 1.5, 3.0] {
                    points.push(bar.at(along, angle, out * tol));
                }
            }
            // Beyond, at and just inside a cap, over its middle and its rim.
            for beyond in [0.3 * tol, 1e-3, -1e-3, -0.3 * tol] {
                for out in [-bar.radius, -bar.radius / 2.0, -0.3 * tol, 0.3 * tol] {
                    points.push(bar.at(length + beyond, angle, out));
                    points.push(bar.at(-beyond, angle, out));
                }
            }
        }
        let contains: Vec<bool> = points.iter().map(|&q| source.contains(q)).collect();
        assert_eq!(source.contains_batch(&points), contains, "{bar:?}");
        let nearest: Vec<_> = points
            .iter()
            .map(|&q| source.nearest_boundary(q).unwrap().point)
            .collect();
        let batch: Vec<_> = source
            .nearest_boundary_batch(&points)
            .into_iter()
            .map(|hit| hit.unwrap().point.to_array().map(f64::to_bits))
            .collect();
        assert_eq!(
            batch,
            nearest
                .iter()
                .map(|hit| hit.to_array().map(f64::to_bits))
                .collect::<Vec<_>>()
        );
        for ((&point, &inside), &hit) in points.iter().zip(&contains).zip(&nearest) {
            let exact = bar.distance(point);
            let d = point.distance(hit);
            let at = || format!("{bar:?} at {point:?}: exact {exact}, boundary {d}");
            // All of the bar, and no more than the tolerance beyond it.
            assert!(exact > 0.0 || inside, "bar material outside: {}", at());
            assert!(!inside || exact <= tol + EPS, "too far out: {}", at());
            if !inside {
                // Never farther than the bar, nor nearer by more than the
                // tolerance.
                assert!(d <= exact + EPS, "overestimated clearance: {}", at());
                assert!(d >= exact - tol - EPS, "underestimated clearance: {}", at());
                let radius = source.outside_radius(point, d);
                assert!((radius - d).abs() <= EPS, "exterior {radius}: {}", at());
            }
            // Occupancy is the same throughout the ball reaching the boundary.
            let toward = (hit - point).normalize_or_zero();
            let side = bar.across(0.0).cross(a);
            let directions = [
                toward,
                a,
                -a,
                bar.across(0.0),
                -bar.across(0.0),
                side,
                -side,
            ]
            .into_iter()
            .chain((0..12).map(|i| bar.across(TAU * f64::from(i) / 12.0)));
            for direction in directions {
                let q = point + direction * (0.999 * d);
                assert_eq!(
                    source.contains(q),
                    inside,
                    "occupancy changes inside the boundary ball, at {q:?}: {}",
                    at()
                );
            }
            // A box round a near point visits the triangle holding its
            // nearest boundary point.
            if d < 0.5 * tol {
                let reach = Vec3::splat(0.5 * tol);
                let mut found = false;
                source
                    .boundary_candidates(&bounds(point - reach, point + reach), &mut |t| {
                        found |= triangle_distance(t.vertices, hit) <= EPS;
                    })
                    .unwrap();
                assert!(found, "no candidate holds the nearest point: {}", at());
            }
        }

        // Every boundary triangle lies on or outside the bar, within the
        // tolerance of it, and within the round enclosure.
        let (low, high, round) = source.round_enclosure().unwrap();
        assert!(round <= bar.radius + tol + EPS, "{round}");
        let axis = (high - low).normalize();
        let directions = [
            a,
            -a,
            bar.across(0.3),
            Vec3::new(-0.3, 0.8, 0.52).normalize(),
        ];
        let origin = p(0.7, -0.2, 0.1);
        let mut supports = [f64::NEG_INFINITY; 4];
        let mut triangles = 0;
        source
            .boundary_candidates(&source.bounds().unwrap(), &mut |triangle| {
                triangles += 1;
                let [u, v, w] = triangle.vertices;
                for q in [
                    u,
                    v,
                    w,
                    (u + v + w) / 3.0,
                    u.midpoint(v),
                    v.midpoint(w),
                    w.midpoint(u),
                ] {
                    let exact = bar.distance(q);
                    assert!(
                        (-EPS..=tol + EPS).contains(&exact),
                        "{bar:?}: boundary point {q:?} is {exact} from the bar"
                    );
                    let t = (q - low).dot(axis).clamp(0.0, (high - low).length());
                    assert!(
                        q.distance(low + axis * t) <= round + EPS,
                        "{q:?} out of round"
                    );
                }
                for (support, direction) in supports.iter_mut().zip(directions) {
                    for q in triangle.vertices {
                        *support = support.max((q - origin).dot(direction));
                    }
                }
            })
            .unwrap();
        assert!(triangles >= 32);
        for (support, direction) in supports.into_iter().zip(directions) {
            let reported = source
                .cylinder_support(origin, Unit3::new(direction).unwrap())
                .unwrap();
            assert!(
                reported >= support,
                "{bar:?} {direction}: {reported} < {support}"
            );
            assert!(reported <= bar.support(origin, direction) + tol + EPS);
        }
    }
}

fn triangle_distance([a, b, c]: [Point3; 3], point: Point3) -> f64 {
    // Closest point on a triangle (Ericson, Real-Time Collision Detection).
    let (ab, ac, ap) = (b - a, c - a, point - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return point.distance(a);
    }
    let bp = point - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return point.distance(b);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return point.distance(a + ab * (d1 / (d1 - d3)));
    }
    let cp = point - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return point.distance(c);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return point.distance(a + ac * (d2 / (d2 - d6)));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        return point.distance(b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6))));
    }
    let denom = 1.0 / (va + vb + vc);
    point.distance(a + ab * (vb * denom) + ac * (vc * denom))
}

/// Tools placed by closed form against an exact round bar, at every phase
/// of its tessellation: beside the side, over a cap's rim, and a ball
/// pointing at the side across the axis. A tool that reaches 0.02 mm into
/// the bar is blocked, though that is less than the sag of an inscribed
/// facet. A near miss is clear, and its reported margin is never more than
/// the true gap, nor less by more than the tessellation tolerance.
#[test]
fn analytic_bar_clearance_blocks_shallow_intrusion_between_facets_and_clears_a_near_miss() {
    const QUERY: f64 = 0.005;
    const INTRUSION: f64 = -0.02;
    let flat = flat(0.5, 1.0);
    let ball = ball(0.5, 1.0);
    for bar in Bar::all() {
        let stock = bar.stock();
        let scenes = stock.clearance_scenes(ContactBackend::Simd).unwrap();
        let (a, length, tol) = (bar.axis(), bar.length(), bar.tolerance);
        let near = 2.0 * tol + 0.02;
        let axis_a = Unit3::new(a).unwrap();
        // The pose and true distance for a gap `g` at the bar's angle.
        let place = |kind: usize, angle: f64, g: f64| -> (ToolPose, f64) {
            match kind {
                // Beside the side, axes parallel, wholly within its length.
                0 => (
                    ToolPose {
                        tip: bar.at(length / 2.0 - 1.5, angle, 0.5 + g),
                        axis: axis_a,
                    },
                    g,
                ),
                // Past the far cap, out over its rim by as much.
                1 => (
                    ToolPose {
                        tip: bar.at(length + g, angle, 0.5 + g),
                        axis: axis_a,
                    },
                    if g > 0.0 { g * 2.0_f64.sqrt() } else { g },
                ),
                // A ball end on the side's normal, its shank leading away.
                _ => (
                    ToolPose {
                        tip: bar.at(length / 2.0, angle, g),
                        axis: Unit3::new(bar.across(angle)).unwrap(),
                    },
                    g,
                ),
            }
        };
        for (kind, tool) in [&flat, &flat, &ball].into_iter().enumerate() {
            for (gap, blocked) in [(near, false), (INTRUSION, true)] {
                let cases: Vec<_> = Bar::angles(64).map(|t| place(kind, t, gap)).collect();
                let poses: Vec<_> = cases.iter().map(|case| case.0).collect();
                let reports = clearance_batch(&scenes.solid, tool, &poses, QUERY);
                for ((pose, exact), report) in cases.iter().zip(reports) {
                    let report = report.unwrap();
                    let at = || format!("{bar:?} kind {kind} {pose:?}: {report:?}");
                    if blocked {
                        assert!(!report.ok, "intrusion of {exact} reported clear: {}", at());
                        continue;
                    }
                    assert!(report.ok, "near miss of {exact} blocked: {}", at());
                    assert!(
                        report.min_margin <= exact + QUERY,
                        "margin {} overstates the gap {exact}: {}",
                        report.min_margin,
                        at()
                    );
                    assert!(
                        report.min_margin >= exact - tol - QUERY,
                        "margin {} understates the gap {exact}: {}",
                        report.min_margin,
                        at()
                    );
                }
            }
        }
        // Wholly inside, at the axis and just under the side.
        let buried: Vec<_> = Bar::angles(8)
            .map(|t| ToolPose {
                tip: bar.at(length / 2.0 - 1.5, t, -0.6),
                axis: axis_a,
            })
            .chain([ToolPose {
                tip: bar.start + a * (length / 2.0 - 1.5),
                axis: axis_a,
            }])
            .collect();
        for report in clearance_batch(&scenes.solid, &flat, &buried, QUERY) {
            assert!(!report.unwrap().ok, "{bar:?}: a buried tool is clear");
        }
    }
}

/// A move along an exact bar's side is swept against its clearance
/// boundary with the same answer: a shallow intrusion between facets is not
/// clear, by the boundary sweep or by the stock's own boxes, and a near miss
/// is clear.
#[test]
fn analytic_bar_sweeps_block_shallow_intrusion_and_clear_a_near_miss() {
    let tool = flat(0.5, 1.0);
    for bar in Bar::all() {
        let stock = bar.stock();
        let scenes = stock.clearance_scenes(ContactBackend::Simd).unwrap();
        let (length, tol) = (bar.length(), bar.tolerance);
        let axis = Unit3::new(bar.axis()).unwrap();
        for angle in Bar::angles(16) {
            for (gap, clear) in [(2.0 * tol + 0.02, true), (-0.02, false)] {
                let pose = |along| ToolPose {
                    tip: bar.at(along, angle, 0.5 + gap),
                    axis,
                };
                let motion = LinearMove::new(pose(1.0), pose(length - 4.0), &tool).unwrap();
                let swept = swept_stock_status(
                    SweptSource::Scenes(&scenes),
                    &motion,
                    &tool,
                    false,
                    SweepOptions::default(),
                )
                .unwrap();
                assert_eq!(swept.clear, clear, "{bar:?} at {angle}, gap {gap}");
                if !clear {
                    assert!(!swept_stock_clear(&stock, &motion, &tool, false, 0.0));
                }
            }
        }
    }
}

/// A prior cutter pass clears an annulus from the floor to the top of
/// stock. A later level arc uses part of that annulus throughout its
/// height. It needs a continuous certificate beside the island.
#[test]
fn level_arc_certifies_columns_beside_earlier_cut() {
    let tools = table(&[("flat", flat(3.0, 10.0))]);
    let center = Point3::ZERO;
    let axis = Unit3::Z;
    let height = 0.2;
    let band_radius = 2.6;
    for (path_radius, pitch, angle) in [(8.0, 0.14, PI / 2.0), (7.0, 0.22, PI)] {
        let blank = bounds(p(-12.0, -12.0, -1.0), p(12.0, 12.0, 7.0));
        let base = DexelStock::new(StockBlank::Box(blank), settings(pitch)).unwrap();
        let arc = level_arc(axis, axis, center, path_radius, angle);
        // A 0.30 mm offset leaves 0.10 mm clear between the checked band
        // and the earlier cut's inner edge, less than one native cell.
        // A 0.7 mm offset leaves enough material to produce a witness.
        for (offset, clear) in [(0.30, true), (0.70, false)] {
            let previous_radius = path_radius + offset;
            let tips: Vec<_> = (0..=360)
                .map(|i| {
                    let t = TAU * f64::from(i) / 360.0;
                    p(t.cos() * previous_radius, t.sin() * previous_radius, 0.0)
                })
                .collect();
            let cut = path("rough annulus", "flat", vec![lines(axis, &tips)]);
            let stock = commit(&base, &cut, &tools);
            for curve in [arc, arc.reversed()] {
                let result = swept_stock_above(&stock, &AboveArc(curve, axis), height, band_radius);
                if clear {
                    assert!(
                        matches!(result, StockAbove::Clear { .. }),
                        "{pitch}: {result:?}"
                    );
                } else {
                    let StockAbove::Occupied { tip, point } = result else {
                        panic!("{pitch}: expected remaining stock, got {result:?}");
                    };
                    assert!(stock.occupied(point).unwrap().inside);
                    let local = point - tip.tip;
                    assert!(local.z >= height && local.x.hypot(local.y) <= band_radius);
                }
            }
        }
    }
}

#[test]
fn native_cutting_band_samples_stock_and_proves_a_committed_slot() {
    use chipwise_stockview::{BandObservation, CuttingBand};

    let stock = DexelStock::new(
        StockBlank::Box(bounds(p(-3.0, -3.0, -1.0), p(3.0, 3.0, 2.0))),
        settings(0.1),
    )
    .unwrap();
    let tools = table(&[("flat", flat(0.65, 3.0))]);
    let cut = path(
        "slot",
        "flat",
        vec![lines(Unit3::Z, &[p(-2.0, 0.0, 0.0), p(2.0, 0.0, 0.0)])],
    );
    let slotted = commit(&stock, &cut, &tools);
    let band = CuttingBand {
        from: p(-1.5, 0.0, 0.0),
        to: p(1.5, 0.0, 0.0),
        axis: Unit3::Z,
        radius_mm: 0.35,
        low_mm: 0.2,
        high_mm: 1.0,
    };
    assert!(!band.proves_clear(&stock, 0.01));
    assert!(matches!(
        band.observe(&stock),
        BandObservation::Sampled { .. }
    ));
    assert!(band.proves_clear(&slotted, 0.01));
    assert_eq!(band.observe(&slotted), BandObservation::Clear);

    let beside = CuttingBand {
        from: band.from + p(0.0, 1.3, 0.0),
        to: band.to + p(0.0, 1.3, 0.0),
        ..band
    };
    assert!(matches!(
        beside.observe(&slotted),
        BandObservation::Sampled { .. }
    ));
}

#[test]
fn cutting_band_at_native_voxel_corner() {
    use chipwise_stockview::{BandObservation, CuttingBand};

    let stock = DexelStock::new(
        StockBlank::Box(bounds(Point3::ZERO, Point3::splat(4.0))),
        settings(1.0),
    )
    .unwrap();
    let tip = p(-1.0, -1.0, 1.0);
    let band = CuttingBand {
        from: tip,
        to: tip,
        axis: Unit3::Z,
        radius_mm: 1.5,
        low_mm: 0.0,
        high_mm: 1.0,
    };
    let witness = p(0.02, 0.02, 1.5);
    assert!(stock.occupied(witness).unwrap().inside);
    assert!((witness.x - tip.x).hypot(witness.y - tip.y) < band.radius_mm);
    assert!(band.low_mm < witness.z - tip.z && witness.z - tip.z < band.high_mm);
    let observe = band.observe(&stock);
    let proves_clear = band.proves_clear(&stock, 0.000_001);
    assert!(
        !proves_clear && observe != BandObservation::Clear,
        "observe={observe:?} proves_clear={proves_clear}"
    );
}

#[test]
fn cutting_band_with_overflowing_squared_radius_cannot_prove_air() {
    use chipwise_stockview::{BandObservation, CuttingBand};

    let stock = AnalyticStock::new(
        StockBlank::Box(bounds(p(1.5e154, 0.0, 0.25), p(1.6e154, 1.0, 0.75))),
        0.01,
    )
    .unwrap();
    let band = CuttingBand {
        from: Point3::ZERO,
        to: Point3::ZERO,
        axis: Unit3::Z,
        radius_mm: 2.0e154,
        low_mm: 0.0,
        high_mm: 1.0,
    };
    let witness = p(1.55e154, 0.5, 0.5);
    assert!(stock.occupied(witness).unwrap().inside);
    assert!(witness.x.hypot(witness.y) < band.radius_mm);
    assert!(!band.proves_clear(&stock, 0.01));
    assert_eq!(band.observe(&stock), BandObservation::Unresolved);
    for on_bad_scale in [
        CuttingBand {
            from: p(1.55e154, 0.5, 0.0),
            to: p(1.55e154, 0.5, 0.0),
            radius_mm: 0.2,
            ..band
        },
        CuttingBand {
            radius_mm: 0.2,
            high_mm: 1.5e154,
            ..band
        },
    ] {
        assert!(!on_bad_scale.proves_clear(&stock, 0.01));
        assert_eq!(on_bad_scale.observe(&stock), BandObservation::Unresolved);
    }
}

#[test]
fn cutting_band_small_pitch_shallow_bite_and_tangency() {
    use chipwise_stockview::{BandObservation, CuttingBand};

    let pitch = 1.0 / 256.0;
    let radius = 2.0 * pitch;
    let blank = StockBlank::Box(bounds(Point3::ZERO, Point3::splat(16.0 * pitch)));
    let analytic = AnalyticStock::new(blank, 1e-6).unwrap();
    let native = DexelStock::new(blank, settings(pitch)).unwrap();
    let band = |gap| CuttingBand {
        from: p(4.0 * pitch, -radius - gap, 4.0 * pitch),
        to: p(12.0 * pitch, -radius - gap, 4.0 * pitch),
        axis: Unit3::Z,
        radius_mm: radius,
        low_mm: pitch,
        high_mm: 4.0 * pitch,
    };
    let tangent = band(0.0);
    let outside = band(pitch / 16.0);
    let bite = band(-pitch / 2.0);
    for stock in [&analytic as &dyn StockView, &native] {
        assert_eq!(outside.observe(stock), BandObservation::Clear);
        assert_ne!(tangent.observe(stock), BandObservation::Clear);
        assert_ne!(bite.observe(stock), BandObservation::Clear);
    }
}

#[test]
fn cutting_band_does_not_report_stock_rounded_onto_its_rim() {
    use chipwise_stockview::{BandObservation, CuttingBand};

    let offset = 2.0_f64.powi(-28);
    let stock = AnalyticStock::new(
        StockBlank::Box(bounds(
            p(1.0, offset, 0.25),
            p(1.0_f64.next_up(), 3.0 * offset, 0.75),
        )),
        0.01,
    )
    .unwrap();
    let band = CuttingBand {
        from: Point3::ZERO,
        to: Point3::ZERO,
        axis: Unit3::Z,
        radius_mm: 1.0,
        low_mm: 0.0,
        high_mm: 1.0,
    };
    // x >= 1 and y > 0 everywhere in the stock, so all points are
    // strictly beyond the original radius in exact arithmetic.
    assert!(matches!(
        band.observe(&stock),
        BandObservation::Clear | BandObservation::Unresolved
    ));
}
