use chipwise_cam::spec::OpKind;
use chipwise_cam::{Job, Part, Planned, Planner, Stock, Workholding, analyse_step};
use serde_json::json;

#[path = "support/coupon.rs"]
mod coupon;
#[path = "support/wavefront.rs"]
mod wavefront;

fn plan(part: &Part, job: Job) -> Result<Planned, String> {
    Planner::default().plan_preview_with_registry(
        part,
        chipwise_cam::Planner::default()
            .with_suggested_setups(part, job)
            .unwrap(),
        wavefront::registry(),
    )
}

const BRACKET: &[u8] = include_bytes!("../../../cam/samples/bracket.step");

/// The drilled plate's through hole seats the stock on parallels.
#[test]
fn the_drilled_plate_defaults_to_a_vise_on_parallels_and_explicit_modes_remove_it() {
    vise_by_default_and_explicit_modes_remove_it(include_bytes!(
        "../../../cam/fixtures/coupons/drilled-plate.step"
    ));
}

/// With no workholding chosen the setup is held in the automatic vise, its
/// jaws gripping 6 mm and the stock seated on two parallels, and its side
/// limit 1 mm above the grip. Choosing no workholding, clamps or a plate
/// removes the vise, the limit and the parallels.
fn vise_by_default_and_explicit_modes_remove_it(step: &[u8]) {
    let part = analyse_step(step).unwrap();
    let job = Job {
        setups: vec![Default::default()],
        ..Job::default()
    };
    let checked = plan(&part, job).unwrap();
    assert_eq!(
        checked.plan["job_settings"]["workholding"],
        json!({"value":"vise","source":"auto"})
    );
    let setup = &checked.plan["setups"][0];
    assert_eq!(
        setup["workholding"],
        checked.plan["job_settings"]["workholding"]
    );
    assert_eq!(setup["vise"]["gripDepth"], 6.);
    assert_eq!(setup["vise"]["gripDepthSource"], "auto");
    let fixtures = setup["fixtures"].as_array().unwrap();
    assert_eq!(
        fixtures
            .iter()
            .filter(|item| item["kind"] == "vise" && item["drawnOnly"] != true)
            .count(),
        2
    );
    assert_eq!(
        fixtures.iter().filter(|item| item["kind"] == "box").count(),
        2
    );
    assert_eq!(setup["parallels"], true);
    assert_eq!(
        setup["vise_lowest_side_z"]["value"],
        setup["stock"]["min"][2].as_f64().unwrap() + 7.
    );

    let mut job = checked.job;
    job.setups[0].vise = Some(serde_json::from_value(json!({"gripDepth":6.})).unwrap());
    for (mode, value) in [
        (Workholding::None, "none"),
        (Workholding::Clamps, "clamps"),
        (Workholding::Plate, "plate"),
    ] {
        job.workholding = Some(mode);
        assert_eq!(serde_json::to_value(&job).unwrap()["workholding"], value);
        let changed = plan(&part, job.clone()).unwrap();
        let setup = &changed.plan["setups"][0];
        assert_eq!(setup["workholding"], json!({"value":value,"source":"job"}));
        assert!(setup["vise"].is_null() && setup["vise_lowest_side_z"].is_null());
        assert_eq!(setup["fixtures"], json!([]));
    }
}

#[test]
fn default_cube_workholding_across_material_catalog() {
    let part = analyse_step(include_bytes!(
        "../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let catalog = chipwise_cam::cutting::catalog();
    for material in catalog["materials"].as_array().unwrap() {
        let name = material["name"].as_str().unwrap();
        let job = Job {
            material: name.into(),
            ..Job::default()
        };
        let planned = plan(&part, job).unwrap();
        let adequacy = &planned.plan["setups"][0]["workholding_adequacy"];
        eprintln!(
            "Cube {name} {adequacy} export={:?}",
            planned.export.blocking_reasons
        );
        assert!(
            planned.export.eligible,
            "{name}: {:?}",
            planned.export.blocking_reasons
        );
        assert_ne!(adequacy["classification"], "REFUSE", "{name}: {adequacy}");
        if name == "acetal" {
            assert_eq!(adequacy["classification"], "OK", "{adequacy}");
            let rough = planned
                .job
                .operations
                .iter()
                .find(|op| op.kind == OpKind::Roughing)
                .unwrap();
            assert_eq!(rough.status.as_deref(), Some("planned"));
            assert!(
                rough.readouts.get("peakPowerKw").is_none(),
                "{}",
                rough.readouts
            );
            let load = &rough.readouts["cuttingLoad"];
            assert!(
                load["radialEngagementMm"].as_f64().unwrap()
                    <= 0.15 * load["effectiveDiameterMm"].as_f64().unwrap() + 1e-6,
                "{load}"
            );
        }
    }
}

#[test]
fn tiny_vise_workholding_refuses_facing() {
    let part = analyse_step(BRACKET).unwrap();
    let job = Job {
        stock: Stock::grown([2., 2., 1.], [2., 2., 3.]),
        setups: vec![chipwise_cam::Setup {
            vise: Some(serde_json::from_value(json!({"gripDepth":0.05})).unwrap()),
            ..Default::default()
        }],
        ..Job::default()
    };
    let mut planner = Planner::default();
    let mut job = planner
        .outline(
            &part,
            chipwise_cam::Planner::default()
                .with_suggested_setups(&part, job)
                .unwrap(),
            chipwise_cam::engine::NextRegistry::production(),
        )
        .unwrap()
        .job;
    for op in &mut job.operations {
        op.enabled = op.kind == OpKind::Facing;
    }
    let planned = plan(&part, job).unwrap();
    let assessment = &planned.plan["setups"][0]["workholding_adequacy"];
    assert_eq!(assessment["classification"], "REFUSE", "{assessment}");
    assert!(assessment["safetyFactor"].as_f64().unwrap() < 1.);
    let heaviest = &assessment["heaviestOperation"];
    assert_eq!(
        planned
            .job
            .operations
            .iter()
            .find(|op| heaviest["id"] == op.id)
            .unwrap()
            .kind,
        OpKind::Facing
    );
    assert_eq!(planned.readiness["state"], "blocked");
    assert!(!planned.export.eligible);
    let blocker = planned.readiness["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| {
            finding["kind"] == "workholding_adequacy_refused"
                && finding["target"]["op"] == heaviest["id"]
        })
        .unwrap();
    let factor = planned
        .workholding_findings
        .iter()
        .find(|finding| finding.code == chipwise_finding::code::HOLDING_FACTOR)
        .expect("typed refusal threshold");
    assert!(!factor.blocks_post(), "workholding estimates are advisory");
    assert_eq!(factor.op.as_deref(), heaviest["id"].as_str());
    assert_eq!(factor.limit, Some(1.));
    assert_eq!(factor.observed, assessment["safetyFactor"].as_f64());
    assert!(
        blocker["workholdingFindings"]
            .as_array()
            .unwrap()
            .contains(&json!(factor))
    );
}

/// Each setup sizes its jaws from its own vise; one setup's vise never
/// reaches another (#45).
#[test]
fn each_setup_is_held_in_its_own_vise() {
    const FLIP: &[u8] = include_bytes!("../../../cam/fixtures/coupons/flip.step");
    let part = analyse_step(FLIP).unwrap();
    let vise =
        |width: f64| serde_json::from_value(json!({"jawWidth":width,"gripDepth":3.0})).unwrap();
    let job = Job {
        setups: ["top", "bottom"]
            .map(|side| chipwise_cam::Setup {
                id: side.into(),
                axes: chipwise_cam::SetupAxes::facing(side).unwrap(),
                vise: (side == "bottom").then(|| vise(20.0)),
                ..chipwise_cam::Setup::default()
            })
            .into(),
        ..Job::default()
    };
    let checked = plan(&part, job.clone()).unwrap();
    let setups = checked.plan["setups"].as_array().unwrap();
    let jaw_width = |setup: &serde_json::Value| {
        let jaw = setup["fixtures"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["kind"] == "vise")
            .expect("vise jaw");
        let along = if setup["vise"]["axis"] == "Y" { 1 } else { 0 };
        jaw["max"][along].as_f64().unwrap() - jaw["min"][along].as_f64().unwrap()
    };
    let [top, bottom] = setups.as_slice() else {
        panic!("two setups: {}", checked.plan["setups"]);
    };
    assert_eq!(top["vise"]["jawWidth"], 150.0);
    assert_eq!(top["vise"]["gripDepthSource"], "auto");
    assert_eq!(bottom["vise"]["jawWidth"], 20.0);
    assert_eq!(bottom["vise"]["gripDepth"], 3.0);
    assert!((jaw_width(top) - 150.0).abs() < 1e-9);
    assert!((jaw_width(bottom) - 20.0).abs() < 1e-9);

    // A clamp in the top setup holds only that setup.
    let mut clamped = job;
    clamped.fixtures =
        serde_json::from_value(json!({"items":[{"id":"toe","kind":"clamp","setup":"top",
        "center":[0.0,15.0],"size":[20.0,20.0],"zMin":0.0,"zMax":15.0}]}))
        .unwrap();
    let checked = plan(&part, clamped).unwrap();
    let holding = |index: usize| checked.plan["setups"][index]["workholding"]["value"].clone();
    assert_eq!((holding(0), holding(1)), (json!("clamps"), json!("vise")));
}

/// A second side is held on what the first side left. Once the top is
/// faced, the bottom setup rests on the faced surface, and its jaws and side
/// limit stand on that surface, not on the far face of the blank (#119).
#[test]
fn a_second_side_is_held_on_the_stock_the_first_side_left() {
    const FLIP: &[u8] = include_bytes!("../../../cam/fixtures/coupons/flip.step");
    let coupon = coupon::Coupon::open(FLIP);
    let facing = coupon.suggestion("top", "facing");
    // The underside pocket, so that the bottom setup plans a path.
    let pocket = "3c1275d1-1008-407e-ba03-abb216640731";
    let sequence = || {
        let mut rough = chipwise_cam::Operation {
            id: pocket.into(),
            setup: "bottom".into(),
            targets: Some(serde_json::from_value(json!({"faces":[23]})).unwrap()),
            ..chipwise_cam::Operation::new(OpKind::Roughing)
        };
        rough.overrides.insert("tool".into(), json!("em4"));
        vec![coupon::suggested(&facing), rough]
    };
    let z = |value: &serde_json::Value| value.as_f64().unwrap_or_else(|| panic!("{value}"));
    let jaws = |setup: &serde_json::Value| -> Vec<[f64; 2]> {
        setup["fixtures"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["kind"] == "vise" && item["drawnOnly"] != true)
            .map(|jaw| [z(&jaw["min"][2]), z(&jaw["max"][2])])
            .collect()
    };

    // Before paths are planned nothing is known to be cut: both setups are
    // shown held on the blank.
    let outline = coupon.outline(sequence());
    let [top, bottom] = outline.plan["setups"].as_array().unwrap().as_slice() else {
        panic!("two setups: {}", outline.plan["setups"]);
    };
    for setup in [top, bottom] {
        assert_eq!(setup["incoming_stock_source"], "blank");
        assert_eq!(setup["incoming_stock"], setup["stock"]);
    }
    let blank = bottom["stock"].clone();
    let blank_floor = z(&blank["min"][2]);
    assert_eq!(jaws(bottom).len(), 2);
    assert!(jaws(bottom).iter().all(|jaw| jaw[0] == blank_floor));

    let planned = coupon.plan(sequence());
    for id in [facing.as_str(), pocket] {
        let result = coupon::outcome(&planned, id);
        assert_eq!(result["status"], "planned", "{result}");
    }
    let [top, bottom] = planned.plan["setups"].as_array().unwrap().as_slice() else {
        panic!("two setups: {}", planned.plan["setups"]);
    };
    assert_eq!(top["incoming_stock_source"], "blank");
    assert_eq!(top["incoming_stock"], top["stock"]);
    assert_eq!(bottom["incoming_stock_source"], "carried");
    // Heights and clearance read what this setup starts from as well (#175,
    // `a_later_setup_clears_the_stock_it_starts_from`), not the blank.
    assert_ne!(bottom["stock"], blank);

    // Turned over, the faced top is the surface the part rests on. It is
    // the part's own face, above the blank's by the stock that was faced off.
    let seat = z(&bottom["incoming_stock"]["min"][2]);
    let part_floor = z(&bottom["part_bounds"]["min"][2]);
    assert!(part_floor - blank_floor > 0.5, "{part_floor} {blank_floor}");
    assert!((seat - part_floor).abs() < 0.05, "{seat} {part_floor}");
    let grip = z(&bottom["vise"]["gripDepth"]);
    assert_eq!(jaws(bottom).len(), 2);
    for [low, high] in jaws(bottom) {
        assert_eq!(low, seat);
        assert!((high - seat - grip).abs() < 1e-9, "{high} {seat} {grip}");
    }
    assert!(z(&bottom["vise_lowest_side_z"]["value"]) > seat + grip);
    // Facing leaves the sides alone, so the jaws meet the full width.
    assert_eq!(bottom["gripped_stock"], bottom["incoming_stock"]);

    // A setup that plans no paths has nothing cut against its vise. It
    // stays shown on the blank.
    let top_only = coupon.plan(vec![coupon::suggested(&facing)]);
    let bottom = &top_only.plan["setups"][1];
    assert_eq!(bottom["incoming_stock_source"], "blank");
    assert_eq!(bottom["incoming_stock"], blank);
}

/// A later setup clears the stock the earlier ones left, not the blank
/// (#175). Its stock box contains what is there, every target's stock top is
/// at or below it, and the first side's facing shows as a shallower box than
/// the blank: what was the blank's top is now this setup's far face.
#[test]
fn a_later_setup_clears_the_stock_it_starts_from() {
    const FLIP: &[u8] = include_bytes!("../../../cam/fixtures/coupons/flip.step");
    let part = analyse_step(FLIP).unwrap();
    let job = Job {
        setups: ["top", "bottom"]
            .map(|side| chipwise_cam::Setup {
                id: side.into(),
                axes: chipwise_cam::SetupAxes::facing(side).unwrap(),
                secondary_roughing: side == "bottom",
                ..chipwise_cam::Setup::default()
            })
            .into(),
        ..Job::default()
    };
    let checked = plan(&part, job).unwrap();
    let [top, bottom] = checked.plan["setups"].as_array().unwrap().as_slice() else {
        panic!("two setups");
    };
    assert_eq!(bottom["incoming_stock_source"], "carried", "{bottom}");
    let bounds = |value: &serde_json::Value| -> chipwise_cam::Bounds {
        serde_json::from_value(value.clone()).unwrap()
    };
    let (blank, clear, faces) = (
        bounds(&top["stock"]),
        bounds(&bottom["stock"]),
        bounds(&bottom["incoming_stock"]),
    );
    for axis in 0..3 {
        assert!(
            clear.min[axis] <= faces.min[axis] + 1e-9,
            "{clear:?} {faces:?}"
        );
        assert!(
            clear.max[axis] >= faces.max[axis] - 1e-9,
            "{clear:?} {faces:?}"
        );
    }
    assert!(clear.min[2] > blank.min[2] + 0.5, "{clear:?} {blank:?}");
    for target in bottom["operations"].as_array().unwrap() {
        if let Some(z) = target["top_z"].as_f64() {
            assert!(z <= clear.max[2] + 1e-9, "{} top {z}", target["id"]);
        }
    }
}

/// The two sides' outside profiles overlap. The first side's walls stop a
/// side clearance above the jaws, so the second side reaches past its grip
/// by that clearance too, and no ring of stock stays round the part.
#[test]
fn the_second_side_profile_reaches_past_where_the_first_side_stopped() {
    const TALL: &[u8] = include_bytes!("../../../cam/fixtures/coupons/tall-block.step");
    let coupon = coupon::Coupon::open_with(
        TALL,
        Job {
            setups: ["top", "bottom"]
                .map(|side| chipwise_cam::Setup {
                    id: side.into(),
                    axes: chipwise_cam::SetupAxes::facing(side).unwrap(),
                    secondary_roughing: side == "bottom",
                    ..chipwise_cam::Setup::default()
                })
                .into(),
            ..Job::default()
        },
    );
    let [top, bottom] = ["top", "bottom"].map(|side| coupon.suggestion(side, "outside_profile"));
    let planned = coupon.plan(vec![
        coupon::suggested(&coupon.suggestion("top", "facing")),
        coupon::suggested(&top),
        coupon::suggested(&coupon.suggestion("bottom", "facing")),
        coupon::suggested(&bottom),
    ]);
    // Cut tips in model coordinates: the top profile cuts down to its lowest,
    // the bottom one up to its highest.
    let cut_z = |id: &str| -> Vec<f64> {
        let result = coupon::outcome(&planned, id);
        assert_eq!(result["status"], "planned", "{result}");
        planned
            .programs
            .iter()
            .flat_map(|program| &program.toolpaths)
            .filter(|path| path.op.0 == id)
            .flat_map(|path| &path.spans)
            .flat_map(|span| match span {
                chipwise_toolpath::Span::ConstantAxis { moves, .. } => moves.as_slice(),
                _ => &[],
            })
            .filter(|cut| cut.kind == chipwise_toolpath::MoveKind::Cut)
            .flat_map(|cut| [cut.curve.start().z, cut.curve.end().z])
            .collect()
    };
    let top_low = cut_z(&top).into_iter().fold(f64::INFINITY, f64::min);
    let bottom_high = cut_z(&bottom).into_iter().fold(f64::NEG_INFINITY, f64::max);
    assert!(
        bottom_high >= top_low + 0.1,
        "first side stops at {top_low}, second side reaches {bottom_high}"
    );
}

#[test]
fn an_inside_contour_can_cross_the_seat_only_where_there_is_room() {
    use chipwise_cam::{ChainSide, Operation, OperationTargets, Setup};
    const ID: &str = "c0f31b48-2dc3-40b5-a9e4-b9604ae1bd8d";
    let coupon = coupon::Coupon::open_with(
        include_bytes!("../../../cam/fixtures/coupons/motor-seats.step"),
        Job {
            stock: Stock::grown([2., 2., 0.], [2., 2., 0.]),
            setups: vec![Setup {
                vise: Some(
                    serde_json::from_value(json!({"gripDepth":4., "underStockClearance":2.}))
                        .unwrap(),
                ),
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    // Central Ø16 opening through the Ø22.5 counterbore in a 10 mm plate.
    let rim = |z: f64, radius: f64| {
        coupon.part.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|face| {
                face["centroid"][2]
                    .as_f64()
                    .is_some_and(|c| (c - z).abs() < 1e-6)
            })
            .flat_map(|face| {
                coupon
                    .part
                    .face_chains(face["id"].as_u64().unwrap() as usize)
                    .unwrap()
            })
            .find(|chain| {
                let [x, y, _] = coupon.part.resolve_chain(chain).unwrap()[0];
                (x.hypot(y) - radius).abs() < 1e-6
            })
            .unwrap()
    };
    let mut inner = rim(7.5, 8.);
    inner.side = Some(ChainSide::Inside);
    let build = |chains, below: f64| {
        let mut op = Operation {
            id: ID.into(),
            setup: "top".into(),
            targets: Some(OperationTargets {
                chains,
                ..Default::default()
            }),
            ..Operation::new(OpKind::OutsideProfile)
        };
        op.overrides.insert("tool".into(), json!("em6"));
        op.overrides.insert(
            "heights".into(),
            json!({"bottom":{"from":"modelBottom","offset":-below}}),
        );
        let mut rough = Operation {
            id: "c8b025d7-cafb-4450-b357-8bccd31a884a".into(),
            setup: "top".into(),
            targets: Some(serde_json::from_value(json!({"chains":[rim(7.5,8.)]})).unwrap()),
            ..Operation::new(OpKind::Roughing)
        };
        rough.overrides.insert("tool".into(), json!("em6"));
        rough
            .overrides
            .insert("heights".into(), json!({"bottom":{"from":"modelBottom"}}));
        rough
            .overrides
            .insert("radial_allowance_mm".into(), json!(0.0));
        rough
            .overrides
            .insert("bottom_allowance_mm".into(), json!(0.0));
        coupon.job(vec![rough, op])
    };
    let mut planner = Planner::default();
    let planned = coupon.plan_with(&mut planner, build(vec![inner.clone()], 0.2));
    let result = coupon::outcome(&planned, ID);
    assert_eq!(result["status"], "planned", "{result}");
    let op = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == ID)
        .unwrap();
    assert!(op.readouts["viseLimited"].is_null(), "{}", op.readouts);
    assert!(
        (op.readouts["contourDepth"]["deepestLoopZ"]
            .as_f64()
            .unwrap()
            + 10.2)
            .abs()
            < 1e-7,
        "{}",
        op.readouts
    );
    let mut separate = build(vec![inner.clone()], 0.);
    let op = separate
        .operations
        .iter_mut()
        .find(|op| op.id == ID)
        .unwrap();
    op.overrides.remove("heights");
    op.overrides.insert("breakthrough_mm".into(), json!(0.15));
    let planned = coupon.plan_with(&mut planner, separate);
    let result = coupon::outcome(&planned, ID);
    assert_eq!(result["status"], "planned", "{result}");
    let op = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == ID)
        .unwrap();
    assert_eq!(
        op.readouts["heights"]["used"]["bottom"]["z"], -10.15,
        "{}",
        op.readouts
    );
    let mut outer = rim(10., 35.0_f64.hypot(35.));
    outer.side = Some(ChainSide::Outside);
    let mixed = coupon.plan_with(&mut planner, build(vec![inner.clone(), outer], 0.2));
    let result = coupon::outcome(&mixed, ID);
    assert!(
        result["reason"]
            .as_str()
            .is_some_and(|s| s.contains("vise side limit")),
        "{result}"
    );
    // A vise with no room below the stock is itself a support.
    let mut blocked = build(vec![inner.clone()], 0.02);
    blocked.setups[0]
        .vise
        .as_mut()
        .unwrap()
        .under_stock_clearance = 0.;
    let held = coupon.plan_with(&mut planner, blocked);
    let result = coupon::outcome(&held, ID);
    assert!(
        result["reason"]
            .as_str()
            .is_some_and(|m| m.contains("Vise base below stock")),
        "{result}"
    );
    for below in [0.0, 0.02, 0.2] {
        let mut job = build(vec![inner.clone()], below);
        job.fixtures = serde_json::from_value(json!({"items":[{
            "id":"plate","name":"Fixture plate","kind":"box","center":[0,0],
            "size":[22,22],"zMin":-2,"zMax":0,"frame":"model",
            "appliesTo":"all","setup":"top"
        }]}))
        .unwrap();
        let held = coupon.plan_with(&mut planner, job);
        let result = coupon::outcome(&held, ID);
        let op = held.job.operations.iter().find(|op| op.id == ID).unwrap();
        if below == 0. {
            assert_eq!(result["status"], "planned", "{result}");
            assert_eq!(op.readouts["heights"]["used"]["bottom"]["z"], -10.);
        } else {
            assert_eq!(result["status"], "refused", "{result}");
            assert!(
                result["reason"]
                    .as_str()
                    .is_some_and(|m| m.contains("plate")),
                "{result}"
            );
        }
    }
}
