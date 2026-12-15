use chipwise_camcore::{
    chart::{Chart, ChartGeometry, CylinderChart, PlaneChart},
    pattern::{
        ContourPath, DirectionHint, LineDirection, ParallelLines, Pass, PassInfo, Pattern,
        PatternCtx, Tab, TraceCurve,
    },
    pipeline::{CancellationToken, PlanErrorKind, Stage},
};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{
    Aabb2, Point2, Point3, Polyline2, Polyline3, Rigid, Unit3, Vec3,
    glam::DQuat,
    plane2d::{Contour2, Region2, Seg2},
    tolerance::ToleranceBudget,
};
use chipwise_toolpath::{Contact, Feed, MoveKind, MoveTag, OpId, PoseSample};

struct PatternTest {
    cutter: Cutter,
    op: OpId,
    tolerance: ToleranceBudget,
    cancellation: CancellationToken,
}

impl PatternTest {
    fn new() -> Self {
        Self {
            cutter: Cutter::new(CutterShape::Ball { diameter: 6.0 }, 12.0).unwrap(),
            op: OpId("pattern-test".into()),
            tolerance: ToleranceBudget::finishing(),
            cancellation: CancellationToken::default(),
        }
    }

    fn ctx<'a>(
        &'a self,
        chart: &'a dyn Chart,
        region: Option<&'a Region2>,
        depth: f64,
    ) -> PatternCtx<'a> {
        PatternCtx {
            op: &self.op,
            chart,
            region,
            cutter: &self.cutter,
            tolerance: &self.tolerance,
            stock: None,
            depth,
            cancellation: &self.cancellation,
        }
    }
}

fn plane() -> PlaneChart {
    PlaneChart::new(
        Rigid::from_rotation_translation(DQuat::from_rotation_y(0.7), Vec3::ZERO).unwrap(),
    )
}

fn endpoints(pass: &Pass) -> [Point2; 2] {
    match pass {
        Pass::Chart { path, .. } => {
            let [Seg2::Line { from, to }] = path.segments.as_slice() else {
                panic!("expected one line segment");
            };
            [*from, *to]
        }
        _ => panic!("expected a chart pass"),
    }
}

fn assert_endpoints(pass: &Pass, expected: [Point2; 2]) {
    for (point, target) in endpoints(pass).into_iter().zip(expected) {
        assert!(point.distance(target) < 1e-12, "{point} != {target}");
    }
}

#[test]
fn lines_clip_to_arcs_holes_and_order_the_pieces_along_each_row() {
    let outer = Region2::rectangle(Point2::new(-3.0, -1.5), Point2::new(3.0, 1.5)).unwrap();
    let hole = Region2::circle(Point2::ZERO, 0.8).unwrap();
    let region = Region2::from_contours(
        vec![
            outer.components()[0].outer.clone(),
            hole.components()[0].outer.clone(),
        ],
        1e-12,
    )
    .unwrap();
    let test = PatternTest::new();
    let plane = plane();
    let ctx = test.ctx(&plane, Some(&region), -0.5);
    let mut pattern = ParallelLines {
        angle: 0.0,
        stepover: 1.0,
        direction: LineDirection::Zigzag,
        extend: 0.0,
    };
    let passes = pattern.generate(&ctx).unwrap();
    assert_eq!(passes.len(), 4);
    let expected = [
        [Point2::new(-3.0, -1.0), Point2::new(3.0, -1.0)],
        [Point2::new(3.0, 0.0), Point2::new(0.8, 0.0)],
        [Point2::new(-0.8, 0.0), Point2::new(-3.0, 0.0)],
        [Point2::new(-3.0, 1.0), Point2::new(3.0, 1.0)],
    ];
    for (id, (pass, segment)) in passes.iter().zip(expected).enumerate() {
        assert_endpoints(pass, segment);
        assert_eq!(pass.info().id, u32::try_from(id).unwrap());
        assert_eq!(pass.info().depth, -0.5);
        assert_eq!(pass.info().kind, MoveKind::Cut);
        let direction = if id == 1 || id == 2 {
            DirectionHint::Reverse
        } else {
            DirectionHint::Forward
        };
        assert_eq!(pass.info().direction, direction);
    }

    pattern.direction = LineDirection::OneWay;
    let one_way = pattern.generate(&ctx).unwrap();
    assert_eq!(one_way.len(), 4);
    assert_endpoints(
        &one_way[1],
        [Point2::new(-3.0, 0.0), Point2::new(-0.8, 0.0)],
    );
    assert_endpoints(&one_way[2], [Point2::new(0.8, 0.0), Point2::new(3.0, 0.0)]);
}

#[test]
fn lines_keep_exact_quarter_turns_and_preserve_a_real_extra_row() {
    use std::f64::consts::{FRAC_PI_2, PI};

    let test = PatternTest::new();
    let chart = plane();
    let rows = |angle, width, height| {
        let region = Region2::rectangle(Point2::ZERO, Point2::new(width, height)).unwrap();
        ParallelLines {
            angle,
            stepover: 1.0,
            direction: LineDirection::OneWay,
            extend: 0.0,
        }
        .generate(&test.ctx(&chart, Some(&region), -0.5))
        .unwrap()
    };
    for angle in [FRAC_PI_2, -FRAC_PI_2, 3.0 * FRAC_PI_2, 5.0 * FRAC_PI_2] {
        let passes = rows(angle, 3.0, 7.0);
        assert_eq!(passes.len(), 3);
        for (i, pass) in passes.iter().enumerate() {
            let x = i as f64 + 0.5;
            let expected = if angle == -FRAC_PI_2 || angle == 3.0 * FRAC_PI_2 {
                [Point2::new(x, 7.0), Point2::new(x, 0.0)]
            } else {
                [Point2::new(3.0 - x, 0.0), Point2::new(3.0 - x, 7.0)]
            };
            assert_eq!(endpoints(pass), expected);
        }
    }
    let reverse = rows(PI, 12.0, 5.0);
    assert_eq!(reverse.len(), 5);
    assert_eq!(
        endpoints(&reverse[0]),
        [Point2::new(12., 4.5), Point2::new(0., 4.5)]
    );

    // Both perturbations genuinely project to more than three steps.
    assert_eq!(rows(FRAC_PI_2, 3.0_f64.next_up(), 7.0).len(), 4);
    assert_eq!(rows(FRAC_PI_2.next_up(), 3.0, 7.0).len(), 4);
}

#[test]
fn lines_use_depth_metric_for_parallel_spacing_and_extension() {
    let test = PatternTest::new();
    let domain = Aabb2 {
        min: Point2::new(-5.0, 0.0),
        max: Point2::new(5.0, 3.0),
    };
    let cylinder = CylinderChart::with_seam(Point3::ZERO, Unit3::X, 5.0, Unit3::Y)
        .unwrap()
        .with_domain(domain)
        .unwrap();
    let ctx = test.ctx(&cylinder, None, 5.0);
    let mut pattern = ParallelLines {
        angle: 0.0,
        stepover: 1.0,
        direction: LineDirection::OneWay,
        extend: 0.7,
    };
    let axial = pattern.generate(&ctx).unwrap();
    assert_eq!(axial.len(), 6);
    for (row, pass) in axial.iter().enumerate() {
        let arc = (row as f64 + 0.5) / 2.0;
        assert_endpoints(pass, [Point2::new(-5.7, arc), Point2::new(5.7, arc)]);
    }

    let angle = 0.7;
    pattern.angle = angle;
    let diagonal = pattern.generate(&ctx).unwrap();
    let (sin, cos) = angle.sin_cos();
    let physical_tangent = Point2::new(cos, 2.0 * sin);
    let tangent = physical_tangent.normalize();
    let unwrap_level = |q: Point2| Point2::new(q.x, 2.0 * q.y);
    for pair in diagonal.windows(2) {
        let first = unwrap_level(endpoints(&pair[0])[0]);
        let next = unwrap_level(endpoints(&pair[1])[0]);
        assert!(((next - first).dot(tangent.perp()) - pattern.stepover).abs() < 1e-12);
    }
    for (extended, original) in diagonal.iter().zip(
        ParallelLines {
            extend: 0.0,
            ..pattern
        }
        .generate(&ctx)
        .unwrap(),
    ) {
        let [ext_a, ext_b] = endpoints(extended).map(unwrap_level);
        let [orig_a, orig_b] = endpoints(&original).map(unwrap_level);
        assert!(((orig_a - ext_a).dot(tangent) - 0.7).abs() < 1e-12);
        assert!(((ext_b - orig_b).dot(tangent) - 0.7).abs() < 1e-12);
    }
}

#[test]
fn trace_preserves_continuous_edges_and_opts_in_to_shortest_wrap() {
    let test = PatternTest::new();
    let cylinder = CylinderChart::with_seam(Point3::ZERO, Unit3::X, 5.0, Unit3::Y).unwrap();
    let ctx = test.ctx(&cylinder, None, 10.0);
    let period = cylinder.period().unwrap().y;
    let a = Point2::new(-2.0, period - 0.2);
    let b = Point2::new(2.0, 0.4);
    let trace = TraceCurve::shortest_wrap(Polyline2::new(vec![a, b]).unwrap(), -0.25);
    let passes = trace.generate(&ctx).unwrap();
    assert_eq!(passes.len(), 1);
    assert_eq!(passes[0].info().depth, -0.25);
    assert_endpoints(&passes[0], [a, Point2::new(b.x, period + b.y)]);

    let b = Point2::new(b.x, 2.0 * period + b.y);
    let trace = TraceCurve::new(Polyline2::new(vec![a, b]).unwrap(), -0.25);
    let passes = trace.generate(&ctx).unwrap();
    assert_eq!(endpoints(&passes[0]), [a, b]);

    // Both endpoints lie in the principal branch. A continuous contour can
    // still call for an edge longer than half of the circumference.
    let low = Point2::new(0.0, 0.1 * period);
    let high = Point2::new(0.0, low.y + 0.6 * period);
    for [start, end] in [[low, high], [high, low]] {
        let input = Polyline2::new(vec![start, end]).unwrap();
        let continuous = TraceCurve::new(input.clone(), -0.25)
            .generate(&ctx)
            .unwrap();
        assert_endpoints(&continuous[0], [start, end]);

        let shortest = TraceCurve::shortest_wrap(input, -0.25)
            .generate(&ctx)
            .unwrap();
        let short_end = end - Point2::Y * (end.y - start.y).signum() * period;
        assert_endpoints(&shortest[0], [start, short_end]);
    }
}

#[test]
fn area_pattern_reports_empty_missing_invalid_and_cancelled_inputs() {
    let test = PatternTest::new();
    let plane = plane();
    let region = Region2::rectangle(Point2::ZERO, Point2::ONE).unwrap();
    let empty = Region2::default();
    let mut pattern = ParallelLines {
        angle: 0.0,
        stepover: 1.0,
        direction: LineDirection::OneWay,
        extend: 0.0,
    };
    let missing = pattern.generate(&test.ctx(&plane, None, 0.0)).unwrap_err();
    assert_eq!(missing.kind, PlanErrorKind::InvalidInput);
    let error = pattern
        .generate(&test.ctx(&plane, Some(&empty), 0.0))
        .unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::RegionEmpty);
    assert_eq!(error.stage, Stage::Pattern);
    assert_eq!(error.op, test.op);
    pattern.stepover = 0.0;
    let error = pattern
        .generate(&test.ctx(&plane, Some(&region), 0.0))
        .unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::InvalidInput);
    pattern.stepover = 1.0;
    test.cancellation.cancel();
    let error = pattern
        .generate(&test.ctx(&plane, Some(&region), 0.0))
        .unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::Cancelled);
}

#[test]
fn all_pass_sources_round_trip_without_losing_order_or_contact() {
    let info = PassInfo {
        direction: DirectionHint::Reverse,
        ..PassInfo::cut(17, -0.25)
    };
    let start = Point3::new(1.0, 2.0, 3.0);
    let sample = PoseSample {
        tip: start,
        axis: Unit3::X,
        kind: MoveKind::Cut,
        feed: Feed::PerMinute(12.5),
        contact: Some(Contact {
            point: start,
            normal: Unit3::Y,
        }),
        tag: MoveTag {
            pass: Some(17),
            source: vec![10, 19],
            ..MoveTag::default()
        },
    };
    let passes = vec![
        Pass::chart_polyline(
            info,
            Polyline2::new(vec![Point2::ONE, Point2::ZERO]).unwrap(),
        ),
        Pass::Guide {
            info,
            path: Polyline3::new(vec![start, start + Vec3::Y]).unwrap(),
            projection: None,
        },
        Pass::Poses {
            info,
            samples: vec![
                sample.clone(),
                PoseSample {
                    tip: start + Vec3::Y,
                    ..sample
                },
            ],
        },
    ];
    let encoded = serde_json::to_vec(&passes).unwrap();
    let decoded: Vec<Pass> = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(passes, decoded);
    assert_eq!(encoded, serde_json::to_vec(&decoded).unwrap());
}

#[test]
fn contour_tab_keeps_the_arc_and_wraps_over_the_closed_seam() {
    let arc = Seg2::Arc {
        from: Point2::X,
        to: Point2::X,
        center: Point2::ZERO,
        ccw: true,
    };
    let pattern = ContourPath {
        contour: Contour2::new(vec![arc], true, 0.0).unwrap(),
        depth: -2.0,
        tabs: vec![Tab {
            at: 0.0,
            length: 0.5,
            height: 0.75,
            ramp: 0.125,
        }],
    };
    let plane = plane();
    let test = PatternTest::new();
    let passes = pattern.generate(&test.ctx(&plane, None, 0.0)).unwrap();
    let [Pass::Chart { path, .. }] = passes.as_slice() else {
        panic!("expected one chart pass");
    };
    let depths = path.depths.as_ref().unwrap();
    assert_eq!(depths, &[-1.25, -1.25, -2.0, -2.0, -1.25, -1.25]);
    assert_eq!(path.segments.len(), depths.len() - 1);
    let intents = path.intent.as_ref().unwrap();
    assert_eq!(
        intents.iter().map(|intent| intent.kind).collect::<Vec<_>>(),
        [None, Some(MoveKind::Ramp), None, Some(MoveKind::Ramp), None],
    );
    for (&segment, expected) in
        path.segments
            .iter()
            .zip([0.25, 0.125, arc.length() - 0.75, 0.125, 0.25])
    {
        assert!(matches!(
            segment,
            Seg2::Arc {
                center: Point2::ZERO,
                ccw: true,
                ..
            }
        ));
        assert!((segment.length() - expected).abs() < 2e-14);
    }
}

#[test]
fn open_contour_tab_crossing_an_end_is_rejected() {
    let pattern = ContourPath {
        contour: Contour2::new(
            vec![Seg2::Line {
                from: Point2::ZERO,
                to: Point2::X,
            }],
            false,
            0.0,
        )
        .unwrap(),
        depth: 0.0,
        tabs: vec![Tab {
            at: 0.0,
            length: 0.25,
            height: 0.1,
            ramp: 0.125,
        }],
    };
    let plane = plane();
    let test = PatternTest::new();
    let err = pattern.generate(&test.ctx(&plane, None, 0.0)).unwrap_err();
    assert_eq!(err.kind, PlanErrorKind::HoldingTabPlacement);
    assert!(err.message.contains("Tab 1 at 0.000 mm"));
    assert_eq!(err.stage, Stage::Pattern);
}
