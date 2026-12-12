//! Decode a posted program one operation at a time. A program is cut at
//! its operation comments into stretches. Each stretch is interpreted from
//! the controller state the stretch before it left and timed from the
//! decoder state it left, on a clock and with line numbers that start at
//! the stretch, and the stretches are joined last. Joined, the moves are
//! the moves of the whole program decoded at once: the controller is a
//! state machine, and both states are carried whole. Only the clock is
//! summed per stretch.

use std::sync::Arc;

use chipwise_gcode::contract::Finding as ReadbackFinding;
pub use chipwise_gcode::linuxcnc::{ControllerState, Stretch};
use chipwise_gcode::linuxcnc::{interpret_stretch_with_tcp_kinematics, stretches_allowed};

use super::*;

/// One stretch of a program and everything its decoding reads of the
/// whole: its lines, the machine with its line-keyed tables shifted to
/// them, and the operation ranges inside it, shifted, with operations
/// counted from its first.
#[derive(Clone, Debug, Serialize)]
pub struct StretchInput {
    pub text: String,
    /// Physical lines of the program before this stretch.
    #[serde(skip)]
    pub line_offset: usize,
    pub config: MachineConfig,
    #[serde(serialize_with = "serialize_lines")]
    pub lines: Vec<OperationLines>,
    /// The program's index of the stretch's first operation.
    #[serde(skip)]
    pub first_op: usize,
    /// The program's last stretch, which checks how the program ends.
    pub last: bool,
}

fn serialize_lines<S: serde::Serializer>(
    lines: &[OperationLines],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(
        lines
            .iter()
            .map(|range| (range.first, range.last, range.op, range.planned_feed)),
    )
}

/// A stretch's timed moves, on its own clock and lines.
#[derive(Clone, Debug)]
pub struct DecodedStretch {
    moves: Vec<JointMove>,
    tool_numbers: Vec<Option<u32>>,
    findings: Vec<MotionFinding>,
    total: f64,
    feed_timing: bool,
    found_motion: bool,
    max_tip_feed_ratio: f64,
    winding_turns_by_axis: BTreeMap<&'static str, f64>,
    /// Decoding stopped in this stretch; the program's later moves are not
    /// decoded.
    broke: bool,
    /// Tool changes after the stop, which the clock still counts.
    pending_tool_changes: usize,
    /// The decoder state the stretch leaves.
    exit: DecodeState,
}

impl DecodedStretch {
    /// Retained size, for a store's byte budget.
    pub fn estimated_bytes(&self) -> usize {
        use std::mem::size_of;
        size_of::<Self>()
            + self.moves.capacity() * size_of::<JointMove>()
            + self.tool_numbers.capacity() * size_of::<Option<u32>>()
            + self.findings.capacity() * size_of::<MotionFinding>()
            + self
                .findings
                .iter()
                .map(|f| f.code.capacity() + f.message.capacity())
                .sum::<usize>()
    }
}

/// Stretches kept by a host. The host keys each by everything the call
/// reads, including the kinematics and gauge lengths it decodes with.
/// An interpretation can run alongside the decoding of an earlier stretch.
pub trait StretchStore: Sync {
    /// The interpretation of `input` from `entry`, from the store or from
    /// `interpret`.
    fn interpreted(
        &self,
        input: &StretchInput,
        entry: Option<&ControllerState>,
        interpret: &dyn Fn() -> Stretch,
    ) -> Arc<Stretch>;

    /// The decoding of the stretch interpreted from `entry`, from the
    /// decoder state `state`, from the store or from `decode`, with the key
    /// the store holds it under. `None` when decoding was canceled.
    fn decoded(
        &self,
        input: &StretchInput,
        entry: Option<&ControllerState>,
        state: &DecodeState,
        later_length_tcp: Option<bool>,
        decode: &dyn Fn() -> Option<DecodedStretch>,
    ) -> Option<(Arc<DecodedStretch>, Option<[u8; 32]>)>;
}

/// One stretch of a program decoded by operation, and where the program
/// puts it: on its clock, its lines and its operations.
#[derive(Clone, Debug)]
pub struct MotionStretch {
    pub decoded: Arc<DecodedStretch>,
    /// The key a store holds the stretch under, which names its content.
    pub key: Option<[u8; 32]>,
    pub offset: f64,
    pub line_offset: usize,
    pub first_op: usize,
}

impl MotionStretch {
    /// The stretch's moves on its own clock and lines, with operations
    /// and tools numbered as in `joined`, the program it is part of.
    pub fn local(&self, joined: &MotionProgram) -> MotionProgram {
        let moves = self
            .decoded
            .moves
            .iter()
            .zip(&self.decoded.tool_numbers)
            .map(|(motion, number)| {
                let mut motion = *motion;
                motion.op = motion.op.map(|op| op + self.first_op);
                motion.tool = number.and_then(|number| joined.tools.binary_search(&number).ok());
                motion
            })
            .collect();
        MotionProgram {
            moves,
            tools: joined.tools.clone(),
            findings: Vec::new(),
            total: self.decoded.total,
            timing: joined.timing,
            max_tip_feed_ratio: self.decoded.max_tip_feed_ratio,
            winding_turns_by_axis: self.decoded.winding_turns_by_axis.clone(),
        }
    }
}

/// Cut `source` at the operation comments after its first, into stretches
/// that each hold whole operation ranges of `lines`. A program that cannot
/// be cut there is one stretch.
pub fn split_by_operation(
    source: &str,
    config: &MachineConfig,
    lines: &[OperationLines],
) -> Vec<StretchInput> {
    let text: Vec<&str> = chipwise_gcode::linuxcnc::source_lines(source).collect();
    let whole = || {
        vec![StretchInput {
            text: source.to_owned(),
            line_offset: 0,
            config: config.clone(),
            lines: lines.to_vec(),
            first_op: 0,
            last: true,
        }]
    };
    let mut starts: Vec<usize> = numbered_comment_operations(source)
        .into_iter()
        .map(|(_, _, range)| range.first)
        .skip(1)
        .collect();
    starts.dedup();
    if starts.is_empty() || !stretches_allowed(source, config) {
        return whole();
    }
    let mut bounds = vec![1];
    bounds.extend(starts);
    bounds.push(text.len() + 1);
    let mut stretches = Vec::with_capacity(bounds.len() - 1);
    for (index, pair) in bounds.windows(2).enumerate() {
        let [first, end] = [pair[0], pair[1]];
        let offset = first - 1;
        let inside = |line: usize| first <= line && line < end;
        let ranges: Vec<_> = lines.iter().filter(|range| inside(range.first)).collect();
        if ranges.iter().any(|range| !inside(range.last)) {
            return whole();
        }
        let first_op = ranges.iter().map(|range| range.op).min().unwrap_or(0);
        let mut shifted = config.clone();
        shifted.motion_intent = config.motion_intent.as_deref().map(|intent| {
            let limit = (end - 1).min(intent.len());
            intent[offset.min(limit)..limit].to_vec()
        });
        shifted.tool_change_xyz_by_line = config
            .tool_change_xyz_by_line
            .iter()
            .filter(|(line, _)| inside(**line))
            .map(|(line, xyz)| (line - offset, *xyz))
            .collect();
        shifted.tool_change_retract_lines = config
            .tool_change_retract_lines
            .iter()
            .filter(|line| inside(**line))
            .map(|line| line - offset)
            .collect();
        // A stretch after the first starts at its operation's comment, whose
        // number is the operation's place in the program. The comment does
        // not reach the controller, so the stretch is read without the
        // number: a toolpath inserted before it leaves its text alone.
        let mut lines = text[offset..end - 1].to_vec();
        let unnumbered = (index > 0).then(|| unnumbered_comment(lines[0])).flatten();
        if let Some(comment) = &unnumbered {
            lines[0] = comment.as_str();
        }
        let mut body = lines.join("\n");
        body.push('\n');
        stretches.push(StretchInput {
            text: body,
            line_offset: offset,
            config: shifted,
            lines: ranges
                .into_iter()
                .map(|range| OperationLines {
                    first: range.first - offset,
                    last: range.last - offset,
                    op: range.op - first_op,
                    planned_feed: range.planned_feed,
                })
                .collect(),
            first_op,
            last: index + 2 == bounds.len(),
        });
    }
    stretches
}

/// An operation comment `(OP 12: Name)` without its number: `(OP: Name)`.
fn unnumbered_comment(line: &str) -> Option<String> {
    let rest = line.trim().strip_prefix("(OP ")?;
    let (number, name) = rest.split_once(':')?;
    number.trim().parse::<usize>().ok()?;
    Some(format!("(OP:{name}"))
}

/// Interpret one stretch as [interpret_with_kinematics] interprets it in
/// the whole program.
pub fn interpret_stretch(
    input: &StretchInput,
    machine: &dyn Kinematics,
    gauge_lengths: &BTreeMap<u32, f64>,
    entry: Option<&ControllerState>,
) -> Stretch {
    interpret_stretch_with_tcp_kinematics(
        &input.text,
        &input.config,
        entry,
        input.last,
        None,
        |point, angles, entering, tool| {
            let commanded = joints(point, angles);
            let gauge = gauge_length(gauge_lengths, tool);
            let transformed = if entering {
                machine.forward_with_gauge(commanded, gauge).tip
            } else {
                xyz(machine.joints_for_tip(point, commanded, gauge))
            };
            if transformed.into_iter().all(f64::is_finite) {
                Ok(transformed)
            } else {
                Err("TCP transition produced an invalid tip position".into())
            }
        },
        |tip, axis, angles, rotary_offsets, carriage_offsets, tool| {
            let gauge = gauge_length(gauge_lengths, tool);
            let near = machine.joints_for_tip(tip, joints(tip, angles), gauge);
            let solved = machine
                .inverse_with_machine_offsets(
                    Pose { tip, axis },
                    near,
                    gauge,
                    joints(carriage_offsets, rotary_offsets),
                )
                .map_err(|error| error.to_string())?;
            Ok([solved.best[3], solved.best[4], solved.best[5]])
        },
    )
}

/// Whether the first tool length change of `program` turns TCP on with it.
pub fn first_length_change_tcp(program: &InterpretedProgram, config: &MachineConfig) -> Option<bool> {
    program
        .events
        .iter()
        .find(|event| event.kind == EventKind::ToolLengthOffsetChange)
        .map(|event| length_change_turns_tcp_on(config, event))
}

/// Time and check one interpreted stretch from the decoder state `entry`.
/// `later_length_tcp` is [first_length_change_tcp] of the program after it.
#[allow(clippy::too_many_arguments)]
pub fn decode_stretch(
    program: &InterpretedProgram,
    input: &StretchInput,
    machine: &dyn Kinematics,
    gauge_lengths: &BTreeMap<u32, f64>,
    tool_change_seconds: Option<f64>,
    entry: &DecodeState,
    later_length_tcp: Option<bool>,
    canceled: &AtomicBool,
) -> Option<DecodedStretch> {
    let tool_change_seconds = tool_change_seconds.filter(|value| value.is_finite() && *value > 0.0);
    let mut output = empty_program(machine);
    let mut lines = input.lines.clone();
    lines.sort_by_key(|range| range.first);
    let mut state = *entry;
    let run = decode_segments(
        program,
        &input.config,
        machine,
        &lines,
        tool_change_seconds,
        gauge_lengths,
        &mut state,
        later_length_tcp,
        &mut output,
        canceled,
    )?;
    let rest = &program.events[run.next_event..];
    let pending_tool_changes = if run.broke {
        rest.iter()
            .filter(|event| event.kind == EventKind::ToolChange)
            .count()
    } else {
        // Events after the stretch's last move apply before the next
        // stretch's first, as they would in the whole program.
        for event in rest {
            state.event(event, &mut output.total, tool_change_seconds);
        }
        0
    };
    Some(DecodedStretch {
        moves: output.moves,
        tool_numbers: run.tool_numbers,
        findings: output.findings,
        total: output.total,
        feed_timing: output.timing == Timing::Feed,
        found_motion: run.found_motion,
        max_tip_feed_ratio: output.max_tip_feed_ratio,
        winding_turns_by_axis: output.winding_turns_by_axis,
        broke: run.broke,
        pending_tool_changes,
        exit: state,
    })
}

/// Decode `source` as [decode_with_tools] does, by the stretches of
/// [split_by_operation], taking stretches from `store` when it holds them.
/// The result is the same with or without a store. `None` when canceled.
#[allow(clippy::too_many_arguments)]
pub fn decode_by_operation(
    source: &str,
    config: &MachineConfig,
    machine: &dyn Kinematics,
    lines: &[OperationLines],
    tool_change_seconds: Option<f64>,
    gauge_lengths: &BTreeMap<u32, f64>,
    store: Option<&dyn StretchStore>,
    canceled: &AtomicBool,
) -> Option<MotionProgram> {
    decode_by_operation_with_stretches(
        source,
        config,
        machine,
        lines,
        tool_change_seconds,
        gauge_lengths,
        store,
        canceled,
    )
    .map(|(program, _)| program)
}

/// [decode_by_operation], with each decoded stretch and its place.
#[allow(clippy::too_many_arguments)]
pub fn decode_by_operation_with_stretches(
    source: &str,
    config: &MachineConfig,
    machine: &dyn Kinematics,
    lines: &[OperationLines],
    tool_change_seconds: Option<f64>,
    gauge_lengths: &BTreeMap<u32, f64>,
    store: Option<&dyn StretchStore>,
    canceled: &AtomicBool,
) -> Option<(MotionProgram, Vec<MotionStretch>)> {
    let lines = if lines.is_empty() {
        comment_operations(source)
            .into_iter()
            .map(|(_, range)| range)
            .collect()
    } else {
        lines.to_vec()
    };
    let inputs = split_by_operation(source, config, &lines);
    // The two state machines are individually serial. Timing a stretch
    // also reads the next tool length change, which may be several
    // stretches ahead. As soon as we see one, time the entire waiting
    // prefix while the interpreter goes on to the following stretch.
    let read = |input: &StretchInput, entry: Option<&ControllerState>| {
        let interpret = || interpret_stretch(input, machine, gauge_lengths, entry);
        match store {
            Some(store) => store.interpreted(input, entry, &interpret),
            None => Arc::new(interpret()),
        }
    };
    let mut state = DecodeState::default();
    let mut decoded = Vec::with_capacity(inputs.len());
    let mut stopped = false;
    let mut time = |waiting: &[(Arc<Stretch>, Option<ControllerState>)], later| {
        for (stretch, entry) in waiting {
            if stopped {
                break;
            }
            let input = &inputs[decoded.len()];
            let decode = || {
                decode_stretch(
                    &stretch.program,
                    input,
                    machine,
                    gauge_lengths,
                    tool_change_seconds,
                    &state,
                    later,
                    canceled,
                )
            };
            let part = match store {
                Some(store) => store.decoded(input, entry.as_ref(), &state, later, &decode),
                None => decode().map(|decoded| (Arc::new(decoded), None)),
            }?;
            state = part.0.exit;
            stopped = part.0.broke;
            decoded.push(part);
        }
        Some(())
    };

    let mut waiting = Vec::new();
    let mut interpreted = Vec::with_capacity(inputs.len());
    let mut entry = None;
    let mut next = None;
    for (index, input) in inputs.iter().enumerate() {
        if index > 0 && entry.is_none() {
            break;
        }
        let stretch = next.take().unwrap_or_else(|| read(input, entry.as_ref()));
        if !stretch.ended && stretch.exit.is_none() && !input.last {
            // Cutter compensation crosses this boundary. Discard any
            // partial clock and decode the program as a single stretch.
            return decode_by_operation_whole(
                source,
                config,
                machine,
                &lines,
                tool_change_seconds,
                gauge_lengths,
                store,
                canceled,
            );
        }
        let exit = stretch.exit.clone();
        if !waiting.is_empty()
            && let Some(tcp) = first_length_change_tcp(&stretch.program, &input.config)
        {
            if let Some((following, state)) = inputs.get(index + 1).zip(exit.as_ref()) {
                let (prefetched, timed) = rayon::join(
                    || read(following, Some(state)),
                    || time(&waiting, Some(tcp)),
                );
                timed?;
                next = Some(prefetched);
            } else {
                time(&waiting, Some(tcp))?;
            }
            waiting.clear();
        }
        waiting.push((stretch.clone(), entry));
        entry = exit;
        interpreted.push(stretch);
    }
    time(&waiting, None)?;
    join(
        &inputs,
        &interpreted,
        &decoded,
        &lines,
        machine,
        tool_change_seconds,
        canceled,
    )
}

/// [decode_by_operation] of a program that cannot be cut: one stretch.
#[allow(clippy::too_many_arguments)]
fn decode_by_operation_whole(
    source: &str,
    config: &MachineConfig,
    machine: &dyn Kinematics,
    lines: &[OperationLines],
    tool_change_seconds: Option<f64>,
    gauge_lengths: &BTreeMap<u32, f64>,
    store: Option<&dyn StretchStore>,
    canceled: &AtomicBool,
) -> Option<(MotionProgram, Vec<MotionStretch>)> {
    let input = StretchInput {
        text: source.to_owned(),
        line_offset: 0,
        config: config.clone(),
        lines: lines.to_vec(),
        first_op: 0,
        last: true,
    };
    let interpret = || interpret_stretch(&input, machine, gauge_lengths, None);
    let stretch = match store {
        Some(store) => store.interpreted(&input, None, &interpret),
        None => Arc::new(interpret()),
    };
    let state = DecodeState::default();
    let decode = || {
        decode_stretch(
            &stretch.program,
            &input,
            machine,
            gauge_lengths,
            tool_change_seconds,
            &state,
            None,
            canceled,
        )
    };
    let part = match store {
        Some(store) => store.decoded(&input, None, &state, None, &decode),
        None => decode().map(|decoded| (Arc::new(decoded), None)),
    }?;
    join(
        std::slice::from_ref(&input),
        std::slice::from_ref(&stretch),
        std::slice::from_ref(&part),
        lines,
        machine,
        tool_change_seconds,
        canceled,
    )
}

fn empty_program(machine: &dyn Kinematics) -> MotionProgram {
    MotionProgram {
        moves: Vec::new(),
        tools: Vec::new(),
        findings: Vec::new(),
        total: 0.0,
        timing: Timing::Trapezoid,
        max_tip_feed_ratio: 0.0,
        winding_turns_by_axis: unwound(rotary_joints(machine)),
    }
}

/// Number the stretches' moves, lines and operations in the program and
/// put them on one clock, then finish as [from_interpreted_with_tools]
/// does. `decoded` may stop before `interpreted` where decoding stopped.
fn join(
    inputs: &[StretchInput],
    interpreted: &[Arc<Stretch>],
    decoded: &[(Arc<DecodedStretch>, Option<[u8; 32]>)],
    lines: &[OperationLines],
    machine: &dyn Kinematics,
    tool_change_seconds: Option<f64>,
    canceled: &AtomicBool,
) -> Option<(MotionProgram, Vec<MotionStretch>)> {
    let mut stretches = Vec::with_capacity(decoded.len());
    let tool_change_seconds = tool_change_seconds.filter(|value| value.is_finite() && *value > 0.0);
    let mut output = empty_program(machine);
    let mut tool_numbers = Vec::new();
    let mut diagnostics: Vec<ReadbackFinding> = Vec::new();
    let mut found_motion = false;
    let mut pending_tool_changes = 0;
    for (index, (input, stretch)) in inputs.iter().zip(interpreted).enumerate() {
        let line = |line: usize| line + input.line_offset;
        diagnostics.extend(stretch.program.diagnostics.iter().map(|finding| {
            let mut finding = finding.clone();
            finding.line = finding.line.map(line);
            finding
        }));
        let Some((part, key)) = decoded.get(index) else {
            pending_tool_changes += stretch
                .program
                .events
                .iter()
                .filter(|event| event.kind == EventKind::ToolChange)
                .count();
            continue;
        };
        let offset = output.total;
        stretches.push(MotionStretch {
            decoded: Arc::clone(part),
            key: *key,
            offset,
            line_offset: input.line_offset,
            first_op: input.first_op,
        });
        let op = |op: Option<usize>| op.map(|op| op + input.first_op);

        output.moves.extend(part.moves.iter().map(|motion| {
            let mut motion = *motion;
            motion.t0 += offset;
            motion.t1 += offset;
            motion.line = line(motion.line);
            motion.op = op(motion.op);
            motion
        }));
        output.findings.extend(part.findings.iter().map(|finding| {
            let mut finding = finding.clone();
            finding.t += offset;
            finding.line = finding.line.map(line);
            finding.op = op(finding.op);
            finding
        }));
        tool_numbers.extend_from_slice(&part.tool_numbers);
        output.total = offset + part.total;
        if part.feed_timing {
            output.timing = Timing::Feed;
        }
        found_motion |= part.found_motion;
        output.max_tip_feed_ratio = output.max_tip_feed_ratio.max(part.max_tip_feed_ratio);
        for (axis, turns) in &part.winding_turns_by_axis {
            let maximum = output.winding_turns_by_axis.entry(axis).or_default();
            *maximum = maximum.max(*turns);
        }
        pending_tool_changes += part.pending_tool_changes;
    }
    if !found_motion {
        output.timing = Timing::Feed;
    }
    output.total += pending_tool_changes as f64 * tool_change_seconds.unwrap_or(0.0);
    let mut lines = lines.to_vec();
    lines.sort_by_key(|range| range.first);
    finish(&mut output, tool_numbers, &diagnostics, &lines);
    (!canceled.load(Ordering::Relaxed)).then_some((output, stretches))
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, sync::Mutex};

    use chipwise_kinematics::{IDENTITY, Joint, Xyz};

    use super::*;

    /// Three operations: a blended run whose blend carries over the cut
    /// into the second, an arc and a dwell, and a tool change.
    const PROGRAM: &str = "(PROGRAM O1001)
G21 G90 G94 G17 G40 G80 G61
G54
(OP 1: Face)
T1 M6
S8000 M3
G0 X0 Y0 Z5
G1 Z-1 F300
G64 P0.01 Q0
G1 X10
G1 X20 Y5
G1 X30 F300
G61
(OP 2: Pocket)
S5000 M3
G0 Z5
G0 X5 Y5
G1 Z-2 F200
G2 X15 Y5 I5 J0
G4 P0.5
G0 Z5
(OP 3: Drill)
T2 M6
S6000 M3
G0 X0 Y0 Z5
G1 Z-3 F100
G0 Z5
M5 M9
M2
";

    fn machine() -> Xyz {
        let joints = [JointName::X, JointName::Y, JointName::Z].map(|name| Joint {
            max_velocity: Some(40.0),
            max_acceleration: Some(400.0),
            ..Joint::new(name)
        });
        Xyz::with_joints(IDENTITY, joints).unwrap()
    }

    /// Stretches by the content of their inputs, with the counts of
    /// stretches taken from the store and decoded.
    #[derive(Default)]
    struct Table {
        interpreted: Mutex<HashMap<Vec<u8>, Arc<Stretch>>>,
        decoded: Mutex<HashMap<Vec<u8>, Arc<DecodedStretch>>>,
        counts: Mutex<[usize; 2]>,
    }

    impl StretchStore for Table {
        fn interpreted(
            &self,
            input: &StretchInput,
            entry: Option<&ControllerState>,
            interpret: &dyn Fn() -> Stretch,
        ) -> Arc<Stretch> {
            let key = serde_json::to_vec(&(input, entry)).unwrap();
            let mut known = self.interpreted.lock().unwrap();
            known
                .entry(key)
                .or_insert_with(|| Arc::new(interpret()))
                .clone()
        }

        fn decoded(
            &self,
            input: &StretchInput,
            entry: Option<&ControllerState>,
            state: &DecodeState,
            later_length_tcp: Option<bool>,
            decode: &dyn Fn() -> Option<DecodedStretch>,
        ) -> Option<(Arc<DecodedStretch>, Option<[u8; 32]>)> {
            let key = serde_json::to_vec(&(input, entry, state, later_length_tcp)).unwrap();
            let known = self.decoded.lock().unwrap().get(&key).cloned();
            let mut counts = self.counts.lock().unwrap();
            if let Some(known) = known {
                counts[0] += 1;
                return Some((known, None));
            }
            counts[1] += 1;
            let fresh = Arc::new(decode()?);
            self.decoded.lock().unwrap().insert(key, fresh.clone());
            Some((fresh, None))

        }
    }

    fn by_operation(source: &str, store: Option<&Table>) -> MotionProgram {
        decode_by_operation(
            source,
            &MachineConfig::default(),
            &machine(),
            &[],
            Some(2.0),
            &BTreeMap::new(),
            store.map(|store| store as &dyn StretchStore),
            &AtomicBool::new(false),
        )
        .unwrap()
    }

    /// Everything of a move but the clock.
    fn shape(motion: &JointMove) -> String {
        format!(
            "{:?} {:?} {:?} {:?} {:?} {:?} {} {:?} {:?} {:?} {}",
            motion.kind,
            motion.interp,
            motion.from,
            motion.to,
            motion.feed,
            motion.spindle_rpm,
            motion.line,
            motion.op,
            motion.tool,
            motion.semantic,
            motion.blend_mm,
        )
    }

    #[test]
    fn replay_intent_follows_physical_lines_across_operations() {
        let source = "(OP 1: One)\nG0 Z2\n(OP 2: Two)\nG1 X4 F100 (CAM move: cut)\nM2\n";
        let config = MachineConfig {
            motion_intent: Some(vec![
                None,
                Some(MoveSemantic::Rapid),
                None,
                Some(MoveSemantic::Link),
                None,
            ]),
            ..Default::default()
        };
        let inputs = split_by_operation(source, &config, &[]);
        assert_eq!(inputs.len(), 2);
        assert_eq!(
            inputs[1].config.motion_intent.as_deref().unwrap(),
            &[None, Some(MoveSemantic::Link), None]
        );
        let program = decode_by_operation(
            source,
            &config,
            &machine(),
            &[],
            None,
            &BTreeMap::new(),
            None,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(program.moves[1].semantic, Some(MoveSemantic::Link));
        assert!(program.moves[1].is_non_cutting());
        assert_eq!(
            by_operation(source, None).moves[1].semantic,
            Some(MoveSemantic::Cut)
        );
    }

    #[test]
    fn a_program_decoded_by_operation_has_the_moves_of_the_whole() {
        let whole = decode(PROGRAM, &MachineConfig::default(), &machine(), &[], Some(2.0));
        let cut = by_operation(PROGRAM, None);
        let lines: Vec<_> = comment_operations(PROGRAM)
            .into_iter()
            .map(|(_, range)| range)
            .collect();
        assert_eq!(
            split_by_operation(PROGRAM, &MachineConfig::default(), &lines).len(),
            3
        );
        assert!(whole.moves.len() > 10);
        assert_eq!(whole.moves.len(), cut.moves.len());
        // The blend of the first operation's run is still in force on the
        // second operation's first move.
        let second = whole.moves.iter().find(|m| m.op == Some(1)).unwrap();
        assert!(second.blend_mm > 0.0);
        for (a, b) in whole.moves.iter().zip(&cut.moves) {
            assert_eq!(shape(a), shape(b));
            assert!((a.t0 - b.t0).abs() <= 1e-9 && (a.t1 - b.t1).abs() <= 1e-9);
        }
        assert_eq!(whole.tools, cut.tools);
        assert_eq!(whole.timing, cut.timing);
        assert!((whole.total - cut.total).abs() <= 1e-9);
        let findings = |program: &MotionProgram| -> Vec<_> {
            program
                .findings
                .iter()
                .map(|f| (f.code.clone(), f.line, f.op))
                .collect()
        };
        assert_eq!(findings(&whole), findings(&cut));
    }

    #[test]
    fn a_length_change_times_all_waiting_operations_before_the_next_stretch() {
        let source = PROGRAM.replace(
            "(OP 2: Pocket)",
            "(OP 2: Pause)\nG4 P0.1\n(OP 3: Pocket)\nG43 H1",
        ).replace("(OP 3: Drill)", "(OP 4: Drill)");
        let whole = decode(&source, &MachineConfig::default(), &machine(), &[], Some(2.0));
        let table = Table::default();
        for threads in [1, 4] {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
            let timed = pool.install(|| by_operation(&source, Some(&table)));
            assert_eq!(whole.moves.len(), timed.moves.len());
            for (a, b) in whole.moves.iter().zip(&timed.moves) {
                assert_eq!(shape(a), shape(b));
                assert!((a.t0 - b.t0).abs() <= 1e-9 && (a.t1 - b.t1).abs() <= 1e-9);
            }
            assert!((whole.total - timed.total).abs() <= 1e-9);
        }
        assert_eq!(*table.counts.lock().unwrap(), [4, 4]);
        assert!(table.interpreted.lock().unwrap().values().any(|stretch|
            first_length_change_tcp(&stretch.program, &MachineConfig::default()).is_some()
        ));
    }

    #[test]
    fn operations_after_an_edit_that_leaves_the_controller_state_are_reused() {
        let table = Table::default();
        let run = |source: &str| {
            let before = *table.counts.lock().unwrap();
            let reused = by_operation(source, Some(&table));
            let fresh = by_operation(source, None);
            let all = |program: &MotionProgram| -> Vec<_> {
                program
                    .moves
                    .iter()
                    .map(|m| format!("{} {:?} {:?}", shape(m), m.t0, m.t1))
                    .chain(program.findings.iter().map(|f| format!("{f:?}")))
                    .chain([format!("{:?} {:?}", program.total, program.tools)])
                    .collect()
            };
            assert_eq!(all(&reused), all(&fresh));
            let after = *table.counts.lock().unwrap();
            [after[0] - before[0], after[1] - before[1]]
        };
        assert_eq!(run(PROGRAM), [0, 3]);
        assert_eq!(run(PROGRAM), [3, 0]);
        // A slower plunge in the first operation, which ends on its own feed.
        let slower = PROGRAM.replace("G1 Z-1 F300", "G1 Z-1 F150");
        assert_eq!(run(&slower), [2, 1]);
        // A slower spindle is in force when the second operation starts.
        let respun = slower.replace("S8000", "S7000");
        assert_eq!(run(&respun), [1, 2]);
        // An operation inserted before the drilling renumbers its comment;
        // the drilling is entered as before and keeps its stretch.
        let inserted = respun.replace(
            "(OP 3: Drill)",
            "(OP 3: Pause)\nG4 P0.1\n(OP 4: Drill)",
        );
        assert_eq!(run(&inserted), [3, 1]);
    }

    #[test]
    fn each_decoding_reports_the_largest_machine_winding_of_what_it_holds() {
        use crate::motion::tests::{offset_rotary, table_rotaries};
        // No A. C winds two machine turns through its -100° offset in the
        // first operation and B one and a half in the second.
        let machine = table_rotaries(&["B", "C"]);
        let config = MachineConfig {
            rotary_b: offset_rotary(0.),
            rotary_c: offset_rotary(-100.),
            ..MachineConfig::default()
        };
        let source = "G21 G90 G94\n(OP 1: Wind)\nG1 C-620 F3600\nG1 C0\n\
                      (OP 2: Tilt)\nG1 B540\nM2\n";
        let whole = decode(source, &config, machine.as_ref(), &[], None);
        let table = Table::default();
        let joined = |store: Option<&Table>| {
            decode_by_operation_with_stretches(
                source,
                &config,
                machine.as_ref(),
                &[],
                None,
                &BTreeMap::new(),
                store.map(|store| store as &dyn StretchStore),
                &AtomicBool::new(false),
            )
            .unwrap()
        };
        let fresh = joined(None);
        let stored = joined(Some(&table));
        let reused = joined(Some(&table));
        assert_eq!(*table.counts.lock().unwrap(), [2, 2]);
        let mut summaries = vec![("whole", whole.winding_turns())];
        let mut expected = vec![("whole", 2.)];
        assert!(whole.findings.is_empty(), "{:?}", whole.findings);
        assert_eq!(
            whole.winding_turns_by_axis,
            BTreeMap::from([("b", 1.5), ("c", 2.)])
        );
        for (name, (program, stretches)) in
            [("fresh", &fresh), ("stored", &stored), ("reused", &reused)]
        {
            assert_eq!(
                program.winding_turns_by_axis, whole.winding_turns_by_axis,
                "{name}"
            );
            // Each stretch alone holds only its own moves: the second
            // starts with C back at its -100° machine angle.
            let [wind, tilt] = stretches.as_slice() else {
                panic!("{name}: expected two stretches")
            };
            let [wind, tilt] = [wind, tilt].map(|stretch| stretch.local(program));
            assert_eq!(
                wind.winding_turns_by_axis,
                BTreeMap::from([("b", 0.), ("c", 2.)])
            );
            assert_eq!(
                tilt.winding_turns_by_axis,
                BTreeMap::from([("b", 1.5), ("c", 100. / 360.)])
            );
            summaries.extend([
                (name, program.winding_turns()),
                (name, wind.winding_turns()),
                (name, tilt.winding_turns()),
            ]);
            expected.extend([(name, 2.), (name, 2.), (name, 1.5)]);
        }
        assert_eq!(summaries, expected);
    }
}
