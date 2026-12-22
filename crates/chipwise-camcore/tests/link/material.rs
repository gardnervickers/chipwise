//! Extension in from the left edge. Only the material-bearing part needs
//! permission. Fixture and holder clearance still apply over the full move.
use super::*;
use chipwise_camcore::select::{Boundary, BoundaryGeometry, Selection, ToolContainment};
use chipwise_geom::plane2d::Region2;

fn extension(
    min: f64,
    left: f64,
    tool_rule: ToolContainment,
    tilt: DQuat,
) -> Result<Move, PlanError> {
    let assembly = tool(CutterShape::Flat { diameter: 0.8 });
    let row = Row::new([START, tilt * END], Unit3::new(tilt * Vec3::Z).unwrap());
    let stock = AnalyticStock::new(
        StockBlank::Box(Aabb3::from_points([
            tilt * Point3::new(min, -3., -1.),
            tilt * Point3::new(8., 3., 0.1),
        ])),
        BUDGET.total(),
    )
    .unwrap();
    let part = box_mesh(bounds([-6., -6., -2.], [8., 6., -0.65]), tilt);
    let selection = Selection {
        containment: vec![Boundary {
            geometry: BoundaryGeometry::Chart(
                Region2::rectangle(Point2::new(left, -2.), Point2::new(8., 2.))
                    .unwrap()
                    .components()[0]
                    .outer
                    .clone(),
            ),
            tool: tool_rule,
            offset: 0.,
        }],
        ..Default::default()
    };
    on_coupon(
        &assembly,
        &[],
        tilt,
        Some(&stock),
        &row,
        &part,
        BUDGET,
        |job, env| {
            let selected = job.with_selection(&selection);
            let job = selected.as_input();
            let resolved = resolve(&job, env)?;
            let options = entry_options(vec![EntryStyle::FromOutsideStock { max_distance: 8. }]);
            let (spans, _) = StandardLinker::new(options, Some(&stock)).link_with_report(
                &resolved.passes,
                &job,
                env,
            )?;
            let path = Toolpath {
                op: job.op,
                tool: job.tool,
                spans,
                tolerance: resolved.tolerance,
            };
            let ramp = fixed_moves(&path)
                .find(|m| m.kind == MoveKind::Ramp)
                .expect("outside entry")
                .clone();
            assert!(ramp.curve.end().distance(START) < 1e-9);
            Ok(ramp)
        },
    )
}

#[test]
fn stock_and_permission_are_independent_whole_motion_checks() {
    use ToolContainment::*;
    for tilt in [
        DQuat::IDENTITY,
        DQuat::from_rotation_y(std::f64::consts::FRAC_PI_2),
    ] {
        // The cutter first meets stock at X -3.4. An outer centre stop
        // at -3.48 permits the approach even though it starts beyond it.
        let before = extension(-3., -3.48, Center, tilt).unwrap();
        assert!((tilt.inverse() * before.curve.start()).x < -3.48);
        let denied = |result: Result<Move, PlanError>| {
            let error = result.expect_err("no alternative entry was offered");
            assert_eq!(error.kind, PlanErrorKind::NoAdmissibleEntry, "{error:?}");
            use chipwise_camcore::pipeline::{EntryBlock, LinkRefusal};
            assert!(
                matches!(
                    error.link_refusal,
                    Some(LinkRefusal::Entry {
                        block: Some(EntryBlock::Boundary),
                        ..
                    })
                ),
                "{error:?}"
            );
        };
        denied(extension(-3., -3.48, Inside, tilt));
        denied(extension(-3., -3.24, Center, tilt));
        let allowed = extension(-3., -3.24, Overhang, tilt).unwrap();
        assert_eq!(allowed.curve, before.curve);
        // An earlier operation can expose a longer strip of air at the
        // same cut height. Undo must never inherit that permission.
        denied(extension(-4., -3.48, Center, tilt));
        assert_eq!(
            extension(-3., -3.48, Center, tilt).unwrap().curve,
            before.curve
        );
    }
}

#[test]
fn a_prepared_arc_cannot_cut_through_an_interior_stop_between_witnesses() {
    let assembly = tool(CutterShape::Flat { diameter: 0.8 });
    let part = box_mesh(bounds([-6., -6., -2.], [8., 6., -0.65]), DQuat::IDENTITY);
    let offer = FinishLink {
        from: 0,
        start: END,
        via: Some(Point3::new(5.25, 1.5, 0.)),
        end: END + 3. * Vec3::Y,
    };
    let pattern = FinishPair(DQuat::IDENTITY, offer);
    let connect = |top, exclude| {
        let stock = AnalyticStock::new(
            StockBlank::Box(bounds([-3., -3., -1.], [9., 4., top])),
            BUDGET.total(),
        )
        .unwrap();
        // The arc's centre is (7.125, 1.5), radius 1.875. Remove a disc
        // near the first quarter. Both ends and the via point are legal.
        let mut loops = vec![
            Region2::rectangle(Point2::new(-6., -4.), Point2::new(12., 6.))
                .unwrap()
                .components()[0]
                .outer
                .clone(),
        ];
        if exclude {
            loops.push(
                Region2::circle(Point2::new(5.45, 0.66), 0.075)
                    .unwrap()
                    .components()[0]
                    .outer
                    .clone()
                    .reversed(),
            );
        }
        let selection = Selection {
            containment: vec![Boundary {
                geometry: BoundaryGeometry::ChartLoops(loops),
                tool: ToolContainment::Center,
                offset: 0.,
            }],
            ..Default::default()
        };
        on_coupon(
            &assembly,
            &[],
            DQuat::IDENTITY,
            Some(&stock),
            &pattern,
            &part,
            BUDGET,
            |job, env| {
                let selected = job.with_selection(&selection);
                let job = selected.as_input();
                let resolved = resolve(&job, env).unwrap();
                let mut options = ramp_options();
                options.transfers.cutting_step_max_length = 4.;
                let (spans, report) = StandardLinker::new(options, Some(&stock))
                    .link_with_report(&resolved.passes, &job, env)
                    .unwrap();
                assert!(report.omitted.is_empty());
                let path = Toolpath {
                    op: job.op,
                    tool: job.tool,
                    spans,
                    tolerance: resolved.tolerance,
                };
                assert_eq!(
                    fixed_moves(&path)
                        .filter(|m| m.kind == MoveKind::Cut)
                        .count(),
                    2
                );
                fixed_moves(&path)
                    .any(|m| m.kind == MoveKind::Lead && matches!(m.curve, Curve3::Arc { .. }))
            },
        )
    };
    assert!(connect(0.1, false));
    assert!(!connect(0.1, true));
    assert!(connect(-0.5, true));
}

#[test]
fn an_ambiguous_step_requires_both_adjoining_level_metrics() {
    use chipwise_camcore::chart::CylinderChart;
    let assembly = tool(CutterShape::Flat { diameter: 0.8 });
    let part = box_mesh(bounds([-6., -6., -2.], [8., 6., -0.65]), DQuat::IDENTITY);
    let offer = FinishLink {
        from: 0,
        start: END,
        via: None,
        end: END + 3. * Vec3::Y,
    };
    let pattern = FinishPair(DQuat::IDENTITY, offer);
    // Both rows meet the reference cylinder at X6. The transfer runs on
    // the seam. A protected patch starts 0.52 developed mm from it. At
    // radii 10 and 9 a Ø0.8 cutter fits, at 6 the gap is only 0.312 mm.
    let chart =
        CylinderChart::with_seam(Point3::new(6., 0., -10.), Unit3::Y, 10., Unit3::Z).unwrap();
    let rect = |a, b| {
        Region2::rectangle(a, b).unwrap().components()[0]
            .outer
            .clone()
    };
    let selection = Selection {
        containment: vec![Boundary {
            geometry: BoundaryGeometry::ChartLoops(vec![
                rect(Point2::new(-5., -14.), Point2::new(9., 10.)),
                rect(Point2::new(1.2, 0.52), Point2::new(1.8, 1.5)).reversed(),
            ]),
            tool: ToolContainment::Inside,
            offset: 0.,
        }],
        ..Default::default()
    };
    let connect = |first, second, top| {
        let stock = AnalyticStock::new(
            StockBlank::Box(bounds([-3., -3., -1.], [9., 4., top])),
            BUDGET.total(),
        )
        .unwrap();
        on_coupon(
            &assembly,
            &[],
            DQuat::IDENTITY,
            Some(&stock),
            &pattern,
            &part,
            BUDGET,
            |job, env| {
                // Hold supplied resolved poses fixed, varying only the level
                // provenance attached to the same proposed link.
                let mut resolved = resolve(job, env).unwrap();
                resolved.passes[0].info.depth = first;
                resolved.passes[1].info.depth = second;
                let selected = job.with_selection(&selection);
                let mut job = selected.as_input();
                job.chart = &chart;
                let mut options = ramp_options();
                options.transfers.cutting_step_max_length = 4.;
                options.transfers.direct_link_max_length = 4.;
                let (spans, report) = StandardLinker::new(options, Some(&stock))
                    .link_with_report(&resolved.passes, &job, env)
                    .unwrap();
                assert!(report.omitted.is_empty());
                let path = Toolpath {
                    op: job.op,
                    tool: job.tool,
                    spans,
                    tolerance: resolved.tolerance,
                };
                fixed_moves(&path)
                    .find(|m| m.curve.start() == offer.start && m.curve.end() == offer.end)
                    .map(|m| m.kind)
            },
        )
    };
    assert_eq!(connect(0., -1., 0.1), Some(MoveKind::Lead));
    for (a, b) in [(0., -4.), (-4., 0.)] {
        assert_eq!(connect(a, b, 0.1), None);
        // The offered cutting step keeps its Lead feed even in air.
        assert_eq!(connect(a, b, -0.5), Some(MoveKind::Lead));
        assert_eq!(connect(a, b, 0.1), None);
    }
}
