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
