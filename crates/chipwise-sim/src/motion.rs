//! Replay and construct timed joint-space or part-attached TCP moves.

use std::{
    collections::{BTreeMap, BTreeSet},
    f64::consts::TAU,
    fmt,
    sync::atomic::{AtomicBool, Ordering},
};

pub use chipwise_gcode::contract::MoveSemantic;
use chipwise_gcode::contract::{
    Cubic, EventKind, Interpolation as ReadbackInterpolation, InterpretedProgram, MachineConfig,
    Plane, Severity, SpindleDirection,
};
pub use chipwise_kinematics::Joints;
use chipwise_kinematics::{JointName, Kinematics, Point, Pose, add, cross, norm, scale, sub};
use chipwise_kinematics::{
    TcpMotion,
    lower::timing::{ArcGeometry, PathBounds, Profile, Rates, TcpPath, TcpTrace},
};
use chipwise_tools::RotarySide;
use serde::Serialize;

const MAX_SAMPLES: usize = 1_048_576;
const CHORD_TOLERANCE: f64 = 0.01;
const ANGLE_TOLERANCE: f64 = 0.5_f64.to_radians();
const EPSILON: f64 = 1e-9;
const PER_REV_SPINDLE_UNKNOWN: &str = "feed_per_rev_missing_spindle";
static NEVER_CANCELED: AtomicBool = AtomicBool::new(false);

/// Workspace of the commanded XYZ coordinates. Rotaries are linear in
/// unwrapped work angles in either mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[repr(u8)]
pub enum Interpolation {
    #[default]
    Joint = 0,
    Tcp = 1,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum MoveKind {
    Rapid,
    Linear,
    Arc {
        center: Point,
        normal: Point,
        sweep: f64,
    },
    /// Cubic tip motion with the endpoint and control coordinates in the command frame.
    Spline(Cubic),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum Feed {
    /// In mm/min for a move with XYZ travel, or degrees/min for pure rotary motion.
    PerMin(f64),
    /// In mm/revolution for XYZ travel, or degrees/revolution for pure rotary motion.
    PerRev(f64),
    /// Raw LinuxCNC G93 F, expressed in inverse minutes.
    InverseTime(f64),
}

pub use chipwise_dexel::stock::MoveSource;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Timing {
    Trapezoid,
    Feed,
    /// Jerk-limited time with the selected controller's path mode.
    Controller,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct JointMove {
    pub kind: MoveKind,
    pub interp: Interpolation,
    pub from: Joints,
    pub to: Joints,
    /// Gauge point to tip at zero head angles, in millimeters.
    pub gauge_length: f64,
    /// Rapids have no programmed feed.
    pub feed: Option<Feed>,
    /// Active programmed spindle speed, used for per-revolution feed timing.
    pub spindle_rpm: Option<f64>,
    /// Index into the program's tool table.
    pub tool: Option<usize>,
    /// Index into the program's operation table.
    pub op: Option<usize>,
    pub source: Option<MoveSource>,
    pub semantic: Option<MoveSemantic>,
    /// True on a G41/G42 run including the transition onto and off it,
    /// or on motion marked for compensation by the producer.
    /// The coordinates already include the modeled correction. This flag
    /// prevents a zero-gap return from assuming identical compensation.
    pub controller_compensated: bool,
    /// Declared chip-clearing peck sequence. This selects the rapid
    /// re-entry policy only. The complete return must still be proved.
    pub chip_clearance: bool,
    /// Cartesian displacement from nominal motion allowed by path blending.
    pub blend_mm: f64,
    pub line: usize,
    pub t0: f64,
    pub t1: f64,
    #[serde(serialize_with = "serialize_clock")]
    profile: Profile,
}

// The private progress law participates in exact motion identities. Equal
// durations do not imply equal positions between the command endpoints.
fn serialize_clock<S: serde::Serializer>(
    profile: &Profile,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match *profile {
        Profile::Linear { duration } => (0u8, duration).serialize(serializer),
        Profile::Trapezoid {
            acceleration,
            ramp_fraction,
            peak_speed,
            duration,
        } => (1u8, acceleration, ramp_fraction, peak_speed, duration).serialize(serializer),
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub f: f64,
    pub time: f64,
    pub pose: Pose,
}

#[derive(Clone, Copy, Debug)]
pub struct OperationLines {
    /// Inclusive one-based physical line range.
    pub first: usize,
    pub last: usize,
    /// Index in the caller's operation table. For standalone G-code, use the
    /// order returned by `comment_operations`.
    pub op: usize,
    pub planned_feed: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct MotionFinding {
    pub code: String,
    pub message: String,
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<MoveSource>,
    pub op: Option<usize>,
    pub t: f64,
    pub location: Option<Point>,
    pub severity: Severity,
}

#[derive(Clone, Debug)]
pub struct MotionProgram {
    pub moves: Vec<JointMove>,
    /// Controller tool numbers indexed by `JointMove::tool`. Decoding orders
    /// the used numbers in ascending order.
    pub tools: Vec<u32>,
    pub findings: Vec<MotionFinding>,
    pub total: f64,
    pub timing: Timing,
    pub max_tip_feed_ratio: f64,
    /// Largest absolute unwrapped machine angle for each rotary, in revolutions.
    pub winding_turns_by_axis: BTreeMap<&'static str, f64>,
}

impl MotionProgram {
    /// Largest absolute unwrapped machine angle over every rotary, in
    /// revolutions, or zero without one.
    pub fn winding_turns(&self) -> f64 {
        self.winding_turns_by_axis
            .values()
            .fold(0.0, |max, &turns| max.max(turns))
    }

    /// Raise the winding of each of `rotaries` to cover a move between
    /// machine joints. Machine rotary angles are affine in progress in joint
    /// and TCP moves alike, so the endpoints hold the largest.
    pub fn record_winding(
        &mut self,
        rotaries: impl IntoIterator<Item = JointName>,
        from: &Joints,
        to: &Joints,
    ) {
        for name in rotaries.into_iter().filter(|name| name.is_rotary()) {
            let i = name.index();
            let turns = from[i].abs().max(to[i].abs()) / 360.0;
            let maximum = self.winding_turns_by_axis.entry(name.as_str()).or_default();
            *maximum = maximum.max(turns);
        }
    }

    /// Prefer the first executed occurrence of this physical line. If no
    /// motion occurs there, find the nearest following line in the source.
    pub fn move_at_line(&self, line: usize) -> Option<&JointMove> {
        let mut following: Option<&JointMove> = None;
        for motion in &self.moves {
            if motion.line == line {
                return Some(motion);
            }
            if motion.line > line && following.is_none_or(|next| motion.line < next.line) {
                following = Some(motion);
            }
        }
        following
    }

    pub fn time_at_line(&self, line: usize) -> f64 {
        self.move_at_line(line)
            .map_or(self.total, |motion| motion.t0)
    }
}

/// The rotary joints of `machine`.
fn rotary_joints(machine: &dyn Kinematics) -> impl Iterator<Item = JointName> + '_ {
    machine
        .joints()
        .iter()
        .map(|joint| joint.name)
        .filter(|name| name.is_rotary())
}

/// Each of `rotaries` with no winding, as a program reports them before any
/// move. A machine without rotaries reports none.
pub fn unwound(rotaries: impl IntoIterator<Item = JointName>) -> BTreeMap<&'static str, f64> {
    rotaries
        .into_iter()
        .filter(|name| name.is_rotary())
        .map(|name| (name.as_str(), 0.0))
        .collect()
}

pub fn decode(
    source: &str,
    config: &MachineConfig,
    machine: &dyn Kinematics,
    lines: &[OperationLines],
    tool_change_seconds: Option<f64>,
) -> MotionProgram {
    decode_with_tools(
        source,
        config,
        machine,
        lines,
        tool_change_seconds,
        &BTreeMap::new(),
    )
}

pub fn decode_with_tools(
    source: &str,
    config: &MachineConfig,
    machine: &dyn Kinematics,
    lines: &[OperationLines],
    tool_change_seconds: Option<f64>,
    gauge_lengths: &BTreeMap<u32, f64>,
) -> MotionProgram {
    let program = interpret_with_kinematics(source, config, machine, gauge_lengths);
    if lines.is_empty() {
        let comment_lines = comment_operations(source);
        let lines: Vec<_> = comment_lines.into_iter().map(|(_, range)| range).collect();
        from_interpreted_with_tools(
            &program,
            config,
            machine,
            &lines,
            tool_change_seconds,
            gauge_lengths,
        )
    } else {
        from_interpreted_with_tools(
            &program,
            config,
            machine,
            lines,
            tool_change_seconds,
            gauge_lengths,
        )
    }
}

/// Preserve the physical tool pose when a modal TCP change switches frames.
pub fn interpret_with_kinematics(
    source: &str,
    config: &MachineConfig,
    machine: &dyn Kinematics,
    gauge_lengths: &BTreeMap<u32, f64>,
) -> InterpretedProgram {
    chipwise_gcode::linuxcnc::interpret_with_tcp_kinematics(
        source,
        config,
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

fn gauge_length(gauge_lengths: &BTreeMap<u32, f64>, number: Option<u32>) -> f64 {
    number
        .and_then(|number| gauge_lengths.get(&number).copied())
        .filter(|length| length.is_finite() && *length >= 0.0)
        .unwrap_or_default()
}

/// Build the standalone operation table from LinuxCNC post comments
/// `(OP 1: Name)` or `(OP 1)`. Indices follow source order.
/// Native post callers can supply exact physical move ranges instead.
pub fn comment_operations(source: &str) -> Vec<(String, OperationLines)> {
    numbered_comment_operations(source)
        .into_iter()
        .map(|(_, name, lines)| (name.to_owned(), lines))
        .collect()
}

/// Read the printed operation numbers as well as the replay indices, which
/// always follow physical comment order.
pub fn numbered_comment_operations(source: &str) -> Vec<(usize, &str, OperationLines)> {
    let mut operations: Vec<(usize, &str, OperationLines)> = Vec::new();
    let mut line_count = 0;
    for (index, line) in chipwise_gcode::linuxcnc::source_lines(source).enumerate() {
        line_count = index + 1;
        let Some(comment) = line
            .trim()
            .strip_prefix('(')
            .and_then(|line| line.strip_suffix(')'))
        else {
            continue;
        };
        let Some(label) = comment.strip_prefix("OP ") else {
            continue;
        };
        let (number, name) = label.split_once(':').unwrap_or((label, label));
        let Ok(number) = number.trim().parse::<usize>() else {
            continue;
        };
        if let Some((_, _, previous)) = operations.last_mut() {
            previous.last = index;
        }
        operations.push((
            number,
            name.trim(),
            OperationLines {
                first: line_count,
                last: line_count,
                op: operations.len(),
                planned_feed: None,
            },
        ));
    }
    if let Some((_, _, previous)) = operations.last_mut() {
        previous.last = line_count;
    }
    operations
}

pub fn from_interpreted(
    program: &InterpretedProgram,
    config: &MachineConfig,
    machine: &dyn Kinematics,
    lines: &[OperationLines],
    tool_change_seconds: Option<f64>,
) -> MotionProgram {
    from_interpreted_with_tools(
        program,
        config,
        machine,
        lines,
        tool_change_seconds,
        &BTreeMap::new(),
    )
}

pub fn from_interpreted_with_tools(
    program: &InterpretedProgram,
    config: &MachineConfig,
    machine: &dyn Kinematics,
    lines: &[OperationLines],
    tool_change_seconds: Option<f64>,
    gauge_lengths: &BTreeMap<u32, f64>,
) -> MotionProgram {
    from_interpreted_with_tools_until(
        program,
        config,
        machine,
        lines,
        tool_change_seconds,
        gauge_lengths,
        &NEVER_CANCELED,
    )
    .expect("uncanceled motion decoding")
}

/// Build the trajectory, returning `None` if the current simulation is superseded.
pub fn from_interpreted_with_tools_until(
    program: &InterpretedProgram,
    config: &MachineConfig,
    machine: &dyn Kinematics,
    lines: &[OperationLines],
    tool_change_seconds: Option<f64>,
    gauge_lengths: &BTreeMap<u32, f64>,
    canceled: &AtomicBool,
) -> Option<MotionProgram> {
    let mut output = MotionProgram {
        moves: Vec::with_capacity(program.segments.len()),
        tools: Vec::new(),
        findings: Vec::new(),
        total: 0.0,
        timing: Timing::Trapezoid,
        max_tip_feed_ratio: 0.0,
        winding_turns_by_axis: unwound(rotary_joints(machine)),
    };
    let mut lines = lines.to_vec();
    // Some controller cycles lower multiple CAM moves into the same source block.
    // Preserve source ordering when ranges coincide.
    lines.sort_by_key(|range| range.first);
    let tool_change_seconds = tool_change_seconds.filter(|value| value.is_finite() && *value > 0.0);
    let mut state = DecodeState::default();
    let SegmentRun {
        found_motion,
        next_event,
        tool_numbers,
        ..
    } = decode_segments(
        program,
        config,
        machine,
        &lines,
        tool_change_seconds,
        gauge_lengths,
        &mut state,
        None,
        &mut output,
        canceled,
    )?;
    if !found_motion {
        output.timing = Timing::Feed;
    }
    let pending_tool_changes = program.events[next_event..]
        .iter()
        .filter(|event| event.kind == EventKind::ToolChange)
        .count();
    output.total += pending_tool_changes as f64 * tool_change_seconds.unwrap_or(0.0);
    finish(&mut output, tool_numbers, &program.diagnostics, &lines);
    (!canceled.load(Ordering::Relaxed)).then_some(output)
}

/// Number the tools used in ascending order and add the interpreter's
/// diagnostics, each at the time of the first move on or after its line.
fn finish(
    output: &mut MotionProgram,
    tool_numbers: Vec<Option<u32>>,
    diagnostics: &[chipwise_gcode::contract::Finding],
    lines: &[OperationLines],
) {
    output.tools = tool_numbers
        .iter()
        .flatten()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    for (motion, number) in output.moves.iter_mut().zip(tool_numbers) {
        motion.tool = number.and_then(|number| output.tools.binary_search(&number).ok());
    }
    let mut first_time_by_line = BTreeMap::new();
    if !diagnostics.is_empty() {
        for motion in &output.moves {
            first_time_by_line.entry(motion.line).or_insert(motion.t0);
        }
    }
    for finding in diagnostics {
        output.findings.push(MotionFinding {
            code: finding.code.clone(),
            message: finding.message.clone(),
            line: finding.line,
            source: None,
            op: finding
                .line
                .and_then(|line| operation_at(lines, line))
                .map(|range| range.op),
            t: finding.line.map_or(0.0, |line| {
                first_time_by_line
                    .range(line..)
                    .next()
                    .map_or(output.total, |(_, &time)| time)
            }),
            // The interpreter reports machine XYZ, which is not the part-frame location.
            location: None,
            severity: finding.severity,
        });
    }
}

/// Whether a tool length change turns TCP on with it. TCP G words are
/// kept in tenths: G43.4 is 434.
fn length_change_turns_tcp_on(
    config: &MachineConfig,
    event: &chipwise_gcode::contract::Event,
) -> bool {
    config.tcp.as_ref().is_some_and(|codes| {
        codes.on.iter().any(|&on| {
            let word = if on % 10 == 0 {
                format!("G{}", on / 10)
            } else {
                format!("G{}.{}", on / 10, on % 10)
            };
            event.code.as_deref() == Some(word.as_str())
        })
    })
}

/// What the decoder carries from one segment to the next besides the
/// clock: the path control in force, the blend the last move ended in,
/// and whether the last TCP move held a singular pose.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct DecodeState {
    blend_mm: f64,
    incoming_blend_mm: f64,
    naive_mm: f64,
    incoming_naive_mm: f64,
    singular: bool,
}

impl DecodeState {
    fn event(
        &mut self,
        event: &chipwise_gcode::contract::Event,
        total: &mut f64,
        tool_change_seconds: Option<f64>,
    ) {
        if event.kind == EventKind::ToolChange {
            *total += tool_change_seconds.unwrap_or(0.0);
            self.incoming_blend_mm = 0.0;
            self.incoming_naive_mm = 0.0;
        }
        if event.kind == EventKind::PathControl {
            self.blend_mm = event.blend_deviation_mm();
            self.naive_mm = event.naive_cam_tolerance_mm.unwrap_or_default();
        }
    }
}

/// What [decode_segments] leaves besides the moves in its output.
struct SegmentRun {
    found_motion: bool,
    /// Decoding stopped at a move it cannot replay.
    broke: bool,
    /// The first event not yet applied.
    next_event: usize,
    /// Controller tool numbers, by move.
    tool_numbers: Vec<Option<u32>>,
}

/// Time and check `program`'s segments into `output`, from `state`.
/// `later_length_tcp` says whether the first tool length change after
/// `program`, in a later stretch, also turns TCP on.
#[allow(clippy::too_many_arguments)]
fn decode_segments(
    program: &InterpretedProgram,
    config: &MachineConfig,
    machine: &dyn Kinematics,
    lines: &[OperationLines],
    tool_change_seconds: Option<f64>,
    gauge_lengths: &BTreeMap<u32, f64>,
    state: &mut DecodeState,
    later_length_tcp: Option<bool>,
    output: &mut MotionProgram,
    canceled: &AtomicBool,
) -> Option<SegmentRun> {
    // Where each length offset comes on, and whether TCP comes on with it.
    let length_changes: Vec<_> = program
        .events
        .iter()
        .filter(|event| event.kind == EventKind::ToolLengthOffsetChange)
        .map(|event| {
            (
                event.before_segment,
                length_change_turns_tcp_on(config, event),
            )
        })
        .collect();
    let mut found_motion = false;
    let mut broke = false;
    let mut next_event = 0;
    // Decoding falls back to a whole-program stretch when a compensated
    // run crosses a stretch boundary.
    let mut compensated = false;
    let mut exceeded_feed_by_op = BTreeSet::new();
    let mut tripped_limits = BTreeSet::new();
    let mut tool_numbers = Vec::with_capacity(program.segments.len());
    let mut missing_speed_lines: BTreeSet<_> = program
        .diagnostics
        .iter()
        .filter(|finding| finding.code == PER_REV_SPINDLE_UNKNOWN)
        .filter_map(|finding| finding.line)
        .collect();
    for (index, segment) in program.segments.iter().enumerate() {
        if canceled.load(Ordering::Relaxed) {
            return None;
        }
        while let Some(event) = program
            .events
            .get(next_event)
            .filter(|event| event.before_segment <= index)
        {
            next_event += 1;
            state.event(event, &mut output.total, tool_change_seconds);
        }
        if segment.is_dwell() {
            output.total += segment.dwell_seconds.unwrap_or(0.0);
            state.incoming_blend_mm = 0.0;
            state.incoming_naive_mm = 0.0;
            continue;
        }
        let bound = state.incoming_blend_mm.max(state.blend_mm);
        let naive_bound = state.incoming_naive_mm.max(state.naive_mm);
        state.incoming_blend_mm = state.blend_mm;
        state.incoming_naive_mm = state.naive_mm;
        let kind = if let Some(arc) = &segment.arc {
            MoveKind::Arc {
                center: arc.center_work,
                normal: match arc.plane {
                    Plane::Xy => [0.0, 0.0, 1.0],
                    Plane::Zx => [0.0, 1.0, 0.0],
                    Plane::Yz => [1.0, 0.0, 0.0],
                },
                sweep: arc.sweep_radians,
            }
        } else if let Some(spline) = &segment.spline {
            MoveKind::Spline(*spline)
        } else if segment.is_rapid() {
            MoveKind::Rapid
        } else {
            MoveKind::Linear
        };
        let line = segment.line;
        let operation = operation_at(&lines, line);
        let controller_compensated = compensated || segment.compensation.is_some();
        if let Some(change) = segment.compensation {
            compensated = change != chipwise_gcode::contract::CutterCompensation::Off;
        }
        let mut motion = JointMove {
            kind,
            interp: match segment.interpolation {
                ReadbackInterpolation::Joint => Interpolation::Joint,
                ReadbackInterpolation::Tcp => Interpolation::Tcp,
            },
            from: joints(segment.start_work, segment.start_rotary()),
            to: joints(segment.end_work, segment.end_rotary()),
            gauge_length: gauge_length(gauge_lengths, segment.tool),
            feed: segment
                .inverse_time
                .map(Feed::InverseTime)
                .or_else(|| segment.feed_per_rev.map(Feed::PerRev))
                .or_else(|| {
                    segment
                        .feed_deg_min
                        .or(segment.feed_mm_min)
                        .map(Feed::PerMin)
                }),
            spindle_rpm: (segment.spindle_direction != SpindleDirection::Off
                && segment.spindle_rpm.is_finite()
                && segment.spindle_rpm > 0.0)
                .then_some(segment.spindle_rpm),
            tool: None,
            op: operation.map(|operation| operation.op),
            source: None,
            semantic: segment.semantic,
            controller_compensated,
            chip_clearance: matches!(segment.cycle.as_deref(), Some("G73" | "G83")),
            blend_mm: bound,
            line,
            t0: output.total,
            t1: output.total,
            profile: Profile::Linear { duration: 0.0 },
        };
        // Joints name the tool's tip at zero head angles. With length
        // compensation off, the program's Z is the spindle's gauge line,
        // and the loaded tool's tip stands its gauge length below it: so it
        // is through the rotaries' turn a post writes between a tool change
        // and the length offset (#227). Where the length offset comes on
        // together with TCP (G43.4), the readback carries the point it
        // finds into TCP as the tip, and the post models the tool change's
        // arrival that way, so the moves before it are read the same way.
        // A program that turns no length offset on later names the tip
        // with Z throughout, as a hand-written one with no tool table
        // lengths does.
        let next_length = length_changes.partition_point(|(before, _)| *before <= index);
        let plain_offset_follows = match length_changes.get(next_length) {
            Some((_, tcp)) => !*tcp,
            None => later_length_tcp.is_some_and(|tcp| !tcp),
        };
        if motion.interp == Interpolation::Joint
            && plain_offset_follows
            && segment.tool.is_some()
            && segment.tool_length_offset.is_none()
            && motion.gauge_length > 0.0
        {
            let gauge = motion.gauge_length;
            motion.from[2] -= gauge;
            motion.to[2] -= gauge;
            match &mut motion.kind {
                MoveKind::Arc { center, .. } => center[2] -= gauge,
                MoveKind::Spline(curve) => {
                    for control in &mut curve.controls_work {
                        control[2] -= gauge;
                    }
                }
                MoveKind::Rapid | MoveKind::Linear => {}
            }
        }
        // With the physical and programmed rotary coordinates held, a
        // straight TCP block maps tip displacement to carriage displacement
        // by a rigid rotation. Thus the same bound widens the tip sweep and
        // each linear joint range below. A full turn can preserve the tool
        // direction, so compare actual angles including winding.
        let unsupported_tcp = motion.interp == Interpolation::Tcp
            && (!matches!(motion.kind, MoveKind::Linear)
                || segment.start_machine_rotary() != segment.end_machine_rotary()
                || naive_bound > 0.0);
        if bound > 0.0
            && (!bound.is_finite()
                || unsupported_tcp
                || motion.has_rotary_motion()
                || matches!(motion.kind, MoveKind::Spline(_))
                || (naive_bound > 0.0 && matches!(motion.kind, MoveKind::Arc { .. }))
                || segment.cycle.is_some())
        {
            output.findings.push(motion.finding(
                machine,
                0.0,
                "unbounded_blend",
                "Replay cannot bound the programmed blend for this motion.".into(),
                Severity::Error,
            ));
            broke = true;
            break;
        }
        if let Some(message) = motion.unsupported_rotary(machine) {
            output.findings.push(motion.finding(
                machine,
                0.0,
                "unsupported_rotary",
                message,
                Severity::Error,
            ));
            broke = true;
            break;
        }
        let mut machine_from = joints(segment.start_machine, segment.start_machine_rotary());
        let mut machine_to = joints(segment.end_machine, segment.end_machine_rotary());
        let trace = if motion.interp == Interpolation::Tcp {
            // The TCP readback retains commanded XYZ plus the work offset.
            // Restore the gauge/length offset when verifying physical travel.
            if let Some(length) = &segment.tool_length_offset {
                machine_from[2] += length.length_mm;
                machine_to[2] += length.length_mm;
            }
            match motion.tcp_trace(machine, machine_from, machine_to, canceled) {
                Some(trace) => Some(trace),
                None if canceled.load(Ordering::Relaxed) => return None,
                None => {
                    output.findings.push(motion.finding(machine, 0.0, "tcp_ik_budget",
                        "The TCP block exceeds the joint-path verification budget or has an invalid IK solution.".into(),
                        Severity::Error));
                    broke = true;
                    break;
                }
            }
        } else {
            None
        };
        let rates = motion.rates(config, machine, trace.as_ref());
        let (profile, implausible) = motion.timed_profile(&rates);
        if !profile.duration().is_finite() || !(output.total + profile.duration()).is_finite() {
            output.findings.push(motion.finding(
                machine,
                0.0,
                "timing_overflow",
                "The programmed move exceeds the supported timing range.".into(),
                Severity::Error,
            ));
            broke = true;
            break;
        }
        motion.profile = profile;
        motion.t1 = motion.t0 + profile.duration();
        if motion.missing_per_rev_speed() && missing_speed_lines.insert(line) {
            output.findings.push(motion.finding(
                machine,
                0.0,
                PER_REV_SPINDLE_UNKNOWN,
                "G95 timing requires an active spindle speed. Estimated this block using rapid joint rates.".into(),
                Severity::Warning,
            ));
        }
        if !rates.accel_known {
            output.timing = Timing::Feed;
        }
        if implausible {
            output.findings.push(motion.finding(
                machine,
                0.0,
                "inverse_time_unachievable",
                "The G93 duration is shorter than this move can achieve under the configured joint limits.".into(),
                Severity::Error,
            ));
        }
        if let Some(trace) = &trace {
            motion.check_tcp(machine, trace, &mut state.singular, &mut output.findings);
        } else {
            state.singular = false;
        }

        for joint in machine.joints() {
            let i = joint.name.index();
            if joint.name.is_rotary() {
                output.record_winding([joint.name], &machine_from, &machine_to);
            }
            if joint.min.is_none() && joint.max.is_none() {
                continue;
            }
            let (low, high) = trace.as_ref().map_or_else(
                || motion.joint_range(i, machine_from, machine_to),
                |trace| trace.ranges[i],
            );
            let margin = if joint.name.is_rotary() { 0.0 } else { bound };
            let low_f = joint
                .min
                .filter(|limit| low.0 - margin < limit - EPSILON)
                .map(|_| low.1);
            let high_f = joint
                .max
                .filter(|limit| high.0 + margin > limit + EPSILON)
                .map(|_| high.1);
            if let Some(f) = low_f.or(high_f)
                && tripped_limits.insert((line, i))
            {
                output.findings.push(motion.finding(
                    machine,
                    f,
                    "joint_limit",
                    format!(
                        "{} spans {:.4} to {:.4}, outside the configured joint travel.",
                        joint.name.as_str().to_ascii_uppercase(),
                        low.0 - margin,
                        high.0 + margin,
                    ),
                    Severity::Error,
                ));
            }
        }
        if let Some(planned) = operation.and_then(|operation| operation.planned_feed)
            && planned.is_finite()
            && planned > 0.0
            && motion.kind != MoveKind::Rapid
            && !motion.missing_per_rev_speed()
        {
            let ratio = motion.peak_tip_speed(machine) * 60.0 / planned;
            if ratio.is_finite() {
                output.max_tip_feed_ratio = output.max_tip_feed_ratio.max(ratio);
                if ratio > 1.05 && exceeded_feed_by_op.insert(motion.op) {
                    output.findings.push(motion.finding(
                        machine,
                        0.0,
                        "tip_feed",
                        format!(
                            "Peak part-frame tip feed reaches {:.1}% of the planned feed.",
                            100.0 * ratio
                        ),
                        Severity::Warning,
                    ));
                }
            }
        }
        output.total = motion.t1;
        output.moves.push(motion);
        tool_numbers.push(segment.tool);
        found_motion = true;
    }
    Some(SegmentRun {
        found_motion,
        broke,
        next_event,
        tool_numbers,
    })
}

fn operation_at(lines: &[OperationLines], line: usize) -> Option<OperationLines> {
    let ending = lines.partition_point(|range| range.first <= line);
    let latest = lines.get(ending.checked_sub(1)?)?;
    let first = lines.partition_point(|range| range.first < latest.first);
    lines[first..ending]
        .iter()
        .copied()
        .find(|range| range.last >= line)
}

fn joints([x, y, z]: Point, [a, b, c]: Point) -> Joints {
    [x, y, z, a, b, c]
}

#[derive(Clone, Copy, Debug)]
pub struct MotionError {
    pub line: usize,
}

fn resolved_span(
    (speed, curvature, angular_speed): (f64, f64, f64),
    extent: f64,
    width: f64,
    spacing: f64,
    chord_tolerance: f64,
) -> bool {
    (speed + extent * angular_speed) * width <= 0.5 * spacing
        && curvature * width * width <= 8.0 * chord_tolerance
        && angular_speed * width <= ANGLE_TOLERANCE
}

/// The actual axis and its shortest-arc interpolant have the same unit
/// endpoints. A serial product of rotary joints with angular rates whose
/// absolute sum is omega has axis second derivative bounded by omega².
/// The great-circle axis has the same bound. Compare both to their common
/// chord using the second-derivative remainder, then multiply the axis
/// error (a unit-sphere chord distance) by the layer's real reach.
fn layer_interpolation_error(
    (_, curvature, angular_speed): (f64, f64, f64),
    extent: f64,
    [start, end]: [f64; 2],
    endpoint_pad: [f64; 2],
) -> f64 {
    let width = end - start;
    (curvature + 2.0 * extent * angular_speed * angular_speed) * width * width / 8.0
        + if start == 0.0 { endpoint_pad[0] } else { 0.0 }
        + if end == 1.0 { endpoint_pad[1] } else { 0.0 }
}

impl fmt::Display for MotionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Line {} exceeds the sweep subdivision limit or has invalid sampling inputs",
            self.line
        )
    }
}

impl std::error::Error for MotionError {}

impl JointMove {
    /// Construct a joint-interpolated move for planning without a G-code program.
    pub fn new(kind: MoveKind, from: Joints, to: Joints, t0: f64, t1: f64) -> Self {
        Self {
            kind,
            interp: Interpolation::Joint,
            from,
            to,
            gauge_length: 0.0,
            feed: None,
            spindle_rpm: None,
            tool: None,
            op: None,
            source: None,
            semantic: None,
            controller_compensated: false,
            chip_clearance: false,
            blend_mm: 0.0,
            line: 0,
            t0,
            t1,
            profile: Profile::Linear { duration: t1 - t0 },
        }
    }

    /// Construct a move with part-frame tip endpoints and rotary commands.
    /// Arc centers and normals are expressed in the same part frame.
    pub fn new_tcp(kind: MoveKind, from: Joints, to: Joints, t0: f64, t1: f64) -> Self {
        Self {
            interp: Interpolation::Tcp,
            ..Self::new(kind, from, to, t0, t1)
        }
    }

    /// Interpolate the command vector. TCP XYZ are part-frame tip coordinates.
    pub fn joints_at(&self, f: f64) -> Joints {
        self.joints_at_with_arc(f, self.arc())
    }

    fn joints_at_with_arc(&self, f: f64, arc: Option<ArcGeometry>) -> Joints {
        if f <= 0.0 {
            return self.from;
        }
        if f >= 1.0 {
            return self.to;
        }
        let mut result = std::array::from_fn(|i| lerp(self.from[i], self.to[i], f));
        if let Some(arc) = arc {
            result[..3].copy_from_slice(&arc.point(f));
        } else if let MoveKind::Spline(curve) = self.kind {
            result[..3].copy_from_slice(&curve.point(f));
        }
        result
    }

    pub fn pose(&self, machine: &dyn Kinematics, f: f64) -> Pose {
        self.pose_at_with_arc(machine, f, self.arc())
    }

    /// Solve work-coordinate joints at the specified path fraction.
    pub fn physical_joints(&self, machine: &dyn Kinematics, f: f64) -> Joints {
        self.solve_joints(machine, self.joints_at(f))
    }

    fn solve_joints(&self, machine: &dyn Kinematics, programmed: Joints) -> Joints {
        match self.interp {
            Interpolation::Joint => programmed,
            Interpolation::Tcp => {
                machine.joints_for_tip(xyz(programmed), programmed, self.gauge_length)
            }
        }
    }

    fn pose_at_with_arc(&self, machine: &dyn Kinematics, f: f64, arc: Option<ArcGeometry>) -> Pose {
        let programmed = self.joints_at_with_arc(f, arc);
        let mut pose =
            machine.forward_with_gauge(self.solve_joints(machine, programmed), self.gauge_length);
        if self.interp == Interpolation::Tcp {
            pose.tip = xyz(programmed);
        }
        pose
    }

    /// Convert path progress to elapsed time through the joint-rate profile.
    pub fn time_at(&self, f: f64) -> f64 {
        if f <= 0.0 {
            self.t0
        } else if f >= 1.0 {
            self.t1
        } else {
            self.t0 + self.profile.time_at(f)
        }
    }

    pub fn has_rotary_motion(&self) -> bool {
        self.from[3..] != self.to[3..]
    }

    /// True axial rise established in the joint frame before transformation.
    /// The same fixed table and mount rotate both the spindle and the
    /// displacement. A head, TCP interpolation or any lateral change needs
    /// an independent proof. This result carries no travel permission.
    pub fn axial_machine_rise(&self, machine: &dyn Kinematics) -> Option<f64> {
        let rise = self.to[2] - self.from[2];
        (self.kind == MoveKind::Linear
            && self.interp == Interpolation::Joint
            && self.from[..2] == self.to[..2]
            && !self.has_rotary_motion()
            && rise.is_finite()
            && rise > 0.
            && self.supports_continuous_inspection(machine)
            && machine
                .rotary()
                .iter()
                .all(|axis| axis.moves == RotarySide::Table))
        .then_some(rise)
    }

    /// Explicit non-cutting semantics also apply to feed-rate links and retracts.
    pub fn is_non_cutting(&self) -> bool {
        self.kind == MoveKind::Rapid || self.semantic.is_some_and(MoveSemantic::is_non_cutting)
    }

    /// Mean rate along the commanded path over the timed move, in the feed's
    /// distance units per minute: the acceleration ramps and joint limits of
    /// the timing model bring it below the programmed feed.
    pub fn mean_feed(&self) -> f64 {
        let duration = self.t1 - self.t0;
        if duration > 0.0 {
            self.commanded_distance() * 60.0 / duration
        } else {
            0.0
        }
    }

    fn missing_per_rev_speed(&self) -> bool {
        matches!(self.feed, Some(Feed::PerRev(_))) && self.spindle_rpm.is_none()
    }

    fn per_min_feed(&self) -> Option<f64> {
        match self.feed {
            Some(Feed::PerMin(feed)) => Some(feed),
            Some(Feed::PerRev(feed)) => Some(feed * self.spindle_rpm?),
            Some(Feed::InverseTime(_)) | None => None,
        }
    }

    fn unsupported_rotary(&self, machine: &dyn Kinematics) -> Option<String> {
        for axis in [JointName::A, JointName::B, JointName::C] {
            let i = axis.index();
            if self.from[i] == self.to[i] && self.from[i] == 0.0 {
                continue;
            }
            let name = axis.as_str().to_ascii_uppercase();
            if !machine.joints().iter().any(|joint| joint.name == axis) {
                return Some(format!(
                    "The posted {name} move requires {name}-axis machine kinematics."
                ));
            }
        }
        None
    }

    /// Such a piece is a translation of the same tool solid in the part frame.
    pub fn is_constant_axis_linear(&self) -> bool {
        matches!(self.kind, MoveKind::Rapid | MoveKind::Linear) && !self.has_rotary_motion()
    }

    /// Upper bound on part-frame tip travel per unit path fraction, in mm.
    pub fn tip_speed_bound(&self, machine: &dyn Kinematics) -> f64 {
        self.motion_bounds(machine, self.arc(), self.table_rotation(machine), 0.0, 1.0)
            .0
    }

    pub fn samples(
        &self,
        machine: &dyn Kinematics,
        spacing: f64,
    ) -> Result<Vec<Sample>, MotionError> {
        self.samples_with_extent(machine, spacing, 0.0)
    }

    /// Sample with an explicit chord error allowance in millimeters.
    pub fn samples_with_chord_tolerance(
        &self,
        machine: &dyn Kinematics,
        spacing: f64,
        chord_tolerance: f64,
    ) -> Result<Vec<Sample>, MotionError> {
        self.sample_until(
            machine,
            spacing,
            0.0,
            chord_tolerance,
            MAX_SAMPLES,
            None,
            &NEVER_CANCELED,
        )
    }

    /// `extent` bounds the distance from the tool tip to any sampled point on
    /// the assembly. Including it bounds surface travel even on a rotary pivot.
    pub fn samples_with_extent(
        &self,
        machine: &dyn Kinematics,
        spacing: f64,
        extent: f64,
    ) -> Result<Vec<Sample>, MotionError> {
        self.samples_with_extent_until(machine, spacing, extent, &NEVER_CANCELED)
    }

    /// Subdivide the sweep with the given error bounds and cancellation flag.
    pub fn samples_with_extent_until(
        &self,
        machine: &dyn Kinematics,
        spacing: f64,
        extent: f64,
        canceled: &AtomicBool,
    ) -> Result<Vec<Sample>, MotionError> {
        self.samples_bounded_until(machine, spacing, extent, MAX_SAMPLES, canceled)
    }

    pub(crate) fn samples_bounded_until(
        &self,
        machine: &dyn Kinematics,
        spacing: f64,
        extent: f64,
        max_samples: usize,
        canceled: &AtomicBool,
    ) -> Result<Vec<Sample>, MotionError> {
        self.sample_until(
            machine,
            spacing,
            extent,
            CHORD_TOLERANCE,
            max_samples.min(MAX_SAMPLES),
            None,
            canceled,
        )
    }

    pub(crate) fn samples_for_replay(
        &self,
        machine: &dyn Kinematics,
        spacing: f64,
        extent: f64,
        interpolation_limit: f64,
        canceled: &AtomicBool,
    ) -> Result<Vec<Sample>, MotionError> {
        self.sample_until(
            machine,
            spacing,
            extent,
            CHORD_TOLERANCE,
            MAX_SAMPLES,
            Some(interpolation_limit),
            canceled,
        )
    }

    /// Whether the declared path can be bounded by the nominal rigid
    /// model. Check once per move, before subdividing the trajectory.
    pub fn supports_continuous_inspection(&self, machine: &dyn Kinematics) -> bool {
        machine.follows_rigid_chain()
            && self.unsupported_rotary(machine).is_none()
            && self.from.into_iter().chain(self.to).all(f64::is_finite)
            && self.gauge_length.is_finite()
            && self.gauge_length >= 0.
            && self.t0.is_finite()
            && self.t1.is_finite()
            && self.t0 <= self.t1
            && match self.kind {
                MoveKind::Rapid | MoveKind::Linear => true,
                MoveKind::Arc {
                    center,
                    normal,
                    sweep,
                } => {
                    center.into_iter().chain(normal).all(f64::is_finite)
                        && (norm(normal) - 1.).abs() < 1e-12
                        && sweep.is_finite()
                }
                MoveKind::Spline(curve) => curve
                    .controls_work
                    .into_iter()
                    .flatten()
                    .all(f64::is_finite),
            }
    }

    /// Bound the displacement of every point of a tool of this reach
    /// from a tip chord with its axis frozen at the start of the interval.
    /// A curved tip contributes its second derivative remainder and any
    /// endpoint mismatch. A rotating tool contributes at most its reach
    /// times the angular travel, capped by the diameter.
    pub fn inspection_chord_error(
        &self,
        machine: &dyn Kinematics,
        reach: f64,
        [start, end]: [f64; 2],
    ) -> Option<f64> {
        if !machine.follows_rigid_chain()
            || !(0. <= start && start <= end && end <= 1. && reach.is_finite() && reach >= 0.)
        {
            return None;
        }
        if start == end || self.is_constant_axis_linear() {
            return Some(0.);
        }
        let arc = self.arc();
        let (_, curvature, angular) =
            self.motion_bounds(machine, arc, self.table_rotation(machine), start, end);
        let width = end - start;
        let pad = self.endpoint_pad(arc);
        let error = curvature * width * width / 8.
            + reach * (angular * width).min(2.)
            + if start == 0. { pad[0] } else { 0. }
            + if end == 1. { pad[1] } else { 0. };
        (angular.is_finite() && error.is_finite() && error >= 0.).then_some(error)
    }

    /// Upper bound in radians on the change of orientation through this
    /// parameter range. Sum absolute unwrapped joint travel. A complete
    /// turn may have identical endpoint axes and still reach a fixture.
    pub fn inspection_rotation(
        &self,
        machine: &dyn Kinematics,
        [start, end]: [f64; 2],
    ) -> Option<f64> {
        if !machine.follows_rigid_chain() || !(0. <= start && start <= end && end <= 1.) {
            return None;
        }
        if start == end || !self.has_rotary_motion() {
            return Some(0.);
        }
        // Accumulate outward, including degree-to-radian conversion.
        let mut bound = 0.0;
        for axis in machine.rotary() {
            let i = JointName::parse(&axis.name)?.index();
            let distance = (self.to[i] - self.from[i]).abs().next_up();
            let radians = ((distance * axis.sign.abs()).next_up()
                * (std::f64::consts::PI / 180.).next_up())
            .next_up();
            bound = (bound + radians).next_up();
        }
        let result = (bound * (end - start).next_up()).next_up();
        result.is_finite().then_some(result)
    }

    /// Carry the rigid chain's interpolant error through the per-ray
    /// removal and contact bounds. Other maps use sampled poses.
    pub(crate) fn sampled_layer_error(
        &self,
        machine: &dyn Kinematics,
        extent: f64,
        [start, end]: [f64; 2],
    ) -> f64 {
        if !self.has_rotary_motion() || !machine.follows_rigid_chain() {
            return 0.0;
        }
        let arc = self.arc();
        let bounds = self.motion_bounds(machine, arc, self.table_rotation(machine), start, end);
        layer_interpolation_error(bounds, extent, [start, end], self.endpoint_pad(arc))
    }

    #[allow(clippy::too_many_arguments)]
    fn sample_until(
        &self,
        machine: &dyn Kinematics,
        spacing: f64,
        extent: f64,
        chord_tolerance: f64,
        max_samples: usize,
        interpolation_limit: Option<f64>,
        canceled: &AtomicBool,
    ) -> Result<Vec<Sample>, MotionError> {
        let error = MotionError { line: self.line };
        if !spacing.is_finite()
            || spacing <= 0.0
            || !extent.is_finite()
            || extent < 0.0
            || !chord_tolerance.is_finite()
            || chord_tolerance <= 0.0
            || canceled.load(Ordering::Relaxed)
        {
            return Err(error);
        }
        let arc = self.arc();
        let rotation = self.table_rotation(machine);
        let interpolation_limit = interpolation_limit
            .filter(|_| self.has_rotary_motion() && machine.follows_rigid_chain());
        let endpoint_pad = interpolation_limit.map_or([0.0; 2], |_| self.endpoint_pad(arc));
        if interpolation_limit.is_some_and(|limit| endpoint_pad.into_iter().any(|pad| pad >= limit))
        {
            return Err(error);
        }
        let mut output = Vec::new();
        let save = |output: &mut Vec<Sample>, f| {
            let pose = self.pose_at_with_arc(machine, f, arc);
            if !pose.tip.into_iter().chain(pose.axis).all(f64::is_finite) {
                return Err(error);
            }
            output.push(Sample {
                f,
                time: self.time_at(f),
                pose,
            });
            Ok(())
        };
        save(&mut output, 0.0)?;
        let mut intervals = vec![(0.0, 1.0)];
        while let Some((start, end)) = intervals.pop() {
            if canceled.load(Ordering::Relaxed) {
                return Err(error);
            }
            let (speed, curvature, angular_speed) =
                self.motion_bounds(machine, arc, rotation, start, end);
            if !speed.is_finite()
                || !curvature.is_finite()
                || !angular_speed.is_finite()
                || output.len() >= max_samples
            {
                return Err(error);
            }
            let span = end - start;
            // The chord deviation is bounded by M h²/8 where M bounds the
            // second derivative of the position over a parameter interval h.
            // Limiting angular travel also prevents aliasing an entire turn.
            let bounds = (speed, curvature, angular_speed);
            let interpolation_ready = interpolation_limit.is_none_or(|limit| {
                layer_interpolation_error(bounds, extent, [start, end], endpoint_pad) <= limit
            });
            if interpolation_ready && resolved_span(bounds, extent, span, spacing, chord_tolerance)
            {
                save(&mut output, end)?;
                continue;
            }
            let mid = start.midpoint(end);
            if mid == start || mid == end {
                return Err(error);
            }
            intervals.push((mid, end));
            intervals.push((start, mid));
        }
        Ok(output)
    }

    /// Traverse the ordinary sweep subdivision tree, pruning a branch only
    /// when its entire layer envelope misses the inspection grid. Retained
    /// spans otherwise have the same fractions and poses as unpruned subdivision
    /// unless the surface probe certifies a larger span from its chord error.
    pub(crate) fn inspection_spans_until(
        &self,
        machine: &dyn Kinematics,
        spacing: f64,
        extent: f64,
        bound_surface_error: bool,
        interpolation_limit: f64,
        nodes_left: &mut usize,
        move_nodes_left: &mut usize,
        canceled: &AtomicBool,
        mut misses: impl FnMut(Pose, f64) -> bool,
    ) -> Result<Vec<(Sample, Sample)>, MotionError> {
        let error = MotionError { line: self.line };
        if !spacing.is_finite() || spacing <= 0. || !extent.is_finite() || extent < 0. {
            return Err(error);
        }
        let arc = self.arc();
        let rotation = self.table_rotation(machine);
        let sample = |f| {
            let pose = self.pose_at_with_arc(machine, f, arc);
            if pose.tip.into_iter().chain(pose.axis).all(f64::is_finite) {
                Ok(Sample {
                    f,
                    time: self.time_at(f),
                    pose,
                })
            } else {
                Err(error)
            }
        };
        let mut output = Vec::new();
        let mut intervals = vec![(0., 1.)];
        let rigid = machine.follows_rigid_chain();
        let endpoint_pad = self.endpoint_pad(arc);
        while let Some((start, end)) = intervals.pop() {
            *nodes_left = nodes_left.checked_sub(1).ok_or(error)?;
            *move_nodes_left = move_nodes_left.checked_sub(1).ok_or(error)?;
            if canceled.load(Ordering::Relaxed) {
                return Err(error);
            }
            let bounds = self.motion_bounds(machine, arc, rotation, start, end);
            let (speed, curvature, angular_speed) = bounds;
            if !speed.is_finite() || !curvature.is_finite() || !angular_speed.is_finite() {
                return Err(error);
            }
            let width = end - start;
            let mid = start.midpoint(end);
            if rigid {
                // Every endpoint lies within half the tip travel from the
                // midpoint. The normalized average of two axes in a cap
                // smaller than a hemisphere stays in that cap too. For a
                // wider cone use the full diameter of the layer's reach.
                let angle = angular_speed * width * 0.5;
                let rotation = if angle < std::f64::consts::FRAC_PI_2 {
                    angle
                } else {
                    2.
                };
                let pad = speed * width * 0.5
                    + extent * rotation
                    + if start == 0. { endpoint_pad[0] } else { 0. }
                    + if end == 1. { endpoint_pad[1] } else { 0. };
                if misses(sample(mid)?.pose, pad) {
                    continue;
                }
            }
            let chord_ready = || {
                // The sweep translates the layer continuously, so the
                // translational displacement is free of error along the
                // chord. Bound the departure from its linear timing and
                // its fixed, normalized average tool axis separately.
                let tip_error = curvature * width * width / 8.
                    + if start == 0. { endpoint_pad[0] } else { 0. }
                    + if end == 1. { endpoint_pad[1] } else { 0. };
                let angular_travel = angular_speed * width;
                angular_travel <= ANGLE_TOLERANCE
                    && tip_error <= CHORD_TOLERANCE
                    && tip_error + extent * angular_travel <= 0.5 * spacing
            };
            let interpolation_ready = !rigid
                || !self.has_rotary_motion()
                || layer_interpolation_error(bounds, extent, [start, end], endpoint_pad)
                    <= interpolation_limit;
            if interpolation_ready
                && (resolved_span(bounds, extent, width, spacing, CHORD_TOLERANCE)
                    || (rigid && bound_surface_error && chord_ready()))
            {
                output.push((sample(start)?, sample(end)?));
                continue;
            }
            if mid == start || mid == end {
                return Err(error);
            }
            intervals.push((mid, end));
            intervals.push((start, mid));
        }
        Ok(output)
    }

    /// Curved block interiors follow the geometric interpolant, while the
    /// closed endpoints are the authored commands. Include any endpoint
    /// disagreement in bounds that use the authored positions.
    fn endpoint_pad(&self, arc: Option<ArcGeometry>) -> [f64; 2] {
        match (arc, self.kind) {
            (Some(arc), _) => [
                norm(sub(arc.point(0.), xyz(self.from))),
                norm(sub(arc.point(1.), xyz(self.to))),
            ],
            (_, MoveKind::Spline(curve)) => [
                norm(sub(curve.point(0.), xyz(self.from))),
                norm(sub(curve.point(1.), xyz(self.to))),
            ],
            _ => [0.; 2],
        }
    }

    fn arc(&self) -> Option<ArcGeometry> {
        let MoveKind::Arc {
            center,
            normal,
            sweep,
        } = self.kind
        else {
            return None;
        };
        Some(ArcGeometry::new(
            xyz(self.from),
            xyz(self.to),
            center,
            normal,
            sweep,
        ))
    }

    fn axis_span(&self, axis: &chipwise_tools::RotaryAxis) -> f64 {
        let Some(name) = JointName::parse(&axis.name) else {
            return 0.0;
        };
        let i = name.index();
        ((self.to[i] - self.from[i]) * axis.sign).to_radians().abs()
    }

    fn angular_span(&self, machine: &dyn Kinematics) -> f64 {
        machine
            .rotary()
            .iter()
            .map(|axis| self.axis_span(axis))
            .sum()
    }

    fn program_bounds(&self, arc: Option<ArcGeometry>, first: f64, last: f64) -> PathBounds {
        if let Some(arc) = arc {
            PathBounds {
                radius: norm(arc.center) + arc.radius_between(first, last) + arc.rise.abs() * last,
                speed: arc.speed_at(first).max(arc.speed_at(last)),
                curvature: arc.curvature_between(first, last),
            }
        } else if let MoveKind::Spline(curve) = self.kind {
            spline_bounds(curve, [0.0; 3])
        } else {
            let from = xyz(self.from);
            let delta = sub(xyz(self.to), from);
            PathBounds {
                radius: norm(add(from, scale(delta, first)))
                    .max(norm(add(from, scale(delta, last)))),
                speed: norm(delta),
                curvature: 0.0,
            }
        }
    }

    fn head_bounds(&self, machine: &dyn Kinematics) -> PathBounds {
        let mut head = PathBounds::default();
        for axis in machine
            .rotary()
            .iter()
            .filter(|axis| axis.moves == RotarySide::Head)
        {
            if head.radius == 0.0 {
                head.radius = self.gauge_length;
            }
            head.rotate_about(axis.center, self.axis_span(axis));
        }
        if head.radius > 0.0 {
            head.radius += self.gauge_length;
        }
        head
    }

    fn timing_path(&self) -> TcpPath {
        let motion = match self.kind {
            MoveKind::Rapid => TcpMotion::Rapid,
            MoveKind::Linear | MoveKind::Spline(_) => TcpMotion::Linear,
            MoveKind::Arc {
                center,
                normal,
                sweep,
            } => TcpMotion::Arc {
                center,
                normal,
                sweep,
            },
        };
        TcpPath::new(self.from, self.to, motion)
    }

    fn tcp_trace(
        &self,
        machine: &dyn Kinematics,
        machine_from: Joints,
        machine_to: Joints,
        canceled: &AtomicBool,
    ) -> Option<TcpTrace> {
        let path = self.timing_path();
        let offsets = [
            std::array::from_fn(|i| machine_from[i] - self.from[i]),
            std::array::from_fn(|i| machine_to[i] - self.to[i]),
        ];
        let canceled = || canceled.load(Ordering::Relaxed);
        if let MoveKind::Spline(curve) = self.kind {
            path.trace_with_tip_curve(
                machine,
                self.gauge_length,
                offsets,
                spline_bounds(curve, [0.0; 3]),
                |f| curve.point(f),
                canceled,
            )
        } else {
            path.trace(machine, self.gauge_length, offsets, canceled)
        }
    }

    fn check_tcp(
        &self,
        machine: &dyn Kinematics,
        trace: &TcpTrace,
        singular: &mut bool,
        findings: &mut Vec<MotionFinding>,
    ) {
        if let Some(f) = trace.first_singular
            && !*singular
        {
            findings.push(self.finding(machine, f, "tcp_singularity",
                "The tool axis approaches a rotary axis in TCP mode. Orientation loses an independent degree of freedom.".into(),
                Severity::Warning));
        }
        *singular = trace.ends_singular;
        let (fraction_rate, severity) = if let Some(Feed::InverseTime(feed)) = self.feed {
            (feed / 60.0, Severity::Error)
        } else if let Some(feed) = self.per_min_feed() {
            (feed / (60.0 * self.commanded_distance()), Severity::Warning)
        } else {
            return;
        };
        for warning in trace.velocity_warnings(machine, fraction_rate) {
            findings.push(self.finding(
                machine,
                warning.fraction,
                "tcp_joint_velocity",
                format!(
                    "TCP commands at least {:.4} {} on {}, above its {:.4} limit.",
                    warning.requested,
                    if warning.joint.is_rotary() {
                        "deg/s"
                    } else {
                        "mm/s"
                    },
                    warning.joint.as_str().to_ascii_uppercase(),
                    warning.limit
                ),
                severity,
            ));
        }
    }

    fn rates(
        &self,
        config: &MachineConfig,
        machine: &dyn Kinematics,
        tcp: Option<&TcpTrace>,
    ) -> Rates {
        let mut rates = Rates::default();
        let path = self.timing_path();
        let use_rapid_rates = self.kind == MoveKind::Rapid || self.missing_per_rev_speed();
        let mut fallback_xyz = false;
        for joint in machine.joints() {
            let i = joint.name.index();
            let (speed, curvature) = if let Some(trace) = tcp {
                (trace.speed[i], trace.curvature[i])
            } else if let MoveKind::Spline(curve) = self.kind
                && i < 3
            {
                let controls = curve.controls_work.map(|point| point[i]);
                let [a, b, c, d] = controls;
                let [u, v, w] = [b - a, c - b, d - c];
                (
                    3.0 * u.abs().max(v.abs()).max(w.abs()),
                    6.0 * (v - u).abs().max((w - v).abs()),
                )
            } else {
                path.joint_derivatives(joint.name)
            };
            if speed == 0.0 {
                continue;
            }
            rates.constrain(*joint, speed, curvature);
            if joint.max_velocity.is_none() && use_rapid_rates {
                fallback_xyz |= i < 3;
                if joint.name.is_rotary() {
                    let rapid = match joint.name {
                        JointName::A => config.rotary_a.as_ref(),
                        JointName::B => config.rotary_b.as_ref(),
                        JointName::C => config.rotary_c.as_ref(),
                        _ => None,
                    }
                    .map_or(360.0, |axis| axis.rapid_rate_deg_min);
                    rates.max_fraction_velocity =
                        rates.max_fraction_velocity.min(rapid / (60.0 * speed));
                }
            }
        }
        if fallback_xyz {
            let linear_span = tcp.map_or_else(
                || self.programmed_linear_span(),
                |trace| norm(std::array::from_fn(|i| trace.speed[i])),
            );
            if linear_span > 0.0 {
                rates.max_fraction_velocity = rates
                    .max_fraction_velocity
                    .min(config.rapid_rate_mm_min / (60.0 * linear_span));
            }
        }
        rates
    }

    fn timed_profile(&self, rates: &Rates) -> (Profile, bool) {
        // Cubic parameter progress is nonlinear in distance. Cap parameter
        // speed by an upper bound on the tip speed per unit of progress.
        let distance = match self.kind {
            MoveKind::Spline(curve) => spline_bounds(curve, [0.0; 3]).speed,
            _ => self.commanded_distance(),
        };
        let requested = self
            .per_min_feed()
            .map_or(f64::INFINITY, |feed| feed / (60.0 * distance));
        let mut profile = rates.profile(requested);
        if let Some(Feed::InverseTime(feed)) = self.feed {
            let requested = 60.0 / feed;
            let shortest = profile.duration();
            if requested < 0.99 * shortest || !requested.is_finite() || requested < 1e-6 {
                return (profile, true);
            }
            profile = profile.slow_to(requested);
        }
        (profile, false)
    }

    fn programmed_linear_span(&self) -> f64 {
        match self.kind {
            MoveKind::Spline(curve) => spline_bounds(curve, [0.0; 3]).speed,
            _ => self.arc().map_or_else(
                || norm(sub(xyz(self.to), xyz(self.from))),
                ArcGeometry::length,
            ),
        }
    }

    fn commanded_distance(&self) -> f64 {
        match self.kind {
            MoveKind::Spline(curve) => curve.length(),
            _ => self.timing_path().commanded_distance(),
        }
    }

    fn motion_bounds(
        &self,
        machine: &dyn Kinematics,
        arc: Option<ArcGeometry>,
        rotation: Option<(Point, Point)>,
        first: f64,
        last: f64,
    ) -> (f64, f64, f64) {
        let from = xyz(self.from);
        let to = xyz(self.to);
        let delta = sub(to, from);
        let spline = match self.kind {
            MoveKind::Spline(curve) => Some(curve),
            _ => None,
        };
        let (work_speed, work_curvature) = if let Some(curve) = spline {
            let bounds = spline_bounds(curve, [0.0; 3]);
            (bounds.speed, bounds.curvature)
        } else {
            arc.map_or_else(
                || (norm(delta), 0.0),
                |arc| {
                    (
                        arc.speed_at(first).max(arc.speed_at(last)),
                        arc.curvature_between(first, last),
                    )
                },
            )
        };
        let Some((omega, center)) = rotation else {
            let angular_speed = self.angular_span(machine);
            if self.interp == Interpolation::Tcp || angular_speed == 0.0 {
                return (work_speed, work_curvature, angular_speed);
            }
            let mut path = self.program_bounds(arc, first, last);
            let head = self.head_bounds(machine);
            path.add_offset(head);
            for axis in machine
                .rotary()
                .iter()
                .rev()
                .filter(|axis| axis.moves == RotarySide::Table)
            {
                path.rotate_about(axis.center, self.axis_span(axis));
            }
            return (path.speed, path.curvature, angular_speed);
        };
        let angular_speed = norm(omega);
        if let Some(arc) = arc {
            let radial = norm(sub(arc.center, center))
                + arc.radius_between(first, last)
                + arc.rise.abs() * last;
            return (
                work_speed + angular_speed * radial,
                work_curvature
                    + 2.0 * angular_speed * work_speed
                    + angular_speed * angular_speed * radial,
                angular_speed,
            );
        }
        if let Some(curve) = spline {
            let radial = spline_bounds(curve, center).radius;
            return (
                work_speed + angular_speed * radial,
                work_curvature
                    + 2.0 * angular_speed * work_speed
                    + angular_speed * angular_speed * radial,
                angular_speed,
            );
        }
        let first_tip = sub(add(from, scale(delta, first)), center);
        let last_tip = sub(add(from, scale(delta, last)), center);
        // The two derivatives inside the inverse rotation are affine on a
        // linear segment. Rotation preserves their norms.
        let velocity = |tip| norm(sub(delta, cross(omega, tip)));
        let curvature = |tip| {
            norm(sub(
                cross(omega, cross(omega, tip)),
                scale(cross(omega, delta), 2.0),
            ))
        };
        (
            velocity(first_tip).max(velocity(last_tip)),
            curvature(first_tip).max(curvature(last_tip)),
            angular_speed,
        )
    }

    fn table_rotation(&self, machine: &dyn Kinematics) -> Option<(Point, Point)> {
        let [axis] = machine.rotary() else {
            return None;
        };
        if axis.moves != RotarySide::Table || self.interp == Interpolation::Tcp {
            return None;
        }
        let i = JointName::parse(&axis.name)?.index();
        let angle = (self.to[i] - self.from[i]).to_radians();
        let unit = scale(axis.axis, norm(axis.axis).recip());
        (angle != 0.0).then(|| (scale(unit, axis.sign * angle), axis.center))
    }

    fn peak_tip_speed(&self, machine: &dyn Kinematics) -> f64 {
        let arc = self.arc();
        let rotation = self.table_rotation(machine);
        if matches!(self.kind, MoveKind::Spline(_)) {
            let (speed, _, _) = self.motion_bounds(machine, arc, rotation, 0.0, 1.0);
            return speed * self.profile.peak_speed();
        }
        let generic_rotary =
            self.interp == Interpolation::Joint && self.has_rotary_motion() && rotation.is_none();
        if !generic_rotary && rotation.is_none() && arc.is_none_or(ArcGeometry::constant_radius) {
            let speed = arc.map_or_else(
                || norm(sub(xyz(self.to), xyz(self.from))),
                |arc| arc.speed_at(0.0),
            );
            return speed * self.profile.peak_speed();
        }
        let at = |f: f64| {
            if generic_rotary {
                let from = (f - 1e-5).max(0.0);
                let to = (f + 1e-5).min(1.0);
                let distance = norm(sub(
                    self.pose_at_with_arc(machine, to, arc).tip,
                    self.pose_at_with_arc(machine, from, arc).tip,
                ));
                return distance / (to - from) * self.profile.speed_at(f);
            }
            let delta = sub(xyz(self.to), xyz(self.from));
            let mut velocity = arc.map_or(delta, |arc| arc.velocity(f));
            if let Some((omega, center)) = rotation {
                let point =
                    arc.map_or_else(|| add(xyz(self.from), scale(delta, f)), |arc| arc.point(f));
                velocity = sub(velocity, cross(omega, sub(point, center)));
            }
            norm(velocity) * self.profile.speed_at(f)
        };
        let count = arc
            .map_or(16, |arc| (64.0 * arc.sweep.abs() / TAU).ceil() as usize)
            .max(if generic_rotary {
                (self.angular_span(machine) * 64.0 / TAU).ceil() as usize
            } else {
                0
            })
            .clamp(16, 4096);
        let ramp = self.profile.ramp_fraction();
        let mut peak = at(ramp).max(at(1.0 - ramp));
        for sample in 0..=count {
            peak = peak.max(at(sample as f64 / count as f64));
        }
        peak
    }

    fn joint_range(&self, i: usize, from: Joints, to: Joints) -> ((f64, f64), (f64, f64)) {
        let first = (from[i], 0.0);
        let last = (to[i], 1.0);
        let (mut lo, mut hi) = if from[i] < to[i] {
            (first, last)
        } else if from[i] > to[i] {
            (last, first)
        } else {
            (first, first)
        };
        if let Some((arc_lo, arc_hi)) = self
            .arc()
            .filter(|arc| i < 3 && arc.normal[i].abs() < 0.5)
            .and_then(|arc| arc.range(i))
        {
            let offset = from[i] - self.from[i];
            if arc_lo.0 + offset < lo.0 {
                lo = (arc_lo.0 + offset, arc_lo.1);
            }
            if arc_hi.0 + offset > hi.0 {
                hi = (arc_hi.0 + offset, arc_hi.1);
            }
        }
        if let MoveKind::Spline(curve) = self.kind
            && i < 3
        {
            let offset = from[i] - self.from[i];
            let (low, high) = curve.range(i);
            return ((low.0 + offset, low.1), (high.0 + offset, high.1));
        }
        (lo, hi)
    }

    fn finding(
        &self,
        machine: &dyn Kinematics,
        f: f64,
        code: &str,
        message: String,
        severity: Severity,
    ) -> MotionFinding {
        MotionFinding {
            code: code.into(),
            message,
            line: (self.line != 0).then_some(self.line),
            source: self.source,
            op: self.op,
            t: self.time_at(f),
            location: Some(self.pose(machine, f).tip),
            severity,
        }
    }
}

fn spline_bounds(curve: Cubic, center: Point) -> PathBounds {
    let [a, b, c, d] = curve.controls_work;
    let speed = [sub(b, a), sub(c, b), sub(d, c)].into_iter().map(norm);
    // Bézier position and derivative fields lie in their respective control hulls.
    PathBounds {
        radius: curve
            .controls_work
            .into_iter()
            .map(|point| norm(sub(point, center)))
            .fold(0.0, f64::max),
        speed: 3.0 * speed.fold(0.0, f64::max),
        curvature: 8.0 * curve.chord_error_bound(),
    }
}

fn xyz(joints: Joints) -> Point {
    [joints[0], joints[1], joints[2]]
}

fn lerp(from: f64, to: f64, f: f64) -> f64 {
    from + f * (to - from)
}

#[cfg(test)]
mod tests;

mod identity;
mod stretch;
pub use stretch::{
    ControllerState, DecodedStretch, MotionStretch, Stretch, StretchInput, StretchStore,
    decode_by_operation, decode_by_operation_with_stretches, decode_stretch,
    first_length_change_tcp, interpret_stretch, split_by_operation,
};
