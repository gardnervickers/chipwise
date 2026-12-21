use crate::spec::OpKind;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    time::Instant,
};

use chipwise_camcheck::{
    Case, Operation as CheckedOperation, ToolDefinition, benchmark::report_plan_budget, gate,
    posted::PostedCase,
};
use chipwise_camcore::chart::PlaneChart;
use chipwise_dexel::stock::StockShape;
use chipwise_kinematics::lower::LowerControl;
use chipwise_post::tcp;
use chipwise_report::{ReportInput, build_model};
use chipwise_toolpath::{CycleKind, Span, ValidateOptions};
use serde_json::{Value, json};

use super::*;
use crate::{
    Job, OperationTargets, Part, Planned, Planner as JobPlanner, Setup, SetupProgram, Stock,
    Workholding, analyse_step, chain, effective_tool_library,
    engine::{
        NextRegistry,
        environment::{ProgramGeometry, assembly, import_library, setup_mount, tool_definition},
    },
};

const BRACKET: &[u8] = include_bytes!("../../../../../cam/samples/bracket.step");
const MANIFOLD: &[u8] = include_bytes!("../../../../../cam/samples/manifold.step");
const MOLD: &[u8] = include_bytes!("../../../../../cam/samples/mold.step");
const SPACING: f64 = 0.25;
const COLD_PLAN_BUDGET_MS: f64 = 1_000.0;

#[test]
fn walls_and_bores_share_only_the_selected_cylindrical_stage() {
    use super::super::modeled_wall::CircularWall;
    use chipwise_geom::{Rigid, glam::DQuat, plane2d::Contour2};

    let part = analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/bores.step"
    ))
    .unwrap();
    let model = part.model.as_ref().unwrap();
    let mesh = model.prepared_mesh(false).unwrap();
    // The right hole has a counterbore over a through pilot. The blind
    // pocket on the left must stay separate despite its greater diameter.
    for (x, z, radius, depth, reversed) in [
        (-11., 12., 8., 6., false),
        (11., 12., 7., 4., false),
        (11., 8., 3., 8., false),
        (11., 0., 3., 8., true),
    ] {
        let face = model
            .faces()
            .find(|face| face.radius == Some(radius))
            .unwrap();
        let ids = [face.id];
        let feature = part.analysis["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                f["family"] == "holes" && f["faces"].as_array().unwrap().contains(&json!(face.id))
            })
            .unwrap();
        let mouth = Point3::new(x, 0., z);
        let axis = if reversed { -Unit3::Z } else { Unit3::Z };
        let rotation = if reversed {
            DQuat::from_rotation_x(std::f64::consts::PI)
        } else {
            DQuat::IDENTITY
        };
        let frame = Rigid::from_rotation_translation(rotation, mouth).unwrap();
        let guide =
            Contour2::from_bulges(&[[radius, 0., 1.], [-radius, 0., 1.]], true, 1e-8).unwrap();
        let wall =
            CircularWall::resolve(&guide, &part.analysis["faces"], &ids, frame, None).unwrap();
        let mill = |p, a, dz, r| {
            milled_opening(
                &part,
                &mesh,
                feature,
                RemovalCylinder::new(p, a, dz, r).unwrap(),
            )
        };
        for requested in [1.5, depth, depth + 2.] {
            let bore = mill(mouth, axis, requested, radius).unwrap();
            let ring = wall.opening(&part, &mesh, 0., -requested).unwrap();
            for proof in [bore, ring] {
                assert!(proof.mouth().distance(mouth) < 1e-8);
                assert!((proof.depth_mm() - requested.min(depth)).abs() < 1e-8);
                assert!((proof.radius_mm() - radius).abs() < 1e-8);
                assert_eq!(proof.point_mm(), 0.);
            }
        }
        assert!(mill(mouth, axis, depth, radius + 0.1).is_none());
        assert!(mill(mouth + Point3::X * 0.05, axis, depth, radius).is_none());
        let tilted = Unit3::new(axis.get() + Point3::Y * 0.001).unwrap();
        assert!(mill(mouth, tilted, depth, radius).is_none());
    }
}

#[test]
fn milled_blind_opening_stops_before_a_modeled_drill_point() {
    let part = analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/step-holes.step"
    ))
    .unwrap();
    let mesh = part.model.as_ref().unwrap().prepared_mesh(false).unwrap();
    let feature = part.analysis["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|feature| feature["record"]["bottom"] == "drill_point")
        .unwrap();
    let mouth = Point3::new(-10., 7., 20.);
    let requested = RemovalCylinder::new(mouth, Unit3::Z, 12., 2.1).unwrap();
    let bore = milled_opening(&part, &mesh, feature, requested).unwrap();
    assert_eq!((bore.depth_mm(), bore.point_mm()), (8., 0.));
    let drill = modeled_bore(&part, &mesh, feature, mouth, Unit3::Z, 4.2, 8.);
    assert!(drill[0].point_mm() > 1.);
}

#[test]
fn axial_nominal_tap_uses_the_selected_wall_and_the_authored_pilot() {
    let part = analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/bores.step"
    ))
    .unwrap();
    let pilot = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|face| face["kind"] == "cylinder" && face["radius"] == 3.)
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let operation = Operation {
        overrides: serde_json::from_value(json!({"tap_drill_mm":5.0,"pitch_mm":1.0})).unwrap(),
        targets: Some(OperationTargets {
            faces: vec![pilot],
            ..Default::default()
        }),
        ..Operation::new(OpKind::Tap)
    };
    let setup = json!({"id":"top","rotation":[[1,0,0],[0,1,0],[0,0,1]],
        "origin_model":[0,0,12],"stock":{"min":[-22,-15,-12],"max":[22,15,0]}});
    let surface = crate::operation_targets::SurfaceTargets::new(&part, &setup);
    let result = crate::operation_targets::geometry(&operation, &[], &surface).unwrap();
    assert_eq!(result["centers"], json!([[11., 0.]]), "{result}");
    assert_eq!(result["major"], 6.0);
    assert_eq!(result["start_diameter"], 5.0);
    assert_eq!(result["top_z"], -4.0);
    assert_eq!(result["through"], true);
}

#[test]
fn a_pointed_drill_honors_the_detected_cone_and_usable_exit() {
    let parameters = Operation::new(OpKind::Holes);
    let drill = |geometry: Value| {
        Dimensions::read(
            &geometry,
            PlanOperation::unrecorded(&parameters),
            HoleKind::Drilling,
            -20.,
            Some(-19.),
            4.,
            Some(120_f64.to_radians()),
            1.,
            None,
        )
        .unwrap()
    };
    let blind = drill(json!({"diameter":4.0,"top_z":0.0,"bottom_z":-10.0,
        "bottom":"drill_point","tip_limit_z":-10.7}));
    assert_eq!(blind.tip_depth, Some(10.7));
    let through = drill(json!({"diameter":4.0,"top_z":0.0,"bottom_z":-10.0,
        "bottom":"through","exit_clear_mm":0.5}));
    assert_eq!(through.tip_depth, Some(10.3));
}

#[test]
fn blind_drill_depth_measures_full_diameter_or_tip_without_a_breakthrough() {
    // #64: a 6 mm, 118 degree drill in a 20 mm deep blind hole.
    let setup = json!({
        "origin_model": [0.0, 0.0, 0.0],
        "rotation": [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        "stock": {"min": [-50.0, -50.0, -30.0], "max": [50.0, 50.0, 2.0]},
        "part_bounds": {"min": [-45.0, -45.0, -25.0], "max": [45.0, 45.0, 0.0]},
    });
    let kind = crate::engine::spec::targets::HOLES;
    let tip_travel = |full_diameter_at_bottom: bool| {
        let mut operation = Operation::new(kind);
        operation.overrides.insert(
            heights::KEY.into(),
            json!({"bottom": {"from": "holeTop", "offset": -12},
                "drillTipThroughBottom": full_diameter_at_bottom}),
        );
        let resolved = heights::resolve_for(kind, &operation.overrides, &setup).unwrap();
        Dimensions::read(
            &json!({"diameter": 6.0, "top_z": 0.0, "bottom_z": -20.0, "bottom": "flat"}),
            PlanOperation::unrecorded(&operation),
            HoleKind::Drilling,
            -30.,
            Some(-25.),
            6.,
            Some(118_f64.to_radians()),
            1.,
            resolved.as_ref(),
        )
        .unwrap()
        .tip_depth
        .unwrap()
    };
    // Point length of a 6 mm, 118 degree drill: 3 / tan(59 degrees).
    let point = 1.802_581_857_082_680_8;
    // 12 mm of full diameter takes about 13.80 mm of tip travel.
    let full = tip_travel(true);
    assert!((full - 13.80).abs() < 0.005, "{full}");
    // 12 mm of tip travel leaves about 10.20 mm of full diameter.
    let tip = tip_travel(false);
    assert!((tip - 12.0).abs() < 1e-9, "{tip}");
    assert!((tip - point - 10.20).abs() < 0.005);
}

/// Stock 2..-30 around a part 0..-25, chart origin at the model origin.
fn upright_setup() -> Value {
    json!({
        "origin_model": [0.0, 0.0, 0.0],
        "rotation": [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        "stock": {"min": [-50.0, -50.0, -30.0], "max": [50.0, 50.0, 2.0]},
        "part_bounds": {"min": [-45.0, -45.0, -25.0], "max": [45.0, 45.0, 0.0]},
    })
}

fn hole_heights(value: Value) -> Option<Resolved> {
    let kind = crate::engine::spec::targets::HOLES;
    let mut overrides = serde_json::Map::new();
    overrides.insert(heights::KEY.into(), value);
    heights::resolve_for(kind, &overrides, &upright_setup()).unwrap()
}

#[test]
fn choosing_the_same_blind_bottom_preserves_the_point_limit() {
    let op = Operation::new(OpKind::Drilling);
    for (top, diameter, angle, bottom, point_room) in [
        (-1., 6.8, 118_f64, "flat", 0.),
        (-3., 4., 90., "drill_point", 0.7),
        (0., 3., 120., "unknown", 0.),
    ] {
        let floor = top - 20.;
        let group = json!({"diameter": diameter, "top_z":top, "bottom_z":floor,
            "bottom":bottom, "tip_limit_z":floor-point_room});
        let read = |settings| {
            Dimensions::read(
                &group,
                PlanOperation::unrecorded(&op),
                HoleKind::Drilling,
                -30.,
                Some(-25.),
                diameter,
                Some(angle.to_radians()),
                1.,
                hole_heights(settings).as_ref(),
            )
            .map(|d| d.tip_depth)
        };
        for settings in [
            json!({}),
            json!({"bottom":{"from":"holeBottom","offset":0.}}),
            json!({"bottom":{"from":"holeTop","offset":-20.}}),
        ] {
            assert_eq!(read(settings).unwrap(), Some(20. + point_room));
        }
        assert!(read(json!({"drillTipThroughBottom":true})).is_err());
        let shallow = read(json!({"bottom":{"from":"holeTop","offset":-10.}}))
            .unwrap()
            .unwrap();
        assert!(
            (shallow - 10. - diameter / (2. * chipwise_trig::tan(angle.to_radians() / 2.))).abs()
                < 1e-9
        );
    }
}

#[test]
fn spot_bottom_stops_the_point_in_each_holes_frame() {
    let setup = upright_setup();
    let tool = json!({"diameter": 6., "point_angle": 120.});
    let mut op = Operation::new(OpKind::Spot);
    for top in [0., -0.25] {
        let group = json!({"diameter": 4., "top_z": top, "bottom_z": -8.});
        for (bottom, expected) in [
            (json!({"from":"stockTop","offset":-2.65}), -0.65),
            (json!({"from":"holeTop","offset":-0.45}), top - 0.45),
            (json!({"from":"holeBottom","offset":7.3}), -0.7),
        ] {
            op.overrides
                .insert(heights::KEY.into(), json!({"bottom":bottom}));
            let heights = heights::resolve_for(op.kind, &op.overrides, &setup).unwrap();
            let dims = Dimensions::read(
                &group,
                PlanOperation::unrecorded(&op),
                HoleKind::SpotDrill,
                -30.,
                Some(-25.),
                6.,
                Some(120_f64.to_radians()),
                1.,
                heights.as_ref(),
            )
            .unwrap();
            let HoleStop::Tip { level_z } = dims.stop else {
                panic!("the spot bottom must control the point: {:?}", dims.stop);
            };
            assert!((level_z - expected).abs() < 1e-9);
            assert!((top - dims.tip_depth.unwrap() - expected).abs() < 1e-9);
            let (z, reference) =
                dimensions::drilling_depth(&op, &group, &tool, &setup, 1.).unwrap();
            assert_eq!(reference, "tip");
            assert!((z - expected).abs() < 1e-9);
        }
    }
}

#[test]
fn spot_depth_has_one_source_and_must_reach_the_mouth() {
    let setup = upright_setup();
    let group = json!({"diameter": 4., "top_z": -1., "bottom_z": -8.});
    let tool = json!({"diameter": 6., "point_angle": 90.});
    let mut op = Operation::new(OpKind::Spot);
    let tip = |op: &Operation| dimensions::drilling_depth(op, &group, &tool, &setup, 1.);
    assert!((tip(&op).unwrap().0 + 3.).abs() < 1e-9);
    op.overrides
        .insert(params::SPOT_DIAMETER.key().into(), json!(1.));
    assert!((tip(&op).unwrap().0 + 1.5).abs() < 1e-9);
    op.overrides.insert(
        heights::KEY.into(),
        json!({"bottom":{"from":"holeTop","offset":-0.8}}),
    );
    assert!(tip(&op).is_err());
    op.overrides.remove(params::SPOT_DIAMETER.key());
    op.overrides
        .insert(params::DEPTH_Z.key().into(), json!(-2.));
    assert!(tip(&op).is_err());
    op.overrides.remove(params::DEPTH_Z.key());
    op.overrides.insert(
        heights::KEY.into(),
        json!({"bottom":{"from":"stockTop","offset":-2.}}),
    );
    assert!(tip(&op).is_err());
}

#[test]
fn sizing_and_generation_bind_the_same_per_mouth_drill_stop() {
    let setup = upright_setup();
    let tool = json!({"diameter": 4., "point_angle": 90.});
    let mut op = Operation::new(OpKind::Drilling);
    op.overrides
        .insert(params::LEAVE_FLOORS.key().into(), json!(0.25));
    for top in [0.0, -3.0] {
        let group = json!({"diameter": 4., "top_z": top, "bottom_z": -18., "bottom": "flat"});
        for through in [false, true] {
            op.overrides.insert(
                heights::KEY.into(),
                json!({
                    "bottom": {"from": "holeTop", "offset": -8.},
                    "drillTipThroughBottom": through,
                }),
            );
            let (z, reference) =
                dimensions::drilling_depth(&op, &group, &tool, &setup, 1.).unwrap();
            assert_eq!(reference, if through { "full_diameter" } else { "tip" });
            assert!((z - (top - 7.75)).abs() < 1e-10);
            let heights = heights::resolve_for(op.kind, &op.overrides, &setup).unwrap();
            let dims = Dimensions::read(
                &group,
                PlanOperation::unrecorded(&op),
                HoleKind::Drilling,
                -30.,
                Some(-25.),
                4.,
                Some(90_f64.to_radians()),
                1.,
                heights.as_ref(),
            )
            .unwrap();
            assert_eq!(dims.modeled_floor, Some(-18.));
            assert_eq!(dims.bottom, Some(top - 8.));
            let tip = top - dims.tip_depth.unwrap() + 0.25;
            // A 90 degree point on a 4 mm drill adds exactly 2 mm of travel.
            assert!((tip - z + if through { 2. } else { 0. }).abs() < 1e-10);
        }
    }
    let group = json!({"diameter": 4., "top_z": 0., "bottom_z": -10., "bottom":"through"});
    op.overrides
        .insert(params::DEPTH_Z.key().into(), json!(-6.));
    let conflict = dimensions::drilling_depth(&op, &group, &tool, &setup, 1.).unwrap_err();
    assert!(conflict.contains("explicit tip depth"), "{conflict}");
    op.overrides.remove(heights::KEY);
    assert_eq!(
        dimensions::drilling_depth(&op, &group, &tool, &setup, 1.).unwrap(),
        (-5.75, "tip")
    );
}

/// As in Fusion, a drill feeds from the feed height, its cycle's R, and
/// moves to and between holes at the retract height. Without a feed height
/// the retract height is the R plane (#90, #106).
#[test]
fn cycles_feed_from_the_feed_height_and_travel_at_the_retract_height() {
    let levels = |value: Value, clearance| {
        let read = CycleLevels::read(hole_heights(value).as_ref(), clearance);
        (read.initial, read.r_plane, read.transfer_floor)
    };
    // Stock top is at 2.
    let retract = json!({"from": "stockTop", "offset": 6});
    assert_eq!(
        levels(json!({"retract": retract}), Some(20.0)),
        (Some(20.0), Some(RPlane::Level(8.0)), None)
    );
    // A feed height takes the R plane 6 - 1.5 mm down. The old R plane is
    // where the cycles start, return, and travel between holes.
    assert_eq!(
        levels(
            json!({"retract": retract, "feed": {"from": "stockTop", "offset": 1.5}}),
            Some(20.0)
        ),
        (Some(8.0), Some(RPlane::Level(3.5)), Some(8.0))
    );
    // A disabled feed height is no feed height.
    assert_eq!(
        levels(
            json!({"retract": retract, "feed": {"from": "disabled"}}),
            None
        ),
        (None, Some(RPlane::Level(8.0)), None)
    );
    // A retract height above each hole's own top has no single plane to
    // travel at: the cycles keep the planner's initial plane.
    let above_each = json!({"from": "holeTop", "offset": 3});
    assert_eq!(
        levels(json!({"retract": above_each}), Some(20.0)),
        (Some(20.0), Some(RPlane::AboveMouth(3.0)), None)
    );
    assert_eq!(
        levels(
            json!({"retract": above_each, "feed": {"from": "stockTop", "offset": 1.5}}),
            Some(20.0)
        ),
        (Some(20.0), Some(RPlane::Level(3.5)), None)
    );
    let unset = CycleLevels::read(None, Some(20.0));
    assert_eq!(
        (unset.initial, unset.r_plane, unset.transfer_floor),
        (Some(20.0), None, None)
    );
}

#[test]
fn a_drill_tip_through_the_bottom_adds_its_point_and_the_break_through() {
    // A 6 mm, 118 degree drill through a 10 mm plate, 5 mm of stock below.
    // Point length of a 6 mm, 118 degree drill: 3 / tan(59 degrees).
    let point = 1.802_581_857_082_680_8;
    let tip = |heights: Value, exit_clear: Value| {
        let mut group = json!({"diameter": 6.0, "top_z": 0.0, "bottom_z": -10.0,
            "bottom": "through"});
        group["exit_clear_mm"] = exit_clear;
        let read = Dimensions::read(
            &group,
            PlanOperation::unrecorded(&Operation::new(OpKind::Holes)),
            HoleKind::Drilling,
            -30.,
            Some(-10.),
            6.,
            Some(118_f64.to_radians()),
            1.,
            hole_heights(heights).as_ref(),
        )?;
        assert!(read.through);
        Ok::<_, String>(read.tip_depth.unwrap())
    };
    let through = json!({"drillTipThroughBottom": true, "breakThroughDepth": 0.5});
    let full = tip(through.clone(), Value::Null).unwrap();
    assert!((full - (10.0 + point + 0.5)).abs() < 1e-9, "{full}");
    // Without a break-through depth the operation's own breakthrough applies.
    let default = tip(json!({"drillTipThroughBottom": true}), Value::Null).unwrap();
    assert!((default - (10.0 + point + 1.0)).abs() < 1e-9, "{default}");
    // Off: the tip stops at the exit.
    let off = tip(json!({"drillTipThroughBottom": false}), Value::Null).unwrap();
    assert_eq!(off, 10.0);
    // 2 mm clear below the exit leaves 1.8 mm of room: not enough.
    let refused = tip(through, json!(2.0)).unwrap_err();
    assert!(
        refused.starts_with("The drill tip needs") && refused.ends_with("only 1.800 mm is clear."),
        "{refused}"
    );
}

#[test]
fn helical_breakthrough_uses_each_exit_and_keeps_automatic_and_zero_distinct() {
    let bore = |top: f64, exit: f64, stock_bottom, clear: Value, heights: Value| {
        let group = json!({"diameter": 8., "top_z": top, "bottom_z": exit,
            "bottom": "through", "exit_clear_mm": clear});
        let read = Dimensions::read(
            &group,
            PlanOperation::unrecorded(&Operation::new(OpKind::Holes)),
            HoleKind::Bore,
            stock_bottom,
            Some(-7.),
            4.,
            None,
            0.75,
            hole_heights(heights).as_ref(),
        )?;
        Ok::<_, String>(top - read.tip_depth.unwrap_or(read.depth))
    };
    let through = json!({"drillTipThroughBottom":true, "breakThroughDepth":0.2});
    // Both a flush exit and a backed exit need room through the blank.
    for (top, exit) in [(0., -7.), (-1., -4.)] {
        let z = bore(top, exit, -7., Value::Null, through.clone()).unwrap();
        assert!((z + 7.2).abs() < 1e-9);
    }
    // The 0.2 mm reserve below a bounded exit may shorten automatic travel
    // but cannot shorten an explicit request.
    assert_eq!(
        bore(0., -4., -7., json!(0.4), through.clone()).unwrap(),
        -4.2
    );
    assert!(
        bore(0., -4., -7., json!(0.399), through)
            .unwrap_err()
            .contains("0.199 mm is clear")
    );
    assert_eq!(bore(0., -4., -7., json!(0.3), json!({})).unwrap(), -4.1);
    assert_eq!(bore(0., -4., -7., Value::Null, json!({})).unwrap(), -7.);
    for (heights, expected) in [
        (json!({"drillTipThroughBottom":true}), -7.75),
        (
            json!({"drillTipThroughBottom":true, "breakThroughDepth":0.}),
            -7.,
        ),
        (json!({"drillTipThroughBottom":false}), -4.),
    ] {
        assert_eq!(bore(0., -4., -7., Value::Null, heights).unwrap(), expected);
    }
}

#[test]
fn helical_breakthrough_counts_thin_backing_and_records_non_z_stock_reads() {
    use crate::engine::stock_reads::{Reads, Recorder};
    use chipwise_geom::Aabb3;
    use chipwise_stockview::{DexelSettings, DexelStock, StockBlank};

    // Looking into the block along +X, the modeled pilot ends 0.04 mm
    // before the far face. Breakthrough is only 0.01 mm. Both distances
    // are below the sampling uncertainty of either resolution.
    let hole = Hole {
        mouth: Point3::new(0., 5., 5.),
        axis: -Unit3::X,
        depth_mm: 9.96,
        diameter_mm: 4.,
        through: true,
        thread_pitch_mm: None,
        thread: None,
        tip_depth_mm: None,
    };
    let frame = PlaneFrame::from_axes(hole.mouth, Unit3::Z, Unit3::Y, 1e-10).unwrap();
    for pitch in [0.5, 0.125] {
        let block = |width| {
            DexelStock::new(
                StockBlank::Box(Aabb3 {
                    min: Point3::ZERO,
                    max: Point3::new(width, 10., 10.),
                }),
                DexelSettings {
                    spacing: Some(pitch),
                    finish_tolerance: 0.01,
                },
            )
            .unwrap()
        };
        let blank = block(10.);
        let reads = Reads::new();
        let depth =
            bore_material_depth(&Recorder::new(&blank, &reads), &frame, &hole, 0., 0.01).unwrap();
        assert!((depth + 0.01 - 10.01).abs() < 1e-9, "{pitch} {depth}");
        let log = reads.finish().unwrap();
        assert!(log.holds(&blank));
        assert!(!log.holds(&block(9.96)));
    }
}

#[test]
fn helical_breakthrough_follows_the_remaining_pilot_backing_across_a_flip() {
    let part = analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/holes.step"
    ))
    .unwrap();
    // A 10 mm plate has a 5 mm through hole under a 9 x 3 seat. Cut
    // inside both diameters, then approach the pilot from the underside.
    let mut planner = JobPlanner::default();
    for (seat, diameter, tool, expected_z) in [
        (0., 8.5, "em6", 10.2),
        (3., 8.5, "em6", 7.2),
        (1., 8.5, "em6", 9.2),
        // An open centre leaves the surrounding ring to the back of the blank.
        (3., 3.4, "em2", 10.2),
        (3., 4.6, "em4", 7.2),
        (0., 8.5, "em6", 10.2),
    ] {
        let job = Job {
            workholding: Some(Workholding::None),
            stock: Stock::grown([0.; 3], [0.; 3]),
            setups: ["top", "bottom"]
                .map(|side| {
                    let mut setup = Setup {
                        id: side.into(),
                        axes: crate::SetupAxes::facing(side).unwrap(),
                        ..Setup::default()
                    };
                    setup.origin.xy = crate::OriginXY::Center;
                    setup
                })
                .into(),
            operations: vec![
                Operation {
                    id: "e6b1f9b1-65c9-499a-8d14-68b4cfa93942".into(),
                    enabled: seat > 0.,
                    setup: "top".into(),
                    overrides: serde_json::from_value(json!({"tool":tool})).unwrap(),
                    geometry: Some(json!({"centers":[[13.,0.]],"diameter":diameter,
                        "top_z":0.,"floor_z":-seat})),
                    ..Operation::new(OpKind::Counterbore)
                },
                Operation {
                    id: "326f4801-1802-4280-9cd1-fe14b9681359".into(),
                    setup: "bottom".into(),
                    overrides: serde_json::from_value(json!({"tool":"em4","heights":{
                        "drillTipThroughBottom":true,"breakThroughDepth":0.2}}))
                    .unwrap(),
                    geometry: Some(json!({"centers":[[13.,0.]],"diameter":4.6,
                        "top_z":0.,"bottom_z":-7.,"bottom":"through"})),
                    ..Operation::new(OpKind::Holes)
                },
            ],
            ..Default::default()
        };
        // A partially machined seat has no exact CAD floor. Its remaining
        // backing is sampled at stock resolution. Both endpoints are exact.
        let tolerance = if seat > 0. && seat < 3. {
            job.finish_tolerance_mm
        } else {
            1e-6
        };
        let result = planner
            .plan_preview_with_registry(&part, job, NextRegistry::production())
            .unwrap();
        for outcome in &result.operation_outcomes {
            if outcome["setup"] == "bottom" || seat > 0. {
                assert_eq!(outcome["status"], "planned", "{outcome:?}");
            }
        }
        let path = &result
            .programs
            .iter()
            .find(|program| program.setup == "bottom")
            .unwrap()
            .toolpaths[0];
        let reached = path.bounds().max.z;
        let bottom = result
            .operation_outcomes
            .iter()
            .find(|o| o["setup"] == "bottom")
            .unwrap()
            .intent()
            .unwrap();
        let crate::intent::Target::Holes(pilot) = &bottom.target else {
            panic!()
        };
        let (reference, cut) = pilot.sites().next().unwrap();
        assert_eq!(reference.mouth_z, 0.);
        assert_eq!(reference.modeled_floor_z, Some(-7.));
        assert_eq!(reference.bottom_z, Some(-7.));
        assert_eq!(reference.stop, HoleStop::BoreThrough { extra_mm: 0.2 });
        assert!((reference.stock_exit_z.unwrap() + expected_z - 0.2).abs() < tolerance);
        assert!((cut.tip_travel_mm - reached).abs() < 1e-6);
        let top = result
            .operation_outcomes
            .iter()
            .find(|o| o["setup"] == "top")
            .and_then(|o| o.intent());
        if seat > 0. {
            let top = top.unwrap();
            assert_eq!(top.kind, OpKind::Counterbore);
            let crate::intent::Target::Holes(enlargement) = &top.target else {
                panic!()
            };
            let (reference, cut) = enlargement.sites().next().unwrap();
            assert_eq!(reference.modeled_floor_z, Some(-seat));
            assert_eq!(cut.tip_travel_mm, seat);
            assert_eq!(cut.cut_diameter_mm, diameter);
        } else {
            assert!(top.is_none());
        }
        assert!(
            (reached - expected_z).abs() < tolerance,
            "seat Ø{diameter} × {seat}, reached {reached}"
        );
    }
}

#[test]
fn helical_breakthrough_checks_reach_and_fixtures_at_the_programmed_plane() {
    let part = analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/step-holes.step"
    ))
    .unwrap();
    // A pilot inside the 9 mm through hole in a 20 mm plate. The selected
    // mill has 22 mm of flute. Vary the backing gap on one warm planner.
    let mut setup = Setup::default();
    setup.origin.xy = crate::OriginXY::Center;
    let mut planner = JobPlanner::default();
    let mut plan = |extra: f64, gap: f64| {
        let job = Job {
            workholding: Some(Workholding::Plate),
            stock: Stock::grown([0.; 3], [0.; 3]),
            setups: vec![setup.clone()],
            operations: vec![Operation {
                id: "010e458f-5cb6-4d9d-97d6-87748173dc58".into(),
                setup: setup.id.clone(),
                overrides: serde_json::from_value(json!({"tool":"em6", "heights":{
                    "drillTipThroughBottom":true, "breakThroughDepth":extra}}))
                .unwrap(),
                geometry: Some(json!({"centers":[[-10.,-7.]], "diameter":6.6,
                    "top_z":0., "bottom_z":-20., "bottom":"through"})),
                ..Operation::new(OpKind::Holes)
            }],
            fixtures: serde_json::from_value(json!({"items":[{
                "id":"plate","kind":"box","seat":"stockBottom","stockBottomGap":gap,
                "center":[0.,0.],"size":[100.,100.],"zMin":-30.,"zMax":-20.
            }]}))
            .unwrap(),
            ..Default::default()
        };
        planner
            .plan_preview_with_registry(&part, job, NextRegistry::production())
            .unwrap()
    };
    let short = plan(2.5, 5.);
    let refused = &short.operation_outcomes[0];
    assert_eq!(refused["diagnostic"]["code"], "flute_length", "{refused:?}");
    assert!(
        refused["diagnostic"]["detail"]
            .as_str()
            .unwrap()
            .contains("22.50 mm")
    );
    for gap in [2., 0.1, 2.] {
        let result = plan(0.2, gap);
        let outcome = &result.operation_outcomes[0];
        if gap < 0.2 {
            assert_eq!(outcome["status"], "refused", "{outcome:?}");
            assert_eq!(
                outcome["diagnostic"]["code"], "fixture_clearance",
                "{outcome:?}"
            );
            continue;
        }
        assert_eq!(outcome["status"], "planned", "{outcome:?}");
        let path = &result.programs[0].toolpaths[0];
        assert!((path.bounds().min.z + 0.2).abs() < 1e-8, "{outcome:?}");
    }
}

#[test]
fn helical_breakthrough_refuses_blind_holes_and_competing_depths() {
    let check = |bottom: &str, overrides: Value| {
        let mut op = Operation::new(OpKind::Holes);
        op.overrides = overrides.as_object().unwrap().clone();
        let result = Dimensions::read(
            &json!({"diameter":8., "top_z":0., "bottom_z":-6., "bottom":bottom}),
            PlanOperation::unrecorded(&op),
            HoleKind::Bore,
            -6.,
            Some(-6.),
            4.,
            None,
            1.,
            hole_heights(json!({"drillTipThroughBottom":true, "breakThroughDepth":0.35})).as_ref(),
        );
        result.map(|dimensions| dimensions.tip_depth)
    };
    for bottom in ["flat", "unknown", "drill_point"] {
        assert!(
            check(bottom, json!({}))
                .unwrap_err()
                .contains("through hole")
        );
    }
    for request in [
        json!({"floor_z_mm":-5.}),
        json!({"floor_z_mm":-6.1}),
        json!({"depth_z_mm":-6.1}),
        json!({"bottom_allowance_mm":0.1}),
        json!({"stock_to_leave_mm":0.1}),
    ] {
        assert!(check("through", request.clone()).is_err(), "{request}");
    }
    assert_eq!(
        check("through", json!({"radial_allowance_mm":0.1})).unwrap(),
        Some(6.35)
    );
}

#[test]
fn tap_never_substitutes_thread_milling() {
    let tap = |mode: Option<&str>| {
        let mut operation = Operation::new(OpKind::Tap);
        if let Some(mode) = mode {
            operation
                .overrides
                .insert(params::TAP_MODE.key().into(), json!(mode));
        }
        kind(PlanOperation::unrecorded(&operation), &json!({}))
    };
    assert_eq!(tap(None), Ok(HoleKind::Tapping));
    // A machine capability or the geometry of a selected tool cannot
    // authorize changing an authored Tap into a milling operation.
    assert_eq!(
        kind(
            PlanOperation::unrecorded(&Operation::new(OpKind::Tap)),
            &json!({"type":"thread_mill","tooth_height": 0.5}),
        ),
        Ok(HoleKind::Tapping)
    );
    assert_eq!(tap(Some("rigid")), Ok(HoleKind::Tapping));
    assert!(
        tap(Some("threadMill"))
            .unwrap_err()
            .contains("Thread mill operation")
    );
    for (mode, process) in [
        ("floating", "floating holder"),
        ("floating_holder", "floating holder"),
        ("manual", "Manual tapping"),
    ] {
        let refusal = tap(Some(mode)).unwrap_err();
        assert!(
            refusal.contains(process) && refusal.contains("rigid tapping or thread milling"),
            "{refusal}"
        );
    }
}

#[test]
fn through_drill_extends_from_the_exit_instead_of_the_stock_floor() {
    let drill = |exit| {
        Dimensions::read(
            &json!({"diameter": 9., "top_z": -1., "bottom_z": exit, "bottom": "through"}),
            PlanOperation::unrecorded(&Operation::new(OpKind::Holes)),
            HoleKind::Drilling,
            -27.,
            Some(-26.),
            9.,
            Some(118_f64.to_radians()),
            1.,
            None,
        )
        .unwrap()
        .tip_depth
        .unwrap()
    };
    assert!(((-1. - drill(-18.)) - (-21.703872785624)).abs() < 1e-9);
    assert_eq!(-1. - drill(-25.), -27.);
    assert!(((-1. - drill(-26.)) - (-29.703872785624)).abs() < 1e-9);
}

#[test]
fn bracket_peck_drill_checks_the_vise_base_and_parallels() {
    let part = analyse_step(BRACKET).unwrap();
    let mut job = sample_job("bracket");
    job.workholding = Some(Workholding::Vise);
    job.setups[0].vise = Some(serde_json::from_value(json!({"underStockClearance":0.0})).unwrap());
    job.stock = Stock::grown([2., 2., 1.], [2., 2., 1.]);
    let mut planner = JobPlanner::default();
    let mut job = planner
        .plan_preview_with_registry(
            &part,
            crate::Planner::default()
                .with_suggested_setups(&part, job)
                .unwrap(),
            &NextRegistry::default(),
        )
        .unwrap()
        .job;
    let id = "top-holes-33937eacb67c3637";
    assert!(job.operations.iter().any(|op| op.id == id));
    for op in &mut job.operations {
        op.enabled = op.id == id;
    }

    let mut drill = NextRegistry::default();
    drill.register("holes", Planner);
    let mut plan = |job: Job| {
        planner
            .plan_preview_with_registry(
                &part,
                crate::Planner::default()
                    .with_suggested_setups(&part, job)
                    .unwrap(),
                &drill,
            )
            .unwrap()
    };
    // The hole's refusal names the fixture its stroke meets. The kept
    // contact carries the station on that plunge, independently of depth advice.
    let fixture_contact = |result: &crate::OperationOutcome| {
        let contact = &result.retained_contacts()[0];
        assert_eq!(contact.code.as_str(), "plan.hole_fixture_collision");
        assert_eq!(contact.class, chipwise_finding::Class::Collision);
        assert!(
            matches!(contact.body, Some(chipwise_finding::Body::Fixture(_))),
            "{contact:?}"
        );
        assert!(contact.source.is_some() && contact.blocks_post());
        assert_eq!(
            contact.cycle_stroke.unwrap().phase,
            chipwise_finding::CyclePhase::Plunge
        );
        assert!(contact.move_fraction.is_some());
        assert_eq!(contact.at.unwrap().frame, chipwise_finding::Frame::Part);
        assert!(contact.text().contains("fixture"), "{contact:?}");
    };
    let close = plan(job.clone());
    let result = close
        .operation_outcomes
        .iter()
        .find(|row| row["id"] == id)
        .unwrap();
    assert_eq!(result["status"], "planned", "{result:?}");
    fixture_contact(result);
    let location = &result["diagnostic"]["at"];
    assert_eq!(location["frame"], "setup", "{result:?}");
    let tip_z = location["xyz"][2].as_f64().unwrap();
    assert!((tip_z - (-29.703872785624)).abs() < 1e-9, "{result:?}");
    let crate::intent::Target::Holes(goal) = &result.intent().unwrap().target else {
        panic!()
    };
    assert_eq!(goal.cuts.kind, HoleKind::Drilling);
    assert!(goal.sites().len() > 0);
    for (reference, cut) in goal.sites() {
        assert_eq!(reference.modeled_floor_z, Some(-26.));
        assert!((reference.mouth_z - cut.tip_travel_mm - tip_z).abs() < 1e-9);
        // The drill's shoulder passes the selected exit by a millimetre.
        let shoulder = reference.mouth_z - cut.full_diameter_depth_mm.unwrap();
        assert!((shoulder + 27.).abs() < 1e-9);
    }
    assert_eq!(result["diagnostic"]["code"], "breakthrough_fixture");
    let raise = result["diagnostic"]["raiseMm"].as_f64().unwrap();
    assert!(raise > -27.0 - tip_z, "{result:?}");
    let limit = result["diagnostic"]["depthLimitZ"].as_f64().unwrap();
    assert!((-27.0..-26.0).contains(&limit), "{result:?}");

    let [x, y, _]: [f64; 3] = serde_json::from_value(location["xyz"].clone()).unwrap();
    job.setups[0].vise = Some(serde_json::from_value(json!({"underStockClearance":6.0})).unwrap());
    let with_parallels = |y: f64| {
        serde_json::from_value(json!({
            "items":[{"id":"parallel","kind":"box","min":[x-8.,y-2.,-33.],
                      "max":[x+8.,y+2.,-27.]}],
        }))
        .unwrap()
    };
    job.fixtures = with_parallels(y);
    let blocked = plan(job.clone());
    let result = blocked
        .operation_outcomes
        .iter()
        .find(|row| row["id"] == id)
        .unwrap();
    assert_eq!(result["status"], "planned", "{result:?}");
    fixture_contact(result);
    assert_eq!(&result["diagnostic"]["at"], location);
    assert_eq!(result["diagnostic"]["code"], "breakthrough_fixture");
    assert!(result["diagnostic"]["raiseMm"].is_null(), "{result:?}");
    assert_eq!(result["diagnostic"]["depthLimitZ"], limit);

    job.fixtures = with_parallels(y - 10.);
    let raised = plan(job.clone());
    let result = raised
        .operation_outcomes
        .iter()
        .find(|row| row["id"] == id)
        .unwrap();
    assert_eq!(result["status"], "planned", "{result:?}");
    assert!(raised.programs[0].toolpaths[0].spans.iter().any(|span| {
        matches!(span, Span::Cycle { cycle, .. } if cycle.kind == CycleKind::Peck)
    }));
    // The inspector shows the tip travel beside the depth the drill's full
    // diameter reaches; they differ by the height of its 118° point.
    let drilled = raised.job.operations.iter().find(|op| op.id == id).unwrap();
    let depths = &drilled.readouts["drillDepths"];
    let tool = drilled.calculated.as_ref().unwrap()["tool"]
        .as_str()
        .unwrap();
    let diameter = crate::cutting::default_library()["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == tool)
        .unwrap()["diameter"]
        .as_f64()
        .unwrap();
    let tip = depths["tipTravelMm"].as_f64().unwrap();
    let full = depths["fullDiameterMm"].as_f64().unwrap();
    let point = diameter / (2.0 * chipwise_trig::tan(59f64.to_radians()));
    assert!(full > 0.0 && (tip - full - point).abs() < 1e-9, "{depths}");

    for (key, depth) in [("depth_z_mm", -26.0), ("floor_z_mm", -24.0)] {
        let mut shallow_job = job.clone();
        let drill = shallow_job
            .operations
            .iter_mut()
            .find(|op| op.id == id)
            .unwrap();
        drill.overrides.insert(key.into(), json!(depth));
        let shallower = plan(shallow_job);
        let cycles: Vec<_> = shallower.programs[0].toolpaths[0]
            .spans
            .iter()
            .filter_map(|span| match span {
                Span::Cycle { cycle, .. } => Some(cycle),
                _ => None,
            })
            .collect();
        assert!(!cycles.is_empty(), "{key}");
        assert!(
            cycles.iter().all(|cycle| {
                cycle.kind == CycleKind::Drill && cycle.dwell_s.is_none() && cycle.peck.is_none()
            }),
            "{key}: {cycles:?}"
        );
    }
}

#[test]
fn fixture_threads_follow_spindle_sync_only_for_an_explicit_thread_callout() {
    let mut part = analyse_step(BRACKET).unwrap();
    assert!(crate::verification::threaded_holes(&part).is_empty());
    let holes: Vec<String> = part.analysis["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["family"] == "holes" && row["record"]["diameter"] == 4.2)
        .map(|row| row["id"].as_str().unwrap().into())
        .collect();
    assert_eq!(holes.len(), 3);
    for id in holes {
        part.analysis["resume"]["answers"][format!("hole.function:{id}")] = json!("tapped:M5x0.8");
    }
    let mut planner = JobPlanner::default();
    let registry = NextRegistry::default();
    let rigid = Job {
        rigid_tap: true,
        ..Job::default()
    };
    let mut job = planner
        .plan_preview_with_registry(
            &part,
            crate::Planner::default()
                .with_suggested_setups(&part, rigid)
                .unwrap(),
            &registry,
        )
        .unwrap()
        .job;
    assert!(
        job.operations
            .iter()
            .any(|operation| operation.kind == OpKind::Tap)
    );
    job.rigid_tap = false;
    job.machine_overrides.rigid_tap = Some(false);

    let fallback = planner
        .plan_preview_with_registry(
            &part,
            crate::Planner::default()
                .with_suggested_setups(&part, job)
                .unwrap(),
            &registry,
        )
        .unwrap();
    assert!(
        fallback
            .job
            .operations
            .iter()
            .all(|operation| operation.kind != OpKind::Tap)
    );
    assert!(fallback.job.operations.iter().any(|operation| {
        operation.kind == OpKind::Thread && operation.name.contains("M5×0.8")
    }));
}

#[test]
fn selected_thread_hands_must_agree_with_each_other_and_the_cutter() {
    use ThreadHand::{Conflicting, Left, Right};
    let resolve = |targets: &[ThreadHand], requested, tool, tap| {
        resolve_thread_hand(targets.iter().copied(), requested, tool, tap)
    };
    for targets in [[Left, Right], [Right, Left], [Left, Conflicting]] {
        assert!(resolve(&targets, None, None, false).is_err());
    }
    assert_eq!(resolve(&[Left], None, None, false), Ok(Left));
    assert!(resolve(&[Left], None, None, true).is_err());
    assert_eq!(resolve(&[], None, None, true), Ok(Right));
    assert_eq!(resolve(&[], None, Some(Left), false), Ok(Left));
    assert!(resolve(&[Right], None, Some(Left), false).is_err());
    assert!(resolve(&[], Some(Right), Some(Left), true).is_err());
}

#[test]
fn thread_hand_from_a_tap_catalog_alias_survives_projection() {
    let mut left_tap = crate::catalogs::default_library()["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == "tap-m5")
        .unwrap()
        .clone();
    left_tap["type"] = json!("tap_left_hand");
    let mut job = Job::default();
    job.tool_library.tools.push(left_tap);
    let library = effective_tool_library(&job).unwrap();
    let tap = library["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == "tap-m5")
        .unwrap();
    assert_eq!(tap["type"], "tap");
    assert_eq!(tap["thread_hand"], "left");
}

#[test]
fn thread_hand_respects_authored_targets_and_the_clockwise_tap_cycle() {
    let mut part = analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/holes.step"
    ))
    .unwrap();
    let feature = part.analysis["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["family"] == "holes" && f["record"]["diameter"] == 4.2)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let inferred = part.analysis["recognized_threads"][&feature].clone();
    assert!(inferred["hand"].is_null());
    let registry = NextRegistry::production();
    for ((kind, target, requested, direction, error), mill_mode) in [
        (OpKind::Thread, None, None, None, None),
        (OpKind::Thread, None, Some("left"), None, None),
        (
            OpKind::Thread,
            Some("unspecified"),
            Some("left"),
            None,
            None,
        ),
        (
            OpKind::Thread,
            Some("right"),
            Some("left"),
            None,
            Some("conflicts with the specified"),
        ),
        (
            OpKind::Thread,
            Some("left"),
            Some("right"),
            None,
            Some("conflicts with the specified"),
        ),
        (OpKind::Thread, Some("left"), None, Some("bottom_up"), None),
        (
            OpKind::Tap,
            None,
            Some("left"),
            None,
            Some("requires a right-hand"),
        ),
        (
            OpKind::Tap,
            Some("left"),
            None,
            None,
            Some("requires a right-hand"),
        ),
        (OpKind::Tap, Some("right"), Some("right"), None, None),
    ]
    .into_iter()
    .map(|case| (case, false))
    .chain([(
        (OpKind::Tap, None, None, None, Some("Thread mill operation")),
        true,
    )]) {
        let mut recognition = inferred.clone();
        if let Some(hand) = target {
            recognition["basis"] = json!("authored_thread");
            if hand != "unspecified" {
                recognition["hand"] = json!(hand);
            }
        }
        part.analysis["recognized_threads"][&feature] = recognition;
        let mut job = sample_job("holes");
        job.rigid_tap = kind == OpKind::Tap && !mill_mode;
        let mut planner = JobPlanner::default();
        let job = planner.with_suggested_setups(&part, job).unwrap();
        let mut job = planner.outline(&part, job, &registry).unwrap().job;
        job.prefs.keep_operation_order = true;
        for operation in &mut job.operations {
            operation.enabled =
                operation.kind == OpKind::Holes && operation.name == "Machine 1 × Ø4.2 mm";
            if operation.enabled {
                operation.order = Some(0);
            }
        }
        let id = "5b0c7a52-6f1e-4c2d-9d3a-2e7f1a9c4b61";
        let mut operation = Operation {
            id: id.into(),
            setup: "top".into(),
            order: Some(1),
            targets: Some(serde_json::from_value(json!({"features":[feature]})).unwrap()),
            ..Operation::new(kind)
        };
        if mill_mode {
            operation
                .overrides
                .insert(params::TAP_MODE.key().into(), json!("threadMill"));
        }
        if let Some(hand) = requested {
            operation
                .overrides
                .insert("thread_hand".into(), json!(hand));
        }
        if let Some(direction) = direction {
            operation
                .overrides
                .insert("thread_direction".into(), json!(direction));
        }
        job.operations.push(operation);
        let planned = planner
            .plan_preview_with_registry(&part, job, &registry)
            .unwrap();
        let outcome = planned
            .operation_outcomes
            .iter()
            .find(|row| row["id"] == id)
            .unwrap();
        let program = planned
            .programs
            .iter()
            .find(|program| program.setup == "top")
            .unwrap();
        let index = program.toolpaths.iter().position(|path| path.op.0 == id);
        if let Some(error) = error {
            assert_ne!(outcome["status"], "planned", "{outcome:?}");
            assert!(
                outcome["reason"]
                    .as_str()
                    .is_some_and(|reason| reason.contains(error)),
                "{outcome:?}"
            );
            assert!(index.is_none());
            continue;
        }
        assert_eq!(outcome["status"], "planned", "{outcome:?}");
        let index = index.unwrap();
        let resolved = planned.plan["setups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|setup| setup["id"] == "top")
            .unwrap();
        let (_, posted) = post_hole_job("thread-hand", &part, &planned, program, resolved);
        let text = posted.program.text.lines().collect::<Vec<_>>();
        let blocks = posted
            .program
            .move_lines
            .iter()
            .filter(|row| row.operation == index)
            .filter_map(|row| row.lines)
            .flat_map(|range| &text[range.first - 1..range.last]);
        if kind == OpKind::Tap && !mill_mode {
            assert!(
                blocks
                    .flat_map(|line| line.split_whitespace())
                    .any(|word| word == "G33.1")
            );
        } else {
            let left = target.filter(|hand| *hand != "unspecified").or(requested) == Some("left");
            let top_down = direction.map_or(left, |direction| direction == "top_down");
            let mut helices = program.toolpaths[index]
                .spans
                .iter()
                .filter_map(|span| match span {
                    Span::ConstantAxis { moves, .. } => Some(moves),
                    _ => None,
                })
                .flatten()
                .filter_map(|movement| match movement.curve {
                    chipwise_geom::Curve3::Helix {
                        from, to, normal, ..
                    } => Some((to.z - from.z, normal.get().z)),
                    _ => None,
                })
                .peekable();
            assert!(helices.peek().is_some());
            assert!(
                helices
                    .all(|(rise, normal)| (rise < 0.) == top_down && (normal * rise < 0.) == left)
            );
            let word = if left == top_down { "G3" } else { "G2" };
            assert!(
                blocks
                    .filter(|line| line.split_whitespace().any(|word| word.starts_with('Z')))
                    .flat_map(|line| line.split_whitespace())
                    .any(|actual| actual == word)
            );
        }
    }
}

fn sample_job(name: &str) -> Job {
    let mut job = Job {
        setups: vec![Setup::default()],
        stock: Stock::grown([0.; 3], [0.; 3]),
        rigid_tap: true,
        workholding: Some(Workholding::None),
        ..Job::default()
    };
    job.step.filename = format!("{name}.step");
    job
}

#[test]
#[ignore = "STEP sample import and independent posted stock replay"]
fn production_hole_samples() {
    production_samples(false);
}

#[test]
#[ignore = "STEP sample import and independent posted stock replay"]
fn production_thread_mill_samples() {
    production_samples(true);
}

#[test]
#[ignore = "full bracket plan and fine posted stock replay"]
fn bracket_posted_bores_match_the_part_and_clear_the_drilling_rapids() {
    let part = analyse_step(BRACKET).unwrap();
    let job: Job = serde_json::from_value(json!({
        "setups":[{"id":"top","fixture":"vise","vise":{"underStockClearance":6.0}}],
    }))
    .unwrap();
    let plan = JobPlanner::default().plan_preview(&part, job).unwrap();
    let resolved = &plan.plan["setups"][0];
    let program = &plan.programs[0];
    let (case, posted) = post_hole_job("bracket", &part, &plan, program, resolved);
    let targets = resolved["operations"].as_array().unwrap();
    let operation = |kind: &str, diameter: f64| {
        let target = targets
            .iter()
            .find(|target| target["kind"] == kind && target["diameter"] == diameter)
            .expect("recognized bracket hole operation");
        let index = program
            .toolpaths
            .iter()
            .position(|path| target["id"] == path.op.0)
            .unwrap_or_else(|| panic!("Operation did not plan: {target}"));
        (index, target)
    };
    let (peck, drill9) = operation("holes", 9.);
    let (drill6, _) = operation("holes", 6.);
    assert_eq!(drill9["top_z"], -1.);
    assert_eq!(drill9["bore_top_z"], -9.);
    assert_eq!(drill9["bottom_z"], -26.);
    let (round_pocket, pocket) = operation("holes", 20.);
    let (counterbore, counter) = operation("counterbore", 15.);
    assert!(peck < counterbore);
    let lines: Vec<_> = posted.program.text.lines().collect();
    for (index, cycle, expected_z) in [(peck, "G83", -29.7039), (drill6, "G81", -28.8026)] {
        let blocks: BTreeSet<_> = posted
            .program
            .move_lines
            .iter()
            .filter(|row| row.operation == index)
            .filter_map(|row| row.lines)
            .flat_map(|linespan| &lines[linespan.first - 1..linespan.last])
            .filter(|line| line.split_whitespace().any(|word| word == cycle))
            .collect();
        assert_eq!(blocks.len(), 2, "{blocks:?}");
        for line in blocks {
            let word = |axis: char| {
                line.split_whitespace()
                    .find_map(|word| word.strip_prefix(axis)?.parse::<f64>().ok())
                    .unwrap()
            };
            assert!((word('Z') - expected_z).abs() < 1e-6, "{line}");
            assert!(word('R') > word('Z'), "{line}");
            eprintln!("{line}");
        }
    }

    let replay = posted.replay(&case, 0.1).unwrap();
    let stock = &replay.sweep.simulation;
    for collision in &stock.collisions {
        assert!(
            !collision
                .op
                .is_some_and(|op| [peck, drill6, round_pocket, counterbore].contains(&op)),
            "Hole operation contacts stock at NC line {:?}: {collision:?}",
            replay.physical_lines.get(collision.line.saturating_sub(1))
        );
    }
    for hit in &replay.sweep.fixture_collisions {
        let origin = replay.sweep.motion.origin(hit.line).unwrap();
        assert!(
            ![peck, drill6, round_pocket, counterbore]
                .iter()
                .any(|&op| program.toolpaths[op].op.0 == origin.op_id),
            "{hit:?}"
        );
    }

    let (frame, axis) = environment::operation_frame(resolved).unwrap();
    let chart = PlaneChart::new(frame);
    for (index, target, pilot_radius) in
        [(round_pocket, pocket, 0.0_f64), (counterbore, counter, 4.5)]
    {
        let radius = target["diameter"].as_f64().unwrap() / 2.;
        let top = target["top_z"].as_f64().unwrap();
        let floor = target["bottom_z"]
            .as_f64()
            .or_else(|| target["floor_z"].as_f64())
            .unwrap();
        let errors = stock
            .deviation_metrics(chipwise_sim::verdict::DeviationScope {
                operation: Some(index),
                faces: None,
            })
            .unwrap();
        assert!(errors.gouge_max_mm <= case.tolerance_mm, "{errors:?}");
        let mut max: f64 = 0.;
        for center in target["centers"].as_array().unwrap() {
            let [x, y]: [f64; 2] = serde_json::from_value(center.clone()).unwrap();
            let center = Point2::new(x, y);
            for outward in [Unit3::X, Unit3::Y, Unit3::NEG_X, Unit3::NEG_Y] {
                let direction = Point2::new(outward.get().x, outward.get().y);
                for fraction in [0.2, 0.5, 0.8] {
                    let wall = chart
                        .lift(center + direction * radius, top + fraction * (floor - top))
                        .unwrap()
                        .point;
                    let error = gate::signed_thickness(stock, wall, -outward)
                        .unwrap()
                        .unwrap();
                    max = max.max(error.abs());
                }
                let annulus = pilot_radius.midpoint(radius);
                let floor_point = chart
                    .lift(center + direction * annulus, floor)
                    .unwrap()
                    .point;
                let error = gate::signed_thickness(stock, floor_point, axis)
                    .unwrap()
                    .unwrap();
                max = max.max(error.abs());
            }
        }
        eprintln!(
            "{}: maximum wall/floor error {max:.3} mm, gouge {:.3} mm",
            program.toolpaths[index].tool.0, errors.gouge_max_mm
        );
        assert!(
            max <= case.tolerance_mm,
            "Bore wall/floor error {max} mm: {target}"
        );
    }
}

fn production_samples(thread_mill: bool) {
    let output = std::env::var_os("CHIPWISE_HOLES_SAMPLE_OUT");
    let mut samples = Vec::new();
    for (name, step) in [("bracket", BRACKET), ("manifold", MANIFOLD), ("mold", MOLD)] {
        let part = analyse_step(step).unwrap();
        let mut requested = sample_job(name);
        requested.rigid_tap = !thread_mill;
        let thread_kind = if thread_mill { "thread" } else { "tap" };
        let recognised = JobPlanner::default()
            .plan_preview_with_registry(
                &part,
                crate::Planner::default()
                    .with_suggested_setups(&part, requested)
                    .unwrap(),
                &NextRegistry::default(),
            )
            .unwrap();
        let targets = recognised.plan["setups"][0]["operations"]
            .as_array()
            .unwrap();
        let target = targets.iter().find(|target| target["kind"] == thread_kind);
        let expected = match name {
            "bracket" => Some((5.0, 0.8, 4.2, 3)),
            "manifold" => Some((8.0, 1.25, 6.8, 4)),
            _ => None,
        };
        if let Some((major, pitch, pilot, count)) = expected {
            let target = target.expect("default job has a recognized thread");
            assert_eq!(target["major"], major);
            assert_eq!(target["pitch"], pitch);
            assert_eq!(target["start_diameter"], pilot);
            assert_eq!(target["centers"].as_array().unwrap().len(), count);
        } else {
            assert!(target.is_none());
        }
        let mut job = recognised.job;
        let mut enabled = 0;
        for operation in &mut job.operations {
            let row = targets
                .iter()
                .find(|row| row["id"] == operation.id)
                .unwrap();
            let on_thread = target.is_some_and(|thread| thread["features"] == row["features"]);
            operation.enabled = matches!(
                operation.kind.as_str(),
                "spot" | "holes" | "counterbore" | "tap" | "thread"
            );
            if thread_mill {
                operation.enabled &= on_thread;
            }
            if operation.kind == OpKind::Spot {
                if !on_thread {
                    operation
                        .overrides
                        .insert("tool".into(), json!("spot-long"));
                }
                if !thread_mill && name == "bracket" && operation.name == "Spot drill 1 hole" {
                    operation.overrides.insert("dwell_s".into(), json!(0.15));
                }
            }
            if operation.name == "Machine 2 × Ø9 mm" {
                operation.overrides.insert("cycle".into(), json!("G83"));
                operation.overrides.insert("peck_mm".into(), json!(4.0));
            }
            enabled += usize::from(operation.enabled);
        }
        if name == "mold" {
            assert_eq!(enabled, 0);
            let operation = job
                .add_operation(
                    "drilling",
                    "top",
                    OperationTargets::default(),
                    None,
                    Default::default(),
                )
                .unwrap();
            let plan = JobPlanner::default().plan_preview(&part, job).unwrap();
            let result = plan
                .operation_outcomes
                .iter()
                .find(|result| result["id"] == operation)
                .unwrap();
            assert_eq!(result["status"], "skipped", "{result:?}");
            assert!(
                plan.programs
                    .iter()
                    .all(|program| program.toolpaths.is_empty())
            );
            samples.push(json!({"sample":name, "selected_holes":0, "operations":[]}));
            continue;
        }
        assert!(enabled > 0, "{name} has no hole operations");
        let mut planner = JobPlanner::default();
        let started = Instant::now();
        let cold = planner.plan_preview(&part, job.clone()).unwrap();
        let cold_total_ms = started.elapsed().as_secs_f64() * 1000.;
        let warm = planner.plan_preview(&part, job).unwrap();
        eprintln!("{name}: cold job {cold_total_ms:.3} ms");
        for op in cold.job.operations.iter().filter(|op| op.enabled) {
            eprintln!(
                "{name} {} {:?} {:?} {:?}",
                op.name,
                op.status,
                op.reason,
                op.calculated
                    .as_ref()
                    .map(|v| (&v["tool"], &v["operation_kind"]))
            );
        }
        assert_eq!(
            serde_json::to_vec(&cold.programs).unwrap(),
            serde_json::to_vec(&warm.programs).unwrap()
        );
        assert!(
            cold.export.eligible,
            "{name}: {:?}",
            cold.export.blocking_reasons
        );
        let mut operations = Vec::new();
        for op in cold.job.operations.iter().filter(|op| op.enabled) {
            let outcome = |plan: &Planned| {
                let row = plan
                    .operation_outcomes
                    .iter()
                    .find(|row| row["id"] == op.id)
                    .unwrap();
                assert_eq!(row["status"], "planned", "{name}: {} {row:?}", op.name);
                row.planning.unwrap()
            };
            let fresh = outcome(&cold);
            let cached = outcome(&warm);
            assert_eq!(fresh.source, crate::OperationPlanningSource::Planned);
            assert_eq!(cached.source, crate::OperationPlanningSource::Reused);
            let ms = fresh.time_ms;
            report_plan_budget(
                &format!("{name}: {} cold plan", op.name),
                ms,
                COLD_PLAN_BUDGET_MS,
            );
            operations.push(json!({"id":op.id, "kind":op.kind, "cold_plan_ms":ms}));
        }
        let program = cold
            .programs
            .iter()
            .find(|program| !program.toolpaths.is_empty())
            .unwrap();
        let evidence = replay(name, &part, &cold, program, thread_mill);
        samples.push(json!({"sample":name, "cold_job_ms":cold_total_ms, "operations":operations, "replay":evidence}));
        if let Some(directory) = &output {
            save_job(Path::new(directory), name, thread_mill, &part, &cold);
        }
    }
    if let Some(output) = output {
        fs::write(
            Path::new(&output).join(if thread_mill {
                "workbench-thread-mill-samples.json"
            } else {
                "workbench-samples.json"
            }),
            serde_json::to_vec_pretty(
                &json!({"schema_version":2, "job_tolerance_mm":crate::DEFAULT_FINISH_TOLERANCE_MM,
                    "spacing_mm":SPACING, "samples":samples}),
            )
            .unwrap(),
        )
        .unwrap();
    }
}

fn post_hole_job(
    name: &str,
    part: &Part,
    plan: &Planned,
    program: &SetupProgram,
    resolved: &Value,
) -> (Case, PostedCase) {
    let env = ProgramGeometry::new(part, &plan.job).unwrap();
    let library = import_library(&effective_tool_library(&plan.job).unwrap()).unwrap();
    let mut setup = setup_mount(resolved).unwrap();
    let mut assemblies = BTreeMap::new();
    let mut tools = BTreeMap::new();
    let mut assignments = BTreeMap::new();
    let mut names = BTreeMap::new();
    let bounds = plan.job.stock.bounds(part.bbox).unwrap();
    let mut case = Case::from_mesh(
        format!("holes/{name}/{}", program.setup),
        name,
        env.part.clone(),
        StockShape::Box {
            min: bounds.min,
            max: bounds.max,
        },
    );
    case.tolerance_mm = plan.job.finish_tolerance_mm;
    case.authorized_removal = program.authorized_removal.clone();
    for path in &program.toolpaths {
        let operation = plan
            .job
            .operations
            .iter()
            .find(|op| op.id == path.op.0)
            .unwrap();
        let tool = tool_definition(&library, operation, &path.tool.0).unwrap();
        let cutter = assembly(&library, &tool).unwrap();
        path.validate(&ValidateOptions {
            budget: env.tolerance,
            axis_lever: cutter.reach(),
            ..Default::default()
        })
        .unwrap();
        let number = tool.number.unwrap();
        if let Some(gauge) = tool.assembly_gauge_length(library.holder_for(&tool)) {
            setup.gauge_lengths.insert(tool.id.clone(), gauge);
        }
        assignments.insert(
            tool.id.clone(),
            tcp::ToolAssignment {
                number,
                length_register: number,
                comment: Some(tool.name.clone()),
            },
        );
        tools.insert(
            tool.id.clone(),
            ToolDefinition {
                holder: library.holder_for(&tool).cloned(),
                definition: tool.clone(),
                tool_number: number,
            },
        );
        assemblies.insert(tool.id.clone(), cutter);
        names.insert(path.op.0.clone(), operation.name.clone());
        case.operations.push(CheckedOperation {
            path: path.clone(),
            allowance_mm: 0.,
            target_faces: vec![],
        });
    }
    case.tools = tools.into_values().collect();
    let lower_tools = assemblies
        .iter()
        .map(|(id, assembly)| {
            (
                id.clone(),
                chain::LowerTool {
                    assembly,
                    axis_lever_mm: None,
                },
            )
        })
        .collect();
    let operation_ids: Vec<_> = program
        .toolpaths
        .iter()
        .map(|path| path.op.0.as_str())
        .collect();
    let fixtures = environment::fixture_meshes(resolved, &operation_ids).unwrap();
    let fixture_meshes: Vec<_> = fixtures.iter().map(|fixture| fixture.as_mesh()).collect();
    let scene = chain::clearance_scene(&env.part, &fixture_meshes, 0.).unwrap();
    let lowering = chain::lower(
        chain::LowerInput {
            paths: &program.toolpaths,
            machine: &env.machine,
            setup: &setup,
            tolerance: env.tolerance,
            scene: &scene,
            stock: &env.stock,
            remember: None,
            tools: &lower_tools,
        },
        &LowerControl {
            cancel: None,
            progress: None,
        },
    )
    .unwrap();
    drop(scene);
    let posted = chain::post(
        &lowering,
        chain::PostInput {
            dialect: tcp::lookup("linuxcnc-tcp").unwrap().as_ref(),
            options: &tcp::Options::default(),
            assignments: &assignments,
            operation_names: &names,
            work_offset: serde_json::from_value(json!(program.work_offset)).unwrap(),
            header_comments: &[],
        },
    )
    .unwrap();
    assert_setup_sheet(name, program, &posted, &names);
    let posted = PostedCase::from_program(
        lowering.machine,
        setup,
        lowering.lowered,
        posted,
        assemblies
            .iter()
            .map(|(id, assembly)| (id.clone(), assembly.reach()))
            .collect(),
    )
    .unwrap();
    case.fixtures = fixtures
        .into_iter()
        .map(|fixture| chipwise_camcheck::case::Fixture {
            name: fixture.name,
            mesh: fixture.mesh,
        })
        .collect();
    (case, posted)
}

fn replay(
    name: &str,
    part: &Part,
    plan: &Planned,
    program: &SetupProgram,
    thread_mill: bool,
) -> Value {
    let resolved = plan.plan["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| setup["id"] == program.setup)
        .unwrap();
    let (frame, axis) = environment::operation_frame(resolved).unwrap();
    let chart = PlaneChart::new(frame);
    let (case, posted) = post_hole_job(name, part, plan, program, resolved);
    assert!(!case.authorized_removal.is_empty());
    let posted_bytes = posted.program.text.len();
    let mut expected = BTreeMap::<&str, usize>::new();
    for path in &program.toolpaths {
        for span in &path.spans {
            if let Span::Cycle { cycle, holes, .. } = span {
                let word = match cycle.kind {
                    CycleKind::Drill => "G81",
                    CycleKind::Dwell => "G82",
                    CycleKind::Peck => "G83",
                    CycleKind::ChipBreak => "G73",
                    CycleKind::Bore => "G85",
                    CycleKind::BoreDwell => "G89",
                    CycleKind::RigidTap => "G33.1",
                    _ => continue,
                };
                *expected.entry(word).or_default() += holes.len();
            }
        }
    }
    let mut words = BTreeMap::new();
    for word in posted.program.text.split_whitespace() {
        if matches!(
            word,
            "G73" | "G81" | "G82" | "G83" | "G85" | "G86" | "G89" | "G33.1"
        ) {
            *words.entry(word.to_owned()).or_insert(0) += 1;
        }
    }
    words.insert(
        "G80".into(),
        posted
            .program
            .text
            .lines()
            .filter(|line| line.trim() == "G80")
            .count(),
    );
    for (word, count) in &expected {
        assert_eq!(
            words.get(*word),
            Some(count),
            "{name} {word} in {}",
            posted.program.text
        );
    }
    assert_eq!(
        words.get("G80").copied().unwrap_or(0),
        expected.values().sum::<usize>()
    );
    let mut helical_blocks = 0;
    if thread_mill {
        assert!(!words.contains_key("G33.1"));
        let text: Vec<_> = posted.program.text.lines().collect();
        for (index, path) in program.toolpaths.iter().enumerate() {
            if !plan.job.operations.iter().any(|operation| {
                operation.id == path.op.0 && crate::spec::targets::is_thread(operation.kind)
            }) {
                continue;
            }
            assert!(case.authorized_removal.contains_key(&path.op.0));
            assert!(path.spans.iter().any(|span| matches!(
                span, Span::ConstantAxis { moves, .. } if moves.iter().any(|movement| matches!(
                    movement.curve, chipwise_geom::Curve3::Helix { .. }
                ))
            )));
            let count = posted
                .program
                .move_lines
                .iter()
                .filter(|row| row.operation == index)
                .filter_map(|row| row.lines)
                .flat_map(|lines| &text[lines.first - 1..lines.last])
                .filter(|line| {
                    line.split_whitespace()
                        .any(|word| matches!(word, "G2" | "G3"))
                        && line.split_whitespace().any(|word| word.starts_with('Z'))
                })
                .count();
            assert!(count > 0, "{name}: thread milling must post a G2/G3 with Z");
            helical_blocks += count;
        }
    } else {
        assert!(words.get("G33.1").is_some_and(|count| *count > 0));
    }
    let replay_started = Instant::now();
    let replay = posted.replay(&case, SPACING).unwrap();
    eprintln!(
        "{name}: posted stock replay {:.3} s",
        replay_started.elapsed().as_secs_f64()
    );
    let mut holes = 0;
    let mut max_diameter_error: f64 = 0.;
    let mut max_depth_error: f64 = 0.;
    let mut max_thread_diameter_error: f64 = 0.;
    let mut max_thread_depth_error: f64 = 0.;
    let mut threads = 0;
    let stock = &replay.sweep.simulation;
    let target_rows = resolved["operations"].as_array().unwrap();
    for operation in plan.job.operations.iter().filter(|op| {
        op.enabled && matches!(op.kind.as_str(), "holes" | "counterbore" | "tap" | "thread")
    }) {
        let target = target_rows
            .iter()
            .find(|target| target["id"] == operation.id)
            .unwrap();
        for group in regions(target) {
            let top = group["top_z"].as_f64().unwrap();
            let floor = group["bottom_z"]
                .as_f64()
                .or_else(|| group["floor_z"].as_f64())
                .unwrap();
            let radius = group["major"]
                .as_f64()
                .or_else(|| group["diameter"].as_f64())
                .unwrap()
                / 2.;
            for center in group["centers"].as_array().unwrap() {
                let [x, y]: [f64; 2] = serde_json::from_value(center.clone()).unwrap();
                let q = Point2::new(x, y);
                let is_thread = matches!(operation.kind.as_str(), "tap" | "thread");
                let thread = &group["thread"];
                let pilot_level =
                    if operation.kind == OpKind::Holes && thread["optional_thread"] == false {
                        // The finished thread and the tap's one-pitch lead have
                        // replaced the pilot wall above the tap tip. Measure the
                        // remaining pilot just below it.
                        Some(
                            thread["bottom_z"].as_f64().unwrap()
                                - 1.25 * thread["pitch"].as_f64().unwrap(),
                        )
                    } else {
                        None
                    };
                let levels: &[f64] = if is_thread { &[0.2, 0.5, 0.8] } else { &[0.5] };
                for fraction in levels {
                    let bore_top = group["bore_top_z"].as_f64().unwrap_or(top);
                    let level = pilot_level.unwrap_or(bore_top + fraction * (floor - bore_top));
                    let mut wall_errors = [0.; 2];
                    for (index, side) in [-1., 1.].into_iter().enumerate() {
                        let wall = chart
                            .lift(q + Point2::new(side * radius, 0.), level)
                            .unwrap()
                            .point;
                        let inward = if side > 0. { Unit3::NEG_X } else { Unit3::X };
                        wall_errors[index] = gate::signed_thickness(stock, wall, inward)
                            .unwrap()
                            .expect("Bore wall intersects the replay stock ray");
                    }
                    let error = (wall_errors[0] + wall_errors[1]).abs();
                    max_diameter_error = max_diameter_error.max(error);
                    if is_thread {
                        max_thread_diameter_error = max_thread_diameter_error.max(error);
                    }
                }
                threads += usize::from(is_thread);
                if group["bottom"] != "through" && group["through"] != true {
                    // Probe the annulus where the tap or counterbore leaves
                    // a floor around the deeper open pilot.
                    let (floor_probe, expected_floor) = match operation.kind.as_str() {
                        "counterbore" => {
                            let pilot = target_rows
                                .iter()
                                .filter(|row| row["kind"] == "holes")
                                .find(|row| row["features"] == group["features"])
                                .and_then(|row| row["diameter"].as_f64())
                                .expect("counterbore pilot");
                            (q + Point2::new(radius.midpoint(pilot / 2.0), 0.0), floor)
                        }
                        "tap" | "thread" => {
                            let pilot = group["start_diameter"].as_f64().unwrap();
                            // A plain cylindrical tap model cuts its lead at
                            // the major diameter, one pitch past the thread.
                            let lead = if operation.kind == crate::engine::spec::targets::TAP_KIND {
                                group["pitch"].as_f64().unwrap()
                            } else {
                                0.0
                            };
                            (
                                q + Point2::new(radius.midpoint(pilot / 2.0), 0.0),
                                floor - lead,
                            )
                        }
                        _ => (q, floor),
                    };
                    let bottom = chart.lift(floor_probe, expected_floor).unwrap().point;
                    let depth_error = gate::signed_thickness(stock, bottom, axis)
                        .unwrap()
                        .unwrap_or_else(|| {
                            panic!("{}: no retained floor at {bottom:?}", operation.name)
                        });
                    max_depth_error = max_depth_error.max(depth_error.abs());
                    if is_thread {
                        max_thread_depth_error = max_thread_depth_error.max(depth_error.abs());
                    }
                } else {
                    let exit = chart.lift(q, floor + SPACING).unwrap().point;
                    assert!(
                        !stock.contains(exit.to_array(), f64::INFINITY),
                        "{name}: blocked hole exit at {exit:?}"
                    );
                }
                holes += 1;
            }
        }
    }
    assert!(holes > 0);
    assert_eq!(threads, if name == "bracket" { 3 } else { 4 });
    assert!(
        max_thread_diameter_error <= 2. * case.tolerance_mm + SPACING,
        "{name}: {max_thread_diameter_error} mm thread diameter error"
    );
    assert!(
        max_thread_depth_error <= case.tolerance_mm + SPACING,
        "{name}: {max_thread_depth_error} mm thread depth error"
    );
    assert!(
        max_diameter_error <= 2. * case.tolerance_mm + 4. * SPACING,
        "{name}: {max_diameter_error} mm diameter error"
    );
    assert!(
        max_depth_error <= case.tolerance_mm + 2. * SPACING,
        "{name}: {max_depth_error} mm depth error"
    );
    let metrics = replay.measure(&case, SPACING).unwrap();
    for operation in case.authorized_removal.keys() {
        let check = &metrics.per_operation[operation];
        assert_eq!(check.deviation.gouge_max_mm, 0.0, "{name}: {check:?}");
        assert_eq!(check.collision_count, 0, "{name}: {check:?}");
    }
    for verdict in gate::standard_gates(&case, &metrics) {
        assert!(verdict.pass, "{name}: {verdict:?}");
    }
    json!({"selected_holes":holes,"posted_bytes":posted_bytes,"cycle_words":words,
        "posted_helical_blocks":helical_blocks,
        "max_diameter_error_mm":max_diameter_error,"max_depth_error_mm":max_depth_error,
        "thread_holes":threads,"max_thread_diameter_error_mm":max_thread_diameter_error,
        "max_thread_depth_error_mm":max_thread_depth_error,
        "gouge_max_mm":metrics.gouge_max_mm,"collisions":metrics.collisions.len(),
        "removed_volume_mm3":metrics.removed_volume_mm3})
}

fn assert_setup_sheet(
    name: &str,
    program: &SetupProgram,
    posted: &tcp::Posted,
    names: &BTreeMap<String, String>,
) {
    let file = format!("{name}-{}.ngc", program.setup);
    let mut ops = Vec::new();
    let mut sections = Vec::new();
    for (i, path) in program.toolpaths.iter().enumerate() {
        ops.push(json!({"id":path.op.0,"name":names[&path.op.0],"kind":"holes","n":i+1,"status":"planned"}));
        let lines: Vec<_> = posted
            .move_lines
            .iter()
            .filter(|row| row.operation == i)
            .filter_map(|row| row.lines)
            .collect();
        sections.push(json!({"op":path.op.0,"setup":program.setup,"file":file,
            "startLine":lines.first().unwrap().first,"endLine":lines.last().unwrap().last}));
    }
    let report: ReportInput = serde_json::from_value(json!({
        "job":{"file":{"name":format!("{name}.step")},"setups":[{"id":program.setup,"wcs":program.work_offset,"ops":ops}]},
        "post":{"files":[{"name":file,"setup":program.setup}],"sections":sections},"programs":{file:posted.text},
    })).unwrap();
    assert_eq!(build_model(&report).total_ops, program.toolpaths.len());
}

fn save_job(directory: &Path, name: &str, thread_mill: bool, part: &Part, plan: &Planned) {
    fs::create_dir_all(directory).unwrap();
    let label = if thread_mill {
        format!("{name}-thread-mill")
    } else {
        name.into()
    };
    let job = &plan.job;
    let setup = &plan.plan["setups"][0];
    let stock = job.stock.bounds(part.bbox).unwrap();
    let draft = json!({
        "format":"chipwise-workbench","version":1,"sample":name,
        "file":{"name":job.step.filename,"sha256":part.sha256},
        "job":{"engine":job,"settings":{
            "material":job.material,"machine":{"profileId":job.machine,"rigidTap":job.rigid_tapping()},
            "post":job.postprocessor,"coolant":job.coolant,"wcs":setup["work_offset"],
            "origin":{"custom":setup["origin_model"]},
            "stock":{"kind":"bounds","min":stock.min,"max":stock.max},"workholding":"none",
            "prefs":job.prefs,"tools":job.tools,"simulation":{"tolerance":job.finish_tolerance_mm},
        },"fixtures":{"items":[]}}
    });
    fs::write(
        directory.join(format!("{label}.job.json")),
        serde_json::to_vec_pretty(job).unwrap(),
    )
    .unwrap();
    fs::write(
        directory.join(format!("{label}.chipwise.json")),
        serde_json::to_vec_pretty(&draft).unwrap(),
    )
    .unwrap();
}

/// A tilted drill whose breakthrough would hit the vise base under the
/// stock says how far to raise the stock on parallels, and raised that far
/// it drills (the angled-hole coupon's hole leans 30 degrees).
#[test]
fn a_tilted_drill_into_the_vise_base_says_how_far_to_raise_the_stock() {
    let part = analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/angled-hole.step"
    ))
    .unwrap();
    // The hole drilled along its own axis, picked by the user.
    let hole = part.analysis["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|feature| feature["family"] == crate::spec::targets::HOLE_FEATURE_FAMILY)
        .unwrap();
    let axis: [f64; 3] = serde_json::from_value(hole["record"]["axis"].clone()).unwrap();
    let id = "5d3cbbd6-6f62-4a39-9b44-7a9c0e5f1a30".to_owned();
    let mut job = Job {
        machine: "pm728vt".into(),
        workholding: Some(Workholding::Vise),
        setups: vec![crate::Setup::default()],
        operations: vec![Operation {
            id: id.clone(),
            setup: crate::Setup::default().id,
            orientation: Some(crate::Orientation::ToolAxis {
                axis: axis.map(|v| -v),
                from: None,
            }),
            targets: Some(OperationTargets {
                features: vec![hole["id"].as_str().unwrap().to_owned()],
                ..Default::default()
            }),
            ..Operation::new(OpKind::Holes)
        }],
        ..Job::default()
    };
    job.operations[0]
        .overrides
        .insert("tool".into(), json!("drill5"));
    let mut drill = NextRegistry::default();
    drill.register(crate::spec::targets::HOLES, Planner);
    let outcome = |job: Job| {
        JobPlanner::default()
            .plan_preview_with_registry(&part, job, &drill)
            .unwrap()
            .operation_outcomes
            .into_iter()
            .find(|row| row["id"] == id.as_str())
            .unwrap()
    };
    let refused = outcome(job.clone());
    assert_eq!(
        refused["diagnostic"]["code"], "breakthrough_fixture",
        "{refused:?}"
    );
    let raise = refused["diagnostic"]["raiseMm"].as_f64().unwrap();
    assert!(raise > 0., "{refused:?}");
    job.setups[0].vise = Some(
        serde_json::from_value(json!({"underStockClearance": (raise * 2.).ceil() / 2.})).unwrap(),
    );
    let raised = outcome(job);
    assert_eq!(raised["status"], "planned", "{raised:?}");
}

#[test]
fn lowering_bottom_does_not_move_the_drill_clearance_limit() {
    let read = |floor: f64, clear: Value, offset: f64, mode: Option<bool>, tip: Option<f64>| {
        let mut op = Operation::new(OpKind::Drilling);
        if let Some(z) = tip {
            op.overrides.insert(params::DEPTH_Z.key().into(), json!(z));
        }
        Dimensions::read(
            &json!({"diameter":4., "top_z":0., "bottom_z":floor, "bottom":"through", "exit_clear_mm":clear}),
            PlanOperation::unrecorded(&op), HoleKind::Drilling, -25., Some(-25.), 4.,
            Some(90_f64.to_radians()), 1.,
            hole_heights(json!({"bottom":{"from":"holeBottom","offset":offset},"drillTipThroughBottom":mode})).as_ref()
        ).map(|d|d.tip_depth.unwrap())
    };
    // A 90° point needs 2 mm plus 1 mm of allowance. The selected bottom
    // coincides with the stock, but the actual exit is 2 mm above it.
    assert_eq!(read(-23., Value::Null, -2., None, None).unwrap(), 25.);
    assert_eq!(
        read(-23., Value::Null, -2., Some(false), None).unwrap(),
        25.
    );
    assert!(read(-23., Value::Null, -2., Some(true), None).is_err());
    assert!(read(-23., Value::Null, -2.01, None, None).is_err());
    assert!(read(-23., Value::Null, 0., None, Some(-25.01)).is_err());
    // An obstruction 2.2 below the exit leaves 2.0 of available travel,
    // regardless of the stock or the requested bottom.
    assert_eq!(read(-10., json!(2.2), -1., None, None).unwrap(), 12.);
    assert!(read(-10., json!(2.2), -2.1, Some(false), None).is_err());
    // A genuine outer face still admits the normal breakthrough.
    assert!((read(-25., Value::Null, 0., Some(true), None).unwrap() - 28.).abs() < 1e-9);
}

#[test]
fn reverse_drill_exit_tracks_published_seat_across_edits() {
    let part = analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/holes.step"
    ))
    .unwrap();
    let mut planner = JobPlanner::default();
    // A reverse drill starts below the plate. Full diameter stops 8 mm
    // from the mouth, 2 mm shy of the blank. Change only the earlier seat.
    for (depth, diameter, tool, expected) in [
        (3., 8.5, "em6", None),
        (1., 8.5, "em6", Some("1.000 mm short")),
        (0., 8.5, "em6", Some("2.000 mm short")),
        // The centre alone reaches the right depth.
        (3., 3.4, "em2", Some("Exit unconfirmed")),
        (3., 8.5, "em6", None),
    ] {
        let job = Job {
            workholding: Some(Workholding::None),
            stock: Stock::grown([0.; 3], [0.; 3]),
            setups: ["top", "bottom"]
                .map(|side| {
                    let mut s = Setup {
                        id: side.into(),
                        axes: crate::SetupAxes::facing(side).unwrap(),
                        ..Setup::default()
                    };
                    s.origin.xy = crate::OriginXY::Center;
                    s
                })
                .into(),
            operations: vec![
                Operation {
                    id: "e6b1f9b1-65c9-499a-8d14-68b4cfa93942".into(),
                    enabled: depth > 0.,
                    setup: "top".into(),
                    overrides: serde_json::from_value(json!({"tool":tool})).unwrap(),
                    geometry: Some(
                        json!({"centers":[[13.,0.]],"diameter":diameter,"top_z":0.,"floor_z":-depth}),
                    ),
                    ..Operation::new(OpKind::Counterbore)
                },
                Operation {
                    id: "326f4801-1802-4280-9cd1-fe14b9681359".into(),
                    setup: "bottom".into(),
                    overrides: serde_json::from_value(json!({"tool":"drill4.2"})).unwrap(),
                    geometry: Some(
                        json!({"centers":[[13.,0.]],"diameter":4.2,"top_z":0.,"bottom_z":-7.,"bottom":"through"}),
                    ),
                    ..Operation::new(OpKind::Holes)
                },
            ],
            ..Default::default()
        };
        let plan = |planner: &mut JobPlanner| {
            planner
                .plan_preview_with_registry(&part, job.clone(), NextRegistry::production())
                .unwrap()
        };
        let warm = plan(&mut planner);
        let fresh = plan(&mut JobPlanner::default());
        assert_eq!(warm.warnings, fresh.warnings);
        assert_eq!(json!(warm.programs), json!(fresh.programs));
        for outcome in &warm.operation_outcomes {
            if outcome["setup"] == "bottom" || depth > 0. {
                assert_eq!(outcome["status"], "planned", "{outcome:?}");
            }
        }
        let exit = warm
            .warnings
            .iter()
            .find(|w| w.code == crate::PlanWarningCode::ThroughHoleShort);
        match expected {
            Some(text) => assert!(
                exit.is_some_and(|w| w.message.contains(text)),
                "{depth} {exit:?}"
            ),
            None => assert!(exit.is_none(), "{exit:?}"),
        }
    }
}
