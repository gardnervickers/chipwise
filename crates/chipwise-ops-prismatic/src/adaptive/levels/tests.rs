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
    min_floor_clearance: 0.,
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
    let family = PlanarLevels::new(&part);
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

/// A floor cut flat on the level's own axis proves itself at any angle, and
/// is not cut again. A skim of it standing above the plane by less than
/// the sampling error is stock on every axis (#483).
#[test]
fn the_approach_shadow_stops_at_the_surface_in_the_operation_frame() {
    let part = Fixture::box_from_bounds("part", Point3::ZERO, Point3::new(6., 2., 3.))
        .unwrap()
        .mesh;
    let family = PlanarLevels::new(&part);
    let options = OffsetOptions {
        tolerance_mm: 0.005,
    };
    for (rotation, origin, top) in [
        (DQuat::IDENTITY, Point3::new(3., 1., 5.), -2.),
        (
            DQuat::from_rotation_y(std::f64::consts::FRAC_PI_2),
            Point3::new(2., 1., 1.),
            4.,
        ),
    ] {
        let frame = Rigid::from_rotation_translation(rotation, origin).unwrap();
        let shadow = |z| family.shadow_above(frame, z, options).unwrap();
        assert!(shadow(top).components().is_empty());
        assert!(shadow(top - 0.01).signed_clearance(Point2::ZERO) > 0.99);
    }
}

#[test]
fn a_flat_floor_proves_itself_on_any_axis_and_a_skim_of_it_stands() {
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
        // Below the floor by more than the sampling error, and by less.
        let error = stock.sampling_error();
        assert!(stands(-3. * error), "missed stock at {angle}");
        assert!(stands(-0.25 * error), "missed a skim at {angle}");
        // Above the floor within the error: the floor is proven, and the
        // level does not cut it again.
        assert!(!stands(0.5 * error), "re-cut above the floor at {angle}");
    }
}

/// The blank, the tool and the tools table of the near-floor coupons: a
/// 6 x 2 x 4 mm block sampled at 0.04 mm.
fn coupon() -> (DexelStock, Assembly, ToolTable) {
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
    let mut tools = ToolTable::new();
    tools.insert(ToolId("flat".into()), tool.clone());
    (blank, tool, tools)
}

/// One straight cut along X through `origin` with the tool on `axis`.
fn cut_along_x(stock: &DexelStock, tools: &ToolTable, origin: Point3, axis: Vec3) -> DexelStock {
    let cut = Toolpath {
        op: OpId("earlier".into()),
        tool: ToolId("flat".into()),
        spans: vec![Span::ConstantAxis {
            axis: Unit3::new(axis).unwrap(),
            moves: vec![Move {
                curve: Curve3::line(origin - 5. * Vec3::X, origin + 5. * Vec3::X).unwrap(),
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(500.),
                tag: Default::default(),
            }],
        }],
        tolerance: Default::default(),
    };
    stock.commit(&cut, tools, CommitOptions::default()).unwrap()
}

/// #483: an earlier cut on another axis leaves a surface that is not flat
/// to this level. Where the samples put it within their error of the
/// plane, above or below, it may stand above the plane between them and
/// is stock; well below the plane it is not. Read on the level's own axis
/// and on a tilted one.
#[test]
fn a_surface_cut_on_another_axis_within_the_sampling_error_of_a_level_is_stock() {
    let (blank, tool, tools) = coupon();
    let op = OpId("roughing".into());
    let cancellation = CancellationToken::default();
    let origin = Point3::new(3., 1., 2.6);
    for level_tilt in [0., 0.37] {
        let rotation = DQuat::from_rotation_x(level_tilt);
        let chart = PlaneChart::new(Rigid::from_rotation_translation(rotation, origin).unwrap());
        // The earlier tool leans 0.25 rad from the level's axis about X, the
        // way it moved, so its flat end leaves a face sloping across the
        // cut at tan 0.25 through the level's origin: above the plane on
        // one side, below it on the other.
        let earlier = rotation * DQuat::from_rotation_x(0.25) * Vec3::Z;
        let stock = cut_along_x(&blank, &tools, origin, earlier);
        let ctx = context(&chart, &stock, tool.cutter(), &op, &cancellation);
        let error = stock.sampling_error();
        let section = stock_section(&ctx, &stock, 0.).unwrap();
        let stands = |v: f64| section.signed_clearance(Point2::new(0., v)) > 0.;
        // How far across the cut the face stands this far off the plane.
        // It rises above the plane toward +v.
        let across = |height: f64| height / chipwise_trig::tan(0.25);
        for fraction in [0.3, 0.9] {
            assert!(
                stands(across(fraction * error)),
                "missed {fraction} at {level_tilt}"
            );
        }
        // Below the plane within the error the face is stock unless the cut
        // proves the cells there swept (#522), and the section grows what
        // stays by a cell, so no answer is required there. Three errors off
        // the plane the face is stock above it only.
        let v = across(3. * error);
        assert!(stands(v) && !stands(-v), "at {level_tilt}");
    }
}

/// #483, #522: a floor cut with the tool leaning a hundredth of a radian
/// off the level's axis reads almost flat, and the samples cannot tell it
/// from a cusp within their error. Half the error above it, the cut swept
/// the whole prism over each cell up through the band and a further error,
/// so the level is clear there and not cut again. Half the error below it,
/// the floor itself stands above the plane and is stock. On the setup's own
/// axis and on a tilted one, whose cells are not boxes of the stock's axes.
#[test]
fn a_floor_cut_on_another_axis_is_clear_only_where_the_cut_swept_the_cell() {
    let (blank, tool, tools) = coupon();
    let op = OpId("roughing".into());
    let cancellation = CancellationToken::default();
    let origin = Point3::new(3., 1., 2.6);
    let error = blank.sampling_error();
    for level_tilt in [0., -0.61] {
        let rotation = DQuat::from_rotation_x(level_tilt);
        let chart = PlaneChart::new(Rigid::from_rotation_translation(rotation, origin).unwrap());
        let leaning = rotation * DQuat::from_rotation_x(0.01) * Vec3::Z;
        let tilted = cut_along_x(&blank, &tools, origin, leaning);
        let ctx = context(&chart, &tilted, tool.cutter(), &op, &cancellation);
        let stands = |depth: f64, at: Point2| {
            stock_section(&ctx, &tilted, depth)
                .unwrap()
                .signed_clearance(at)
                > 0.
        };
        for v in [0., 0.4, -0.4] {
            let at = Point2::new(0., v);
            assert!(
                !stands(0.5 * error, at),
                "re-cut a swept floor at {v}, {level_tilt}"
            );
            assert!(
                stands(-0.5 * error, at),
                "missed the floor at {v}, {level_tilt}"
            );
        }
    }
}

/// #483, #522: two cuts leaning either way off the level's axis leave a
/// cusp along their seam. Where its crest stands above the plane by less
/// than the sampling error, neither cut swept the cell over it, so it is
/// stock however the samples read it; the crest is real material that a
/// tool at this level meets. A crest wholly below the band is not.
#[test]
fn a_cusp_between_two_cuts_on_other_axes_stands_at_its_crest() {
    let (blank, tool, tools) = coupon();
    let op = OpId("roughing".into());
    let cancellation = CancellationToken::default();
    let origin = Point3::new(3., 1., 2.6);
    let chart = PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, origin).unwrap());
    let error = blank.sampling_error();
    // Each flat end leaves a face falling away from the seam at Y 1 with
    // slope `t`, through the crest `height` above the level's plane.
    let t = chipwise_trig::tan(0.25);
    let offset = 0.6;
    let cusp = |height: f64| {
        let tip = |side: f64| origin + Vec3::new(0., side * offset, height - t * offset);
        let first = cut_along_x(&blank, &tools, tip(1.), Vec3::new(0., t, 1.));
        cut_along_x(&first, &tools, tip(-1.), Vec3::new(0., -t, 1.))
    };
    for (height, expected) in [
        (0.5 * error, true),
        (0.1 * error, true),
        (-3. * error, false),
    ] {
        let stock = cusp(height);
        let ctx = context(&chart, &stock, tool.cutter(), &op, &cancellation);
        let section = stock_section(&ctx, &stock, 0.).unwrap();
        assert_eq!(
            section.signed_clearance(Point2::ZERO) > 0.,
            expected,
            "crest {height}"
        );
    }
}

/// #483: a plate thinner than the sampling error lying across the level's
/// plane, with air above and below it beyond the error, is stock, as the
/// read along the level's axis always found it, and at a level the plate
/// lies wholly below or wholly above by more than the error it is not
/// standing there, or is, as before.
#[test]
fn a_plate_thinner_than_the_sampling_error_across_a_level_is_stock() {
    let half = 0.005;
    let plate = Aabb3 {
        min: Point3::new(0., 0., 2. - half),
        max: Point3::new(6., 2., 2. + half),
    };
    let analytic = AnalyticStock::new(StockBlank::Box(plate), 0.05).unwrap();
    let stock = DexelStock::from_analytic(
        &analytic,
        DexelSettings {
            spacing: Some(0.04),
            finish_tolerance: 0.05,
        },
    )
    .unwrap();
    let error = stock.sampling_error();
    assert!(error > 2. * half);
    let tool = tool();
    let op = OpId("roughing".into());
    let cancellation = CancellationToken::default();
    let chart = PlaneChart::new(Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 0.).unwrap());
    let ctx = context(&chart, &stock, tool.cutter(), &op, &cancellation);
    let clip = Aabb2 {
        min: Point2::new(1., 0.5),
        max: Point2::new(5., 1.5),
    };
    let at = Point2::new(3., 1.);
    let read = |depth: f64| {
        (
            standing_above(&ctx, &stock, depth, Some(clip), 0.05)
                .unwrap()
                .signed_clearance(at)
                > 0.,
            stock_section(&ctx, &stock, depth)
                .unwrap()
                .signed_clearance(at)
                > 0.,
        )
    };
    assert_eq!(read(2.), (true, true));
    // Above the plate by more than the error: nothing stands.
    assert_eq!(read(2. + half + 2. * error), (false, false));
    // Below it by more than the error: the plate stands above the level,
    // though the level's own plane holds no stock.
    assert!(read(2. - half - 2. * error).0);
}

/// #483: a floor cut with a ball end mill on the level's axis is not flat,
/// and its cylinder above the ball does not reach the plane, so it proves
/// nothing: half the sampling error above its lowest point the level reads
/// it as stock, where a flat end mill's floor there is proven.
#[test]
fn a_ball_end_floor_just_below_a_level_is_not_proven() {
    let (blank, flat, mut tools) = coupon();
    let ball = ToolDefinition {
        definition: Tool {
            id: "flat".into(),
            kind: ToolKind::BallEndmill,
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
    .unwrap();
    let op = OpId("roughing".into());
    let cancellation = CancellationToken::default();
    let origin = Point3::new(3., 1., 2.6);
    let chart = PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, origin).unwrap());
    let depth = 0.5 * blank.sampling_error();
    let stands = |stock: &DexelStock| {
        let ctx = context(&chart, stock, flat.cutter(), &op, &cancellation);
        stock_section(&ctx, stock, depth)
            .unwrap()
            .signed_clearance(Point2::ZERO)
            > 0.
    };
    let by_flat = cut_along_x(&blank, &tools, origin, Vec3::Z);
    assert!(!stands(&by_flat));
    tools.insert(ToolId("flat".into()), ball);
    let by_ball = cut_along_x(&blank, &tools, origin, Vec3::Z);
    assert!(stands(&by_ball));
}

#[test]
fn axial_limit_is_inclusive_and_honours_cancellation() {
    let stock = AnalyticStock::new(box_stock(Point3::new(2., 2., 10.)), 0.05).unwrap();
    let part = Fixture::box_from_bounds("part", Point3::ZERO, Point3::ONE)
        .unwrap()
        .mesh;
    let family = PlanarLevels::new(&part);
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
    let family = PlanarLevels::new(&part);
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
    let family = PlanarLevels::new(&part);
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

/// #569: beside an open edge the tool centre has air as wide as the
/// narrowest strip the kernel enters, however thin the stock standing
/// there. A 24 x 20 x 6 plate tipped about X in the box blank round it
/// leaves a wedge of blank beside its lower side, `(6 - depth) tan(tilt)`
/// wide at a level; upright, a blank grown 0.6 mm leaves 0.6 mm. Each,
/// less the 0.3 mm allowance, is under the 0.75 mm a 6 mm tool needed
/// when the air was half its radius: the band was narrower than the
/// minimum clearing width and the strip was left at every level. The air
/// still ends where its margin does.
#[test]
fn open_stock_beside_a_wall_has_a_full_strip_of_air() {
    let tool = ToolDefinition {
        definition: Tool {
            id: "em6".into(),
            kind: ToolKind::FlatEndmill,
            geometry: Geometry {
                diameter: Some(6.0),
                shank_diameter: Some(6.0),
                flute_length: Some(12.0),
                ..Default::default()
            },
            stickout: Some(15.0),
            ..Default::default()
        },
        holder: None,
        tool_number: 1,
    }
    .assembly()
    .unwrap();
    let radius = 3.0;
    let room =
        chipwise_adaptive::min_strip_room(radius, chipwise_adaptive::min_clearing_width(radius));
    let op = OpId("open-edge".into());
    let cancellation = CancellationToken::default();
    // Tilt in degrees, level depth, and the blank grown sideways.
    for (tilt, depth, side) in [(28.0f64, 4.2, 0.0), (12.0, 3.0, 0.0), (0.0, 3.0, 0.6)] {
        let turn = DQuat::from_rotation_x(tilt.to_radians());
        let part = Fixture::box_from_bounds(
            "plate",
            Point3::new(-12.0, -10.0, 0.0),
            Point3::new(12.0, 10.0, 6.0),
        )
        .unwrap()
        .mesh
        .transformed(&Rigid::<Part, Part>::from_rotation_translation(turn, Point3::ZERO).unwrap())
        .unwrap();
        let (mut min, mut max) = (
            Point3::splat(f64::INFINITY),
            Point3::splat(f64::NEG_INFINITY),
        );
        for x in [-12.0, 12.0] {
            for y in [-10.0, 10.0] {
                for z in [0.0, 6.0] {
                    let p = turn * Vec3::new(x, y, z);
                    min = min.min(p);
                    max = max.max(p);
                }
            }
        }
        let grow = Vec3::new(0.0, side, 0.0);
        let stock = AnalyticStock::new(
            StockBlank::Box(Aabb3 {
                min: min - grow,
                max: max + grow,
            }),
            0.05,
        )
        .unwrap();
        let chart = PlaneChart::new(
            Rigid::<Chart, Part>::from_rotation_translation(turn, Point3::ZERO).unwrap(),
        );
        let family = PlanarLevels::new(&part);
        let ctx = context(&chart, &stock, tool.cutter(), &op, &cancellation);
        let level = RoughingLevel {
            depth,
            top: depth + 4.0,
        };
        let section = family.section(&ctx, level, &PARAMS).unwrap();
        let case = format!("{tilt}° at {depth}");
        // The blank's edge below the plate's lower side, and the strip of it
        // beyond the allowance.
        let edge = -10.0 - side - (6.0 - depth) * chipwise_trig::tan(tilt.to_radians());
        let strip = -10.0 - PARAMS.radial_allowance - edge;
        assert!((0.25..0.75).contains(&strip), "{case}: {strip}");
        let beside = Point2::new(0.0, edge + 0.5 * strip);
        assert!(section.removable.signed_clearance(beside) > 0.0, "{case}");
        // The widest disc the centre domain holds across the band of air.
        let across = |y: f64| section.centre_domain.signed_clearance(Point2::new(0.0, y));
        let widest = (0..1000)
            .map(|k| across(edge - 0.01 * f64::from(k)))
            .fold(f64::NEG_INFINITY, f64::max);
        // Less the allowance's reserve, a few hundredths; with half the
        // radius of air it was 0.47 mm short.
        assert!(widest >= 0.5 * (room + strip) - 0.05, "{case}: {widest}");
        // The air ends at its margin from the section, which stands within
        // a few sampling pitches of the blank.
        let margin = air_margin(radius, TOLERANCE.total().min(0.1));
        assert!(across(edge - margin + 0.3) > 0.0, "{case}");
        assert!(across(edge - margin - 0.3) < 0.0, "{case}");
    }
}

#[test]
fn bore_reservations_follow_actual_cut_depth_and_diameter_in_the_level_frame() {
    let (_, _, tools) = coupon();
    let origin = Point3::new(3., 3., 2.);
    let analytic = AnalyticStock::new(box_stock(Point3::new(6., 6., 5.)), 0.05).unwrap();
    let blank = DexelStock::from_analytic(
        &analytic,
        DexelSettings {
            spacing: Some(0.08),
            finish_tolerance: 0.05,
        },
    )
    .unwrap();
    let bore = PlanarBore::cylinder(Point2::ZERO, 0.8, 1., -3.);
    for tilt in [0., 0.35] {
        let turn = DQuat::from_rotation_x(tilt);
        // An earlier slot, on a different trajectory to a drill, can open
        // the required volume all the same. Test a fresh and a partial
        // column too, independently of the operation's label.
        let after = cut_along_x(&blank, &tools, origin, turn * Point3::Z);
        let opened = |stock: &dyn StockView, depth, bore: &PlanarBore| {
            let frame =
                PlaneFrame::from_rotation_translation(turn, origin + turn * (Point3::Z * depth))
                    .unwrap();
            opened_bore(stock, frame, depth, 2., bore, 0.001)
        };
        assert!(!opened(&blank, 0.1, &bore));
        assert!(opened(&after, 0.1, &bore));
        assert!(!opened(&after, -0.25, &bore));
        assert!(!opened(
            &after,
            0.1,
            &PlanarBore::cylinder(Point2::new(0., -0.9), 1.3, 1., -3.)
        ));
        assert!(!opened(&after, 1., &bore));
    }
}

#[test]
fn reserve_a_bore_that_opens_into_an_adjacent_pocket() {
    let shadow = Region2::rectangle(Point2::new(0.0, -4.0), Point2::new(7.0, 4.0)).unwrap();
    let bore = PlanarBore::cylinder(Point2::new(-1.0, 0.), 2., 0., -4.);
    let options = OffsetOptions {
        tolerance_mm: 0.001,
    };
    let bores = [&bore];
    let protected = |depth| {
        reserve_bores(
            shadow.clone(),
            if bore.in_reach(depth, 2.0) {
                &bores
            } else {
                &[]
            },
            0.0,
            options,
        )
        .unwrap()
    };
    let inside_bore = bore.centre - 1.9 * Point2::X;
    let just_outside = bore.centre - 2.1 * Point2::X;
    assert!(protected(1.0).signed_clearance(inside_bore) < 0.0);
    assert!(protected(-5.0).signed_clearance(inside_bore) > 0.0);
    assert!(protected(-5.0).signed_clearance(just_outside) < 0.0);
    assert!(protected(-7.0).signed_clearance(inside_bore) < 0.0);
}

#[test]
fn regional_levels_follow_directional_stock_under_remounting() {
    let part = Fixture::box_from_bounds("floor", Point3::ZERO, Point3::ONE)
        .unwrap()
        .mesh;
    let family = PlanarLevels::new(&part);
    let region = Region2::rectangle(Point2::ZERO, Point2::ONE).unwrap();
    let op = OpId("regional".into());
    let cancellation = CancellationToken::default();
    let tool = tool();
    for turn in [DQuat::IDENTITY, DQuat::from_rotation_x(FRAC_PI_4)] {
        let origin = Point3::new(3., 4., -2.);
        let chart = PlaneChart::new(Rigid::from_rotation_translation(turn, origin).unwrap());
        let stock = AnalyticStock::new(
            StockBlank::Cylinder {
                start: origin,
                end: origin + turn * (Vec3::Z * 3.5),
                radius: 5.,
            },
            0.02,
        )
        .unwrap();
        let mut ctx = context(&chart, &stock, tool.cutter(), &op, &cancellation);
        ctx.region = Some(&region);
        let levels = family.levels(&ctx, &PARAMS).unwrap();
        assert_eq!(levels.len(), 3, "{levels:?}");
        assert!((levels[0].top - 3.5).abs() < 1e-9);
        assert!((levels[0].depth - 2.3).abs() < 1e-9);
        // An open chart limit retains its requested allowance even when
        // the clearance needed over a modeled shelf is greater.
        let through = RoughingParams {
            floor: 0.,
            bottom_allowance: 0.001,
            min_floor_clearance: 0.02,
            ..PARAMS
        };
        let open = family.levels(&ctx, &through).unwrap();
        assert_eq!(open.last().unwrap().depth, 0.001);
        assert_eq!(through.floor_stop(0.), 0.02);
        assert_eq!(through.floor_stop(-0.5), 0.001);
        // A loose enclosure must not turn a floor below the blank into a valid cut.
        let below = RoughingParams {
            floor: -1.,
            ..PARAMS
        };
        assert_eq!(
            family.levels(&ctx, &below).unwrap_err().kind,
            PlanErrorKind::InvalidInput
        );
    }
}

/// An interrupted bore spans two terraces. Its wall, retained in two
/// different faces, has an opening plane through its diameter. A rigid
/// remount must preserve the chord and both limiting sections.
#[test]
fn a_split_mouth_closes_only_the_wall_that_reaches_each_level() {
    use chipwise_geom::{FaceInfo, MeshBuildOptions, SurfaceHint};
    let c = Point2::new(6.2, -4.8);
    for rot in [
        DQuat::IDENTITY,
        DQuat::from_rotation_y(0.8) * DQuat::from_rotation_z(0.37),
    ] {
        let origin = Point3::new(-23., 74., 11.);
        let frame = PlaneFrame::from_rotation_translation(rot, origin).unwrap();
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        let mut face_of = Vec::new();
        let mut faces = Vec::new();
        let mut plane = |id, normal: Point3, point: Point3| {
            let normal = Unit3::new(rot * normal).unwrap();
            faces.push(FaceInfo {
                id: FaceId(id),
                hint: SurfaceHint::Plane {
                    normal,
                    offset_mm: normal.get().dot(origin + rot * point),
                },
            });
        };
        plane(15, -Point3::Y, c.extend(1.));
        plane(16, Point3::Z, c.extend(4.));
        plane(17, Point3::Z, c.extend(1.));
        for id in [13, 14] {
            faces.push(FaceInfo {
                id: FaceId(id),
                hint: SurfaceHint::Freeform,
            });
        }
        // Every sector has a lower wall. Only the +Y half continues
        // to the upper deck. Weld the vertical seams to the riser.
        for i in 0..16 {
            let dir = Point2::from_angle(i as f64 * std::f64::consts::PI / 8.);
            for (r, z) in [(2., -3.), (2., 1.), (2., 4.), (3., 1.), (3., 4.)] {
                vertices.push(origin + rot * (c + r * dir).extend(z));
            }
            let a = i * 5;
            let b = (i + 1) % 16 * 5;
            let mut quad = |id, a, b, c, d| {
                triangles.extend([[a, b, c], [c, d, a]]);
                face_of.extend([FaceId(id); 2]);
            };
            quad(if i < 8 { 13 } else { 14 }, a + 1, b + 1, b, a);
            if i < 8 {
                quad(13, a + 2, b + 2, b + 1, a + 1);
                quad(16, b + 2, a + 2, a + 4, b + 4);
            } else {
                quad(17, b + 1, a + 1, a + 3, b + 3);
            }
            if i == 0 {
                quad(15, a + 2, a + 1, a + 3, a + 4);
            }
            if i == 8 {
                quad(15, a + 1, a + 2, a + 4, a + 3);
            }
        }
        let mesh = TriMesh::new(
            vertices,
            triangles,
            face_of,
            faces,
            MeshBuildOptions::default(),
        )
        .unwrap();
        let bore = || PlanarBore::cylinder(c, 2., 4., -3.);
        let support = |id| mesh.faces().iter().find(|f| f.id == id).map(|f| f.hint);
        let wall = bore().with_wall(&mesh, frame, &[FaceId(14), FaceId(13)], support);
        let mut caps = Vec::new();
        assert!(!wall.close_exposed_rim(0.99, 0.001, &mut caps));
        assert!(wall.close_exposed_rim(1.01, 0.001, &mut caps));
        let plug = Region2::union_triangles(
            &caps,
            OffsetOptions {
                tolerance_mm: 0.001,
            },
        )
        .unwrap();
        // A through-drill still owns the stock up to the standing wall.
        assert!((plug.signed_clearance(c + Point2::Y * 0.5) - 0.5).abs() < 0.002);
        assert!((plug.signed_clearance(c - Point2::Y * 0.5) + 0.5).abs() < 0.002);
        assert!(
            !bore()
                .with_wall(&mesh, frame, &[FaceId(14)], support)
                .close_exposed_rim(2., 0.001, &mut Vec::new())
        );
        assert!(
            !PlanarBore::cylinder(c, 3., 4., -3.)
                .with_wall(&mesh, frame, &[FaceId(13), FaceId(14)], support)
                .close_exposed_rim(2., 0.001, &mut Vec::new())
        );
        // Identical trim points alone cannot certify a planar riser.
        assert!(
            !bore()
                .with_wall(&mesh, frame, &[FaceId(14), FaceId(13)], |id| (id
                    != FaceId(15))
                .then(|| support(id))
                .flatten())
                .close_exposed_rim(2., 0.001, &mut Vec::new())
        );
    }
}

#[test]
fn a_bounded_projection_keeps_a_shelf_within_its_axial_error() {
    let orient = DQuat::from_rotation_x(0.37);
    let origin = Point3::new(3.0, -2.0, 7.0);
    let chart = PlaneChart::new(Rigid::from_rotation_translation(orient, origin).unwrap());
    let part_frame = Rigid::<Part, Part>::from_rotation_translation(orient, origin).unwrap();
    let axis = orient * Vec3::Z;
    let stock = AnalyticStock::new(
        StockBlank::Cylinder {
            start: origin,
            end: origin + 4.0 * axis,
            radius: 10.0,
        },
        0.05,
    )
    .unwrap();
    let shelf = |top| {
        Fixture::box_from_bounds(
            "retained shelf",
            Point3::new(-2.0, -1.0, 0.0),
            Point3::new(2.0, 1.0, top),
        )
        .unwrap()
        .mesh
        .transformed(&part_frame)
        .unwrap()
    };
    let part = shelf(2.001);
    let projection = shelf(1.997);
    let ordinary = PlanarLevels::new(&part);
    let bounded = PlanarLevels::new(&part).with_projection(&projection, 0.00401);
    let tool = tool();
    let op = OpId("bounded-shadow".into());
    let cancellation = CancellationToken::default();
    let ctx = context(&chart, &stock, tool.cutter(), &op, &cancellation);
    let level = RoughingLevel {
        depth: 2.0,
        top: 3.0,
    };
    let original = ordinary.section(&ctx, level, &PARAMS).unwrap();
    let refined = bounded.section(&ctx, level, &PARAMS).unwrap();
    let radius = tool.cutter().profile().max_radius();
    let allowance = PARAMS.radial_allowance;
    assert!(refined.protected.signed_clearance(Point2::ZERO) > 0.0);
    assert!(
        refined
            .wall_offset
            .signed_clearance(Point2::new(2.0 + allowance + radius, 0.0))
            > 0.0
    );
    let excess = Point2::new(2.0 + allowance + 0.013, 0.0);
    assert!(original.protected.signed_clearance(excess) > 0.0);
    assert!(refined.protected.signed_clearance(excess) < 0.0);

    for allowance in [0.0, 0.002, 0.00401] {
        let params = RoughingParams {
            bottom_allowance: allowance,
            ..PARAMS
        };
        let ordinary = ordinary.section(&ctx, level, &params).unwrap();
        let bounded = bounded.section(&ctx, level, &params).unwrap();
        assert_eq!(bounded.protected, ordinary.protected);
        assert_eq!(bounded.centre_domain, ordinary.centre_domain);
    }
}
