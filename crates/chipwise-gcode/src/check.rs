//! Machine-coordinate envelope and cutting-state checks.

use crate::contract::{
    Event, EventKind, Finding, InterpretedProgram, LIMITS_SCHEMA, Limits, Segment, SegmentKind,
    Severity, SpindleDirection, Xyz,
};
use crate::geometry::{ArcPath, Bounds};

// One nanometer of numerical slack in coordinate comparisons.
const POSITION_EPSILON: f64 = 1e-6;

/// Check interpreted motion and state changes and include interpreter diagnostics.
/// Findings use physical program line numbers. Any `xyz` is in machine mm.
pub fn check(program: &InterpretedProgram, limits: &Limits) -> Vec<Finding> {
    let mut findings = program.diagnostics.clone();
    if let Some(message) = validate_limits(limits) {
        findings.push(Finding {
            severity: Severity::Error,
            code: "invalid_limits".into(),
            line: None,
            xyz: None,
            message,
        });
    } else {
        if (limits.travel_min.is_some()
            || limits.travel_max.is_some()
            || limits.safe_z_mm.is_some())
            && let Some(segment) = program
                .segments
                .iter()
                .find(|segment| !segment.interpolation.is_joint())
        {
            findings.push(Finding {
                severity: Severity::Error,
                code: "tcp_xyz_limits_require_ik".into(),
                line: Some(segment.line),
                xyz: None,
                message: "TCP machine XYZ limits require verification with inverse kinematics."
                    .into(),
            });
        }
        let mut events = program.events.iter().peekable();
        let mut state = CheckState::default();
        for index in 0..=program.segments.len() {
            let segment = program.segments.get(index);
            let point = if let Some(segment) = segment {
                segment
                    .interpolation
                    .is_joint()
                    .then_some(segment.start_machine)
            } else {
                program
                    .segments
                    .last()
                    .filter(|segment| segment.interpolation.is_joint())
                    .map(|segment| segment.end_machine)
            };
            while let Some(event) = events.next_if(|event| event.before_segment <= index) {
                state.visit_event(event, limits, point, &mut findings);
            }
            if let Some(segment) = segment {
                state.visit_segment(segment, limits, &mut findings);
            }
        }
    }
    if !program.program_ended {
        findings.push(Finding {
            severity: Severity::Error,
            code: "no_program_end".into(),
            line: None,
            xyz: None,
            message: "The program needs an explicit M2 or M30 end block.".into(),
        });
    }
    findings
}

fn validate_limits(limits: &Limits) -> Option<String> {
    if limits.schema != LIMITS_SCHEMA {
        return Some(format!("Expected limits schema {LIMITS_SCHEMA}."));
    }
    if ![limits.travel_min, limits.travel_max]
        .into_iter()
        .flatten()
        .flatten()
        .chain(limits.safe_z_mm)
        .chain(
            limits
                .rotary_bounds()
                .into_iter()
                .flat_map(|(min, max)| [min, max])
                .flatten(),
        )
        .all(f64::is_finite)
    {
        return Some("Travel limits and safe Z must be finite.".into());
    }
    if let (Some(min), Some(max)) = (limits.travel_min, limits.travel_max)
        && min.into_iter().zip(max).any(|(min, max)| min > max)
    {
        return Some("Travel minimum exceeds the maximum on an axis.".into());
    }
    for (name, limits) in ['A', 'B', 'C'].into_iter().zip(limits.rotary_bounds()) {
        if let (Some(min), Some(max)) = limits
            && min > max
        {
            return Some(format!("{name} travel minimum exceeds its maximum."));
        }
    }
    if ![
        limits.rpm_min,
        limits.rpm_max,
        limits.max_feed_mm_min,
        limits.max_plunge_feed_mm_min,
    ]
    .into_iter()
    .flatten()
    .all(|value| value.is_finite() && value >= 0.0)
    {
        return Some("RPM and feed limits must be finite and nonnegative.".into());
    }
    if let (Some(min), Some(max)) = (limits.rpm_min, limits.rpm_max)
        && min > max
    {
        return Some("Minimum RPM exceeds maximum RPM.".into());
    }
    None
}

#[derive(Default)]
struct CheckState {
    loaded_tool: Option<u32>,
    tool_offset_stale: bool,
    spindle: Option<(SpindleDirection, f64)>,
}

impl CheckState {
    fn visit_event(
        &mut self,
        event: &Event,
        limits: &Limits,
        xyz: Option<Xyz>,
        findings: &mut Vec<Finding>,
    ) {
        let mut report = |code: &str, message| {
            findings.push(Finding {
                severity: Severity::Error,
                code: code.into(),
                line: Some(event.line),
                xyz,
                message,
            });
        };
        match event.kind {
            EventKind::ToolChange => {
                let tool = event.tool.filter(|&tool| tool != 0);
                if self.loaded_tool != tool {
                    self.tool_offset_stale = tool.is_some();
                }
                self.loaded_tool = tool;
                if let Some(tool) = tool
                    && let Some(message) = disallowed_tool(limits, tool)
                {
                    report("tool_not_allowed", message);
                }
            }
            EventKind::ToolLengthOffsetChange => {
                self.tool_offset_stale = event.tool_length_offset.is_none();
            }
            EventKind::SpindleChange => {
                self.spindle = event.spindle_direction.zip(event.spindle_rpm);
                if let Some((direction, rpm)) = self.spindle
                    && let Some(message) = rpm_violation(limits, direction, rpm)
                {
                    report("rpm_out_of_range", message);
                }
            }
            _ => {}
        }
    }

    fn visit_segment(&self, segment: &Segment, limits: &Limits, findings: &mut Vec<Finding>) {
        let machine = segment.end_machine;
        check_travel(segment, limits, findings);
        check_rotary_travel(segment, limits, findings);
        let mut report = |severity: Severity, code: &str, xyz: Xyz, message: String| {
            // Several motions of a single canned-cycle block can share a fault.
            if !findings
                .iter()
                .rev()
                .take_while(|finding| finding.line == Some(segment.line))
                .any(|finding| finding.code == code)
            {
                findings.push(motion_finding(segment, severity, code, xyz, message));
            }
        };

        let tool = segment.tool.filter(|&tool| tool != 0);
        if let Some(tool) = tool
            && Some(tool) != self.loaded_tool
            && let Some(message) = disallowed_tool(limits, tool)
        {
            report(Severity::Error, "tool_not_allowed", machine, message);
        }
        if self.spindle != Some((segment.spindle_direction, segment.spindle_rpm))
            && let Some(message) =
                rpm_violation(limits, segment.spindle_direction, segment.spindle_rpm)
        {
            report(Severity::Error, "rpm_out_of_range", machine, message);
        }
        if segment.is_rapid()
            && let Some(safe_z) = limits.safe_z_mm
            && let Some(point) = below_safe_z(segment, safe_z)
        {
            report(
                Severity::Error,
                "rapid_below_safe_z_into_cut",
                point,
                format!(
                    "Rapid reaches machine Z {:.3} mm below the safe Z of {safe_z:.3} mm.",
                    point[2]
                ),
            );
        }
        if !segment.is_feed() {
            return;
        }

        let feed = segment.feed_mm_min.unwrap_or(0.0);
        let commanded_feed = segment
            .feed_mm_min
            .or(segment.feed_deg_min)
            .or(segment.feed_per_rev)
            .unwrap_or(0.0);
        if !commanded_feed.is_finite() || commanded_feed <= 0.0 {
            report(
                Severity::Error,
                "feed_zero",
                machine,
                "Feed motion has no positive feed rate.".into(),
            );
        }
        if let Some(max) = limits.max_feed_mm_min
            && feed > max
        {
            report(
                Severity::Error,
                "feed_exceeds_max",
                machine,
                format!("Feed {feed:.3} mm/min exceeds the maximum of {max:.3} mm/min."),
            );
        }
        if is_plunge(segment)
            && let Some(max) = limits.max_plunge_feed_mm_min
            && feed > max
        {
            report(
                Severity::Error,
                "plunge_feed_exceeds_max",
                machine,
                format!("Plunge feed {feed:.3} mm/min exceeds the maximum of {max:.3} mm/min."),
            );
        }
        if segment.arc.is_none()
            && segment.spline.is_none()
            && segment.start_machine == machine
            && segment.start_machine_rotary() == segment.end_machine_rotary()
        {
            return;
        }
        let non_cutting = segment.semantic.is_some_and(|role| role.is_non_cutting());
        if !non_cutting
            && (segment.spindle_direction == SpindleDirection::Off || segment.spindle_rpm <= 0.0)
        {
            report(
                Severity::Error,
                "cut_with_spindle_off",
                machine,
                "Feed motion occurs with the spindle stopped.".into(),
            );
        }
        if tool.is_none() {
            report(
                Severity::Error,
                "cut_without_tool",
                machine,
                "Feed motion occurs without a loaded tool.".into(),
            );
        } else if self.tool_offset_stale || segment.tool_length_offset.is_none() {
            report(
                Severity::Warning,
                "cut_before_tool_length_offset",
                machine,
                "Feed motion occurs before applying a length offset for the loaded tool.".into(),
            );
        }
        if !non_cutting
            && limits.require_coolant_while_cutting
            && !segment.coolant.mist
            && !segment.coolant.flood
        {
            report(
                Severity::Error,
                "cut_without_coolant",
                machine,
                "Feed motion occurs with coolant off.".into(),
            );
        }
    }
}

fn disallowed_tool(limits: &Limits, tool: u32) -> Option<String> {
    limits
        .allowed_tools
        .as_ref()
        .filter(|allowed| !allowed.contains(&tool))
        .map(|_| format!("Loaded tool T{tool} is outside the allowed tools list."))
}

fn rpm_violation(limits: &Limits, direction: SpindleDirection, rpm: f64) -> Option<String> {
    if direction == SpindleDirection::Off {
        return None;
    }
    if let Some(min) = limits.rpm_min
        && rpm < min
    {
        return Some(format!(
            "Spindle speed {rpm:.3} RPM is below the minimum of {min:.3} RPM."
        ));
    }
    if let Some(max) = limits.rpm_max
        && rpm > max
    {
        return Some(format!(
            "Spindle speed {rpm:.3} RPM exceeds the maximum of {max:.3} RPM."
        ));
    }
    None
}

fn motion_finding(
    segment: &Segment,
    severity: Severity,
    code: &str,
    xyz: Xyz,
    message: String,
) -> Finding {
    Finding {
        severity,
        code: code.into(),
        line: Some(segment.line),
        xyz: segment.interpolation.is_joint().then_some(xyz),
        message,
    }
}

fn is_plunge(segment: &Segment) -> bool {
    let start = segment.start_machine;
    let end = segment.end_machine;
    segment.interpolation.is_joint()
        && segment.arc.is_none()
        && segment.spline.is_none()
        && segment.start_machine_rotary() == segment.end_machine_rotary()
        && (end[0] - start[0]).abs() <= POSITION_EPSILON
        && (end[1] - start[1]).abs() <= POSITION_EPSILON
        && end[2] < start[2] - POSITION_EPSILON
}

pub(crate) fn below_safe_z(segment: &Segment, safe_z: f64) -> Option<Xyz> {
    if !segment.interpolation.is_joint() {
        return None;
    }
    let start = segment.start_machine;
    let end = segment.end_machine;
    let low = if start[2] <= end[2] { start } else { end };
    let lateral = (end[0] - start[0]).abs() > POSITION_EPSILON
        || (end[1] - start[1]).abs() > POSITION_EPSILON
        || segment
            .end_machine_rotary()
            .into_iter()
            .zip(segment.start_machine_rotary())
            .any(|(end, start)| (end - start).abs() > POSITION_EPSILON);
    let straight_approach = segment.cycle.is_none() && end[2] < start[2] - POSITION_EPSILON;
    (low[2] < safe_z - POSITION_EPSILON && (lateral || straight_approach)).then_some(low)
}

fn check_rotary_travel(segment: &Segment, limits: &Limits, findings: &mut Vec<Finding>) {
    const EPSILON_DEG: f64 = 1e-6;
    let start = segment.start_machine_rotary();
    let end = segment.end_machine_rotary();
    for (axis, (name, code)) in [
        ('A', "a_travel_exceeded"),
        ('B', "b_travel_exceeded"),
        ('C', "c_travel_exceeded"),
    ]
    .into_iter()
    .enumerate()
    {
        let (min, max) = limits.rotary_bounds()[axis];
        let (start, end) = (start[axis], end[axis]);
        let (min_point, max_point) = if start <= end {
            (segment.start_machine, segment.end_machine)
        } else {
            (segment.end_machine, segment.start_machine)
        };
        for (angle, limit, direction, point) in [
            (start.min(end), min, "below", min_point),
            (start.max(end), max, "above", max_point),
        ] {
            if let Some(limit) = limit
                && ((direction == "below" && angle < limit - EPSILON_DEG)
                    || (direction == "above" && angle > limit + EPSILON_DEG))
            {
                findings.push(motion_finding(
                    segment,
                    Severity::Error,
                    code,
                    point,
                    format!(
                        "Machine {name} reaches {angle:.3}° {direction} the limit of {limit:.3}°."
                    ),
                ));
            }
        }
    }
}

fn check_travel(segment: &Segment, limits: &Limits, findings: &mut Vec<Finding>) {
    if !segment.interpolation.is_joint()
        || limits.travel_min.is_none() && limits.travel_max.is_none()
    {
        return;
    }
    let start = segment.start_machine;
    let end = segment.end_machine;
    let bounds = if let Some(spline) = &segment.spline {
        let to_machine =
            |p: Xyz| std::array::from_fn(|i| p[i] + (start[i] - segment.start_work[i]));
        let extrema = |maximum| {
            std::array::from_fn(|axis| {
                let (min, max) = spline.range(axis);
                to_machine(spline.point(if maximum { max.1 } else { min.1 }))
            })
        };
        Bounds {
            min: extrema(false),
            max: extrema(true),
        }
    } else if let Some(arc) = &segment.arc {
        let Some(path) = ArcPath::new(
            start,
            end,
            arc.center_machine,
            arc.plane,
            segment.kind == SegmentKind::ArcCw,
            arc.turns,
        ) else {
            findings.push(motion_finding(
                segment,
                Severity::Error,
                "invalid_arc",
                end,
                "Cannot determine the machine-coordinate arc extent.".into(),
            ));
            return;
        };
        path.bounds()
    } else {
        Bounds::new(start, end)
    };
    for (axis, name) in ["X", "Y", "Z"].into_iter().enumerate() {
        let min_point = bounds.min[axis];
        let max_point = bounds.max[axis];
        if let Some(min) = limits.travel_min.map(|min| min[axis])
            && min_point[axis] < min - POSITION_EPSILON
        {
            findings.push(motion_finding(
                segment,
                Severity::Error,
                "travel_exceeded",
                min_point,
                format!(
                    "Machine {name} reaches {:.3} mm below the travel minimum of {min:.3} mm.",
                    min_point[axis]
                ),
            ));
        }
        if let Some(max) = limits.travel_max.map(|max| max[axis])
            && max_point[axis] > max + POSITION_EPSILON
        {
            findings.push(motion_finding(
                segment,
                Severity::Error,
                "travel_exceeded",
                max_point,
                format!(
                    "Machine {name} reaches {:.3} mm above the travel maximum of {max:.3} mm.",
                    max_point[axis]
                ),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{Arc, Coolant, Plane, ToolLengthOffset};
    use std::f64::consts::PI;

    fn segment(kind: SegmentKind, start: Xyz, end: Xyz, line: usize) -> Segment {
        Segment {
            kind,
            start_work: start,
            end_work: end,
            start_machine: start,
            end_machine: end,
            start_a: 0.0,
            end_a: 0.0,
            start_machine_a: 0.0,
            end_machine_a: 0.0,
            start_bc: [0.0; 2],
            end_bc: [0.0; 2],
            start_machine_bc: [0.0; 2],
            end_machine_bc: [0.0; 2],
            interpolation: Default::default(),
            tool_axis: None,
            semantic: None,
            compensation: None,
            arc: None,
            spline: None,
            feed_mm_min: Some(100.0),
            feed_deg_min: None,
            inverse_time: None,
            feed_per_rev: None,
            spindle_rpm: 1200.0,
            spindle_direction: SpindleDirection::Cw,
            tool: Some(8),
            tool_length_offset: Some(ToolLengthOffset {
                h: 42,
                length_mm: 51.0,
            }),
            work_offset: "G54".into(),
            coolant: Coolant::default(),
            line,
            cycle: None,
            cycle_motion: None,
            dwell_seconds: None,
        }
    }

    #[test]
    fn travel_finding_has_a_witness_on_the_arc() {
        let mut arc = segment(SegmentKind::ArcCcw, [5.0, 0.0, 0.0], [-5.0, 0.0, -2.0], 7);
        arc.arc = Some(Arc {
            center_work: [0.0; 3],
            center_machine: [0.0; 3],
            plane: Plane::Xy,
            turns: 1,
            sweep_radians: PI,
        });
        let program = InterpretedProgram {
            segments: vec![arc],
            program_ended: true,
            ..Default::default()
        };
        let limits = Limits {
            travel_max: Some([6.0, 4.0, 1.0]),
            ..Default::default()
        };
        let findings = check(&program, &limits);
        assert_eq!(findings.len(), 1);
        assert_eq!(
            (findings[0].line, findings[0].code.as_str()),
            (Some(7), "travel_exceeded")
        );
        let [x, y, z] = findings[0].xyz.unwrap();
        assert!(x.abs() < 1e-10);
        assert_eq!([y, z], [5.0, -1.0]);
    }

    #[test]
    fn rapid_clearance_allows_a_pure_retract() {
        let program = InterpretedProgram {
            segments: vec![
                segment(SegmentKind::Rapid, [0.0; 3], [0.0, 0.0, 5.0], 2),
                segment(SegmentKind::Rapid, [0.0, 0.0, 5.0], [1.0, 0.0, 0.0], 3),
            ],
            program_ended: true,
            ..Default::default()
        };
        let limits = Limits {
            safe_z_mm: Some(1.0),
            ..Default::default()
        };
        let findings = check(&program, &limits);
        assert_eq!(findings.len(), 1);
        assert_eq!(
            (findings[0].line, findings[0].code.as_str()),
            (Some(3), "rapid_below_safe_z_into_cut")
        );
    }

    #[test]
    fn non_cutting_feed_annotations_keep_rate_and_machine_envelope_checks() {
        let program = crate::linuxcnc::interpret(
            "T8 M6\nG43 H8\nG1 X1 F100 (Rapid)\nX2 (Link)\nX3 (Retract)\nX4\nX5 (Cut)\nM30",
            &Default::default(),
        );
        assert!(program.diagnostics.is_empty());
        assert!(program.segments.iter().all(Segment::is_feed));
        let limits = Limits {
            safe_z_mm: Some(1.0),
            max_feed_mm_min: Some(80.0),
            travel_max: Some([2.5, 2.5, 2.5]),
            require_coolant_while_cutting: true,
            ..Default::default()
        };
        let findings = check(&program, &limits);
        let codes = |line| {
            findings
                .iter()
                .filter(move |finding| finding.line == Some(line))
                .map(|finding| finding.code.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(codes(3), ["feed_exceeds_max"]);
        assert_eq!(codes(4), ["feed_exceeds_max"]);
        assert_eq!(codes(5), ["travel_exceeded", "feed_exceeds_max"]);
        for line in [6, 7] {
            assert!(codes(line).contains(&"cut_with_spindle_off"));
            assert!(codes(line).contains(&"cut_without_coolant"));
        }
    }

    #[test]
    fn loaded_tool_requires_a_fresh_offset_after_tool_change() {
        let feed = segment(SegmentKind::Feed, [0.0, 0.0, 2.0], [0.0; 3], 3);
        let later = segment(SegmentKind::Feed, [0.0; 3], [1.0, 0.0, 0.0], 5);
        let program = InterpretedProgram {
            events: vec![
                Event {
                    kind: EventKind::ToolChange,
                    tool: Some(8),
                    line: 2,
                    ..Default::default()
                },
                Event {
                    kind: EventKind::ToolLengthOffsetChange,
                    line: 4,
                    before_segment: 1,
                    tool_length_offset: later.tool_length_offset,
                    ..Default::default()
                },
            ],
            segments: vec![feed, later],
            program_ended: true,
            ..Default::default()
        };
        let findings = check(&program, &Limits::default());
        assert_eq!(findings.len(), 1);
        assert_eq!(
            (findings[0].line, findings[0].code.as_str()),
            (Some(3), "cut_before_tool_length_offset")
        );
    }
}
