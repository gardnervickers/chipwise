use chipwise_camcheck::ToolDefinition;
use chipwise_camcore::{
    chart::{Chart, CylinderChart, PlaneChart},
    pattern::ChartPath,
    pipeline::CancellationToken,
};
use chipwise_geom::{Rigid, Unit3, Vec3, glam::DQuat, tolerance::ToleranceBudget};
use chipwise_toolpath::{MoveKind, OpId};
use chipwise_tools::{Geometry, Tool, ToolKind};

use super::*;

fn rectangle(x: f64) -> Boundary {
    Boundary {
        contour: Contour2::from_bulges(
            &[
                [x, 0.0, 0.0],
                [x + 6.0, 0.0, 0.0],
                [x + 6.0, 4.0, 0.0],
                [x, 4.0, 0.0],
            ],
            true,
            0.0,
        )
        .unwrap(),
        side: Side::Outside,
    }
}

fn profile(boundaries: Vec<Boundary>) -> Contour {
    Contour {
        boundaries,
        top: 0.0,
        floor: -1.0,
        stepdown: 0.6,
        radial_stock: 0.1,
        direction: Direction::Climb,
        finishing: None,
        spring_pass: false,
        tabs: None,
        ordering: Ordering::ByLoop,
        compensation: Compensation::Computer,
        overlap: 0.0,
    }
}

fn prepare(profile: &Contour) -> Result<PreparedContour, PlanError> {
    prepare_on(
        profile,
        &PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap()),
    )
}

fn prepare_on(profile: &Contour, chart: &dyn Chart) -> Result<PreparedContour, PlanError> {
    with_context(profile, chart, |ctx| profile.prepare(ctx))
}

fn with_context<T>(
    profile: &Contour,
    chart: &dyn Chart,
    run: impl FnOnce(&PatternCtx<'_>) -> T,
) -> T {
    let assembly = ToolDefinition {
        definition: Tool {
            id: "flat".into(),
            kind: ToolKind::FlatEndmill,
            geometry: Geometry {
                diameter: Some(0.5),
                flute_length: Some(2.0),
                shank_diameter: Some(0.5),
                ..Geometry::default()
            },
            stickout: Some(3.0),
            ..Tool::default()
        },
        holder: None,
        tool_number: 1,
    }
    .assembly()
    .unwrap();
    run(&PatternCtx {
        chart,
        op: &OpId("profile".into()),
        region: None,
        stock: None,
        cutter: assembly.cutter(),
        tolerance: &ToleranceBudget::finishing(),
        depth: profile.floor,
        cancellation: &CancellationToken::default(),
    })
}

fn chart_path(pass: &Pass) -> &ChartPath {
    let Pass::Chart { path, .. } = pass else {
        panic!("expected chart pass");
    };
    path
}

#[test]
fn finishing_reserves_radial_stock_and_spring_repeats_the_final_pass() {
    let mut profile = profile(vec![rectangle(0.0), rectangle(10.0)]);
    profile.finishing = Some(Finishing {
        count: 2,
        stepover: 0.2,
    });
    profile.spring_pass = true;
    for ordering in [Ordering::ByLoop, Ordering::ByDepth] {
        profile.ordering = ordering;
        let prepared = prepare(&profile).unwrap();
        assert!(prepared.notes.is_empty());
        assert_eq!(prepared.passes.len(), 10);
        for (id, pass) in prepared.passes.iter().enumerate() {
            assert_eq!(pass.info().id, id as u32);
            let (boundary, level) = match ordering {
                Ordering::ByLoop => (id / 5, id % 5),
                Ordering::ByDepth => (id % 2, id / 2),
            };
            assert_eq!(pass.info().depth, if level == 0 { -0.5 } else { -1.0 });
            let radial = [0.75, 0.75, 0.55, 0.35, 0.35][level];
            let path = chart_path(pass);
            let contour = Contour2::new(path.segments.clone(), true, 1e-8).unwrap();
            assert!(!contour.is_ccw());
            assert!((contour.bounds().min.x - (10.0 * boundary as f64 - radial)).abs() < 1e-9);
        }
        let (finish, spring) = match ordering {
            Ordering::ByLoop => (3, 4),
            Ordering::ByDepth => (6, 8),
        };
        assert_eq!(
            chart_path(&prepared.passes[finish]),
            chart_path(&prepared.passes[spring])
        );
    }
}

#[test]
fn full_and_partial_collapse_have_a_location_or_a_note() {
    let small = Region2::circle(Point2::new(10.0, 0.0), 0.1).unwrap();
    let inside = Boundary {
        contour: small.components()[0].outer.clone(),
        side: Side::Inside,
    };
    let profile_with_collapse = profile(vec![inside.clone(), rectangle(0.0)]);
    let prepared = prepare(&profile_with_collapse).unwrap();
    assert_eq!(prepared.passes.len(), 2);
    assert_eq!(prepared.notes.len(), 2);
    assert!(
        prepared
            .notes
            .iter()
            .all(|note| note.boundary == 0 && note.chains == 0)
    );
    let cases = [profile_with_collapse, {
        // The final 0.35 mm offset fits this circle, but the initial
        // 0.55 mm offset to reserve the finishing stock does not.
        let circle = Region2::circle(Point2::new(10.0, 0.0), 0.45).unwrap();
        let mut contour = profile(vec![Boundary {
            contour: circle.components()[0].outer.clone(),
            side: Side::Inside,
        }]);
        contour.finishing = Some(Finishing {
            count: 1,
            stepover: 0.2,
        });
        assert_eq!(prepare(&contour).unwrap().passes.len(), 1);
        contour
    }];
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    for contour in cases {
        let stock = contour.from_stock(StockCutting {
            finish_stepover: 0.2,
            rough_stepover: 0.2,
            rough_stepdown: 0.5,
            rough_feed: 50.0,
            slot_stepdown: 0.1,
            slot_feed: 25.0,
        });
        with_context(&contour, &chart, |ctx| {
            for pattern in [&contour as &dyn Pattern, &stock] {
                let error = pattern.generate(ctx).unwrap_err();
                assert_eq!(error.kind, PlanErrorKind::CutterTooLarge);
                assert_eq!(error.location.unwrap().z, -0.5);
            }
        });
    }
    let error = prepare(&profile(vec![inside])).unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::CutterTooLarge);
    assert_eq!(error.location.unwrap().z, -1.0);
}

#[test]
fn rectangular_tabs_raise_only_levels_below_the_tab_top_and_skip_the_spring_pass() {
    let mut profile = profile(vec![rectangle(0.0)]);
    profile.tabs = Some(Tabs {
        placement: TabPlacement::Positions(vec![Point2::new(3.0, 0.0)]),
        shape: TabShape::Rectangle,
        width: 0.8,
        height: 0.3,
        corner_clearance: 0.1,
        seam_clearance: 0.0,
        on_finishing: false,
    });
    profile.spring_pass = true;
    let prepared = prepare(&profile).unwrap();
    let shallow = chart_path(&prepared.passes[0]);
    let tabbed = chart_path(&prepared.passes[1]);
    let spring = chart_path(&prepared.passes[2]);
    assert!(shallow.depths.is_none());
    assert!(spring.depths.is_none());
    let depths = tabbed.depths.as_ref().unwrap();
    let intents = tabbed.intent.as_ref().unwrap();
    assert_eq!(
        depths.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        -0.7
    );
    let ramps = tabbed
        .segments
        .iter()
        .zip(intents)
        .filter(|(_, intent)| intent.kind == Some(MoveKind::Ramp))
        .map(|(segment, _)| segment.length())
        .collect::<Vec<_>>();
    assert_eq!(ramps.len(), 2);
    assert!(ramps.iter().all(|length| *length < 0.001));
}

#[test]
fn triangular_tabs_put_width_and_height_into_contour_ramps() {
    let mut profile = profile(vec![rectangle(0.0)]);
    profile.tabs = Some(Tabs {
        placement: TabPlacement::Positions(vec![Point2::new(3.0, 0.0)]),
        shape: TabShape::Triangle,
        width: 0.8,
        height: 0.3,
        corner_clearance: 0.1,
        seam_clearance: 0.0,
        on_finishing: false,
    });
    let prepared = prepare(&profile).unwrap();
    let tabbed = chart_path(&prepared.passes[1]);
    let depths = tabbed.depths.as_ref().unwrap();
    let intents = tabbed.intent.as_ref().unwrap();
    let ramps: Vec<_> = tabbed
        .segments
        .iter()
        .zip(intents)
        .enumerate()
        .filter(|(_, (_, intent))| intent.kind == Some(MoveKind::Ramp))
        .map(|(i, (segment, _))| (segment.length(), depths[i], depths[i + 1]))
        .collect();
    assert_eq!(ramps.len(), 2);
    for (length, _, _) in &ramps {
        assert!((length - 0.4).abs() < 1e-8, "{ramps:?}");
    }
    assert_eq!((ramps[0].1, ramps[0].2), (-1.0, -0.7));
    assert_eq!((ramps[1].1, ramps[1].2), (-0.7, -1.0));
}

#[test]
fn split_offset_retains_the_reachable_rings() {
    let mut profile = profile(vec![Boundary {
        contour: Contour2::from_bulges(
            &[
                [0.0, 0.0, 0.0],
                [3.0, 0.0, 0.0],
                [3.0, 1.25, 0.0],
                [5.0, 1.25, 0.0],
                [5.0, 0.0, 0.0],
                [8.0, 0.0, 0.0],
                [8.0, 3.0, 0.0],
                [5.0, 3.0, 0.0],
                [5.0, 1.75, 0.0],
                [3.0, 1.75, 0.0],
                [3.0, 3.0, 0.0],
                [0.0, 3.0, 0.0],
            ],
            true,
            0.0,
        )
        .unwrap(),
        side: Side::Inside,
    }]);
    profile.stepdown = 1.0;
    let prepared = prepare(&profile).unwrap();
    assert_eq!(
        prepared.notes,
        [OffsetNote {
            boundary: 0,
            depth: -1.0,
            chains: 2
        }]
    );
    assert_eq!(prepared.passes.len(), 2);
}

#[test]
fn cylinder_offsets_use_the_metric_of_each_radial_level() {
    let boundary = Boundary {
        contour: Contour2::from_bulges(&[[0.0, 1.0, 0.0], [4.0, 1.0, 0.0]], false, 0.0).unwrap(),
        side: Side::Outside,
    };
    let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, 10.0, Unit3::Z).unwrap();
    let mut profile = profile(vec![boundary]);
    profile.floor = -2.0;
    profile.stepdown = 1.0;
    let prepared = prepare_on(&profile, &chart).unwrap();
    for pass in prepared.passes {
        let depth = pass.info().depth;
        let segment = chart_path(&pass).segments[0];
        let stretch = (10.0 + depth) / 10.0;
        let distance = (1.0 - segment.from().y) * stretch;
        assert!((distance - 0.35).abs() < 1e-10, "{depth} mm: {distance}");
    }
}

#[test]
fn closed_boundary_starts_half_way_along_its_longest_straight_edge() {
    let corners = [
        [0.0, 0.0, 0.0],
        [8.0, 0.0, 0.0],
        [8.0, 3.0, 0.0],
        [0.0, 3.0, 0.0],
    ];
    let closed = Boundary {
        contour: Contour2::from_bulges(&corners, true, 0.0).unwrap(),
        side: Side::Outside,
    };
    let moved = closed
        .clone()
        .with_start_on_longest_edge(0.5, 1e-6)
        .unwrap();
    let start = moved.contour.segments()[0].from();
    // Of the two 8 mm edges the later one is taken, so the choice is stable.
    assert_eq!(start, Point2::new(4.0, 3.0));
    assert!((moved.contour.length() - closed.contour.length()).abs() < 1e-12);
    assert_eq!(moved.contour.is_ccw(), closed.contour.is_ccw());

    let open = Boundary {
        contour: Contour2::from_bulges(&corners, false, 0.0).unwrap(),
        side: Side::Outside,
    };
    assert_eq!(
        open.clone().with_start_on_longest_edge(0.5, 1e-6).unwrap(),
        open
    );
}

#[test]
fn open_boundary_runs_on_past_each_end_along_its_tangent() {
    // A 6 mm line east, then a quarter turn north of radius 2.
    let bulge = 2.0_f64.sqrt() - 1.0;
    let chain = [[0.0, 0.0, 0.0], [6.0, 0.0, bulge], [8.0, 2.0, 0.0]];
    let open = Boundary {
        contour: Contour2::from_bulges(&chain, false, 1e-9).unwrap(),
        side: Side::Outside,
    };
    let extended = open.clone().extended(1.5, 2.5, 1e-9).unwrap();
    let segments = extended.contour.segments();
    assert_eq!(segments.len(), 4);
    // West of the start, and north of the end where the arc leaves it.
    let start = segments[0].from();
    let end = segments[3].to();
    assert!(
        (start - Point2::new(-1.5, 0.0)).length() < 1e-9,
        "{start:?}"
    );
    assert!((end - Point2::new(8.0, 4.5)).length() < 1e-9, "{end:?}");
    assert!((extended.contour.length() - open.contour.length() - 4.0).abs() < 1e-9);
    // One end alone, and none.
    let only_end = open.clone().extended(0.0, 2.5, 1e-9).unwrap();
    assert_eq!(only_end.contour.segments()[0], open.contour.segments()[0]);
    assert_eq!(only_end.contour.segments().len(), 3);
    assert_eq!(open.clone().extended(0.0, 0.0, 1e-9).unwrap(), open);

    // A loop has no ends to extend.
    let corners = [
        [0.0, 0.0, 0.0],
        [8.0, 0.0, 0.0],
        [8.0, 3.0, 0.0],
        [0.0, 3.0, 0.0],
    ];
    let closed = Boundary {
        contour: Contour2::from_bulges(&corners, true, 0.0).unwrap(),
        side: Side::Outside,
    };
    assert_eq!(closed.clone().extended(1.5, 2.5, 1e-9).unwrap(), closed);
}

#[test]
fn closed_pass_on_the_final_wall_cuts_past_its_start_by_the_overlap() {
    let mut contour = profile(vec![rectangle(0.0)]);
    let closed = prepare(&contour).unwrap();
    contour.overlap = 0.3;
    let lapped = prepare(&contour).unwrap();
    assert_eq!(closed.passes.len(), lapped.passes.len());
    for (closed, lapped) in closed.passes.iter().zip(&lapped.passes) {
        let (closed, lapped) = (chart_path(closed), chart_path(lapped));
        let length = |path: &ChartPath| path.segments.iter().map(|s| s.length()).sum::<f64>();
        assert!((length(lapped) - length(closed) - 0.3).abs() < 1e-9);
        // The overlap retraces the start of the loop.
        let first = closed.segments[0];
        let last = lapped.segments[lapped.segments.len() - 1];
        assert_eq!(last.from(), first.from());
        assert!(last.to().distance(first.point_at(0.3 / first.length())) < 1e-9);
    }
}

#[test]
fn independent_end_travel_stays_on_its_guide_across_reversals_without_tabs() {
    let line = |y| Boundary {
        contour: Contour2::from_bulges(&[[0., y, 0.], [10., y, 0.]], false, 0.).unwrap(),
        side: Side::Outside,
    };
    let mut cut = profile(vec![line(0.), line(5.)]);
    cut.direction = Direction::BothWays { climb_first: true };
    let bounds = Aabb2 {
        min: Point2::splat(-10.),
        max: Point2::splat(20.),
    };
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    with_context(&cut, &chart, |ctx| {
        let run = |pairs| cut.with_boundary_travel(pairs, bounds, 0.).generate(ctx);
        let first = TangentExtensions { start: 3., end: 0. };
        let second = TangentExtensions {
            start: 0.5,
            end: 7.,
        };
        let passes = run(vec![first, second]).unwrap();
        assert_eq!(passes.len(), 4);
        for (pair, expected) in passes.chunks_exact(2).zip([[-3., 10.], [-0.5, 17.]]) {
            let endpoints = |pass| {
                let path = chart_path(pass);
                [
                    path.segments[0].from().x,
                    path.segments.last().unwrap().to().x,
                ]
            };
            let mut ends = endpoints(&pair[0]);
            assert_eq!(ends, [endpoints(&pair[1])[1], endpoints(&pair[1])[0]]);
            ends.sort_by(f64::total_cmp);
            assert_eq!(ends, expected);
        }
        assert!(run(vec![first]).is_err());
        for start in [-0.1, f64::NAN, f64::INFINITY] {
            assert!(run(vec![first, TangentExtensions { start, ..second }]).is_err());
        }
    });
}

#[test]
fn stock_exit_extends_the_compensated_tangent_at_each_depth() {
    // A slanted wall crosses the bottom of a translated blank. The
    // offset on its left moves the cutter centre back inside the blank.
    let contour = Contour2::from_bulges(&[[11., 2., 0.], [17., 10., 0.]], false, 0.).unwrap();
    let mut cut = profile(vec![Boundary {
        contour,
        side: Side::Inside,
    }]);
    cut.direction = Direction::BothWays { climb_first: true };
    let bounds = Aabb2 {
        min: Point2::new(5., 2.),
        max: Point2::new(30., 10.),
    };
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    with_context(&cut, &chart, |ctx| {
        let passes = cut.beyond_stock(bounds, 4.).generate(ctx).unwrap();
        assert_eq!(passes.len(), 2);
        for (index, pass) in passes.iter().enumerate() {
            let Pass::Chart { path, .. } = pass else {
                panic!()
            };
            let mut ends = [path.segments[0].from(), path.segments.last().unwrap().to()];
            if index == 1 {
                ends.reverse();
            }
            for (end, y) in ends.into_iter().zip([-2., 14.]) {
                assert!((end.y - y).abs() < 1e-8, "{end:?}");
                let wall_distance = -0.8 * (end.x - 11.) + 0.6 * (end.y - 2.);
                assert!((wall_distance - 0.35).abs() < 1e-8);
            }
        }
    });
    assert_eq!(exit_distance(bounds, Point2::new(31., 7.), Point2::X), 0.);
    assert_eq!(exit_distance(bounds, Point2::new(8., 7.), -Point2::X), 3.);
}

fn open_profile_tabs(placement: TabPlacement) -> Tabs {
    Tabs {
        placement,
        shape: TabShape::Trapezoid { rise_per_mm: 4.0 },
        width: 1.0,
        height: 0.8,
        corner_clearance: 0.5,
        seam_clearance: 0.3,
        on_finishing: true,
    }
}

fn tab_plateaus(pass: &Pass, top: f64) -> Vec<Seg2> {
    let path = chart_path(pass);
    let depths = path.depths.as_ref().unwrap();
    assert!((depths[0] - pass.info().depth).abs() < 1e-9);
    assert!((depths[depths.len() - 1] - pass.info().depth).abs() < 1e-9);
    path.segments
        .iter()
        .copied()
        .zip(depths.windows(2))
        .filter(|(_, z)| z.iter().all(|depth| (depth - top).abs() < 1e-9))
        .map(|(segment, _)| segment)
        .collect()
}

#[test]
fn open_tab_sites_survive_offset_finishing_reversal_and_stock_exit() {
    let boundary = Boundary {
        contour: Contour2::from_bulges(&[[0., 0., 0.], [11., 0., 0.], [11., 12., 0.]], false, 0.)
            .unwrap(),
        side: Side::Outside,
    };
    let mut cut = profile(vec![boundary.clone()]);
    cut.tabs = Some(open_profile_tabs(TabPlacement::Count(3)));
    cut.direction = Direction::BothWays { climb_first: true };
    cut.finishing = Some(Finishing {
        count: 2,
        stepover: 0.2,
    });
    cut.spring_pass = true;
    let bounds = Aabb2 {
        min: Point2::new(-2., -2.),
        max: Point2::new(14., 15.),
    };
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    let expected = |cut: &Contour| {
        with_context(cut, &chart, |ctx| {
            let passes = cut
                .with_open_travel(6., 2., bounds, 1.)
                .generate(ctx)
                .unwrap();
            let mut starts = Vec::new();
            for pass in &passes {
                let mut sites = tab_plateaus(pass, -0.2)
                    .iter()
                    .map(|plateau| {
                        assert!((plateau.length() - 1.5).abs() < 1e-7, "{plateau:?}");
                        cut.boundaries[0]
                            .contour
                            .closest_point(plateau.point_at(0.5))
                    })
                    .collect::<Vec<_>>();
                sites.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
                assert_eq!(sites.len(), 3);
                starts.push(sites);
            }
            assert_eq!(passes.len(), 5);
            for sites in &starts[1..] {
                for (a, b) in sites.iter().zip(&starts[0]) {
                    assert!(a.distance(*b) < 1e-7, "{a:?} and {b:?}");
                }
            }
            (passes, starts.remove(0))
        })
    };
    let (forward, sites) = expected(&cut);
    for (index, pass) in forward.iter().enumerate() {
        let path = chart_path(pass);
        let mut ends = [path.segments[0].from(), path.segments.last().unwrap().to()];
        assert_eq!(ends[0].x < ends[1].x, index % 2 == 1);
        ends.sort_by(|a, b| a.x.total_cmp(&b.x));
        assert!((ends[0].x + 6.).abs() < 1e-8, "{ends:?}");
        assert!((ends[1].y - 16.).abs() < 1e-8, "{ends:?}");
    }
    cut.boundaries[0] = Boundary {
        contour: boundary.contour.reversed(),
        side: Side::Inside,
    };
    let (_, reverse_sites) = expected(&cut);
    for (a, b) in sites.iter().zip(reverse_sites) {
        assert!(a.distance(b) < 1e-7, "{a:?} and {b:?}");
    }
}

#[test]
fn on_center_open_tabs_keep_manual_sites_when_travel_reverses() {
    let boundary = Boundary {
        contour: Contour2::from_bulges(&[[2., 3., 0.], [9., 3., 0.]], false, 0.).unwrap(),
        side: Side::On,
    };
    let mut cut = profile(vec![boundary]);
    cut.radial_stock = 0.0;
    cut.direction = Direction::BothWays { climb_first: true };
    for placement in [
        TabPlacement::Positions(vec![Point2::new(4., 3.)]),
        TabPlacement::ArcLengths(vec![2.]),
    ] {
        cut.tabs = Some(open_profile_tabs(placement));
        let prepared = prepare(&cut).unwrap();
        for pass in &prepared.passes {
            let plateau = tab_plateaus(pass, -0.2);
            assert_eq!(plateau.len(), 1);
            assert!(plateau[0].point_at(0.5).distance(Point2::new(4., 3.)) < 1e-8);
            assert!((plateau[0].length() - 1.5).abs() < 1e-8);
        }
    }
}

#[test]
fn open_tabs_refuse_insufficient_wall_and_stock_even_with_long_travel() {
    let boundary = |end| Boundary {
        contour: Contour2::from_bulges(&[[0., 0., 0.], [end, 0., 0.]], false, 0.).unwrap(),
        side: Side::On,
    };
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    let bounds = Aabb2 {
        min: Point2::new(-1., -1.),
        max: Point2::new(4.2, 1.),
    };
    for (end, placement) in [
        (1., TabPlacement::Count(1)),
        (8., TabPlacement::Positions(vec![Point2::new(-3., 0.)])),
        (8., TabPlacement::Positions(vec![Point2::new(4., 0.)])),
    ] {
        let mut cut = profile(vec![boundary(end)]);
        cut.radial_stock = 0.;
        cut.tabs = Some(open_profile_tabs(placement));
        let error = with_context(&cut, &chart, |ctx| {
            cut.with_open_travel(6., 8., bounds, 1.)
                .generate(ctx)
                .unwrap_err()
        });
        assert_eq!(error.kind, PlanErrorKind::HoldingTabPlacement);
    }
}

#[test]
fn part_frame_tabs_match_on_reseamed_opposing_closed_guides() {
    let vertices = [
        [0., 0., 0.],
        [22., 0., 0.],
        [22., 6., 0.],
        [13., 6., 0.],
        [13., 15., 0.],
        [0., 15., 0.],
    ];
    let sites_on_side = |opposed, nominal: &Tabs| {
        let vertices = vertices.map(|[x, y, bulge]| {
            if opposed {
                [x, -y, -bulge]
            } else {
                [x, y, bulge]
            }
        });
        let contour = Contour2::from_bulges(&vertices, true, 0.).unwrap();
        let boundary = Boundary {
            contour: if opposed { contour.reversed() } else { contour },
            side: Side::Outside,
        }
        .with_start_near(
            if opposed {
                Point2::new(9., 0.)
            } else {
                Point2::new(4., 15.)
            },
            1e-8,
        )
        .unwrap();
        let mut cut = profile(vec![boundary]);
        cut.finishing = Some(Finishing {
            count: 2,
            stepover: 0.3,
        });
        cut.spring_pass = true;
        cut.tabs = Some(nominal.clone());
        if opposed {
            cut.floor -= 0.2;
            cut.stepdown = 0.7;
            cut.tabs.as_mut().unwrap().height += 0.2;
        }
        let rotation = if opposed {
            DQuat::from_rotation_x(std::f64::consts::PI)
        } else {
            DQuat::IDENTITY
        };
        let chart =
            PlaneChart::new(Rigid::from_rotation_translation(rotation, Vec3::ZERO).unwrap());
        with_context(&cut, &chart, |ctx| {
            let passes = cut.with_part_frame_tabs(nominal).generate(ctx)?;
            assert_eq!(passes.len(), 5);
            let mut reference: Option<Vec<Point2>> = None;
            for pass in &passes {
                let mut groups: Vec<Vec<Seg2>> = Vec::new();
                for plateau in tab_plateaus(pass, -0.2) {
                    if let Some(group) = groups.last_mut()
                        && group.last().unwrap().to() == plateau.from()
                    {
                        group.push(plateau);
                    } else {
                        groups.push(vec![plateau]);
                    }
                }
                let mut sites = groups
                    .into_iter()
                    .map(|segments| {
                        let plateau = Contour2::new(segments, false, 1e-8).unwrap();
                        assert!((plateau.length() - 1.5).abs() < 1e-8);
                        let xy = cut.boundaries[0]
                            .contour
                            .closest_point(plateau.point_at(plateau.length() / 2.0));
                        ctx.chart.lift(xy, 0.).unwrap().point.truncate()
                    })
                    .collect::<Vec<_>>();
                sites.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
                assert_eq!(sites.len(), 5);
                if let Some(reference) = &reference {
                    for (a, b) in sites.iter().zip(reference) {
                        assert!(a.distance(*b) < 1e-7, "{a:?} and {b:?}");
                    }
                } else {
                    reference = Some(sites);
                }
            }
            Ok::<_, PlanError>(reference.unwrap())
        })
    };
    for placement in [TabPlacement::Count(5), TabPlacement::Spacing(14.8)] {
        let nominal = open_profile_tabs(placement);
        let top = sites_on_side(false, &nominal).unwrap();
        let bottom = sites_on_side(true, &nominal).unwrap();
        for (a, b) in top.iter().zip(bottom) {
            assert!(a.distance(b) < 1e-7, "{a:?} and {b:?}");
        }
    }
    let error = sites_on_side(false, &open_profile_tabs(TabPlacement::Count(40))).unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::HoldingTabPlacement);
}

#[test]
fn manual_tabs_belong_to_one_selected_guide_before_offsetting() {
    let line = |y| Boundary {
        contour: Contour2::from_bulges(&[[10., y, 0.], [21., y, 0.]], false, 0.).unwrap(),
        side: Side::Outside,
    };
    let mut cut = profile(vec![line(3.), rectangle(0.), line(7.)]);
    let manual = |points| Some(open_profile_tabs(TabPlacement::Positions(points)));
    cut.tabs = manual(vec![Point2::new(3., 0.), Point2::new(16., 3.)]);
    let prepared = prepare(&cut).unwrap();
    assert_eq!(prepared.passes.len(), 6);
    for (i, x) in [(1, 16.), (3, 3.)] {
        let tab = tab_plateaus(&prepared.passes[i], -0.2);
        assert_eq!(tab.len(), 1);
        assert!(((tab[0].from().x + tab[0].to().x) * 0.5 - x).abs() < 1e-8);
    }
    assert!(chart_path(&prepared.passes[5]).depths.is_none());

    // A position cannot be copied onto two nearby guides or silently dropped.
    cut.boundaries = vec![line(3.), line(3.8)];
    for points in [
        vec![Point2::new(14., 3.4)],
        vec![Point2::new(16., -9.)],
        vec![],
    ] {
        cut.tabs = manual(points);
        assert_eq!(
            prepare(&cut).unwrap_err().kind,
            PlanErrorKind::HoldingTabPlacement
        );
    }
}

#[test]
fn nominal_tabs_apply_to_mixed_guides_with_open_extensions() {
    let open = Boundary {
        contour: Contour2::from_bulges(&[[11., 1., 0.], [19., 1., 0.]], false, 0.).unwrap(),
        side: Side::Outside,
    };
    let mut cut = profile(vec![rectangle(0.0), open]);
    let nominal = open_profile_tabs(TabPlacement::Count(2));
    cut.tabs = Some(Tabs {
        height: 0.9,
        seam_clearance: 0.6,
        ..nominal.clone()
    });
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    let bounds = Aabb2 {
        min: Point2::new(-2., -2.),
        max: Point2::new(22., 8.),
    };
    with_context(&cut, &chart, |ctx| {
        let plain = cut.with_part_frame_tabs(&nominal).generate(ctx).unwrap();
        let travel = cut
            .with_open_travel(2., 3., bounds, 1.)
            .with_part_frame_tabs(Some(&nominal))
            .generate(ctx)
            .unwrap();
        assert_eq!(plain.len(), 4);
        assert_eq!(travel.len(), 4);
        for (index, (plain, travel)) in plain.iter().zip(&travel).enumerate() {
            if index < 2 {
                assert_eq!(chart_path(plain), chart_path(travel));
            } else {
                let original = tab_plateaus(plain, -0.1);
                let extended = tab_plateaus(travel, -0.1);
                assert_eq!(original.len(), 2);
                assert_eq!(extended.len(), 2);
                for (a, b) in original.iter().zip(extended) {
                    assert!(a.from().distance(b.from()) < 1e-8);
                    assert!(a.to().distance(b.to()) < 1e-8);
                }
                let path = chart_path(travel);
                let mut ends = [
                    path.segments[0].from().x,
                    path.segments.last().unwrap().to().x,
                ];
                ends.sort_by(f64::total_cmp);
                assert!((ends[0] + 3.0).abs() < 1e-8 && (ends[1] - 23.0).abs() < 1e-8);
            }
        }
    });
}

#[test]
fn stock_roughing_and_finishing_share_nominal_tab_sites() {
    use chipwise_stockview::{AnalyticStock, StockBlank};

    let wall = Region2::circle(Point2::ZERO, 4.).unwrap().components()[0]
        .outer
        .clone();
    let mut cut = profile(vec![Boundary {
        contour: wall.clone(),
        side: Side::Outside,
    }]);
    cut.finishing = Some(Finishing {
        count: 2,
        stepover: 0.2,
    });
    let nominal = open_profile_tabs(TabPlacement::Count(3));
    cut.tabs = Some(nominal.clone());
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    let incoming = AnalyticStock::new(
        StockBlank::Cylinder {
            start: Point3::new(0., 0., -2.),
            end: Point3::ZERO,
            radius: 6.,
        },
        0.02,
    )
    .unwrap();
    let pattern = cut
        .from_stock(StockCutting {
            finish_stepover: 0.2,
            rough_stepover: 0.25,
            rough_stepdown: 0.5,
            rough_feed: 50.,
            slot_stepdown: 0.25,
            slot_feed: 25.,
        })
        .with_part_frame_tabs(Some(&nominal));
    with_context(&cut, &chart, |ctx| {
        let ctx = PatternCtx {
            stock: Some(&incoming),
            ..*ctx
        };
        let passes = pattern.generate(&ctx).unwrap();
        assert_eq!(pattern.report().rough_rings, 1);
        let expected = cut.boundaries[0]
            .part_frame_tab_sites(&ctx, cut.floor, &nominal, 0.25, 1e-6)
            .unwrap();
        let tabbed = passes
            .iter()
            .filter(|pass| pass.info().depth < -0.2)
            .collect::<Vec<_>>();
        assert!(tabbed.len() > 4);
        for pass in tabbed {
            let path = chart_path(pass);
            let depths = path.depths.as_ref().unwrap();
            for site in &expected {
                assert!(
                    path.segments
                        .iter()
                        .zip(depths.windows(2))
                        .any(|(segment, z)| {
                            z.iter().all(|depth| (depth + 0.2).abs() < 1e-8)
                                && (segment.closest_point(*site).normalize() - site.normalize())
                                    .length()
                                    < 1e-8
                        }),
                    "no plateau at {site:?} on pass {:?}",
                    pass.info()
                );
            }
        }
    });
}
