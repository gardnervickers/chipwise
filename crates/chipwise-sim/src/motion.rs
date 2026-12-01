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
use chipwise_kinematics::{JointName, Kinematics, Point, Pose, add, cross, dot, norm, scale, sub};
use chipwise_tools::RotarySide;
use serde::{Deserialize, Serialize};

const MAX_SAMPLES: usize = 1_048_576;
const CHORD_TOLERANCE: f64 = 0.01;
const ANGLE_TOLERANCE: f64 = 0.5_f64.to_radians();
const EPSILON: f64 = 1e-9;
const PER_REV_SPINDLE_UNKNOWN: &str = "feed_per_rev_missing_spindle";
const TCP_POSITION_RESOLUTION: f64 = 0.0001;
const MAX_TCP_SPANS: usize = 65_536;
static NEVER_CANCELED: AtomicBool = AtomicBool::new(false);

/// Workspace of the commanded XYZ coordinates. Rotaries are linear in
/// unwrapped work angles in either mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Interpolation {
    #[default]
    Joint = 0,
    Tcp = 1,
}

#[derive(Clone, Copy, Debug, PartialEq)]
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Feed {
    /// In mm/min for a move with XYZ travel, or degrees/min for pure rotary motion.
    PerMin(f64),
    /// In mm/revolution for XYZ travel, or degrees/revolution for pure rotary motion.
    PerRev(f64),
    /// Raw LinuxCNC G93 F, expressed in inverse minutes.
    InverseTime(f64),
}

/// Identifies the move or sample in its canonical motion span.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct MoveSource {
    pub span: u32,
    pub index: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Timing {
    Trapezoid,
    Feed,
}

#[derive(Clone, Copy, Debug)]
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
    pub line: usize,
    pub t0: f64,
    pub t1: f64,
    profile: Profile,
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
    /// Largest absolute unwrapped A coordinate, in revolutions.
    pub winding_turns: f64,
    /// Largest absolute unwrapped machine angle for each rotary, in revolutions.
    pub winding_turns_by_axis: BTreeMap<&'static str, f64>,
}

impl MotionProgram {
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
    let mut operations: Vec<(String, OperationLines)> = Vec::new();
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
        if number.trim().parse::<usize>().is_err() {
            continue;
        }
        if let Some((_, previous)) = operations.last_mut() {
            previous.last = index;
        }
        operations.push((
            name.trim().to_owned(),
            OperationLines {
                first: line_count,
                last: line_count,
                op: operations.len(),
                planned_feed: None,
            },
        ));
    }
    if let Some((_, previous)) = operations.last_mut() {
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
        winding_turns: 0.0,
        winding_turns_by_axis: machine
            .joints()
            .iter()
            .filter(|joint| joint.name.is_rotary())
            .map(|joint| (joint.name.as_str(), 0.0))
            .collect(),
    };
    let mut lines = lines.to_vec();
    // Some controller cycles lower multiple CAM moves into the same source block.
    // Preserve source ordering when ranges coincide.
    lines.sort_by_key(|range| range.first);
    let tool_change_seconds = tool_change_seconds.filter(|value| value.is_finite() && *value > 0.0);
    let mut events = program.events.iter().peekable();
    let mut found_motion = false;
    let mut exceeded_feed_by_op = BTreeSet::new();
    let mut tripped_limits = BTreeSet::new();
    let mut singular = false;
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
        while let Some(event) = events.next_if(|event| event.before_segment <= index) {
            if event.kind == EventKind::ToolChange {
                output.total += tool_change_seconds.unwrap_or(0.0);
            }
        }
        if segment.is_dwell() {
            output.total += segment.dwell_seconds.unwrap_or(0.0);
            continue;
        }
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
            line,
            t0: output.total,
            t1: output.total,
            profile: Profile::Linear { duration: 0.0 },
        };
        if let Some(message) = motion.unsupported_rotary(machine) {
            output.findings.push(motion.finding(
                machine,
                0.0,
                "unsupported_rotary",
                message,
                Severity::Error,
            ));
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
            motion.check_tcp(machine, trace, &mut singular, &mut output.findings);
        } else {
            singular = false;
        }
        for joint in machine.joints() {
            let i = joint.name.index();
            if joint.name.is_rotary() {
                let turns = machine_from[i].abs().max(machine_to[i].abs()) / 360.0;
                let maximum = output
                    .winding_turns_by_axis
                    .entry(joint.name.as_str())
                    .or_default();
                *maximum = maximum.max(turns);
                if joint.name == JointName::A {
                    output.winding_turns = *maximum;
                }
            }
            if joint.min.is_none() && joint.max.is_none() {
                continue;
            }
            let (low, high) = trace.as_ref().map_or_else(
                || motion.joint_range(i, machine_from, machine_to),
                |trace| trace.ranges[i],
            );
            let low_f = joint
                .min
                .filter(|limit| low.0 < limit - EPSILON)
                .map(|_| low.1);
            let high_f = joint
                .max
                .filter(|limit| high.0 > limit + EPSILON)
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
                        low.0,
                        high.0,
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
    if !found_motion {
        output.timing = Timing::Feed;
    }
    let pending_tool_changes = events
        .filter(|event| event.kind == EventKind::ToolChange)
        .count();
    output.total += pending_tool_changes as f64 * tool_change_seconds.unwrap_or(0.0);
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
    if !program.diagnostics.is_empty() {
        for motion in &output.moves {
            first_time_by_line.entry(motion.line).or_insert(motion.t0);
        }
    }
    for finding in &program.diagnostics {
        output.findings.push(MotionFinding {
            code: finding.code.clone(),
            message: finding.message.clone(),
            line: finding.line,
            source: None,
            op: finding
                .line
                .and_then(|line| operation_at(&lines, line))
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
    (!canceled.load(Ordering::Relaxed)).then_some(output)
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

    /// Explicit non-cutting semantics also apply to feed-rate links and retracts.
    pub fn is_non_cutting(&self) -> bool {
        self.kind == MoveKind::Rapid || self.semantic.is_some_and(MoveSemantic::is_non_cutting)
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
        self.sample_until(machine, spacing, 0.0, chord_tolerance, &NEVER_CANCELED)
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
        self.sample_until(machine, spacing, extent, CHORD_TOLERANCE, canceled)
    }

    fn sample_until(
        &self,
        machine: &dyn Kinematics,
        spacing: f64,
        extent: f64,
        chord_tolerance: f64,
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
                || output.len() == MAX_SAMPLES
            {
                return Err(error);
            }
            let span = end - start;
            // The chord deviation is bounded by M h²/8 where M bounds the
            // second derivative of the position over a parameter interval h.
            // Limiting angular travel also prevents aliasing an entire turn.
            if (speed + extent * angular_speed) * span <= 0.5 * spacing
                && curvature * span * span <= 8.0 * chord_tolerance
                && angular_speed * span <= ANGLE_TOLERANCE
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

    fn tcp_trace(
        &self,
        machine: &dyn Kinematics,
        machine_from: Joints,
        machine_to: Joints,
        canceled: &AtomicBool,
    ) -> Option<TcpTrace> {
        let arc = self.arc();
        let mut bounds = self.program_bounds(arc, 0.0, 1.0);
        let frame = machine.work_from_part();
        bounds.radius += norm([frame[3], frame[7], frame[11]]);
        for axis in machine
            .rotary()
            .iter()
            .filter(|axis| axis.moves == RotarySide::Table)
        {
            bounds.rotate_about(axis.center, self.axis_span(axis));
        }
        bounds.add_offset(self.head_bounds(machine));
        if !bounds.curvature.is_finite() || !bounds.speed.is_finite() {
            return None;
        }
        let angle = self.angular_span(machine) + arc.map_or(0.0, |arc| arc.sweep.abs());
        let spans = (angle / ANGLE_TOLERANCE)
            .max((bounds.curvature / (8.0 * TCP_POSITION_RESOLUTION)).sqrt())
            .ceil() as usize;
        if spans > MAX_TCP_SPANS {
            return None;
        }
        let spans = spans.max(1);
        let step = (spans as f64).recip();
        let offset_from = sub(xyz(machine_from), xyz(self.from));
        let offset_to = sub(xyz(machine_to), xyz(self.to));
        let at = |f| {
            let commanded = self.joints_at_with_arc(f, arc);
            let inverse = self.solve_joints(machine, commanded);
            let position: Joints = std::array::from_fn(|i| {
                if i < 3 {
                    inverse[i] + lerp(offset_from[i], offset_to[i], f)
                } else {
                    lerp(machine_from[i], machine_to[i], f)
                }
            });
            position
                .into_iter()
                .all(f64::is_finite)
                .then(|| (position, machine.rotary_singular(commanded)))
        };
        let (mut previous, initial_singular) = at(0.0)?;
        let mut trace = TcpTrace {
            ranges: previous.map(|position| ((position, 0.0), (position, 0.0))),
            velocity: [(0.0, 0.0); 6],
            speed: [0.0; 6],
            curvature: [0.0; 6],
            first_singular: initial_singular.then_some(0.0),
            ends_singular: initial_singular,
        };
        for i in 1..=spans {
            if i % 256 == 0 && canceled.load(Ordering::Relaxed) {
                return None;
            }
            let f = i as f64 / spans as f64;
            let (joints, singular) = at(f)?;
            if singular {
                trace.first_singular.get_or_insert(f);
            }
            trace.ends_singular = singular;
            for axis in 0..6 {
                let value = joints[axis];
                let (lo, hi) = &mut trace.ranges[axis];
                if value < lo.0 {
                    *lo = (value, f);
                }
                if value > hi.0 {
                    *hi = (value, f);
                }
                let speed = (value - previous[axis]).abs() / step;
                if speed > trace.velocity[axis].0 {
                    trace.velocity[axis] = (speed, f - step * 0.5);
                }
            }
            previous = joints;
        }
        for axis in 0..6 {
            let (lo, hi) = trace.ranges[axis];
            if hi.0 - lo.0 <= EPSILON {
                continue;
            }
            // The derivative of a chord is the mean derivative over the span.
            // A Lipschitz derivative differs from that mean by at most M h/2.
            let curvature = if axis < 3 { bounds.curvature } else { 0.0 };
            trace.curvature[axis] = curvature;
            trace.speed[axis] = trace.velocity[axis].0 + curvature * step * 0.5;
        }
        Some(trace)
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
        for joint in machine.joints() {
            let Some(limit) = joint.max_velocity else {
                continue;
            };
            let (derivative, f) = trace.velocity[joint.name.index()];
            let requested = derivative * fraction_rate;
            if requested > limit + EPSILON {
                findings.push(self.finding(machine, f, "tcp_joint_velocity",
                    format!("TCP commands at least {requested:.4} {} on {}, above its {limit:.4} limit.",
                        if joint.name.is_rotary() { "deg/s" } else { "mm/s" }, joint.name.as_str().to_ascii_uppercase()),
                    severity));
            }
        }
    }

    fn rates(
        &self,
        config: &MachineConfig,
        machine: &dyn Kinematics,
        tcp: Option<&TcpTrace>,
    ) -> Rates {
        let mut rates = Rates {
            max_fraction_velocity: f64::INFINITY,
            max_fraction_acceleration: f64::INFINITY,
            accel_known: true,
        };
        let delta = std::array::from_fn::<_, 6, _>(|i| (self.to[i] - self.from[i]).abs());
        let arc = self.arc();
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
                arc.filter(|_| i < 3).map_or((delta[i], 0.0), |arc| {
                    if arc.normal[i].abs() > 0.5 {
                        (delta[i], 0.0)
                    } else {
                        (arc.radial_speed(), arc.curvature())
                    }
                })
            };
            if speed == 0.0 {
                continue;
            }
            if let Some(velocity) = joint.max_velocity {
                rates.max_fraction_velocity = rates.max_fraction_velocity.min(velocity / speed);
            } else if use_rapid_rates {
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
            if let Some(acceleration) = joint.max_acceleration {
                // Acceleration from the progression profile and the arc's own
                // curvature add. Reserve half for each when both contribute.
                let budget = if curvature > 0.0 {
                    0.5 * acceleration
                } else {
                    acceleration
                };
                rates.max_fraction_acceleration =
                    rates.max_fraction_acceleration.min(budget / speed);
                if curvature > 0.0 {
                    rates.max_fraction_velocity =
                        rates.max_fraction_velocity.min((budget / curvature).sqrt());
                }
            } else {
                rates.accel_known = false;
            }
        }
        if fallback_xyz {
            let linear_span = tcp.map_or_else(
                || arc.map_or_else(|| norm([delta[0], delta[1], delta[2]]), ArcGeometry::length),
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
        let max_velocity = self
            .per_min_feed()
            .map_or(rates.max_fraction_velocity, |feed| {
                rates.max_fraction_velocity.min(feed / (60.0 * distance))
            });
        let mut profile = if rates.accel_known && rates.max_fraction_acceleration.is_finite() {
            Profile::trapezoid(max_velocity, rates.max_fraction_acceleration)
        } else {
            Profile::Linear {
                duration: max_velocity.recip(),
            }
        };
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

    fn commanded_distance(&self) -> f64 {
        if let MoveKind::Spline(curve) = self.kind {
            return curve.length();
        }
        let length = self.arc().map_or_else(
            || norm(sub(xyz(self.to), xyz(self.from))),
            ArcGeometry::length,
        );
        if length == 0.0 {
            norm(std::array::from_fn(|i| self.to[i + 3] - self.from[i + 3]))
        } else {
            length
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
        if !generic_rotary && rotation.is_none() && arc.is_none_or(|arc| arc.radius0 == arc.radius1)
        {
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
        if let Some(arc) = self.arc().filter(|arc| i < 3 && arc.normal[i].abs() < 0.5) {
            let offset = from[i] - self.from[i];
            let (arc_lo, arc_hi) = arc.range(i);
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

struct Rates {
    max_fraction_velocity: f64,
    max_fraction_acceleration: f64,
    accel_known: bool,
}

#[derive(Default)]
struct PathBounds {
    radius: f64,
    speed: f64,
    curvature: f64,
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

impl PathBounds {
    fn add_offset(&mut self, offset: Self) {
        self.radius += offset.radius;
        self.speed += offset.speed;
        self.curvature += offset.curvature;
    }

    fn rotate_about(&mut self, center: Point, omega: f64) {
        // Norm bounds hold for either sign, with a fixed pivot and a constant
        // rate in path fraction. A transformed point has acceleration terms
        // from its input, Coriolis motion, and its own centripetal motion.
        let center = norm(center);
        let lever = self.radius + center;
        self.curvature += 2.0 * omega * self.speed + omega * omega * lever;
        self.speed += omega * lever;
        self.radius += 2.0 * center;
    }
}

struct TcpTrace {
    ranges: [((f64, f64), (f64, f64)); 6],
    velocity: [(f64, f64); 6],
    speed: [f64; 6],
    curvature: [f64; 6],
    first_singular: Option<f64>,
    ends_singular: bool,
}

#[derive(Clone, Copy, Debug)]
enum Profile {
    Linear {
        duration: f64,
    },
    Trapezoid {
        acceleration: f64,
        ramp_fraction: f64,
        peak_speed: f64,
        duration: f64,
    },
}

impl Profile {
    fn trapezoid(velocity: f64, acceleration: f64) -> Self {
        let peak_speed = velocity.min(acceleration.sqrt());
        let ramp_fraction = 0.5 * (peak_speed / acceleration) * peak_speed;
        let duration = (1.0 + 2.0 * ramp_fraction) / peak_speed;
        Self::Trapezoid {
            acceleration,
            ramp_fraction,
            peak_speed,
            duration,
        }
    }

    fn duration(self) -> f64 {
        match self {
            Self::Linear { duration } | Self::Trapezoid { duration, .. } => duration,
        }
    }

    fn slow_to(self, requested: f64) -> Self {
        if requested <= self.duration() {
            return self;
        }
        match self {
            Self::Linear { .. } => Self::Linear {
                duration: requested,
            },
            Self::Trapezoid {
                acceleration,
                ramp_fraction,
                peak_speed,
                duration,
            } => {
                let factor = duration / requested;
                Self::Trapezoid {
                    acceleration: acceleration * factor * factor,
                    ramp_fraction,
                    peak_speed: peak_speed * factor,
                    duration: requested,
                }
            }
        }
    }

    fn peak_speed(self) -> f64 {
        match self {
            Self::Linear { duration } => duration.recip(),
            Self::Trapezoid { peak_speed, .. } => peak_speed,
        }
    }

    fn ramp_fraction(self) -> f64 {
        match self {
            Self::Linear { .. } => 0.0,
            Self::Trapezoid { ramp_fraction, .. } => ramp_fraction,
        }
    }

    fn speed_at(self, f: f64) -> f64 {
        match self {
            Self::Linear { duration } => duration.recip(),
            Self::Trapezoid {
                acceleration,
                ramp_fraction,
                peak_speed,
                ..
            } => {
                let ramp_progress = f.min(1.0 - f);
                if ramp_progress < ramp_fraction {
                    (2.0 * ramp_progress * acceleration).sqrt()
                } else {
                    peak_speed
                }
            }
        }
    }

    fn time_at(self, f: f64) -> f64 {
        match self {
            Self::Linear { duration } => f * duration,
            Self::Trapezoid {
                acceleration,
                ramp_fraction,
                peak_speed,
                duration,
            } => {
                if f < ramp_fraction {
                    (2.0 * f / acceleration).sqrt()
                } else if f > 1.0 - ramp_fraction {
                    duration - (2.0 * (1.0 - f) / acceleration).sqrt()
                } else {
                    (f + ramp_fraction) / peak_speed
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct ArcGeometry {
    center: Point,
    normal: Point,
    start_radial: Point,
    start_perpendicular: Point,
    radius0: f64,
    radius1: f64,
    rise: f64,
    sweep: f64,
}

impl ArcGeometry {
    fn new(start: Point, end: Point, center: Point, normal: Point, sweep: f64) -> Self {
        let normal = scale(normal, norm(normal).recip());
        let start_delta = sub(start, center);
        let end_delta = sub(end, center);
        let rise = dot(sub(end, start), normal);
        let center = add(center, scale(normal, dot(start_delta, normal)));
        let start_radial = sub(start_delta, scale(normal, dot(start_delta, normal)));
        let radius0 = norm(start_radial);
        let radius1 = norm(sub(end_delta, scale(normal, dot(end_delta, normal))));
        let start_radial = scale(start_radial, radius0.recip());
        Self {
            center,
            normal,
            start_radial,
            start_perpendicular: cross(normal, start_radial),
            radius0,
            radius1,
            rise,
            sweep,
        }
    }

    fn radial(self, f: f64) -> (Point, Point) {
        let (sin, cos) = (f * self.sweep).sin_cos();
        (
            add(
                scale(self.start_radial, cos),
                scale(self.start_perpendicular, sin),
            ),
            add(
                scale(self.start_radial, -sin),
                scale(self.start_perpendicular, cos),
            ),
        )
    }

    fn point(self, f: f64) -> Point {
        let (radial, _) = self.radial(f);
        add(
            self.center,
            add(
                scale(radial, lerp(self.radius0, self.radius1, f)),
                scale(self.normal, f * self.rise),
            ),
        )
    }

    fn velocity(self, f: f64) -> Point {
        let (radial, tangent) = self.radial(f);
        let radial = scale(radial, self.radius1 - self.radius0);
        let angular = scale(tangent, lerp(self.radius0, self.radius1, f) * self.sweep);
        add(add(radial, angular), scale(self.normal, self.rise))
    }

    fn speed_at(self, f: f64) -> f64 {
        (lerp(self.radius0, self.radius1, f) * self.sweep)
            .hypot((self.radius1 - self.radius0).hypot(self.rise))
    }

    fn radial_speed(self) -> f64 {
        (self.radius0.max(self.radius1) * self.sweep).hypot(self.radius1 - self.radius0)
    }

    fn curvature(self) -> f64 {
        self.curvature_between(0.0, 1.0)
    }

    fn radius_between(self, first: f64, last: f64) -> f64 {
        lerp(self.radius0, self.radius1, first).max(lerp(self.radius0, self.radius1, last))
    }

    fn curvature_between(self, first: f64, last: f64) -> f64 {
        ((2.0 * (self.radius1 - self.radius0)).hypot(self.radius_between(first, last) * self.sweep))
            * self.sweep.abs()
    }

    fn length(self) -> f64 {
        let offset = (3.0_f64 / 5.0).sqrt() / 2.0;
        self.speed_at(0.5 - offset) * (5.0 / 18.0)
            + self.speed_at(0.5) * (4.0 / 9.0)
            + self.speed_at(0.5 + offset) * (5.0 / 18.0)
    }

    fn range(self, i: usize) -> ((f64, f64), (f64, f64)) {
        // At matching angles the outer turn controls both sides' extrema.
        // For a near-arc spiral only inspect the outer revolution and the
        // exact endpoints (the latter are merged by the caller).
        let span = (TAU / self.sweep.abs()).min(1.0);
        let (start, end) = if self.radius0 > self.radius1 {
            (0.0, span)
        } else {
            (1.0 - span, 1.0)
        };
        let mut lo = (self.point(start)[i], start);
        let mut hi = lo;
        for step in 0..8 {
            let left = lerp(start, end, f64::from(step) / 8.0);
            let right = lerp(start, end, f64::from(step + 1) / 8.0);
            let left_slope = self.velocity(left)[i];
            let right_slope = self.velocity(right)[i];
            let f = if left_slope * right_slope < 0.0 {
                let mut a = left;
                let mut b = right;
                for _ in 0..40 {
                    let middle = a.midpoint(b);
                    if self.velocity(middle)[i] * left_slope > 0.0 {
                        a = middle;
                    } else {
                        b = middle;
                    }
                }
                a.midpoint(b)
            } else {
                right
            };
            for f in [f, right] {
                let p = self.point(f)[i];
                if p < lo.0 {
                    lo = (p, f);
                }
                if p > hi.0 {
                    hi = (p, f);
                }
            }
        }
        (lo, hi)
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
