//! The tool axis a program commands, against the planned one.

use std::collections::BTreeMap;

use chipwise_finding::{Class, Finding, Severity, code};
use chipwise_kinematics::{AXIS_DEPARTURE_TOLERANCE_DEG, Joints, Kinematics, axis_departure_deg};
use chipwise_sim::motion::{MotionProgram, MoveKind};

use crate::{Context, at, span};

/// Planned endpoints for a physical line or a move spanning a range of lines.
#[derive(Clone, Copy, Debug)]
pub struct PlannedAxis {
    /// One-based inclusive physical line range of the posted program.
    pub first: usize,
    /// Last line of the range.
    pub last: usize,
    /// Planned joints where the move starts and ends: lowering's physical
    /// rotary degrees. Only the rotaries are read.
    pub from: Joints,
    /// End of the move, as [Self::from].
    pub to: Joints,
}

/// One [code::AXIS_MISMATCH] finding for each operation in which a cutting
/// move holds the tool off its planned axis by more than
/// [AXIS_DEPARTURE_TOLERANCE_DEG].
///
/// `motion` is the decoded program and `machine` the kinematics it was
/// decoded with; `planned` holds the planned moves in program order. Each
/// decoded cutting move is compared with its two planned endpoints. For
/// moves spanning a line range, compare to the nearest axes along the move
/// ([axis_departure_deg]). Lines with no plan are not judged.
/// The finding is placed at the operation's first offending
/// move and reports the largest angle in the operation. On a machine with
/// no rotary axis nothing is compared.
pub fn axis_findings(
    motion: &MotionProgram,
    machine: &dyn Kinematics,
    planned: &[PlannedAxis],
    context: &Context<'_>,
) -> Vec<Finding> {
    if machine.rotary().is_empty() || planned.is_empty() {
        return Vec::new();
    }
    // Operation index (or none) to its finding, in program order.
    let mut found: BTreeMap<Option<usize>, Finding> = BTreeMap::new();
    let mut order = Vec::new();
    for decoded in motion
        .moves
        .iter()
        .filter(|m| !matches!(m.kind, MoveKind::Rapid))
    {
        let mut departure: Option<f64> = None;
        for plan in carrying(planned, decoded.line) {
            // A single physical line has known endpoints. The nearest
            // point on a long turn can hide a missing initial rotary word
            // or a premature stop. A range lacks that correspondence.
            let worst = if plan.first == plan.last {
                axis_departure_deg(machine, plan.from, plan.from, decoded.from)
                    .max(axis_departure_deg(machine, plan.to, plan.to, decoded.to))
            } else {
                [decoded.from, decoded.to]
                    .map(|actual| axis_departure_deg(machine, plan.from, plan.to, actual))
                    .into_iter()
                    .fold(0.0, f64::max)
            };
            departure = Some(departure.map_or(worst, |known| known.min(worst)));
        }
        let Some(degrees) = departure.filter(|d| *d > AXIS_DEPARTURE_TOLERANCE_DEG) else {
            continue;
        };
        match found.get_mut(&decoded.op) {
            Some(finding) => {
                finding.observed = finding.observed.map(|known| known.max(degrees));
            }
            None => {
                order.push(decoded.op);
                let tip = machine
                    .forward_with_gauge(decoded.from, decoded.gauge_length)
                    .tip;
                found.insert(
                    decoded.op,
                    Finding {
                        op: context.op(decoded.op),
                        at: at(tip),
                        line: crate::line(decoded.line),
                        source: span(decoded.source),
                        t: Some(decoded.t0),
                        observed: Some(degrees),
                        limit: Some(AXIS_DEPARTURE_TOLERANCE_DEG),
                        ..context.finding(code::AXIS_MISMATCH, Class::Collision, Severity::Error)
                    },
                );
            }
        }
    }
    order
        .into_iter()
        .filter_map(|op| found.remove(&op))
        .collect()
}

/// The planned moves whose lines include `line`. Ranges come in program
/// order; a canned cycle gives several moves the same range.
fn carrying(planned: &[PlannedAxis], line: usize) -> impl Iterator<Item = &PlannedAxis> {
    let end = planned.partition_point(|plan| plan.first <= line);
    planned[..end]
        .iter()
        .rev()
        .take_while(move |plan| plan.last >= line)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use chipwise_gcode::contract::{MachineConfig, RotaryAxis, Tool};
    use chipwise_kinematics::{Setup, profiles};
    use chipwise_sim::motion::decode_with_tools;

    use super::*;

    /// A 3+2 program posted for an AC trunnion with TCP (recorded UX pass,
    /// 2026-12-09): every operation was planned at A-30 C0, and the program
    /// has no A or C word.
    const UNTILTED: &str = include_str!("axis_evidence.ngc");

    fn ops() -> Vec<String> {
        ["face", "spot", "drill"].map(str::to_owned).to_vec()
    }

    fn context(ops: &[String]) -> Context<'_> {
        Context {
            setup: Some("setup1"),
            ops,
            tolerance: 0.05,
            mesh_deflection: 0.04,
            excess: false,
        }
    }

    type Replayed = (MotionProgram, Box<dyn Kinematics>, Vec<PlannedAxis>);

    /// Decode `text` as the replay does, the machine starting at its home,
    /// and plan every motion line at `rotaries` (A, B, C degrees).
    fn replay(profile: &str, text: &str, rotaries: [f64; 3]) -> Replayed {
        let model = profiles::named(profile).unwrap();
        let machine = model.kinematics(&Setup::default()).unwrap();
        let rotary = |name: &str| {
            model
                .machine()
                .rotary_axes()
                .iter()
                .any(|axis| axis.name == name)
                .then(RotaryAxis::default)
        };
        let tool = |diameter_mm| Tool {
            length_mm: 0.0,
            diameter_mm,
        };
        let config = MachineConfig {
            rotary_a: rotary("A"),
            rotary_b: rotary("B"),
            rotary_c: rotary("C"),
            tcp_m: (!model.machine().rotary_axes().is_empty()).then_some([428, 429]),
            tools: [(13, tool(6.0)), (17, tool(5.0)), (31, tool(25.0))].into(),
            work_offsets: [("G54".into(), [0.0; 3])].into(),
            ..MachineConfig::default()
        };
        let gauges = BTreeMap::from([(13, 60.0), (17, 70.0), (31, 50.0)]);
        let motion = decode_with_tools(text, &config, machine.as_ref(), &[], None, &gauges);
        let [a, b, c] = rotaries;
        let joints = [0.0, 0.0, 0.0, a, b, c];
        let planned = text
            .lines()
            .enumerate()
            .filter(|(_, block)| block.starts_with("G0 X") || block.starts_with("G1 X"))
            .map(|(index, _)| PlannedAxis {
                first: index + 1,
                last: index + 1,
                from: joints,
                to: joints,
            })
            .collect();
        (motion, machine, planned)
    }

    #[test]
    fn a_tilted_program_with_no_rotary_word_holds_the_tool_off_its_axis() {
        let (motion, machine, planned) = replay("xyzac-table-table", UNTILTED, [-30.0, 0.0, 0.0]);
        let ops = ops();
        let findings = axis_findings(&motion, machine.as_ref(), &planned, &context(&ops));
        // One per operation, at its first cutting move.
        let placed: Vec<_> = findings
            .iter()
            .map(|f| (f.op.as_deref().unwrap(), f.line.unwrap()))
            .collect();
        assert_eq!(placed, [("face", 19), ("spot", 53), ("drill", 64)]);
        for finding in &findings {
            assert_eq!(finding.code, code::AXIS_MISMATCH);
            assert_eq!(finding.class, Class::Collision);
            assert_eq!(finding.severity, Severity::Error);
            assert_eq!(finding.setup.as_deref(), Some("setup1"));
            assert!(finding.blocks_post());
            let degrees = finding.observed.unwrap();
            assert!((degrees - 30.0).abs() < 1e-6, "{degrees}");
        }
        assert_eq!(
            findings[2].text(),
            "The program holds the tool 30.0° from the planned axis"
        );
    }

    #[test]
    fn the_same_program_positioning_its_rotaries_holds_the_planned_axis() {
        // The rotaries go to the planned index once TCP is on, before any
        // move; the rest of the program is unchanged.
        let ops = ops();
        let tilted = UNTILTED.replacen("M428\n", "M428\nG0 A-30. C0.\n", 1);
        let (motion, machine, planned) = replay("xyzac-table-table", &tilted, [-30.0, 0.0, 0.0]);
        assert!(motion.moves.iter().any(|m| m.to[3] == -30.0));
        let findings = axis_findings(&motion, machine.as_ref(), &planned, &context(&ops));
        assert!(findings.is_empty(), "{findings:?}");
        // An equivalent rotary solution is the same axis: A30 with C180
        // points the tool as A-30 C0 does on this trunnion.
        let flipped = UNTILTED.replacen("M428\n", "M428\nG0 A30. C180.\n", 1);
        let (motion, machine, planned) = replay("xyzac-table-table", &flipped, [-30.0, 0.0, 0.0]);
        let findings = axis_findings(&motion, machine.as_ref(), &planned, &context(&ops));
        assert!(findings.is_empty(), "{findings:?}");
    }

    #[test]
    fn a_turn_must_reach_both_planned_endpoints_on_its_own_line() {
        // Zero lies on the intended -20..20 turn. Missing either endpoint
        // still changes the angle by 20 degrees.
        for (initial, end, mismatch) in [(-20, 20, false), (0, 20, true), (-20, 0, true)] {
            let text = format!("G21 G90 G94\nG0 A{initial}\nG1 X1 A{end} F100\nM2\n");
            let (motion, machine, mut planned) = replay("xyza-table", &text, [-20., 0., 0.]);
            assert_eq!(planned.len(), 1);
            planned[0].to[3] = 20.;
            let findings = axis_findings(&motion, machine.as_ref(), &planned, &context(&ops()));
            assert_eq!(findings.len(), usize::from(mismatch), "{text} {findings:?}");
            if mismatch {
                assert_eq!(findings[0].line, Some(3));
                assert!((findings[0].observed.unwrap() - 20.).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn a_three_axis_program_is_never_judged() {
        // No TCP and no rotaries: the same blocks on a plain mill. Even a
        // planned rotary such a machine cannot have is not looked at.
        let plain = UNTILTED.replace("M428\n", "").replace("M429\n", "");
        let (motion, machine, planned) = replay("xyz", &plain, [-30.0, 0.0, 0.0]);
        assert!(!motion.moves.is_empty());
        let ops = ops();
        let findings = axis_findings(&motion, machine.as_ref(), &planned, &context(&ops));
        assert!(findings.is_empty(), "{findings:?}");
    }
}
