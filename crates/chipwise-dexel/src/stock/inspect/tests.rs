use super::*;
use crate::{
    stock::{
        StockShape,
        planning::{ProfileSlab, SlabRadius},
        proof::{Profile, Stroke},
        seed::shape,
    },
    tool::Component,
};
use chipwise_geom::array::Pose;
use std::cell::Cell;

const Z: Point = [0., 0., 1.];

fn blank(min: Point, max: Point) -> Prefix {
    shape(StockShape::Box { min, max }).unwrap()
}

fn budget() -> Budget<'static> {
    Budget::new(32 << 20, 32 << 20, &|| false)
}

fn read(prefix: &Prefix, query: Request<'_>) -> Measurement {
    let mut b = budget();
    let m = measure(Ok(prefix), query, &mut b).unwrap();
    assert_eq!(b.stats().bytes, 0);
    m
}

fn flat(radius: f64) -> Profile {
    Profile::from_slabs(
        &[ProfileSlab {
            component: Component::Cutter,
            z: [0., 3.],
            radius: SlabRadius::Linear {
                low: radius,
                high: radius,
            },
        }],
        0.,
    )
    .unwrap()
}

fn pass(stock: &mut Prefix, profile: Profile, tip: Point, end: Point) {
    let stroke = Stroke {
        from: Pose { tip, axis: Z },
        end,
        profile,
        cutting: true,
        error: 0.,
    };
    stock.push(stroke, &mut budget()).unwrap();
}

fn assert_contains(out: Measurement, actual: f64, width: f64) {
    assert!(out.achieved, "{out:?}");
    let i = out.interval.unwrap();
    assert!(
        i.low <= actual && actual <= i.high && i.width() <= width,
        "{actual} {out:?}"
    );
}

#[test]
fn closed_points_tangency_and_subresolution_web() {
    let web = blank([1., 2., 1.125], [3., 4., 1.1875]);
    for (z, expected) in [
        (1.15625, Presence::Material),
        (1.1875, Presence::Unknown),
        (1.188, Presence::Clear),
    ] {
        let p = [2., 3., z];
        let out = read(&web, Request::point(p));
        assert_eq!(out.any, expected);
        if let Some(witness) = out.solid.or(out.air) {
            assert_eq!(witness.local, p);
            for (i, x) in p.into_iter().enumerate() {
                assert!(witness.source.min[i] <= x && witness.source.max[i] >= x);
            }
        }
        assert!(out.interval.is_none());
    }
    let mut request = Request::region([1.5, 2.75, 1.], [2.5, 3.25, 1.4]);
    request.metric = Metric::Measure { width: 0.00001 };
    let m = read(&web, request);
    assert_eq!(m.units, Some(Units::Mm3));
    assert_contains(m, 0.03125, 0.00001);
}

#[test]
fn pillar_volume_area_and_extremum_with_off_axis_frame() {
    let mut stock = blank([0.; 3], [4., 4., 1.]);
    let corners = [
        [-0.1, -0.1, 0.125],
        [4.1, -0.1, 0.125],
        [4.1, 4.1, 0.125],
        [-0.1, 4.1, 0.125],
        [-0.1, -0.1, 0.125],
    ];
    for pair in corners.windows(2) {
        pass(&mut stock, flat(2.), pair[0], pair[1]);
    }
    let mut request = Request::region([-0.4, -0.4, 0.25], [0.4, 0.4, 0.75]);
    request.domain.origin = [2., 2., 0.];
    request.domain.axes = [[0., -1., 0.], [1., 0., 0.], Z];
    request.metric = Metric::Measure { width: 0.0001 };
    assert_contains(read(&stock, request), 0.02, 0.0001);
    request.domain.local.max[2] = 0.25;
    request.metric = Metric::Measure { width: 0.0001 };
    let area = read(&stock, request);
    assert_eq!(area.units, Some(Units::Mm2));
    assert_contains(area, 0.04, 0.0001);
    request.metric = Metric::Maximum {
        axis: 0,
        width: 0.0001,
    };
    assert_contains(read(&stock, request), 0.1, 0.0001);
    request.domain.axes = [[0.8, -0.6, 0.], [0.6, 0.8, 0.], Z];
    request.metric = Metric::Measure { width: 0.001 };
    assert_contains(read(&stock, request), 0.04, 0.001);
}

#[test]
fn attached_stops_at_a_gap_and_does_not_join_the_second_wall() {
    let mut stock = blank([-2.; 3], [2.; 3]);
    pass(&mut stock, flat(0.125), [0., -3., -1.], [0., 3., -1.]);
    let mut request = Request::region([-1., 0., 0.], [1., 0., 0.]);
    request.metric = Metric::Attached { width: 0.00001 };
    let result = read(&stock, request);
    assert_contains(result, 0.875, 0.00001);
    assert!(!result.censored);
    assert_eq!(result.solid.unwrap().local, [-1., 0., 0.]);
    request.metric = Metric::Measure { width: 0.00001 };
    assert_contains(read(&stock, request), 1.75, 0.00001);
    request.metric = Metric::Attached { width: 0.00001 };
    request.domain.local.min[0] = 0.;
    let free = read(&stock, request);
    assert!(free.air.is_some() && free.interval.is_none());
    request.domain.local.min[0] = 0.5;
    let full = read(&stock, request);
    assert!(full.censored);
    assert_contains(full, 0.5, 0.00001);
}

fn channel(rows: usize, corrected: bool) -> Prefix {
    let mut stock = blank([-27., -4., -3.], [27., 4., 0.4]);
    let tool = Profile::from_slabs(
        &[
            ProfileSlab {
                component: Component::Cutter,
                z: [0., 2.],
                radius: SlabRadius::Sphere {
                    radius: 2.,
                    center_z: 2.,
                },
            },
            ProfileSlab {
                component: Component::Cutter,
                z: [2., 8.],
                radius: SlabRadius::Linear { low: 2., high: 2. },
            },
        ],
        0.,
    )
    .unwrap();
    for row in 0..rows {
        let y = -0.4 + row as f64 * 0.8 / (rows - 1) as f64;
        let mut contact = y;
        let offset = |x: f64| x - 2. * (x / 24.) / (1. + (x / 24.).powi(2)).sqrt();
        if !corrected {
            for _ in 0..24 {
                contact += y - offset(contact);
            }
        }
        let center_y = offset(contact);
        let tip = contact.powi(2) / 48. + 2. / (1. + (contact / 24.).powi(2)).sqrt() - 2.;
        pass(
            &mut stock,
            tool.clone(),
            [-25., center_y, tip],
            [25., center_y, tip],
        );
    }
    stock
}

fn patch(floor: Floor<'_>) -> Request<'_> {
    let mut request = Request::region([-25., -0.4, 0.], [25., 0.4, 0.]);
    request.metric = Metric::Peak {
        floor,
        allowance_mm: 0.,
        error_mm: 0.,
        limit_mm: 0.010,
    };
    request
}

fn quadratic() -> Floor<'static> {
    Floor::Quadratic {
        constant: 0.,
        linear: [0.; 2],
        square: [0., 0., 1. / 48.],
        trim: &[],
    }
}

#[test]
fn original_ball_rows_have_a_strict_witness_corrected_rows_clear_the_entire_trim() {
    let request = patch(quadratic());
    let fail = read(&channel(3, false), request);
    assert!(
        fail.achieved && fail.interval.unwrap().low > 0.010,
        "{fail:?}"
    );
    let [x, y, z] = fail.solid.unwrap().local;
    assert!(x.abs() <= 25. && y.abs() <= 0.4 && z - y * y / 48. > 0.010);
    let pass = read(&channel(4, true), request);
    assert!(
        pass.achieved && pass.interval.unwrap().high <= 0.010,
        "{pass:?}"
    );
    assert_eq!(pass.unresolved_area_mm2, Some(0.));
}

#[test]
fn interrupted_floor_and_flat_tool_under_rotated_axes() {
    let mut stock = blank([-1., -26., -1.], [1., 26., 0.2]);
    for x in [-0.3, 0.3] {
        pass(&mut stock, flat(0.25), [x, -26., 0.005], [x, 26., 0.005]);
    }
    let mut request = patch(quadratic());
    request.domain.axes = [[0., 1., 0.], [-1., 0., 0.], Z];
    let excess = read(&stock, request);
    assert!(excess.interval.unwrap().low > 0.010);
    let triangles = [-0.4, 0.15].map(|y| {
        let a = [-25., y, 0.];
        let b = [25., y, 0.];
        let c = [25., y + 0.25, 0.];
        let d = [-25., y + 0.25, 0.];
        [[a, b, c], [d, c, a]]
    });
    request.metric = Metric::Peak {
        floor: Floor::Triangles(triangles.as_flattened()),
        allowance_mm: 0.,
        error_mm: 0.001,
        limit_mm: 0.010,
    };
    let corrected = read(&stock, request);
    assert!(
        corrected.achieved && corrected.interval.unwrap().high <= 0.010,
        "{corrected:?}"
    );
}

#[test]
fn missing_history_invalid_frame_and_cancel_never_publish_clearance() {
    let stock = channel(4, true);
    let mut request = patch(quadratic());
    let unknown = measure(Err(Reason::History), request, &mut budget()).unwrap();
    assert_eq!(unknown.reason, Some(Reason::History));
    for (work, bytes, reason) in [
        (0, 1024, Reason::Work),
        (1000, 0, Reason::Memory),
        (200, 1 << 20, Reason::Work),
        (1 << 20, 512, Reason::Memory),
    ] {
        let mut b = Budget::new(work, bytes, &|| false);
        let result = measure(Ok(&stock), request, &mut b).unwrap();
        assert_eq!(result.reason, Some(reason));
        assert!(!result.achieved);
        assert!(
            result
                .interval
                .is_none_or(|i| i.low <= 0.010 && i.high > 0.010)
        );
        assert!(b.stats().peak_bytes <= bytes && b.stats().work <= work);
    }
    let count = Cell::new(0usize);
    let canceled = || {
        count.set(count.get() + 1);
        count.get() > 100
    };
    let mut b = Budget::new(1 << 20, 1 << 20, &canceled);
    assert_eq!(measure(Ok(&stock), request, &mut b), Err(Stop::Canceled));
    assert_eq!(b.stats().bytes, 0);
    request.domain.axes[0] = Z;
    assert_eq!(measure(Ok(&stock), request, &mut b), Err(Stop::Invalid));
}

#[test]
fn peak_includes_floating_material_but_attachment_requires_the_anchor() {
    let stock = blank([-1., -1., 0.3], [1., 1., 1.]);
    let mut request = patch(quadratic());
    request.domain.local = Bounds {
        min: [-0.5, -0.5, 0.],
        max: [0.5, 0.5, 0.],
    };
    let out = read(&stock, request);
    assert!(out.achieved && out.interval.unwrap().low > 0.99, "{out:?}");
    let mut segment = Request::region([0.; 3], [0., 0., 1.1]);
    segment.metric = Metric::Attached { width: 0.001 };
    let detached = read(&stock, segment);
    assert!(detached.air.is_some() && detached.interval.is_none());
}

#[test]
fn input_precision_is_separate_from_a_geometric_decision() {
    let web = blank([-0.5, -0.25, 1.125], [0.5, 0.25, 1.1875]);
    let map = chipwise_geom::array::IDENTITY;
    let uncertain = crate::stock::seed::remount_with_error(&web, map, 0.0625).unwrap();
    let mut request = Request::point([0., 0., 1.15625]);
    request.source_precision_mm = Some(0.0078125);
    let missed = read(&uncertain, request);
    assert_eq!(missed.any, Presence::Unknown);
    assert_eq!(missed.source_met, Some(false));
    assert_eq!(read(&web, request).source_met, Some(true));
    request.domain.origin = [2., 0., 0.];
    let clear = read(&uncertain, request);
    assert_eq!(clear.any, Presence::Clear);
    assert_eq!(clear.source_met, Some(false));
    request.source_precision_mm = Some(f64::NAN);
    assert_eq!(
        measure(Ok(&web), request, &mut budget()),
        Err(Stop::Invalid)
    );
}

#[test]
fn a_possible_early_gap_survives_strict_stock_on_both_sides() {
    // An uncertainly registered narrow cut. All its possible positions
    // lie inside one short interval, with no common strict air witness.
    let mut slab = blank([-1.; 3], [0.9, 1., 1.]);
    let cut = Stroke {
        from: Pose {
            tip: [0.25, -1., -1.],
            axis: Z,
        },
        end: [0.25, 1., -1.],
        profile: flat(0.01),
        cutting: true,
        error: 0.02,
    };
    slab.push(cut, &mut budget()).unwrap();
    let mut request = Request::region([0.; 3], [1., 0., 0.]);
    request.metric = Metric::Attached { width: 0.001 };
    let out = read(&slab, request);
    let length = out.interval.unwrap();
    assert!(
        !out.achieved && length.low <= 0.22 && length.high >= 0.9,
        "{out:?}"
    );
    assert!(out.air.is_some() && out.solid.is_some());
}

#[test]
fn fullness_requires_a_cover_and_maximum_requires_a_witness() {
    let stock = blank([-1.; 3], [1.; 3]);
    let mut query = Request::region([-0.5; 3], [0.5; 3]);
    query.metric = Metric::All;
    assert_eq!(read(&stock, query).all, Some(true));
    query.domain.local.max[0] = 1.5;
    let mixed = read(&stock, query);
    assert_eq!(mixed.all, Some(false));
    assert!(mixed.air.is_some() && mixed.solid.is_some());
    query.domain.local.min[0] = 1.25;
    query.metric = Metric::Maximum {
        axis: 0,
        width: 0.001,
    };
    let empty = read(&stock, query);
    assert_eq!(empty.any, Presence::Clear);
    assert!(empty.interval.is_none());
}

#[test]
fn a_trim_outside_the_selection_cannot_yield_a_vacuous_zero() {
    let stock = blank([-1.; 3], [1.; 3]);
    let trim = [[[0.1, 0.1, 0.], [0.8, 0.1, 0.], [0.1, 0.8, 0.]]];
    let mut request = patch(Floor::Triangles(&trim));
    request.domain.local = Bounds {
        min: [0.75, 0.75, 0.],
        max: [1., 1., 0.],
    };
    assert_eq!(
        measure(Ok(&stock), request, &mut budget()),
        Err(Stop::Invalid)
    );
    request.domain.local = Bounds {
        min: [0.1, 0.1, 0.],
        max: [0.2, 0.2, 0.],
    };
    let result = read(&stock, request);
    assert!(result.achieved && result.interval.unwrap().low > 0.9);
}

#[test]
fn horizontal_tool_only_a_thin_strip_outside_the_edge_fails() {
    // A 1 mm flat mill leaves a 5 µm floor along +X. Only the final
    // 10 µm of the enlarged selection extends past the cylindrical side.
    let mut stock = blank([-1., -2., -2.], [0.3, 2., 2.]);
    let x = [1., 0., 0.];
    stock
        .push(
            Stroke {
                from: Pose {
                    tip: [0.005, -2., 0.],
                    axis: x,
                },
                end: [0.005, 2., 0.],
                profile: flat(0.5),
                error: 0.,
                cutting: true,
            },
            &mut budget(),
        )
        .unwrap();
    let mut request = patch(Floor::Quadratic {
        constant: 0.,
        linear: [0.; 2],
        square: [0.; 3],
        trim: &[],
    });
    request.domain.axes = [[0., 1., 0.], Z, x];
    request.domain.local = Bounds {
        min: [-1., -0.49, 0.],
        max: [1., 0.49, 0.],
    };
    let good = read(&stock, request);
    assert!(
        good.achieved && good.interval.unwrap().high <= 0.010,
        "{good:?}"
    );
    assert_eq!(good.unresolved_area_mm2, Some(0.));
    request.domain.local.max[1] = 0.51;
    let bad = read(&stock, request);
    assert!(bad.achieved && bad.interval.unwrap().low > 0.010, "{bad:?}");
    let material = bad.solid.unwrap();
    assert!(material.local[1] > 0.5 && material.local[1] <= 0.51);
    assert!(material.source.min[2] > 0.5 && material.source.min[0] > 0.010);
}

#[test]
fn oblique_grazing_chord_distinguishes_clearance_and_penetration() {
    // A horizontal bore. Along the measuring chord, squared radial
    // distance is b²+t². Move the nearest point off the midpoint too.
    let mut stock = blank([-4.; 3], [4.; 3]);
    let x = [1., 0., 0.];
    stock
        .push(
            Stroke {
                from: Pose {
                    tip: [-2., 0., 0.],
                    axis: x,
                },
                end: [1., 0., 0.],
                profile: flat(1.),
                cutting: true,
                error: 0.,
            },
            &mut budget(),
        )
        .unwrap();
    for shift in [0., 0.0071234] {
        for (b, all) in [
            (1., None),
            (1. - 1e-8, Some(false)),
            (1. + 1e-8, Some(true)),
        ] {
            let mut q = Request::region([-0.02 + shift, b, 0.], [0.02 + shift, b, 0.]);
            q.domain.axes = [[0., 0.6, 0.8], [0., -0.8, 0.6], x];
            q.metric = Metric::All;
            let mut limits = budget();
            let out = measure(Ok(&stock), q, &mut limits).unwrap();
            eprintln!(
                "GRAZE shift={shift} offset={b} all={:?} tiles={} stats={:?}",
                out.all,
                out.tiles,
                limits.stats()
            );
            assert_eq!(out.all, all, "{out:?}");
            assert_eq!(out.achieved, all.is_some());
            assert!(limits.stats().work < 100_000 && limits.stats().peak_bytes < 64 * 1024);
            if let Some(air) = out.air {
                assert!(air.local[0].powi(2) + b * b < 1.);
            }
            q.metric = Metric::Measure { width: 0.00001 };
            let gap = 2. * (1. - b * b).max(0.).sqrt();
            assert_contains(read(&stock, q), 0.04 - gap, 0.00001);
        }
    }
}

#[test]
fn segment_separation_must_cover_the_entire_stroke_and_noncutting_components() {
    let mut q = Request::region([-1., 0., 0.], [1., 0., 0.]);
    q.domain.axes = [[0.6, 0.8, 0.], [-0.8, 0.6, 0.], Z];
    q.metric = Metric::All;
    // Cross obliquely in the interior of both the query and the stroke.
    // Endpoints considered in isolation can all be clear.
    for cutting in [true, false] {
        let mut stock = blank([-4.; 3], [4.; 3]);
        stock
            .push(
                Stroke {
                    from: Pose {
                        tip: [-1.6, 1.2, -1.],
                        axis: Z,
                    },
                    end: [1.6, -1.2, -1.],
                    profile: flat(0.25),
                    error: 0.,
                    cutting,
                },
                &mut budget(),
            )
            .unwrap();
        let mut b = Budget::new(8192, 64 * 1024, &|| false);
        let out = measure(Ok(&stock), q, &mut b).unwrap();
        assert_eq!(out.all, cutting.then_some(false), "{out:?}");
        assert_eq!(out.air.is_some(), cutting);
    }
}

#[test]
fn cancel_during_grazing_refinement_releases_scratch_and_retry_matches_fresh() {
    let bore = || {
        let mut stock = blank([-3.; 3], [3.; 3]);
        pass(&mut stock, flat(1.), [0., 0., -2.], [0., 0., 1.]);
        stock
    };
    let stock = bore();
    let mut request = Request::region([-0.1, 1., 0.], [0.1, 1., 0.]);
    request.domain.axes = [[0.6, 0.8, 0.], [-0.8, 0.6, 0.], Z];
    request.metric = Metric::All;
    // Derive a checkpoint from the actual traversal, independently of
    // CPU speed and thread scheduling. The root alone uses no frontier.
    let calls = Cell::new(0usize);
    let checkpoint = Cell::new(usize::MAX);
    let stop = || {
        calls.set(calls.get() + 1);
        calls.get() >= checkpoint.get()
    };
    let fresh = measure(
        Ok(&bore()),
        request,
        &mut Budget::new(1 << 20, 1 << 20, &stop),
    )
    .unwrap();
    assert!(fresh.tiles > 10 && !fresh.achieved && fresh.solid.is_some());
    checkpoint.set(calls.get() / 2);
    calls.set(0);
    let mut interrupted = Budget::new(1 << 20, 1 << 20, &stop);
    assert_eq!(
        measure(Ok(&stock), request, &mut interrupted),
        Err(Stop::Canceled)
    );
    assert!(interrupted.stats().peak_bytes > size_of::<Measurement>());
    assert_eq!(interrupted.stats().bytes, 0);
    assert_eq!(read(&stock, request), fresh);
}
