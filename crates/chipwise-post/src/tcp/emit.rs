//! Render lowered intent and retain an independent readback comparison plan.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod cycle;
mod index;

use std::collections::BTreeMap;

use serde::Serialize;

use chipwise_gcode::contract::{
    Coolant, Cubic, EventKind, MachineConfig, MoveSemantic, Plane, RotaryAxis,
    SpindleDirection as DecodedDirection, TcpCodes, Tool,
};
use chipwise_geom::{
    Point3,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use chipwise_kinematics::{
    IDENTITY, JointName, Joints, Kinematics, Lowered, LoweredItem, LoweredSpline, MachineModel,
    Point, Setup, TcpMotion, TcpMove, add, norm, scale, sub,
};
use chipwise_toolpath::{
    CompensationChange, CompensationSide, CubicSpline, Feed, MAX_WEAR_RADIUS_MM, MachineEvent,
    MoveKind, SpindleDirection,
};

use super::curve::{ArcBlock, Curve, grid, plane_axes, plane_word};
use super::pivot;
use super::{
    AngularFeed, Checks, Descriptor, Dialect, Error, ErrorKind, Frame, Lines, MoveLines,
    OperationHeights, OperationPathControl, Options, Orientation, Posted, Request, Switch,
    ToolAssignment, ToolChange, abc, joints, xyz,
};
use crate::PathMode;
use crate::numbers::NumberFormat;

/// Largest inverse-time F word: blocks per minute. A shorter block is
/// given this rate, which only slows it.
const MAX_INVERSE_PER_MINUTE: f64 = 99_999.0;

pub(super) const SYNC_PITCH_FORMAT: NumberFormat = NumberFormat { decimals: 9 };
const PATH_FORMAT: NumberFormat = NumberFormat { decimals: 9 };

/// Fixed-axis feed motion eligible for controller blending: a straight cut
/// at a G94 feed, without wear compensation or a rewind, whose physical
/// rotary joints all stay where they are. With every joint locked, the
/// commanded linear axes are a rigid image of the part-frame tip, so a
/// rounding bound on them bounds the tip alike with any number of rotaries.
/// An equal tool axis is not enough: a table can turn the part about it.
pub fn blend_candidate(motion: &TcpMove) -> bool {
    matches!(motion.motion, TcpMotion::Linear)
        && motion.semantic == MoveKind::Cut
        && matches!(motion.feed, Feed::PerMinute(_))
        && motion.tag.as_ref().is_none_or(|tag| tag.wear.is_none())
        && abc(motion.from) == abc(motion.to)
        && !motion.flags.rewind
}

/// The G64 P a post may spend on blend candidates before per-operation
/// caps, or zero where its path control cannot round them: only LinuxCNC's
/// TCP post, with an explicit blend over an exact start. With rotaries the
/// controller's TCP must be engaged on commanded angles, so the rounding is
/// in the commanded tip coordinates and the joints hold the written angles.
pub(super) fn path_blend_mm(
    machine: &MachineModel,
    dialect: &dyn Dialect,
    options: &Options,
    budget: ToleranceBudget,
) -> f64 {
    let rotary_tcp = || {
        options.orientation == Orientation::Angles
            && matches!(
                dialect.switch(machine, options),
                Ok(Switch::SeparateM { .. })
            )
    };
    if options.path_mode == Some(PathMode::Blend)
        && dialect.id() == "linuxcnc-tcp"
        && start_path_control(dialect.descriptor(), options).0
        && (machine.rotaries().is_empty() || rotary_tcp())
    {
        blend_tolerance_mm(budget, options.blend_tolerance_mm.unwrap_or(0.01))
    } else {
        0.0
    }
}

/// Canonical sources, as (operation, span, index), a post may write as
/// native splines. Their chords never blend, written natively or not.
pub(super) fn spline_sources(
    request: &Request<'_>,
    dialect: &dyn Dialect,
    options: &Options,
) -> BTreeMap<(usize, u32, u32), usize> {
    if !options.native_splines
        || !request.machine.rotaries().is_empty()
        || !dialect.supports_xy_cubic_splines()
    {
        return BTreeMap::new();
    }
    let (exact, baseline, _) = start_path_control(dialect.descriptor(), options);
    if !exact && baseline != "off" {
        return BTreeMap::new();
    }
    request
        .lowered
        .splines
        .iter()
        .enumerate()
        .map(|(index, s)| ((s.op, s.source.span, s.source.index), index))
        .collect()
}

/// The XYZ word format: the options', the profile's, or the dialect's.
pub(super) fn linear_format(
    machine: &MachineModel,
    options: &Options,
    desc: Descriptor,
) -> NumberFormat {
    let profile_decimals = machine
        .machine()
        .additional_fields
        .get("decimals")
        .and_then(|value| value.as_u64())
        .and_then(|value| usize::try_from(value).ok());
    num(options
        .linear_decimals
        .or(profile_decimals)
        .unwrap_or(desc.linear_decimals))
}

/// A blend candidate written as one straight block that moves the tip on
/// the NC grid, outside every native spline source.
pub(super) fn blend_line(
    motion: &TcpMove,
    frame: Frame,
    linear: NumberFormat,
    splines: &BTreeMap<(usize, u32, u32), usize>,
) -> Result<bool, String> {
    if !blend_candidate(motion)
        || splines.contains_key(&(motion.op, motion.source.span, motion.source.index))
    {
        return Ok(false);
    }
    let point = |joints| grid(linear, frame.work_point(xyz(joints)));
    Ok(point(motion.from)? != point(motion.to)?)
}

/// Blend allowance after reserving the other stages and post rounding.
/// Eligible lines have no post chord error. Round down on the NC word grid.
pub fn blend_tolerance_mm(budget: ToleranceBudget, cap: f64) -> f64 {
    let remaining = budget.share(ToleranceStage::Post) * 0.5;
    let limit = cap.min(remaining).max(0.0);
    let scale = 10_f64.powi(PATH_FORMAT.decimals as i32);
    let ticks = (limit * scale).floor();
    let value = ticks / scale;
    if value <= limit {
        value
    } else {
        (ticks - 1.0) / scale
    }
}

#[derive(Clone, Copy)]
pub(super) enum Rate {
    Rapid,
    Linear(f64),
    PerRev {
        feed: f64,
        rpm: f64,
    },
    Rotary {
        feed: f64,
        seconds: f64,
    },
    /// G93 block completed in the given time, with F in reciprocal minutes.
    Inverse {
        per_minute: f64,
        seconds: f64,
    },
}

#[derive(Clone, Copy)]
pub(super) struct Piece {
    pub line: usize,
    pub move_index: usize,
    pub index_steps: usize,
    pub fraction: [f64; 2],
    pub rate: Rate,
    pub arc_plane: Option<Plane>,
    pub cycle_code: Option<&'static str>,
    pub spline: Option<Cubic>,
}

#[derive(Clone, Copy)]
struct At<'a> {
    item: usize,
    motion: &'a TcpMove,
}

pub(super) struct ModalEvent {
    pub line: usize,
    pub kind: EventKind,
    pub code: String,
    pub rpm: Option<f64>,
    pub direction: Option<DecodedDirection>,
    pub coolant: Option<Coolant>,
    pub register: Option<u32>,
    pub path_mm: Option<f64>,
}

impl ModalEvent {
    fn new(line: usize, kind: EventKind, code: impl Into<String>) -> Self {
        Self {
            line,
            kind,
            code: code.into(),
            rpm: None,
            direction: None,
            coolant: None,
            register: None,
            path_mm: None,
        }
    }
}

pub(super) struct Plan<'a> {
    pub posted: Posted,
    pub pieces: Vec<Piece>,
    /// Every move of the program, with its item, in execution order.
    pub moves: &'a [(usize, &'a TcpMove)],
    /// Program offsets of this stretch's local item and move line maps.
    pub first_item: usize,
    pub first_move: usize,
    pub dwells: Vec<(usize, f64)>,
    pub frame: Frame,
    pub kin: Box<dyn Kinematics>,
    pub tool_table: Vec<&'a ToolAssignment>,
    pub multi: bool,
    /// The post applies the machine's kinematics because the controller has no TCP.
    pub pivot: bool,
    pub vector: bool,
    pub rotary_epsilon: f64,
    pub feed_epsilon: f64,
    pub feed_format: NumberFormat,
    pub precise_spindle: bool,
    pub linear_format: NumberFormat,
    pub lever: f64,
    pub events: Vec<ModalEvent>,
    pub item_context: Vec<Option<&'a TcpMove>>,
    /// The work offset block, `usize::MAX` in a stretch without the header.
    pub work_offset_line: usize,
    pub positioning_blocks: BTreeMap<usize, String>,
    /// Warnings about one block, by its line, which the joined program
    /// numbers in the whole program.
    pub line_warnings: Vec<(usize, String)>,
    /// Blocks converted from feed per revolution to G94, by operation.
    pub converted_feeds: BTreeMap<usize, usize>,
    /// Lines of the operation comments, which carry the operation's number.
    pub operation_comment_lines: Vec<usize>,
}

/// What emitting one stretch of a program hands the next: the loaded
/// tool, coolant, rotary angles, path control and spindle in force.
#[derive(Clone, Debug, Serialize)]
pub struct Modal {
    current_tool: Option<usize>,
    wear_checked: bool,
    coolant: Coolant,
    angles: Point,
    active_blend_mm: f64,
    spindle: Option<(f64, SpindleDirection)>,
}

/// The items one stretch emits, and whether it starts or ends the program.
#[derive(Clone, Copy, Debug)]
pub(super) struct Stretch {
    pub items: (usize, usize),
    pub first: bool,
    pub last: bool,
}

/// Every move of `lowered`, with its item, in execution order.
fn program_moves(lowered: &Lowered) -> Vec<(usize, &TcpMove)> {
    lowered
        .items
        .iter()
        .enumerate()
        .flat_map(|(i, item)| item_moves(item).iter().map(move |motion| (i, motion)))
        .collect()
}

struct Writer<'a> {
    blocks: Option<super::blocks::Run>,
    request: &'a Request<'a>,
    dialect: &'a dyn Dialect,
    plan: Plan<'a>,
    desc: Descriptor,
    options: &'a Options,
    switch: Option<Switch>,
    linear: NumberFormat,
    rotary: NumberFormat,
    feed: NumberFormat,
    current_tool: Option<usize>,
    wear_active: Option<(usize, usize)>,
    wear_checked: bool,
    coolant: Coolant,
    angles: Point,
    spindle: Option<(f64, SpindleDirection)>,
    pending_m6: Option<usize>,
    stretch: Stretch,
    line: usize,
    move_index: usize,
    at: Option<At<'a>>,
    native_splines: BTreeMap<(usize, u32, u32), &'a LoweredSpline>,
    /// Every source of [Self::native_splines] before any is written.
    spline_sources: BTreeMap<(usize, u32, u32), usize>,
    blend_mm: f64,
    active_blend_mm: f64,
}

pub(super) fn error(
    request: &Request<'_>,
    entry: Option<(usize, &TcpMove)>,
    line: Option<usize>,
    kind: ErrorKind,
    message: impl Into<String>,
) -> Error {
    let operation = entry.and_then(|(_, motion)| request.lowered.ops.get(motion.op));
    Error {
        kind,
        operation: operation.map(|op| op.0.clone()),
        item: entry.map(|(index, _)| index),
        source: entry.map(|(_, motion)| motion.source),
        location: entry.map(|(_, motion)| xyz(motion.to).into()),
        line,
        message: message.into().into_boxed_str(),
    }
}

fn item_moves(item: &LoweredItem) -> &[TcpMove] {
    match item {
        LoweredItem::Move(motion) => std::slice::from_ref(motion),
        LoweredItem::Cycle(cycle) => &cycle.expanded,
        LoweredItem::Reposition(reposition) => &reposition.expanded,
        LoweredItem::Event(_) => &[],
    }
}

/// A spindle speed can carry over to the next operation. Keep its
/// precision for the whole program whenever synchronization needs it.
fn precise_spindle(lowered: &Lowered) -> bool {
    lowered.items.iter().any(|item| {
        matches!(item, LoweredItem::Cycle(c) if c.cycle.kind == chipwise_toolpath::CycleKind::RigidTap)
            || item_moves(item).iter().any(|m| matches!(m.feed, Feed::PerRevolution(_)))
    })
}

/// Regular G94 feeds and spindle speeds use whole units. Keep at
/// least three significant digits for low values and never round to zero.
pub(super) fn shop_units(value: f64) -> f64 {
    let scale = if value >= 100. {
        1.
    } else if value >= 10. {
        10.
    } else if value >= 1. {
        100.
    } else {
        return value;
    };
    (value * scale).round() / scale
}

// At a decimal boundary transform roundoff can put a stationary axis
// one word either side of a tie. Leave that axis modal across any number
// of rapid blocks. Re-rounding even the *start* risks moving the axis if
// a previous block already held it. All other words stay explicit.
fn held_axes(from: Point, to: Point, format: NumberFormat) -> [bool; 3] {
    let scale = from.into_iter().chain(to).map(f64::abs).fold(1.0, f64::max);
    let quantum = format.quantum();
    let noise = (32.0 * f64::EPSILON * scale).min(quantum * 1e-5);
    std::array::from_fn(|i| {
        (from[i] - to[i]).abs() <= noise
            && ((to[i] / quantum).fract().abs() - 0.5).abs() * quantum <= noise
    })
}

#[test]
fn stationary_rapid_words_survive_half_quantum_roundoff() {
    for digits in [3, 4, 6] {
        let format = num(digits);
        for sign in [-1., 1.] {
            let middle = sign * 12345.5 * format.quantum();
            let start = [middle.next_down(), -5., 1.];
            let end = [middle.next_up(), -5. + format.quantum(), 15.];
            assert_ne!(
                format.rounded(start[0]).unwrap(),
                format.rounded(end[0]).unwrap()
            );
            assert_eq!(held_axes(start, end, format), [true, false, false]);
            // The second block starts and ends on the opposite side of
            // the tie from the last emitted word.
            let next = [end[0], end[1], 20.];
            assert!(held_axes(end, next, format)[0]);
            let step = [end[0] + format.quantum(), end[1], 25.];
            assert!(!held_axes(next, step, format)[0]);
        }
    }
}

impl Plan<'_> {
    pub(super) fn spindle_speed(&self, rpm: f64) -> f64 {
        if self.precise_spindle {
            rpm
        } else {
            shop_units(rpm)
        }
    }
}

/// All operations share the same modal precision, even when emitted separately.
pub(super) struct Program<'a> {
    pub moves: Vec<(usize, &'a TcpMove)>,
    pub precise_spindle: bool,
    pub rotary: NumberFormat,
    frame: Frame,
    lever: f64,
    linear: NumberFormat,
    switch: Option<Switch>,
    blend_mm: f64,
    rounding_mm: f64,
    linearization_mm: f64,
}

pub(super) fn program<'a>(
    request: &Request<'a>,
    dialect: &dyn Dialect,
    options: &Options,
) -> Result<Program<'a>, Error> {
    let moves = program_moves(request.lowered);
    let first = moves.first().copied();
    let invalid = |message: String| error(request, first, None, ErrorKind::Input, message);
    let machine = request.machine;
    let desc = dialect.descriptor();
    let rotaries = machine.rotaries();
    if let Some(&entry) = moves
        .iter()
        .find(|(_, motion)| motion.tag.as_ref().is_some_and(|tag| tag.wear.is_some()))
    {
        if !dialect.supports_wear_compensation() || dialect.id() != "linuxcnc-tcp" {
            return Err(error(
                request,
                Some(entry),
                None,
                ErrorKind::WearCompensation,
                "This dialect does not support guarded tool-table wear compensation",
            ));
        }
        if !rotaries.is_empty() {
            return Err(error(
                request,
                Some(entry),
                None,
                ErrorKind::WearCompensation,
                "Wear compensation requires a fixed tool axis along work Z with TCP off",
            ));
        }
    }
    if rotaries.len() > desc.max_rotaries
        || rotaries.iter().any(|axis| {
            !desc
                .rotary_letters
                .contains(&axis.name.as_str().as_bytes()[0].to_ascii_uppercase())
        })
    {
        return Err(error(
            request,
            first,
            None,
            ErrorKind::UnsupportedMachine,
            "Rotary addresses or axis count exceed this dialect's capabilities",
        ));
    }
    let multi = !rotaries.is_empty();
    let switch = multi
        .then(|| dialect.switch(machine, options))
        .transpose()
        .map_err(invalid)?;
    // A wrapped address is written modulo 360 with the sign of its turn,
    // which the pivot post controls move by move. Under controller TCP the
    // controller chooses the joint motion, so that stays unwrapped.
    if machine
        .machine()
        .rotary_axes()
        .iter()
        .any(|axis| axis.wrapped)
        && (matches!(switch, Some(ref mode) if *mode != Switch::Pivot)
            || (multi && options.orientation == Orientation::Vector))
    {
        return Err(error(
            request,
            first,
            None,
            ErrorKind::WrappedRotary,
            "TCP requires unwrapped rotary addressing (LinuxCNC WRAPPED_ROTARY = 0)",
        ));
    }
    let budget = request
        .lowering_options
        .map_or_else(ToleranceBudget::finishing, |o| o.tolerance);
    let post_share = budget.share(ToleranceStage::Post);
    let blend_cap = options.blend_tolerance_mm.unwrap_or(0.01);
    if !(0.0 < blend_cap && blend_cap <= 1e6) {
        return Err(invalid(
            "Blend tolerance must be positive and at most 1000000 mm".into(),
        ));
    }
    let blend_mm = path_blend_mm(machine, dialect, options, budget);
    let precision = chipwise_kinematics::precision::PostPrecision::new(post_share);
    let linearization_mm = precision.linearization_mm();
    let rounding_mm = precision.rounding_mm();
    let lever = request.lowering_options.map_or(50.0, |o| {
        o.tool_axis_levers
            .values()
            .copied()
            .fold(o.axis_lever, f64::max)
    });
    let linear = linear_format(machine, options, desc);
    let frame = Frame::new(request.setup.work_from_part).map_err(|e| invalid(e.to_string()))?;
    // A rounded index moves the tip as well as changing its orientation.
    // An earlier operation can set the index for a later, larger cut.
    let tip_lever = if switch == Some(Switch::Pivot) {
        moves
            .iter()
            .map(|(_, m)| {
                let gauge = request
                    .lowered
                    .tools
                    .get(m.tool)
                    .and_then(|tool| tool.gauge_length)
                    .unwrap_or_default();
                pivot::tip_lever(
                    machine,
                    gauge,
                    [m.from, m.to].map(|q| frame.work_point(xyz(q))),
                    Curve::new(m, frame),
                )
            })
            .fold(0.0, f64::max)
    } else {
        0.0
    };
    let rotary = (desc.rotary_decimals..=9).map(num).find(|n| {
        (n.quantum() * 0.5 * rotaries.len() as f64).to_radians() * (lever + tip_lever)
            <= rounding_mm * 0.5
    });
    let Some(rotary) = rotary.filter(|_| lever.is_finite() && lever >= 0.0) else {
        return Err(invalid(
            "Post precision cannot meet the rotary rounding budget".into(),
        ));
    };
    if !precision.allows_linear(linear.decimals)
        || desc.feed_decimals > 9
        || desc.max_line_bytes < 24
    {
        return Err(invalid(
            "Post precision or line size cannot meet the rounding budget".into(),
        ));
    }
    machine
        .kinematics(request.setup)
        .map_err(|e| invalid(e.to_string()))?;
    Ok(Program {
        moves,
        precise_spindle: precise_spindle(request.lowered),
        rotary,
        frame,
        lever,
        linear,
        switch,
        blend_mm,
        rounding_mm,
        linearization_mm,
    })
}

/// Emit one stretch with the program's word precision, starting in the
/// previous stretch's modal state. Lines count from the stretch's first.
/// There is no exit state at a boundary with active wear compensation
/// or a pending tool change.
pub(super) fn emit<'a>(
    request: &'a Request<'a>,
    dialect: &'a dyn Dialect,
    options: &'a Options,
    store: Option<&dyn super::BlockStore>,
    program: &'a Program<'a>,
    stretch: Stretch,
    modal: Option<&Modal>,
) -> Result<(Plan<'a>, Option<Modal>), Error> {
    let moves = program.moves.as_slice();
    let first = moves.first().copied();
    let invalid = |message: String| error(request, first, None, ErrorKind::Input, message);
    let machine = request.machine;
    let desc = dialect.descriptor();
    let multi = !machine.rotaries().is_empty();
    let Program {
        rotary,
        frame,
        lever,
        linear,
        switch,
        blend_mm,
        rounding_mm,
        linearization_mm,
        ..
    } = *program;
    // Readback takes already mounted work coordinates.
    let kin = machine
        .kinematics(&Setup {
            work_from_part: IDENTITY,
            ..request.setup.clone()
        })
        .map_err(|e| invalid(e.to_string()))?;
    let (tool_table, tools, gauge_lengths) = tool_records(request, moves)?;
    let start = first.map_or([0.0; 6], |(_, m)| m.from);
    if request.setup.start_joints.is_some_and(|joints| {
        joints
            .into_iter()
            .zip(start)
            .any(|(a, b)| !a.is_finite() || (a - b).abs() > 1e-6)
    }) && first.is_some()
    {
        return Err(invalid(
            "First lowered move does not start at the setup's initial state".into(),
        ));
    }
    let config = machine_config(request, switch, desc, start, tools);
    // Blending relies on the start blocks' exact path. Native splines run in
    // exact path, or with no path mode written in the controller's own, which
    // rounds only where a spline meets a line (#363).
    let (_, baseline, _) = start_path_control(desc, options);
    let spline_sources = spline_sources(request, dialect, options);
    let native_splines = spline_sources
        .iter()
        .map(|(&key, &index)| (key, &request.lowered.splines[index]))
        .collect();
    let first_move = moves.partition_point(|(item, _)| *item < stretch.items.0);
    let mut writer = Writer {
        blocks: store.map(|s| super::blocks::Run::new(&request.lowered.ops, s)),
        request,
        dialect,
        desc,
        options,
        switch,
        linear,
        rotary,
        feed: num(desc.feed_decimals),
        current_tool: None,
        wear_active: None,
        wear_checked: false,
        coolant: Coolant {
            mist: false,
            flood: false,
        },
        angles: abc(start),
        spindle: None,
        pending_m6: None,
        stretch,
        line: 0,
        move_index: first_move,
        at: first.map(|(item, motion)| At { item, motion }),
        native_splines,
        spline_sources,
        blend_mm,
        active_blend_mm: 0.0,
        plan: Plan {
            frame,
            kin,
            tool_table,
            moves,
            first_item: stretch.items.0,
            first_move,
            multi,
            pivot: switch == Some(Switch::Pivot),
            vector: multi && options.orientation == Orientation::Vector,
            pieces: Vec::new(),
            dwells: Vec::new(),
            events: Vec::new(),
            item_context: Vec::new(),
            work_offset_line: usize::MAX,
            positioning_blocks: BTreeMap::new(),
            line_warnings: Vec::new(),
            converted_feeds: BTreeMap::new(),
            operation_comment_lines: Vec::new(),
            rotary_epsilon: rotary.quantum() * 0.5001 + 1e-9,
            feed_epsilon: num(desc.feed_decimals).quantum() * 0.5001 + 1e-9,
            feed_format: num(desc.feed_decimals),
            precise_spindle: program.precise_spindle,
            linear_format: linear,
            lever,
            posted: Posted {
                text: String::new(),
                warnings: Vec::new(),
                joint_velocity_warnings: Vec::new(),
                checks: Checks {
                    rounding_mm,
                    linearization_mm,
                    rapid_chord_mm: if switch == Some(Switch::Pivot) {
                        linearization_mm.max(pivot::RAPID_CHORD_MM)
                    } else {
                        linearization_mm
                    },
                    ..Checks::default()
                },
                item_lines: Vec::new(),
                move_lines: Vec::new(),
                tool_changes: Vec::new(),
                decoded_moves: Vec::new(),
                rotary_position_lines: Vec::new(),
                spindle_speeds_rpm: Vec::new(),
                cut_feeds: Vec::new(),
                operation_heights: vec![OperationHeights::default(); request.lowered.ops.len()],
                readback: Default::default(),
                path_control: vec![
                    OperationPathControl {
                        mode: baseline,
                        tolerance_mm: None
                    };
                    request.lowered.ops.len()
                ],
                cycle_time_jerk_s: None,
                machine_config: config,
                gauge_lengths,
                wear_registers: Vec::new(),
            },
        },
    };
    if let Some(modal) = modal {
        writer.restore(modal);
    }
    writer.program()?;
    if let Some((blocks, store)) = writer.blocks.take().zip(store) {
        blocks.publish(&request.lowered.ops, store);
    }
    let exit = writer.modal();
    Ok((writer.plan, exit))
}

/// Whether the program's start sets exact path and nothing else, the path
/// control every operation starts in, and whether a G61 block follows the
/// dialect's start blocks.
pub(super) fn start_path_control(
    desc: Descriptor,
    options: &Options,
) -> (bool, &'static str, bool) {
    let mut controls: Vec<&str> = desc
        .start
        .iter()
        .flat_map(|block| block.split_ascii_whitespace())
        .filter(|word| matches!(*word, "G61" | "G61.1" | "G64"))
        .collect();
    // Only an explicit path mode is written after the start blocks.
    let write =
        matches!(options.path_mode, Some(PathMode::Exact | PathMode::Blend)) && controls.is_empty();
    if write {
        controls.push("G61");
    }
    let baseline = match controls.last().copied() {
        Some("G61") => "G61",
        Some("G61.1") => "G61.1",
        _ => "off",
    };
    (controls == ["G61"], baseline, write)
}

type ToolRecords<'a> = (
    Vec<&'a ToolAssignment>,
    BTreeMap<u32, Tool>,
    BTreeMap<u32, f64>,
);

fn tool_records<'a>(
    request: &'a Request<'a>,
    moves: &[(usize, &TcpMove)],
) -> Result<ToolRecords<'a>, Error> {
    let mut lengths = BTreeMap::new();
    let mut table = Vec::new();
    let mut tools = BTreeMap::new();
    for (index, lowered) in request.lowered.tools.iter().enumerate() {
        let at = moves.iter().find(|(_, m)| m.tool == index).copied();
        let invalid = |msg| error(request, at, None, ErrorKind::Input, msg);
        let assignment = request.tools.get(&lowered.id.0).ok_or_else(|| {
            invalid(format!(
                "No controller assignment for tool {}",
                lowered.id.0
            ))
        })?;
        if let Some((configured, lowered_length)) = request
            .setup
            .gauge_lengths
            .get(&lowered.id.0)
            .copied()
            .zip(lowered.gauge_length)
            && configured != lowered_length
        {
            return Err(invalid(format!(
                "Setup and lowered gauge lengths differ for {}",
                lowered.id.0
            )));
        }
        let length = lowered.gauge_length.unwrap_or_default();
        if assignment.number == 0
            || assignment.length_register == 0
            || !length.is_finite()
            || length < 0.0
            || lengths.insert(assignment.number, length).is_some()
        {
            return Err(invalid(format!(
                "Invalid or duplicate assignment for tool {}",
                lowered.id.0
            )));
        }
        for address in [assignment.number, assignment.length_register] {
            let record = Tool {
                length_mm: length,
                diameter_mm: 0.0,
            };
            if tools
                .insert(address, record.clone())
                .is_some_and(|old| old != record)
            {
                return Err(invalid(format!(
                    "Conflicting gauge lengths for controller register {address}"
                )));
            }
        }
        table.push(assignment);
    }
    Ok((table, tools, lengths))
}

fn machine_config(
    request: &Request<'_>,
    switch: Option<Switch>,
    desc: Descriptor,
    start: Joints,
    tools: BTreeMap<u32, Tool>,
) -> MachineConfig {
    let machine = request.machine;
    let mut axes = [None, None, None];
    for axis in machine.rotaries() {
        let i = axis.name.index();
        let wrapped = machine
            .machine()
            .rotary_axes()
            .iter()
            .any(|joint| joint.wrapped && joint.name.eq_ignore_ascii_case(axis.name.as_str()));
        axes[i - 3] = Some(RotaryAxis {
            initial_deg: start[i],
            rapid_rate_deg_min: axis.max_rate.map_or(360.0, |r| r * 60.0),
            wrapped,
            ..RotaryAxis::default()
        });
    }
    let [rotary_a, rotary_b, rotary_c] = axes;
    let (tcp, tcp_m) = match switch {
        Some(Switch::LengthG { on, off }) => (
            Some(TcpCodes {
                on: vec![on],
                off: vec![off],
            }),
            None,
        ),
        Some(Switch::SeparateM { on, off }) => (None, Some([on, off])),
        Some(Switch::Pivot) | None => (None, None),
    };
    MachineConfig {
        rotary_a,
        rotary_b,
        rotary_c,
        tcp,
        tcp_m,
        tools,
        tcp_cycles: !desc.tcp_cycle_planes.is_empty()
            && matches!(
                switch,
                Some(Switch::LengthG { .. } | Switch::SeparateM { .. })
            ),
        rapid_rate_mm_min: machine.machine().max_rapid_mm_min.unwrap_or(3000.0),
        work_offsets: BTreeMap::from([(
            request.work_offset.code().into(),
            request.setup.work_offset.unwrap_or_default(),
        )]),
        ..MachineConfig::default()
    }
}

fn num(decimals: usize) -> NumberFormat {
    NumberFormat { decimals }
}

const XYZ: &[u8; 3] = b"XYZ";
const IJK: &[u8; 3] = b"IJK";
const WEAR_NUMERICAL_MM: f64 = 1e-10;

fn linuxcnc_biarc_tangents(curve: CubicSpline) -> bool {
    // LinuxCNC 2.9 NURBS_FEED fits 16 biarcs to a G5 cubic. Its quadratic
    // solver divides by 2*(dot(t0, t1)-1), so use G1 at parallel or
    // nearly parallel tangent pairs rather than submitting a singular fit.
    const INTERVALS: u32 = 16;
    const PARALLEL_MARGIN: f64 = 1e-10;
    let tangent = |i| {
        let d = curve.derivative(f64::from(i) / f64::from(INTERVALS));
        d / norm(d.to_array())
    };
    let mut previous = tangent(0);
    for i in 1..=INTERVALS {
        let next = tangent(i);
        if previous.dot(next) >= 1.0 - PARALLEL_MARGIN {
            return false;
        }
        previous = next;
    }
    true
}

pub(super) fn move_semantic(kind: MoveKind) -> (MoveSemantic, &'static str) {
    match kind {
        MoveKind::Rapid => (MoveSemantic::Rapid, "rapid"),
        MoveKind::Lead => (MoveSemantic::Lead, "lead"),
        MoveKind::Plunge => (MoveSemantic::Plunge, "plunge"),
        MoveKind::Ramp => (MoveSemantic::Ramp, "ramp"),
        MoveKind::Cut => (MoveSemantic::Cut, "cut"),
        MoveKind::Link => (MoveSemantic::Link, "link"),
        MoveKind::Retract => (MoveSemantic::Retract, "retract"),
    }
}

impl<'a> Writer<'a> {
    fn bad(&self, message: impl Into<String>) -> Error {
        error(
            self.request,
            self.at.map(|at| (at.item, at.motion)),
            None,
            ErrorKind::Input,
            message,
        )
    }

    fn bad_wear(&self, message: impl Into<String>) -> Error {
        error(
            self.request,
            self.at.map(|at| (at.item, at.motion)),
            None,
            ErrorKind::WearCompensation,
            message,
        )
    }

    fn block(&mut self, block: impl AsRef<str>) -> Result<usize, Error> {
        let block = block.as_ref();
        if block.len() > self.desc.max_line_bytes || block.contains(['\r', '\n']) {
            return Err(self.bad("Controller block exceeds the physical line limit"));
        }
        self.line += 1;
        self.plan.posted.text.push_str(block);
        self.plan.posted.text.push('\n');
        Ok(self.line)
    }

    fn comment(&mut self, prefix: &str, value: &str) -> Result<(), Error> {
        let clean: String = value
            .chars()
            .map(|c| match c {
                '(' | ')' => ' ',
                'Ø' | 'ø' | '⌀' => 'D',
                c if c.is_ascii_graphic() || c == ' ' => c,
                _ => ' ',
            })
            .collect();
        // An operation's comment wraps as if its number had ten digits, so
        // the number, given when the program is joined, never moves a line.
        let width = if prefix.starts_with("OP ") {
            prefix.len().max("OP 0000000000:".len())
        } else {
            prefix.len()
        };
        let max = self.desc.max_line_bytes.saturating_sub(width + 3).max(1);
        if clean.is_empty() {
            self.block(format!("({prefix})"))?;
        } else {
            // The sanitized text is ASCII, so byte slicing cannot split a character.
            for start in (0..clean.len()).step_by(max) {
                self.block(format!(
                    "({prefix} {})",
                    &clean[start..(start + max).min(clean.len())]
                ))?;
            }
        }
        Ok(())
    }

    /// The state the stretch leaves, where the program can be cut.
    fn modal(&self) -> Option<Modal> {
        (self.wear_active.is_none() && self.pending_m6.is_none()).then_some(Modal {
            current_tool: self.current_tool,
            wear_checked: self.wear_checked,
            coolant: self.coolant,
            angles: self.angles,
            active_blend_mm: self.active_blend_mm,
            spindle: self.spindle,
        })
    }

    fn restore(&mut self, modal: &Modal) {
        self.current_tool = modal.current_tool;
        self.wear_checked = modal.wear_checked;
        self.coolant = modal.coolant;
        self.angles = modal.angles;
        self.active_blend_mm = modal.active_blend_mm;
        self.spindle = modal.spindle;
    }

    fn program(&mut self) -> Result<(), Error> {
        if self.stretch.first {
            self.header()?;
        }
        self.items()?;
        if self.stretch.last {
            self.footer()?;
        }
        Ok(())
    }

    fn header(&mut self) -> Result<(), Error> {
        for header in self.request.header_comments {
            self.comment("PROGRAM", header)?;
        }
        if let Some(z) = self.table_clearance() {
            let z = (z * 1000.).ceil() / 1000.;
            self.comment(
                "PROGRAM",
                &format!("Table index clearance at M6 requires tip Z {z:.3} mm or higher in machine-aligned work coordinates."),
            )?;
        }
        // Lowering interns tools at first use. The assignment map is
        // sorted by catalog id and may also contain unused tools.
        for used in &self.request.lowered.tools {
            let id = &used.id.0;
            let tool = &self.request.tools[id];
            let info = tool.comment.as_deref().unwrap_or(id);
            self.comment(
                "TOOL",
                &format!("T{} H{} {info}", tool.number, tool.length_register),
            )?;
        }
        for block in self.desc.start {
            let line = self.block(block)?;
            self.plan.events.extend(
                block
                    .split_ascii_whitespace()
                    .filter(|word| matches!(*word, "G61" | "G61.1" | "G64"))
                    .map(|word| ModalEvent::new(line, EventKind::PathControl, word)),
            );
        }
        // Only an explicit path mode is written; otherwise the controller's
        // startup mode applies.
        if start_path_control(self.desc, self.options).2 {
            let line = self.block("G61")?;
            self.plan
                .events
                .push(ModalEvent::new(line, EventKind::PathControl, "G61"));
        }
        self.plan.work_offset_line = self.block(self.request.work_offset.code())?;
        Ok(())
    }

    fn items(&mut self) -> Result<(), Error> {
        let (start, end) = self.stretch.items;
        let mut prior_op = None;
        let mut items = self
            .request
            .lowered
            .items
            .iter()
            .enumerate()
            .take(end)
            .skip(start);
        while let Some((i, item)) = items.next() {
            let start = self.line + 1;
            let here = self.plan.moves.get(self.move_index).copied().or_else(|| {
                self.move_index
                    .checked_sub(1)
                    .and_then(|n| self.plan.moves.get(n).copied())
            });
            self.at = here.map(|(_, motion)| At { item: i, motion });
            self.plan.item_context.push(here.map(|(_, motion)| motion));
            if self.wear_active.is_some() && !matches!(item, LoweredItem::Move(_)) {
                return Err(self.bad_wear(
                    "Cancel wear compensation with G40 before a reposition, cycle or machine event",
                ));
            }
            if let Some((_, motion)) = here
                && prior_op != Some(motion.op)
            {
                self.set_blend(0.0)?;
                let op = self
                    .request
                    .lowered
                    .ops
                    .get(motion.op)
                    .ok_or_else(|| self.bad("Unknown operation index"))?;
                let name = self.request.operation_names.get(&op.0).unwrap_or(&op.0);
                let first = self.line + 1;
                self.comment(&format!("OP {}:", motion.op + 1), name)?;
                self.plan.operation_comment_lines.extend(first..=self.line);
                prior_op = Some(motion.op);
            }
            let mut spline = None;
            if !matches!(item, LoweredItem::Move(_)) {
                self.set_blend(0.0)?;
            }
            match item {
                LoweredItem::Move(motion) => {
                    let op = &self
                        .request
                        .lowered
                        .ops
                        .get(motion.op)
                        .ok_or_else(|| self.bad("Unknown operation index"))?
                        .0;
                    let allowance = self
                        .options
                        .operation_blend_caps_mm
                        .get(op)
                        .copied()
                        .unwrap_or(self.blend_mm)
                        .min(self.blend_mm);
                    // G64 controls the termination of the block it precedes.
                    // Make the final cut of a run terminate in exact path so
                    // LinuxCNC cannot blend that endpoint into the next move.
                    let blend = if allowance > 0.0
                        && !self.options.exact_operations.contains(op)
                        && self.current_tool == Some(motion.tool)
                        && self.wear_active.is_none()
                        && self.blend_line(motion)?
                        && let Some(LoweredItem::Move(next)) = self
                            .request
                            .lowered
                            .items
                            .get(i + 1)
                            .filter(|_| i + 1 < end)
                        && next.op == motion.op
                        && next.tool == motion.tool
                        && next.from == motion.to
                        && self.blend_line(next)?
                    {
                        allowance
                    } else {
                        0.0
                    };
                    self.set_blend(blend)?;
                    let first_piece = self.plan.pieces.len();
                    spline = self.spline(i, motion)?;
                    if spline.is_none() {
                        self.motion(motion)?;
                    }
                    if self.active_blend_mm > 0.0 && self.plan.pieces.len() > first_piece {
                        self.plan.posted.path_control[motion.op] = OperationPathControl {
                            mode: "G64",
                            tolerance_mm: Some(self.active_blend_mm),
                        };
                    }
                }
                LoweredItem::Reposition(reposition) => {
                    self.reposition(&reposition.expanded)?;
                }
                LoweredItem::Cycle(cycle) => self.cycle(cycle, self.spindle)?,
                LoweredItem::Event(event) => {
                    if let MachineEvent::Spindle { rpm, .. } = event
                        && let Some((next_item, motion)) = here
                        && next_item > i
                        && motion.spindle_rpm == Some(*rpm)
                        && self.current_tool != Some(motion.tool)
                        && !self.request.lowered.items[i + 1..next_item]
                            .iter()
                            .any(|item| {
                                matches!(item, LoweredItem::Event(MachineEvent::ToolChange { .. }))
                            })
                    {
                        self.tool_change(motion.tool)?;
                    }
                    let mut spindle = self.spindle;
                    self.event(event, &mut spindle)?;
                    self.spindle = spindle;
                }
            }
            self.plan.posted.item_lines.push(self.range(start));
            if let Some((count, lines)) = spline {
                for (_, item) in items.by_ref().take(count - 1) {
                    let LoweredItem::Move(motion) = item else {
                        unreachable!("spline run contains only individual moves");
                    };
                    self.plan.item_context.push(Some(motion));
                    self.plan.posted.item_lines.push(Some(lines));
                }
            }
        }
        Ok(())
    }

    fn footer(&mut self) -> Result<(), Error> {
        if self.wear_active.is_some() {
            return Err(self.bad_wear("Cancel wear compensation with G40 before program end"));
        }
        self.set_blend(0.0)?;
        self.require_table_park()?;
        if let Some(floor) = self
            .request
            .lowering_options
            .and_then(|o| o.xyz_entry_clearance_z)
            && let Some((_, last)) = self.plan.moves.last()
            && self.plan.frame.work_point(xyz(last.to))[2] + 1e-8 < floor
        {
            return Err(self.bad("Retract to the XYZ setup clearance before ending the program"));
        }
        self.plan.posted.wear_registers.sort_unstable();
        self.plan.posted.wear_registers.dedup();
        let shutdown = self.block("M5 M9")?;
        self.expect_spindle(shutdown, "M5", None, Some(DecodedDirection::Off));
        self.expect_coolant(shutdown, "M9");
        // Stay at the final checked retract. Even a zero orientation can
        // be many absolute turns from coordinate zero.
        if self.table_clearance().is_some() || self.switch.is_some() {
            self.cancel()?;
        }
        for block in self.desc.end {
            self.block(block)?;
        }
        Ok(())
    }

    fn set_blend(&mut self, blend_mm: f64) -> Result<(), Error> {
        if self.active_blend_mm == blend_mm {
            return Ok(());
        }
        let (code, line) = if blend_mm > 0.0 {
            let word = PATH_FORMAT.word('P', blend_mm).map_err(|e| self.bad(e))?;
            ("G64", self.block(format!("G64 {word} Q0"))?)
        } else {
            ("G61", self.block("G61")?)
        };
        let mut event = ModalEvent::new(line, EventKind::PathControl, code);
        event.path_mm = (blend_mm > 0.0).then_some(blend_mm);
        self.plan.events.push(event);
        self.active_blend_mm = blend_mm;
        Ok(())
    }

    fn blend_line(&self, motion: &TcpMove) -> Result<bool, Error> {
        blend_line(motion, self.plan.frame, self.linear, &self.spline_sources)
            .map_err(|message| self.bad(message))
    }

    fn range(&self, first: usize) -> Option<Lines> {
        (first <= self.line).then_some(Lines {
            first,
            last: self.line,
        })
    }

    fn cancel(&mut self) -> Result<(), Error> {
        match self.switch {
            Some(Switch::SeparateM { off, .. }) => {
                self.switch_m(off)?;
                self.tool_length("G49", None)?;
            }
            Some(Switch::LengthG { off, .. }) => {
                self.tool_length(&g_word(off), None)?;
            }
            Some(Switch::Pivot) | None => {
                self.tool_length("G49", None)?;
            }
        }
        Ok(())
    }

    fn switch_m(&mut self, code: u16) -> Result<(), Error> {
        let line = self.block(format!("M{code}"))?;
        self.plan.events.push(ModalEvent::new(
            line,
            EventKind::TcpModeChange,
            format!("M{code}"),
        ));
        Ok(())
    }

    fn tool_length(&mut self, code: &str, register: Option<u32>) -> Result<usize, Error> {
        let line = match register {
            Some(h) => self.block(format!("{code} H{h}"))?,
            None => self.block(code)?,
        };
        let mut expected = ModalEvent::new(line, EventKind::ToolLengthOffsetChange, code);
        expected.register = register;
        self.plan.events.push(expected);
        Ok(line)
    }

    fn tool_change(&mut self, index: usize) -> Result<(), Error> {
        self.require_table_park()?;
        let tool = *self
            .plan
            .tool_table
            .get(index)
            .ok_or_else(|| self.bad("Unknown lowered tool index"))?;
        if self.switch.is_some() || self.current_tool.is_some() {
            self.cancel()?;
        }
        let retract_line = if self.options.g28 {
            let line = self.block("G91 G28 Z0")?;
            self.block("G90")?;
            self.plan
                .posted
                .machine_config
                .tool_change_retract_lines
                .insert(line);
            Some(line)
        } else {
            None
        };
        let line = self.block(format!("T{} M6", tool.number))?;
        let next = self.next_for_tool(index);
        if let Some(next) = next
            && self.plan.multi
        {
            let target = grid(self.rotary, abc(next.from)).map_err(|e| self.bad(e))?;
            self.rotary_position(target)?;
        }
        // Establish Z, then XY in the machine-aligned, length-compensated
        // work frame. After TCP engages a Z-only command in the part frame
        // could move the carriage laterally on a tilted table.
        let entry = next.zip(self.table_clearance());
        let length_line = match self.switch {
            Some(Switch::LengthG { on, .. }) if entry.is_none() => {
                self.tool_length(&g_word(on), Some(tool.length_register))?
            }
            mode => {
                let length_line = self.tool_length("G43", Some(tool.length_register))?;
                if let Some((motion, floor)) = entry {
                    let position = self.table_position(motion, floor)?;
                    self.positioning_blocks(position)?;
                    let safe_z = &mut self.plan.posted.operation_heights[motion.op]
                        .safe_z_after_tool_change_mm;
                    *safe_z = Some(safe_z.map_or(position[2], |z| z.max(position[2])));
                }
                match mode {
                    Some(Switch::SeparateM { on, .. }) => self.switch_m(on)?,
                    Some(Switch::LengthG { on, .. }) => {
                        self.tool_length(&g_word(on), Some(tool.length_register))?;
                    }
                    _ => {}
                }
                length_line
            }
        };
        self.plan.posted.tool_changes.push(ToolChange {
            line,
            retract_line,
            length_line,
            number: tool.number,
        });
        self.plan.line_warnings.push((
            line,
            format!(
                "unchecked controller-managed M6 route and arrival pose.{}",
                if retract_line.is_some() {
                    " G28 retract is unchecked."
                } else {
                    ""
                }
            ),
        ));

        self.current_tool = Some(index);
        self.wear_checked = false;
        self.pending_m6 = Some(line);
        Ok(())
    }

    fn table_clearance(&self) -> Option<f64> {
        self.request.lowering_options?.table_clearance_z
    }

    fn require_table_park(&self) -> Result<(), Error> {
        let Some(floor) = self.table_clearance() else {
            return Ok(());
        };
        let Some(index) = self.move_index.checked_sub(1) else {
            return Ok(());
        };
        let (_, previous) = self.plan.moves[index];
        let position = pivot::carriage(
            self.plan.kin.as_ref(),
            self.plan.frame.work_point(xyz(previous.to)),
            abc(previous.to),
            self.gauge(previous)?,
        );
        if position[2] + 1e-8 < floor {
            return Err(self
                .bad("Retract above table clearance before changing tools or ending the program"));
        }
        Ok(())
    }

    fn table_position(&self, motion: &TcpMove, floor: f64) -> Result<Point, Error> {
        let start = self.plan.frame.work_point(xyz(motion.from));
        let position = pivot::carriage(
            self.plan.kin.as_ref(),
            start,
            abc(motion.from),
            self.gauge(motion)?,
        );
        if !self.plan.multi || position[2] + 1e-8 < floor {
            return Err(self.bad("Lowered table entry does not start at clearance"));
        }
        let mut rounded = grid(self.linear, position).map_err(|e| self.bad(e))?;
        if rounded[2] + 1e-8 < floor {
            rounded[2] = self
                .linear
                .rounded(rounded[2] + self.linear.quantum())
                .map_err(|e| self.bad(e))?;
        }
        Ok(rounded)
    }

    fn next_for_tool(&self, tool: usize) -> Option<&'a TcpMove> {
        self.at
            .as_ref()
            .map(|at| at.motion)
            .filter(|motion| motion.tool == tool)
            .or_else(|| {
                self.plan.moves[self.move_index.min(self.plan.moves.len())..]
                    .iter()
                    .map(|(_, motion)| *motion)
                    .find(|motion| motion.tool == tool)
            })
    }

    /// Turn with the spindle withdrawn and compensation off. Never assume
    /// where the rotaries stood when this program began.
    fn rotary_position(&mut self, target: Point) -> Result<(), Error> {
        let rotaries = self.request.machine.rotaries();
        let mut words = vec!["G0".to_string()];
        for axis in rotaries {
            let i = axis.name.index() - 3;
            words.push(self.rotary_word(axis.name, i, target[i])?);
        }
        let block = words.join(" ");
        let line = self.block(&block)?;
        self.plan.positioning_blocks.insert(line, block);
        self.plan.posted.rotary_position_lines.push(line);
        self.angles = target;
        Ok(())
    }

    /// The word that turns rotary `name` (slot `i`) to the unwrapped
    /// `angle`. A wrapped address is the angle modulo 360, negative when the
    /// turn is negative, so the controller turns the same way whether it
    /// follows the word's sign or the shorter way round. A turn of half a
    /// revolution or more would be read differently by the two.
    fn rotary_word(&self, name: JointName, i: usize, angle: f64) -> Result<String, Error> {
        let letter = name.as_str().as_bytes()[0].to_ascii_uppercase();
        let wrapped = self
            .request
            .machine
            .machine()
            .rotary_axes()
            .iter()
            .any(|axis| axis.wrapped && axis.name.eq_ignore_ascii_case(name.as_str()));
        if !wrapped {
            return self
                .rotary
                .word(letter.into(), angle)
                .map_err(|e| self.bad(e));
        }
        let turn = angle - self.angles[i];
        if turn.abs() >= 180.0 - self.plan.rotary_epsilon {
            return Err(self.bad(format!(
                "A wrapped {} turn of {turn:.3}° is half a revolution or more; its direction would depend on the controller",
                letter as char
            )));
        }
        let address = self
            .rotary
            .rounded(angle.rem_euclid(360.0))
            .map_err(|e| self.bad(e))?
            % 360.0;
        let address = if turn < 0.0 { address - 360.0 } else { address };
        self.rotary
            .word(letter.into(), address)
            .map_err(|e| self.bad(e))
    }

    fn prepare(&mut self, motion: &TcpMove) -> Result<(), Error> {
        if !motion.from.into_iter().chain(motion.to).all(f64::is_finite)
            || !motion.duration_s.is_finite()
            || motion.duration_s < 0.0
            || self.request.lowered.ops.get(motion.op).is_none()
        {
            return Err(self.bad("Invalid lowered motion or operation reference"));
        }
        if self.current_tool != Some(motion.tool) {
            self.tool_change(motion.tool)?;
        }
        if let Some(line) = self.pending_m6.take() {
            let start = self.plan.frame.work_point(xyz(motion.from));
            let mut tip = grid(self.linear, start).map_err(|e| self.bad(e))?;
            if let Some(clearance) = self
                .request
                .lowering_options
                .and_then(|options| options.xyz_entry_clearance_z)
            {
                if self.plan.multi || start[2] + 1e-9 < clearance {
                    return Err(self.bad("Lowered XYZ entry does not start at clearance"));
                }
                if let Some(floor) = super::readback::xyz_rapid_floor(self.request, motion.op) {
                    if start[2] + 1e-8 < floor {
                        return Err(self.bad(
                            "Lowered XYZ tool-change entry is below the operation's clearance plane",
                        ));
                    }
                    if tip[2] + 1e-8 < floor {
                        // Keep the lateral M6 entry at or above the plane on the
                        // configured grid. Readback checks the rounded descent.
                        tip[2] = self
                            .linear
                            .rounded(tip[2] + self.linear.quantum())
                            .map_err(|e| self.bad(e))?;
                    }
                }
                self.positioning_blocks(tip)?;
                let safe_z =
                    &mut self.plan.posted.operation_heights[motion.op].safe_z_after_tool_change_mm;
                *safe_z = Some(safe_z.map_or(tip[2], |previous| previous.max(tip[2])));
            }
            let tool_number = self.plan.tool_table[motion.tool].number;
            let gauge = self.plan.posted.gauge_lengths[&tool_number];
            let entry = if let Some(floor) = self.table_clearance() {
                self.table_position(motion, floor)?
            } else {
                xyz(self
                    .plan
                    .kin
                    .joints_for_tip(tip, joints(tip, abc(motion.from)), gauge))
            };
            let mut offset = self.request.setup.work_offset.unwrap_or_default();
            // G43 applies Z before M-code switches (and stays in effect on XYZ).
            if self.table_clearance().is_some()
                || !matches!(self.switch, Some(Switch::LengthG { .. }))
            {
                offset[2] += gauge;
            }
            self.plan
                .posted
                .machine_config
                .tool_change_xyz_by_line
                .insert(line, add(entry, offset));
        }
        Ok(())
    }

    fn positioning_blocks(&mut self, [x, y, z]: Point) -> Result<(), Error> {
        // M6 may leave the controller at any XY. Establish work Z before
        // programming either lateral coordinate. Readback models the M6
        // arrival at the entry target, so these blocks have no known length.
        let word = |axis, target| self.linear.word(axis, target).map_err(|e| self.bad(e));
        let lift = format!("G0 {}", word('Z', z)?);
        let traverse = format!("G0 {} {}", word('X', x)?, word('Y', y)?);
        for block in [lift, traverse] {
            let line = self.block(&block)?;
            self.plan.positioning_blocks.insert(line, block);
        }
        Ok(())
    }

    fn event(
        &mut self,
        event: &MachineEvent,
        spindle: &mut Option<(f64, SpindleDirection)>,
    ) -> Result<(), Error> {
        match event {
            MachineEvent::ToolChange { tool, .. } => {
                let i = self
                    .request
                    .lowered
                    .tools
                    .iter()
                    .position(|t| t.id == *tool)
                    .ok_or_else(|| self.bad(format!("Unknown event tool {}", tool.0)))?;
                self.tool_change(i)?;
            }
            MachineEvent::Spindle { rpm, direction } => {
                self.spindle(*rpm, *direction)?;
                *spindle = Some((*rpm, *direction));
            }
            MachineEvent::SpindleStop => {
                self.spindle_stop()?;
                *spindle = None;
            }
            MachineEvent::Coolant(mode) => {
                let code = self
                    .dialect
                    .coolant_code(*mode, self.options)
                    .ok_or_else(|| {
                        error(
                            self.request,
                            self.at.map(|at| (at.item, at.motion)),
                            None,
                            ErrorKind::UnsupportedCoolant,
                            format!("The dialect does not declare this coolant output ({mode:?})"),
                        )
                    })?;
                let line = self.block(code)?;
                self.expect_coolant(line, code);
            }
            MachineEvent::Dwell { seconds } => self.dwell(*seconds)?,
            MachineEvent::Stop { optional } => {
                let code = if *optional { "M1" } else { "M0" };
                let line = self.block(code)?;
                self.plan
                    .events
                    .push(ModalEvent::new(line, EventKind::ProgramStop, code));
            }
            MachineEvent::Comment(text) => self.comment("PASS:", text)?,
        }
        Ok(())
    }

    fn spindle(&mut self, rpm: f64, direction: SpindleDirection) -> Result<(), Error> {
        if rpm <= 0.0 {
            return Err(self.bad("Spindle speed must be positive"));
        }
        let rpm = self.plan.spindle_speed(rpm);
        let speed = self.feed.word('S', rpm).map_err(|e| self.bad(e))?;
        let (m, direction) = if direction == SpindleDirection::Cw {
            ("M3", DecodedDirection::Cw)
        } else {
            ("M4", DecodedDirection::Ccw)
        };
        let rpm = self.feed.rounded(rpm).map_err(|e| self.bad(e))?;
        if rpm <= 0.0 {
            return Err(self.bad("Spindle speed rounds to zero"));
        }
        let line = self.block(format!("{speed} {m}"))?;
        self.expect_spindle(line, "S", Some(rpm), None);
        self.expect_spindle(line, m, Some(rpm), Some(direction));
        Ok(())
    }

    fn spindle_stop(&mut self) -> Result<(), Error> {
        let line = self.block("M5")?;
        self.expect_spindle(line, "M5", None, Some(DecodedDirection::Off));
        Ok(())
    }

    fn expect_spindle(
        &mut self,
        line: usize,
        code: &str,
        rpm: Option<f64>,
        direction: Option<DecodedDirection>,
    ) {
        let mut expected = ModalEvent::new(line, EventKind::SpindleChange, code);
        expected.rpm = rpm;
        expected.direction = direction;
        self.plan.events.push(expected);
    }

    fn expect_coolant(&mut self, line: usize, code: &str) {
        match code {
            "M7" => self.coolant.mist = true,
            "M8" => self.coolant.flood = true,
            _ => {
                self.coolant = Coolant {
                    mist: false,
                    flood: false,
                }
            }
        }
        let mut expected = ModalEvent::new(line, EventKind::CoolantChange, code);
        expected.coolant = Some(self.coolant);
        self.plan.events.push(expected);
    }

    fn dwell(&mut self, seconds: f64) -> Result<(), Error> {
        if seconds < 0.0 {
            return Err(self.bad("Dwell duration must be nonnegative"));
        }
        let word = self.feed.word('P', seconds).map_err(|e| self.bad(e))?;
        let line = self.block(format!("G4 {word}"))?;
        self.plan.dwells.push((line, seconds));
        Ok(())
    }

    fn remember(&mut self, motion: &TcpMove, lines: Option<Lines>) {
        self.plan.posted.move_lines.push(MoveLines {
            item: self.plan.moves[self.move_index].0,
            operation: motion.op,
            source: motion.source,
            lines,
        });
        self.move_index += 1;
    }

    fn wear_motion(
        &mut self,
        motion: &TcpMove,
        from: Point,
        to: Point,
    ) -> Result<Option<CompensationChange>, Error> {
        let change = motion.tag.as_ref().and_then(|tag| tag.wear);
        if self.wear_active.is_none() && change.is_none() {
            return Ok(None);
        }
        let identity = (motion.op, motion.tool);
        if self.wear_active.is_some_and(|active| active != identity)
            || !matches!(
                motion.semantic,
                MoveKind::Cut | MoveKind::Lead | MoveKind::Ramp
            )
            || motion.motion == TcpMotion::Rapid
            || abc(motion.from) != abc(motion.to)
            || motion.flags.rewind
        {
            return Err(self.bad_wear(
                "Wear compensation requires fixed-axis cutting with one tool. Use G40 before linking, repositioning or changing tools.",
            ));
        }
        if motion.flags.subdivided {
            return Err(self.bad_wear("Wear compensation requires unmodified lines and arcs"));
        }
        if let Some(change) = change {
            if motion.motion != TcpMotion::Linear || motion.semantic != MoveKind::Lead {
                return Err(self.bad_wear("Switch wear compensation on a linear feed lead"));
            }
            let turn_off = change == CompensationChange::Off;
            if self.wear_active.is_some() != turn_off {
                return Err(
                    self.bad_wear("Wear compensation must alternate between G41/G42 and G40")
                );
            }
            self.wear_active = (!turn_off).then_some(identity);
        }
        if motion.motion == TcpMotion::Linear {
            self.check_wear_line(change, from, to)?;
        }
        Ok(change)
    }

    fn check_wear_line(
        &self,
        change: Option<CompensationChange>,
        from: Point,
        to: Point,
    ) -> Result<(), Error> {
        let from = grid(self.linear, from).map_err(|e| self.bad_wear(e))?;
        let to = grid(self.linear, to).map_err(|e| self.bad_wear(e))?;
        let length = chipwise_trig::hypot(to[0] - from[0], to[1] - from[1]);
        let (lead, minimum) = match change {
            Some(CompensationChange::Left | CompensationChange::Right) => {
                ("entry", MAX_WEAR_RADIUS_MM)
            }
            Some(CompensationChange::Off) => ("exit", 2.0 * MAX_WEAR_RADIUS_MM),
            None if length > 0.0 => return Ok(()),
            None => {
                return Err(self.bad_wear("Wear compensation requires XY motion on a feed line"));
            }
        };
        if length <= minimum + WEAR_NUMERICAL_MM {
            return Err(self.bad_wear(format!(
                "Wear compensation {lead} needs a rounded XY lead longer than {minimum} mm"
            )));
        }
        Ok(())
    }

    fn check_wear_arc(&self, arc: ArcBlock, from: Point, to: Point) -> Result<(), Error> {
        let from = grid(self.linear, from).map_err(|e| self.bad_wear(e))?;
        let to = grid(self.linear, to).map_err(|e| self.bad_wear(e))?;
        let center = add(from, arc.offsets);
        let radius = |p: Point| chipwise_trig::hypot(p[0] - center[0], p[1] - center[1]);
        // Either sign of wear is allowed, so the arc becomes concave relative
        // to the applied offset at one of the two limits.
        if radius(from).min(radius(to)) <= MAX_WEAR_RADIUS_MM + WEAR_NUMERICAL_MM {
            return Err(self.bad_wear(format!(
                "Arc radius must exceed the maximum wear radius of {MAX_WEAR_RADIUS_MM} mm"
            )));
        }
        Ok(())
    }

    fn motion(&mut self, motion: &'a TcpMove) -> Result<(), Error> {
        self.at = Some(At {
            item: self.plan.moves[self.move_index].0,
            motion,
        });
        let from = self.plan.frame.work_point(xyz(motion.from));
        let mut to = self.plan.frame.work_point(xyz(motion.to));
        if self.move_index + 1 == self.plan.moves.len()
            && motion.motion == TcpMotion::Rapid
            && from[..2] == to[..2]
            && let Some(floor) = self
                .request
                .lowering_options
                .and_then(|o| o.xyz_entry_clearance_z)
            && to[2] + 1e-8 >= floor
            && self.linear.rounded(to[2]).map_err(|e| self.bad(e))? + 1e-8 < floor
        {
            // As at M6, keep a fractional clearance above the requested
            // plane on the post grid. Only adjust a final vertical rapid.
            to[2] += self.linear.quantum();
        }
        let change = self.wear_motion(motion, from, to)?;
        self.prepare(motion)?;
        if self.wear_active.is_some() && !self.wear_checked {
            let tool = self.plan.tool_table[motion.tool].number;
            // The TCP post declares G21 in its startup block.
            for block in chipwise_gcode::linuxcnc::wear_guard_blocks(
                tool,
                self.line + 1,
                false,
                2.0 * MAX_WEAR_RADIUS_MM,
            ) {
                self.block(block)?;
            }
            self.wear_checked = true;
        }
        let first = self.line + 1;
        if let Some(curve) = Curve::new(motion, self.plan.frame) {
            if !curve.valid() || abc(motion.from) != abc(motion.to) {
                return Err(
                    self.bad("An analytic arc requires valid geometry and stationary rotaries")
                );
            }
            let command_curve = if self.plan.pivot {
                pivot::carriage_curve(
                    self.plan.kin.as_ref(),
                    curve,
                    abc(motion.from),
                    self.gauge(motion)?,
                )
            } else {
                curve
            };
            let planes = if self.wear_active.is_some() {
                &[Plane::Xy]
            } else if self.plan.multi && !self.plan.pivot {
                self.desc.tcp_arc_planes
            } else {
                &[Plane::Xy, Plane::Zx, Plane::Yz]
            };
            if let Some(arc) = ArcBlock::fit(
                command_curve,
                planes,
                self.linear,
                self.plan.posted.checks.rounding_mm * 0.45,
            ) {
                if self.wear_active.is_some() {
                    self.check_wear_arc(arc, from, to)?;
                }
                self.arc(motion, command_curve.to, arc)?;
                self.plan.posted.checks.arcs += 1;
            } else {
                if self.wear_active.is_some() {
                    return Err(self.bad_wear(
                        "Wear compensation requires the arc to fit the programmed G17 XY plane without chord approximation",
                    ));
                }
                let count = curve
                    .chord_pieces(self.plan.posted.checks.linearization_mm, motion.semantic)
                    .ok_or_else(|| self.bad("Arc exceeds the post linearization work limit"))?;
                let mut previous = from;
                for i in 1..=count {
                    let fraction = [(i - 1) as f64 / count as f64, i as f64 / count as f64];
                    let point = curve.at(fraction[1]);
                    self.line_motion(motion, previous, point, fraction, None)?;
                    previous = point;
                }
                self.plan.posted.checks.linearized_arcs += 1;
            }
        } else {
            self.line_motion(motion, from, to, [0.0, 1.0], change)?;
        }
        self.remember(motion, self.range(first));
        Ok(())
    }

    fn spline(&mut self, item: usize, first: &'a TcpMove) -> Result<Option<(usize, Lines)>, Error> {
        let key = (first.op, first.source.span, first.source.index);
        let Some(spline) = self
            .native_splines
            .remove(&key)
            .filter(|span| span.native_travel_checked && self.wear_active.is_none())
        else {
            return Ok(None);
        };
        let Feed::PerMinute(feed) = first.feed else {
            return Ok(None);
        };
        let controls = spline.curve.control_points().map(|p| p.to_array());
        if controls[0] != xyz(first.from) {
            return Ok(None);
        }
        let controls_work = controls.map(|p| self.plan.frame.work_point(p));
        let [start, p1, p2, end] = controls_work;
        if controls_work.iter().any(|p| p[2] != start[2]) {
            return Ok(None);
        }
        let incoming = sub(p1, start);
        let outgoing = sub(p2, end);
        let [
            Ok(start_grid),
            Ok(incoming_grid),
            Ok(outgoing_grid),
            Ok(end_grid),
        ] = [start, incoming, outgoing, end].map(|p| grid(self.linear, p))
        else {
            return Ok(None);
        };
        // Quantization must preserve regular motion and nonzero endpoint
        // tangents for the controller's cubic-to-biarc planner.
        let Ok(rounded) = CubicSpline::new(
            [
                start_grid,
                add(start_grid, incoming_grid),
                add(end_grid, outgoing_grid),
                end_grid,
            ]
            .map(Point3::from_array),
        ) else {
            return Ok(None);
        };
        if !linuxcnc_biarc_tangents(rounded) {
            return Ok(None);
        }
        let mut count = 0;
        let mut prior = first.from;
        for entry in &self.request.lowered.items[item..] {
            let LoweredItem::Move(motion) = entry else {
                break;
            };
            if motion.op != first.op || motion.source != first.source {
                break;
            }
            if motion.motion != TcpMotion::Linear
                || motion.from != prior
                || abc(motion.from) != abc(motion.to)
                || motion.feed != first.feed
                || motion.semantic != first.semantic
                || motion.tool != first.tool
                || motion.spindle_rpm != first.spindle_rpm
                || motion.tag.as_ref().is_some_and(|tag| {
                    tag.wear.is_some() || tag.compensation != CompensationSide::Off
                })
                || motion.flags.rewind
                || !motion.to.into_iter().all(f64::is_finite)
                || !motion.duration_s.is_finite()
                || motion.duration_s < 0.0
            {
                return Ok(None);
            }
            prior = motion.to;
            count += 1;
        }
        if count == 0 || xyz(prior) != controls[3] {
            return Ok(None);
        }
        let mut words = vec!["G17".into(), "G5".into()];
        for (letter, value) in ['X', 'Y', 'I', 'J', 'P', 'Q'].into_iter().zip([
            end[0],
            end[1],
            incoming[0],
            incoming[1],
            outgoing[0],
            outgoing[1],
        ]) {
            let Ok(word) = self.linear.word(letter, value) else {
                return Ok(None);
            };
            words.push(word);
        }
        let rate = Rate::Linear(shop_units(feed));
        self.feed_words(&mut words, rate)?;
        words.push(format!("(CAM move: {})", move_semantic(first.semantic).1));
        let block = words.join(" ");
        if block.len() > self.desc.max_line_bytes {
            return Ok(None);
        }
        self.prepare(first)?;
        let line = self.block(block)?;
        self.plan.pieces.push(Piece {
            line,
            move_index: self.move_index,
            index_steps: 1,
            fraction: [0.0, 1.0],
            rate,
            arc_plane: None,
            cycle_code: None,
            spline: Some(Cubic { controls_work }),
        });
        let lines = Lines {
            first: line,
            last: line,
        };
        for _ in 0..count {
            self.remember(self.plan.moves[self.move_index].1, Some(lines));
        }
        self.plan.posted.checks.splines += 1;
        Ok(Some((count, lines)))
    }

    fn arc(&mut self, motion: &TcpMove, to: Point, arc: ArcBlock) -> Result<(), Error> {
        let rate = self.rate(motion, None)?;
        let mut words = vec![
            plane_word(arc.plane).into(),
            if arc.clockwise { "G2" } else { "G3" }.into(),
        ];
        self.coordinates(&mut words, XYZ, to, self.linear)?;
        let [u, v, _] = plane_axes(arc.plane);
        for i in [u, v] {
            words.push(
                self.linear
                    .word(IJK[i].into(), arc.offsets[i])
                    .map_err(|e| self.bad(e))?,
            );
        }
        if arc.turn_count != 1 {
            words.push(format!("P{}", arc.turn_count));
        }
        self.feed_words(&mut words, rate)?;
        let line = self.block(words.join(" "))?;
        self.plan.pieces.push(Piece {
            line,
            move_index: self.move_index,
            index_steps: 1,
            fraction: [0.0, 1.0],
            rate,
            arc_plane: Some(arc.plane),
            cycle_code: None,
            spline: None,
        });
        Ok(())
    }

    fn line_motion(
        &mut self,
        motion: &TcpMove,
        from: Point,
        to: Point,
        fraction: [f64; 2],
        wear: Option<CompensationChange>,
    ) -> Result<(), Error> {
        let Some(blocks) = &mut self.blocks else {
            return self.emit_line_motion(motion, from, to, fraction, wear);
        };
        // Fixed ABC leaves the writer's rotary state untouched. Rapid and
        // explicit G94 moves read no incoming feed mode, tool or spindle
        // state here. Preparation has already handled all modal transitions.
        let angles = abc(motion.from);
        let feed = match (motion.motion, motion.feed) {
            (TcpMotion::Rapid, Feed::Rapid) => None,
            (TcpMotion::Linear, Feed::PerMinute(f)) => Some(shop_units(f)),
            _ => return self.emit_line_motion(motion, from, to, fraction, wear),
        };
        if self.plan.pivot || wear.is_some() || angles != abc(motion.to) {
            return self.emit_line_motion(motion, from, to, fraction, wear);
        }
        let read = super::blocks::Line {
            from: from.map(f64::to_bits),
            to: to.map(f64::to_bits),
            abc: angles.map(f64::to_bits),
            feed: feed.map(f64::to_bits),
            linear_decimals: self.linear.decimals,
            rotary_decimals: self.rotary.decimals,
            feed_decimals: self.feed.decimals,
        };
        if let Some(block) = blocks.lookup(motion.op, &read) {
            blocks.record(motion.op, read, block.clone(), true);
            if let Some(block) = block {
                let line = self.block(block.as_ref())?;
                self.plan.pieces.push(Piece {
                    line,
                    move_index: self.move_index,
                    index_steps: 1,
                    fraction,
                    rate: feed.map_or(Rate::Rapid, Rate::Linear),
                    arc_plane: None,
                    cycle_code: None,
                    spline: None,
                });
            }
            return Ok(());
        }
        let start = self.plan.posted.text.len();
        self.emit_line_motion(motion, from, to, fraction, wear)?;
        let block = self.plan.posted.text[start..]
            .strip_suffix('\n')
            .map(std::sync::Arc::<str>::from);
        if let Some(blocks) = &mut self.blocks {
            blocks.record(motion.op, read, block, false);
        }
        Ok(())
    }

    fn emit_line_motion(
        &mut self,
        motion: &TcpMove,
        from: Point,
        to: Point,
        fraction: [f64; 2],
        wear: Option<CompensationChange>,
    ) -> Result<(), Error> {
        if self.plan.pivot {
            return self.pivot_line(motion, from, to, fraction);
        }
        let held = if motion.motion == TcpMotion::Rapid && abc(motion.from) == abc(motion.to) {
            held_axes(from, to, self.linear)
        } else {
            [false; 3]
        };
        let start = grid(self.linear, from).map_err(|e| self.bad(e))?;
        let end = grid(self.linear, to).map_err(|e| self.bad(e))?;
        let still_tip = (0..3).all(|i| held[i] || start[i] == end[i]);
        let a = grid(self.rotary, abc(motion.from)).map_err(|e| self.bad(e))?;
        let b = grid(self.rotary, abc(motion.to)).map_err(|e| self.bad(e))?;
        let delta = sub(b, a);
        let target = std::array::from_fn(|i| {
            if delta[i] == 0.0 {
                self.angles[i]
            } else if self.plan.vector {
                motion.to[i + 3]
            } else {
                b[i]
            }
        });
        if still_tip && delta == [0.0; 3] {
            return Ok(());
        }
        let rapid = motion.motion == TcpMotion::Rapid;
        let mut words = vec![if rapid { "G0" } else { "G1" }.into()];
        match wear {
            Some(side @ (CompensationChange::Left | CompensationChange::Right)) => {
                let code = if side == CompensationChange::Left {
                    "G41"
                } else {
                    "G42"
                };
                let register = self.plan.tool_table[motion.tool].number;
                words.extend(["G17".into(), code.into(), format!("D{register}")]);
                self.plan.posted.wear_registers.push(register);
            }
            Some(CompensationChange::Off) => words.push("G40".into()),
            None => {}
        }
        if !still_tip {
            self.linear_words(&mut words, to, held)?;
        }
        if self.plan.vector && delta != [0.0; 3] {
            let axis = self
                .plan
                .kin
                .forward_with_gauge(joints([0.0; 3], abc(motion.to)), 0.0)
                .axis;
            self.coordinates(&mut words, IJK, axis, num(9))?;
        } else {
            for axis in self.request.machine.rotaries() {
                let i = axis.name.index() - 3;
                if delta[i] != 0.0 {
                    words.push(self.rotary_word(axis.name, i, b[i])?);
                }
            }
        }
        let rate = self.rate(
            motion,
            (still_tip && !rapid).then_some(norm(sub(target, self.angles))),
        )?;
        self.angles = target;
        self.feed_words(&mut words, rate)?;
        let line = self.block(words.join(" "))?;
        self.plan.pieces.push(Piece {
            line,
            move_index: self.move_index,
            index_steps: 1,
            fraction,
            rate,
            arc_plane: None,
            cycle_code: None,
            spline: None,
        });
        Ok(())
    }

    fn gauge(&self, motion: &TcpMove) -> Result<f64, Error> {
        let number = self
            .plan
            .tool_table
            .get(motion.tool)
            .ok_or_else(|| self.bad("Unknown lowered tool index"))?
            .number;
        Ok(self
            .plan
            .posted
            .gauge_lengths
            .get(&number)
            .copied()
            .unwrap_or_default())
    }

    /// Write a straight tip move for a controller without TCP: apply the
    /// kinematics to each end, and split a turning move into blocks short
    /// enough that linear axis motion stays on the lowered path.
    fn pivot_line(
        &mut self,
        motion: &TcpMove,
        from: Point,
        to: Point,
        fraction: [f64; 2],
    ) -> Result<(), Error> {
        let gauge = self.gauge(motion)?;
        let rapid = motion.motion == TcpMotion::Rapid;
        let span = fraction[1] - fraction[0];
        let angles =
            |f: f64| pivot::angles_at(abc(motion.from), abc(motion.to), fraction[0] + span * f);
        let bound = pivot::chord_bound(
            self.request.machine,
            gauge,
            [from, to],
            [angles(0.0), angles(1.0)],
        );
        let checks = &self.plan.posted.checks;
        let tolerance = if rapid {
            checks.rapid_chord_mm
        } else {
            checks.linearization_mm
        };
        let count = pivot::pieces(bound, tolerance)
            .ok_or_else(|| self.bad("A turning move exceeds the post linearization work limit"))?;
        let turning = grid(self.rotary, abc(motion.from)).map_err(|e| self.bad(e))?
            != grid(self.rotary, abc(motion.to)).map_err(|e| self.bad(e))?;
        let start = pivot::carriage(self.plan.kin.as_ref(), from, angles(0.0), gauge);
        let mut previous = grid(self.linear, start).map_err(|e| self.bad(e))?;
        for piece in 1..=count {
            let local = [
                (piece - 1) as f64 / count as f64,
                piece as f64 / count as f64,
            ];
            let tip = add(from, scale(sub(to, from), local[1]));
            let target = pivot::carriage(self.plan.kin.as_ref(), tip, angles(local[1]), gauge);
            let held = if rapid && abc(motion.from) == abc(motion.to) {
                held_axes(start, target, self.linear)
            } else {
                [false; 3]
            };
            let mut target = grid(self.linear, target).map_err(|e| self.bad(e))?;
            for i in 0..3 {
                if held[i] {
                    target[i] = previous[i];
                }
            }
            let rotary = grid(self.rotary, angles(local[1])).map_err(|e| self.bad(e))?;
            let still = target == previous;
            if still && rotary == self.angles {
                continue;
            }
            let mut words = vec![if rapid { "G0" } else { "G1" }.to_string()];
            if !still {
                self.linear_words(&mut words, target, held)?;
            }
            for axis in self.request.machine.rotaries() {
                let i = axis.name.index() - 3;
                if rotary[i] != self.angles[i] {
                    words.push(self.rotary_word(axis.name, i, rotary[i])?);
                }
            }
            let rate = if rapid || !turning {
                // With the rotaries still the programmed path has the tip's length.
                self.rate(motion, None)?
            } else {
                // Each block starts and ends at rest, so its time is the
                // feed time stretched by what the joints need to get moving.
                let nominal = motion.duration_s * span * (local[1] - local[0]);
                let seconds = pivot::exact_stop_seconds(
                    self.plan.kin.as_ref(),
                    joints(previous, self.angles),
                    joints(target, rotary),
                    nominal,
                    gauge,
                    motion
                        .tip_feed_mm_min()
                        .ok_or_else(|| self.bad("Missing pivot feed"))?,
                )
                .ok_or_else(|| self.bad("Invalid turning feed or rotary geometry"))?;
                if !(nominal > 0.0 && seconds.is_finite() && seconds > 0.0) {
                    return Err(self.bad("A turning feed move has no positive duration"));
                }
                // Round F down, never up: a block at a joint's rate limit
                // must not be told to finish sooner than it can. A vanishing
                // block, such as the join where a cut rides onto the part,
                // takes at least the shortest time the F word can say.
                let scale = 10_f64.powi(self.feed.decimals as i32);
                let per_minute =
                    ((60.0 / seconds).min(MAX_INVERSE_PER_MINUTE) * scale).floor() / scale;
                if per_minute <= 0.0 {
                    return Err(
                        self.bad("A turning block is too slow for the inverse-time feed word")
                    );
                }
                // Measured against the lowered move's exact-stop time, which
                // the plan's cycle time sums.
                let share = motion.achievable_duration_s() * span * (local[1] - local[0]);
                self.plan.posted.checks.pivot_stop_s += 60.0 / per_minute - share;
                Rate::Inverse {
                    per_minute,
                    seconds: 60.0 / per_minute,
                }
            };
            self.angles = rotary;
            previous = target;
            self.feed_words(&mut words, rate)?;
            let line = self.block(words.join(" "))?;
            self.plan.pieces.push(Piece {
                line,
                move_index: self.move_index,
                index_steps: 1,
                fraction: [fraction[0] + span * local[0], fraction[0] + span * local[1]],
                rate,
                arc_plane: None,
                cycle_code: None,
                spline: None,
            });
        }
        Ok(())
    }

    fn rate(&mut self, motion: &TcpMove, angular: Option<f64>) -> Result<Rate, Error> {
        let result = if let Some(distance) = angular {
            let seconds = motion.duration_s;
            if self.desc.angular_feed != AngularFeed::Euclidean
                || !seconds.is_finite()
                || seconds <= 0.0
            {
                return Err(self.bad("The dialect cannot time this pure rotary feed"));
            }
            Rate::Rotary {
                feed: 60.0 * distance / seconds,
                seconds,
            }
        } else {
            match motion.feed {
                Feed::Rapid if motion.motion == TcpMotion::Rapid => Rate::Rapid,
                Feed::Rapid => return Err(self.bad("Fed motion requires a canonical feed")),
                Feed::PerMinute(feed) => {
                    let sync = matches!(self.request.lowered.items.get(self.plan.moves[self.move_index].0),
                        Some(LoweredItem::Cycle(c)) if c.cycle.kind == chipwise_toolpath::CycleKind::RigidTap);
                    Rate::Linear(if sync { feed } else { shop_units(feed) })
                }
                Feed::PerRevolution(feed) => {
                    let rpm = motion
                        .spindle_rpm
                        .filter(|rpm| rpm.is_finite() && *rpm > 0.0)
                        .ok_or_else(|| {
                            self.bad("Per-revolution feed requires a positive spindle speed")
                        })?;
                    if self.desc.per_rev {
                        Rate::PerRev { feed, rpm }
                    } else {
                        *self.plan.converted_feeds.entry(motion.op).or_default() += 1;
                        Rate::Linear(feed * rpm)
                    }
                }
            }
        };
        Ok(result)
    }

    fn feed_words(&self, words: &mut Vec<String>, rate: Rate) -> Result<(), Error> {
        let (mode, feed) = match rate {
            Rate::Rapid => return Ok(()),
            Rate::Linear(feed) | Rate::Rotary { feed, .. } => ("G94", feed),
            Rate::Inverse { per_minute, .. } => ("G93", per_minute),
            Rate::PerRev { feed, .. } => ("G95", feed),
        };
        if self.feed.rounded(feed).map_err(|e| self.bad(e))? <= 0.0 {
            return Err(self.bad("Feed rounds to zero or is negative"));
        }
        words.push(mode.into());
        words.push(self.feed.word('F', feed).map_err(|e| self.bad(e))?);
        Ok(())
    }

    fn linear_words(
        &self,
        words: &mut Vec<String>,
        target: Point,
        held: [bool; 3],
    ) -> Result<(), Error> {
        for i in 0..3 {
            if !held[i] {
                words.push(
                    self.linear
                        .word(XYZ[i].into(), target[i])
                        .map_err(|e| self.bad(e))?,
                );
            }
        }
        Ok(())
    }

    fn coordinates(
        &self,
        words: &mut Vec<String>,
        letters: &[u8; 3],
        p: Point,
        format: NumberFormat,
    ) -> Result<(), Error> {
        for (&letter, value) in letters.iter().zip(p) {
            words.push(format.word(letter.into(), value).map_err(|e| self.bad(e))?);
        }
        Ok(())
    }
}

fn g_word(code: u16) -> String {
    if code.is_multiple_of(10) {
        format!("G{}", code / 10)
    } else {
        format!("G{}.{}", code / 10, code % 10)
    }
}
