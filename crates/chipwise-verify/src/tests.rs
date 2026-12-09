use std::collections::BTreeMap;

use chipwise_dexel::{
    part::PartMesh,
    stock::{PoseMove, Settings, StockShape},
    tool::{Tool, ToolKind},
};
use chipwise_finding::{Body, Class, Frame, Severity, ToolPart, code};
use chipwise_gcode::contract::Severity as DecoderSeverity;
use chipwise_kinematics::Pose;
use chipwise_sim::{
    motion::{MotionFinding, MotionProgram, MoveSource, Timing},
    verdict::{Simulation, simulate_poses},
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

/// From #152. "face" cuts a channel and "slot" rapids along it. Replayed
/// without "face", the rapid meets the stock that pass would have removed:
/// true of what was replayed, and a consequence of the pass left out.
#[test]
fn a_rapid_into_stock_a_left_out_toolpath_would_have_removed_names_its_cause() {
    let channel = pass([-1.0, 2.0, 3.0], [7.0, 2.0, 3.0], 0, false);
    let along_it = pass([-1.0, 2.0, 3.0], [7.0, 2.0, 3.0], 1, true);
    let ops = ops();
    let order: Vec<&str> = ops.iter().map(String::as_str).collect();
    let whole = stock_findings(&sweep(&[channel, along_it]), &context(&ops));
    assert!(whole.is_empty(), "the whole program is clean: {whole:#?}");

    let mut findings = stock_findings(&sweep(&[along_it]), &context(&ops));
    assert_eq!(findings.len(), 1, "{findings:#?}");
    assert_eq!(findings[0].code, code::RAPID_INTO_STOCK);
    assert_eq!(findings[0].op.as_deref(), Some("slot"));
    let id = findings[0].id();
    let left_out = [("face".to_owned(), "why-face-is-missing".to_owned())];
    mark_consequences(&order, &left_out, &mut findings);
    assert_eq!(
        findings[0].caused_by.as_deref(),
        Some("why-face-is-missing")
    );
    // It is the same finding, still an error where it was.
    assert_eq!(findings[0].id(), id);
    assert!(findings[0].blocks_post());

    // Nothing left out before it, nothing to blame: the last toolpath left
    // out, or none.
    for left_out in [vec![("slot".to_owned(), "why".to_owned())], vec![]] {
        let mut findings = stock_findings(&sweep(&[along_it]), &context(&ops));
        mark_consequences(&order, &left_out, &mut findings);
        assert_eq!(findings[0].caused_by, None);
    }
}

/// What a toolpath does to the part is its own doing whatever was left out
/// before it; stock left at the end follows from any toolpath left out.
#[test]
fn a_gouge_is_never_a_consequence_and_stock_left_always_is() {
    let ops = ops();
    let order: Vec<&str> = ops.iter().map(String::as_str).collect();
    let left_out = [("face".to_owned(), "why".to_owned())];
    let with_excess = Context {
        excess: true,
        ..context(&ops)
    };
    // "slot" cuts 1 mm into the part.
    let stock = sweep(&[pass([-1.0, 2.0, 1.0], [7.0, 2.0, 1.0], 1, false)]);
    let mut findings = stock_findings(&stock, &with_excess);
    mark_consequences(&order, &left_out, &mut findings);
    let caused = |class| {
        let mut of_class = findings
            .iter()
            .filter(move |finding| finding.class == class);
        let first = of_class.next().expect("a finding of each class");
        assert!(of_class.all(|other| other.caused_by == first.caused_by));
        first.caused_by.clone()
    };
    assert_eq!(caused(Class::Gouge), None);
    assert_eq!(caused(Class::Excess).as_deref(), Some("why"));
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
                Severity::Warning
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
    // A joint limit is something wrong and holds the program. A blend the
    // replay cannot bound is a doubt: it is a warning, and it says the rest
    // of the setup went unchecked.
    assert!(limit.blocks_post() && !limit.dangerous());
    assert!(!findings[1].blocks_post());
    assert!(crate::stops_decoding(&findings[1]) && !crate::stops_decoding(limit));
    assert_eq!(
        findings[1].text(),
        "unbounded_blend happened. The rest of this setup's program was not checked."
    );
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

/// From #146. A drill plunges and then rapids back up the hole it made, on
/// a grid where rays run along the hole's wall. The two sweeps cover the
/// same cylinder, so the retract meets no stock.
#[test]
fn a_rapid_back_up_a_drilled_hole_is_not_contact() {
    use chipwise_kinematics::{IDENTITY, Xyz};
    use chipwise_sim::{
        motion::{JointMove, MoveKind},
        verdict::simulate,
    };

    let machine = Xyz::new(IDENTITY).unwrap();
    let plate = StockShape::Box {
        min: [0.0, 0.0, -10.0],
        max: [40.0, 30.0, 0.0],
    };
    let drill = Tool {
        kind: ToolKind::Drill,
        diameter: 5.0,
        flute_length: 32.0,
        stickout: 32.0,
        shank_diameter: 5.0,
        ..tool().remove(&1).unwrap()
    };
    let mut moves = Vec::new();
    let mut clock = 0.0;
    for [x, y] in [[35.0, 17.0], [9.0, 9.0], [9.0, 25.0]] {
        let at = |z: f64| [x, y, z, 0.0, 0.0, 0.0];
        for (kind, from, to) in [
            (MoveKind::Rapid, 2.0, 0.5),
            (MoveKind::Linear, 0.5, -13.5022),
            (MoveKind::Rapid, -13.5022, 2.0),
        ] {
            let mut movement = JointMove::new(kind, at(from), at(to), clock, clock + 1.0);
            movement.tool = Some(0);
            movement.op = Some(0);
            movement.line = moves.len() + 1;
            moves.push(movement);
            clock += 1.0;
        }
    }
    let settings = Settings {
        spacing: Some(0.2),
        finish_tolerance: TOLERANCE,
    };
    let stock = simulate(&machine, &moves, plate, &[drill], None, settings).unwrap();
    assert!(
        stock.collisions.is_empty(),
        "{}",
        serde_json::to_string_pretty(&stock.collisions).unwrap()
    );
    let ops = ops();
    assert!(stock_findings(&stock, &context(&ops)).is_empty());
}
