//! The gate for evidence a registered provider declares. Each declared
//! provider of the production defaults is planned in the public [Engine]
//! on every Plane and Tilted Fixed cell of the xyz, xyza-table and
//! xyzac-table-table machines, on a cube tilted one way and a plate tipped
//! 28° the other. A pass is read from the lowered program: every fed move
//! holds the requested tool axis, sign included, at both ends under the
//! forward kinematics of the machine and the setup seated on it.
//! The observations are made without reading the claims, then compared.

use std::{collections::BTreeMap, sync::Arc};

use chipwise::{
    Document, Engine, EngineOptions, Job, Part, Plan, PlanControl,
    job::{Origin, OriginZ, Setup, Stock, Workholding},
    program::LoweredSetup,
    strategy::{
        self, AxisMode, Cell, ChartKind, Expect, Machine, OpKind, PlanChain, PlannedOperation,
        ProviderEvidence, Registry, Strategy, StrategyError, StrategyInput,
    },
};
use chipwise_cam::Orientation;
use chipwise_toolpath::MoveKind;
use rayon::prelude::*;
use serde_json::{Map, json};

const MACHINES: [Machine; 3] = [Machine::Xyz, Machine::XyzaTable, Machine::XyzacTableTable];
const CHARTS: [ChartKind; 2] = [ChartKind::Plane, ChartKind::Tilted];

/// One small part, its blank and the tilted tool axis its Tilted cell uses.
struct Coupon {
    name: &'static str,
    step: &'static [u8],
    /// Stock beside and above the part.
    side_stock: f64,
    top_stock: f64,
    /// Degrees about X from setup Z towards -Y.
    tilt_deg: f64,
    tool: &'static str,
    /// Settings that keep the plans to one or two levels.
    overrides: &'static [(&'static str, f64)],
}

impl Coupon {
    fn tilted_axis(&self) -> [f64; 3] {
        let (s, c) = self.tilt_deg.to_radians().sin_cos();
        [0., -s, c]
    }
}

const COUPONS: [Coupon; 2] = [
    // A 25.4 mm cube in a blank 4 mm wider each side, tilted the other way from the
    // plate. Stock only on top is a facing job; roughing has none to clear.
    Coupon {
        name: "cube",
        step: include_bytes!("../../../cam/fixtures/step-units/cube-mm.step"),
        side_stock: 4.0,
        top_stock: 1.0,
        tilt_deg: -20.0,
        tool: "em8",
        // The top 4 mm of the cube's side stock, along either axis.
        overrides: &[
            ("stepdown_mm", 10.0),
            ("fine_stepdown_mm", 10.0),
            ("floor_z_mm", 22.0),
            ("stepover_mm", 4.0),
            ("max_engagement_pct", 50.0),
        ],
    },
    // A flat and a pocket tipped 28° about X: the tilt that faces them.
    Coupon {
        name: "tilted pocket",
        step: include_bytes!("../../../cam/fixtures/coupons/tilted-pocket.step"),
        side_stock: 0.,
        top_stock: 0.5,
        tilt_deg: 28.0,
        tool: "em8",
        // Above the pocket: the stock over the flat and its wedges.
        overrides: &[
            ("stepdown_mm", 8.0),
            ("fine_stepdown_mm", 8.0),
            ("floor_z_mm", 5.0),
            ("stepover_mm", 4.0),
            ("max_engagement_pct", 50.0),
        ],
    },
];

/// What one plan did, read only from the plan.
#[derive(Clone, Debug, PartialEq)]
enum Observed {
    /// Lowered cutting motion that holds the requested axis.
    Pass,
    /// The exact typed finding code of the refusal.
    Refused(String),
    /// A planned path that is not a pass: it does not lower, lowers with no
    /// cut, or a fed move leaves the requested axis. No claim matches it.
    Gap(String),
}

/// How far a lowered fed move may turn from the requested axis.
const AXIS_TOLERANCE_DEG: f64 = 1e-3;

impl Observed {
    fn of(expect: Expect) -> Self {
        match expect {
            Expect::Pass => Self::Pass,
            Expect::RefuseCode(code) => Self::Refused(code.into()),
            Expect::Modes(_) => panic!("the gate plans one mode per cell: {expect}"),
        }
    }
}

fn angle_deg(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dot: f64 = (0..3).map(|i| a[i] * b[i]).sum();
    let norm = |v: [f64; 3]| v.iter().map(|x| x * x).sum::<f64>().sqrt();
    (dot / (norm(a) * norm(b)))
        .clamp(-1., 1.)
        .acos()
        .to_degrees()
}

/// One operation planned on a coupon for one cell.
struct CellPlan {
    document: Document,
    plan: Plan,
    id: String,
    setup: String,
    /// The tool axis the cell asks for, in the part frame.
    requested: [f64; 3],
    place: String,
}

/// Plan one operation of `kind` on a coupon for one cell and observe it.
fn observe(engine: &Engine, kind: &str, coupon: &Coupon, cell: Cell) -> Observed {
    let planned = plan_cell(engine, kind, coupon, cell);
    observed(&planned, planned.requested)
}

fn plan_cell(
    engine: &Engine,
    kind: &str,
    coupon: &Coupon,
    (chart, axis, machine): Cell,
) -> CellPlan {
    assert_eq!(axis, AxisMode::Fixed, "the gate requests one fixed axis");
    let setup = Setup {
        suggest: false,
        origin: Origin {
            z: OriginZ::Custom,
            custom: Some([0.; 3]),
            ..Default::default()
        },
        ..Default::default()
    };
    let setup_id = setup.id.clone();
    let mut job = Job {
        machine: machine.profile().into(),
        setups: vec![setup],
        stock: Stock::grown(
            [coupon.side_stock, coupon.side_stock, 0.],
            [coupon.side_stock, coupon.side_stock, coupon.top_stock],
        ),
        workholding: Some(Workholding::None),
        ..Default::default()
    };
    let mut overrides = Map::new();
    overrides.insert("tool".into(), json!(coupon.tool));
    for &(key, value) in coupon.overrides {
        overrides.insert(key.into(), json!(value));
    }
    let id = job
        .add_operation(kind, &setup_id, Default::default(), None, overrides)
        .unwrap();
    let requested = match chart {
        ChartKind::Plane => [0., 0., 1.],
        ChartKind::Tilted => coupon.tilted_axis(),
        ChartKind::Cylinder => panic!("the gate has no cylinder coupon"),
    };
    if chart == ChartKind::Tilted {
        job.operations[0].orientation = Some(Orientation::ToolAxis {
            axis: requested,
            from: None,
        });
    }
    let document = Document::new(Part::from_step(coupon.step).unwrap(), job);
    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    CellPlan {
        document,
        plan,
        id,
        setup: setup_id,
        requested,
        place: format!("{kind} on {} {chart:?}/{}", coupon.name, machine.profile()),
    }
}

/// What a planned cell did, checked against the tool axis `requested`.
fn observed(planned: &CellPlan, requested: [f64; 3]) -> Observed {
    match fed_axes(planned) {
        Ok(fed) => on_axis(&fed, requested),
        Err(observed) => observed,
    }
}

/// A pass when the fed motion cuts and holds `requested` throughout.
fn on_axis(fed: &[(MoveKind, [f64; 3])], requested: [f64; 3]) -> Observed {
    if let Some((kind, axis)) = fed
        .iter()
        .find(|(_, axis)| !(0.0..=AXIS_TOLERANCE_DEG).contains(&angle_deg(*axis, requested)))
    {
        return Observed::Gap(format!("{kind:?} along {axis:?}, asked for {requested:?}"));
    }
    if !fed.iter().any(|(kind, _)| *kind == MoveKind::Cut) {
        return Observed::Gap("no lowered cut".into());
    }
    Observed::Pass
}

#[test]
fn provider_capabilities_reject_undefined_directions() {
    let z = [0., 0., 1.];
    for invalid in [[0.; 3], [f64::NAN, 0., 1.], [0., f64::INFINITY, 0.]] {
        assert!(matches!(
            on_axis(&[(MoveKind::Cut, z), (MoveKind::Cut, invalid)], z),
            Observed::Gap(_)
        ));
        assert!(matches!(
            on_axis(&[(MoveKind::Cut, z)], invalid),
            Observed::Gap(_)
        ));
    }
}

/// The part-frame tool axis at both ends of every fed move of the cell's
/// operation, by forward kinematics of the lowered joints on the machine
/// and the setup seated on it. A refusal or a failed lowering otherwise.
fn fed_axes(planned: &CellPlan) -> Result<Vec<(MoveKind, [f64; 3])>, Observed> {
    let CellPlan {
        document,
        plan,
        id,
        setup,
        place,
        ..
    } = planned;
    let (id, setup) = (id.as_str(), setup.as_str());
    let outcome = plan
        .planned()
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == id)
        .unwrap();
    let paths: Vec<_> = plan
        .toolpaths(setup)
        .iter()
        .filter(|path| path.op.0 == id)
        .collect();
    match (paths.as_slice(), &outcome.planning_finding) {
        ([], Some(finding)) => return Err(Observed::Refused(finding.code.as_str().to_owned())),
        ([_], None) => {}
        _ => panic!("{place}: neither one path nor a refusal: {outcome:?}"),
    }
    assert_eq!(outcome["status"], "planned", "{place}");
    let program = plan
        .planned()
        .programs
        .iter()
        .find(|program| program.setup == setup)
        .unwrap();
    let lowered = LoweredSetup::build(document.part().inner(), plan.planned(), program, None)
        .map_err(|error| Observed::Gap(format!("not lowered: {error:?}")))?;
    // The mounting the motion was lowered for, seated on the machine.
    let lowering = &lowered.lowering;
    let kinematics = lowering.machine.kinematics(lowering.setup()).unwrap();
    let program = &lowering.lowered;
    let fed = [
        MoveKind::Lead,
        MoveKind::Plunge,
        MoveKind::Ramp,
        MoveKind::Cut,
    ];
    Ok(program
        .moves()
        .filter(|motion| program.ops[motion.op].0 == id && fed.contains(&motion.semantic))
        .flat_map(|motion| {
            [motion.from, motion.to]
                .map(|joints| (motion.semantic, kinematics.forward(joints).axis))
        })
        .collect())
}

/// Observe every cell of the gate's domain on every coupon, on the bounded
/// worker pool. A cell holds one outcome only when every coupon agrees.
fn gate(kind: &str) -> BTreeMap<String, Vec<(&'static str, Observed)>> {
    let runs: Vec<(Cell, &Coupon)> = CHARTS
        .iter()
        .flat_map(|&chart| MACHINES.map(|machine| (chart, AxisMode::Fixed, machine)))
        .flat_map(|cell| COUPONS.iter().map(move |coupon| (cell, coupon)))
        .collect();
    let observed: Vec<_> = runs
        .par_iter()
        .map(|&(cell, coupon)| {
            let engine = Engine::new(EngineOptions::default());
            (cell, coupon.name, observe(&engine, kind, coupon, cell))
        })
        .collect();
    let mut table: BTreeMap<String, Vec<_>> = BTreeMap::new();
    for (cell, coupon, observed) in observed {
        table
            .entry(format!("{cell:?}"))
            .or_default()
            .push((coupon, observed));
    }
    table
}

#[test]
fn provider_capabilities_declared_by_the_defaults_match_the_engine() {
    let engine = Engine::new(EngineOptions::default());
    let registry = engine.strategies();
    let declared: Vec<_> = registry
        .kinds()
        .filter_map(|kind| match registry.evidence(kind) {
            ProviderEvidence::Declared(claims) => Some((kind.to_owned(), claims)),
            _ => None,
        })
        .collect();
    assert!(
        declared
            .iter()
            .any(|(kind, _)| kind == OpKind::Roughing.as_str()),
        "the defaults declare Wavefront's evidence: {declared:?}"
    );
    for (kind, claims) in declared {
        let observed = gate(&kind);
        let mut expected = BTreeMap::new();
        for &(chart, axis, machine, expect) in claims.claims {
            let cell = format!("{:?}", (chart, axis, machine));
            assert!(
                observed.contains_key(&cell),
                "{kind}: {cell} is outside the gate"
            );
            assert!(
                expected.insert(cell, Observed::of(expect)).is_none(),
                "{kind}: repeated"
            );
        }
        let mut differs = Vec::new();
        for (cell, runs) in &observed {
            let claim = expected.get(cell);
            if runs.iter().any(|(_, outcome)| Some(outcome) != claim) {
                differs.push(format!("{cell}: claimed {claim:?}, observed {runs:?}"));
            }
        }
        assert!(
            differs.is_empty(),
            "{} for {kind}: {differs:#?}",
            claims.provider
        );
    }
}

/// The defaults' rows for built-in planners are their library strategies'
/// claims; the Wavefront provider has its own, never a library row.
#[test]
fn provider_capabilities_of_the_engine_keep_library_and_provider_rows_apart() {
    let engine = Engine::new(EngineOptions::default());
    let registry = engine.strategies();
    for spec in chipwise_cam::spec::specs() {
        let kind = spec.native_kind.as_str();
        let evidence = registry.evidence(kind);
        match (spec.capabilities.library, evidence) {
            (Some(name), ProviderEvidence::Library(library)) => {
                assert_eq!(library.name(), name, "{kind}");
                assert_eq!(evidence.claims(), library.claims(), "{kind}");
            }
            (None, ProviderEvidence::Declared(claims)) => {
                assert!(
                    !chipwise_cam::spec::Strategy::ALL
                        .iter()
                        .any(|library| library.name() == claims.provider)
                );
            }
            (None, ProviderEvidence::Unobserved) => {
                assert!(evidence.claims().is_empty());
            }
            (library, evidence) => panic!("{kind}: library {library:?}, evidence {evidence:?}"),
        }
    }
}

/// A pass is the requested axis itself. The same lowered motion is a gap
/// against its mirror, its reverse and the setup's Z, on a coupon tilted
/// each way, and a cell lowered at Z is a gap against a tilt.
#[test]
fn provider_capabilities_gate_reads_the_signed_axis_from_lowered_motion() {
    let engine = Engine::new(EngineOptions::default());
    let roughing = OpKind::Roughing.as_str();
    for coupon in &COUPONS {
        for chart in CHARTS {
            let cell = (chart, AxisMode::Fixed, Machine::XyzaTable);
            let planned = plan_cell(&engine, roughing, coupon, cell);
            let fed = fed_axes(&planned).unwrap_or_else(|o| panic!("{}: {o:?}", planned.place));
            let [x, y, z] = planned.requested;
            assert_eq!(
                on_axis(&fed, planned.requested),
                Observed::Pass,
                "{}",
                planned.place
            );
            let tilt = coupon.tilted_axis();
            let wrong = match chart {
                ChartKind::Tilted => vec![[x, -y, z], [-x, -y, -z], [0., 0., 1.]],
                _ => vec![[-x, -y, -z], tilt, [tilt[0], -tilt[1], tilt[2]]],
            };
            for axis in wrong {
                assert!(
                    matches!(on_axis(&fed, axis), Observed::Gap(_)),
                    "{}: passed against {axis:?}",
                    planned.place
                );
            }
        }
    }
}

/// The cube is invariant under cycling X to Y to Z about its zero corner.
/// The blank has unequal side and top stock and none under the cube.
/// Turn the stock and requested direction with the model. Describing the
/// mounting axes in that new frame undoes the turn at the machine.
fn rotated_cube(base: &CellPlan) -> CellPlan {
    let turn = |[x, y, z]: [f64; 3]| [z, x, y];
    let mut document = base.document.clone();
    let requested = turn(base.requested);
    let stock = document
        .job()
        .stock
        .bounds(document.part().bounds())
        .unwrap();
    document.edit(|job| {
        let setup = &mut job.setups[0];
        setup.axes.x.direction = turn(setup.axes.x.direction);
        setup.axes.z.direction = turn(setup.axes.z.direction);
        job.stock = Stock::Bounds {
            min: turn(stock.min),
            max: turn(stock.max),
        };
        if let Some(Orientation::ToolAxis { axis, .. }) = &mut job.operations[0].orientation {
            *axis = turn(*axis);
        }
    });
    let plan = Engine::new(EngineOptions::default())
        .plan(&document, &PlanControl::default())
        .unwrap();
    CellPlan {
        document,
        plan,
        requested,
        id: base.id.clone(),
        setup: base.setup.clone(),
        place: format!("rotated {}", base.place),
    }
}

fn instructions(cell: &CellPlan) -> String {
    let planned = cell.plan.planned();
    let [program] = planned.programs.as_slice() else {
        panic!("expected one program on {}", cell.place)
    };
    let (posted, _) = chipwise::post::post_setup_for_replay(
        cell.document.part().inner(),
        planned,
        program,
        &BTreeMap::new(),
        &Default::default(),
        None,
    )
    .unwrap_or_else(|e| panic!("{}: {e:?}", cell.place));
    chipwise::post::program_identity(&posted.text)
}

#[test]
fn rotated_wavefront_cube_preserves_instructions_and_refusals() {
    let cube = &COUPONS[0];
    for &(chart, mode, machine, expect) in strategy::evidence::POLYGON_FLOW.claims {
        let base = plan_cell(
            &Engine::new(EngineOptions::default()),
            OpKind::Roughing.as_str(),
            cube,
            (chart, mode, machine),
        );
        let twin = rotated_cube(&base);
        for cell in [&base, &twin] {
            assert_eq!(
                observed(cell, cell.requested),
                Observed::of(expect),
                "{}",
                cell.place
            );
        }
        if matches!(expect, Expect::Pass) {
            assert_eq!(instructions(&base), instructions(&twin), "{}", base.place);
        }
    }
}

/// A replacement that plans exactly as Wavefront does.
struct Delegates;

impl Strategy for Delegates {
    fn plan(
        &self,
        input: StrategyInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, StrategyError> {
        strategy::builtin(OpKind::Roughing).plan(input, chain)
    }
}

/// Missing, placeholder and replacement planners carry no evidence, and
/// none of them takes Wavefront's, whatever it does when planned.
#[test]
fn provider_capabilities_are_not_inherited_by_missing_placeholder_or_replacement() {
    let roughing = OpKind::Roughing.as_str();
    let plane = (ChartKind::Plane, AxisMode::Fixed, Machine::Xyz);
    let cube = &COUPONS[0];
    let engine = |registry: Registry| {
        let mut options = EngineOptions::default();
        options.strategies = Some(Arc::new(registry));
        Engine::new(options)
    };
    let mut replaced = strategy::defaults();
    replaced.register_recorded_strategy(
        OpKind::Roughing,
        Delegates,
        strategy::evidence::POLYGON_FLOW.provider,
    );
    let cases = [
        (
            Registry::default(),
            ProviderEvidence::Missing,
            Observed::Refused("plan.no_strategy".into()),
        ),
        (
            Registry::with_builtin_strategies(),
            ProviderEvidence::Placeholder,
            Observed::Refused("plan.invalid_input".into()),
        ),
        // It cuts, as Wavefront would, but no gate has observed it.
        (replaced, ProviderEvidence::Unobserved, Observed::Pass),
    ];
    for (registry, evidence, observed) in cases {
        let engine = engine(registry);
        assert_eq!(engine.strategies().evidence(roughing), evidence);
        assert_eq!(engine.strategies().evidence(roughing).lookup(plane), None);
        assert_eq!(
            engine.strategies().evidence(roughing).supported().count(),
            0
        );
        assert_eq!(
            observe(&engine, roughing, cube, plane),
            observed,
            "{evidence:?}"
        );
    }
    // The production engine's Wavefront has its declared claims.
    let production = Engine::new(EngineOptions::default());
    assert_eq!(
        production.strategies().evidence(roughing),
        ProviderEvidence::Declared(strategy::evidence::POLYGON_FLOW)
    );
}

/// The production registry itself is never changed by a host's copy.
#[test]
fn provider_capabilities_of_a_host_copy_are_its_own() {
    let mut copy = strategy::defaults();
    copy.declare_evidence(
        OpKind::Facing.as_str(),
        strategy::ProviderClaims {
            provider: "host",
            claims: &[(
                ChartKind::Plane,
                AxisMode::Fixed,
                Machine::Xyz,
                Expect::Pass,
            )],
        },
    )
    .unwrap();
    assert!(matches!(
        copy.evidence("facing"),
        ProviderEvidence::Declared(_)
    ));
    let production = Engine::new(EngineOptions::default());
    assert!(matches!(
        production.strategies().evidence("facing"),
        ProviderEvidence::Library(_)
    ));
}
