//! Compare the posted trajectory to a neutral plan in execution order.

use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

use crate::check::below_safe_z;
use crate::contract::{
    ArcDirection, Comparison, CycleMotion, Divergence, EventKind, InterpretedProgram,
    OperationStatus, PLANNED_SCHEMA, Plane, PlannedKind, PlannedMotion, PlannedProgram, Segment,
    SegmentKind, Severity, SpindleDirection, TOLERANCES_SCHEMA, Tolerances, Xyz,
};
use crate::geometry::{ArcPath, plane_axes};

/// Compare the posted motion prefix with the plan and identify the first mismatch.
///
/// Dwell segments have no equivalent in the planned schema. Tool changes are
/// compared when the plan supplies an explicit nonempty change list.
pub fn compare(
    interpreted: &InterpretedProgram,
    planned: &PlannedProgram,
    tolerances: &Tolerances,
) -> Comparison {
    let posted: Vec<_> = interpreted
        .segments
        .iter()
        .enumerate()
        .filter(|(_, segment)| !segment.is_dwell())
        .collect();
    let mut walk = Walk {
        actual: Cursor::default(),
        expected: Cursor::default(),
        max_deviation: 0.0,
    };
    let divergence = walk.run(interpreted, &posted, planned, tolerances).err();

    let mut operations = BTreeMap::new();
    for (index, motion) in planned.motions.iter().enumerate() {
        let Some(op_id) = &motion.op_id else {
            continue;
        };
        let status = if index < walk.expected.index {
            OperationStatus::Matched
        } else {
            OperationStatus::Unmatched
        };
        // After the matched prefix, any remaining motion makes that operation
        // incomplete. A later mismatch is applied after this loop.
        operations.insert(op_id.clone(), status);
    }
    if let Some(op_id) = divergence
        .as_ref()
        .and_then(|issue| issue.planned_motion)
        .and_then(|index| planned.motions.get(index))
        .and_then(|motion| motion.op_id.as_ref())
    {
        operations.insert(op_id.clone(), OperationStatus::Diverged);
    }

    Comparison {
        matches: divergence.is_none(),
        first_divergence: divergence,
        max_deviation_mm: walk.max_deviation.min(f64::MAX),
        unmatched_planned: planned.motions.len() - walk.expected.index,
        unmatched_interpreted: posted.len() - walk.actual.index,
        operations,
    }
}

#[derive(Default)]
struct Cursor {
    index: usize,
    progress: Progress,
}

#[derive(Clone, Copy, Default)]
enum Progress {
    #[default]
    Start,
    Line(Xyz, f64),
    Arc(f64),
}

enum Advance {
    Finish,
    Continue(Progress),
}

impl Cursor {
    fn fresh(&self) -> bool {
        matches!(self.progress, Progress::Start)
    }

    fn advance(&mut self, advance: Advance) {
        match advance {
            Advance::Finish => {
                self.index += 1;
                self.progress = Progress::Start;
            }
            Advance::Continue(progress) => self.progress = progress,
        }
    }
}

struct Walk {
    actual: Cursor,
    expected: Cursor,
    max_deviation: f64,
}

impl Walk {
    fn run(
        &mut self,
        interpreted: &InterpretedProgram,
        posted: &[(usize, &Segment)],
        planned: &PlannedProgram,
        tolerances: &Tolerances,
    ) -> Result<(), Divergence> {
        validate_inputs(planned, tolerances).map_err(|issue| issue.at(None, None))?;
        if let Some(finding) = interpreted
            .diagnostics
            .iter()
            .find(|finding| finding.severity == Severity::Error)
        {
            return Err(Divergence {
                code: "posted_program_invalid".into(),
                message: format!(
                    "Cannot compare a program with an interpretation error. {}",
                    finding.message
                ),
                line: finding.line,
                planned_motion: None,
                xyz: None,
            });
        }
        let tool_changes = ToolChanges::new(interpreted, posted, planned);
        let mut planned_start = planned
            .start_work
            .or_else(|| posted.first().map(|(_, segment)| segment.start_work))
            .unwrap_or([0.0; 3]);
        let mut planned_start_rotary = [
            planned.start_a.unwrap_or_default(),
            planned.start_bc[0],
            planned.start_bc[1],
        ];

        loop {
            let actual = posted.get(self.actual.index).map(|(_, segment)| *segment);
            let expected = planned.motions.get(self.expected.index);
            let expected_index = expected.map(|_| self.expected.index);
            tool_changes
                .check(&self.actual, &self.expected)
                .map_err(|(issue, line)| {
                    let mut divergence = issue.at(actual, expected_index);
                    divergence.line = line.or(divergence.line);
                    divergence
                })?;

            let (actual, expected) = match (actual, expected) {
                (Some(actual), Some(expected)) => (actual, expected),
                (None, None) => return Ok(()),
                (Some(actual), None) => {
                    return Err(Mismatch::new(
                        "extra_interpreted_motion",
                        "Posted program has a motion after the plan ends.",
                    )
                    .at(Some(actual), None));
                }
                (None, Some(_)) => {
                    return Err(Mismatch::new(
                        "missing_interpreted_motion",
                        "Posted program ends before the next planned motion.",
                    )
                    .at(None, expected_index));
                }
            };

            if self.expected.fresh() && self.actual.fresh() {
                if let Some(start) = expected.start {
                    planned_start = start;
                } else if let Some(start) = tool_changes.work_start(self.expected.index) {
                    planned_start = *start;
                } else if self.actual.index > 0 {
                    // Coordinate changes can re-express the same physical position
                    // between motion blocks. Carry the planned endpoint into the
                    // new coordinate frame before matching the next start.
                    let previous = posted[self.actual.index - 1].1;
                    if previous.interpolation != actual.interpolation
                        && expected.interpolation == actual.interpolation
                    {
                        return Err(Mismatch::new(
                            "planned_reframe_required",
                            "A planned motion after a TCP switch needs an explicit start in its interpolation frame.",
                        ).at(Some(actual), expected_index));
                    }
                    for (axis, coordinate) in planned_start.iter_mut().enumerate() {
                        let current_origin = actual.start_machine[axis] - actual.start_work[axis];
                        let previous_origin = previous.end_machine[axis] - previous.end_work[axis];
                        *coordinate += previous_origin - current_origin;
                    }
                }
                if self.actual.index > 0 {
                    let previous = posted[self.actual.index - 1].1;
                    let actual_angles = actual.start_rotary();
                    let actual_machine_angles = actual.start_machine_rotary();
                    let previous_angles = previous.end_rotary();
                    let previous_machine_angles = previous.end_machine_rotary();
                    for (axis, angle) in planned_start_rotary.iter_mut().enumerate() {
                        let current_origin = actual_machine_angles[axis] - actual_angles[axis];
                        let previous_origin = previous_machine_angles[axis] - previous_angles[axis];
                        *angle += previous_origin - current_origin;
                    }
                }
            }

            let pair = Pair {
                actual,
                expected,
                next_actual: posted
                    .get(self.actual.index + 1)
                    .map(|(_, segment)| *segment),
                next_expected: planned.motions.get(self.expected.index + 1),
                planned_start,
                planned_start_rotary,
                actual_progress: self.actual.progress,
                expected_progress: self.expected.progress,
            };
            let step = match pair.check(&planned.work_offset, tolerances) {
                Ok(step) => step,
                Err(issue) => {
                    if let Some(deviation) = issue.deviation {
                        self.max_deviation = self.max_deviation.max(deviation);
                    }
                    return Err(issue.at(Some(actual), expected_index));
                }
            };
            self.max_deviation = self.max_deviation.max(step.deviation);
            if matches!(step.expected, Advance::Finish) {
                planned_start = expected.end;
                planned_start_rotary = expected.end_rotary(planned_start_rotary);
            }
            self.actual.advance(step.actual);
            self.expected.advance(step.expected);
        }
    }
}

fn validate_inputs(planned: &PlannedProgram, tol: &Tolerances) -> Result<(), Mismatch> {
    if planned.schema != PLANNED_SCHEMA {
        return Err(Mismatch::new(
            "invalid_planned_schema",
            format!("Expected planned schema {PLANNED_SCHEMA}."),
        ));
    }
    if tol.schema != TOLERANCES_SCHEMA {
        return Err(Mismatch::new(
            "invalid_tolerance",
            format!("Expected tolerance schema {TOLERANCES_SCHEMA}."),
        ));
    }
    if [
        tol.position_mm,
        tol.rotary_deg,
        tol.chord_mm,
        tol.feed_percent,
        tol.rpm_percent,
    ]
    .into_iter()
    .any(|value| !value.is_finite() || value < 0.0)
        || tol.safe_z_mm.is_some_and(|z| !z.is_finite())
    {
        return Err(Mismatch::new(
            "invalid_tolerance",
            "Comparison tolerances must be finite and nonnegative. Safe Z must be finite.",
        ));
    }
    if planned.start_work.is_some_and(|start| !finite_point(start))
        || planned.start_a.is_some_and(|start| !start.is_finite())
        || planned.start_bc.into_iter().any(|angle| !angle.is_finite())
    {
        return Err(Mismatch::new(
            "invalid_planned_motion",
            "Planned start coordinates must be finite.",
        ));
    }
    if planned.tool_changes.iter().any(|change| {
        change.before_motion > planned.motions.len()
            || change
                .position_after_work
                .is_some_and(|point| !finite_point(point))
    }) || planned
        .tool_changes
        .windows(2)
        .any(|pair| pair[0].before_motion > pair[1].before_motion)
    {
        return Err(Mismatch::new(
            "invalid_planned_tool_change",
            "Planned tool changes must have ordered motion indices within the program.",
        ));
    }
    Ok(())
}

#[derive(Default)]
struct ToolChanges {
    actual: BTreeMap<usize, Vec<(u32, usize)>>,
    expected: BTreeMap<usize, Vec<(u32, Option<Xyz>)>>,
}

impl ToolChanges {
    fn new(
        interpreted: &InterpretedProgram,
        posted: &[(usize, &Segment)],
        planned: &PlannedProgram,
    ) -> Self {
        let mut changes = Self::default();
        if planned.tool_changes.is_empty() {
            return changes;
        }
        for event in &interpreted.events {
            if event.kind == EventKind::ToolChange {
                let before = posted.partition_point(|(index, _)| *index < event.before_segment);
                changes
                    .actual
                    .entry(before)
                    .or_default()
                    .push((event.tool.unwrap_or(0), event.line));
            }
        }
        for change in &planned.tool_changes {
            changes
                .expected
                .entry(change.before_motion)
                .or_default()
                .push((change.tool, change.position_after_work));
        }
        changes
    }

    fn check(
        &self,
        actual_cursor: &Cursor,
        expected_cursor: &Cursor,
    ) -> Result<(), (Mismatch, Option<usize>)> {
        let actual = if actual_cursor.fresh() {
            self.actual
                .get(&actual_cursor.index)
                .map_or(&[][..], Vec::as_slice)
        } else {
            &[]
        };
        let expected = if expected_cursor.fresh() {
            self.expected
                .get(&expected_cursor.index)
                .map_or(&[][..], Vec::as_slice)
        } else {
            &[]
        };
        let mismatch = actual
            .iter()
            .map(|(tool, _)| *tool)
            .zip(expected.iter().map(|(tool, _)| *tool))
            .position(|(actual, expected)| actual != expected);
        if mismatch.is_none() && actual.len() == expected.len() {
            return Ok(());
        }
        let index = mismatch.unwrap_or_else(|| actual.len().min(expected.len()));
        Err((
            Mismatch::new(
                "tool_change_mismatch",
                "Posted and planned tool changes differ at this motion boundary.",
            ),
            actual.get(index).map(|(_, line)| *line),
        ))
    }

    fn work_start(&self, motion: usize) -> Option<&Xyz> {
        self.expected.get(&motion)?.last()?.1.as_ref()
    }
}

struct Pair<'a> {
    actual: &'a Segment,
    expected: &'a PlannedMotion,
    next_actual: Option<&'a Segment>,
    next_expected: Option<&'a PlannedMotion>,
    planned_start: Xyz,
    planned_start_rotary: Xyz,
    actual_progress: Progress,
    expected_progress: Progress,
}

impl Pair<'_> {
    fn check(&self, default_offset: &str, tol: &Tolerances) -> Result<Step, Mismatch> {
        let actual = self.actual;
        let expected = self.expected;
        if !finite_point(expected.end)
            || expected.start.is_some_and(|start| !finite_point(start))
            || !finite_point(expected.end_rotary(self.planned_start_rotary))
            || [
                expected.feed_mm_min,
                expected.feed_deg_min,
                expected.inverse_time,
                expected.feed_per_rev,
                expected.rpm,
            ]
            .into_iter()
            .flatten()
            .any(|value| !value.is_finite() || value < 0.0)
        {
            return Err(Mismatch::new(
                "invalid_planned_motion",
                "Planned coordinates, feed and RPM must be finite. Feed and RPM must be nonnegative.",
            ));
        }
        if actual.interpolation != expected.interpolation {
            return Err(Mismatch::new(
                "interpolation_mismatch",
                "Posted and planned motions use different interpolation frames.",
            ));
        }
        let offset = expected.work_offset.as_deref().unwrap_or(default_offset);
        if !actual.work_offset.eq_ignore_ascii_case(offset) {
            return Err(Mismatch::new(
                "work_offset_mismatch",
                format!(
                    "Posted work offset {} differs from planned {offset}.",
                    actual.work_offset
                ),
            ));
        }
        if expected
            .tool
            .is_some_and(|tool| tool != actual.tool.unwrap_or(0))
        {
            return Err(Mismatch::new(
                "tool_mismatch",
                "Posted and planned tools differ.",
            ));
        }
        let actual_rpm = match actual.spindle_direction {
            SpindleDirection::Off => 0.0,
            SpindleDirection::Cw | SpindleDirection::Ccw => actual.spindle_rpm,
        };
        if !within_percent(Some(actual_rpm), expected.rpm, tol.rpm_percent) {
            return Err(Mismatch::new(
                "rpm_mismatch",
                "Posted and planned spindle speeds differ.",
            ));
        }
        if !within_percent(actual.feed_mm_min, expected.feed_mm_min, tol.feed_percent) {
            return Err(Mismatch::new(
                "feed_mismatch",
                "Posted and planned feeds differ.",
            ));
        }
        if !within_percent(actual.feed_deg_min, expected.feed_deg_min, tol.feed_percent)
            || !within_percent(actual.inverse_time, expected.inverse_time, tol.feed_percent)
            || !within_percent(actual.feed_per_rev, expected.feed_per_rev, tol.feed_percent)
        {
            return Err(Mismatch::new(
                "feed_mismatch",
                "Posted and planned rotary, inverse-time, or per-revolution feeds differ.",
            ));
        }

        let actual_kind = posted_kind(actual)?;
        let step = match (actual_kind, expected.kind) {
            (PlannedKind::Rapid, PlannedKind::Rapid) => self.rapid(tol),
            (PlannedKind::Feed, PlannedKind::Feed) => self.lines(tol.position_mm),
            (PlannedKind::Arc, PlannedKind::Arc) => self.arcs(tol.position_mm),
            (PlannedKind::Spline, PlannedKind::Spline) => self.splines(tol.position_mm),
            (PlannedKind::Feed, PlannedKind::Arc) => {
                let (arc, plane) = self.planned_arc()?;
                let (advance, deviation) = match_chord(
                    &arc,
                    plane,
                    arc_fraction(self.expected_progress),
                    line_point(self.actual_progress, actual.start_work),
                    actual.end_work,
                    self.more_posted_feeds(),
                    tol,
                )?;
                Ok(Step {
                    actual: Advance::Finish,
                    expected: advance,
                    deviation,
                })
            }
            (PlannedKind::Arc, PlannedKind::Feed) => {
                let (arc, plane) = self.posted_arc()?;
                let (advance, deviation) = match_chord(
                    &arc,
                    plane,
                    arc_fraction(self.actual_progress),
                    line_point(self.expected_progress, self.planned_start),
                    expected.end,
                    self.more_planned_feeds(),
                    tol,
                )?;
                Ok(Step {
                    actual: advance,
                    expected: Advance::Finish,
                    deviation,
                })
            }
            _ => Err(Mismatch::new(
                "motion_kind_mismatch",
                "Posted and planned motion kinds differ.",
            )),
        }?;
        self.check_rotaries(
            advance_fraction(&step.actual),
            advance_fraction(&step.expected),
            tol.rotary_deg,
        )?;
        Ok(step)
    }

    fn check_rotaries(
        &self,
        actual_to: f64,
        expected_to: f64,
        tolerance: f64,
    ) -> Result<(), Mismatch> {
        let actual_start = self.actual.start_rotary();
        let actual_end = self.actual.end_rotary();
        let expected_start = self.planned_start_rotary;
        let expected_end = self.expected.end_rotary(expected_start);
        for (actual, expected) in [
            (
                progress_fraction(self.actual_progress),
                progress_fraction(self.expected_progress),
            ),
            (actual_to, expected_to),
        ] {
            for (axis, name) in ['A', 'B', 'C'].into_iter().enumerate() {
                let actual = actual_start[axis] + actual * (actual_end[axis] - actual_start[axis]);
                let expected =
                    expected_start[axis] + expected * (expected_end[axis] - expected_start[axis]);
                if (actual - expected).abs() > tolerance {
                    return Err(Mismatch::new(
                        "rotary_position_mismatch",
                        format!(
                            "Posted {name} {actual:.6}° differs from planned {name} {expected:.6}°."
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    fn rapid(&self, tol: &Tolerances) -> Result<Step, Mismatch> {
        let actual = self.actual;
        let start_error = check_start(actual.start_work, self.planned_start, tol.position_mm)?;
        let deviation = distance(actual.end_work, self.expected.end);
        if deviation > tol.position_mm {
            return Err(Mismatch::position(
                "end_position_mismatch",
                "Posted rapid endpoint differs from the plan.",
                deviation,
            ));
        }
        if tol.safe_z_mm.is_some() && !actual.interpolation.is_joint() {
            return Err(Mismatch::new(
                "tcp_xyz_limits_require_ik",
                "TCP machine safe Z requires inverse kinematics.",
            ));
        }
        if let Some(safe_z) = tol.safe_z_mm
            && let Some(point) = below_safe_z(actual, safe_z)
        {
            return Err(Mismatch::new(
                "rapid_below_safe_z",
                format!(
                    "Posted rapid reaches machine Z {:.3} mm below the safe Z of {safe_z:.3} mm.",
                    point[2]
                ),
            ));
        }
        Ok(Step::finish(start_error.max(deviation)))
    }

    fn lines(&self, tolerance: f64) -> Result<Step, Mismatch> {
        let actual_start = line_point(self.actual_progress, self.actual.start_work);
        let expected_start = line_point(self.expected_progress, self.planned_start);
        let start_error = check_start(actual_start, expected_start, tolerance)?;
        let actual_end = self.actual.end_work;
        let expected_end = self.expected.end;
        let end_error = distance(actual_end, expected_end);
        if (end_error > tolerance || self.more_posted_feeds())
            && let Some((point, error)) =
                interior_projection(actual_end, expected_start, expected_end, tolerance)
        {
            let fraction = projection_fraction(point, self.planned_start, expected_end);
            return Ok(Step {
                actual: Advance::Finish,
                expected: Advance::Continue(Progress::Line(point, fraction)),
                deviation: start_error.max(error),
            });
        }
        if (end_error > tolerance || self.more_planned_feeds())
            && let Some((point, error)) =
                interior_projection(expected_end, actual_start, actual_end, tolerance)
        {
            let fraction = projection_fraction(point, self.actual.start_work, actual_end);
            return Ok(Step {
                actual: Advance::Continue(Progress::Line(point, fraction)),
                expected: Advance::Finish,
                deviation: start_error.max(error),
            });
        }
        if end_error <= tolerance {
            if actual_start == actual_end
                && expected_start == expected_end
                && self.actual.inverse_time.is_none()
                && self.expected.inverse_time.is_none()
                && let Some(step) =
                    self.split_rotary_line(actual_end, expected_end, start_error.max(end_error))
            {
                return Ok(step);
            }
            return Ok(Step::finish(start_error.max(end_error)));
        }
        Err(Mismatch::position(
            "path_deviation",
            "Posted feed leaves the planned line or travels in a different order.",
            // Compare the first endpoint along the overlapping spans, so a
            // harmless split does not inflate the reported deviation.
            distance_to_span(actual_end, expected_start, expected_end)
                .min(distance_to_span(expected_end, actual_start, actual_end))
                .max(start_error),
        ))
    }

    fn split_rotary_line(
        &self,
        actual_point: Xyz,
        expected_point: Xyz,
        deviation: f64,
    ) -> Option<Step> {
        let actual_end = self.actual.end_rotary();
        let expected_end = self.expected.end_rotary(self.planned_start_rotary);
        let remaining_fraction = |target, start, end, progress| {
            let fraction = projection_fraction(target, start, end);
            (progress_fraction(progress) < fraction && fraction < 1.0).then_some(fraction)
        };
        if let (Some(next), Some(fraction)) = (
            self.next_actual,
            remaining_fraction(
                actual_end,
                self.planned_start_rotary,
                expected_end,
                self.expected_progress,
            ),
        ) && matches!(posted_kind(next), Ok(PlannedKind::Feed))
            && next.work_offset == self.actual.work_offset
            && next.interpolation == self.actual.interpolation
            && next.feed_deg_min == self.actual.feed_deg_min
            && next.feed_per_rev == self.actual.feed_per_rev
            && distance(next.end_rotary(), expected_end) < distance(actual_end, expected_end)
        {
            return Some(Step {
                actual: Advance::Finish,
                expected: Advance::Continue(Progress::Line(expected_point, fraction)),
                deviation,
            });
        }
        if let (Some(next), Some(fraction)) = (
            self.next_expected,
            remaining_fraction(
                expected_end,
                self.actual.start_rotary(),
                actual_end,
                self.actual_progress,
            ),
        ) && next.kind == PlannedKind::Feed
            && next.work_offset == self.expected.work_offset
            && next.interpolation == self.expected.interpolation
            && next.op_id == self.expected.op_id
            && next.feed_deg_min == self.expected.feed_deg_min
            && next.feed_per_rev == self.expected.feed_per_rev
            && distance(next.end_rotary(expected_end), actual_end)
                < distance(expected_end, actual_end)
        {
            return Some(Step {
                actual: Advance::Continue(Progress::Line(actual_point, fraction)),
                expected: Advance::Finish,
                deviation,
            });
        }
        None
    }

    fn more_posted_feeds(&self) -> bool {
        let Some(next) = self.next_actual.filter(|next| {
            matches!(posted_kind(next), Ok(PlannedKind::Feed))
                && next.work_offset == self.actual.work_offset
                && next.interpolation == self.actual.interpolation
                && next.tool == self.actual.tool
                && next.feed_mm_min == self.actual.feed_mm_min
                && next.feed_deg_min == self.actual.feed_deg_min
                && next.feed_per_rev == self.actual.feed_per_rev
                && next.spindle_rpm == self.actual.spindle_rpm
        }) else {
            return false;
        };
        closer_successor(
            self.actual.end_work,
            next.end_work,
            self.expected.end,
            self.next_expected
                .filter(|motion| motion.kind == PlannedKind::Feed)
                .map(|motion| motion.end),
        )
    }

    fn more_planned_feeds(&self) -> bool {
        let Some(next) = self.next_expected.filter(|next| {
            next.kind == PlannedKind::Feed
                && next.work_offset == self.expected.work_offset
                && next.interpolation == self.expected.interpolation
                && next.start.is_none()
                && next.tool == self.expected.tool
                && next.feed_mm_min == self.expected.feed_mm_min
                && next.feed_deg_min == self.expected.feed_deg_min
                && next.feed_per_rev == self.expected.feed_per_rev
                && next.rpm == self.expected.rpm
                && next.op_id == self.expected.op_id
        }) else {
            return false;
        };
        closer_successor(
            self.expected.end,
            next.end,
            self.actual.end_work,
            self.next_actual
                .filter(|motion| matches!(posted_kind(motion), Ok(PlannedKind::Feed)))
                .map(|motion| motion.end_work),
        )
    }

    fn arcs(&self, tolerance: f64) -> Result<Step, Mismatch> {
        if !matches!(self.actual_progress, Progress::Start)
            || !matches!(self.expected_progress, Progress::Start)
        {
            return Err(Mismatch::new(
                "arc_mismatch",
                "The rest of a partially linearized arc must be represented by feed chords.",
            ));
        }
        let Some(actual_spec) = &self.actual.arc else {
            return Err(invalid_posted_arc());
        };
        let (actual, actual_plane) = self.posted_arc()?;
        let (expected, expected_plane) = self.planned_arc()?;
        if actual_plane != expected_plane
            || actual.sweep.signum() != expected.sweep.signum()
            || actual_spec.turns != self.expected.turns
        {
            return Err(Mismatch::new(
                "arc_mismatch",
                "Posted and planned arc planes, directions or turn counts differ.",
            ));
        }
        let start_error = check_start(self.actual.start_work, self.planned_start, tolerance)?;
        let end_error = distance(self.actual.end_work, self.expected.end);
        let [u, v, w] = plane_axes(actual_spec.plane);
        let center_error = chipwise_trig::hypot(
            actual.center[u] - expected.center[u],
            actual.center[v] - expected.center[v],
        );
        let radius_error = (actual.start_radius - expected.start_radius)
            .abs()
            .max((actual.end_radius - expected.end_radius).abs());
        let start_angle_error =
            (actual.start_angle - expected.start_angle + PI).rem_euclid(TAU) - PI;
        let angle_error = start_angle_error
            .abs()
            .max((start_angle_error + actual.sweep - expected.sweep).abs())
            .min(PI);
        let angle_displacement = actual
            .start_radius
            .max(actual.end_radius)
            .min(expected.start_radius.max(expected.end_radius))
            * (2.0 * chipwise_trig::sin(angle_error / 2.0));
        // For a short arc, endpoint rounding can shift the recovered center
        // without appreciably moving the interpolated path. Use a second
        // bound anchored at the starts, where the center difference cancels.
        // For every fraction t, separate rotation of the start-vector
        // difference, difference of rotation angles and radial drift.
        let start_delta = chipwise_trig::hypot(
            self.actual.start_work[u] - self.planned_start[u],
            self.actual.start_work[v] - self.planned_start[v],
        );
        let vector_delta = chipwise_trig::hypot(
            self.actual.start_work[u]
                - actual.center[u]
                - (self.planned_start[u] - expected.center[u]),
            self.actual.start_work[v]
                - actual.center[v]
                - (self.planned_start[v] - expected.center[v]),
        );
        let rotation_bound = |angle: f64| 2.0 * chipwise_trig::sin(angle.abs().min(PI) / 2.0);
        let anchored_bound = start_delta
            + rotation_bound(expected.sweep) * vector_delta
            + rotation_bound(actual.sweep - expected.sweep) * actual.start_radius
            + (actual.end_radius - actual.start_radius).abs()
            + (expected.end_radius - expected.start_radius).abs();
        let height_error = (self.actual.start_work[w] - self.planned_start[w])
            .abs()
            .max((self.actual.end_work[w] - self.expected.end[w]).abs());
        let deviation = chipwise_trig::hypot(
            (center_error + radius_error + angle_displacement).min(anchored_bound),
            height_error,
        )
        .max(start_error)
        .max(end_error);
        if deviation > tolerance {
            return Err(Mismatch::position(
                "arc_mismatch",
                "Posted arc geometry differs from the plan.",
                deviation,
            ));
        }
        Ok(Step::finish(deviation))
    }

    fn posted_arc(&self) -> Result<(ArcPath, Plane), Mismatch> {
        let actual = self.actual;
        let spec = actual.arc.as_ref().ok_or_else(invalid_posted_arc)?;
        ArcPath::new(
            actual.start_work,
            actual.end_work,
            spec.center_work,
            spec.plane,
            actual.kind == SegmentKind::ArcCw,
            spec.turns,
        )
        .map(|arc| (arc, spec.plane))
        .ok_or_else(invalid_posted_arc)
    }

    fn splines(&self, tolerance: f64) -> Result<Step, Mismatch> {
        let actual = self.actual.spline.as_ref().expect("spline motion kind");
        let expected = self.expected.spline.as_ref().filter(|curve| {
            let points = curve.controls_work;
            points.into_iter().all(finite_point)
                && points[0] == self.planned_start
                && points[3] == self.expected.end
        }).ok_or_else(|| Mismatch::new(
            "invalid_planned_spline",
            "Planned spline controls must be finite and start and end at the planned endpoints.",
        ))?;
        let deviation = actual.deviation_bound(expected);
        if deviation > tolerance {
            return Err(Mismatch::position(
                "spline_mismatch",
                "Posted cubic spline controls differ from the plan.",
                deviation,
            ));
        }
        Ok(Step::finish(deviation))
    }

    fn planned_arc(&self) -> Result<(ArcPath, Plane), Mismatch> {
        let arc = self.expected;
        let (Some(center), Some(plane), Some(direction)) = (arc.center, arc.plane, arc.direction)
        else {
            return Err(Mismatch::new(
                "invalid_planned_arc",
                "A planned arc requires a center, plane and direction.",
            ));
        };
        ArcPath::new(
            self.planned_start,
            arc.end,
            center,
            plane,
            direction == ArcDirection::Cw,
            arc.turns,
        )
        .map(|arc| (arc, plane))
        .ok_or_else(|| Mismatch::new("invalid_planned_arc", "Planned arc geometry is invalid."))
    }
}

fn posted_kind(segment: &Segment) -> Result<PlannedKind, Mismatch> {
    if segment.spline.is_some() {
        return Ok(PlannedKind::Spline);
    }
    match (segment.kind, segment.cycle_motion) {
        (SegmentKind::Rapid, _) | (SegmentKind::CycleDerived, Some(CycleMotion::Rapid)) => {
            Ok(PlannedKind::Rapid)
        }
        (SegmentKind::Feed, _) | (SegmentKind::CycleDerived, Some(CycleMotion::Feed)) => {
            Ok(PlannedKind::Feed)
        }
        (SegmentKind::ArcCw | SegmentKind::ArcCcw, _) => Ok(PlannedKind::Arc),
        _ => Err(Mismatch::new(
            "invalid_interpreted_motion",
            "Posted motion has no comparable geometry.",
        )),
    }
}

fn invalid_posted_arc() -> Mismatch {
    Mismatch::new(
        "invalid_interpreted_motion",
        "Posted arc geometry is invalid.",
    )
}

fn within_percent(actual: Option<f64>, expected: Option<f64>, percent: f64) -> bool {
    expected.is_none_or(|expected| {
        actual.is_some_and(|actual| {
            actual == expected
                || (expected > 0.0 && ((actual - expected) / expected).abs() <= percent / 100.0)
        })
    })
}

fn check_start(actual: Xyz, expected: Xyz, tolerance: f64) -> Result<f64, Mismatch> {
    let deviation = distance(actual, expected);
    if deviation <= tolerance {
        return Ok(deviation);
    }
    Err(Mismatch::position(
        "start_position_mismatch",
        "Posted and planned motion starts differ.",
        deviation,
    ))
}

fn line_point(progress: Progress, start: Xyz) -> Xyz {
    match progress {
        Progress::Line(point, _) => point,
        _ => start,
    }
}

fn progress_fraction(progress: Progress) -> f64 {
    match progress {
        Progress::Start => 0.0,
        Progress::Line(_, fraction) | Progress::Arc(fraction) => fraction,
    }
}

fn advance_fraction(advance: &Advance) -> f64 {
    match advance {
        Advance::Finish => 1.0,
        Advance::Continue(progress) => progress_fraction(*progress),
    }
}

fn arc_fraction(progress: Progress) -> f64 {
    match progress {
        Progress::Arc(fraction) => fraction,
        _ => 0.0,
    }
}

fn closer_successor(end: Xyz, next: Xyz, target: Xyz, following_target: Option<Xyz>) -> bool {
    let next_error = distance(next, target);
    next_error < distance(end, target)
        && following_target.is_none_or(|following| next_error < distance(next, following))
}

fn match_chord(
    arc: &ArcPath,
    plane: Plane,
    start: f64,
    line_start: Xyz,
    line_end: Xyz,
    closer_successor: bool,
    tol: &Tolerances,
) -> Result<(Advance, f64), Mismatch> {
    let arc_start = arc.point(start);
    let start_error = distance(arc_start, line_start);
    if start == 0.0 && start_error > tol.position_mm {
        return Err(Mismatch::position(
            "start_position_mismatch",
            "Linearized arc starts away from the planned start.",
            start_error,
        ));
    }
    let arc_end = arc.point(1.0);
    let end_error = distance(arc_end, line_end);
    let remaining_angle = (1.0 - start) * arc.sweep.abs();

    // An adjacent chord that comes closer to the endpoint keeps dense
    // sequences from finishing early. No chord can span over a half-turn.
    const ANGULAR_ROUNDOFF: f64 = 1e-12;
    let (end, advance) = if !closer_successor
        && end_error <= tol.position_mm
        && remaining_angle <= PI + ANGULAR_ROUNDOFF
    {
        (1.0, Advance::Finish)
    } else {
        let [u, v, _] = plane_axes(plane);
        let end_angle =
            chipwise_trig::atan2(line_end[v] - arc.center[v], line_end[u] - arc.center[u]);
        let current_angle = arc.start_angle + start * arc.sweep;
        let delta = ((end_angle - current_angle) * arc.sweep.signum()).rem_euclid(TAU);
        let end = start + delta / arc.sweep.abs();
        if (end - 1.0).abs() * arc.sweep.abs() <= ANGULAR_ROUNDOFF {
            return Err(Mismatch::position(
                "end_position_mismatch",
                "Linearized arc endpoint differs from the planned endpoint.",
                end_error,
            ));
        }
        if delta <= ANGULAR_ROUNDOFF || delta > PI + ANGULAR_ROUNDOFF || end >= 1.0 {
            return Err(Mismatch::new(
                "chord_order_mismatch",
                "Linearized arc chords must advance in sweep order and reach the planned endpoint.",
            ));
        }
        (end, Advance::Continue(Progress::Arc(end)))
    };
    let angle = arc.sweep.abs() * (end - start);
    let radius = arc.start_radius.max(arc.end_radius);
    let sagitta = radius * (2.0 * chipwise_trig::sin(angle / 4.0).powi(2));
    // The arc radius and helical coordinate interpolate with sweep angle.
    // A varying radius adds a bounded term to the circular sagitta.
    let radius_slope_error =
        (arc.end_radius - arc.start_radius).abs() * (end - start) * chipwise_trig::sin(angle / 2.0)
            / 2.0;
    let deviation =
        sagitta + radius_slope_error + start_error.max(distance(arc.point(end), line_end));
    if deviation > tol.chord_mm {
        return Err(Mismatch::position(
            "chord_deviation",
            "Linearized arc exceeds the configured chord tolerance.",
            deviation,
        ));
    }
    Ok((advance, deviation))
}

fn finite_point(point: Xyz) -> bool {
    point.into_iter().all(f64::is_finite)
}

fn distance(a: Xyz, b: Xyz) -> f64 {
    chipwise_trig::hypot(chipwise_trig::hypot(a[0] - b[0], a[1] - b[1]), a[2] - b[2]).min(f64::MAX)
}

fn projection_fraction(point: Xyz, start: Xyz, end: Xyz) -> f64 {
    let length = distance(start, end);
    if length == 0.0 {
        return 0.0;
    }
    (0..3)
        .map(|axis| (point[axis] - start[axis]) / length * ((end[axis] - start[axis]) / length))
        .sum()
}

fn interpolate(start: Xyz, end: Xyz, fraction: f64) -> Xyz {
    std::array::from_fn(|axis| start[axis] + (end[axis] - start[axis]) * fraction)
}

fn interior_projection(point: Xyz, start: Xyz, end: Xyz, tolerance: f64) -> Option<(Xyz, f64)> {
    let fraction = projection_fraction(point, start, end);
    if !(0.0 < fraction && fraction < 1.0) {
        return None;
    }
    let projection = interpolate(start, end, fraction);
    let error = distance(point, projection);
    (error <= tolerance).then_some((projection, error))
}

fn distance_to_span(point: Xyz, start: Xyz, end: Xyz) -> f64 {
    let fraction = projection_fraction(point, start, end).clamp(0.0, 1.0);
    distance(point, interpolate(start, end, fraction))
}

struct Step {
    actual: Advance,
    expected: Advance,
    deviation: f64,
}

impl Step {
    fn finish(deviation: f64) -> Self {
        Self {
            actual: Advance::Finish,
            expected: Advance::Finish,
            deviation,
        }
    }
}

struct Mismatch {
    code: &'static str,
    message: String,
    deviation: Option<f64>,
}

impl Mismatch {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            deviation: None,
        }
    }

    fn position(code: &'static str, message: &'static str, deviation: f64) -> Self {
        Self {
            code,
            message: message.into(),
            deviation: Some(deviation),
        }
    }

    fn at(self, actual: Option<&Segment>, planned_motion: Option<usize>) -> Divergence {
        Divergence {
            code: self.code.into(),
            message: self.message,
            line: actual.map(|segment| segment.line),
            planned_motion,
            xyz: actual.map(|segment| segment.end_work),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{Arc, Event, PlannedToolChange};

    fn segment(kind: SegmentKind, start: Xyz, end: Xyz) -> Segment {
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
            start_bc: [0.; 2],
            end_bc: [0.; 2],
            start_machine_bc: [0.; 2],
            end_machine_bc: [0.; 2],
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
            spindle_rpm: 6000.0,
            spindle_direction: SpindleDirection::Cw,
            tool: Some(3),
            tool_length_offset: None,
            work_offset: "G54".into(),
            coolant: Default::default(),
            line: 1,
            cycle: None,
            cycle_motion: None,
            dwell_seconds: None,
        }
    }

    fn motion(kind: PlannedKind, end: Xyz) -> PlannedMotion {
        PlannedMotion {
            kind,
            start: None,
            end,
            end_a: None,
            end_bc: None,
            interpolation: Default::default(),
            center: None,
            plane: None,
            direction: None,
            spline: None,
            turns: 1,
            feed_mm_min: Some(100.0),
            feed_deg_min: None,
            inverse_time: None,
            feed_per_rev: None,
            rpm: Some(6000.0),
            tool: Some(3),
            op_id: None,
            work_offset: None,
        }
    }

    #[test]
    fn g5_comparison_detects_changed_interior_controls() {
        let at = [8.0, 0.0, 0.0];
        let curve = crate::contract::Cubic {
            controls_work: [[0.0; 3], [1.0, 4.0, 0.0], [7.0, 4.0, 0.0], at],
        };
        let plan = PlannedProgram {
            start_work: Some([0.0; 3]),
            motions: vec![PlannedMotion {
                spline: Some(curve),
                rpm: None,
                tool: None,
                ..motion(PlannedKind::Spline, at)
            }],
            ..PlannedProgram::default()
        };
        let source = "G17 G90 G94\nG5 X8 Y0 I1 J4 P-1 Q4 F100\nM2";
        let verify = |text| {
            let parsed =
                crate::linuxcnc::interpret(text, &crate::contract::MachineConfig::default());
            compare(&parsed, &plan, &Tolerances::default())
        };
        assert!(verify(source).matches);
        let mismatch = verify(&source.replace("Q4", "Q5"))
            .first_divergence
            .unwrap();
        assert_eq!(mismatch.code, "spline_mismatch");
    }

    fn lines(x: impl IntoIterator<Item = f64>) -> InterpretedProgram {
        let mut start = [0.0; 3];
        let segments = x
            .into_iter()
            .map(|x| {
                let end = [x, 0.0, 0.0];
                let line = segment(SegmentKind::Feed, start, end);
                start = end;
                line
            })
            .collect();
        InterpretedProgram {
            segments,
            ..Default::default()
        }
    }

    #[test]
    fn compares_unwrapped_rotary_travel_and_coordinated_progress() {
        use crate::{
            contract::{MachineConfig, RotaryAxis},
            linuxcnc::interpret,
        };

        let machine = MachineConfig {
            rotary_a: Some(RotaryAxis::default()),
            ..Default::default()
        };
        let mut plan = PlannedProgram {
            motions: vec![
                PlannedMotion {
                    end_a: Some(360.0),
                    ..motion(PlannedKind::Rapid, [0.0; 3])
                },
                PlannedMotion {
                    end_a: Some(540.0),
                    feed_mm_min: None,
                    feed_deg_min: Some(90.0),
                    ..motion(PlannedKind::Feed, [0.0; 3])
                },
                PlannedMotion {
                    end_a: Some(720.0),
                    ..motion(PlannedKind::Feed, [4.0, 0.0, 0.0])
                },
            ],
            ..Default::default()
        };
        plan.motions[0].feed_mm_min = None;
        plan.motions[0].rpm = None;
        let source = "T3 M6 S6000 M3\nG0 A360\nG1 A450 F90\nA540\nX2 A630 F100\nX4 A720\nM30";
        let actual = interpret(source, &machine);
        let tolerances = Tolerances::default();
        let result = compare(&actual, &plan, &tolerances);
        assert!(result.matches, "{result:?}");

        let incorrect_progress = interpret(&source.replace("X2 A630", "X2 A620"), &machine);
        let mismatch = compare(&incorrect_progress, &plan, &tolerances)
            .first_divergence
            .unwrap();
        assert_eq!(mismatch.code, "rotary_position_mismatch");
        assert_eq!(mismatch.line, Some(5));

        let incorrect_turn = interpret(&source.replace("G0 A360", "G0 A720"), &machine);
        let mismatch = compare(&incorrect_turn, &plan, &tolerances)
            .first_divergence
            .unwrap();
        assert_eq!(mismatch.code, "rotary_position_mismatch");
        assert_eq!(mismatch.line, Some(2));
    }

    #[test]
    fn matches_collinear_splits_and_merges_near_endpoints() {
        for (posted, planned) in [
            (&[4.0, 9.999, 10.0][..], &[10.0][..]),
            (&[10.0][..], &[4.0, 9.999, 10.0][..]),
        ] {
            let actual = lines(posted.iter().copied());
            let plan = PlannedProgram {
                motions: planned
                    .iter()
                    .map(|&x| motion(PlannedKind::Feed, [x, 0.0, 0.0]))
                    .collect(),
                ..Default::default()
            };
            let result = compare(&actual, &plan, &Tolerances::default());
            assert!(result.matches, "{result:?}");
            assert!(result.max_deviation_mm < 1e-12);
        }
    }

    #[test]
    fn tcp_and_bc_comparison_requires_the_planned_frame_and_rotary_path() {
        use crate::contract::{Interpolation, MachineConfig, RotaryAxis, TcpCodes};

        let machine = MachineConfig {
            rotary_b: Some(RotaryAxis::default()),
            rotary_c: Some(RotaryAxis::default()),
            tcp: Some(TcpCodes::default()),
            ..Default::default()
        };
        let actual = crate::linuxcnc::interpret_with_tcp_frames(
            "T3 M6 S6000 M3\nG0 X2 B30\nG43.4 G1 X10 C90 F100\nM30",
            &machine,
            |[x, y, z], _, _, _| Ok([x + 5., y, z]),
        );
        let mut planned = PlannedProgram {
            start_work: Some([0.; 3]),
            tool_changes: vec![PlannedToolChange {
                before_motion: 0,
                tool: 3,
                position_after_work: None,
            }],
            motions: vec![
                PlannedMotion {
                    end_bc: Some([30., 0.]),
                    feed_mm_min: None,
                    ..motion(PlannedKind::Rapid, [2., 0., 0.])
                },
                PlannedMotion {
                    start: Some([7., 0., 0.]),
                    end_bc: Some([30., 90.]),
                    interpolation: Interpolation::Tcp,
                    ..motion(PlannedKind::Feed, [10., 0., 0.])
                },
            ],
            ..Default::default()
        };
        let compare_plan = |plan: &PlannedProgram| compare(&actual, plan, &Tolerances::default());
        let result = compare_plan(&planned);
        assert!(result.matches, "{result:?}");
        planned.motions[1].interpolation = Interpolation::Joint;
        assert_eq!(
            compare_plan(&planned).first_divergence.unwrap().code,
            "interpolation_mismatch"
        );
        planned.motions[1].interpolation = Interpolation::Tcp;
        planned.motions[1].end_bc = Some([30., 450.]);
        assert_eq!(
            compare_plan(&planned).first_divergence.unwrap().code,
            "rotary_position_mismatch"
        );
        planned.motions[1].start = None;
        assert_eq!(
            compare_plan(&planned).first_divergence.unwrap().code,
            "planned_reframe_required"
        );
    }

    #[test]
    fn short_arcs_compare_the_trace_when_rounded_endpoints_shift_the_center() {
        let start = [0., 0., 0.];
        let end = [0.04, 0., 0.];
        let center = [0.02, 4.02, 0.];
        let mut posted_arc = segment(SegmentKind::ArcCcw, start, end);
        posted_arc.arc = Some(Arc {
            center_work: center,
            center_machine: center,
            plane: Plane::Xy,
            turns: 1,
            sweep_radians: ArcPath::new(start, end, center, Plane::Xy, false, 1)
                .unwrap()
                .sweep,
        });
        let actual = InterpretedProgram {
            segments: vec![posted_arc],
            ..Default::default()
        };
        let plan = PlannedProgram {
            start_work: Some(start),
            motions: vec![PlannedMotion {
                center: Some([0.02, 4., 0.]),
                plane: Some(Plane::Xy),
                direction: Some(ArcDirection::Ccw),
                ..motion(PlannedKind::Arc, end)
            }],
            ..Default::default()
        };
        let result = compare(&actual, &plan, &Tolerances::default());
        assert!(result.matches, "{result:?}");
        assert!(result.max_deviation_mm < 0.001);
    }

    #[test]
    fn matches_a_helical_arc_and_its_linearization_in_both_directions() {
        let start = [0.0, 0.0, 2.0];
        let end = [2.0, -1.0, 0.0];
        let center = [0.0; 3];
        let plane = Plane::Zx;
        let arc = ArcPath::new(start, end, center, plane, false, 1).unwrap();
        let mut posted_arc = segment(SegmentKind::ArcCcw, start, end);
        posted_arc.arc = Some(Arc {
            center_work: center,
            center_machine: center,
            plane,
            turns: 1,
            sweep_radians: arc.sweep,
        });
        let mut from = start;
        let mut posted_chords = Vec::new();
        let mut planned_chords = Vec::new();
        for fraction in (1..12).map(|i| f64::from(i) / 12.0).chain([0.999, 1.0]) {
            let to = arc.point(fraction);
            posted_chords.push(segment(SegmentKind::Feed, from, to));
            planned_chords.push(motion(PlannedKind::Feed, to));
            from = to;
        }
        let planned_arc = PlannedMotion {
            center: Some(center),
            plane: Some(plane),
            direction: Some(ArcDirection::Ccw),
            ..motion(PlannedKind::Arc, end)
        };
        for (segments, motions) in [
            (posted_chords, vec![planned_arc.clone()]),
            (vec![posted_arc.clone()], planned_chords),
            (vec![posted_arc], vec![planned_arc.clone()]),
        ] {
            let actual = InterpretedProgram {
                segments,
                ..Default::default()
            };
            let plan = PlannedProgram {
                motions,
                ..Default::default()
            };
            let result = compare(&actual, &plan, &Tolerances::default());
            assert!(result.matches, "{result:?}");
            assert!(result.max_deviation_mm < 0.01);
        }
        let actual = InterpretedProgram {
            segments: vec![segment(SegmentKind::Feed, start, end)],
            ..Default::default()
        };
        let plan = PlannedProgram {
            motions: vec![planned_arc],
            ..Default::default()
        };
        let result = compare(&actual, &plan, &Tolerances::default());
        assert_eq!(result.first_divergence.unwrap().code, "chord_deviation");
        assert!((result.max_deviation_mm - (2.0 - 2.0_f64.sqrt())).abs() < 1e-12);
    }

    #[test]
    fn does_not_accept_a_reversed_or_shortened_path() {
        let actual = lines([0.25, 0.1, 1.0]);
        let plan = PlannedProgram {
            motions: vec![motion(PlannedKind::Feed, [1.0, 0.0, 0.0])],
            ..Default::default()
        };
        let result = compare(&actual, &plan, &Tolerances::default());
        assert_eq!(result.first_divergence.unwrap().code, "path_deviation");
        let actual = lines([0.25]);
        let result = compare(&actual, &plan, &Tolerances::default());
        assert_eq!(
            result.first_divergence.unwrap().code,
            "missing_interpreted_motion"
        );
        assert_eq!(result.unmatched_planned, 1);
    }

    #[test]
    fn lateral_rapid_respects_machine_safe_z() {
        let mut rapid = segment(SegmentKind::Rapid, [0.0; 3], [1.0, 0.0, 0.0]);
        rapid.start_machine[2] = -2.0;
        rapid.end_machine[2] = -2.0;
        let actual = InterpretedProgram {
            segments: vec![rapid],
            ..Default::default()
        };
        let mut plan = PlannedProgram {
            motions: vec![motion(PlannedKind::Rapid, [1.0, 0.0, 0.0])],
            ..Default::default()
        };
        let tol = Tolerances {
            safe_z_mm: Some(0.0),
            ..Default::default()
        };
        let result = compare(&actual, &plan, &tol);
        assert_eq!(result.first_divergence.unwrap().code, "rapid_below_safe_z");
        plan.start_work = Some([-1.0, 0.0, 0.0]);
        let result = compare(&actual, &plan, &tol);
        assert_eq!(
            result.first_divergence.unwrap().code,
            "start_position_mismatch"
        );
    }

    #[test]
    fn checks_tool_events_at_synchronized_boundaries_and_rebases_work_coordinates() {
        let mut actual = lines([1.0, 2.0]);
        let switch = segment(SegmentKind::Feed, [-8.0, 0.0, 0.0], [-7.0, 0.0, 0.0]);
        actual.segments[1] = Segment {
            start_machine: [2.0, 0.0, 0.0],
            end_machine: [3.0, 0.0, 0.0],
            work_offset: "G55".into(),
            ..switch
        };
        actual.segments.insert(
            1,
            segment(SegmentKind::Feed, [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]),
        );
        actual.events.push(Event {
            kind: EventKind::ToolChange,
            line: 4,
            before_segment: 2,
            tool: Some(3),
            ..Default::default()
        });
        actual.events.push(Event {
            kind: EventKind::ToolChange,
            line: 8,
            before_segment: 3,
            tool: None,
            ..Default::default()
        });
        let mut plan = PlannedProgram {
            motions: vec![
                motion(PlannedKind::Feed, [2.0, 0.0, 0.0]),
                PlannedMotion {
                    work_offset: Some("G55".into()),
                    ..motion(PlannedKind::Feed, [-7.0, 0.0, 0.0])
                },
            ],
            tool_changes: vec![
                PlannedToolChange {
                    before_motion: 1,
                    tool: 3,
                    position_after_work: None,
                },
                PlannedToolChange {
                    before_motion: 2,
                    tool: 0,
                    position_after_work: None,
                },
            ],
            ..Default::default()
        };
        let result = compare(&actual, &plan, &Tolerances::default());
        assert!(result.matches, "{result:?}");
        plan.tool_changes[0].before_motion = 0;
        let result = compare(&actual, &plan, &Tolerances::default());
        assert_eq!(
            result.first_divergence.unwrap().code,
            "tool_change_mismatch"
        );
    }

    #[test]
    fn records_matched_diverged_and_unvisited_operations() {
        let mut actual = lines([1.0, 2.0, 3.0]);
        actual.segments[1].spindle_direction = SpindleDirection::Off;
        let plan = PlannedProgram {
            motions: ["op-a", "op-b", "op-c"]
                .into_iter()
                .enumerate()
                .map(|(i, op_id)| PlannedMotion {
                    op_id: Some(op_id.into()),
                    ..motion(PlannedKind::Feed, [(i + 1) as f64, 0.0, 0.0])
                })
                .collect(),
            ..Default::default()
        };
        let result = compare(&actual, &plan, &Tolerances::default());
        assert_eq!(result.first_divergence.unwrap().code, "rpm_mismatch");
        assert_eq!(result.operations["op-a"], OperationStatus::Matched);
        assert_eq!(result.operations["op-b"], OperationStatus::Diverged);
        assert_eq!(result.operations["op-c"], OperationStatus::Unmatched);
        assert_eq!(
            (result.unmatched_planned, result.unmatched_interpreted),
            (2, 2)
        );
    }
}
