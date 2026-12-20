//! Independent interpretation and reconciliation of the emitted NC blocks.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

use chipwise_gcode::{
    contract::{
        Arc, CutterCompensation, EventKind, Interpolation, MachineConfig, Segment, Severity,
        SpindleDirection,
    },
    linuxcnc::{
        BlockTrace, ControllerState, TracedProgram, interpret_stretch_with_tcp_kinematics,
        source_lines,
    },
};
use chipwise_kinematics::{
    AXIS_DEPARTURE_TOLERANCE_DEG, LoweredItem, Point, Pose, add, axis_departure_deg, cross, dot,
    norm, rotate, scale, sub,
};
use chipwise_toolpath::{CompensationChange, MoveKind, RepositionReason};
use serde::Serialize;

use super::{
    AxisDeparture, Checks, CutFeeds, DecodedMove, Error, ErrorKind, OperationHeights, Request,
    TcpMove, abc, commanded_config,
    curve::{Curve, arc_error_bound, plane_axes},
    emit::{Piece, Plan, Rate, SYNC_PITCH_FORMAT, Stretch, error, move_semantic},
    joints, pivot, xyz,
};

const NUMERIC: f64 = 1e-8;
const ROTARY_SECONDS: f64 = 1e-5;

pub(super) fn xyz_rapid_floor(request: &Request<'_>, operation: usize) -> Option<f64> {
    request
        .lowering_options?
        .xyz_rapid_floor(request.setup, &request.lowered.ops[operation].0)
}

/// Hold a decoded rapid to its operation's clearance.
///
/// A block that turns no rotary moves the tool over the part in a straight
/// line at one tool axis, as a fixed-axis machine does, whatever holds the
/// part or the tool at that angle. Such a block that crosses its axis with
/// the tip below the operation's floors needs the linker's certificate. The
/// floors are part-frame planes ([chipwise_kinematics::LowerOptions::rapid_floors]),
/// and the block is measured where it commands the tip: its words are the
/// tip itself with TCP on or on a fixed-axis machine, and the linear axes
/// behind the pivot otherwise.
///
/// A block that turns a rotary is not fixed-axis motion. Lowering clears
/// each turn against the scene pose by pose, and the checks on index turns,
/// tool-change positioning and travel stay with it.
fn rapid_clearance(
    request: &Request<'_>,
    plan: &Plan<'_>,
    piece: &Piece,
    segment: &Segment,
    motion: &TcpMove,
) -> Result<(), String> {
    let Some(options) = request.lowering_options else {
        return Ok(());
    };
    let operation = &request.lowered.ops[motion.op].0;
    if !segment.is_rapid()
        || !options.rapid_clearance_by_op.contains_key(operation)
        || segment.start_rotary() != segment.end_rotary()
        || motion
            .tag
            .as_ref()
            .is_some_and(|tag| tag.rapid_clearance_certified)
    {
        return Ok(());
    }
    let tool = plan.tool_table[motion.tool];
    let gauge = plan
        .posted
        .gauge_lengths
        .get(&tool.number)
        .copied()
        .unwrap_or_default();
    let kin = plan.kin.as_ref();
    // The planned angles of the lowered move, which the decoded ones are
    // checked against: rounding a rotary word must not move the floor.
    let angles = piece
        .fraction
        .map(|f| pivot::angles_at(abc(motion.from), abc(motion.to), f));
    // A work-frame direction as the block's linear words state it.
    let commanded = |direction: Point, angles: Point| {
        if plan.pivot {
            sub(
                pivot::carriage(kin, direction, angles, gauge),
                pivot::carriage(kin, [0.0; 3], angles, gauge),
            )
        } else {
            direction
        }
    };
    let quantum = plan.linear_format.quantum();
    let axis = kin
        .forward_with_gauge(joints([0.0; 3], angles[0]), gauge)
        .axis;
    let along = commanded(axis, angles[0]);
    let travel = sub(segment.end_work, segment.start_work);
    // Along one word an axial move changes no other word. Along several,
    // each end reads back within the rounding budget of its lowered tip.
    let crosses = if along.into_iter().filter(|word| *word != 0.0).count() == 1 {
        (0..3).any(|i| along[i] == 0.0 && travel[i] != 0.0)
    } else {
        norm(sub(travel, scale(along, dot(travel, along)))) > 2.0 * plan.posted.checks.rounding_mm
    };
    if !crosses {
        return Ok(());
    }
    let mut floors = 0;
    let mut deficit = 0.0_f64;
    for (words, angles) in [segment.start_work, segment.end_work]
        .into_iter()
        .zip(angles)
    {
        let pose = kin.forward_with_gauge(joints(words, angles), gauge);
        let tip = if plan.pivot { pose.tip } else { words };
        let tip = chipwise_geom::Point3::from_array(plan.frame.part_point(tip));
        let Some(axis) = chipwise_geom::Unit3::new(plan.frame.part_vector(pose.axis).into()) else {
            return Err("Rapid has no tool axis to measure its clearance along".into());
        };
        for floor in options.rapid_floors(operation, axis) {
            // A tip on the plane reads back within half a quantum of it in
            // each word.
            let normal = plan.frame.work_vector(floor.normal.get().to_array());
            let rounding: f64 = commanded(normal, angles)
                .into_iter()
                .map(|component| 0.5 * quantum * component.abs())
                .sum();
            floors += 1;
            deficit = deficit.max(floor.deficit(tip) - rounding);
        }
    }
    if floors == 0 {
        return Err("Rapid is held to a clearance the setup does not bound".into());
    }
    if deficit > NUMERIC {
        return Err(format!(
            "Rapid across the tool axis {deficit:.4} mm below its clearance has no clearance certificate"
        ));
    }
    Ok(())
}

pub(super) struct Evidence {
    pub checks: Checks,
    /// The largest departure from the planned axis in the stretch, and the
    /// first line beyond tolerance, which the joined program combines.
    pub axis: (Option<AxisDeparture>, Option<usize>),
    pub mapping: Vec<DecodedMove>,
    pub spindle_speeds_rpm: Vec<Vec<f64>>,
    pub cut_feeds: Vec<CutFeeds>,
    pub operation_heights: Vec<OperationHeights>,
    pub decoded: TracedProgram,
}

/// What reading back one stretch of a program hands the next: the
/// controller states of the readback and of the read from the machine's
/// own start, and the path blend in force and the last move ended in.
/// `None` states are the program's start.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Readback {
    state: Option<ControllerState>,
    axis: Option<ControllerState>,
    blend_mm: f64,
    incoming_blend_mm: f64,
}

/// A stretch read back from `entry`, the state it leaves, and whether the
/// program ended in it. The exit is `None` where the program cannot be
/// cut after the stretch.
pub(super) struct Decoded {
    pub traced: TracedProgram,
    pub exit: Option<ControllerState>,
    pub ended: bool,
}

fn record_heights(heights: &mut OperationHeights, segment: &Segment, local_retract: bool) {
    let [_, _, start_z] = segment.start_work;
    let [_, _, end_z] = segment.end_work;
    if segment.is_rapid() && start_z == end_z && segment.start_work[..2] != segment.end_work[..2] {
        let clearance = &mut heights.clearance_z_mm;
        *clearance = Some(clearance.map_or(end_z, |previous| previous.max(end_z)));
    }
    if local_retract && end_z > start_z {
        let retract = &mut heights.retract_z_mm;
        *retract = Some(retract.map_or(end_z, |previous| previous.max(end_z)));
    }
}

/// The withdrawals of an XYZ program, followed from move to move.
#[derive(Default)]
struct Withdrawals {
    /// The operation and end point of the last move that cut or withdrew
    /// from a cut.
    from_cut: Option<(usize, [f64; 3])>,
}

impl Withdrawals {
    /// Record a decoded move of operation `op`, lowered as `semantic`, in the
    /// operation's heights. A `transfer` lifts the tool for the setup or for
    /// the move to an operation's start, not out of the operation's own cut.
    ///
    /// The lift at the start of a same-tool transfer establishes its traverse
    /// plane, and the setup withdrawal belongs to the setup. The operation's
    /// own retract occurs in its path. A withdrawal leaves a cut straight up
    /// the tool axis: it feeds while it is beside stock and rapids the rest,
    /// or rapids all of it through air. Each part of it is the retract, and
    /// the fed part is all of it where it already reaches the operation's
    /// retract plane. A rapid after a canned cycle's return is not: the
    /// cycle's own return plane is its retract.
    fn record(
        &mut self,
        heights: &mut [OperationHeights],
        op: usize,
        semantic: MoveKind,
        transfer: bool,
        segment: &Segment,
    ) {
        let upward = segment.end_work[2] > segment.start_work[2]
            && segment.start_work[..2] == segment.end_work[..2];
        let leaves_cut = self.from_cut == Some((op, segment.start_work));
        let withdraws = upward
            && segment.cycle.is_none()
            && match semantic {
                MoveKind::Retract => true,
                MoveKind::Lead | MoveKind::Rapid => leaves_cut,
                _ => false,
            };
        let local_retract = (semantic == MoveKind::Retract || withdraws) && !transfer;
        record_heights(&mut heights[op], segment, local_retract);
        // An isolated axial lead can be an approach. It cannot start a
        // withdrawal chain without an incoming cutting move.
        let cuts = segment.cycle.is_none()
            && semantic.is_cutting()
            && !(semantic == MoveKind::Lead && upward);
        self.from_cut = ((cuts || withdraws) && !transfer).then_some((op, segment.end_work));
    }
}

pub(super) fn decode(
    plan: &Plan<'_>,
    text: &str,
    entry: Option<&ControllerState>,
    last: bool,
) -> Decoded {
    decode_from(plan, text, &plan.posted.machine_config, entry, last)
}

fn decode_from(
    plan: &Plan<'_>,
    text: &str,
    config: &MachineConfig,
    entry: Option<&ControllerState>,
    last: bool,
) -> Decoded {
    let gauge = |tool: Option<u32>| {
        tool.and_then(|t| plan.posted.gauge_lengths.get(&t))
            .copied()
            .unwrap_or_default()
    };
    let mut trace = BlockTrace::default();
    let stretch = interpret_stretch_with_tcp_kinematics(
        text,
        config,
        entry,
        last,
        Some(&mut trace),
        |point, angles, entering, tool| {
            let j = joints(point, angles);
            let length = gauge(tool);
            let point = if entering {
                plan.kin.forward_with_gauge(j, length).tip
            } else {
                xyz(plan.kin.joints_for_tip(point, j, length))
            };
            if point.into_iter().all(f64::is_finite) {
                Ok(point)
            } else {
                Err("Non-finite TCP frame transition".into())
            }
        },
        |tip, axis, near, rotary_offset, carriage_offset, tool| {
            let length = gauge(tool);
            let j = plan.kin.joints_for_tip(tip, joints(tip, near), length);
            plan.kin
                .inverse_with_machine_offsets(
                    Pose { tip, axis },
                    j,
                    length,
                    joints(carriage_offset, rotary_offset),
                )
                .map(|result| abc(result.best))
                .map_err(|err| err.to_string())
        },
    );
    Decoded {
        traced: TracedProgram {
            program: stretch.program,
            trace,
        },
        exit: stretch.exit,
        ended: stretch.ended,
    }
}

/// Read back one stretch of a program from `carry`, the state the stretch
/// before it left. The exit is `None` where the program cannot be cut
/// after the stretch.
pub(super) fn verify(
    request: &Request<'_>,
    plan: &Plan<'_>,
    text: &str,
    stretch: Stretch,
    carry: &Readback,
) -> Result<(Evidence, Option<Readback>), Error> {
    let Decoded {
        traced: readback,
        exit,
        ended,
    } = decode(plan, text, carry.state.as_ref(), stretch.last);
    let decoded = &readback.program;
    let fail = |line, message: String| located(request, plan, line, ErrorKind::Readback, message);
    // The nominal M6 arrival may already be at its target. Check explicit
    // positioning and return blocks even when they decode to no motion.
    let mut lines = source_lines(text);
    let mut previous = 0;
    for (&line, block) in &plan.positioning_blocks {
        if lines.nth(line - previous - 1).map(str::trim) != Some(block.as_str()) {
            return Err(fail(
                Some(line),
                format!("Expected clearance positioning block {block}"),
            ));
        }
        previous = line;
    }
    let syntax_error = decoded
        .diagnostics
        .iter()
        .find(|f| f.severity == Severity::Error);
    let prefix_end = syntax_error.map_or(usize::MAX, |f| f.line.unwrap_or(0));
    if let Some((line, message)) = compare_events(request, plan, &decoded.events, prefix_end) {
        return Err(fail(Some(line), message));
    }
    if let Some(finding) = syntax_error {
        return Err(fail(
            finding.line,
            format!("{}: {}", finding.code, finding.message),
        ));
    }
    let mut checks = plan.posted.checks.clone();
    let mut changes = decoded
        .events
        .iter()
        .filter(|e| e.kind == EventKind::ToolChange);
    for change in &plan.posted.tool_changes {
        if changes
            .next()
            .is_none_or(|e| e.line != change.line || e.tool != Some(change.number))
        {
            return Err(fail(
                Some(change.line),
                format!("Expected tool change T{}", change.number),
            ));
        }
    }
    if let Some(event) = changes.next() {
        return Err(fail(Some(event.line), "Unexpected tool change".into()));
    }
    let mut dwells = decoded.segments.iter().filter(|s| s.is_dwell());
    for &(line, seconds) in &plan.dwells {
        if dwells.next().is_none_or(|s| {
            s.line != line
                || s.dwell_seconds
                    .is_none_or(|v| (v - seconds).abs() > plan.feed_epsilon)
        }) {
            return Err(fail(
                Some(line),
                format!("Expected dwell of {seconds} seconds"),
            ));
        }
    }
    if let Some(segment) = dwells.next() {
        return Err(fail(Some(segment.line), "Unexpected dwell".into()));
    }
    // A tool change turns the rotaries to where the tool's first move
    // starts, with the tool retracted. Where they already stand there the
    // block decodes to no motion; where they do not, it is a turn in place
    // that comes before the planned motion.
    let mut motions = decoded
        .segments
        .iter()
        .filter(|s| !s.is_dwell() && !plan.posted.rotary_position_lines.contains(&s.line));
    let mut path_events = decoded
        .events
        .iter()
        .filter(|event| event.kind == EventKind::PathControl)
        .peekable();
    let mut blend_mm = carry.blend_mm;
    let mut incoming_blend_mm = carry.incoming_blend_mm;
    let mut mapping = Vec::with_capacity(plan.pieces.len());
    let mut spindle_speeds_rpm = vec![Vec::new(); request.lowered.ops.len()];
    let mut cut_feeds = vec![CutFeeds::default(); request.lowered.ops.len()];
    let mut operation_heights = plan.posted.operation_heights.clone();
    let mut withdrawals = Withdrawals::default();
    for piece in &plan.pieces {
        let Some(segment) = motions.next() else {
            return Err(fail(
                Some(piece.line),
                "Missing motion block or cycle leg".into(),
            ));
        };
        if piece.line != segment.line {
            let line = piece.line.min(segment.line);
            return Err(fail(
                Some(line),
                format!(
                    "Motion and cycle expansion out of order (expected line {}, decoded line {})",
                    piece.line, segment.line
                ),
            ));
        }
        while let Some(event) = path_events.next_if(|event| event.line <= segment.line) {
            blend_mm = event.path_tolerance_mm.unwrap_or_default();
        }
        let bound = incoming_blend_mm.max(blend_mm);
        incoming_blend_mm = blend_mm;
        let (item, motion) = plan.moves[piece.move_index];
        rapid_clearance(request, plan, piece, segment, motion)
            .map_err(|message| fail(Some(segment.line), message))?;
        if piece.index_steps == 1 {
            check_piece(request, plan, piece, segment, &mut checks, bound)?;
        } else {
            // Compare each interval of one physical joint line to its
            // own lowered chord. Feed and travel still apply to the whole
            // block. Only an index rapid must hold the carriage still.
            if matches!(piece.rate, Rate::Rapid) && segment.start_work != segment.end_work {
                return Err(fail(
                    Some(segment.line),
                    "Table index moved the carriage".into(),
                ));
            }
            let mut leg = segment.clone();
            for step in 0..piece.index_steps {
                let [start, end] = leg_endpoints(
                    segment.start_work,
                    segment.end_work,
                    step,
                    piece.index_steps,
                );
                leg.start_work = start;
                leg.end_work = end;
                let [start, end] = leg_endpoints(
                    segment.start_rotary(),
                    segment.end_rotary(),
                    step,
                    piece.index_steps,
                );
                let [a, b, c] = start;
                leg.start_a = a;
                leg.start_bc = [b, c];
                let [a, b, c] = end;
                leg.end_a = a;
                leg.end_bc = [b, c];
                let chord = Piece {
                    move_index: piece.move_index + step,
                    index_steps: 1,
                    ..*piece
                };
                check_piece(request, plan, &chord, &leg, &mut checks, bound)?;
            }
        }
        if !plan.multi {
            let transfer = motion.flags.setup_withdrawal
                || matches!(&request.lowered.items[item],
                    LoweredItem::Reposition(link) if link.reason == RepositionReason::Start);
            withdrawals.record(
                &mut operation_heights,
                motion.op,
                motion.semantic,
                transfer,
                segment,
            );
        }
        if segment.is_feed()
            && segment.spindle_direction != SpindleDirection::Off
            && segment.spindle_rpm > 0.0
        {
            let speeds = &mut spindle_speeds_rpm[motion.op];
            if !speeds.contains(&segment.spindle_rpm) {
                speeds.push(segment.spindle_rpm);
            }
        }
        if motion.semantic == MoveKind::Cut
            && segment.is_feed()
            && let Some(feed) = segment.feed_mm_min
        {
            cut_feeds[motion.op].add(feed);
        }
        mapping.push(DecodedMove {
            line: piece.line,
            move_index: piece.move_index,
            index_steps: piece.index_steps,
            start_fraction: piece.fraction[0],
            end_fraction: piece.fraction[1],
            spline: piece.spline.is_some(),
            blend_mm: bound,
        });
    }
    if let Some(segment) = motions.next() {
        return Err(fail(
            Some(segment.line),
            "Unexpected motion block or cycle leg".into(),
        ));
    }
    if stretch.last
        && let Some(floor) = request
            .lowering_options
            .and_then(|o| o.xyz_entry_clearance_z)
        && let Some(last) = decoded.segments.iter().rev().find(|s| !s.is_dwell())
        && last.end_work[2] + NUMERIC < floor
    {
        return Err(fail(
            Some(last.line),
            format!("Final XYZ position is below setup clearance Z{floor} mm"),
        ));
    }
    if stretch.last
        && decoded
            .events
            .iter()
            .all(|event| event.kind != EventKind::ProgramEnd)
    {
        return Err(fail(
            Some(source_lines(text).count()),
            "Missing program end".into(),
        ));
    }
    let (axis, axis_exit) = axis_departure(request, plan, text, carry.axis.as_ref(), stretch.last);
    // Undo floating-point noise from applying and removing work and tool offsets.
    let scale = 10_f64.powi(plan.linear_format.decimals as i32);
    let on_grid = |z: f64| (z * scale).round() / scale;
    for heights in &mut operation_heights {
        heights.clearance_z_mm = heights.clearance_z_mm.map(on_grid);
        heights.retract_z_mm = heights.retract_z_mm.map(on_grid);
    }
    // The interpretation of a whole program stops at its end or an error:
    // a stretch after one cannot be read on its own.
    let cut = |state: Option<ControllerState>| state.filter(|_| !ended).ok_or(());
    let next = if stretch.last {
        None
    } else {
        match (cut(exit), axis_exit) {
            (Ok(state), Ok(axis)) => Some(Readback {
                state: Some(state),
                axis,
                blend_mm,
                incoming_blend_mm,
            }),
            _ => None,
        }
    };
    Ok((
        Evidence {
            checks,
            axis,
            mapping,
            spindle_speeds_rpm,
            cut_feeds,
            operation_heights,
            decoded: readback,
        },
        next,
    ))
}

fn leg_endpoints(start: Point, end: Point, step: usize, count: usize) -> [Point; 2] {
    [step, step + 1].map(|n| {
        if n == count {
            end
        } else {
            pivot::angles_at(start, end, n as f64 / count as f64)
        }
    })
}

/// The commanded tool axis against the planned one, on the cutting moves of
/// the program read from the machine as the program finds it.
///
/// The decoding above starts each rotary where the first move does. A
/// program that starts there commands no rotary word for it, so that
/// decoding cannot tell a program that positions its rotaries from one that
/// leaves them wherever they are. Read it again from the controller's own
/// start; when that is the same start, the rotary checks already hold.
/// The largest departure and the first line beyond tolerance in this
/// stretch, and the state of the read from the machine's own start it
/// leaves: `Err` where the program cannot be cut after the stretch.
#[allow(clippy::type_complexity)]
fn axis_departure(
    request: &Request<'_>,
    plan: &Plan<'_>,
    text: &str,
    entry: Option<&ControllerState>,
    last: bool,
) -> (
    (Option<AxisDeparture>, Option<usize>),
    Result<Option<ControllerState>, ()>,
) {
    let assumed = &plan.posted.machine_config;
    let config = commanded_config(assumed, request.setup.start_joints);
    let initial = |config: &MachineConfig| {
        [&config.rotary_a, &config.rotary_b, &config.rotary_c]
            .map(|axis| axis.as_ref().map(|axis| axis.initial_deg))
    };
    if !plan.multi || initial(&config) == initial(assumed) {
        return ((None, None), Ok(None));
    }
    let read = decode_from(plan, text, &config, entry, last);
    let exit = read.exit.filter(|_| !read.ended).map(Some).ok_or(());
    let decoded = read.traced.program;
    // A turn at a tool change is not planned motion, as in [verify].
    let motions = decoded
        .segments
        .iter()
        .filter(|s| !s.is_dwell() && !plan.posted.rotary_position_lines.contains(&s.line));
    let mut largest: Option<AxisDeparture> = None;
    let mut first_beyond = None;
    for (piece, segment) in plan.pieces.iter().zip(motions) {
        if piece.line != segment.line || segment.is_rapid() {
            continue;
        }
        for step in 0..piece.index_steps {
            let (_, motion) = plan.moves[piece.move_index + step];
            let [from, to] = piece.fraction.map(|f| {
                super::joints(
                    [0.0; 3],
                    pivot::angles_at(abc(motion.from), abc(motion.to), f),
                )
            });
            for actual in leg_endpoints(
                segment.start_rotary(),
                segment.end_rotary(),
                step,
                piece.index_steps,
            ) {
                let actual = super::joints([0.0; 3], actual);
                let degrees = axis_departure_deg(plan.kin.as_ref(), from, to, actual);
                if first_beyond.is_none() && degrees > AXIS_DEPARTURE_TOLERANCE_DEG {
                    first_beyond = Some(segment.line);
                }
                if largest.is_none_or(|known| degrees > known.degrees) {
                    largest = Some(AxisDeparture {
                        degrees,
                        line: segment.line,
                    });
                }
            }
        }
    }
    ((largest, first_beyond), exit)
}

/// The departure of a whole program from the departures of its stretches
/// in order: the largest, at the first line beyond tolerance if any.
pub(super) fn join_axis_departures(
    stretches: impl IntoIterator<Item = (Option<AxisDeparture>, Option<usize>)>,
) -> Option<AxisDeparture> {
    let mut largest: Option<AxisDeparture> = None;
    let mut first_beyond = None;
    for (stretch_largest, stretch_first) in stretches {
        first_beyond = first_beyond.or(stretch_first);
        if let Some(candidate) = stretch_largest
            && largest.is_none_or(|known| candidate.degrees > known.degrees)
        {
            largest = Some(candidate);
        }
    }
    largest.map(|largest| AxisDeparture {
        line: first_beyond.unwrap_or(largest.line),
        ..largest
    })
}

fn compare_events(
    request: &Request<'_>,
    plan: &Plan<'_>,
    decoded: &[chipwise_gcode::contract::Event],
    prefix_end: usize,
) -> Option<(usize, String)> {
    let mut actual = decoded.iter().filter(|e| {
        e.line < prefix_end
            && match e.kind {
                EventKind::SpindleChange => !matches!(e.code.as_deref(), Some("M6" | "M2" | "M30")),
                EventKind::CoolantChange => !matches!(e.code.as_deref(), Some("M2" | "M30")),
                EventKind::ProgramStop
                | EventKind::ToolLengthOffsetChange
                | EventKind::TcpModeChange
                | EventKind::PathControl => true,
                _ => false,
            }
    });
    for expected in plan.events.iter().take_while(|e| e.line < prefix_end) {
        match actual.next() {
            Some(e) if e.line < expected.line => {
                return Some((
                    e.line,
                    format!(
                        "Unexpected modal event {}",
                        e.code.as_deref().unwrap_or_default()
                    ),
                ));
            }
            Some(e)
                if e.line == expected.line
                    && e.kind == expected.kind
                    && e.code.as_deref() == Some(&expected.code)
                    && expected.rpm.is_none_or(|rpm| e.spindle_rpm == Some(rpm))
                    && expected
                        .direction
                        .is_none_or(|d| e.spindle_direction == Some(d))
                    && expected.coolant.is_none_or(|c| e.coolant == Some(c))
                    && (expected.kind != EventKind::PathControl
                        || (e.path_tolerance_mm == expected.path_mm
                            && e.naive_cam_tolerance_mm == expected.path_mm.map(|_| 0.0)))
                    && (expected.kind != EventKind::ToolLengthOffsetChange
                        || e.tool_length_offset.map(|value| value.h) == expected.register) => {}
            _ => {
                let register = expected
                    .register
                    .map_or_else(String::new, |h| format!(" H{h}"));
                return Some((
                    expected.line,
                    format!("Expected modal event {}{register}", expected.code),
                ));
            }
        }
    }
    if let Some(e) = actual.next() {
        return Some((
            e.line,
            format!(
                "Unexpected modal event {}",
                e.code.as_deref().unwrap_or_default()
            ),
        ));
    }
    let program_end = decoded
        .iter()
        .find(|e| e.kind == EventKind::ProgramEnd)
        .map_or(prefix_end, |e| e.line);
    let mut offsets = decoded
        .iter()
        .filter(|e| e.kind == EventKind::WorkOffsetChange && e.line < program_end);
    let requested = request.work_offset.code();
    if requested != "G54"
        && plan.work_offset_line < prefix_end
        && offsets.next().is_none_or(|e| {
            e.line != plan.work_offset_line || e.work_offset.as_deref() != Some(requested)
        })
    {
        return Some((
            plan.work_offset_line,
            format!("Expected work offset {requested}"),
        ));
    }
    offsets.next().map(|e| {
        (
            e.line,
            format!(
                "Unexpected work offset {}",
                e.code.as_deref().unwrap_or_default()
            ),
        )
    })
}

pub(super) fn located(
    request: &Request<'_>,
    plan: &Plan<'_>,
    line: Option<usize>,
    kind: ErrorKind,
    message: String,
) -> Error {
    let mapped = line.and_then(|line| {
        plan.posted
            .move_lines
            .iter()
            .position(|entry| entry.lines.is_some_and(|r| r.contains(line)))
            .and_then(|i| plan.moves.get(plan.first_move + i).copied())
            .or_else(|| {
                plan.posted
                    .item_lines
                    .iter()
                    .position(|range| range.is_some_and(|r| r.contains(line)))
                    .and_then(|item| {
                        plan.item_context
                            .get(item)
                            .copied()
                            .flatten()
                            .map(|m| (plan.first_item + item, m))
                    })
            })
    });
    error(
        request,
        mapped.or_else(|| plan.moves.get(plan.first_move).copied()),
        line,
        kind,
        message,
    )
}

fn check_piece(
    request: &Request<'_>,
    plan: &Plan<'_>,
    piece: &Piece,
    segment: &Segment,
    checks: &mut Checks,
    blend_mm: f64,
) -> Result<(), Error> {
    let entry @ (_, motion) = plan.moves[piece.move_index];
    let fail = |message: String| {
        error(
            request,
            Some(entry),
            Some(piece.line),
            ErrorKind::Readback,
            message,
        )
    };
    // With rotaries, the decoded block itself must hold every joint, under
    // the controller's TCP on commanded angles, for the rounding to be the
    // tip's.
    let locked = !plan.multi
        || (!plan.pivot
            && !plan.vector
            && segment.interpolation == Interpolation::Tcp
            && segment.start_rotary() == segment.end_rotary());
    if blend_mm > 0.0
        && (!locked
            || piece.spline.is_some()
            || piece.cycle_code.is_some()
            || !super::blend_candidate(motion)
            || blend_mm > checks.linearization_mm)
    {
        return Err(fail(
            "Motion cannot spend the reserved blend allowance".into(),
        ));
    }
    checks.max_blend_deviation_mm = checks.max_blend_deviation_mm.max(blend_mm);
    let tool = plan.tool_table[motion.tool];
    let wear = motion.tag.as_ref().and_then(|tag| tag.wear).map(|wear| {
        let register = tool.number;
        match wear {
            CompensationChange::Left => CutterCompensation::Left { register },
            CompensationChange::Right => CutterCompensation::Right { register },
            CompensationChange::Off => CutterCompensation::Off,
        }
    });
    if segment.compensation != wear {
        return Err(fail(
            "Controller wear compensation differs from the lowered intent".into(),
        ));
    }
    if (segment.interpolation == Interpolation::Tcp) != (plan.multi && !plan.pivot) {
        return Err(fail("Unexpected TCP mode for lowered motion".into()));
    }
    if segment.work_offset != request.work_offset.code()
        || segment.tool != Some(tool.number)
        || segment
            .tool_length_offset
            .is_none_or(|h| h.h != tool.length_register)
    {
        return Err(fail(format!(
            "Expected {} T{} H{}",
            request.work_offset.code(),
            tool.number,
            tool.length_register
        )));
    }
    if segment.cycle.as_deref() != piece.cycle_code
        || segment.is_rapid() != matches!(piece.rate, Rate::Rapid)
        || segment.arc.as_ref().map(|arc| arc.plane) != piece.arc_plane
        || segment.spline.is_some() != piece.spline.is_some()
    {
        return Err(fail(
            "Motion type, spline, cycle or arc plane differs from lowered intent".into(),
        ));
    }
    if piece.spline.is_some() && segment.semantic != Some(move_semantic(motion.semantic).0) {
        return Err(fail(
            "Decoded spline move intent differs from lowered intent".into(),
        ));
    }
    if let Some(rpm) = motion.spindle_rpm
        && (segment.spindle_direction == SpindleDirection::Off
            || (segment.spindle_rpm - plan.spindle_speed(rpm)).abs() > plan.feed_epsilon)
        && !segment.is_rapid()
    {
        return Err(fail(
            "Decoded spindle speed differs from lowered intent".into(),
        ));
    }
    let e = plan.feed_epsilon;
    let valid_feed = |actual: Option<f64>, target: f64, epsilon: f64| {
        actual.is_some_and(|actual| (actual - target).abs() <= epsilon)
    };
    let feed_ok = match piece.rate {
        Rate::Rapid => true,
        Rate::Linear(feed) => {
            valid_feed(segment.feed_mm_min, feed, e) && segment.feed_per_rev.is_none()
        }
        Rate::PerRev { feed, .. } if piece.cycle_code == Some("G33.1") => {
            let pitch = segment.feed_mm_min.map(|rate| rate / segment.spindle_rpm);
            valid_feed(pitch, feed, SYNC_PITCH_FORMAT.quantum() * 0.5001)
                && segment.feed_per_rev.is_none()
        }
        Rate::PerRev { feed, rpm } => {
            valid_feed(segment.feed_per_rev, feed, e)
                && valid_feed(segment.feed_mm_min, feed * rpm, e * (rpm + feed + 1.0))
        }
        Rate::Rotary { feed, seconds } => {
            let distance = norm(sub(segment.end_rotary(), segment.start_rotary()));
            let actual = segment
                .feed_deg_min
                .map_or(f64::INFINITY, |rate| 60.0 * distance / rate);
            let time_error = (actual - seconds).abs();
            checks.max_rotary_time_error_s = checks.max_rotary_time_error_s.max(time_error);
            valid_feed(segment.feed_deg_min, feed, e)
                && segment.feed_per_rev.is_none()
                && time_error <= ROTARY_SECONDS.max(seconds * 1e-6)
        }
        Rate::Inverse {
            per_minute,
            seconds,
        } => {
            let actual = segment
                .inverse_time
                .map_or(f64::INFINITY, |rate| 60.0 / rate);
            let time_error = (actual - seconds).abs();
            checks.max_rotary_time_error_s = checks.max_rotary_time_error_s.max(time_error);
            valid_feed(segment.inverse_time, per_minute, e)
                && segment.feed_per_rev.is_none()
                && time_error <= ROTARY_SECONDS.max(seconds * 1e-6 + e * seconds * seconds / 60.0)
        }
    };
    let inverse = matches!(piece.rate, Rate::Inverse { .. });
    if !feed_ok || segment.inverse_time.is_some() != inverse {
        return Err(fail(
            "Decoded feed mode, rate or rotary-only duration differs from lowered intent".into(),
        ));
    }
    let expected_curve = Curve::new(motion, plan.frame);
    let actual = [segment.start_work, segment.end_work];
    let actual_angles = [segment.start_rotary(), segment.end_rotary()];
    let mut max_delta_deg: f64 = 0.0;
    let mut delta_sum: f64 = 0.0;
    // A move written as several blocks turns linearly along its fraction.
    let expected_angles = piece
        .fraction
        .map(|f| pivot::angles_at(abc(motion.from), abc(motion.to), f));
    for (((from, to), expected_from), expected_to) in actual_angles[0]
        .into_iter()
        .zip(actual_angles[1])
        .zip(expected_angles[0])
        .zip(expected_angles[1])
    {
        let a = (from - expected_from).abs();
        let b = (to - expected_to).abs();
        let delta = a.max(b);
        max_delta_deg = max_delta_deg.max(delta);
        delta_sum += delta;
    }
    let angle_bound = delta_sum.to_radians();
    let max_rotary = if plan.vector {
        plan.rotary_epsilon.max(1e-6)
    } else {
        plan.rotary_epsilon
    };
    if max_delta_deg > max_rotary || angle_bound * plan.lever > checks.rounding_mm * 0.5 + NUMERIC {
        return Err(fail(format!(
            "Unwrapped rotary solution differs by {max_delta_deg:.8}° at lowered move {}",
            piece.move_index
        )));
    }
    if (piece.arc_plane.is_some() || piece.cycle_code.is_some() || piece.spline.is_some())
        && actual_angles[0] != actual_angles[1]
    {
        return Err(fail(
            "Decoded rotaries move in an arc, spline or canned cycle".into(),
        ));
    }
    checks.max_rotary_error_deg = checks.max_rotary_error_deg.max(max_delta_deg);
    checks.max_axis_error_rad = checks.max_axis_error_rad.max(angle_bound);

    let gauge = plan
        .posted
        .gauge_lengths
        .get(&tool.number)
        .copied()
        .unwrap_or_default();
    let mut pivot_tips = [[0.; 3]; 2];
    let mut maximum: f64 = 0.0;
    if let (Some(expected), Some(actual)) = (piece.spline, segment.spline) {
        maximum = actual.deviation_bound(&expected);
    } else {
        for (i, (actual, fraction)) in actual.into_iter().zip(piece.fraction).enumerate() {
            let expected = expected_curve.map_or_else(
                || {
                    plan.frame.work_point(add(
                        xyz(motion.from),
                        scale(sub(xyz(motion.to), xyz(motion.from)), fraction),
                    ))
                },
                |curve| curve.at(fraction),
            );
            pivot_tips[i] = expected;
            let expected = if plan.pivot {
                // The block states the linear axes, not the tip.
                pivot::carriage(
                    plan.kin.as_ref(),
                    expected,
                    pivot::angles_at(abc(motion.from), abc(motion.to), fraction),
                    gauge,
                )
            } else {
                expected
            };
            maximum = maximum.max(norm(sub(
                plan.frame.part_point(actual),
                plan.frame.part_point(expected),
            )));
        }
    }
    let pivot_chord = if plan.pivot {
        let bound = pivot::chord_bound(request.machine, gauge, pivot_tips, expected_angles);
        let allowed = if segment.is_rapid() {
            checks.rapid_chord_mm
        } else {
            checks.linearization_mm
        };
        if bound > allowed + NUMERIC {
            return Err(fail(format!(
                "A turning block leaves the lowered path by up to {bound:.8} mm"
            )));
        }
        bound
    } else {
        0.0
    };
    let arc = segment.arc.as_ref().map(|arc| actual_arc(segment, arc));
    if let (Some(expected), Some((actual, radius))) = (expected_curve, arc) {
        // Compare the decoded curve in carriage coordinates at the intended
        // index. Account for the resulting rigid rotation separately at
        // the actual reach of the cut.
        let expected = if plan.pivot {
            pivot::carriage_curve(plan.kin.as_ref(), expected, abc(motion.from), gauge)
        } else {
            expected
        };
        if dot(actual.normal, expected.normal) <= 0.0 {
            return Err(fail("Arc direction differs from lowered intent".into()));
        }
        let tilt = norm(cross(actual.normal, expected.normal));
        let extent = expected.radius() * 4.0 + norm(sub(expected.to, expected.from));
        maximum = maximum.max(arc_error_bound(expected, actual, radius) + tilt * extent);
    }
    // A table moves the part about its axis. A head swings the gauge
    // vector. This tip displacement is extra to tool-axis deviation.
    if plan.pivot && angle_bound > 0.0 {
        maximum +=
            angle_bound * pivot::tip_lever(request.machine, gauge, pivot_tips, expected_curve);
    }
    if maximum + angle_bound * plan.lever > checks.rounding_mm + NUMERIC {
        return Err(fail(format!(
            "Tip or curve geometry differs by {maximum:.8} mm"
        )));
    }
    if let (Some(curve), None) = (expected_curve, arc) {
        let delta = curve.sweep * (piece.fraction[1] - piece.fraction[0]);
        maximum += curve.radius() * delta.powi(2) / 8.0;
    }
    // Feed moves count the chord against the tip error. A rapid's wider
    // chord is an allowance on clearance, not on the cut surface.
    if !segment.is_rapid() {
        maximum += pivot_chord;
    }
    checks.max_tip_error_mm = checks.max_tip_error_mm.max(maximum);
    if plan.pivot && arc.is_none() {
        return check_pivot_line_travel(request, entry, segment);
    }
    check_travel(request, plan, entry, segment, arc, blend_mm)
}

/// Directly commanded straight blocks reach their extremes at the ends.
fn check_pivot_line_travel(
    request: &Request<'_>,
    entry: (usize, &TcpMove),
    segment: &Segment,
) -> Result<(), Error> {
    let fail = |message| {
        error(
            request,
            Some(entry),
            Some(segment.line),
            ErrorKind::TravelExceeded,
            message,
        )
    };
    let a = segment.start_machine_rotary();
    let b = segment.end_machine_rotary();
    for axis in request.machine.rotaries() {
        let i = axis.name.index() - 3;
        if !axis.travel.contains(a[i]) || !axis.travel.contains(b[i]) {
            return Err(fail(format!(
                "{} exceeds physical rotary travel",
                axis.name.as_str()
            )));
        }
    }
    let Some((offset, length)) = request
        .setup
        .work_offset
        .zip(request.lowered.tools[entry.1.tool].gauge_length)
    else {
        return Ok(());
    };
    for end in [segment.start_work, segment.end_work] {
        let machine = add(add(end, offset), [0.0, 0.0, length]);
        for limit in request.machine.linear() {
            let x = machine[limit.name.index()];
            if !limit.contains(x) {
                return Err(fail(format!(
                    "{} at {x:.6} mm exceeds physical linear travel",
                    limit.name.as_str()
                )));
            }
        }
    }
    Ok(())
}

fn actual_arc(segment: &Segment, arc: &Arc) -> (Curve, f64) {
    let [u, v, w] = plane_axes(arc.plane);
    let mut normal = [0.0; 3];
    normal[w] = arc.sweep_radians.signum();
    let curve = Curve {
        from: segment.start_work,
        to: segment.end_work,
        center: arc.center_work,
        normal,
        sweep: arc.sweep_radians.abs(),
    };
    let radius = chipwise_trig::hypot(curve.to[u] - curve.center[u], curve.to[v] - curve.center[v]);
    (curve, radius)
}

fn check_travel(
    request: &Request<'_>,
    plan: &Plan<'_>,
    entry: (usize, &TcpMove),
    segment: &Segment,
    arc: Option<(Curve, f64)>,
    blend_mm: f64,
) -> Result<(), Error> {
    let a = segment.start_machine_rotary();
    let b = segment.end_machine_rotary();
    let fail = |at, message| {
        let mut failure = error(
            request,
            Some(entry),
            Some(segment.line),
            ErrorKind::TravelExceeded,
            message,
        );
        let tip = if plan.pivot {
            let gauge = request.lowered.tools[entry.1.tool]
                .gauge_length
                .unwrap_or_default();
            plan.kin.forward_with_gauge(joints(at, a), gauge).tip
        } else {
            at
        };
        failure.location = Some(plan.frame.part_point(tip).into());
        failure
    };
    for axis in request.machine.rotaries() {
        let i = axis.name.index() - 3;
        if !axis.travel.contains(a[i]) || !axis.travel.contains(b[i]) {
            return Err(fail(
                segment.end_work,
                format!("{} exceeds physical rotary travel", axis.name.as_str()),
            ));
        }
    }
    let Some((offset, length)) = request
        .setup
        .work_offset
        .zip(request.lowered.tools[entry.1.tool].gauge_length)
    else {
        return Ok(());
    };
    let from = segment.start_work;
    let to = segment.end_work;
    let delta = sub(to, from);
    let angular = sub(b, a)
        .into_iter()
        .map(|d| d.abs().to_radians())
        .sum::<f64>();
    let (radius, speed, bend) = arc.map_or_else(
        || (norm(from).max(norm(to)), norm(delta), 0.0),
        |(curve, end_radius)| {
            let radius = curve.radius().max(end_radius);
            let growth = (end_radius - curve.radius()).abs();
            let rise = dot(delta, curve.normal).abs();
            (
                norm(curve.center) + radius + rise,
                radius * curve.sweep + growth + rise,
                radius * curve.sweep.powi(2) + 2.0 * growth * curve.sweep,
            )
        },
    );
    let pivots: f64 = request
        .machine
        .rotaries()
        .iter()
        .map(|axis| norm(axis.pivot))
        .sum();
    // Twice-differentiating a composition of rotations gives the square of
    // the sum of angular speeds. Pivot translations contribute at most twice
    // their radii. The 2*A*v term covers the rotating Cartesian velocity.
    let curvature =
        bend + 2.0 * angular * speed + angular.powi(2) * (radius + 2.0 * pivots + length);
    let curvature = segment
        .spline
        .map_or(curvature, |curve| 8.0 * curve.chord_error_bound());
    let position = |f| {
        let command = if let Some(spline) = segment.spline {
            spline.point(f)
        } else {
            arc.map_or_else(
                || add(from, scale(delta, f)),
                |(curve, end_radius)| {
                    let start_radius = curve.radius();
                    let radial =
                        rotate(sub(curve.from, curve.center), curve.normal, curve.sweep * f);
                    add(
                        add(
                            curve.center,
                            scale(radial, 1.0 + (end_radius / start_radius - 1.0) * f),
                        ),
                        scale(curve.normal, dot(delta, curve.normal) * f),
                    )
                },
            )
        };
        let carriage = if plan.pivot {
            // A retained pivot arc commands the carriage directly. Its
            // interior needs the same decoded curve bound as a TCP arc.
            command
        } else {
            let angles = add(a, scale(sub(b, a), f));
            xyz(plan
                .kin
                .joints_for_tip(command, joints(command, angles), length))
        };
        (command, add(add(carriage, offset), [0.0, 0.0, length]))
    };
    let limits = request.machine.linear();
    let sample = |f| {
        let (command, p) = position(f);
        for limit in limits {
            let x = p[limit.name.index()];
            if !limit.contains(x - blend_mm) || !limit.contains(x + blend_mm) {
                return Err(fail(
                    command,
                    format!(
                        "{} at {x:.6} mm with {blend_mm:.6} mm blend allowance exceeds physical linear travel",
                        limit.name.as_str()
                    ),
                ));
            }
        }
        Ok(p)
    };
    let mut intervals = vec![(0.0_f64, 1.0_f64, sample(0.0)?, sample(1.0)?, 0)];
    let mut remaining = 65_536;
    while let Some((left, right, a, b, depth)) = intervals.pop() {
        let square = (right - left).powi(2);
        if limits.iter().all(|limit| {
            let i = limit.name.index();
            let pad = if (b[i] - a[i]).abs() >= curvature * square * 0.5 {
                0.0
            } else {
                curvature * square / 8.0
            };
            limit.contains(a[i].min(b[i]) - pad - blend_mm)
                && limit.contains(a[i].max(b[i]) + pad + blend_mm)
        }) {
            continue;
        }
        let mid = left.midpoint(right);
        if depth >= 24 || remaining == 0 {
            return Err(fail(
                position(mid).0,
                "Cannot certify linear travel along decoded motion".into(),
            ));
        }
        remaining -= 1;
        let point = sample(mid)?;
        intervals.push((mid, right, point, b, depth + 1));
        intervals.push((left, mid, a, point, depth + 1));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use chipwise_gcode::linuxcnc::interpret;

    use super::*;

    /// How lowering made each line's moves: their operation, semantic and
    /// whether they transfer rather than work.
    type Label = (usize, MoveKind, bool);

    const SETUP: Label = (0, MoveKind::Rapid, true);

    /// The highest retract and clearance of each of `ops` operations as
    /// `program` reads back, its moves labelled by `label`.
    fn heights(
        ops: usize,
        program: &str,
        label: impl Fn(&Segment) -> Label,
    ) -> Vec<[Option<f64>; 2]> {
        let decoded = interpret(program, &MachineConfig::default());
        assert!(decoded.program_ended, "{:?}", decoded.diagnostics);
        let mut heights = vec![OperationHeights::default(); ops];
        let mut withdrawals = Withdrawals::default();
        for segment in decoded.segments.iter().filter(|s| !s.is_dwell()) {
            let (op, semantic, transfer) = label(segment);
            withdrawals.record(&mut heights, op, semantic, transfer, segment);
        }
        // Decimal words decode to within an ulp of themselves.
        let grid = |z: Option<f64>| z.map(|z| (z * 1e6).round() / 1e6);
        heights
            .iter()
            .map(|h| [grid(h.retract_z_mm), grid(h.clearance_z_mm)])
            .collect()
    }

    fn by_line(labels: &[Label]) -> impl Fn(&Segment) -> Label + '_ {
        move |segment: &Segment| labels[segment.line - 1]
    }

    #[test]
    fn a_withdrawal_from_a_cut_is_the_retract_however_it_is_fed() {
        let cut = [
            SETUP,
            (0, MoveKind::Rapid, false),
            (0, MoveKind::Plunge, false),
            (0, MoveKind::Cut, false),
        ];
        let lead = (0, MoveKind::Lead, false);
        let rapid = (0, MoveKind::Rapid, false);
        let retract = (0, MoveKind::Retract, false);
        for (ending, labels, retract_z) in [
            // Fed all the way to the operation's plane, then lifted by the
            // setup before the next tool.
            ("G1 Z7.1\nG0 Z10\n", &[lead, SETUP][..], Some(7.1)),
            // Fed beside stock, then rapid the rest.
            (
                "G1 Z3\nG0 Z7.1\nG0 Z10\n",
                &[lead, rapid, SETUP][..],
                Some(7.1),
            ),
            (
                "G1 Z3\nG0 Z7.1\nG0 Z10\n",
                &[retract, rapid, SETUP][..],
                Some(7.1),
            ),
            // Rapid all the way through air.
            ("G0 Z7.1\nG0 Z10\n", &[rapid, SETUP][..], Some(7.1)),
            // Only the setup lifts.
            ("G0 Z10\n", &[SETUP][..], None),
            // A lead out that rises as it moves away is not straight up.
            ("G1 X45 Z2\nG0 Z10\n", &[lead, SETUP][..], None),
        ] {
            let program = format!("G0 X0 Y0 Z10\nG0 Z1\nG1 Z-1 F100\nG1 X40\n{ending}M2\n");
            let labels = [&cut[..], labels].concat();
            assert_eq!(
                heights(1, &program, by_line(&labels)),
                [[retract_z, None]],
                "{ending}"
            );
        }
    }

    #[test]
    fn an_initial_upward_lead_does_not_establish_a_retract() {
        let program = "G0 X2 Y3 Z1\nG1 Z2 F100\nG0 Z4\nM2\n";
        let labels = [
            SETUP,
            (0, MoveKind::Lead, false),
            (0, MoveKind::Rapid, false),
        ];
        assert_eq!(heights(1, program, by_line(&labels)), [[None, None]]);
    }

    #[test]
    fn a_same_tool_transfer_lifts_for_the_next_operation_not_out_of_either() {
        let program = "G0 X0 Y0 Z10\nG0 Z1\nG1 Z-1 F100\nG1 X40\nG1 Z7.1\n\
                       G0 Z20\nG0 X60\nG0 Z1\nG1 Z-1\nG1 X80\nG1 Z3\nG0 Z10\nM2\n";
        let labels = [
            SETUP,
            (0, MoveKind::Rapid, false),
            (0, MoveKind::Plunge, false),
            (0, MoveKind::Cut, false),
            (0, MoveKind::Lead, false),
            (1, MoveKind::Retract, true),
            (1, MoveKind::Link, true),
            (1, MoveKind::Rapid, true),
            (1, MoveKind::Plunge, false),
            (1, MoveKind::Cut, false),
            (1, MoveKind::Retract, false),
            (1, MoveKind::Rapid, true),
        ];
        assert_eq!(
            heights(2, program, by_line(&labels)),
            [[Some(7.1), None], [Some(3.0), Some(20.0)]]
        );
    }

    #[test]
    fn a_drilling_cycle_retracts_to_its_return_plane_not_the_rapid_after_it() {
        for (mode, retract_z) in [("G99", 2.0), ("G98", 12.0)] {
            let program = format!("G0 X0 Y0 Z12\n{mode} G81 X10 Y0 Z-5 R2 F100\nG80\nG0 Z20\nM2\n");
            // Lowering expands a hole into the same intents the controller's
            // cycle moves through.
            let label = |segment: &Segment| match segment.line {
                1 => SETUP,
                2 if segment.end_work[2] > segment.start_work[2] => (0, MoveKind::Retract, false),
                2 if segment.is_feed() => (0, MoveKind::Plunge, false),
                2 if segment.start_work[2] == segment.end_work[2] => (0, MoveKind::Link, false),
                _ => (0, MoveKind::Rapid, false),
            };
            assert_eq!(
                heights(1, &program, label),
                [[Some(retract_z), Some(12.0)]],
                "{mode}"
            );
        }
    }
}
