//! Replay LinuxCNC readback as timed joint-space moves.

use std::{collections::BTreeSet, f64::consts::TAU, fmt};

use chipwise_gcode::contract::{EventKind, InterpretedProgram, MachineConfig, Plane, Severity};
pub use chipwise_kinematics::Joints;
use chipwise_kinematics::{Kinematics, Point, Pose, add, cross, dot, norm, scale, sub};
use serde::Serialize;

const MAX_SAMPLES: usize = 1_048_576;
const CHORD_TOLERANCE: f64 = 0.01;
const ANGLE_TOLERANCE: f64 = 0.5_f64.to_radians();
const EPSILON: f64 = 1e-9;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MoveKind {
    Rapid,
    Linear,
    Arc {
        center: Point,
        normal: Point,
        sweep: f64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Feed {
    /// In mm/min for a move with XYZ travel, or degrees/min for pure rotary motion.
    PerMin(f64),
    /// Raw LinuxCNC G93 F, expressed in inverse minutes.
    InverseTime(f64),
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
    pub from: Joints,
    pub to: Joints,
    /// Rapids have no programmed feed.
    pub feed: Option<Feed>,
    pub tool: Option<u32>,
    pub op: Option<usize>,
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
    pub first: usize,
    pub last: usize,
    pub op: usize,
    pub planned_feed: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct MotionFinding {
    pub code: String,
    pub message: String,
    pub line: Option<usize>,
    pub op: Option<usize>,
    pub t: f64,
    pub location: Option<Point>,
    pub severity: Severity,
}

#[derive(Clone, Debug)]
pub struct MotionProgram {
    pub moves: Vec<JointMove>,
    pub findings: Vec<MotionFinding>,
    pub total: f64,
    pub timing: Timing,
    pub max_tip_feed_ratio: f64,
    /// Largest absolute unwrapped A coordinate, in revolutions.
    pub winding_turns: f64,
}

impl MotionProgram {
    pub fn time_at_line(&self, line: usize) -> f64 {
        let index = self.moves.partition_point(|motion| motion.line < line);
        self.moves.get(index).map_or(self.total, |motion| motion.t0)
    }
}

pub fn decode(
    source: &str,
    config: &MachineConfig,
    machine: &dyn Kinematics,
    lines: &[OperationLines],
    tool_change_seconds: Option<f64>,
) -> MotionProgram {
    let program = chipwise_gcode::linuxcnc::interpret(source, config);
    if lines.is_empty() {
        let comment_lines = comment_operations(source);
        let lines: Vec<_> = comment_lines.into_iter().map(|(_, range)| range).collect();
        from_interpreted(&program, config, machine, &lines, tool_change_seconds)
    } else {
        from_interpreted(&program, config, machine, lines, tool_change_seconds)
    }
}

/// Recognize LinuxCNC post operation comments `(OP 1: Name)` or `(OP 1)`.
/// Native post callers can supply exact physical move ranges instead.
pub fn comment_operations(source: &str) -> Vec<(String, OperationLines)> {
    let mut operations: Vec<(String, OperationLines)> = Vec::new();
    let mut line_count = 0;
    for (index, line) in source.lines().enumerate() {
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
    let mut output = MotionProgram {
        moves: Vec::with_capacity(program.segments.len()),
        findings: Vec::new(),
        total: 0.0,
        timing: Timing::Trapezoid,
        max_tip_feed_ratio: 0.0,
        winding_turns: 0.0,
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
    for (index, segment) in program.segments.iter().enumerate() {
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
        } else if segment.is_rapid() {
            MoveKind::Rapid
        } else {
            MoveKind::Linear
        };
        let line = segment.line;
        let operation = operation_at(&lines, line);
        let mut motion = JointMove {
            kind,
            from: joints(segment.start_work, segment.start_a),
            to: joints(segment.end_work, segment.end_a),
            feed: segment.inverse_time.map(Feed::InverseTime).or_else(|| {
                segment
                    .feed_deg_min
                    .or(segment.feed_mm_min)
                    .map(Feed::PerMin)
            }),
            tool: segment.tool,
            op: operation.map(|operation| operation.op),
            line,
            t0: output.total,
            t1: output.total,
            profile: Profile::Linear { duration: 0.0 },
        };
        if motion.has_rotary_motion() {
            match machine
                .joints()
                .iter()
                .find(|joint| joint.name.index() == 3)
            {
                Some(joint) if !joint.wrapped => {}
                axis => {
                    let message = if axis.is_some() {
                        "Rotary readback requires unwrapped A coordinates."
                    } else {
                        "The posted A move requires A-axis machine kinematics."
                    };
                    output.findings.push(motion.finding(
                        machine,
                        0.0,
                        "unsupported_rotary",
                        message.into(),
                        Severity::Error,
                    ));
                    break;
                }
            }
        }
        let rates = motion.rates(config, machine);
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
        output.winding_turns = output.winding_turns.max(
            segment
                .start_machine_a
                .abs()
                .max(segment.end_machine_a.abs())
                / 360.0,
        );
        let machine_from = joints(segment.start_machine, segment.start_machine_a);
        let machine_to = joints(segment.end_machine, segment.end_machine_a);
        for joint in machine.joints() {
            if joint.min.is_none() && joint.max.is_none() {
                continue;
            }
            let i = joint.name.index();
            let (low, high) = motion.joint_range(i, machine_from, machine_to);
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
        found_motion = true;
    }
    if !found_motion {
        output.timing = Timing::Feed;
    }
    let pending_tool_changes = events
        .filter(|event| event.kind == EventKind::ToolChange)
        .count();
    output.total += pending_tool_changes as f64 * tool_change_seconds.unwrap_or(0.0);
    for finding in &program.diagnostics {
        output.findings.push(MotionFinding {
            code: finding.code.clone(),
            message: finding.message.clone(),
            line: finding.line,
            op: finding
                .line
                .and_then(|line| operation_at(&lines, line))
                .map(|range| range.op),
            t: finding.line.map_or(0.0, |line| output.time_at_line(line)),
            // The interpreter reports machine XYZ, which is not the part-frame location.
            location: None,
            severity: finding.severity,
        });
    }
    output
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

fn joints(xyz: Point, a: f64) -> Joints {
    [xyz[0], xyz[1], xyz[2], a, 0.0, 0.0]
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
    pub fn new(kind: MoveKind, from: Joints, to: Joints, t0: f64, t1: f64) -> Self {
        Self {
            kind,
            from,
            to,
            feed: None,
            tool: None,
            op: None,
            line: 0,
            t0,
            t1,
            profile: Profile::Linear { duration: t1 - t0 },
        }
    }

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
        }
        result
    }

    pub fn pose(&self, machine: &dyn Kinematics, f: f64) -> Pose {
        machine.forward(self.joints_at(f))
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

    /// Such a piece is a translation of the same tool solid in the part frame.
    pub fn is_constant_axis_linear(&self) -> bool {
        !matches!(self.kind, MoveKind::Arc { .. }) && !self.has_rotary_motion()
    }

    pub fn samples(
        &self,
        machine: &dyn Kinematics,
        spacing: f64,
    ) -> Result<Vec<Sample>, MotionError> {
        self.samples_with_extent(machine, spacing, 0.0)
    }

    /// `extent` bounds the distance from the tool tip to any sampled point on
    /// the assembly. Including it bounds surface travel even on a rotary pivot.
    pub fn samples_with_extent(
        &self,
        machine: &dyn Kinematics,
        spacing: f64,
        extent: f64,
    ) -> Result<Vec<Sample>, MotionError> {
        let error = MotionError { line: self.line };
        if !spacing.is_finite() || spacing <= 0.0 || !extent.is_finite() || extent < 0.0 {
            return Err(error);
        }
        let arc = self.arc();
        let rotation = self.table_rotation(machine);
        let mut output = Vec::new();
        let save = |output: &mut Vec<Sample>, f| {
            let pose = machine.forward(self.joints_at_with_arc(f, arc));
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
            let (speed, curvature, angular_speed) = self.motion_bounds(arc, rotation, start, end);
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
                && curvature * span * span <= 8.0 * CHORD_TOLERANCE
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

    fn rates(&self, config: &MachineConfig, machine: &dyn Kinematics) -> Rates {
        let mut rates = Rates {
            max_fraction_velocity: f64::INFINITY,
            max_fraction_acceleration: f64::INFINITY,
            accel_known: true,
        };
        let delta = std::array::from_fn::<_, 6, _>(|i| (self.to[i] - self.from[i]).abs());
        let linear_span = norm([delta[0], delta[1], delta[2]]);
        let arc = self.arc();
        let mut fallback_xyz = false;
        for joint in machine.joints() {
            let i = joint.name.index();
            let (speed, curvature) = arc.filter(|_| i < 3).map_or((delta[i], 0.0), |arc| {
                if arc.normal[i].abs() > 0.5 {
                    (delta[i], 0.0)
                } else {
                    (arc.radial_speed(), arc.curvature())
                }
            });
            if speed == 0.0 {
                continue;
            }
            if let Some(velocity) = joint.max_velocity {
                rates.max_fraction_velocity = rates.max_fraction_velocity.min(velocity / speed);
            } else if self.kind == MoveKind::Rapid {
                fallback_xyz |= i < 3;
                if i == 3 {
                    let rapid = config
                        .rotary_a
                        .as_ref()
                        .map_or(360.0, |a| a.rapid_rate_deg_min);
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
        if fallback_xyz && linear_span > 0.0 {
            rates.max_fraction_velocity = rates
                .max_fraction_velocity
                .min(config.rapid_rate_mm_min / (60.0 * linear_span));
        }
        rates
    }

    fn timed_profile(&self, rates: &Rates) -> (Profile, bool) {
        let length = self.arc().map_or_else(
            || norm(sub(xyz(self.to), xyz(self.from))),
            ArcGeometry::length,
        );
        let distance = if length == 0.0 {
            (self.to[3] - self.from[3]).abs()
        } else {
            length
        };
        let max_velocity = match self.feed {
            Some(Feed::PerMin(feed)) => rates.max_fraction_velocity.min(feed / (60.0 * distance)),
            _ => rates.max_fraction_velocity,
        };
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

    fn motion_bounds(
        &self,
        arc: Option<ArcGeometry>,
        rotation: Option<(Point, Point)>,
        first: f64,
        last: f64,
    ) -> (f64, f64, f64) {
        let from = xyz(self.from);
        let to = xyz(self.to);
        let delta = sub(to, from);
        let (work_speed, work_curvature) = arc.map_or_else(
            || (norm(delta), 0.0),
            |arc| {
                (
                    arc.speed_at(first).max(arc.speed_at(last)),
                    arc.curvature_between(first, last),
                )
            },
        );
        let Some((omega, center)) = rotation else {
            return (work_speed, work_curvature, 0.0);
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
        let angle = (self.to[3] - self.from[3]).to_radians();
        let axis = machine.rotary().first()?;
        let unit = scale(axis.axis, norm(axis.axis).recip());
        (angle != 0.0).then(|| (scale(unit, axis.sign * angle), axis.center))
    }

    fn peak_tip_speed(&self, machine: &dyn Kinematics) -> f64 {
        let arc = self.arc();
        let rotation = self.table_rotation(machine);
        if rotation.is_none() && arc.is_none_or(|arc| arc.radius0 == arc.radius1) {
            let speed = arc.map_or_else(
                || norm(sub(xyz(self.to), xyz(self.from))),
                |arc| arc.speed_at(0.0),
            );
            return speed * self.profile.peak_speed();
        }
        let at = |f| {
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
            line: Some(self.line),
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
