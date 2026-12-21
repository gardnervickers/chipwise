//! Adaptive cuts next to open walls and inside channels (#569, #174).

use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl, SimControl,
    job::{Origin, OriginZ, Setup, Stock, Workholding},
};
use chipwise_cam::Orientation;
use serde_json::json;

fn rough_job(stock: Stock, axis: Option<[f64; 3]>) -> Job {
    let setup = Setup {
        origin: Origin {
            z: OriginZ::Custom,
            custom: Some([0.; 3]),
            ..Default::default()
        },
        ..Default::default()
    };
    let id = setup.id.clone();
    let mut job = Job {
        machine: "xyzac-table-table".into(),
        setups: vec![setup],
        stock,
        workholding: Some(Workholding::None),
        ..Default::default()
    };
    job.add_operation(
        "roughing",
        &id,
        Default::default(),
        None,
        Default::default(),
    )
    .unwrap();
    let op = &mut job.operations[0];
    op.orientation = axis.map(|axis| Orientation::ToolAxis { axis, from: None });
    job
}

/// Roughs `step` in `stock` with a 6 mm flat at 1.5 mm stepover, 0.3 mm on
/// the walls and 0.2 mm on the floor, and checks each point: `true` where
/// the job must cut the blank away, `false` where the blank must stand.
fn rough(
    step: &[u8],
    stock: Stock,
    axis: Option<[f64; 3]>,
    floor: f64,
    points: &[([f64; 3], bool)],
) {
    let part = Part::from_step(step).unwrap();
    let mut job = rough_job(stock, axis);
    let op = &mut job.operations[0];
    for (key, value) in [
        ("tool", json!("em6")),
        ("stepdown_mm", json!(4.0)),
        ("fine_stepdown_mm", json!(4.0)),
        ("stepover_mm", json!(1.5)),
        ("max_engagement_pct", json!(35.0)),
        ("radial_allowance_mm", json!(0.3)),
        ("bottom_allowance_mm", json!(0.2)),
        ("floor_z_mm", json!(floor)),
    ] {
        op.overrides.insert(key.into(), value);
    }
    let document = Document::new(part, job);
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    let verification = engine
        .verify(&document, &plan, &SimControl::default())
        .unwrap();
    let [replay] = verification.setups() else {
        panic!("one setup")
    };
    assert!(replay.posted() && replay.stock_chain_complete());
    let stock = replay.stock();
    assert_eq!(stock.summary.gouge_max_mm, 0.);
    assert_eq!(stock.summary.collisions, 0);
    for &(point, cut) in points {
        assert!(stock.contains(point, -1.), "no blank at {point:?}");
        assert_eq!(
            !stock.contains(point, f64::INFINITY),
            cut,
            "cut at {point:?}"
        );
    }
}

/// `tilted-pocket.step` tipped back upright for the 28° tool axis, its
/// pocket floor at 4 the operation's floor, so 4.2 mm is the last level.
/// Below the plate's lower side the box blank leaves a wedge
/// `(6 - z) tan 28°` wide, 0.96 mm at the level: 0.66 mm beyond the
/// allowance, which was left. Points in that wedge are cut; the allowance
/// and the blank below the floor stand.
#[test]
fn a_tilted_plates_open_wedge_is_cut_at_its_last_level() {
    let (s, c) = 28f64.to_radians().sin_cos();
    let point = |x: f64, y: f64, z: f64| [x, y * c - z * s, y * s + z * c];
    let mut points = Vec::new();
    for x in [-6., 0., 6.] {
        points.push((point(x, -10.7, 4.4), true));
        points.push((point(x, -10.5, 4.3), true));
        points.push((point(x, -10.15, 4.5), false));
        points.push((point(x, -10.7, 3.9), false));
    }
    rough(
        include_bytes!("../../../cam/fixtures/coupons/tilted-pocket.step"),
        Stock::grown([0.; 3], [0., 0., 0.5]),
        Some([0., -s, c]),
        4.0,
        &points,
    );
}

/// `pocket.step`, a 40 x 30 x 10 plate, upright in a blank 0.6 mm over on
/// every side, roughed down to its pocket floor at 6: a skin 0.3 mm
/// beyond the allowance all round, which was left. The skin above the
/// floor is cut; the allowance and the skin below the floor stand.
#[test]
fn an_upright_plates_thin_open_skin_is_cut() {
    rough(
        include_bytes!("../../../cam/fixtures/coupons/pocket.step"),
        Stock::grown([0.6, 0.6, 0.], [0.6, 0.6, 1.]),
        None,
        6.0,
        &[
            ([20.45, 0., 8.], true),
            ([0., -15.45, 7.], true),
            ([-20.45, 5., 6.5], true),
            ([20.15, 0., 8.], false),
            ([20.45, 0., 5.], false),
        ],
    );
}

fn channel_job(
    step: &[u8],
    tool: &str,
    allowance: f64,
    floor: f64,
) -> (Engine, Document, chipwise::Plan) {
    let mut job = rough_job(Stock::grown([0.; 3], [0.; 3]), None);
    for (key, value) in [
        ("tool", json!(tool)),
        ("stepdown_mm", json!(2.0)),
        ("fine_stepdown_mm", json!(2.0)),
        ("stepover_mm", json!(0.8)),
        ("max_engagement_pct", json!(20.0)),
        ("radial_allowance_mm", json!(allowance)),
        ("bottom_allowance_mm", json!(0.0)),
        ("floor_z_mm", json!(floor)),
    ] {
        job.operations[0].overrides.insert(key.into(), value);
    }
    let doc = Document::new(Part::from_step(step).unwrap(), job);
    let engine = Engine::new(Default::default());
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    (engine, doc, plan)
}

/// The open slot is 12 mm across and the closed one is 6. With 0.65 mm
/// left per wall, the 4 mm cutter fits both. Its centre can move only
/// 0.35 mm either side of the closed slot's axis, too little for a ramp
/// with the required clearance. At zero allowance the same tool enters.
#[test]
fn a_closed_channel_needs_an_entry_even_if_the_tool_fits() {
    let slots = include_bytes!("../../../cam/fixtures/coupons/slots.step");
    for allowance in [0.65, 0.0] {
        let (engine, doc, plan) = channel_job(slots, "em4", allowance, 14.);
        let outcome = &plan.planned().operation_outcomes[0];
        assert_eq!(outcome["status"], "planned", "{outcome:?}");
        let verified = engine.verify(&doc, &plan, &Default::default()).unwrap();
        let s = &verified.setups()[0];
        assert!(s.posted() && s.stock_chain_complete());
        assert_eq!(s.stock().summary.gouge_max_mm, 0.);
        assert_eq!(s.stock().summary.collisions, 0);
        for x in [-8., 0., 4.] {
            assert!(!s.stock().contains([x, -8., 14.25], f64::INFINITY));
            assert_eq!(
                s.stock().contains([x, 10., 14.25], f64::INFINITY),
                allowance > 0.
            );
        }
        assert_eq!(
            s.motion()
                .moves
                .iter()
                .any(|m| !m.is_non_cutting() && m.to[1] > 7. && m.to[2] < 14.25),
            allowance == 0.
        );
        if allowance > 0. {
            assert!(outcome.adaptive_gaps().iter().any(|gap| gap.reason
                == chipwise_cam::engine::AdaptiveGapReason::NoCuttingFront
                && gap.area_mm2 > 50.));
            assert!(
                outcome["stockLeft"]["text"]
                    .as_str()
                    .unwrap()
                    .contains("entry"),
                "{}",
                outcome["stockLeft"]
            );
        }
    }
}

#[test]
fn no_fit_is_distinct_from_empty_stock() {
    // A 10 mm pocket in a matching blank. The larger tool plus its
    // allowance cannot fit. The smaller tool fits but cannot start.
    let pocket = include_bytes!("../../../cam/fixtures/coupons/small-pocket.step").as_slice();
    for (step, tool, allowance, expected) in [
        (pocket, "em10", 0.2, "outside tool reach"),
        (pocket, "em8", 0.55, "no entry"),
        (
            include_bytes!("../../../cam/fixtures/step-units/cube-mm.step").as_slice(),
            "em10",
            0.2,
            "No material remaining.",
        ),
    ] {
        let (_, _, plan) = channel_job(step, tool, allowance, 4.);
        let outcome = &plan.planned().operation_outcomes[0];
        assert_eq!(outcome["status"], "skipped", "{outcome:?}");
        assert!(
            outcome["reason"].as_str().unwrap().contains(expected),
            "{}",
            outcome["reason"]
        );
    }
}
