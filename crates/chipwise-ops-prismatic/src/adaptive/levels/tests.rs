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

/// A floor cut flat on the level's own axis proves itself at any angle, and
/// is not cut again. A skim of it standing above the plane by less than
/// the sampling error is stock on every axis (#483).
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
            stock_section(&ctx, &stock, depth).unwrap().signed_clearance(at) > 0.,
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
        let family = PlanarLevels { part: &part };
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

/// The wall of a bore of radius 2 about (-1, 0), from -4 up to 0 where it
/// lies in x < -1 and only up to -2 beyond: a hole whose rim breaks out onto
/// a step 2 below its mouth. In the part frame `place` maps the chart to.
fn broken_out_wall(place: Rigid<Chart, Part>) -> TriMesh {
    const SEGMENTS: usize = 48;
    let centre = Point2::new(-1.0, 0.0);
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for i in 0..SEGMENTS {
        let angle = |i: usize| i as f64 / SEGMENTS as f64 * std::f64::consts::TAU;
        let (a, b) = (angle(i), angle(i + 1));
        let mid = 0.5 * (a + b);
        let top = if mid.cos() < 0.0 { 0.0 } else { -2.0 };
        let at = |angle: f64, z| {
            let p = centre + 2.0 * Point2::new(angle.cos(), angle.sin());
            place
                .apply_point(PointIn::new(Point3::new(p.x, p.y, z)))
                .into_inner()
        };
        let base = vertices.len() as u32;
        vertices.extend([at(a, -4.0), at(b, -4.0), at(b, top), at(a, top)]);
        triangles.extend([[base, base + 1, base + 2], [base, base + 2, base + 3]]);
    }
    let count = triangles.len();
    TriMesh::new(
        vertices,
        triangles,
        vec![FaceId(7); count],
        vec![chipwise_geom::FaceInfo {
            id: FaceId(7),
            hint: chipwise_geom::SurfaceHint::Freeform,
        }],
        Default::default(),
    )
    .unwrap()
}

/// A bore keeps what its wall encloses above the tip and no more: below the
/// step the whole disc, between the step and the mouth only the side whose
/// wall still stands, above the mouth nothing. The flutes reach a bore
/// below them, and a bore without wall faces keeps its whole disc. The same
/// in a chart turned and moved in the part.
#[test]
fn a_bore_keeps_only_what_its_wall_encloses_above_the_tip() {
    let options = OffsetOptions {
        tolerance_mm: 0.001,
    };
    let bore = PlanarBore {
        centre: Point2::new(-1.0, 0.0),
        radius: 2.0,
        top: 0.0,
        bottom: -4.0,
        walls: vec![FaceId(7)],
    };
    let nominal = PlanarBore {
        walls: Vec::new(),
        ..bore.clone()
    };
    let walled = bore.centre - 1.5 * Point2::X;
    let open = bore.centre + 1.5 * Point2::X;
    let beside_chord = bore.centre + 0.5 * Point2::X;
    for (turn, origin) in [
        (DQuat::IDENTITY, Point3::ZERO),
        (
            DQuat::from_rotation_x(0.5) * DQuat::from_rotation_z(1.1),
            Point3::new(3.0, -2.0, 7.0),
        ),
    ] {
        let place = Rigid::from_rotation_translation(turn, origin).unwrap();
        let mesh = broken_out_wall(place);
        let at = |depth: f64| {
            Rigid::from_rotation_translation(turn, origin + turn * (Vec3::Z * depth)).unwrap()
        };
        let reserved = |bore: &PlanarBore, depth: f64, tool_radius: f64| {
            let bores = [bore.clone()];
            let extents = bore_extents(&bores, &mesh, at(depth), depth, 2.0, 0.001);
            reserve_bores(Region2::default(), &extents, tool_radius, options).unwrap()
        };
        let kept = |region: &Region2, point| region.signed_clearance(point) > 0.0;
        let between = reserved(&bore, -1.0, 0.0);
        assert!(kept(&between, walled) && !kept(&between, open));
        // The cutter's edge stays off the walled side, not off the open one.
        let keep_out = reserved(&bore, -1.0, 1.0);
        assert!(kept(&keep_out, beside_chord) && !kept(&keep_out, open));
        for depth in [-3.0, -5.0] {
            let whole = reserved(&bore, depth, 0.0);
            assert!(kept(&whole, walled) && kept(&whole, open), "{depth}");
        }
        for depth in [0.5, -7.0] {
            assert!(
                reserved(&bore, depth, 0.0).components().is_empty(),
                "{depth}"
            );
        }
        let nominal = reserved(&nominal, -1.0, 0.0);
        assert!(kept(&nominal, walled) && kept(&nominal, open));
    }
}

#[test]
fn regional_levels_follow_directional_stock_under_remounting() {
    let part = Fixture::box_from_bounds("floor", Point3::ZERO, Point3::ONE)
        .unwrap()
        .mesh;
    let family = PlanarLevels { part: &part };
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
