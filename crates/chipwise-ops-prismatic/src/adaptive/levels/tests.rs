use std::f64::consts::FRAC_PI_4;

use chipwise_camcheck::{Fixture, ToolDefinition};
use chipwise_camcore::{chart::PlaneChart, pipeline::CancellationToken};
use chipwise_cutter::{Assembly, Cutter};
use chipwise_geom::{
    Aabb3, Chart, Curve3, Part, Rigid, Vec3, glam::DQuat, plane2d::EdgeKind,
    tolerance::ToleranceBudget,
};
use chipwise_stockview::{
    AnalyticStock, CommitOptions, DexelSettings, DexelStock, StockBlank, StockView, ToolTable,
};
use chipwise_toolpath::{Feed, Move, MoveKind, OpId, Span, ToolId, Toolpath};
use chipwise_tools::{Geometry, Tool, ToolKind};

use crate::facing::CutDirection;

use super::*;

const TOLERANCE: ToleranceBudget = ToleranceBudget::roughing();

const PARAMS: RoughingParams = RoughingParams {
    floor: 0.2,
    stepdown: 1.2,
    stepover: 0.45,
    radial_allowance: 0.3,
    bottom_allowance: 0.25,
    max_engagement: FRAC_PI_4,
    cut_direction: CutDirection::Climb,
};

fn tool() -> Assembly {
    ToolDefinition {
        definition: Tool {
            id: "flat".into(),
            kind: ToolKind::FlatEndmill,
            geometry: Geometry {
                diameter: Some(3.0),
                shank_diameter: Some(3.0),
                flute_length: Some(6.0),
                ..Default::default()
            },
            stickout: Some(7.0),
            ..Default::default()
        },
        holder: None,
        tool_number: 1,
    }
    .assembly()
    .unwrap()
}

fn context<'a>(
    chart: &'a PlaneChart,
    stock: &'a dyn StockView,
    cutter: &'a Cutter,
    op: &'a OpId,
    cancellation: &'a CancellationToken,
) -> PatternCtx<'a> {
    PatternCtx {
        op,
        chart,
        region: None,
        cutter,
        tolerance: &TOLERANCE,
        stock: Some(stock),
        depth: PARAMS.floor,
        cancellation,
    }
}

fn box_stock(max: Point3) -> StockBlank {
    StockBlank::Box(Aabb3 {
        min: Point3::ZERO,
        max,
    })
}

#[test]
fn levels_follow_the_committed_stock_to_the_allowance_floor() {
    let analytic = AnalyticStock::new(box_stock(Point3::new(6.0, 2.0, 4.0)), 0.05).unwrap();
    let stock = DexelStock::from_analytic(
        &analytic,
        DexelSettings {
            spacing: Some(0.04),
            finish_tolerance: 0.05,
        },
    )
    .unwrap();
    let tool = tool();
    let tool_id = ToolId("flat".into());
    let cut = Toolpath {
        op: OpId("prior-facing".into()),
        tool: tool_id.clone(),
        spans: vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves: vec![Move {
                curve: Curve3::line(Point3::new(-2.0, 1.0, 2.6), Point3::new(8.0, 1.0, 2.6))
                    .unwrap(),
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(500.0),
                tag: Default::default(),
            }],
        }],
        tolerance: Default::default(),
    };
    let mut tools = ToolTable::new();
    tools.insert(tool_id, tool.clone());
    let stock = stock
        .commit(&cut, &tools, CommitOptions::default())
        .unwrap();

    let part = Fixture::box_from_bounds("part", Point3::ZERO, Point3::new(6.0, 2.0, 0.3))
        .unwrap()
        .mesh;
    let family = PlanarLevels { part: &part };
    let chart = PlaneChart::new(Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 0.0).unwrap());
    let op = OpId("roughing".into());
    let cancellation = CancellationToken::default();
    let blank_ctx = context(&chart, &analytic, tool.cutter(), &op, &cancellation);
    let committed_ctx = context(&chart, &stock, tool.cutter(), &op, &cancellation);
    let before = family.levels(&blank_ctx, &PARAMS).unwrap();
    let after = family.levels(&committed_ctx, &PARAMS).unwrap();
    assert_eq!(before.len(), 3);
    assert_eq!(after.len(), 2);
    assert!((after[0].top - 2.6).abs() <= 0.04, "{after:?}");
    assert_eq!(after[1].depth, PARAMS.floor + PARAMS.bottom_allowance);
    assert_eq!(after[1].top, after[0].depth);
    assert!(
        after
            .iter()
            .all(|level| (0.0..=PARAMS.stepdown + 1e-12).contains(&(level.top - level.depth)))
    );
    assert!(
        family
            .section(&committed_ctx, before[0], &PARAMS)
            .unwrap()
            .stock
            .components()
            .is_empty()
    );
    assert!(
        !family
            .section(&committed_ctx, after[0], &PARAMS)
            .unwrap()
            .removable
            .components()
            .is_empty()
    );
    let below_blank = RoughingParams {
        floor: -1.0,
        ..PARAMS
    };
    let failure = family.levels(&committed_ctx, &below_blank).unwrap_err();
    assert_eq!(failure.kind, PlanErrorKind::InvalidInput);
    assert!(failure.message.contains("bottom of the incoming stock"));
}

#[test]
fn roughing_discounts_sampling_error_only_on_oblique_floors() {
    let analytic = AnalyticStock::new(box_stock(Point3::new(6., 2., 4.)), 0.05).unwrap();
    let blank = DexelStock::from_analytic(
        &analytic,
        DexelSettings {
            spacing: Some(0.04),
            finish_tolerance: 0.05,
        },
    )
    .unwrap();
    let tool = tool();
    let tool_id = ToolId("flat".into());
    let mut tools = ToolTable::new();
    tools.insert(tool_id.clone(), tool.clone());
    let op = OpId("roughing".into());
    let cancellation = CancellationToken::default();
    let origin = Point3::new(3., 1., 2.6);
    for angle in [0., 0.37, -0.61] {
        let rotation = DQuat::from_rotation_x(angle);
        let frame = Rigid::from_rotation_translation(rotation, origin).unwrap();
        let chart = PlaneChart::new(frame);
        let cut = Toolpath {
            op: OpId("first".into()),
            tool: tool_id.clone(),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::new(rotation * Vec3::Z).unwrap(),
                moves: vec![Move {
                    curve: Curve3::line(origin - 5. * Vec3::X, origin + 5. * Vec3::X).unwrap(),
                    kind: MoveKind::Cut,
                    feed: Feed::PerMinute(500.),
                    tag: Default::default(),
                }],
            }],
            tolerance: Default::default(),
        };
        let stock = blank
            .commit(&cut, &tools, CommitOptions::default())
            .unwrap();
        let ctx = context(&chart, &stock, tool.cutter(), &op, &cancellation);
        let stands = |depth| {
            stock_section(&ctx, &stock, depth)
                .unwrap()
                .signed_clearance(Point2::ZERO)
                > 0.
        };
        assert!(!stands(0.), "re-cut at {angle}");
        // A real layer thicker than the sampling uncertainty remains
        // visible at any angle. Axial rays also preserve thin skims.
        let error = stock.sampling_error();
        assert!(stands(-3. * error), "missed stock at {angle}");
        if angle == 0. {
            assert!(stands(-0.25 * error));
        }
    }
}

#[test]
fn axial_limit_is_inclusive_and_honours_cancellation() {
    let stock = AnalyticStock::new(box_stock(Point3::new(2., 2., 10.)), 0.05).unwrap();
    let part = Fixture::box_from_bounds("part", Point3::ZERO, Point3::ONE)
        .unwrap()
        .mesh;
    let family = PlanarLevels { part: &part };
    let chart = PlaneChart::new(Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 0.).unwrap());
    let op = OpId("roughing".into());
    let tool = tool();
    let cancellation = CancellationToken::default();
    let ctx = context(&chart, &stock, tool.cutter(), &op, &cancellation);
    let mut params = RoughingParams {
        floor: 0.,
        bottom_allowance: 0.,
        stepdown: 0.001,
        ..PARAMS
    };
    assert_eq!(family.levels(&ctx, &params).unwrap().len(), 10_000);
    params.stepdown = f64::MIN_POSITIVE;
    let error = family.levels(&ctx, &params).unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::InvalidInput);
    cancellation.cancel();
    let error = family.levels(&ctx, &params).unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::Cancelled);
}

#[test]
fn roughing_levels_survive_the_global_stock_triangle_budget() {
    let max = Point3::new(60.0, 50.0, 4.0);
    let analytic = AnalyticStock::new(box_stock(max), 0.1).unwrap();
    let stock = DexelStock::from_analytic(
        &analytic,
        DexelSettings {
            spacing: Some(0.1),
            finish_tolerance: 0.1,
        },
    )
    .unwrap();
    let tool = tool();
    let tool_id = ToolId("flat".into());
    let cut = Toolpath {
        op: OpId("diagonal-groove".into()),
        tool: tool_id.clone(),
        spans: vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves: vec![Move {
                curve: Curve3::line(Point3::new(0.0, 0.0, 2.6), Point3::new(max.x, max.y, 2.6))
                    .unwrap(),
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(500.0),
                tag: Default::default(),
            }],
        }],
        tolerance: Default::default(),
    };
    let mut tools = ToolTable::new();
    tools.insert(tool_id, tool.clone());
    let stock = stock
        .commit(&cut, &tools, CommitOptions::default())
        .unwrap();
    let part = Fixture::box_from_bounds("part", Point3::ZERO, Point3::new(max.x, max.y, 0.3))
        .unwrap()
        .mesh;
    let family = PlanarLevels { part: &part };
    let chart = PlaneChart::new(Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 0.0).unwrap());
    let op = OpId("roughing".into());
    let cancellation = CancellationToken::default();
    let mut ctx = context(&chart, &stock, tool.cutter(), &op, &cancellation);
    let footprint = Region2::rectangle(Point2::new(10.0, 30.0), Point2::new(20.0, 40.0)).unwrap();
    ctx.region = Some(&footprint);
    let schedule = family.levels(&ctx, &PARAMS).unwrap();
    assert!((schedule[0].top - max.z).abs() < 1e-6);
    assert_eq!(
        schedule.last().unwrap().depth,
        PARAMS.floor + PARAMS.bottom_allowance
    );
    assert!(
        schedule
            .iter()
            .all(|level| level.top - level.depth <= PARAMS.stepdown + 1e-12)
    );
    let section = family.section(&ctx, schedule[0], &PARAMS).unwrap();
    assert!(section.removable.signed_clearance(Point2::new(15.0, 35.0)) > 0.0);

    let fine = TOLERANCE.scaled_to(0.001).unwrap();
    let too_fine = PatternCtx {
        tolerance: &fine,
        ..ctx
    };
    let failure = family.section(&too_fine, schedule[0], &PARAMS).unwrap_err();
    assert_eq!(failure.kind, PlanErrorKind::StockSectionLimit);
    assert_eq!(
        failure.location,
        Some(Point3::new(15.0, 35.0, schedule[0].depth))
    );
    assert!(failure.message.contains("Split the floor selection"));
}

#[test]
fn a_shadow_protects_overhanging_geometry_in_a_tilted_chart() {
    let orient = DQuat::from_rotation_x(0.63) * DQuat::from_rotation_z(-0.41);
    let origin = Point3::new(7.0, -2.0, 3.0);
    let chart_frame = Rigid::<Chart, Part>::from_rotation_translation(orient, origin).unwrap();
    let chart = PlaneChart::new(chart_frame);
    let axis = Unit3::new(orient * Vec3::Z).unwrap();
    let stock = AnalyticStock::new(
        StockBlank::Cylinder {
            start: origin,
            end: origin + 4.0 * axis.get(),
            radius: 10.0,
        },
        0.05,
    )
    .unwrap();
    let model = Fixture::box_from_bounds(
        "overhang",
        Point3::new(-2.0, -1.0, 2.7),
        Point3::new(2.0, 1.0, 3.5),
    )
    .unwrap()
    .mesh;
    let part = model
        .transformed(&Rigid::<Part, Part>::from_rotation_translation(orient, origin).unwrap())
        .unwrap();
    let family = PlanarLevels { part: &part };
    let tool = tool();
    let op = OpId("tilted-roughing".into());
    let cancellation = CancellationToken::default();
    let ctx = context(&chart, &stock, tool.cutter(), &op, &cancellation);
    let schedule = family.levels(&ctx, &PARAMS).unwrap();
    assert!((schedule[0].top - 4.0).abs() < 1e-10);
    let level = RoughingLevel {
        depth: 2.0,
        top: 3.2,
    };
    let section = family.section(&ctx, level, &PARAMS).unwrap();
    assert!(!section.protected.components().is_empty());
    assert!(section.protected.signed_clearance(Point2::new(2.2, 0.0)) > 0.0);
    assert!(section.protected.signed_clearance(Point2::new(2.4, 0.0)) < 0.0);
    assert!(section.removable.signed_clearance(Point2::ZERO) < 0.0);
    assert!(
        section
            .centre_domain
            .signed_clearance(Point2::new(3.7, 0.0))
            < 0.0
    );
    assert!(
        section
            .centre_domain
            .signed_clearance(Point2::new(4.0, 0.0))
            > 0.0
    );
    assert!(
        section
            .centre_domain
            .signed_clearance(Point2::new(11.9, 0.0))
            > 0.0
    );
    assert!(section.edges.iter().any(|edge| edge.kind == EdgeKind::Open));
    assert!(
        section
            .edges
            .iter()
            .any(|edge| edge.kind == EdgeKind::Closed)
    );
    let at = Point2::new(5.0, -3.0);
    let lifted = family.lift(&ctx, at, level.depth).unwrap();
    assert!(
        lifted.point.distance(
            chart_frame
                .apply_point(PointIn::new(at.extend(level.depth)))
                .into_inner()
        ) < 1e-10
    );
    assert!(lifted.normal.get().distance(axis.get()) < 1e-10);
}

#[test]
fn reserve_a_bore_that_opens_into_an_adjacent_pocket() {
    let shadow = Region2::rectangle(Point2::new(0.0, -4.0), Point2::new(7.0, 4.0)).unwrap();
    let bore = PlanarBore {
        centre: Point2::new(-1.0, 0.0),
        radius: 2.0,
        top: 0.0,
        bottom: -4.0,
    };
    let options = OffsetOptions {
        tolerance_mm: 0.001,
    };
    let protected =
        |depth| reserve_bores(shadow.clone(), &[bore], depth, 2.0, 0.0, options).unwrap();
    let inside_bore = bore.centre - 1.9 * Point2::X;
    let just_outside = bore.centre - 2.1 * Point2::X;
    assert!(protected(1.0).signed_clearance(inside_bore) < 0.0);
    assert!(protected(-5.0).signed_clearance(inside_bore) > 0.0);
    assert!(protected(-5.0).signed_clearance(just_outside) < 0.0);
    assert!(protected(-7.0).signed_clearance(inside_bore) < 0.0);
}
