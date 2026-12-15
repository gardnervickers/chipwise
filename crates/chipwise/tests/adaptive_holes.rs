//! Adaptive Wavefront clears every recognized hole its tool reaches unless
//! the toolpath reserves holes (#593), read from the posted replay's stock
//! of `bores.step`: a 44 x 30 x 12 plate with a 16 x 6 flat-bottomed bore at
//! X-11 and a 14 x 4 counterbore over a 6 mm through hole at X11, whose
//! annular floor is a face apart from both walls, in a blank 2 mm over at
//! the sides and 1 mm over the top.

use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl, SimControl,
    job::{Origin, OriginZ, Setup, Stock, Workholding},
};
use chipwise_cam::OperationPlanningSource;
use serde_json::{Value, json};

const BORES: &[u8] = include_bytes!("../../../cam/fixtures/coupons/bores.step");

/// A 6 mm flat roughs to 0.3 mm on the walls and 0.2 mm on the floors,
/// down to 5: levels at 9.1 and 5.2, neither on a hole floor, so only the
/// hole floors' own levels at 8.2 and 6.2 cut them to their allowance.
fn job(settings: &[(&str, Value)]) -> Job {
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
        stock: Stock::grown([2., 2., 0.], [2., 2., 1.]),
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
    let defaults = [
        ("tool", json!("em6")),
        ("stepdown_mm", json!(4.0)),
        ("fine_stepdown_mm", json!(4.0)),
        ("stepover_mm", json!(1.5)),
        ("max_engagement_pct", json!(35.0)),
        ("radial_allowance_mm", json!(0.3)),
        ("bottom_allowance_mm", json!(0.2)),
        ("floor_z_mm", json!(5.0)),
    ];
    let op = &mut job.operations[0];
    for (key, value) in defaults.into_iter().chain(settings.iter().cloned()) {
        op.overrides.insert(key.into(), value);
    }
    job
}

/// Plans `job` on `engine` and replays its posted program: whether the
/// roughing was planned afresh rather than reused, and whether each point
/// was cut.
fn rough(engine: &Engine, job: Job, points: &[[f64; 3]]) -> (bool, Vec<bool>) {
    let document = Document::new(Part::from_step(BORES).unwrap(), job);
    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    let [outcome] = plan.planned().operation_outcomes.as_slice() else {
        panic!("one operation")
    };
    assert_eq!(outcome["status"], "planned", "{outcome:?}");
    let setup = &plan.planned().plan["setups"][0];
    // Replay points and machining boundaries use the same coordinates here.
    let origin: [f64; 3] = serde_json::from_value(setup["origin_model"].clone()).unwrap();
    let rotation: [[f64; 3]; 3] = serde_json::from_value(setup["rotation"].clone()).unwrap();
    assert_eq!(origin, [0.; 3]);
    assert_eq!(rotation, [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]);
    let fresh = outcome
        .planning
        .is_some_and(|planning| planning.source == OperationPlanningSource::Planned);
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
    let cut = points
        .iter()
        .map(|&point| {
            assert!(stock.contains(point, -1.), "no blank at {point:?}");
            !stock.contains(point, f64::INFINITY)
        })
        .collect();
    (fresh, cut)
}

/// Inside the bore and above its floor allowance, inside the counterbore
/// above its own, then beside the plate outside its wall allowance.
const CUT: [[f64; 3]; 5] = [
    [-11., 0., 9.],
    [-11., 4., 6.5],
    [11., 0., 10.],
    [11., 5., 8.5],
    [23., 0., 9.],
];
/// The bore's floor and wall allowances, the counterbore's floor
/// allowance, and the through hole under it, too narrow for the tool and
/// its allowance.
const KEPT: [[f64; 3]; 5] = [
    [-11., 4., 6.1],
    [-3.15, 0., 9.],
    [11., 5., 8.1],
    [11., 0., 7.],
    [11., 0., 4.],
];

/// By default both holes are cleared to their allowances and the through
/// hole keeps its stock without a refusal. Reserving holes, an edit the
/// plan reads, leaves both holes whole and still clears beside the plate.
#[test]
fn reachable_holes_are_cleared_unless_reserved() {
    let engine = Engine::new(EngineOptions::default());
    let points: Vec<_> = CUT.into_iter().chain(KEPT).collect();
    let (fresh, cut) = rough(&engine, job(&[]), &points);
    assert!(fresh);
    assert_eq!(cut, [[true; 5], [false; 5]].concat());

    let reserved = job(&[("reserve_holes", json!(true))]);
    let (fresh, cut) = rough(&engine, reserved, &CUT);
    assert!(fresh, "reserving holes reused the plan");
    assert_eq!(cut, [false, false, false, false, true]);
}

/// A machining boundary limits the toolpath only across: the hole floors
/// still give it their levels, and the holes inside it are cleared to
/// their allowances.
#[test]
fn holes_within_a_boundary_reach_their_floors() {
    let boundary = |x: f64| {
        json!({
            "source": {"kind": "rectangle", "minX": -x, "maxX": x, "minY": -17., "maxY": 17.},
            "mode": "center",
        })
    };
    let engine = Engine::new(EngineOptions::default());
    let points: Vec<_> = CUT.into_iter().chain(KEPT).collect();
    // The 22 mm half-width, 0.3 mm wall leave and 3 mm cutter radius
    // require the centre to reach X25.3 or farther beside the plate.
    let (_, cut) = rough(&engine, job(&[("boundary", boundary(29.))]), &points);
    assert_eq!(cut, [[true; 5], [false; 5]].concat());

    // Tightening only the X limit still reaches both hole floors.
    // It keeps the cutter from clearing beside the outer wall at X23.
    let (_, cut) = rough(&engine, job(&[("boundary", boundary(24.))]), &points);
    assert_eq!(
        cut,
        [
            true, true, true, true, false, false, false, false, false, false
        ]
    );
}
