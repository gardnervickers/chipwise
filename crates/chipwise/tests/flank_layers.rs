//! A host roughs an extruded preform taller than the flute in two
//! consecutive top-first operations with the opt-in layered flank kernel.
//!
//! The protected 25.4 mm cube keeps an open preform on -X, 6 mm high with a
//! constant 0.2 inward draft. Its top stays 0.1 mm outside the cube. The
//! cutter is a short-flute copy of the em6 catalog end mill, so no single
//! layer can cut the wall. The chart is the part frame turned a quarter turn
//! about Z: chart X runs along part +Y, chart Y outward along part -X.

use std::sync::Arc;

use chipwise::{
    Document, Engine, EngineOptions, Job, Part, Plan,
    strategy::{
        self, OpKind, PlanChain, PlannedOperation, Strategy, StrategyError, StrategyInput,
        axis::SolverAxes,
        chart::PlaneChart,
        flank::{Division, FloorTurns, Limits, LowerLayers, Mode, Section, ThroughWall},
        geom::{Point3, Rigid, Unit3},
    },
};
use serde_json::{Value, json};

const CUBE: f64 = 25.4;
const HEIGHT: f64 = 6.;
const FLOOR: f64 = CUBE - HEIGHT;
const DRAFT: f64 = 0.2;
const FOOT: f64 = CUBE + DRAFT * HEIGHT + 0.1;
const OUTER: f64 = FOOT + 1.4;
const STEPDOWN: f64 = 3.;
const SPLIT: f64 = FLOOR + STEPDOWN;
const LIMITS: Limits = Limits {
    leave_min: 0.225,
    leave_max: 0.31,
    width: 1.2,
};
const UPPER_LEAVE: f64 = 0.35;
const FLUTE: f64 = 4.5;
const PITCH: f64 = 0.1;
const TOOL: &str = "em6-short";
/// Fed floor turns stay this far beyond the blank's end.
const TURN_MARGIN: f64 = 1.;

/// Outward preform surface at part height z, in the unrotated layout.
fn preform(z: f64) -> f64 {
    FOOT - DRAFT * (z - FLOOR)
}

/// Unrotated layout (along, outward, z) to part coordinates.
fn side([x, y, z]: [f64; 3]) -> [f64; 3] {
    [CUBE - y, x, z]
}

struct Layered {
    chart: PlaneChart,
    profile: Vec<(f64, f64)>,
    operations: Vec<String>,
    /// Outward offset of the profile given to the top operation only.
    upper_shift: f64,
    division: Division,
    stepdown: f64,
}

impl Strategy for Layered {
    fn requires_simultaneous_axes(&self) -> bool {
        true
    }

    fn plan(
        &self,
        input: StrategyInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, StrategyError> {
        strategy::builtin(OpKind::Roughing).plan(input, &|op, links| {
            let framed = op.with_frame(&self.chart, &SolverAxes, None)?;
            let shift = if framed.op.0 == self.operations[0] {
                self.upper_shift
            } else {
                0.
            };
            let profile: Vec<_> = self.profile.iter().map(|&(z, y)| (z, y + shift)).collect();
            let wall = ThroughWall {
                floor_turns: FloorTurns::Edge {
                    margin: TURN_MARGIN,
                },
                section: Section::Layer {
                    profile: &profile,
                    top_mode: Mode::Supports,
                    division: self.division,
                    lower: LowerLayers::Above { margin: 0.10 },
                    shank_diameter: 6.,
                    upper_leave: UPPER_LEAVE,
                    interface_stock: 0.04,
                    operations: &self.operations,
                },
                limits: LIMITS,
                stepdown: self.stepdown,
                tilt_clearance: 0.01,
                feed: 600.,
                link_feed: 600.,
                extension: 1.,
            };
            chain(&framed.with_pattern(&wall).as_input(), links)
        })
    }
}

/// The em6 catalog row with a 4.5 mm flute on a full 6 mm shank.
fn short_em6() -> Value {
    let library = chipwise_cam::effective_tool_library(&Default::default()).unwrap();
    let tools = library["tools"].as_array().unwrap();
    let mut tool = tools.iter().find(|t| t["id"] == "em6").unwrap().clone();
    let number = tools
        .iter()
        .filter_map(|t| t["number"].as_u64())
        .max()
        .unwrap()
        + 1;
    let row = tool.as_object_mut().unwrap();
    row.remove("neck_length");
    row.remove("neck_diameter");
    row.insert("id".into(), json!(TOOL));
    row.insert("number".into(), json!(number));
    row.insert("flute_length".into(), json!(FLUTE));
    row.insert("shank_diameter".into(), json!(6.));
    assert_eq!(row["diameter"], json!(6.), "{row:?}");
    tool
}

/// Plan the two layers with `enabled` operations; post when both run.
/// Returns the plan, the operation IDs top first, and the engine pieces.
fn plan(enabled: [bool; 2]) -> (Engine, Document, Plan, [String; 2]) {
    divided_plan(enabled, 0., Division::Equal, STEPDOWN)
}

/// As `plan`, with the top operation's profile moved `upper_shift` outward.
fn divided_plan(
    enabled: [bool; 2],
    upper_shift: f64,
    division: Division,
    stepdown: f64,
) -> (Engine, Document, Plan, [String; 2]) {
    let part = Part::from_step(include_bytes!(
        "../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let mut job: Job = serde_json::from_value(json!({
        "schema_version":2, "machine":"xyzbc-head-table", "postprocessor":"iso-tcp",
        "material":"aluminum", "workholding":"none",
        // Setup X across the wall: a tilt across the wall is a B rotation.
        "setups":[{"id":"top","suggest":false,"work_offset":"G54",
          "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[-1.,0.,0.]}},
          "origin":{"custom":[0.,0.,0.]}}]
    }))
    .unwrap();
    job.stock = chipwise::job::Stock::Bounds {
        min: side([0., OUTER, 0.]),
        max: side([CUBE, 0., CUBE]),
    };
    job.post_options.path_mode = chipwise_post::PathMode::Exact;
    job.stock_accuracy = chipwise::job::StockAccuracy::Custom(PITCH);
    job.tool_library.tools.push(short_em6());
    let upper = job
        .add_operation(
            "roughing",
            "top",
            Default::default(),
            None,
            Default::default(),
        )
        .unwrap();
    let lower = job
        .add_operation(
            "roughing",
            "top",
            Default::default(),
            Some(&upper),
            Default::default(),
        )
        .unwrap();
    for (op, on) in job.operations.iter_mut().zip(enabled) {
        op.enabled = on;
        for (k, v) in [
            ("tool", json!(TOOL)),
            ("stepdown_mm", json!(stepdown)),
            ("fine_stepdown_mm", json!(stepdown)),
            ("radial_allowance_mm", json!(0.2)),
            ("bottom_allowance_mm", json!(0.)),
            ("floor_z_mm", json!(FLOOR)),
            ("stepover_mm", json!(LIMITS.width)),
            ("max_engagement_pct", json!(35.)),
            ("feed_mm_min", json!(600.)),
            ("spindle_rpm", json!(6000.)),
        ] {
            op.overrides.insert(k.into(), v);
        }
    }
    let doc = Document::new(part, job);
    assert!(preform(CUBE) > CUBE && FLUTE < HEIGHT);

    // Chart origin at the foot line's start; Z = (+Y) x (-X) = +Z.
    let frame = Rigid::from_axes(
        Point3::from_array(side([0., 0., 0.])),
        Unit3::Y,
        Unit3::NEG_X,
        0.,
    )
    .unwrap();
    let operations = [upper, lower];
    let mut registry = strategy::defaults();
    registry.register(
        OpKind::Roughing,
        Layered {
            chart: PlaneChart::new(frame),
            profile: vec![(FLOOR, FOOT), (CUBE, preform(CUBE))],
            operations: operations.to_vec(),
            upper_shift,
            division,
            stepdown,
        },
    );
    let mut options = EngineOptions::default();
    options.strategies = Some(Arc::new(registry));
    let engine = Engine::new(options);
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    (engine, doc, plan, operations)
}

fn outcome<'a>(plan: &'a Plan, op: &str) -> &'a Value {
    plan.planned()
        .operation_outcomes
        .iter()
        .find(|o| o["id"] == op)
        .unwrap()
}

fn paths(plan: &Plan, op: &str) -> usize {
    plan.toolpaths("top")
        .iter()
        .filter(|p| p.op.0 == op)
        .count()
}

/// Rough stock kept inside the minimum allowance, and blank cleared beyond
/// the maximum allowance, at each sampled height of one layer.
fn assert_layer(
    contains: &dyn Fn([f64; 3], f64) -> bool,
    heights: [f64; 2],
    cut: bool,
    label: &str,
) {
    for x in [1., CUBE / 2., CUBE - 1.] {
        for z in heights {
            let wall = preform(z);
            let kept = [x, wall + LIMITS.leave_min - 0.125, z];
            assert!(contains(kept, f64::INFINITY), "{label}: lost {kept:?}");
            let beyond = [x, wall + LIMITS.leave_max + 0.15, z];
            assert!(
                contains(beyond, f64::NEG_INFINITY),
                "{label}: blank {beyond:?}"
            );
            assert_eq!(
                contains(beyond, f64::INFINITY),
                !cut,
                "{label}: {} at {beyond:?}",
                if cut { "left" } else { "cut" }
            );
        }
    }
}

const UPPER: [f64; 2] = [SPLIT + 0.2, CUBE - 0.2];
const LOWER: [f64; 2] = [FLOOR + 0.2, SPLIT - 0.2];

#[test]
fn two_layer_operations_post_and_hold_the_preform_at_both_heights() {
    let (engine, doc, plan, [upper, lower]) = plan([true, true]);
    let outcomes = &plan.planned().operation_outcomes;
    for op in [&upper, &lower] {
        assert_eq!(outcome(&plan, op)["status"], "planned", "{outcomes:?}");
        assert_eq!(paths(&plan, op), 1, "{op}: {outcomes:?}");
    }
    let verification = engine.verify(&doc, &plan, &Default::default()).unwrap();
    let findings: Vec<_> = verification
        .findings()
        .map(|f| f.text().to_string())
        .collect();
    assert!(findings.is_empty(), "{findings:?}");
    let [sim] = verification.setups() else {
        panic!("expected one replayed setup");
    };
    assert!(sim.posted() && sim.stock_chain_complete());
    let posted = engine
        .post(&doc, &plan, &verification, &Default::default())
        .unwrap_or_else(|e| panic!("held: {e}"));
    let [file] = posted.files.as_slice() else {
        panic!("expected one released program");
    };
    assert!(file.text.split_whitespace().any(|w| w == "G61"));

    let stock = sim.stock();
    assert_eq!(stock.summary.gouge_max_mm, 0.);
    assert_eq!(stock.summary.collisions, 0);
    let frame = chipwise::frame::setup_frame(plan.planned(), Some(sim.setup())).unwrap();
    // The top layer spans two upright floor strokes. The transverse
    // cut at the far end must survive the chart change and posting.
    // A column u of the tool over the blank's end cuts step - 3 + sqrt(9-u²)
    // through the upper layer, where positive. Replay must match that
    // crescent, and the span of cutting columns must stay within the width.
    let removed_by_line = stock.removed_volume_by_line();
    let machine = &*sim.replay().machine;
    let turns: Vec<(f64, f64)> = sim
        .motion()
        .moves
        .iter()
        .filter_map(|m| {
            let a = frame.model(m.pose(machine, 0.).tip);
            let b = frame.model(m.pose(machine, 1.).tip);
            let removed = *removed_by_line.get(&m.line)?;
            let turn = !m.is_non_cutting()
                && removed > 0.
                && [a, b].iter().all(|p| {
                    (p[1] - (CUBE + TURN_MARGIN)).abs() < 0.001 && (p[2] - SPLIT).abs() < 0.001
                })
                && b[0] > a[0];
            turn.then_some((b[0] - a[0], removed))
        })
        .collect();
    assert!(
        !turns.is_empty(),
        "missing transverse cut on the upper floor"
    );
    for (step, removed) in turns {
        let du = 1e-4;
        let columns: Vec<f64> = (0..(3. / du) as usize)
            .map(|i| (i as f64 + 0.5) * du)
            .filter(|u| *u >= TURN_MARGIN)
            .map(|u| step - 3. + (9. - u * u).sqrt())
            .collect();
        let cutting = columns.iter().filter(|&&c| c > 0.).count() as f64 * du;
        let area: f64 = columns.iter().map(|c| c.max(0.) * du).sum();
        let expected = area * (CUBE - SPLIT);
        assert!(
            cutting > 0. && cutting <= LIMITS.width,
            "turn engages {cutting} mm"
        );
        assert!(
            (removed - expected).abs() <= PITCH * step * (CUBE - SPLIT),
            "turn removed {removed} mm3, expected {expected}"
        );
    }
    let contains = |p, t| stock.contains(frame.work(side(p)), t);
    assert_layer(&contains, UPPER, true, "upper layer");
    assert_layer(&contains, LOWER, true, "lower layer");
    for x in [1., CUBE - 1.] {
        let below = [x, OUTER - 0.5, FLOOR - 0.1];
        assert!(
            contains(below, f64::INFINITY),
            "cut below the floor at {below:?}"
        );
    }

    // Removed volume lies in the band over the full height.
    let removed: f64 = stock.removed_volume_by_line().values().sum();
    let band = |leave: f64| CUBE * HEIGHT * (OUTER - FOOT + DRAFT * HEIGHT / 2. - leave);
    let slack = PITCH / 2. * CUBE * HEIGHT;
    let range = band(LIMITS.leave_max) - slack..=band(LIMITS.leave_min) + slack;
    assert!(
        range.contains(&removed),
        "removed {removed} mm3, expected {range:?}"
    );

    // Any tilt while cutting stays within the wall's draft.
    let lines = stock.removed_volume_by_line();
    let steepest = DRAFT.atan().to_degrees();
    for m in &sim.motion().moves {
        if lines.get(&m.line).is_some_and(|&v| v > 0.) {
            let b = m.from[4].abs().max(m.to[4].abs());
            assert!(b <= steepest + 1e-6, "B {b} deg on line {}", m.line);
        }
    }
}

#[test]
fn the_top_layer_alone_clears_only_its_own_height() {
    for (division, stepdown, split) in [
        (Division::Equal, 3., SPLIT),
        (Division::DeepTop, 3.6, CUBE - 3.6),
        (Division::DeepBottom, 3.6, FLOOR + 3.6),
    ] {
        let (engine, doc, plan, [upper, lower]) =
            divided_plan([true, false], 0., division, stepdown);
        assert_eq!(outcome(&plan, &upper)["status"], "planned");
        assert_eq!(paths(&plan, &upper), 1);
        assert_eq!(paths(&plan, &lower), 0);
        let verification = engine.verify(&doc, &plan, &Default::default()).unwrap();
        let [sim] = verification.setups() else {
            panic!("expected one replayed setup");
        };
        let stock = sim.stock();
        assert_eq!(stock.summary.gouge_max_mm, 0.);
        assert_eq!(stock.summary.collisions, 0);
        let frame = chipwise::frame::setup_frame(plan.planned(), Some(sim.setup())).unwrap();
        let contains = |p, t| stock.contains(frame.work(side(p)), t);
        assert_layer(&contains, [split + 0.2, CUBE - 0.2], true, "upper layer");
        assert_layer(&contains, [FLOOR + 0.2, split - 0.2], false, "lower layer");
    }
}

#[test]
fn a_lower_layer_refuses_when_its_predecessor_is_skipped() {
    let (_, _, plan, [upper, lower]) = plan([false, true]);
    assert_eq!(paths(&plan, &upper), 0);
    let refused = outcome(&plan, &lower);
    assert_eq!(refused["status"], "refused", "{refused}");
    assert_eq!(paths(&plan, &lower), 0);
}

#[test]
fn a_lower_layer_refuses_a_ledge_left_by_its_predecessor() {
    // The top layer runs and commits, but to a profile 0.5 mm outward, so
    // it leaves at least 0.725 mm against the lower layer's 0.35 reserve.
    let (_, _, plan, [upper, lower]) = divided_plan([true, true], 0.5, Division::Equal, STEPDOWN);
    assert_eq!(outcome(&plan, &upper)["status"], "planned");
    assert_eq!(paths(&plan, &upper), 1);
    let refused = outcome(&plan, &lower);
    assert_eq!(refused["status"], "refused", "{refused}");
    assert!(
        refused
            .to_string()
            .contains("Remaining stock above the requested layer"),
        "{refused}"
    );
    assert_eq!(paths(&plan, &lower), 0);
}
