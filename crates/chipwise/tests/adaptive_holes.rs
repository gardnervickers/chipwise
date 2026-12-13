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
const STEP_EDGE_HOLE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/step-edge-hole.step");
const RAMP_HOLE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/ramp-hole.step");

/// A 6 mm flat roughs to 0.3 mm on the walls and 0.2 mm on the floors,
/// down to 5: levels at 9.1 and 5.2, neither on a hole floor, so only the
/// hole floors' own levels at 8.2 and 6.2 cut them to their allowance.
fn job(settings: &[(&str, Value)]) -> Job {
    job_over(1., settings)
}

/// [job] in a blank `over` mm over the part's top.
fn job_over(over: f64, settings: &[(&str, Value)]) -> Job {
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
        stock: Stock::grown([2., 2., 0.], [2., 2., over]),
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

/// [rough] on the part `step`.
fn rough_part(engine: &Engine, step: &[u8], job: Job, points: &[[f64; 3]]) -> (bool, Vec<bool>) {
    let document = Document::new(Part::from_step(step).unwrap(), job);
    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    let [outcome] = plan.planned().operation_outcomes.as_slice() else {
        panic!("one operation")
    };
    assert_eq!(outcome["status"], "planned", "{outcome:?}");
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
    let boundary = json!({
        "source": {"kind": "rectangle", "minX": -24., "maxX": 24., "minY": -17., "maxY": 17.},
        "mode": "center",
    });
    let engine = Engine::new(EngineOptions::default());
    let points: Vec<_> = CUT.into_iter().chain(KEPT).collect();
    let (_, cut) = rough(&engine, job(&[("boundary", boundary)]), &points);
    assert_eq!(cut, [[true; 5], [false; 5]].concat());
}

/// Roughing from 3 mm over the top down to 0.5 in 3 mm steps, with holes
/// reserved or not.
fn deep(reserve: bool) -> Job {
    job_over(
        3.,
        &[
            ("stepdown_mm", json!(3.0)),
            ("fine_stepdown_mm", json!(3.0)),
            ("floor_z_mm", json!(0.5)),
            ("reserve_holes", json!(reserve)),
        ],
    )
}

/// Whether each point was cut by roughing `step` with holes reserved, and
/// with them not reserved.
fn reserved_and_not(step: &[u8], points: &[[f64; 3]]) -> [Vec<bool>; 2] {
    let engine = Engine::new(EngineOptions::default());
    [true, false].map(|reserve| rough_part(&engine, step, deep(reserve), points).1)
}

/// A reserved hole keeps only what its wall encloses. The
/// 10 mm hole of `step-edge-hole.step` is entered at Z16 on the block and,
/// where its rim breaks out 3 mm past the step's wall at X0, at Z6 on the
/// step: over that side its disc is open air from Z6 up. Reserved, the
/// stock standing there over the step's mouth is cleared with the stock
/// beside it, up to the chord across the rim's break, while the hole inside
/// the block's wall and under the step keeps its material. Not reserved,
/// the tool clears the hole too.
#[test]
fn a_reserved_hole_leaves_no_pillar_over_a_mouth_its_rim_breaks_out_to() {
    // Over the step's mouth, low to high, a millimetre past the chord, and
    // beside the hole.
    let cleared = [
        [1.5, 0., 7.],
        [1.5, 0., 11.],
        [1.5, 0., 15.5],
        [1., 0., 10.],
        [5., 0., 10.],
    ];
    // Within the block's wall, just inside the chord, under the block's
    // mouth, and under the step's mouth.
    let bore = [
        [-4., 0., 10.],
        [-0.2, 0., 10.],
        [-1., 0., 15.5],
        [-4., 0., 3.],
        [1.5, 0., 3.],
    ];
    let points: Vec<_> = cleared.into_iter().chain(bore).collect();
    let [reserved, open] = reserved_and_not(STEP_EDGE_HOLE, &points);
    assert_eq!(reserved, [[true; 5], [false; 5]].concat());
    assert_eq!(open, [true; 10]);
}

/// The same on a sloped entry, at other heights: the 8 mm hole of
/// `ramp-hole.step` opens from Z10.5 downhill to Z13.5 uphill. Reserved,
/// the stock over the downhill side and over the highest point of the rim
/// is cleared, and the hole below the slope keeps its material, as it does
/// not when the hole is not reserved.
#[test]
fn a_reserved_hole_leaves_no_pillar_over_a_sloped_mouth() {
    // Over the downhill side, over the rim's top, across the slope's fall
    // from the middle, and beside.
    let cleared = [
        [3., 0., 12.5],
        [3., 0., 13.5],
        [0., 0., 14.5],
        [2., 2., 13.],
        [6., 0., 13.],
    ];
    // Uphill under the slope, 0.6 below its surface.
    let bore = [-3., 0., 12.5];
    let points: Vec<_> = cleared.into_iter().chain([bore]).collect();
    let [reserved, open] = reserved_and_not(RAMP_HOLE, &points);
    assert_eq!(reserved, [true, true, true, true, true, false]);
    assert_eq!(open, [true; 6]);
}
