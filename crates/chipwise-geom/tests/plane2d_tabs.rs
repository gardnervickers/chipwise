use chipwise_geom::Point2;
use chipwise_geom::plane2d::{
    Contour2, Plane2dError, Seg2, TabOptions, TabPlacement, TabShape, plan_tabs,
    tab_positions_on_path,
};
use proptest::prelude::*;
use std::f64::consts::PI;

const TOL: f64 = 1e-8;

fn circle(radius: f64, ccw: bool) -> Contour2 {
    let seam = Point2::X * radius;
    Contour2::new(
        vec![Seg2::Arc {
            from: seam,
            to: seam,
            center: Point2::ZERO,
            ccw,
        }],
        true,
        TOL,
    )
    .unwrap()
}

fn rectangle(width: f64, height: f64) -> Contour2 {
    Contour2::from_bulges(
        &[
            [0.0, 0.0, 0.0],
            [width, 0.0, 0.0],
            [width, height, 0.0],
            [0.0, height, 0.0],
        ],
        true,
        TOL,
    )
    .unwrap()
}

fn stadium(radius: f64, span: f64, reverse: bool) -> Contour2 {
    let a = Point2::new(0.0, -radius);
    let b = Point2::new(span, -radius);
    let c = Point2::new(span, radius);
    let d = Point2::new(0.0, radius);
    let contour = Contour2::new(
        vec![
            Seg2::Line { from: a, to: b },
            Seg2::Arc {
                from: b,
                to: c,
                center: Point2::new(span, 0.0),
                ccw: true,
            },
            Seg2::Line { from: c, to: d },
            Seg2::Arc {
                from: d,
                to: a,
                center: Point2::ZERO,
                ccw: true,
            },
        ],
        true,
        TOL,
    )
    .unwrap();
    if reverse { contour.reversed() } else { contour }
}

fn options(placement: TabPlacement, shape: TabShape) -> TabOptions {
    TabOptions {
        width_mm: 2.0,
        height_mm: 3.0,
        tool_radius_mm: 2.0,
        corner_clearance_mm: 0.0,
        seam_clearance_mm: 0.0,
        placement,
        shape,
    }
}

fn close(actual: f64, expected: f64) {
    assert!((actual - expected).abs() <= TOL, "{actual} != {expected}");
}

fn open_polyline(vertices: &[[f64; 3]]) -> Contour2 {
    Contour2::from_bulges(vertices, false, TOL).unwrap()
}

#[test]
fn open_line_tabs_use_midpoints_of_equal_intervals() {
    let path = open_polyline(&[[0.0, 0.0, 0.0], [18.0, 0.0, 0.0], [36.0, 0.0, 0.0]]);
    for path in [path.reversed(), path] {
        for placement in [TabPlacement::Count(3), TabPlacement::Spacing(11.0)] {
            let mut spec = options(placement, TabShape::Rectangle);
            spec.corner_clearance_mm = 10.0;
            spec.seam_clearance_mm = 2.0;
            let plan = plan_tabs(&path, &spec, TOL).unwrap();
            assert_eq!(plan.contour(), &path);
            assert_eq!(plan.seam_offset_mm(), 0.0);
            assert_eq!(plan.intervals().len(), 3);
            for (tab, at) in plan.intervals().iter().zip([6.0, 18.0, 30.0]) {
                close(tab.start_mm, at - 3.0);
                close(tab.end_mm, at + 3.0);
            }
        }
    }
}

#[test]
fn open_tabs_adapt_to_internal_corners_without_wrapping() {
    let path = open_polyline(&[[0.0, 0.0, 0.0], [5.0, 0.0, 0.0], [5.0, 40.0, 0.0]]);
    let mut spec = options(
        TabPlacement::Count(3),
        TabShape::Trapezoid { rise_per_mm: 1.0 },
    );
    spec.height_mm = 2.0;
    spec.seam_clearance_mm = 1.0;
    spec.corner_clearance_mm = 5.0;
    let plan = plan_tabs(&path, &spec, TOL).unwrap();
    assert_eq!(plan.intervals().len(), 3);
    assert!(plan.intervals()[0].start_mm - spec.height_mm >= 10.0);
    assert!(plan.intervals()[2].end_mm + spec.height_mm <= 44.0);
    for pair in plan.intervals().windows(2) {
        assert!(pair[1].start_mm - pair[0].end_mm > 2.0 * spec.height_mm);
    }
    let profile = plan.depth_profile(-3.0, -3.0).unwrap();
    for at in [0.0, 5.0, 45.0] {
        close(profile.depth_at(at), -3.0);
    }
    spec.placement = TabPlacement::Count(4);
    assert!(matches!(
        plan_tabs(&path, &spec, TOL),
        Err(Plane2dError::TabSite { .. })
    ));

    // The corner is 36.8 mm along the contour from this tab. Only
    // wrapping past the end to the start would put it within clearance.
    spec.shape = TabShape::Rectangle;
    spec.seam_clearance_mm = 0.0;
    spec.corner_clearance_mm = 6.0;
    spec.placement = TabPlacement::ArcLengths(vec![41.8]);
    let plan = plan_tabs(&path, &spec, TOL).unwrap();
    close(plan.intervals()[0].start_mm, 38.8);

    // The directions of the first and last segments also differ. They
    // must not impose an artificial corner at the start of the path.
    let path = open_polyline(&[[0.0, 0.0, 0.0], [30.0, 0.0, 0.0], [30.0, 15.0, 0.0]]);
    spec.placement = TabPlacement::Count(4);
    let plan = plan_tabs(&path, &spec, TOL).unwrap();
    close(plan.intervals()[0].start_mm, 2.625);
}

#[test]
fn open_arc_explicit_positions_preserve_the_path_in_both_directions() {
    let radial = |at: f64| Point2::new(at.cos(), at.sin());
    let arc = |radius| {
        Contour2::new(
            vec![Seg2::Arc {
                from: Point2::X * radius,
                to: Point2::Y * radius,
                center: Point2::ZERO,
                ccw: true,
            }],
            false,
            TOL,
        )
        .unwrap()
    };
    let boundary = arc(18.0);
    let path = arc(20.0);
    let xy = [radial(0.8) * 18.0];
    for (boundary, path, expected) in [
        (boundary.reversed(), path.reversed(), 10.0 * PI - 16.0),
        (boundary, path, 16.0),
    ] {
        let sites = tab_positions_on_path(&boundary, &path, &xy, 0.0, 2.0, TOL).unwrap();
        for placement in [
            TabPlacement::ArcLengths(sites),
            TabPlacement::Positions(vec![radial(0.8) * 20.0]),
        ] {
            let plan = plan_tabs(&path, &options(placement, TabShape::Triangle), TOL).unwrap();
            assert_eq!(plan.contour(), &path);
            assert_eq!(plan.seam_offset_mm(), 0.0);
            let [tab] = plan.intervals() else {
                panic!("expected one tab")
            };
            close(tab.start_mm, expected - 2.0);
            close(tab.end_mm, expected + 2.0);
            let profile = plan.depth_profile(-3.0, -3.0).unwrap();
            close(profile.depth_at(expected), 0.0);
            close(profile.depth_at(expected - 3.0), -3.0);
            close(profile.depth_at(expected + 3.0), -3.0);
            let pieces = path.split_at(&profile.breakpoints_mm(), TOL).unwrap();
            assert!(
                pieces
                    .iter()
                    .all(|piece| matches!(piece.segments(), [Seg2::Arc { .. }]))
            );
        }
    }
}

#[test]
fn open_explicit_tabs_reject_endpoints_clearance_overlap_and_invalid_picks() {
    let path = open_polyline(&[[0.0, 0.0, 0.0], [20.0, 0.0, 0.0], [20.0, 20.0, 0.0]]);
    for (placement, expected) in [
        (TabPlacement::ArcLengths(vec![0.0]), "endpoint"),
        (TabPlacement::ArcLengths(vec![40.0]), "endpoint"),
        (
            TabPlacement::Positions(vec![Point2::new(20.0, 20.0)]),
            "endpoint",
        ),
        (TabPlacement::ArcLengths(vec![6.5]), "endpoint"),
        (TabPlacement::ArcLengths(vec![33.5]), "endpoint"),
        (TabPlacement::ArcLengths(vec![40.1]), "outside"),
        (TabPlacement::ArcLengths(vec![13.5]), "corner"),
        (TabPlacement::ArcLengths(vec![26.5]), "corner"),
        (TabPlacement::ArcLengths(vec![9.0, 9.0]), "overlaps tab 1"),
        (
            TabPlacement::Positions(vec![Point2::new(8.0, 5.0)]),
            "too far",
        ),
    ] {
        let mut spec = options(placement, TabShape::Trapezoid { rise_per_mm: 1.0 });
        spec.seam_clearance_mm = 1.0;
        spec.corner_clearance_mm = 1.0;
        let error = plan_tabs(&path, &spec, TOL).unwrap_err();
        assert!(
            matches!(error, Plane2dError::TabSite { ref reason, .. } if reason.contains(expected)),
            "{error}"
        );
    }
    let error = plan_tabs(
        &path,
        &options(TabPlacement::ArcLengths(vec![40.0]), TabShape::Rectangle),
        TOL,
    )
    .unwrap_err();
    assert!(
        matches!(error, Plane2dError::TabSite { point: Some(point), .. } if point == Point2::new(20.0, 20.0))
    );
}

/// Where a count of automatic tabs lands, as the middle of each plateau.
fn tab_places(path: &Contour2, count: usize) -> Vec<Point2> {
    let plan = plan_tabs(
        path,
        &options(TabPlacement::Count(count), TabShape::Rectangle),
        TOL,
    )
    .unwrap();
    let mut places: Vec<Point2> = plan
        .intervals()
        .iter()
        .map(|tab| plan.contour().point_at((tab.start_mm + tab.end_mm) / 2.0))
        .collect();
    places.sort_by(|a, b| (a.x, a.y).partial_cmp(&(b.x, b.y)).unwrap());
    places
}

// Automatic tabs are counted from the middle of the longest straight side,
// so they land at the same places wherever the loop starts, and on an offset
// of the loop: four tabs on a rectangle sit in the middle of its sides.
#[test]
fn automatic_tabs_do_not_depend_on_where_the_loop_starts() {
    let loop_from = |vertices: &[[f64; 3]]| Contour2::from_bulges(vertices, true, TOL).unwrap();
    let sides = [
        Point2::new(0.0, 10.0),
        Point2::new(20.0, 0.0),
        Point2::new(20.0, 20.0),
        Point2::new(40.0, 10.0),
    ];
    for vertices in [
        // From a corner.
        vec![
            [0.0, 0.0, 0.0],
            [40.0, 0.0, 0.0],
            [40.0, 20.0, 0.0],
            [0.0, 20.0, 0.0],
        ],
        // From part-way along a long side, which the start splits in two.
        vec![
            [8.0, 0.0, 0.0],
            [40.0, 0.0, 0.0],
            [40.0, 20.0, 0.0],
            [0.0, 20.0, 0.0],
            [0.0, 0.0, 0.0],
        ],
        // From part-way up a short side.
        vec![
            [40.0, 4.0, 0.0],
            [40.0, 20.0, 0.0],
            [0.0, 20.0, 0.0],
            [0.0, 0.0, 0.0],
            [40.0, 0.0, 0.0],
        ],
    ] {
        let places = tab_places(&loop_from(&vertices), 4);
        assert_eq!(places.len(), 4);
        for (place, side) in places.iter().zip(sides) {
            assert!(place.distance(side) < 1e-6, "{vertices:?}: {places:?}");
        }
    }
    // A ring 3 mm outside the same rectangle keeps its tabs beside them.
    let ring = loop_from(&[
        [-3.0, -3.0, 0.0],
        [43.0, -3.0, 0.0],
        [43.0, 23.0, 0.0],
        [-3.0, 23.0, 0.0],
    ]);
    for (place, side) in tab_places(&ring, 4).iter().zip(sides) {
        assert!(
            (place.distance(side) - 3.0).abs() < 1e-6,
            "{place:?} {side:?}"
        );
    }
    // Three tabs are still counted from the lower long side.
    let three = tab_places(
        &loop_from(&[
            [0.0, 0.0, 0.0],
            [40.0, 0.0, 0.0],
            [40.0, 20.0, 0.0],
            [0.0, 20.0, 0.0],
        ]),
        3,
    );
    assert!(
        three
            .iter()
            .any(|place| place.distance(Point2::new(20.0, 0.0)) < 1e-6),
        "{three:?}"
    );
}

#[test]
fn triangular_tabs_preserve_the_apex_and_use_width_at_the_floor() {
    let path = rectangle(24.0, 12.0);
    for radius in [0.0, 2.0] {
        let mut spec = options(TabPlacement::ArcLengths(vec![12.0]), TabShape::Triangle);
        spec.width_mm = 6.0;
        spec.tool_radius_mm = radius;
        let plan = plan_tabs(&path, &spec, TOL).unwrap();
        let [interval] = plan.intervals() else {
            panic!("expected one tab");
        };
        close(interval.end_mm - interval.start_mm, 2.0 * radius);
        let profile = plan.depth_profile(-3.0, -3.0).unwrap();
        close(profile.depth_at(interval.start_mm - 3.0), -3.0);
        close(profile.depth_at(interval.start_mm - 1.5), -1.5);
        close(profile.depth_at(interval.start_mm), 0.0);
        close(profile.depth_at(interval.end_mm), 0.0);
        close(profile.depth_at(interval.end_mm + 1.5), -1.5);
        close(profile.depth_at(interval.end_mm + 3.0), -3.0);

        let shallow = plan.depth_profile(-3.0, -1.0).unwrap();
        close(plan.ramp_length_mm(1.0), 1.0);
        close(shallow.depth_at(interval.end_mm + 0.5), -0.5);
        close(shallow.depth_at(interval.end_mm + 1.0), -1.0);
    }
}

#[test]
fn holding_tabs_are_inactive_at_top_and_preserve_arc_plateaus() {
    let path = circle(10.0, true);
    for shape in [
        TabShape::Rectangle,
        TabShape::Trapezoid { rise_per_mm: 1.0 },
    ] {
        let plan = plan_tabs(&path, &options(TabPlacement::Count(4), shape), TOL).unwrap();
        let above = plan.depth_profile(2.0, 6.0).unwrap();
        let at_top = plan.depth_profile(2.0, 5.0).unwrap();
        assert_eq!(above.knots().len(), 2);
        assert_eq!(at_top.knots().len(), 2);
        for depth in [2.0, 4.0] {
            let profile = plan.depth_profile(2.0, depth).unwrap();
            assert_eq!(profile.knots().len(), 18);
            assert_eq!(profile.depth_at(0.0), depth);
            assert_eq!(profile.depth_at(path.length()), depth);
            for interval in plan.intervals() {
                close(interval.end_mm - interval.start_mm, 6.0);
                close(
                    profile.depth_at((interval.start_mm + interval.end_mm) / 2.0),
                    5.0,
                );
                if shape == TabShape::Rectangle {
                    assert_eq!(profile.depth_at(interval.start_mm), 5.0);
                    assert_eq!(profile.depth_at(interval.end_mm), depth);
                } else {
                    close(
                        profile.depth_at(interval.start_mm - (5.0 - depth) / 2.0),
                        (5.0 + depth) / 2.0,
                    );
                    close(
                        profile.depth_at(interval.end_mm + (5.0 - depth) / 2.0),
                        (5.0 + depth) / 2.0,
                    );
                }
            }
            let pieces = plan
                .contour()
                .split_at(&profile.breakpoints_mm(), TOL)
                .unwrap();
            assert!(pieces.iter().all(|piece| {
                !piece.is_closed() && matches!(piece.segments(), [Seg2::Arc { .. }])
            }));
            close(pieces.iter().map(Contour2::length).sum(), path.length());
        }
    }
}

#[test]
fn explicit_part_positions_are_preserved_with_either_traversal_across_a_seam() {
    for ccw in [true, false] {
        let part = circle(8.0, ccw);
        let path = circle(10.0, ccw);
        let xy = [Point2::X * 8.0, Point2::NEG_X * 8.0];
        let sites = tab_positions_on_path(&part, &path, &xy, 1.0, 2.0, TOL).unwrap();
        let options = options(TabPlacement::ArcLengths(sites), TabShape::Rectangle);
        let plan = plan_tabs(&path, &options, TOL).unwrap();
        assert_ne!(plan.seam_offset_mm(), 0.0);
        close(plan.contour().signed_area(), path.signed_area());
        close(plan.contour().length(), path.length());
        let centers: Vec<_> = plan
            .intervals()
            .iter()
            .map(|i| plan.contour().point_at((i.start_mm + i.end_mm) / 2.0))
            .collect();
        for position in xy {
            assert!(centers.iter().any(|p| p.distance(position * 1.25) < TOL));
        }
        assert!(tab_positions_on_path(&part, &path, &[Point2::ZERO], 1.0, 2.0, TOL).is_err());
        assert!(tab_positions_on_path(&part, &path, &xy, 1.0, 1.0, TOL).is_err());
    }
}

#[test]
fn rejects_tabs_overlapping_a_corner_each_other_or_an_unreachable_site() {
    let contour = rectangle(20.0, 10.0);
    for placement in [
        TabPlacement::ArcLengths(vec![20.0]),
        TabPlacement::ArcLengths(vec![10.0, 10.0]),
        TabPlacement::Positions(vec![Point2::new(10.0, 4.0)]),
        TabPlacement::Count(20),
        TabPlacement::Spacing(0.0),
    ] {
        assert!(plan_tabs(&contour, &options(placement, TabShape::Rectangle), TOL).is_err());
    }
    let overlap = options(
        TabPlacement::ArcLengths(vec![11.0, 10.0]),
        TabShape::Rectangle,
    );
    let error = plan_tabs(&contour, &overlap, TOL).unwrap_err();
    assert!(
        matches!(error, Plane2dError::TabSite { number: 1, point: Some(point), reason }
        if point == Point2::new(11.0, 0.0) && reason.contains("overlaps tab 2"))
    );
    let circle = circle(10.0, true);
    let spacing = circle.length() / 4.0;
    let sites = plan_tabs(
        &circle,
        &options(TabPlacement::Spacing(spacing), TabShape::Rectangle),
        TOL,
    )
    .unwrap();
    assert_eq!(sites.intervals().len(), 4);
    for pair in sites.intervals().windows(2) {
        close(pair[1].start_mm - pair[0].start_mm, spacing);
    }
}

#[test]
fn exact_joint_splits_and_circle_subdivision_do_not_change_arc_branch() {
    let path = stadium(2.0, 10.0, false);
    let cuts = [10.0, 10.0 + 2.0 * PI, 20.0 + 2.0 * PI];
    let pieces = path.split_at(&cuts, 0.0).unwrap();
    assert_eq!(pieces.len(), path.segments().len());
    for (piece, segment) in pieces.iter().zip(path.segments()) {
        assert_eq!(piece.segments(), &[*segment]);
    }
    assert_eq!(path.sub_contour(0.0, path.length(), TOL).unwrap(), path);
    assert!(path.split_at(&[10.0, 10.0], TOL).is_err());
    assert!(path.split_at(&[path.length()], TOL).is_err());
    assert!(path.sub_contour(-1.0, 1.0, TOL).is_err());

    let arc = circle(2.0, false).segments()[0];
    let piece = arc.subsegment(0.1, 0.85, 0.0).unwrap();
    close(piece.sweep(), -1.5 * PI);
    assert_eq!(piece.from(), arc.point_at(0.1));
    assert_eq!(piece.to(), arc.point_at(0.85));
}

#[test]
fn split_retains_input_join_approximation() {
    let path = Contour2::new(
        vec![
            Seg2::Line {
                from: Point2::ZERO,
                to: Point2::X,
            },
            Seg2::Line {
                from: Point2::new(1.01, 0.0),
                to: Point2::new(2.0, 0.0),
            },
        ],
        false,
        0.02,
    )
    .unwrap();
    assert!(path.approximation().normalization_error_mm > 0.0);
    for piece in path.split_at(&[0.75, 1.5], TOL).unwrap() {
        assert_eq!(piece.approximation(), path.approximation());
    }
}

proptest! {
    #[test]
    fn splitting_a_tabbed_curve_preserves_traversal_and_tab_width(
        radius in 8.0_f64..50.0,
        span in 8.0_f64..100.0,
        reverse in any::<bool>(),
        count in 1_usize..7,
        width in 0.2_f64..2.0,
        tool_radius in 0.2_f64..2.0,
        height in 0.1_f64..1.5,
    ) {
        let path = stadium(radius, span, reverse);
        let mut spec = options(TabPlacement::Count(count), TabShape::Trapezoid { rise_per_mm: 1.0 });
        spec.width_mm = width;
        spec.tool_radius_mm = tool_radius;
        spec.height_mm = height;
        spec.seam_clearance_mm = 0.25;
        let plan = plan_tabs(&path, &spec, TOL).unwrap();
        prop_assert_eq!(plan.intervals().len(), count);
        let mut previous = 0.25 - height;
        for interval in plan.intervals() {
            prop_assert!(interval.start_mm - height - previous >= 0.0);
            prop_assert!((interval.end_mm - interval.start_mm - width - 2.0 * tool_radius).abs() < TOL);
            previous = interval.end_mm + height;
        }
        prop_assert!(previous <= path.length() - 0.25);
        prop_assert!(plan.intervals()[0].start_mm - height >= 0.25);

        let profile = plan.depth_profile(0.0, 0.0).unwrap();
        let cuts = profile.breakpoints_mm();
        let pieces = plan.contour().split_at(&cuts, TOL).unwrap();
        let mut cumulative = 0.0;
        for piece in pieces {
            for segment in piece.segments() {
                let length = segment.length();
                for fraction in [0.0, 0.25, 0.5, 0.75, 1.0] {
                    let distance = segment.point_at(fraction)
                        .distance(path.point_at(cumulative + length * fraction));
                    prop_assert!(distance < TOL, "curve deviation {distance}");
                }
                prop_assert!(segment.tangent_at(0.5).unwrap().get().distance(
                    path.tangent_at(cumulative + length / 2.0).unwrap().get()) < TOL);
                cumulative += length;
            }
        }
        prop_assert!((cumulative - path.length()).abs() < TOL);
    }

    #[test]
    fn automatic_centers_clear_corners_after_reserving_the_longest_ramp(
        width in 11.0_f64..100.0,
        height in 11.0_f64..100.0,
        clearance in 0.1_f64..0.8,
        count in 1_usize..=4,
    ) {
        let path = rectangle(width, height);
        let mut spec = options(TabPlacement::Count(count), TabShape::Trapezoid { rise_per_mm: 1.0 });
        spec.height_mm = 1.0;
        spec.corner_clearance_mm = clearance;
        spec.seam_clearance_mm = clearance;
        let plan = plan_tabs(&path, &spec, TOL).unwrap();
        let profile = plan.depth_profile(0.0, 0.0).unwrap();
        prop_assert_eq!(plan.intervals().len(), count);
        for interval in plan.intervals() {
            let a = interval.start_mm - spec.height_mm;
            let b = interval.end_mm + spec.height_mm;
            for joint in [0.0, width, width + height, 2.0 * width + height, path.length()] {
                prop_assert!(joint <= a - clearance || joint >= b + clearance);
                prop_assert_eq!(profile.depth_at(joint), 0.0);
            }
        }
    }
}
