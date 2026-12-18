//! Hole operations planned on the holes, bores and step-holes coupons with only the
//! operations each test names. Dimensions come from `cam/fixtures/coupons/make_coupons.py`.

#[path = "support/coupon.rs"]
mod coupon;
#[path = "support/roughing.rs"]
mod roughing;

use chipwise_cam::spec::OpKind;
use chipwise_cam::{Operation, Planner};
use coupon::{Coupon, outcome, suggested};
use serde_json::json;

const HOLES: &[u8] = include_bytes!("../../../cam/fixtures/coupons/holes.step");
const BORES: &[u8] = include_bytes!("../../../cam/fixtures/coupons/bores.step");
const STEP_HOLES: &[u8] = include_bytes!("../../../cam/fixtures/coupons/step-holes.step");
const POCKET: &[u8] = include_bytes!("../../../cam/fixtures/coupons/pocket.step");
const TAP: &str = "5b0c7a52-6f1e-4c2d-9d3a-2e7f1a9c4b61";

// The coupon's 4.2 x 8 blind hole at the plate centre is an M5x0.8 tap
// drill. A rigid tap authorizes removal of one cylinder at the thread's
// major diameter, from the mouth down its full thread and the tap's lead
// (one pitch), so the replay accepts the thread it cuts as no gouge.
#[test]
fn tap_authorizes_its_thread_cylinder() {
    let coupon = Coupon::open(HOLES);
    let drill = coupon
        .suggested
        .operations
        .iter()
        .find(|op| op.name == "Machine 1 × Ø4.2 mm")
        .expect("suggested 4.2 mm hole")
        .id
        .clone();
    let tap = Operation {
        id: TAP.into(),
        setup: "top".into(),
        targets: Some(serde_json::from_value(json!({"faces":[7]})).unwrap()),
        ..Operation::new(OpKind::Tap)
    };
    let mut job = coupon.job(vec![
        suggested(&coupon.suggestion("top", "facing")),
        suggested(&drill),
        tap,
    ]);
    job.rigid_tap = true;
    let planned = coupon.plan_with(&mut Planner::default(), job);
    let result = outcome(&planned, TAP);
    assert_eq!(result["status"], "planned", "{result}");
    assert!(
        result["name"].as_str().unwrap().contains("M5×0.8"),
        "{result}"
    );

    let program = planned
        .programs
        .iter()
        .find(|program| program.setup == "top")
        .unwrap();
    let removal = serde_json::to_value(&program.authorized_removal[TAP]).unwrap();
    let thread = coupon::geometry(&planned, TAP)["thread_depth_mm"]
        .as_f64()
        .unwrap();
    assert!(thread > 0. && thread <= 8., "full thread {thread}");
    let cylinders = removal.as_array().unwrap();
    assert_eq!(cylinders.len(), 1, "{removal}");
    let cylinder = &cylinders[0];
    assert_eq!(cylinder["mouth"], json!([0., 0., 10.]), "{removal}");
    assert_eq!(cylinder["axis_out"], json!([0., 0., 1.]), "{removal}");
    assert_eq!(cylinder["radius_mm"], 2.5, "{removal}");
    let depth = cylinder["depth_mm"].as_f64().unwrap();
    assert!(
        (depth - thread - 0.8).abs() < 1e-9,
        "{depth} for {thread} of thread"
    );
}

#[test]
fn axial_thread_range_keeps_the_recognized_pitch_in_motion() {
    let coupon = Coupon::open(HOLES);
    let pilot = coupon
        .suggested
        .operations
        .iter()
        .find(|op| op.name == "Machine 1 × Ø4.2 mm")
        .expect("suggested 4.2 mm hole");
    let thread = Operation {
        id: TAP.into(),
        setup: "top".into(),
        targets: Some(
            serde_json::from_value(json!({
                "axial": {"mode":"diameterRange", "range":{"min":4.2, "max":4.2}}
            }))
            .unwrap(),
        ),
        ..Operation::new(OpKind::Thread)
    };
    let planned = coupon.plan(vec![
        suggested(&coupon.suggestion("top", "facing")),
        suggested(&pilot.id),
        thread,
    ]);
    let result = outcome(&planned, TAP);
    assert_eq!(result["status"], "planned", "{result}");
    let geometry = coupon::geometry(&planned, TAP);
    assert_eq!(geometry["axialSites"].as_array().unwrap().len(), 1);
    assert_eq!(geometry["pitch"], 0.8);
    let path = planned
        .programs
        .iter()
        .flat_map(|program| &program.toolpaths)
        .find(|path| path.op.0 == TAP)
        .unwrap();
    let pitches: Vec<_> = path
        .spans
        .iter()
        .filter_map(|span| match span {
            chipwise_toolpath::Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .filter_map(|step| match step.curve {
            chipwise_geom::Curve3::Helix {
                from, to, normal, ..
            } => {
                let rise = (to - from).dot(normal.get()).abs();
                Some(rise * std::f64::consts::TAU / step.curve.sweep().unwrap())
            }
            _ => None,
        })
        .collect();
    assert!(!pitches.is_empty());
    assert!(
        pitches.iter().all(|pitch| (pitch - 0.8).abs() < 1e-6),
        "{pitches:?}"
    );
}

fn paired_holes(coupon: &Coupon) -> chipwise_cam::OperationTargets {
    let features: Vec<_> = coupon.part.analysis["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| {
            f["family"] == "holes"
                && f["record"]["diameter"] == 5.
                && !f["record"]["cbore"].is_object()
        })
        .map(|f| &f["id"])
        .collect();
    assert_eq!(features.len(), 2);
    serde_json::from_value(json!({"features":features})).unwrap()
}

#[test]
fn a_seated_plates_gap_changes_contact_without_changing_the_drill_stroke() {
    let coupon = Coupon::open(HOLES);
    let setup = chipwise_cam::Setup::default();
    let mut job = chipwise_cam::Job {
        workholding: Some(chipwise_cam::Workholding::Plate),
        stock: chipwise_cam::Stock::grown([0.; 3], [0.; 3]),
        operations: vec![Operation {
            id: TAP.into(),
            setup: setup.id.clone(),
            targets: Some(paired_holes(&coupon)),
            overrides: [("tool".into(), json!("drill5"))].into_iter().collect(),
            ..Operation::new(OpKind::Drilling)
        }],
        setups: vec![setup],
        ..Default::default()
    };
    let mut planner = Planner::default();
    let mut original = None;
    // The paired through holes require room for the drill point. Move the
    // plate away and back on the same planner to exercise invalidation.
    for (gap, blocked) in [
        (None, true),
        (Some(0.1), true),
        (Some(5.), false),
        (Some(0.), true),
    ] {
        let mut plate = json!({"id":"plate","kind":"box","seat":"stockBottom",
            "center":[0.,0.],"size":[150.,150.],"zMin":-25.,"zMax":-10.});
        if let Some(gap) = gap {
            plate["stockBottomGap"] = json!(gap);
        }
        job.fixtures = serde_json::from_value(json!({"items":[plate]})).unwrap();
        let planned = coupon.plan_with(&mut planner, job.clone());
        let setup = &planned.plan["setups"][0];
        let bottom = setup["incoming_stock"]["min"][2].as_f64().unwrap();
        assert_eq!(setup["fixtures"][0]["max"][2], bottom - gap.unwrap_or(0.));
        let result = &planned.operation_outcomes[0];
        assert_eq!(result["status"], "planned", "{result:?}");
        if blocked {
            assert_eq!(
                result["diagnostic"]["code"], "breakthrough_fixture",
                "{result:?}"
            );
            assert!(result["diagnostic"]["raiseMm"].is_null());
            assert!(
                result
                    .retained_contacts()
                    .iter()
                    .any(|hit| hit.blocks_post())
            );
        } else {
            assert!(result["diagnostic"].is_null(), "{result:?}");
            assert!(result.retained_contacts().is_empty());
        }
        let spans = &planned.programs[0].toolpaths[0].spans;
        assert!(
            spans
                .iter()
                .any(|s| matches!(s, chipwise_toolpath::Span::Cycle { .. }))
        );
        assert_eq!(spans, original.get_or_insert_with(|| spans.clone()));
    }
}

#[test]
fn multiple_indexed_holes_spot_and_drill_at_the_selected_angle() {
    let coupon = Coupon::open(HOLES);
    // Tilt the mount. The two straight holes in the model now require
    // an explicit index back to model Z.
    let mut setup = chipwise_cam::Setup::default();
    let (sin, cos) = 28_f64.to_radians().sin_cos();
    setup.axes.z = chipwise_cam::SetupAxis::along([0., -sin, cos]);
    let operation = |id: &str, kind| Operation {
        id: id.into(),
        setup: setup.id.clone(),
        targets: Some(paired_holes(&coupon)),
        overrides: [(
            "tool".into(),
            if kind == OpKind::Spot {
                json!("spot1")
            } else {
                json!("drill5")
            },
        )]
        .into_iter()
        .collect(),
        orientation: Some(chipwise_cam::Orientation::ToolAxis {
            axis: [0., 0., 1.],
            from: None,
        }),
        ..Operation::new(kind)
    };
    let job = chipwise_cam::Job {
        machine: "xyzac-table-table".into(),
        workholding: Some(chipwise_cam::Workholding::None),
        operations: vec![
            operation(TAP, OpKind::Spot),
            operation("ee924a84-5935-4936-bc05-72db85f141f5", OpKind::Drilling),
        ],
        setups: vec![setup],
        ..Default::default()
    };
    let planned = coupon.plan_with(&mut Planner::default(), job);
    assert_eq!(planned.operation_outcomes.len(), 2);
    for result in &planned.operation_outcomes {
        assert_eq!(result["status"], "planned", "{result:?}");
    }
    for path in &planned.programs[0].toolpaths {
        let count: usize = path
            .spans
            .iter()
            .map(|span| match span {
                chipwise_toolpath::Span::Cycle { holes, .. } => holes.len(),
                _ => 0,
            })
            .sum();
        assert_eq!(count, 2);
    }
}

#[test]
fn a_pilot_before_its_seat_clears_stock_to_the_back_of_the_blank() {
    let coupon = Coupon::open(STEP_HOLES);
    // Cut a Ø6.6 pilot inside the Ø9 through hole. The last 10 mm
    // below the future seat plus 0.5 mm backing would fit the Ø4
    // cutter. The full 20.5 mm in this blank takes the Ø6 instead.
    let mut setup = chipwise_cam::Setup::default();
    setup.origin.xy = chipwise_cam::OriginXY::Center;
    let mut job = chipwise_cam::Job {
        stock: chipwise_cam::Stock::grown([0., 0., 0.5], [0., 0., 0.]),
        workholding: Some(chipwise_cam::Workholding::None),
        operations: vec![Operation {
            id: TAP.into(),
            setup: setup.id.clone(),
            overrides: [("tool".into(), json!("em6"))].into_iter().collect(),
            geometry: Some(json!({"centers":[[-10.,-7.]], "diameter":6.6,
                "top_z":0., "bore_top_z":-10., "bottom_z":-20., "bottom":"through"})),
            ..Operation::new(OpKind::Holes)
        }],
        setups: vec![setup],
        ..Default::default()
    };
    let mut planner = Planner::default();
    let planned = coupon.plan_with(&mut planner, job.clone());
    let result = outcome(&planned, TAP);
    assert_eq!(result["status"], "planned", "{result}");
    assert_eq!(planned.programs[0].toolpaths[0].tool.0, "em6");

    job.operations[0]
        .overrides
        .insert("tool".into(), json!("em4"));
    let refused = coupon.plan_with(&mut planner, job);
    let result = outcome(&refused, TAP);
    assert_eq!(result["diagnostic"]["code"], "flute_length", "{result}");
    let detail = result["diagnostic"]["detail"].as_str().unwrap();
    assert!(
        detail.contains("20.50 mm") && detail.contains("12.00 mm"),
        "{detail}"
    );
}

#[test]
fn picked_reaming_pilot_prepares_both_holes_for_the_reamer() {
    verify_reaming_pilot(
        OpKind::Holes,
        json!({"hole_method":"drill", "tool":"drill4.8"}),
    );
}

#[test]
fn recipe_pilot_diameter_selects_the_undersize_drill_before_reaming() {
    verify_reaming_pilot(OpKind::Drilling, json!({"pilot_diameter_mm":4.8}));
}

fn verify_reaming_pilot(kind: OpKind, overrides: serde_json::Value) {
    let coupon = Coupon::open(HOLES);
    let targets = Some(paired_holes(&coupon));
    let pilot = Operation {
        id: TAP.into(),
        setup: "top".into(),
        targets: targets.clone(),
        method: Some("drill".into()),
        overrides: serde_json::from_value(overrides).unwrap(),
        ..Operation::new(kind)
    };
    let mut ream_targets = targets.clone().unwrap();
    ream_targets.features.truncate(1);
    ream_targets.axial = Some(
        serde_json::from_value(json!({
            "mode":"sameDiameter", "sameDepth":true, "order":"y", "reverse":true
        }))
        .unwrap(),
    );
    let ream = Operation {
        id: "ee924a84-5935-4936-bc05-72db85f141f5".into(),
        setup: "top".into(),
        targets: Some(ream_targets),
        ..Operation::new(OpKind::Reaming)
    };
    let ream_id = ream.id.clone();
    let planned = coupon.plan(vec![
        suggested(&coupon.suggestion("top", "facing")),
        pilot,
        ream,
    ]);
    for id in [TAP, &ream_id] {
        let result = outcome(&planned, id);
        assert_eq!(result["status"], "planned", "{result}");
    }
    let drill = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == TAP)
        .unwrap();
    assert_eq!(drill.params["pilot_diameter_mm"]["value"], 4.8);
    assert_eq!(drill.params["tool"]["value"], "drill4.8");
    let visits: Vec<_> = planned
        .programs
        .iter()
        .flat_map(|program| &program.toolpaths)
        .filter(|path| path.op.0 == ream_id)
        .flat_map(|path| &path.spans)
        .filter_map(|span| match span {
            chipwise_toolpath::Span::Cycle { cycle, holes, .. } => {
                assert_eq!(cycle.kind, chipwise_toolpath::CycleKind::Bore);
                Some(holes)
            }
            _ => None,
        })
        .flatten()
        .map(|hole| hole.top.y)
        .collect();
    assert_eq!(visits, [8., -8.]);
}

// The bores coupon's 6 mm through hole sits under a 14 x 4 counterbore.
// Drilling it authorizes removal of its own wall only: one 3 mm radius
// cylinder from the counterbore floor at part Z8 down to the part's bottom,
// though the drill enters at the top and runs on past the bottom.
#[test]
fn drill_under_a_counterbore_authorizes_its_wall() {
    let coupon = Coupon::open(BORES);
    let drill = coupon
        .suggested
        .operations
        .iter()
        .find(|op| op.kind == OpKind::Holes && op.name.contains("Ø6 mm"))
        .expect("suggested 6 mm hole")
        .id
        .clone();
    let planned = coupon.plan(vec![
        suggested(&coupon.suggestion("top", "facing")),
        suggested(&drill),
    ]);
    let result = outcome(&planned, &drill);
    assert_eq!(result["status"], "planned", "{result}");
    let program = planned
        .programs
        .iter()
        .find(|program| program.setup == "top")
        .unwrap();
    let removal = serde_json::to_value(&program.authorized_removal[&drill]).unwrap();
    assert_eq!(
        removal,
        json!([{"mouth":[11., 0., 8.], "axis_out":[0., 0., 1.], "depth_mm":8., "radius_mm":3.}])
    );
}

// The step-holes coupon's 4.2 mm blind hole is drilled to its modelled 118
// degree point. The drill authorizes the whole modelled opening: the 8 mm
// bore from the top at part Z20 and the cone below it to the apex,
// 2.1 / tan 59 degrees further down. Without the cone its point was proven
// cell by cell against the faceted cone and planning took 7 s (#76).
#[test]
fn a_blind_drill_authorizes_its_modelled_point() {
    let coupon = Coupon::open(STEP_HOLES);
    let drill = coupon
        .suggested
        .operations
        .iter()
        .find(|op| op.kind == OpKind::Holes && op.name.contains("Ø4.2 mm"))
        .expect("suggested 4.2 mm hole")
        .id
        .clone();
    let planned = coupon.plan(vec![
        suggested(&coupon.suggestion("top", "facing")),
        suggested(&drill),
    ]);
    let result = outcome(&planned, &drill);
    assert_eq!(result["status"], "planned", "{result}");
    let program = planned
        .programs
        .iter()
        .find(|program| program.setup == "top")
        .unwrap();
    let removal = serde_json::to_value(&program.authorized_removal[&drill]).unwrap();
    let [cylinder] = removal.as_array().unwrap().as_slice() else {
        panic!("{removal}");
    };
    assert_eq!(cylinder["mouth"], json!([-10., 7., 20.]), "{removal}");
    assert_eq!(cylinder["axis_out"], json!([0., 0., 1.]), "{removal}");
    for (key, expected) in [
        ("depth_mm", 8.0),
        ("radius_mm", 2.1),
        ("point_mm", 2.1 / 59.0_f64.to_radians().tan()),
    ] {
        let value = cylinder[key].as_f64().unwrap();
        assert!((value - expected).abs() < 1e-3, "{key} {value}: {removal}");
    }
}

#[test]
fn an_authored_peck_method_pecks_a_shallow_hole_without_a_cycle_override() {
    use chipwise_toolpath::{CycleKind, Span};

    let coupon = Coupon::open(STEP_HOLES);
    let drill = coupon
        .suggested
        .operations
        .iter()
        .find(|op| op.kind == OpKind::Holes && op.name.contains("Ø4.2 mm"))
        .expect("suggested 4.2 mm hole");
    let facing = coupon.suggestion("top", "facing");
    // The suggested helper only selects IDs. Pin the method on the actual job.
    let mut job = coupon.job(vec![suggested(&facing), suggested(&drill.id)]);
    let op = job
        .operations
        .iter_mut()
        .find(|op| op.id == drill.id)
        .unwrap();
    op.command = Some(chipwise_cam::authoring::CommandId::MachineHoles);
    op.method = Some("peck".into());
    let planned = coupon.plan_with(&mut chipwise_cam::Planner::default(), job);
    let result = outcome(&planned, &drill.id);
    assert_eq!(result["status"], "planned", "{result}");
    let cycles: Vec<_> = planned
        .programs
        .iter()
        .flat_map(|program| &program.toolpaths)
        .filter(|path| path.op.0 == drill.id)
        .flat_map(|path| &path.spans)
        .filter_map(|span| match span {
            Span::Cycle { cycle, .. } => Some(cycle),
            _ => None,
        })
        .collect();
    let [cycle] = cycles.as_slice() else {
        panic!("Expected one shallow peck cycle, got {cycles:?}");
    };
    assert_eq!(cycle.kind, CycleKind::Peck);
    assert!(cycle.peck.is_some_and(|distance| distance > 0.));
}

// A vise sits on the table, so its base below a tall stock never meets the
// machine's bed or saddle. The holes coupon on 32 mm of extra stock below
// it (42 mm in all) in the default vise on the generic three-axis mill:
// its blind 4.2 mm hole drills as it does in a thin plate.
#[test]
fn a_drill_in_a_vise_on_tall_stock_clears_the_machine_bed() {
    let mut coupon = Coupon::open(HOLES);
    coupon.suggested.machine = "xyz".into();
    coupon.suggested.stock = chipwise_cam::Stock::grown([2., 2., 32.], [2., 2., 0.]);
    let op = coupon
        .suggested
        .operations
        .iter_mut()
        .find(|op| op.name == "Machine 1 × Ø4.2 mm")
        .expect("suggested 4.2 mm hole");
    op.overrides.insert("tool".into(), json!("drill4.2"));
    let drill = op.id.clone();
    let planned = coupon.plan(vec![suggested(&drill)]);
    let setup = &planned.plan["setups"][0];
    assert_eq!(
        setup["vise"]["underStockClearance"], 0.,
        "{}",
        setup["vise"]
    );
    let result = outcome(&planned, &drill);
    assert_eq!(result["status"], "planned", "{result}");
}

// The step-holes coupon's 6 mm hole starts on a step 16 mm below the part's
// top, 17 below the stock's, past the 15 mm stickout of the short spot drill,
// so only the long one reaches it. The holes on the top take the short one,
// since each automatic tool depends only on its own toolpath. Each drilled
// size takes the drill of its diameter, and the 4.2 mm
// blind hole is drilled to its modelled point: 1 mm of top stock, 8 mm of
// wall, then 2.1 / tan 59° of 118° cone. Outlined only: tool choice and
// depths are settled before any path is planned.
#[test]
fn a_hole_below_a_deep_step_takes_the_long_spot_drill_and_each_size_its_drill() {
    let coupon = Coupon::open(STEP_HOLES);
    let ids = coupon
        .suggested
        .operations
        .iter()
        .filter(|op| matches!(op.kind.as_str(), "spot" | "holes"))
        .map(|op| suggested(&op.id))
        .collect();
    let outlined = coupon.outline(ids);
    let operations: Vec<_> = outlined.plan["setups"][0]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|op| op["enabled"] == true)
        .collect();
    let tool = |op: &serde_json::Value| op["params"]["tool"]["value"].as_str().unwrap().to_owned();
    let spots: Vec<_> = operations
        .iter()
        .filter(|op| op["kind"] == "spot")
        .collect();
    assert_eq!(spots.len(), 3, "{operations:?}");
    for spot in &spots {
        let fits = &spot["readouts"]["toolFits"];
        if spot["top_z"] == -17.0 {
            assert_eq!(*fits, json!(["spot-long"]), "{spot}");
            assert_eq!(tool(spot), "spot-long", "{spot}");
        } else {
            assert_eq!(spot["top_z"], -1.0, "{spot}");
            assert_eq!(*fits, json!(["spot1", "spot-long"]), "{spot}");
            assert_eq!(tool(spot), "spot1", "{spot}");
        }
    }
    let holes: std::collections::BTreeMap<_, _> = operations
        .iter()
        .filter(|op| op["kind"] == "holes")
        .map(|op| (tool(op), *op))
        .collect();
    assert_eq!(
        holes.keys().collect::<Vec<_>>(),
        ["drill4.2", "drill6", "drill9"],
        "{operations:?}"
    );
    let blind = holes["drill4.2"];
    assert_eq!(blind["bottom"], "drill_point", "{blind}");
    assert_eq!(blind["bottom_z"], -9.0, "{blind}");
    let tip = -9.0 - 2.1 / 59.0_f64.to_radians().tan();
    assert!(
        (blind["tip_limit_z"].as_f64().unwrap() - tip).abs() < 1e-3,
        "{tip}: {blind}"
    );
    for (drill, top) in [("drill6", -17.0), ("drill9", -1.0)] {
        assert_eq!(holes[drill]["bottom"], "through", "{}", holes[drill]);
        assert_eq!(holes[drill]["top_z"], top, "{}", holes[drill]);
    }
}

#[test]
fn prongs_have_one_drilling_cycle() {
    let coupon = Coupon::open(include_bytes!("../../../cam/fixtures/coupons/prongs.step"));
    let holes: Vec<_> = coupon.part.analysis["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["family"] == "holes")
        .collect();
    assert_eq!(holes.len(), 1);
    assert!(
        !coupon.part.analysis["features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["family"] == "hole_patterns")
    );
    assert_eq!(holes[0]["faces"].as_array().unwrap().len(), 3);
    assert_eq!(holes[0]["record"]["depth"], 15.);
    for kind in [OpKind::Holes, OpKind::Spot] {
        assert_eq!(
            coupon
                .suggested
                .operations
                .iter()
                .filter(|op| op.kind == kind)
                .count(),
            1,
            "{kind:?}"
        );
    }
    let drill = Operation {
        id: TAP.into(),
        setup: "top".into(),
        targets: Some(serde_json::from_value(json!({"faces":[15]})).unwrap()),
        ..Operation::new(OpKind::Drilling)
    };
    let planned = coupon.plan(vec![suggested(&coupon.suggestion("top", "facing")), drill]);
    let result = outcome(&planned, TAP);
    assert_eq!(result["status"], "planned", "{result}");
    let program = planned.programs.iter().find(|p| p.setup == "top").unwrap();
    let targets: Vec<_> = program
        .toolpaths
        .iter()
        .filter(|path| path.op.0 == TAP)
        .flat_map(|path| &path.spans)
        .filter_map(|span| match span {
            chipwise_toolpath::Span::Cycle { holes, .. } => Some(holes),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(targets.len(), 1);
    assert!(targets[0].top.z - targets[0].depth < 0.);
    let walls = serde_json::to_value(&program.authorized_removal[TAP]).unwrap();
    assert_eq!(walls.as_array().unwrap().len(), 3, "{walls}");
    assert!(
        walls
            .as_array()
            .unwrap()
            .iter()
            .all(|wall| wall["depth_mm"] == 3.)
    );
}

#[test]
fn spot_enters_the_pilot_below_the_counterbore() {
    let coupon = Coupon::open(BORES);
    let seat = coupon
        .suggested
        .operations
        .iter()
        .find(|op| op.kind == OpKind::Counterbore)
        .unwrap();
    let spot = Operation {
        id: TAP.into(),
        setup: "top".into(),
        targets: Some(serde_json::from_value(json!({"features":["holes:7.8"]})).unwrap()),
        ..Operation::new(OpKind::Spot)
    };
    let planned = coupon.plan(vec![
        suggested(&coupon.suggestion("top", "facing")),
        suggested(&seat.id),
        spot,
    ]);
    for id in [seat.id.as_str(), TAP] {
        let result = outcome(&planned, id);
        assert_eq!(result["status"], "planned", "{result}");
    }
    let geometry = coupon::geometry(&planned, TAP);
    assert_eq!(geometry["top_z"], -5., "{geometry}");
    assert_eq!(geometry["bottom_z"], -13.);
    let tips = spot_tips(&planned);
    // The pilot starts at part Z8. Its 6 mm, 90° spot is 3 mm deep.
    assert_eq!(tips.len(), 1);
    assert!((tips[0] - 5.).abs() < 1e-9);
}

fn spot_tips(planned: &chipwise_cam::Planned) -> Vec<f64> {
    planned
        .programs
        .iter()
        .flat_map(|program| &program.toolpaths)
        .filter(|path| path.op.0 == TAP)
        .flat_map(|path| &path.spans)
        .filter_map(|span| match span {
            chipwise_toolpath::Span::Cycle { holes, .. } => Some(holes),
            _ => None,
        })
        .flatten()
        .map(|hole| hole.top.z - hole.depth)
        .collect()
}

#[test]
fn spot_bottom_edits_change_both_cycles_and_undo_restores_the_automatic_depth() {
    let coupon = Coupon::open(HOLES);
    let setup = chipwise_cam::Setup::default();
    let mut job = chipwise_cam::Job {
        stock: chipwise_cam::Stock::grown([0.; 3], [0.; 3]),
        workholding: Some(chipwise_cam::Workholding::None),
        operations: vec![Operation {
            id: TAP.into(),
            setup: setup.id.clone(),
            targets: Some(paired_holes(&coupon)),
            overrides: [("tool".into(), json!("spot1"))].into_iter().collect(),
            ..Operation::new(OpKind::Spot)
        }],
        setups: vec![setup],
        ..Default::default()
    };
    let mut planner = Planner::default();
    // Both Ø5 holes start on the plate at part Z10. With the 90° point,
    // full width takes 2.5 mm while a chosen Bottom stops the point there.
    for (bottom, expected) in [
        (None, 7.5),
        (Some(json!({"from":"stockTop","offset":-0.65})), 9.35),
        (Some(json!({"from":"holeBottom","offset":9.})), 9.),
        (None, 7.5),
    ] {
        let settings = &mut job.operations[0].overrides;
        if let Some(value) = bottom {
            settings.insert("heights".into(), json!({"bottom":value}));
        } else {
            settings.remove("heights");
        }
        let planned = coupon.plan_with(&mut planner, job.clone());
        let tips = spot_tips(&planned);
        assert_eq!(tips.len(), 2, "{}", outcome(&planned, TAP));
        assert!(tips.iter().all(|z| (z - expected).abs() < 1e-8), "{tips:?}");
        assert_eq!(
            tips,
            spot_tips(&coupon.plan_with(&mut Planner::default(), job.clone()))
        );
    }
}

#[test]
fn mixed_counterbore_sizes_have_one_tool_and_cut_all_five_seats() {
    let coupon = Coupon::open(include_bytes!(
        "../../../cam/fixtures/coupons/motor-seats.step"
    ));
    let features: Vec<_> = coupon.part.analysis["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["family"] == "holes" && f["record"]["cbore"].is_object())
        .map(|f| &f["id"])
        .collect();
    assert_eq!(features.len(), 5);
    let seats = Operation {
        id: TAP.into(),
        setup: "top".into(),
        targets: Some(
            serde_json::from_value(json!({
                "axial":{"mode":"all", "order":"y", "reverse":true}
            }))
            .unwrap(),
        ),
        ..Operation::new(OpKind::Counterbore)
    };
    let planned = coupon.plan(vec![suggested(&coupon.suggestion("top", "facing")), seats]);
    let result = outcome(&planned, TAP);
    assert_eq!(result["status"], "planned", "{result}");
    let program = planned.programs.iter().find(|p| p.setup == "top").unwrap();
    let path = program
        .toolpaths
        .iter()
        .find(|path| path.op.0 == TAP)
        .unwrap();
    let mut visits = Vec::new();
    for center in path
        .spans
        .iter()
        .filter_map(|span| match span {
            chipwise_toolpath::Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .filter_map(|step| match step.curve {
            chipwise_geom::Curve3::Helix { center, .. } => Some(center),
            _ => None,
        })
    {
        let xy = center.truncate();
        if visits.last().is_none_or(|last| xy.distance(*last) > 1e-6) {
            visits.push(xy);
        }
    }
    assert_eq!(visits.len(), 5, "{visits:?}");
    assert!(visits.windows(2).all(|pair| pair[0].y >= pair[1].y));
    let walls = serde_json::to_value(&program.authorized_removal[TAP]).unwrap();
    let walls = walls.as_array().unwrap();
    for (radius, depth, count) in [(3.25, 3.3, 4), (11.25, 2.5, 1)] {
        assert_eq!(
            walls
                .iter()
                .filter(|wall| wall["radius_mm"] == radius
                    && (wall["depth_mm"].as_f64().unwrap() - depth).abs() < 1e-6)
                .count(),
            count,
            "{walls:?}"
        );
    }
}

/// Whether the operation plans with Reserve holes on, as its resolved
/// setting reads.
fn reserves_holes(op: &Operation) -> bool {
    op.params["reserve_holes"]["value"] == true
}

// A setup suggested with operations for its holes asks its roughing, as a
// setting the programmer sees, to leave the holes to them. A setup with
// none, such as the bores coupon's other side or any setup of the pocket
// coupon, leaves the setting off, as an added roughing has it. Returns how
// many roughing operations there are, and how many reserve holes.
fn suggested_roughing_reserves_holes_per_setup(job: &chipwise_cam::Job) -> (usize, usize) {
    let (mut roughing, mut reserving) = (0, 0);
    for setup in &job.setups {
        let here = || job.operations.iter().filter(|op| op.setup == setup.id);
        let holes =
            here().any(|op| op.kind.spec().ui_kinds[0].group == chipwise_cam::spec::Group::Holes);
        for op in here().filter(|op| op.kind == OpKind::Roughing) {
            assert_eq!(
                reserves_holes(op),
                holes,
                "{} {} {}",
                setup.id,
                op.id,
                op.params
            );
            roughing += 1;
            reserving += usize::from(holes);
        }
    }
    (roughing, reserving)
}

#[test]
fn suggested_roughing_reserves_holes_only_beside_hole_operations() {
    let bores = Coupon::open(BORES);
    let (_, reserving) = suggested_roughing_reserves_holes_per_setup(&bores.suggested);
    assert!(reserving > 0);
    // The job comes back without the suggestion's pins (#118). Planned
    // again, its saved roughing keeps the setting, and a value pinned on
    // it, as an edit pins it, wins.
    let outline = |job| {
        Planner::default()
            .outline(&bores.part, job, roughing::registry())
            .unwrap()
            .job
    };
    let again = outline(bores.suggested.clone());
    assert_eq!(
        suggested_roughing_reserves_holes_per_setup(&again).1,
        reserving
    );
    let mut pinned = bores.suggested.clone();
    let rough = pinned
        .operations
        .iter_mut()
        .find(|op| op.kind == OpKind::Roughing && reserves_holes(op))
        .unwrap();
    rough.overrides.insert("reserve_holes".into(), json!(false));
    let id = rough.id.clone();
    let off = outline(pinned);
    assert!(!reserves_holes(
        off.operations.iter().find(|op| op.id == id).unwrap()
    ));

    let (roughing, reserving) =
        suggested_roughing_reserves_holes_per_setup(&Coupon::open(POCKET).suggested);
    assert!(roughing > 0);
    assert_eq!(reserving, 0);
}

/// One drill runs past the seat in free space while the other one may
/// touch its parallel. A deeper tip on the latter must still be held.
#[test]
fn support_clearance_is_specific_to_the_operation_and_the_drill_point() {
    use chipwise_cam::{Job, Setup, Stock, Workholding};
    const SECOND: &str = "3e5ebee7-50fd-4373-b962-4a4134375de0";
    let coupon = Coupon::open(HOLES);
    let setup = Setup::default();
    let cycle = |id: &str, y: f64, tip: f64| {
        let feature = coupon.part.analysis["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                f["family"] == "holes"
                    && f["record"]["diameter"] == 5.
                    && f["record"]["location"][1]
                        .as_f64()
                        .is_some_and(|at| (at - y).abs() < 1e-6)
            })
            .unwrap();
        Operation {
            id: id.into(),
            setup: setup.id.clone(),
            targets: Some(serde_json::from_value(json!({"features":[feature["id"]]})).unwrap()),
            overrides: [
                ("tool".into(), json!("drill5")),
                ("depth_z_mm".into(), json!(tip)),
            ]
            .into_iter()
            .collect(),
            ..Operation::new(OpKind::Drilling)
        }
    };
    let mut planner = Planner::default();
    for tip in [-10., -10.02, -10.] {
        let job = Job {
            workholding: Some(Workholding::Plate),
            stock: Stock::grown([0.; 3], [0.; 3]),
            operations: vec![cycle(TAP, 8., -12.), cycle(SECOND, -8., tip)],
            setups: vec![setup.clone()],
            fixtures: serde_json::from_value(json!({"items":[{
               "id":"parallel-a","kind":"box","frame":"model","center":[0.,-8.],
               "size":[40.,6.],"zMin":-6.,"zMax":0.,"appliesTo":"all"
            },{
               "id":"parallel-b","kind":"box","frame":"model","center":[0.,14.],
               "size":[40.,2.],"zMin":-6.,"zMax":0.,"appliesTo":"all"
            }]}))
            .unwrap(),
            ..Default::default()
        };
        let planned = coupon.plan_with(&mut planner, job);
        for (id, bottom) in [(TAP, -2.), (SECOND, tip + 10.)] {
            let result = outcome(&planned, id);
            let blocked = planned
                .operation_outcomes
                .iter()
                .find(|op| op["id"] == id)
                .unwrap()
                .retained_contacts()
                .iter()
                .any(|hit| hit.blocks_post());
            assert_eq!(result["status"], "planned", "{result}");
            assert_eq!(blocked, id == SECOND && tip < -10., "{result}");
            let path = planned.programs[0]
                .toolpaths
                .iter()
                .find(|p| p.op.0 == id)
                .unwrap();
            assert!(
                (path.bounds().min.z - bottom).abs() < 1e-7,
                "{:?}",
                path.bounds()
            );
        }
    }
}

fn axial_coupon() -> Coupon {
    let mut coupon = Coupon::open(HOLES);
    coupon
        .suggested
        .setups
        .iter_mut()
        .find(|setup| setup.id == "top")
        .unwrap()
        .origin
        .xy = chipwise_cam::OriginXY::Center;
    coupon
}

#[test]
fn axial_same_diameter_seed_order_and_matching_reach_the_cycle() {
    let coupon = axial_coupon();
    let anchor = coupon.part.analysis["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["record"]["location"] == json!([-13., -8., 10.]) && f["family"] == "holes")
        .expect("the lower-left through hole");
    let seed = anchor["id"].as_str().unwrap();
    let drill = Operation {
        id: TAP.into(),
        setup: "top".into(),
        targets: Some(
            serde_json::from_value(json!({
                "features": [seed],
                "axial": {"mode":"sameDiameter", "sameDepth":true, "order":"y", "reverse":true}
            }))
            .unwrap(),
        ),
        overrides: [("tool".into(), json!("drill5"))].into_iter().collect(),
        ..Operation::new(OpKind::Drilling)
    };
    let job = coupon.job(vec![drill]);
    let planned = coupon.plan_with(&mut Planner::default(), job.clone());
    let sites = &coupon::geometry(&planned, TAP)["axialSites"];
    assert_eq!(sites.as_array().unwrap().len(), 2, "{sites}");
    assert_eq!(sites[0]["center"], json!([-13., 8.]));
    assert_eq!(sites[1]["center"], json!([-13., -8.]));
    assert_eq!(sites[0]["seedIds"], json!([seed]));
    let cycle_sites = |planned: &chipwise_cam::Planned| {
        planned
            .programs
            .iter()
            .flat_map(|program| &program.toolpaths)
            .filter(|path| path.op.0 == TAP)
            .flat_map(|path| &path.spans)
            .filter_map(|span| match span {
                chipwise_toolpath::Span::Cycle { holes, .. } => Some(holes),
                _ => None,
            })
            .flatten()
            .map(|hole| (hole.top.x, hole.top.y, hole.top.z - hole.depth))
            .collect::<Vec<_>>()
    };
    let motions = cycle_sites(&planned);
    assert_eq!(motions.len(), 2, "{}", outcome(&planned, TAP));
    assert_eq!((motions[0].0, motions[0].1), (-13., 8.));
    assert_eq!((motions[1].0, motions[1].1), (-13., -8.));
    let reopened_job = serde_json::from_slice(&serde_json::to_vec(&job).unwrap()).unwrap();
    let fresh = axial_coupon().plan_with(&mut Planner::default(), reopened_job);
    assert_eq!(coupon::geometry(&fresh, TAP)["axialSites"], *sites);
    assert_eq!(cycle_sites(&fresh), motions);
}

#[test]
fn axial_point_explicit_tip_height_reaches_cycle_motion() {
    let coupon = axial_coupon();
    let drill = Operation {
        id: TAP.into(),
        setup: "top".into(),
        targets: Some(serde_json::from_value(json!({
            "axial": {"mode":"points", "points":[{"id":"p1","position":[-13.,-8.,0.],"bottomZ":-6.25}]}
        })).unwrap()),
        overrides: [("tool".into(), json!("drill4.2"))].into_iter().collect(),
        ..Operation::new(OpKind::Drilling)
    };
    let planned = coupon.plan(vec![drill]);
    let sites = &coupon::geometry(&planned, TAP)["axialSites"];
    assert_eq!(sites[0]["id"], "p1");
    assert_eq!(sites[0]["bottomZ"], -6.25);
    let holes: Vec<_> = planned
        .programs
        .iter()
        .flat_map(|program| &program.toolpaths)
        .filter(|path| path.op.0 == TAP)
        .flat_map(|path| &path.spans)
        .filter_map(|span| match span {
            chipwise_toolpath::Span::Cycle { holes, .. } => Some(holes),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(holes.len(), 1, "{}", outcome(&planned, TAP));
    assert_eq!([holes[0].top.x, holes[0].top.y], [-13., -8.]);
    let origin = planned.plan["setups"][0]["origin_model"][2]
        .as_f64()
        .unwrap();
    assert!((holes[0].top.z - holes[0].depth - (origin - 6.25)).abs() < 1e-9);
}

#[test]
fn axial_containment_recomputes_diameter_range_with_a_nested_exclusion() {
    let coupon = axial_coupon();
    let mut loops = coupon.part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|face| coupon.part.face_chains(face["id"].as_u64()? as usize).ok())
        .find(|loops| loops.len() == 5)
        .expect("plate top with outer loop and four holes");
    let circle_index = loops
        .iter()
        .position(|chain| {
            coupon
                .part
                .resolve_chain(chain)
                .unwrap()
                .iter()
                .all(|[x, y, _]| (x + 13.).hypot(y + 8.) < 3.)
        })
        .expect("lower-left opening loop");
    let circle = loops.remove(circle_index);
    let outline = loops
        .into_iter()
        .find(|chain| {
            let points = coupon.part.resolve_chain(chain).unwrap();
            points.iter().any(|[x, _, _]| *x == -20.) && points.iter().any(|[x, _, _]| *x == 20.)
        })
        .expect("plate outline loop");
    let drill = Operation {
        id: TAP.into(),
        setup: "top".into(),
        targets: Some(
            serde_json::from_value(json!({
                "axial": {
                    "mode":"diameterRange", "range":{"min":5.,"max":5.},
                    "containment":[outline,circle], "checkOcclusions":false, "order":"x"
                }
            }))
            .unwrap(),
        ),
        ..Operation::new(OpKind::Drilling)
    };
    let planned = coupon.outline(vec![drill]);
    let selected = coupon::geometry(&planned, TAP);
    assert_eq!(
        selected["axialSites"].as_array().unwrap().len(),
        2,
        "{selected}"
    );
    assert_eq!(selected["axialSites"][0]["center"], json!([-13., 8.]));
    assert_eq!(selected["axialSites"][1]["center"], json!([13., 0.]));
    assert_eq!(
        selected["axialOmissions"][0]["reason"],
        "outsideContainment"
    );
}
