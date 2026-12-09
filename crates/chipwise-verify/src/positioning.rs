//! The rotary positioning turn a post writes after each tool change (#227),
//! checked by each of the replay's sweeps as the replay runs them.

use std::collections::BTreeMap;

use chipwise_contact::clearance::{BodyAssembly, ClearanceScene, ObstacleKind, SweepOptions};
use chipwise_cutter::{Assembly, Cutter, CutterShape};
use chipwise_dexel::{
    stock::{Settings, StockShape},
    tool::{HolderSegment, Tool, ToolKind},
};
use chipwise_finding::{Body, Class, Severity};
use chipwise_gcode::contract::{MachineConfig, RotaryAxis, Tool as DecoderTool};
use chipwise_geom::{FaceId, FaceInfo, MeshBuildOptions, Point3, SurfaceHint, TriMesh};
use chipwise_kinematics::{Kinematics, MachineBodyChecker, MachineModel, Setup, profiles};
use chipwise_sim::{
    motion::{MotionProgram, OperationLines, decode_with_tools},
    verdict::simulate,
};

use super::*;
use crate::clearance::{
    FIXTURE_CONTACT, MACHINE_COLLISION, chords, fixture_findings, machine_collision,
    machine_finding, sweep_scene,
};

/// The line of the positioning turn in [program].
const TURN: usize = 9;

/// The A axis of the trunnion stands this far above the work zero.
const AXIS_Z: f64 = 20.0;

/// The tool's gauge length.
const GAUGE: f64 = 60.0;

/// A program as the TCP post writes one for an AC trunnion: a retract to
/// the tool change, T13 changed, the table turned to A90 on line 9 before
/// length compensation and TCP come on, and the operation's first moves,
/// which carry on outward along the tool from where the turn leaves it.
/// `reach` is how far the tip stands from the A axis at the turn.
fn program(reach: f64) -> String {
    [
        "G21 G90 G94 G17".to_owned(),
        "G54".into(),
        "(OP 1: Rough)".into(),
        "M429".into(),
        "G49".into(),
        "G91 G28 Z0".into(),
        "G90".into(),
        "T13 M6".into(),
        "G0 A90. C0.".into(),
        "G43 H13".into(),
        "M428".into(),
        format!("G0 X0 Y{} Z{AXIS_Z}", reach + 1.0),
        format!("G1 Y{} F500", reach + 2.0),
        "M2".into(),
    ]
    .join("\n")
}

/// The ranges the replay gives the decoder: the operation's moves, and the
/// positioning turn when `turn` is set, as the replay adds it.
fn lines(turn: bool) -> Vec<OperationLines> {
    let moves = vec![OperationLines {
        first: 12,
        last: 13,
        op: 0,
        planned_feed: None,
    }];
    let positioning = if turn {
        positioning_lines(&moves, &[TURN])
    } else {
        Vec::new()
    };
    [moves, positioning].concat()
}

/// The program decoded on the AC trunnion as the replay decodes it. The
/// post has the tool change end with the tip `reach` above the A axis: the
/// spindle's gauge line one gauge length above that.
fn decoded(model: &MachineModel, reach: f64, turn: bool) -> (MotionProgram, Box<dyn Kinematics>) {
    let machine = model.kinematics(&Setup::default()).unwrap();
    let config = MachineConfig {
        rotary_a: Some(RotaryAxis::default()),
        rotary_c: Some(RotaryAxis::default()),
        tcp_m: Some([428, 429]),
        tools: [(
            13,
            DecoderTool {
                length_mm: GAUGE,
                diameter_mm: 6.0,
            },
        )]
        .into(),
        work_offsets: [("G54".into(), [0.0; 3])].into(),
        g28: [0.0, 0.0, 300.0],
        initial_machine_xyz: [0.0, 0.0, 300.0],
        tool_change_xyz_by_line: [(8, [0.0, 0.0, AXIS_Z + reach + GAUGE])].into(),
        tool_change_retract_lines: [6].into(),
        ..MachineConfig::default()
    };
    let gauges = BTreeMap::from([(13, GAUGE)]);
    let motion = decode_with_tools(
        &program(reach),
        &config,
        machine.as_ref(),
        &lines(turn),
        None,
        &gauges,
    );
    (motion, machine)
}

/// Where the length offset comes on with TCP in one word (G43.4, the ISO
/// TCP post), the post models the tool change's arrival with the tip at
/// the entry point, and the readback carries the point it finds into TCP as
/// the tip. The turn before it is read the same way: it starts with the tip
/// `reach` above the A axis and ends where the operation starts.
#[test]
fn with_tcp_and_length_in_one_word_the_turn_is_read_as_the_tip() {
    let model = profiles::named("xyzac-table-table").unwrap();
    let machine = model.kinematics(&Setup::default()).unwrap();
    let reach = 41.5;
    let config = MachineConfig {
        rotary_a: Some(RotaryAxis::default()),
        rotary_c: Some(RotaryAxis::default()),
        tcp: Some(chipwise_gcode::contract::TcpCodes {
            on: vec![434],
            off: vec![490],
        }),
        tools: [(
            13,
            DecoderTool {
                length_mm: GAUGE,
                diameter_mm: 6.0,
            },
        )]
        .into(),
        work_offsets: [("G54".into(), [0.0; 3])].into(),
        g28: [0.0, 0.0, 300.0],
        initial_machine_xyz: [0.0, 0.0, 300.0],
        tool_change_xyz_by_line: [(8, [0.0, 0.0, AXIS_Z + reach])].into(),
        tool_change_retract_lines: [6].into(),
        ..MachineConfig::default()
    };
    // The same lines, with G43.4 in place of G43 and M428.
    let text = program(reach)
        .replace("M429", "G49")
        .replace("G43 H13", "G43.4 H13")
        .replace("M428", "(TCP on)");
    let gauges = BTreeMap::from([(13, GAUGE)]);
    let motion = decode_with_tools(
        &text,
        &config,
        machine.as_ref(),
        &lines(true),
        None,
        &gauges,
    );
    assert!(motion.findings.is_empty(), "{:?}", motion.findings);
    let turning = motion.move_at_line(TURN).unwrap();
    assert_eq!((turning.tool, turning.op), (Some(0), Some(0)));
    let [from, to] = [0.0, 1.0].map(|f| turning.pose(machine.as_ref(), f));
    let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9);
    assert!(near(from.tip, [0.0, 0.0, AXIS_Z + reach]), "{from:?}");
    assert!(near(to.tip, [0.0, reach, AXIS_Z]), "{to:?}");
    let next = motion.move_at_line(12).unwrap();
    assert!(near(next.pose(machine.as_ref(), 0.0).tip, to.tip));
}

/// A 6 mm end mill 20 mm out of a 20 mm holder, as the stock sweep and
/// the contact sweeps model it.
fn tool() -> (Tool, Assembly) {
    let tool = Tool {
        id: "T13".into(),
        number: 13,
        kind: ToolKind::Flat,
        diameter: 6.0,
        corner_radius: 0.0,
        flute_length: 10.0,
        stickout: 20.0,
        gauge_length: None,
        shank_diameter: 6.0,
        holder: vec![HolderSegment {
            diameter: 20.0,
            length: 30.0,
        }],
        tip_angle: 118.0,
        tip_diameter: 0.0,
        neck_diameter: None,
        neck_length: None,
        revolved: None,
    };
    let assembly = serde_json::from_value(serde_json::json!({
        "cutter": Cutter::new(CutterShape::Flat { diameter: 6.0 }, 10.0).unwrap(),
        "geometry": {
            "stickout": 20.0, "shank_diameter": 6.0, "neck": null,
            "gauge_length": null, "spindle_nose": null
        },
        "holder": {
            "id": "holder", "name": "Holder",
            "segments": [{"lower_diameter": 20.0, "upper_diameter": 20.0, "height": 30.0}]
        }
    }))
    .unwrap();
    (tool, assembly)
}

/// A closed box with outward faces.
fn box_mesh([min, max]: [[f64; 3]; 2]) -> TriMesh {
    let corner = |i: u32| {
        Point3::new(
            if i & 1 == 0 { min[0] } else { max[0] },
            if i & 2 == 0 { min[1] } else { max[1] },
            if i & 4 == 0 { min[2] } else { max[2] },
        )
    };
    let quads = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    let triangles: Vec<_> = quads
        .iter()
        .flat_map(|[a, b, c, d]| [[*a, *b, *c], [*a, *c, *d]])
        .collect();
    let tags = vec![FaceId(1); triangles.len()];
    let faces = vec![FaceInfo {
        id: FaceId(1),
        hint: SurfaceHint::Freeform,
    }];
    TriMesh::new(
        (0..8).map(corner).collect(),
        triangles,
        tags,
        faces,
        MeshBuildOptions::default(),
    )
    .unwrap()
}

fn context(ops: &[String]) -> Context<'_> {
    Context {
        setup: Some("top"),
        ops,
        tolerance: 0.05,
        mesh_deflection: 0.0,
        excess: false,
    }
}

/// What each of the replay's checks finds on the program, as the replay
/// runs them: the stock sweep through the blank `stock`, the fixture sweep
/// against the clamp `fixture`, and the machine's bodies and the tool
/// against both.
struct Found {
    stock: Vec<Finding>,
    fixture: Vec<Finding>,
    machine: Vec<Finding>,
}

fn check(reach: f64, stock: [[f64; 3]; 2], fixture: [[f64; 3]; 2]) -> Found {
    let model = profiles::named("xyzac-table-table").unwrap();
    let (motion, machine) = decoded(&model, reach, true);
    assert!(motion.findings.is_empty(), "{:?}", motion.findings);
    let ops = vec!["rough".to_owned()];
    let context = context(&ops);
    let (tool, assembly) = tool();
    let [min, max] = stock;
    let swept = simulate(
        machine.as_ref(),
        &motion.moves,
        StockShape::Box { min, max },
        &[tool],
        None,
        Settings {
            spacing: Some(0.5),
            ..Settings::default()
        },
    )
    .unwrap();
    let stock_found = stock_findings(&swept, &context)
        .into_iter()
        .filter(|finding| finding.class == Class::Collision)
        .collect();
    let clamp = box_mesh(fixture);
    let blank = box_mesh(stock);
    let mut scene = ClearanceScene::new();
    scene
        .add_mesh("clamp", ObstacleKind::Fixture, &clamp, 0.0)
        .unwrap();
    let same = |pose| pose;
    let tool_chords = chords(machine.as_ref(), &motion.moves, 0, 2.0, &same).unwrap();
    let options = SweepOptions {
        tolerance: 0.01,
        ..SweepOptions::default()
    };
    let contacts = sweep_scene(&scene, &assembly, &tool_chords, options, None).unwrap();
    let fixture_found = fixture_findings(&tool_chords, &contacts, &context);
    scene
        .add_mesh("original blank", ObstacleKind::Stock, &blank, 0.0)
        .unwrap();
    let backend = scene.backend();
    let checker = MachineBodyChecker::with_backend(&model, &Setup::default(), backend).unwrap();
    let obstacles: Vec<_> = scene.obstacles().collect();
    let body = BodyAssembly::with_backend(&assembly, backend).unwrap();
    let machine_found = motion
        .moves
        .iter()
        .filter_map(|movement| {
            let collision = machine_collision(
                &checker,
                &obstacles,
                movement.tool.map(|_| &body),
                machine.as_ref(),
                movement,
                &|tip| tip,
            )?;
            Some(machine_finding(&collision, movement, &context))
        })
        .collect();
    Found {
        stock: stock_found,
        fixture: fixture_found,
        machine: machine_found,
    }
}

/// The turn after the tool change is a decoded rapid with the new tool on
/// it, where the post leaves the tool: its tip, not its gauge line, the
/// set distance from the A axis. It belongs to the operation it turns the
/// part for once the replay gives the decoder its line.
#[test]
fn the_positioning_turn_carries_the_new_tool_where_the_post_leaves_it() {
    let model = profiles::named("xyzac-table-table").unwrap();
    for turn in [false, true] {
        let (motion, machine) = decoded(&model, 41.5, turn);
        assert!(motion.findings.is_empty(), "{:?}", motion.findings);
        let turning = motion.move_at_line(TURN).unwrap();
        assert_eq!(turning.line, TURN);
        assert!(turning.is_non_cutting() && turning.has_rotary_motion());
        assert_eq!(turning.tool, Some(0));
        assert_eq!(motion.tools, [13]);
        assert_eq!(turning.op, turn.then_some(0));
        // The table turns the part a quarter about the A axis under the
        // tool, whose tip stands 41.5 above the axis.
        let [from, to] = [0.0, 1.0].map(|f| turning.pose(machine.as_ref(), f));
        let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9);
        assert!(near(from.tip, [0.0, 0.0, AXIS_Z + 41.5]), "{from:?}");
        assert!(near(to.tip, [0.0, 41.5, AXIS_Z]), "{to:?}");
        // The operation starts where the turn leaves the tool.
        let next = motion.move_at_line(12).unwrap();
        assert!(near(next.pose(machine.as_ref(), 0.0).tip, to.tip));
    }
    // A line after the last operation belongs to none.
    assert!(positioning_lines(&lines(false), &[20]).is_empty());
}

/// A tall block turned a quarter under a tool that stands 1.5 above it:
/// its corner, 42.7 from the A axis, swings through the tool 41.5 from it.
/// The stock sweep finds one collision on the turn, in its operation; the
/// machine check, which holds the machine's own bodies to the stock and
/// leaves the tool to the stock sweep, finds nothing. Retracted to 50 from
/// the axis, nothing is found.
#[test]
fn stock_swung_into_the_tool_by_the_positioning_turn_is_one_collision() {
    let block = [[-10.0, -15.0, -20.0], [10.0, 15.0, AXIS_Z + 40.0]];
    let away = [[-5.0, -60.0, -20.0], [5.0, -50.0, 0.0]];
    let found = check(41.5, block, away);
    assert_eq!(found.stock.len(), 1, "{:?}", found.stock);
    let finding = &found.stock[0];
    assert_eq!(finding.line, Some(TURN));
    assert_eq!(finding.op.as_deref(), Some("rough"));
    assert_eq!(finding.severity, Severity::Error);
    assert!(finding.blocks_post());
    assert!(found.fixture.is_empty(), "{:?}", found.fixture);
    assert!(found.machine.is_empty(), "{:?}", found.machine);

    let clear = check(50.0, block, away);
    assert!(clear.stock.is_empty(), "{:?}", clear.stock);
    assert!(clear.fixture.is_empty(), "{:?}", clear.fixture);
    assert!(clear.machine.is_empty(), "{:?}", clear.machine);
}

/// A clamp beside the tool, its far top edge 42.1 from the A axis, swings
/// through the tool 41.5 from it: one fixture contact on the turn, in its
/// operation. Retracted, none.
#[test]
fn a_fixture_swung_into_the_tool_by_the_positioning_turn_is_one_contact() {
    let block = [[-10.0, -15.0, -20.0], [10.0, 15.0, AXIS_Z + 10.0]];
    let clamp = [[-5.0, 12.0, AXIS_Z + 10.0], [5.0, 18.0, AXIS_Z + 38.0]];
    let found = check(41.5, block, clamp);
    assert!(found.stock.is_empty(), "{:?}", found.stock);
    assert_eq!(found.fixture.len(), 1, "{:?}", found.fixture);
    let finding = &found.fixture[0];
    assert_eq!(finding.code, FIXTURE_CONTACT);
    assert_eq!(finding.line, Some(TURN));
    assert_eq!(finding.op.as_deref(), Some("rough"));
    assert_eq!(finding.body, Some(Body::Fixture("clamp".into())));
    assert!(finding.blocks_post());
    assert!(found.machine.is_empty(), "{:?}", found.machine);

    let clear = check(50.0, block, clamp);
    assert!(clear.stock.is_empty(), "{:?}", clear.stock);
    assert!(clear.fixture.is_empty(), "{:?}", clear.fixture);
    assert!(clear.machine.is_empty(), "{:?}", clear.machine);
}

/// A bar 120 long lying 5 to 15 above the A axis clears the trunnion's
/// bearing stands, which rise to 2 above the axis at X ±52 and beyond. The
/// turn swings its ends down beside the axis, into the stands: the machine
/// check finds the swing, on the turn's line and in its operation, with the
/// tool well clear. A bar 80 long stays between the stands.
#[test]
fn stock_swung_into_the_trunnion_by_the_positioning_turn_is_a_machine_collision() {
    let away = [[-5.0, -60.0, -20.0], [5.0, -50.0, 0.0]];
    let bar = |half: f64| [[-half, -5.0, AXIS_Z + 5.0], [half, 5.0, AXIS_Z + 15.0]];
    let found = check(50.0, bar(60.0), away);
    assert!(found.stock.is_empty(), "{:?}", found.stock);
    assert!(found.fixture.is_empty(), "{:?}", found.fixture);
    // The contact starts on the turn, and the bar stays in the stand
    // through the moves after it, at A90: one run against one body, which
    // the replay lists once, where it starts.
    let lines: Vec<_> = found.machine.iter().map(|finding| finding.line).collect();
    assert_eq!(
        lines,
        [Some(TURN), Some(12), Some(13)],
        "{:?}",
        found.machine
    );
    for finding in &found.machine {
        assert_eq!(finding.code, MACHINE_COLLISION);
        assert_eq!(finding.machine_part.as_deref(), Some("Left bearing stand"));
        assert_eq!(finding.op.as_deref(), Some("rough"));
        assert!(finding.blocks_post());
    }

    let between = check(50.0, bar(40.0), away);
    assert!(between.machine.is_empty(), "{:?}", between.machine);
}
