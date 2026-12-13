//! Stock standing thin beside an open wall is roughed at its last level
//! (#569), read from the posted replay's stock.

use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl, SimControl,
    job::{Origin, OriginZ, Setup, Stock, Workholding},
};
use chipwise_cam::Orientation;
use serde_json::json;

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
    let setup = Setup {
        suggest: false,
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
