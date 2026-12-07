use std::collections::BTreeMap;

use chipwise_finding::{Body, Class, Frame, Severity, ToolPart, code};
use chipwise_gcode::contract::Severity as DecoderSeverity;
use chipwise_kinematics::Pose;
use chipwise_sim::{
    motion::{MotionFinding, MotionProgram, MoveSource, Timing},
    part::PartMesh,
    stock::{PoseMove, Settings, Simulation, StockShape, simulate_poses},
    tool::{Tool, ToolKind},
};

use super::*;

const UP: [f64; 3] = [0.0, 0.0, 1.0];
const TOLERANCE: f64 = 0.05;

/// A 6 x 4 x 4 blank whose lower half is the part.
const BLANK: StockShape = StockShape::Box {
    min: [0.0; 3],
    max: [6.0, 4.0, 4.0],
};

fn part() -> PartMesh {
    let (min, max) = ([0.0; 3], [6.0, 4.0, 2.0]);
    let corner = |i: usize| {
        std::array::from_fn(|axis| {
            if i >> axis & 1 == 0 {
                min[axis]
            } else {
                max[axis]
            }
        })
    };
    let quads = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    let triangles = quads
        .iter()
        .flat_map(|[a, b, c, d]| [[*a, *b, *c], [*a, *c, *d]])
        .collect();
    PartMesh::new((0..8).map(corner).collect(), triangles).unwrap()
}

fn tool() -> BTreeMap<u32, Tool> {
    BTreeMap::from([(
        1,
        Tool {
            id: "T1".into(),
            number: 1,
            kind: ToolKind::Flat,
            diameter: 1.0,
            corner_radius: 0.0,
            flute_length: 6.0,
            stickout: 6.0,
            gauge_length: None,
            shank_diameter: 1.0,
            holder: vec![],
            tip_angle: 118.0,
            tip_diameter: 0.0,
            neck_diameter: None,
            neck_length: None,
            revolved: None,
        },
    )])
}

fn pass(from: [f64; 3], to: [f64; 3], op: usize, rapid: bool) -> PoseMove {
    PoseMove {
        from: Pose {
            axis: UP,
            tip: from,
        },
        to: Pose { axis: UP, tip: to },
        rapid,
        tool: Some(1),
        op: Some(op),
        line: 10 + op,
        t0: 2.0 * op as f64,
        t1: 2.0 * op as f64 + 2.0,
    }
}

fn sweep(moves: &[PoseMove]) -> Simulation {
    let settings = Settings {
        spacing: Some(0.1),
        finish_tolerance: TOLERANCE,
    };
    simulate_poses(moves, BLANK, &tool(), Some(&part()), settings).unwrap()
}

fn context<'a>(ops: &'a [String]) -> Context<'a> {
    Context {
        setup: Some("top"),
        ops,
        tolerance: TOLERANCE,
        mesh_deflection: 0.0,
        excess: false,
    }
}

fn ops() -> Vec<String> {
    vec!["face".into(), "slot".into()]
}

#[test]
fn a_cut_into_the_part_is_a_located_gouge_error() {
    // Operation 1 runs half a millimetre below the part's top face.
    let stock = sweep(&[
        pass([-1.0, 2.0, 2.0], [7.0, 2.0, 2.0], 0, false),
        pass([-1.0, 2.0, 1.5], [7.0, 2.0, 1.5], 1, false),
    ]);
    let ops = ops();
    let findings = stock_findings(&stock, &context(&ops));
    assert_eq!(findings.len(), 1, "{findings:#?}");
    let gouge = &findings[0];
    assert_eq!(gouge.code, code::GOUGE);
    assert_eq!(
        (gouge.class, gouge.severity),
        (Class::Gouge, Severity::Error)
    );
    assert!(gouge.blocks_post() && gouge.dangerous());
    assert_eq!(gouge.setup.as_deref(), Some("top"));
    assert_eq!(gouge.op.as_deref(), Some("slot"));
    assert_eq!(gouge.line, Some(11));
    assert_eq!(gouge.tool_part, Some(ToolPart::Cutter));
    assert_eq!(gouge.body, Some(Body::Part));
    assert_eq!(gouge.limit, Some(TOLERANCE));
    assert_eq!(gouge.resolution, Some(stock.resolution_mm()));
    let depth = gouge.observed.unwrap();
    assert!((depth - 0.5).abs() <= stock.resolution_mm(), "{depth}");
    let at = gouge.at.unwrap();
    assert_eq!(at.frame, Frame::Setup);
    assert!((1.5..=2.0).contains(&at.xyz[2]), "{at:?}");
    assert!(gouge.bounds.is_some() && gouge.fingerprint.is_some());
    assert!(gouge.t.unwrap() >= 2.0);
    assert_eq!(gouge.text(), "Cutter removes material inside the part");
}

#[test]
fn a_gouge_no_deeper_than_the_mesh_error_is_inconclusive_and_does_not_block() {
    let stock = sweep(&[pass([-1.0, 2.0, 1.5], [7.0, 2.0, 1.5], 0, false)]);
    let ops = ops();
    let coarse = Context {
        mesh_deflection: 1.0,
        ..context(&ops)
    };
    let findings = stock_findings(&stock, &coarse);
    assert_eq!(findings.len(), 1, "{findings:#?}");
    let finding = &findings[0];
    assert_eq!(finding.code, code::GOUGE_WITHIN_MESH);
    assert_eq!(
        (finding.class, finding.severity),
        (Class::Inconclusive, Severity::Warning)
    );
    assert!(!finding.blocks_post() && !finding.dangerous());
}

#[test]
fn a_rapid_through_stock_is_a_collision_at_its_line() {
    let stock = sweep(&[pass([-1.0, 2.0, 3.0], [7.0, 2.0, 3.0], 0, true)]);
    let ops = ops();
    let findings = stock_findings(&stock, &context(&ops));
    assert_eq!(findings.len(), 1, "{findings:#?}");
    let rapid = &findings[0];
    assert_eq!(rapid.code, code::RAPID_INTO_STOCK);
    assert_eq!(
        (rapid.class, rapid.severity),
        (Class::Collision, Severity::Error)
    );
    assert!(rapid.dangerous());
    assert_eq!(rapid.op.as_deref(), Some("face"));
    assert_eq!(rapid.line, Some(10));
    assert_eq!(rapid.tool_part, Some(ToolPart::Cutter));
    assert_eq!(rapid.body, Some(Body::Stock));
    assert!(rapid.volume_mm3.unwrap() > 0.0);
    assert!(rapid.at.is_some() && rapid.t.is_some());
    assert_eq!(rapid.text(), "Cutter contacts stock during a rapid");
}

#[test]
fn stock_left_is_reported_only_when_asked_and_never_blocks() {
    // Face the top down to the part over half of its width only.
    let moves: Vec<_> = (0..20)
        .map(|row| {
            let y = 0.1 * f64::from(row);
            PoseMove {
                t0: f64::from(row),
                t1: f64::from(row) + 1.0,
                ..pass([-1.0, y, 2.0], [7.0, y, 2.0], 0, false)
            }
        })
        .collect();
    let stock = sweep(&moves);
    let ops = ops();
    assert!(stock_findings(&stock, &context(&ops)).is_empty());

    let with_excess = Context {
        excess: true,
        ..context(&ops)
    };
    let findings = stock_findings(&stock, &with_excess);
    assert!(!findings.is_empty());
    for finding in &findings {
        assert_eq!(finding.code, code::EXCESS);
        assert_eq!(
            (finding.class, finding.severity),
            (Class::Excess, Severity::Warning)
        );
        assert!(!finding.blocks_post() && !finding.dangerous());
        assert_eq!(finding.t, None);
        assert_eq!(finding.limit, None);
        assert!(finding.observed.unwrap() > 1.0, "{finding:#?}");
    }
}

fn decoded(findings: Vec<MotionFinding>) -> MotionProgram {
    MotionProgram {
        moves: Vec::new(),
        tools: Vec::new(),
        findings,
        total: 0.0,
        timing: Timing::Feed,
        max_tip_feed_ratio: 1.0,
        winding_turns: 0.0,
        winding_turns_by_axis: BTreeMap::new(),
    }
}

#[test]
fn decoder_findings_keep_their_code_line_and_words_under_the_controller_scope() {
    let finding = |code: &str, severity| MotionFinding {
        code: code.into(),
        message: format!("{code} happened."),
        line: Some(42),
        source: Some(MoveSource { span: 3, index: 9 }),
        op: Some(1),
        t: 12.5,
        location: Some([1.0, 2.0, 3.0]),
        severity,
    };
    let motion = decoded(vec![
        finding("joint_limit", DecoderSeverity::Error),
        finding("unbounded_blend", DecoderSeverity::Error),
        finding("feed_per_rev_missing_spindle", DecoderSeverity::Warning),
    ]);
    let ops = ops();
    let findings = motion_findings(&motion, &context(&ops));
    let summary: Vec<_> = findings
        .iter()
        .map(|finding| (finding.code.as_str(), finding.class, finding.severity))
        .collect();
    assert_eq!(
        summary,
        [
            (
                "controller.joint_limit",
                Class::Unreachable,
                Severity::Error
            ),
            (
                "controller.unbounded_blend",
                Class::Inconclusive,
                Severity::Error
            ),
            (
                "controller.feed_per_rev_missing_spindle",
                Class::Unsupported,
                Severity::Warning
            ),
        ]
    );
    let limit = &findings[0];
    assert_eq!(limit.text(), "joint_limit happened.");
    assert_eq!(limit.op.as_deref(), Some("slot"));
    assert_eq!(limit.line, Some(42));
    assert_eq!(limit.source, Some(Span { span: 3, index: 9 }));
    assert_eq!(limit.t, Some(12.5));
    assert_eq!(limit.at.unwrap().xyz, [1.0, 2.0, 3.0]);
    assert!(limit.blocks_post() && !limit.dangerous());
    assert!(findings[1].blocks_post());
    assert!(!findings[2].blocks_post());
}

#[test]
fn an_operation_index_outside_the_table_leaves_the_operation_unnamed() {
    let stock = sweep(&[pass([-1.0, 2.0, 3.0], [7.0, 2.0, 3.0], 5, true)]);
    let ops = ops();
    let findings = stock_findings(&stock, &context(&ops));
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].op, None);
}
