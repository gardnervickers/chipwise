//! Adaptive Roughing clears every recognized hole its tool reaches unless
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
/// down to 5. After the deck, neither base level lands on a hole floor, so the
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
    rough_part(engine, BORES, job, points)
}

fn rough_part(engine: &Engine, step: &[u8], job: Job, points: &[[f64; 3]]) -> (bool, Vec<bool>) {
    let document = Document::new(Part::from_step(step).unwrap(), job);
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

/// Only the 6 mm pilot under the counterbore constrains the entry.
/// The 4 mm cutter fits with 0.5 mm on the walls, but a ramp needs
/// more than the remaining 0.5 mm for the centre. With 0.1 it enters.
#[test]
fn ramp_room_is_local_to_the_bore_section_and_changes_with_wall_leave() {
    let engine = Engine::new(EngineOptions::default());
    for leave in [0.5, 0.1] {
        let job = job(&[
            ("tool", json!("em4")),
            ("stepover_mm", json!(0.8)),
            ("radial_allowance_mm", json!(leave)),
        ]);
        let doc = Document::new(Part::from_step(BORES).unwrap(), job);
        let plan = engine.plan(&doc, &PlanControl::default()).unwrap();
        let outcome = &plan.planned().operation_outcomes[0];
        assert_eq!(outcome["status"], "planned");
        let warning = &outcome["stockLeft"];
        if leave > 0.1 {
            assert_eq!(warning["reason"], "no_ramp_room", "{warning}");
            let regions = warning["regions"].as_array().unwrap();
            assert!(!regions.is_empty());
            for patch in regions {
                assert_eq!(patch["bore"]["center"], json!([11., 0.]));
                assert_eq!(patch["bore"]["diameterMm"], 6.);
                assert!(patch["levelZMm"].as_f64().unwrap() < 8.);
            }
        } else {
            assert!(warning.is_null(), "{warning}");
        }
        let verification = engine.verify(&doc, &plan, &SimControl::default()).unwrap();
        let replay = &verification.setups()[0];
        assert!(replay.posted() && replay.stock_chain_complete());
        let stock = replay.stock();
        assert_eq!(stock.summary.gouge_max_mm, 0.);
        assert_eq!(stock.summary.collisions, 0);
        assert!(!stock.contains([11., 0., 9.], f64::INFINITY));
        assert_eq!(stock.contains([11., 0., 7.], f64::INFINITY), leave > 0.1);
    }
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

/// With the bore restored, a circular boss of radius 8 at X−7 ends at X1.
/// The two rim intersections alone would put its edge at X−0.375.
/// At Z11 the rougher must leave the centre for spotting, and clear the
/// shelf beyond the boss. At Z5 the full disc belongs to the drill.
#[test]
fn reserve_stock_under_a_curved_shoulder_until_the_hole_operations() {
    let part = Part::from_step(include_bytes!(
        "../../../cam/fixtures/coupons/round-step-hole.step"
    ))
    .unwrap();
    let bore = part.inner().analysis["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["family"] == "holes")
        .unwrap();
    let mut job = job(&[
        ("stepdown_mm", json!(6.0)),
        ("fine_stepdown_mm", json!(6.0)),
        ("floor_z_mm", json!(4.0)),
        ("reserve_holes", json!(true)),
    ]);
    // Leave room in sacrificial backing for the point to break through.
    job.stock = Stock::grown([2., 2., 6.], [2., 2., 1.]);
    let setup = job.setups[0].id.clone();
    for (kind, tool) in [("spot", "spot-long"), ("drilling", "drill9")] {
        job.add_operation(
            kind,
            &setup,
            serde_json::from_value(json!({"faces":bore["faces"]})).unwrap(),
            None,
            [("tool".into(), json!(tool))].into_iter().collect(),
        )
        .unwrap();
    }
    let engine = Engine::new(EngineOptions::default());
    let doc = Document::new(part, job);
    let plan = engine.plan(&doc, &PlanControl::default()).unwrap();
    for op in &plan.planned().operation_outcomes {
        assert_eq!(op["status"], "planned", "{op:?}");
    }
    let verification = engine.verify(&doc, &plan, &SimControl::default()).unwrap();
    let replay = &verification.setups()[0];
    assert!(replay.posted() && replay.stock_chain_complete());
    let stock = replay.stock();
    assert_eq!(stock.summary.collisions, 0);
    assert_eq!(stock.summary.gouge_max_mm, 0.);
    let times = [0, 1, 2].map(|index| {
        replay
            .motion()
            .moves
            .iter()
            .rev()
            .find(|m| m.op == Some(index))
            .unwrap()
            .t1
    });
    assert!(times[0] < times[1] && times[1] < times[2]);
    let retained = |point| {
        assert!(stock.contains(point, -1.));
        times.map(|t| stock.contains(point, t))
    };
    // The high side follows the same stock as the neighbouring land.
    // Roughing clears the cap above the boss. Only spotting opens its rim.
    assert_eq!(retained([0., 0., 16.5]), [false, false, false]);
    assert_eq!(retained([0., 0., 16.1]), [true, false, false]);
    assert_eq!(retained([0., 0., 16.]), [true, false, false]);
    assert_eq!(retained([0., 0., 15.]), [true, false, false]);
    assert_eq!(retained([0.5, 0., 10.]), [true, true, false]);
    assert_eq!(retained([3., 0., 5.]), [true, true, false]);
    assert_eq!(retained([3., 0., 8.]), [false, false, false]);
}

/// A 20° plane falls through Z12 at X0. Two equal steps from Z19.8
/// down to Z4.2 put the first tip at Z12, crossing the opening.
/// Stock remains below that pass at X3 until a finer pass or drilling.
#[test]
fn a_sloping_entry_protects_the_uphill_half_of_the_drill() {
    let part = include_bytes!("../../../cam/fixtures/coupons/ramp-hole.step");
    let engine = Engine::new(EngineOptions::default());
    let points = [[3., 0., 13.], [-3., 0., 12.5], [3., 0., 11.5], [0., 0., 7.]];
    for reserve in [true, false] {
        let mut job = job(&[
            ("stepdown_mm", json!(8.)),
            ("fine_stepdown_mm", json!(8.)),
            ("floor_z_mm", json!(4.)),
            ("reserve_holes", json!(reserve)),
        ]);
        job.stock = Stock::Bounds {
            min: [-17., -17., 0.],
            max: [17., 17., 19.8],
        };
        let (_, cut) = rough_part(&engine, part, job, &points);
        assert_eq!(cut, [true, !reserve, !reserve, !reserve]);
    }
}

/// A Ø14 countersink starts at Z12, above the Ø9 pilot at Z9.5.
/// Both the centre and seat belong to spotting when reserved. The stock
/// above the rim belongs to the same roughing pass as the deck either way.
#[test]
fn reserve_the_countersink_above_its_pilot() {
    let part = include_bytes!("../../../cam/fixtures/coupons/countersink-hole.step");
    let engine = Engine::new(EngineOptions::default());
    let points = [
        [0., 0., 11.5],
        [4.75, 0., 11.5],
        [0., 0., 7.],
        [10., 0., 13.],
        [0., 0., 13.],
        [10., 0., 12.1],
    ];
    for (reserve, fine) in [(true, 7.), (false, 7.), (false, 2.01), (false, 1.99)] {
        let mut job = job(&[
            ("stepdown_mm", json!(7.)),
            ("fine_stepdown_mm", json!(fine)),
            ("floor_z_mm", json!(4.)),
            ("reserve_holes", json!(reserve)),
        ]);
        job.stock = Stock::grown([2., 2., 6.], [2., 2., 5.4]);
        let (_, cut) = rough_part(&engine, part, job, &points);
        assert_eq!(cut, [!reserve, !reserve, !reserve, true, true, false]);
    }
}

/// A side breakout has air beyond the lip, while a curved entry can
/// have lower retained material there. Only the second needs a step-up.
#[test]
fn only_a_plug_standing_above_a_lower_lip_needs_an_extra_pass() {
    let engine = Engine::new(EngineOptions::default());
    let mut rough = job(&[
        ("stepdown_mm", json!(8.)),
        ("fine_stepdown_mm", json!(8.)),
        ("floor_z_mm", json!(4.)),
        ("reserve_holes", json!(true)),
    ]);
    rough.stock = Stock::grown([2., 2., 6.], [2., 2., 1.]);
    let edge = include_bytes!("../../../cam/fixtures/coupons/edge-hole.step");
    // The Z12 deck ends at X2. Clear the cap down to the same allowance
    // over both the deck and the Ø9 plug, keeping the strip outside the edge.
    let (_, cut) = rough_part(
        &engine,
        edge,
        rough.clone(),
        &[
            [0., 0., 12.5],
            [0., 7., 12.5],
            [0., 0., 12.1],
            [0., 7., 12.1],
            [3., 0., 10.],
            [3., 7., 10.],
        ],
    );
    assert_eq!(cut, [true, true, false, false, false, true]);

    rough.stock = Stock::grown([2., 2., 6.], [2., 2., 6.]);
    let roof = include_bytes!("../../../cam/fixtures/coupons/roof-hole.step");
    // The Z11.56 base pass cuts beside the low rim. A pass above the
    // measured Z12.913 lip can clear the resulting island to Z13.11,
    // without interpolating an unknown surface inside the drilled area.
    let (_, cut) = rough_part(
        &engine,
        roof,
        rough,
        &[[3.5, 0., 13.5], [3.5, 0., 13.], [3.5, 7., 12.]],
    );
    assert_eq!(cut, [true, false, true]);
}
