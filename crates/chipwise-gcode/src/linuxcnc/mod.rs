//! Interpret the posted XYZABC subset, including controller-selected TCP modes.

mod cycle;
mod lex;
#[cfg(test)]
mod tests;
mod wear;

pub use crate::geometry::MIN_ARC_RADIUS_MM;
pub use cycle::PECK_BACKOFF_MM;
pub use wear::wear_guard_blocks;

use crate::contract::*;
use crate::geometry::{ArcPath, plane_axes};
use lex::*;
use std::collections::{BTreeMap, BTreeSet};

const MAX_EXPANDED_SUB_BLOCKS: usize = 100_000;
const MILLIMETERS_PER_INCH: f64 = 25.4;

/// Validate a rounded mm IJK arc with the same radius and sweep rules as readback.
pub fn ijk_arc_sweep(
    start: Xyz,
    end: Xyz,
    center: Xyz,
    plane: Plane,
    clockwise: bool,
    turns: u32,
) -> Option<f64> {
    let arc = ArcPath::new(start, end, center, plane, clockwise, turns)?;
    arc.validate_center(false).ok()?;
    Some(arc.sweep)
}

/// Physical source lines, accepting LF, CR, and CRLF endings.
pub fn source_lines(source: &str) -> impl Iterator<Item = &str> {
    let mut previous_cr = false;
    source.split_inclusive(['\r', '\n']).filter_map(move |raw| {
        let skip = previous_cr && raw == "\n";
        previous_cr = raw.ends_with('\r');
        (!skip).then_some(raw.trim_end_matches(['\r', '\n']))
    })
}

/// Expand a LinuxCNC program into commanded motions, preserving physical source
/// line numbers. For posted XY wear profiles, use `MachineConfig::wear_diameters_mm`
/// to model signed tool-table diameter corrections. An invalid or unsupported
/// block ends the usable prefix.
pub fn interpret(source: &str, machine: &MachineConfig) -> InterpretedProgram {
    interpret_impl(source, machine, None, None, None)
}

/// Executed source details that are not represented by motion segments.
#[derive(Debug, Clone, Default)]
pub struct BlockTrace {
    /// T words executed by the interpreter, including tool preselection.
    pub tool_words: BTreeSet<u32>,
    /// One-based source lines for G28, G30 and G53.
    pub machine_motion_lines: BTreeSet<usize>,
    /// One-based source line and work Z for work-coordinate G0 with X or Y
    /// words, including commands that leave the tool at its current position.
    pub xy_rapids: Vec<(usize, f64)>,
}

/// Interpreter output and source block details from the same readback.
#[derive(Debug, Clone, Default)]
pub struct TracedProgram {
    pub program: InterpretedProgram,
    pub trace: BlockTrace,
}

/// Interpret with source details for consumers that need commanded blocks.
pub fn interpret_with_block_trace(source: &str, machine: &MachineConfig) -> TracedProgram {
    let mut trace = BlockTrace::default();
    let program = interpret_impl(source, machine, None, None, Some(&mut trace));
    TracedProgram { program, trace }
}

/// Supply the geometric frame conversion for a TCP mode switch. The callback
/// receives the old work XYZ, the active work ABC, whether TCP is being
/// entered, and the active tool. It returns XYZ in the new command frame for
/// the same physical pose. The subsequent modal move can omit axes, use
/// incremental coordinates, or define an arc about that rebased start.
pub fn interpret_with_tcp_frames(
    source: &str,
    machine: &MachineConfig,
    reframe: impl Fn(Xyz, Xyz, bool, Option<u32>) -> Result<Xyz, String>,
) -> InterpretedProgram {
    interpret_impl(source, machine, Some(&reframe), None, None)
}

/// Supply TCP frame conversion and endpoint orientation inverse kinematics.
/// The orientation callback receives the part-frame tip, normalized part-frame
/// axis, nearby work ABC, work-to-machine rotary offsets, XYZ carriage
/// offsets (including active tool length), and active tool.
/// Slack in degrees for a wrapped turn of nearly half a revolution.
const WRAPPED_TURN_EPS_DEG: f64 = 1e-6;

/// Return the chosen continuous unwrapped work ABC endpoint.
pub fn interpret_with_tcp_kinematics(
    source: &str,
    machine: &MachineConfig,
    reframe: impl Fn(Xyz, Xyz, bool, Option<u32>) -> Result<Xyz, String>,
    orient: impl Fn(Xyz, Xyz, Xyz, Xyz, Xyz, Option<u32>) -> Result<Xyz, String>,
) -> InterpretedProgram {
    interpret_impl(source, machine, Some(&reframe), Some(&orient), None)
}

/// Interpret with TCP frame conversions and retain source block details.
pub fn interpret_with_tcp_block_trace(
    source: &str,
    machine: &MachineConfig,
    reframe: impl Fn(Xyz, Xyz, bool, Option<u32>) -> Result<Xyz, String>,
    orient: impl Fn(Xyz, Xyz, Xyz, Xyz, Xyz, Option<u32>) -> Result<Xyz, String>,
) -> TracedProgram {
    let mut trace = BlockTrace::default();
    let program = interpret_impl(
        source,
        machine,
        Some(&reframe),
        Some(&orient),
        Some(&mut trace),
    );
    TracedProgram { program, trace }
}

type Reframe<'a> = dyn Fn(Xyz, Xyz, bool, Option<u32>) -> Result<Xyz, String> + 'a;
type Orient<'a> = dyn Fn(Xyz, Xyz, Xyz, Xyz, Xyz, Option<u32>) -> Result<Xyz, String> + 'a;

fn interpret_impl(
    source: &str,
    machine: &MachineConfig,
    reframe: Option<&Reframe<'_>>,
    orient: Option<&Orient<'_>>,
    trace: Option<&mut BlockTrace>,
) -> InterpretedProgram {
    let mut interpreter = Interpreter::new(machine, reframe, orient, trace);
    if let Some(message) = machine.validation_error().or_else(|| {
        machine
            .tcp
            .as_ref()
            .filter(|codes| !validate_tcp_codes(codes))
            .map(|_| "TCP needs distinct on/off G codes without another modal meaning.".into())
    }) {
        interpreter.report.diagnostics.push(Finding {
            severity: Severity::Error,
            code: "invalid_machine_config".into(),
            line: None,
            xyz: None,
            message,
        });
        return interpreter.report;
    }
    if let Err((line, problem)) = interpreter.run(source) {
        if let Some(wear) = interpreter.wear {
            interpreter.report.segments.truncate(wear.first);
        }
        let (line, xyz) = problem.location.unwrap_or((line, interpreter.xyz));
        let mut diagnostic = finding(line, xyz, problem);
        if interpreter.interpolation == Interpolation::Tcp {
            diagnostic.xyz = None;
        }
        interpreter.report.diagnostics.push(diagnostic);
    }
    interpreter.summarize();
    interpreter.report
}

/// The controller's modal state between two blocks: everything a block
/// reads of the blocks before it. Serialized, it keys a stretch of a
/// program by the state the stretch starts in.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ControllerState {
    xyz: Xyz,
    rotary: Xyz,
    interpolation: Interpolation,
    vector_tcp: bool,
    pending_semantic: Option<MoveSemantic>,
    work_offset: &'static str,
    tool: Option<u32>,
    selected_tool: Option<u32>,
    tool_length: Option<ToolLengthOffset>,
    spindle_rpm: f64,
    spindle_direction: SpindleDirection,
    coolant: Coolant,
    motion: u16,
    spline_end_offset: [f64; 2],
    #[serde(skip_serializing_if = "Option::is_none")]
    cycle: Option<cycle::Cycle>,
    cycle_dwell_seconds: f64,
    plane: Plane,
    inches: bool,
    incremental: bool,
    absolute_center: bool,
    feed_mode: FeedMode,
    modal_linear_feed: f64,
    modal_angular_feed: f64,
    retract_to_initial: bool,
    wear_guard: wear::GuardState,
}

/// One stretch of a program interpreted from the state the stretch before
/// it left. Lines, and the events' and diagnostics' lines, count from one
/// at the stretch's first line.
#[derive(Debug, Clone)]
pub struct Stretch {
    /// The stretch's motion, events and diagnostics, without totals.
    pub program: InterpretedProgram,
    /// The program ended in this stretch, at an error or its end, where
    /// interpretation of the whole program stops too.
    pub ended: bool,
    /// The state the stretch leaves when the program goes on after it.
    /// `None` when it ended, or when it is not the last stretch and leaves
    /// cutter compensation on, which a stretch cannot be cut after.
    pub exit: Option<ControllerState>,
}

/// Interpret `source`, one stretch of a program, as [interpret_with_tcp_kinematics]
/// interprets it within the whole program: from `entry`, the state the
/// stretch before it left, or from the program's start when `None`. The
/// caller supplies `machine` with its line-keyed tables shifted to the
/// stretch, and whether the stretch is the program's `last`. A stretch
/// must hold no percent delimiter or O-word, which only a whole program
/// can interpret ([stretches_allowed]).
pub fn interpret_stretch_with_tcp_kinematics(
    source: &str,
    machine: &MachineConfig,
    entry: Option<&ControllerState>,
    last: bool,
    trace: Option<&mut BlockTrace>,
    reframe: impl Fn(Xyz, Xyz, bool, Option<u32>) -> Result<Xyz, String>,
    orient: impl Fn(Xyz, Xyz, Xyz, Xyz, Xyz, Option<u32>) -> Result<Xyz, String>,
) -> Stretch {
    let reframe: &Reframe<'_> = &reframe;
    let orient: &Orient<'_> = &orient;
    let mut interpreter = Interpreter::new(machine, Some(reframe), Some(orient), trace);
    match entry {
        Some(entry) => interpreter.restore(entry),
        None => {
            if let Some(message) = machine.validation_error().or_else(|| {
                machine
                    .tcp
                    .as_ref()
                    .filter(|codes| !validate_tcp_codes(codes))
                    .map(|_| {
                        "TCP needs distinct on/off G codes without another modal meaning.".into()
                    })
            }) {
                interpreter.report.diagnostics.push(Finding {
                    severity: Severity::Error,
                    code: "invalid_machine_config".into(),
                    line: None,
                    xyz: None,
                    message,
                });
                return Stretch {
                    program: interpreter.report,
                    ended: true,
                    exit: None,
                };
            }
        }
    }
    interpreter.partial = !last;
    let ended = match interpreter.run(source) {
        Ok(()) => interpreter.report.program_ended,
        Err((line, problem)) => {
            if let Some(wear) = interpreter.wear {
                interpreter.report.segments.truncate(wear.first);
            }
            let (line, xyz) = problem.location.unwrap_or((line, interpreter.xyz));
            let mut diagnostic = finding(line, xyz, problem);
            if interpreter.interpolation == Interpolation::Tcp {
                diagnostic.xyz = None;
            }
            interpreter.report.diagnostics.push(diagnostic);
            true
        }
    };
    let exit = (!ended).then(|| interpreter.state()).flatten();
    Stretch {
        program: interpreter.report,
        ended,
        exit,
    }
}

/// Total `program`'s motion as interpreting it whole does: for a program
/// joined from stretches, which carry no totals.
pub fn summarize(program: &mut InterpretedProgram, machine: &MachineConfig) {
    let mut interpreter = Interpreter::new(machine, None, None, None);
    interpreter.report = std::mem::take(program);
    interpreter.summarize();
    *program = interpreter.report;
}

/// Whether [interpret_stretch_with_tcp_kinematics] can interpret stretches
/// of `source` with `machine`: a whole program reports a machine it cannot
/// use, a percent-wrapped program and subroutines once for the program.
pub fn stretches_allowed(source: &str, machine: &MachineConfig) -> bool {
    machine.validation_error().is_none()
        && machine.tcp.as_ref().is_none_or(validate_tcp_codes)
        && source_lines(source).all(|line| {
            let line = line.trim_ascii_start();
            !line.starts_with('%') && !line.starts_with(['O', 'o'])
        })
}

struct Interpreter<'a> {
    machine: &'a MachineConfig,
    reframe: Option<&'a Reframe<'a>>,
    orient: Option<&'a Orient<'a>>,
    trace: Option<&'a mut BlockTrace>,
    report: InterpretedProgram,
    xyz: Xyz,
    rotary: Xyz,
    interpolation: Interpolation,
    vector_tcp: bool,
    pending_semantic: Option<MoveSemantic>,
    work_offset: &'static str,
    tool: Option<u32>,
    selected_tool: Option<u32>,
    tool_length: Option<ToolLengthOffset>,
    spindle_rpm: f64,
    spindle_direction: SpindleDirection,
    coolant: Coolant,
    motion: u16,
    spline_end_offset: [f64; 2],
    cycle: Option<cycle::Cycle>,
    cycle_dwell_seconds: f64,
    plane: Plane,
    inches: bool,
    incremental: bool,
    absolute_center: bool,
    feed_mode: FeedMode,
    modal_linear_feed: f64,
    modal_angular_feed: f64,
    retract_to_initial: bool,
    wear: Option<wear::Active>,
    wear_guard: wear::GuardState,
    /// Interpreting a stretch that the program goes on after.
    partial: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
enum FeedMode {
    InverseTime,
    PerMin,
    PerRev,
}

impl<'a> Interpreter<'a> {
    fn new(
        machine: &'a MachineConfig,
        reframe: Option<&'a Reframe<'a>>,
        orient: Option<&'a Orient<'a>>,
        trace: Option<&'a mut BlockTrace>,
    ) -> Self {
        Self {
            machine,
            reframe,
            orient,
            trace,
            report: InterpretedProgram::default(),
            xyz: machine.initial_machine_xyz,
            rotary: machine
                .rotary_axes()
                .map(|axis| axis.map_or(0.0, |axis| axis.initial_deg)),
            interpolation: Interpolation::Joint,
            vector_tcp: false,
            pending_semantic: None,
            work_offset: "G54",
            tool: machine.initial_tool,
            selected_tool: machine.initial_tool,
            tool_length: None,
            spindle_rpm: 0.0,
            spindle_direction: SpindleDirection::Off,
            coolant: Coolant {
                mist: false,
                flood: false,
            },
            motion: 800,
            spline_end_offset: [0.0; 2],
            cycle: None,
            cycle_dwell_seconds: 0.0,
            plane: Plane::Xy,
            inches: false,
            incremental: false,
            absolute_center: false,
            feed_mode: FeedMode::PerMin,
            modal_linear_feed: 0.0,
            modal_angular_feed: 0.0,
            retract_to_initial: false,
            wear: None,
            wear_guard: wear::GuardState::Unloaded,
            partial: false,
        }
    }

    /// The modal state between blocks, unless cutter compensation is on:
    /// its record names segments of the stretch it came on in.
    fn state(&self) -> Option<ControllerState> {
        if self.wear.is_some() {
            return None;
        }
        Some(ControllerState {
            xyz: self.xyz,
            rotary: self.rotary,
            interpolation: self.interpolation,
            vector_tcp: self.vector_tcp,
            pending_semantic: self.pending_semantic,
            work_offset: self.work_offset,
            tool: self.tool,
            selected_tool: self.selected_tool,
            tool_length: self.tool_length,
            spindle_rpm: self.spindle_rpm,
            spindle_direction: self.spindle_direction,
            coolant: self.coolant,
            motion: self.motion,
            spline_end_offset: self.spline_end_offset,
            cycle: self.cycle,
            cycle_dwell_seconds: self.cycle_dwell_seconds,
            plane: self.plane,
            inches: self.inches,
            incremental: self.incremental,
            absolute_center: self.absolute_center,
            feed_mode: self.feed_mode,
            modal_linear_feed: self.modal_linear_feed,
            modal_angular_feed: self.modal_angular_feed,
            retract_to_initial: self.retract_to_initial,
            wear_guard: self.wear_guard,
        })
    }

    fn restore(&mut self, state: &ControllerState) {
        let ControllerState {
            xyz,
            rotary,
            interpolation,
            vector_tcp,
            pending_semantic,
            work_offset,
            tool,
            selected_tool,
            tool_length,
            spindle_rpm,
            spindle_direction,
            coolant,
            motion,
            spline_end_offset,
            cycle,
            cycle_dwell_seconds,
            plane,
            inches,
            incremental,
            absolute_center,
            feed_mode,
            modal_linear_feed,
            modal_angular_feed,
            retract_to_initial,
            wear_guard,
        } = state.clone();
        self.xyz = xyz;
        self.rotary = rotary;
        self.interpolation = interpolation;
        self.vector_tcp = vector_tcp;
        self.pending_semantic = pending_semantic;
        self.work_offset = work_offset;
        self.tool = tool;
        self.selected_tool = selected_tool;
        self.tool_length = tool_length;
        self.spindle_rpm = spindle_rpm;
        self.spindle_direction = spindle_direction;
        self.coolant = coolant;
        self.motion = motion;
        self.spline_end_offset = spline_end_offset;
        self.cycle = cycle;
        self.cycle_dwell_seconds = cycle_dwell_seconds;
        self.plane = plane;
        self.inches = inches;
        self.incremental = incremental;
        self.absolute_center = absolute_center;
        self.feed_mode = feed_mode;
        self.modal_linear_feed = modal_linear_feed;
        self.modal_angular_feed = modal_angular_feed;
        self.retract_to_initial = retract_to_initial;
        self.wear_guard = wear_guard;
    }

    fn run(&mut self, source: &str) -> Result<(), (usize, Problem)> {
        let lines: Vec<&str> = source_lines(source).collect();
        let mut start = 0;
        while lines
            .get(start)
            .is_some_and(|line| line.trim_ascii().is_empty())
        {
            start += 1;
        }
        let wrapped = lines
            .get(start)
            .is_some_and(|line| line.trim_ascii() == "%");
        let mut i = start + usize::from(wrapped);
        let mut definitions = BTreeMap::new();
        let mut subroutine: Option<(String, usize)> = None;
        let mut return_to = None;
        let mut sub_blocks = 0;
        while let Some(&raw) = lines.get(i) {
            let guarded = raw.starts_with(wear::GUARD_PREFIX);
            if guarded {
                if subroutine.is_some() || return_to.is_some() {
                    return Err((i + 1, wear::invalid("Wear guard inside a subroutine")));
                }
                i += self.check_wear_guard(&lines[i..], i + 1)?;
            }
            let line = i + 1;
            let raw = lines
                .get(i)
                .ok_or_else(|| (line, wear::invalid("Missing wear entry")))?;
            if return_to.is_some() {
                sub_blocks += 1;
                if sub_blocks > MAX_EXPANDED_SUB_BLOCKS {
                    return Err((
                        line,
                        Problem::new("expansion_limit", "Subroutine expansion limit exceeded"),
                    ));
                }
            }
            let parsed = lex::parse_with_rotary(
                raw,
                self.machine.block_delete,
                self.machine.rotary_axes().map(|axis| axis.is_some()),
                self.machine.tcp.as_ref(),
                self.machine.tcp_m,
            )
            .map_err(|err| (line, err))?;
            if guarded
                && !matches!(&parsed, Line::Block(b) if matches!(b.g(CUTTER_COMPENSATION), Some(410 | 420)))
            {
                return Err((
                    line,
                    wear::invalid("Wear guard must immediately precede G41/G42"),
                ));
            }
            i += 1;
            match parsed {
                Line::Skip => {}
                Line::Percent if subroutine.is_none() && return_to.is_none() && wrapped => {
                    return self.check_wear_end(line);
                }
                Line::Percent => {
                    return Err((line, Problem::invalid("Unexpected percent delimiter")));
                }
                Line::Block(block) if subroutine.is_none() => {
                    self.execute(&block, line).map_err(|err| (line, err))?;
                    if self.report.program_ended {
                        if wrapped && !lines[i..].iter().any(|raw| raw.trim_ascii() == "%") {
                            self.report.diagnostics.push(Finding {
                                severity: Severity::Warning,
                                code: "missing_percent_delimiter".into(),
                                line: Some(line),
                                xyz: Some(self.xyz),
                                message: "Missing closing percent delimiter after program end"
                                    .into(),
                            });
                        }
                        return Ok(());
                    }
                }
                Line::Block(_) => {}
                Line::OWord {
                    name,
                    command: OCommand::Sub,
                } if subroutine.is_none() && return_to.is_none() => {
                    if definitions.contains_key(&name) {
                        return Err((line, Problem::invalid("Duplicate subroutine definition")));
                    }
                    subroutine = Some((name, i));
                }
                Line::OWord {
                    name,
                    command: OCommand::EndSub,
                } => {
                    if let Some(return_line) = return_to.take() {
                        i = return_line;
                    } else if let Some((defined_name, at)) = subroutine.take()
                        && defined_name == name
                    {
                        definitions.insert(name, at);
                    } else {
                        return Err((line, Problem::invalid("Unmatched O-word endsub")));
                    }
                }
                Line::OWord {
                    name,
                    command: OCommand::Call,
                } if subroutine.is_none() && return_to.is_none() => {
                    let Some(&at) = definitions.get(&name) else {
                        return Err((
                            line,
                            Problem::new(
                                "unsupported_code",
                                "O-word call requires a local subroutine defined earlier in the file",
                            ),
                        ));
                    };
                    return_to = Some(i);
                    i = at;
                }
                Line::OWord { .. } => {
                    return Err((
                        line,
                        Problem::new(
                            "unsupported_code",
                            "Nested subroutine definitions and calls are unsupported",
                        ),
                    ));
                }
            }
        }
        if subroutine.is_some() || return_to.is_some() {
            return Err((lines.len(), Problem::invalid("Missing O-word endsub")));
        }
        if wrapped {
            return Err((
                lines.len(),
                Problem::invalid("Missing closing percent delimiter"),
            ));
        }
        if self.partial {
            return Ok(());
        }
        self.check_wear_end(lines.len())
    }

    fn check_wear_end(&self, line: usize) -> Result<(), (usize, Problem)> {
        match self.wear {
            Some(_) => Err((
                line,
                wear::invalid("Cancel cutter compensation with G40 before program end"),
            )),
            None => Ok(()),
        }
    }

    fn execute(&mut self, block: &Block, line: usize) -> Result<(), Problem> {
        let motion = self.motion_for(block)?;
        self.validate_words(block, motion)?;
        if self.machine.tool_change_retract_lines.contains(&line)
            && (block.g(NONMODAL) != Some(280)
                || block.g(DISTANCE) != Some(910)
                || block.axes() != [None, None, Some(0.)]
                || block.has_rotaries())
        {
            return Err(Problem::invalid(
                "Expected an incremental Z-only G28 tool-change retract",
            ));
        }
        let before_segment = self.report.segments.len();
        let before_event = self.report.events.len();
        let start = self.xyz;
        let start_rotary = self.rotary;
        let start_interpolation = self.interpolation;
        let start_vector_tcp = self.vector_tcp;
        let semantic = if let Some(intent) = &self.machine.motion_intent {
            intent.get(line - 1).copied().flatten()
        } else if block.is_comment_only() {
            if block.semantic.is_some() {
                self.pending_semantic = block.semantic;
            }
            None
        } else {
            block.semantic.or(self.pending_semantic.take())
        };
        let change = self.wear_change(block, motion, semantic, before_segment)?;
        let result = self.execute_ordered(block, motion, line).and_then(|()| {
            if let Some(semantic) = semantic {
                for segment in self.report.segments[before_segment..]
                    .iter_mut()
                    .filter(|segment| segment.cycle.is_none() && !segment.is_dwell())
                {
                    segment.semantic = Some(semantic);
                }
            }
            self.apply_wear(change, before_segment)
        });
        let before_segment = match result {
            Ok(before) => before,
            Err(error) => {
                self.xyz = start;
                self.rotary = start_rotary;
                self.interpolation = start_interpolation;
                self.vector_tcp = start_vector_tcp;
                self.report.segments.truncate(before_segment);
                self.report.events.truncate(before_event);
                return Err(error);
            }
        };
        let segments = &self.report.segments[before_segment..];
        if let Some(segment) = segments.iter().find(|segment| {
            segment.feed_per_rev.is_some()
                && segment.feed_mm_min.is_none()
                && segment.feed_deg_min.is_none()
        }) {
            self.report.diagnostics.push(Finding {
                severity: Severity::Warning,
                code: "feed_per_rev_missing_spindle".into(),
                line: Some(line),
                xyz: segment
                    .interpolation
                    .is_joint()
                    .then_some(segment.start_machine),
                message: "G95 timing uses a fallback because no running spindle speed is known."
                    .into(),
            });
        }
        Ok(())
    }

    fn wear_change(
        &self,
        block: &Block,
        motion: Option<u16>,
        semantic: Option<MoveSemantic>,
        first: usize,
    ) -> Result<Option<wear::Change>, Problem> {
        let code = block.g(CUTTER_COMPENSATION);
        let enabling = matches!(code, Some(410 | 420));
        if self.wear.is_none() && !enabling {
            return Ok(None);
        }
        if !block.wear_compatible()
            || self.interpolation == Interpolation::Tcp
            || block
                .g(PLANE)
                .map_or(self.plane != Plane::Xy, |plane| plane != 170)
            || block
                .g(FEED_MODE)
                .map_or(self.feed_mode == FeedMode::InverseTime, |code| code == 930)
            || semantic.is_some_and(MoveSemantic::is_non_cutting)
            || motion.is_some_and(|motion| !matches!(motion, 10 | 20 | 30))
        {
            return Err(wear::invalid(
                "Cutter compensation requires fixed-axis G17 cutting feeds, with G40 before links, mode changes, or program end",
            ));
        }
        match (self.wear, code) {
            (None, Some(410 | 420)) => {
                let register = whole_number(
                    required(block.word(b'D'), "G41/G42 requires a D tool number")?,
                    "Wear register D",
                )?;
                if self.wear_guard != wear::GuardState::Checked || self.tool != Some(register) {
                    return Err(wear::invalid(
                        "G41/G42 requires a checked wear register D matching the loaded tool",
                    ));
                }
                self.tool_record(register)?;
                let diameter = self
                    .machine
                    .wear_diameters_mm
                    .get(&register)
                    .copied()
                    .unwrap_or(0.0);
                let (command, left_radius) = if code == Some(410) {
                    (CutterCompensation::Left { register }, diameter / 2.0)
                } else {
                    (CutterCompensation::Right { register }, -diameter / 2.0)
                };
                Ok(Some(wear::Change::On {
                    command,
                    active: wear::Active { first, left_radius },
                }))
            }
            (Some(active), Some(400)) => Ok(Some(wear::Change::Off(active))),
            (Some(_), Some(410 | 420)) => Err(wear::invalid(
                "Cancel cutter compensation before enabling it again",
            )),
            _ => Ok(None),
        }
    }

    fn apply_wear(
        &mut self,
        change: Option<wear::Change>,
        before: usize,
    ) -> Result<usize, Problem> {
        let segments = &mut self.report.segments;
        if let Some(change) = change {
            let [segment] = &mut segments[before..] else {
                return Err(wear::invalid(
                    "G41, G42 and G40 transitions require an XY G1 lead in the same block",
                ));
            };
            let (command, minimum, lead) = match change {
                wear::Change::On { command, active } => {
                    (command, active.left_radius.abs(), "entry")
                }
                wear::Change::Off(active) => (
                    CutterCompensation::Off,
                    2.0 * active.left_radius.abs(),
                    "exit",
                ),
            };
            if segment.kind != SegmentKind::Feed
                || wear::xy_length(segment.start_work, segment.end_work) <= minimum
            {
                return Err(wear::invalid(format!(
                    "Cutter compensation {lead} requires a G1 move longer than {minimum:.6} mm in XY"
                )));
            }
            segment.compensation = Some(command);
            match change {
                wear::Change::On { active, .. } => self.wear = Some(active),
                wear::Change::Off(active) => {
                    if active.left_radius != 0.0 {
                        let adjusted =
                            wear::offset_run(&segments[active.first..], active.left_radius)?;
                        segments.truncate(active.first);
                        segments.extend(adjusted);
                    }
                    self.wear = None;
                    return Ok(segments.len() - 1);
                }
            }
        } else if self.wear.is_some()
            && segments[before..].iter().any(|segment| {
                segment.kind == SegmentKind::Feed
                    && wear::xy_length(segment.start_work, segment.end_work) == 0.0
            })
        {
            return Err(wear::invalid("A compensated feed requires XY motion"));
        }
        Ok(before)
    }

    // LinuxCNC applies modal groups in interpreter order irrespective of the
    // written word order. In particular, F precedes a block's G20/G21.
    fn execute_ordered(
        &mut self,
        block: &Block,
        motion: Option<u16>,
        line: usize,
    ) -> Result<(), Problem> {
        if let Some((code, message)) = &block.message {
            let mut event = self.event(EventKind::Message, line, *code);
            event.message = Some(message.clone());
            self.report.events.push(event);
        }
        if let Some(mode) = block.g(FEED_MODE) {
            self.feed_mode = match mode {
                930 => FeedMode::InverseTime,
                950 => FeedMode::PerRev,
                _ => FeedMode::PerMin,
            };
            if self.feed_mode != FeedMode::InverseTime {
                self.modal_linear_feed = 0.0;
                self.modal_angular_feed = 0.0;
            }
        }
        if let Some(feed) = block.word(b'F') {
            nonnegative(feed, "Feed F")?;
            if self.feed_mode != FeedMode::InverseTime {
                self.modal_linear_feed = finite(feed * self.scale())?;
                self.modal_angular_feed = feed;
            }
        }
        self.tool_and_spindle(block, line)?;
        if let Some(mode) = block.m(COOLANT) {
            match mode {
                7 => self.coolant.mist = true,
                8 => self.coolant.flood = true,
                _ => {
                    self.coolant = Coolant {
                        mist: false,
                        flood: false,
                    }
                }
            }
            self.coolant_event(line, format!("M{mode}"));
        }
        if block.g(NONMODAL) == Some(40) {
            let seconds = required(block.word(b'P'), "G4 requires P dwell seconds")?;
            nonnegative(seconds, "Dwell P")?;
            self.dwell(seconds, None, line)?;
        }
        if let Some(plane) = block.g(PLANE) {
            self.plane = match plane {
                170 => Plane::Xy,
                180 => Plane::Zx,
                _ => Plane::Yz,
            };
        }
        if let Some(units) = block.g(UNITS) {
            self.inches = units == 200;
        }
        if let Some(code) = block.g(TOOL_LENGTH) {
            self.set_tool_length(block, code, line)?;
        }
        if let Some(code) = block.m(TCP_SWITCH) {
            let mode = self.tcp_m_mode(code);
            let work = self.reframed_position(mode)?;
            self.interpolation = mode;
            self.vector_tcp = false;
            if let Some(work) = work {
                self.xyz = self.machine_point(work)?;
            }
            self.report
                .events
                .push(self.event(EventKind::TcpModeChange, line, format!("M{code}")));
        }
        if let Some(code) = block.g(WORK_OFFSET) {
            self.set_work_offset(offset_code(code), line);
        }
        if let Some(code) = block.g(PATH_CONTROL) {
            let mut event = self.event(EventKind::PathControl, line, g_name(code));
            if code == 640 {
                let path = block.word(b'P').unwrap_or_default().max(0.0);
                let naive = block.word(b'Q').filter(|q| *q >= 0.0).unwrap_or(path);
                event.path_tolerance_mm = Some(finite(path * self.scale())?);
                event.naive_cam_tolerance_mm = Some(finite(naive * self.scale())?);
            }
            self.report.events.push(event);
        }
        if let Some(mode) = block.g(DISTANCE) {
            self.incremental = mode == 910;
        }
        if let Some(mode) = block.g(CENTER_DISTANCE) {
            self.absolute_center = mode == 901;
        }
        if matches!(block.g(NONMODAL), Some(280 | 300 | 530))
            && let Some(trace) = &mut self.trace
        {
            trace.machine_motion_lines.insert(line);
        }
        if let Some(mode) = block.g(RETRACT) {
            self.retract_to_initial = mode == 980;
        }
        if let Some(code @ (280 | 300)) = block.g(NONMODAL)
            && !self.machine.tool_change_retract_lines.contains(&line)
        {
            self.home(block, code, line)?;
        }
        if let Some(motion) = motion {
            self.perform_motion(block, motion, line)?;
        }
        if let Some(code) = block.m(STOP) {
            self.stop(code, line);
        }
        Ok(())
    }

    fn motion_for(&self, block: &Block) -> Result<Option<u16>, Problem> {
        let explicit = block.g(MOTION);
        let axes = block.axes().iter().any(Option::is_some)
            || block.has_rotaries()
            || self.is_tool_vector(block, Some(explicit.unwrap_or(self.motion)));
        let home = matches!(block.g(NONMODAL), Some(280 | 300));
        if home && explicit.is_some_and(|code| code != 800) {
            return Err(Problem::invalid(
                "G28/G30 and explicit motion both use axis words",
            ));
        }
        if explicit == Some(800) && axes && !home {
            return Err(Problem::invalid(
                "Axis words are invalid with canceled motion G80",
            ));
        }
        if explicit.is_some() {
            if !axes && explicit.is_some_and(is_cycle) {
                return Err(Problem::invalid(
                    "A canned cycle requires at least one axis word",
                ));
            }
            return Ok(explicit);
        }
        if home {
            return Ok(None);
        }
        if axes {
            if self.motion == 800 {
                return Err(Problem::invalid("Axis words require an active motion mode"));
            }
            return Ok(Some(self.motion));
        }
        if is_arc(self.motion) && block.centers().iter().any(Option::is_some) {
            return Ok(Some(self.motion));
        }
        Ok(None)
    }

    fn validate_words(&self, block: &Block, motion: Option<u16>) -> Result<(), Problem> {
        let arc = motion.is_some_and(is_arc);
        let spline = motion == Some(50);
        let tool_vector = self.is_tool_vector(block, motion);
        let cycle = motion.is_some_and(is_cycle);
        let peck = matches!(motion, Some(730 | 830));
        let cycle_dwell = matches!(motion, Some(820 | 840 | 890));
        let dwell = block.g(NONMODAL) == Some(40);
        let blend = block.g(PATH_CONTROL) == Some(640);
        if blend
            && [b'P', b'Q']
                .into_iter()
                .any(|word| block.word(word).is_some_and(|value| value < 0.0))
        {
            return Err(Problem::invalid(
                "G64 requires nonnegative P and Q tolerances",
            ));
        }
        if block.g(NONMODAL) == Some(921)
            && (block.axes().iter().any(Option::is_some) || block.has_rotaries() || tool_vector)
        {
            return Err(Problem::invalid("G92.1 does not accept axis words"));
        }
        if block.has_rotaries() && (cycle || motion == Some(331)) {
            return Err(Problem::invalid(
                "Rotary axes are unsupported in canned cycles and rigid tapping",
            ));
        }
        if tool_vector && block.has_rotaries() {
            return Err(Problem::invalid(
                "Specify a G43.5 tool vector or ABC angles in one block",
            ));
        }
        let length_code = block.g(TOOL_LENGTH);
        let m_switch = block.m(TCP_SWITCH);
        if m_switch.is_some()
            && (length_code.is_some()
                || motion.is_some()
                || block.m(TOOL_CHANGE).is_some()
                || block.g(NONMODAL).is_some()
                || block.g(WORK_OFFSET).is_some())
        {
            return Err(Problem::invalid("Use a standalone block for the TCP remap"));
        }
        let next_tcp = length_code
            .and_then(|code| self.tcp_mode(code))
            .or_else(|| m_switch.map(|code| self.tcp_m_mode(code)))
            .unwrap_or(self.interpolation)
            == Interpolation::Tcp;
        if next_tcp
            && (cycle && !self.machine.tcp_cycles
                || motion == Some(331)
                || matches!(block.g(NONMODAL), Some(280 | 300 | 530)))
        {
            return Err(Problem::invalid(
                "Cancel TCP before machine-coordinate moves, canned cycles, or rigid tapping",
            ));
        }
        if self.interpolation == Interpolation::Tcp && block.m(TOOL_CHANGE).is_some() {
            return Err(Problem::invalid("Cancel TCP before a tool change"));
        }
        if next_tcp
            && block
                .g(WORK_OFFSET)
                .is_some_and(|code| offset_code(code) != self.work_offset)
        {
            return Err(Problem::invalid(
                "Select the work offset before engaging TCP",
            ));
        }
        let digital_output = block.m(DIGITAL_OUTPUT).is_some();
        if digital_output {
            if dwell || arc || spline || cycle_dwell || blend {
                return Err(Problem::invalid(
                    "M64/M65 cannot share a P word with another command",
                ));
            }
            whole_number(
                required(block.word(b'P'), "M64/M65 requires an output pin P")?,
                "Output pin P",
            )?;
        }
        if block.g(NONMODAL) == Some(530) && motion.is_none() {
            return Err(Problem::invalid("G53 requires an active G0 or G1 motion"));
        }
        if dwell && arc {
            return Err(Problem::invalid(
                "G4 and an arc cannot share P in one block",
            ));
        }
        if spline
            && (dwell || blend || next_tcp || block.word(b'Z').is_some() || block.has_rotaries())
        {
            return Err(Problem::invalid(
                "G5 readback requires an XY spline with TCP off and dedicated P/Q words",
            ));
        }
        for (word, accepted) in [
            (
                b'D',
                matches!(block.g(CUTTER_COMPENSATION), Some(410 | 420)),
            ),
            (
                b'H',
                length_code.is_some_and(|code| {
                    code == 430 || self.tcp_mode(code) == Some(Interpolation::Tcp)
                }),
            ),
            (b'I', arc || spline || tool_vector),
            (b'J', arc || spline || tool_vector),
            (b'K', arc || tool_vector || motion == Some(331)),
            (b'L', cycle),
            (
                b'P',
                dwell || arc || spline || cycle_dwell || blend || digital_output,
            ),
            (b'Q', peck || spline || blend),
            (b'R', cycle || arc),
        ] {
            if block.word(word).is_some() && !accepted {
                return Err(Problem::invalid(format!(
                    "{} has no supported use in this block",
                    char::from(word)
                )));
            }
        }
        Ok(())
    }

    fn tool_and_spindle(&mut self, block: &Block, line: usize) -> Result<(), Problem> {
        if let Some(rpm) = block.word(b'S') {
            nonnegative(rpm, "Spindle speed S")?;
            self.spindle_rpm = rpm;
            self.spindle_event(line, "S");
        }
        if let Some(tool) = block.word(b'T') {
            let tool = whole_number(tool, "Tool T")?;
            self.tool_record(tool)?;
            self.selected_tool = Some(tool);
            if let Some(trace) = &mut self.trace {
                trace.tool_words.insert(tool);
            }
        }
        if block.m(TOOL_CHANGE).is_some() {
            let tool = required(self.selected_tool, "M6 requires a selected T number")?;
            if self.spindle_direction != SpindleDirection::Off {
                self.spindle_direction = SpindleDirection::Off;
                self.spindle_event(line, "M6");
            }
            self.tool = (tool != 0).then_some(tool);
            self.wear_guard = wear::GuardState::NeedsCheck;
            if let Some(&position) = self.machine.tool_change_xyz_by_line.get(&line) {
                self.xyz = position;
            }
            let mut event = self.event(EventKind::ToolChange, line, "M6");
            event.tool = self.tool;
            self.report.events.push(event);
        }
        if let Some(code) = block.m(SPINDLE) {
            self.spindle_direction = match code {
                3 => SpindleDirection::Cw,
                4 => SpindleDirection::Ccw,
                _ => SpindleDirection::Off,
            };
            self.spindle_event(line, format!("M{code}"));
        }
        Ok(())
    }

    fn tcp_mode(&self, code: u16) -> Option<Interpolation> {
        let codes = self.machine.tcp.as_ref()?;
        if codes.on.contains(&code) {
            Some(Interpolation::Tcp)
        } else if codes.off.contains(&code) {
            Some(Interpolation::Joint)
        } else {
            None
        }
    }

    fn is_tool_vector(&self, block: &Block, motion: Option<u16>) -> bool {
        let vector_mode = block.g(TOOL_LENGTH).map_or(self.vector_tcp, |code| {
            code == 435 && self.tcp_mode(code) == Some(Interpolation::Tcp)
        });
        vector_mode && matches!(motion, Some(0 | 10)) && block.centers().iter().any(Option::is_some)
    }

    fn tcp_m_mode(&self, code: u16) -> Interpolation {
        if self.machine.tcp_m.is_some_and(|[on, _]| code == on) {
            Interpolation::Tcp
        } else {
            Interpolation::Joint
        }
    }

    fn reframed_position(&self, mode: Interpolation) -> Result<Option<Xyz>, Problem> {
        if mode == self.interpolation {
            return Ok(None);
        }
        let reframe = self.reframe.ok_or_else(|| {
            Problem::new(
                "tcp_requires_kinematics",
                "TCP readback requires a kinematic frame conversion",
            )
        })?;
        let rotaries = finite_point(std::array::from_fn(|i| {
            self.rotary[i] - self.rotary_work_offset(i)
        }))?;
        reframe(
            self.work(self.xyz)?,
            rotaries,
            mode == Interpolation::Tcp,
            self.tool,
        )
        .map(Some)
        .map_err(|message| Problem::new("tcp_frame_conversion", message))
    }

    fn set_tool_length(&mut self, block: &Block, code: u16, line: usize) -> Result<(), Problem> {
        let mode = self.tcp_mode(code);
        let work_after_switch = mode
            .map(|mode| self.reframed_position(mode))
            .transpose()?
            .flatten();
        if self.interpolation == Interpolation::Tcp && mode.is_none() {
            return Err(Problem::invalid(
                "Use a configured TCP cancellation code before changing tool length mode",
            ));
        }
        self.tool_length = if code == 430 || mode == Some(Interpolation::Tcp) {
            let h = block
                .word(b'H')
                .map(|value| whole_number(value, "Length offset H"))
                .transpose()?
                .or(self.tool)
                .unwrap_or(0);
            let offset_tool = if h == 0 { self.tool.unwrap_or(0) } else { h };
            let length_mm = self
                .tool_record(offset_tool)?
                .map_or(0.0, |tool| tool.length_mm);
            Some(ToolLengthOffset { h, length_mm })
        } else {
            None
        };
        if let Some(mode) = mode {
            self.interpolation = mode;
            self.vector_tcp = mode == Interpolation::Tcp && code == 435;
        }
        if let Some(work) = work_after_switch {
            self.xyz = self.machine_point(work)?;
        }
        self.offset()?;
        let mut event = self.event(EventKind::ToolLengthOffsetChange, line, g_name(code));
        event.tool_length_offset = self.tool_length;
        self.report.events.push(event);
        Ok(())
    }

    fn set_work_offset(&mut self, code: &'static str, line: usize) {
        let offset_changed = self.work_offset != code;
        self.work_offset = code;
        if offset_changed {
            let mut event = self.event(EventKind::WorkOffsetChange, line, code);
            event.work_offset = Some(code.into());
            self.report.events.push(event);
        }
    }

    fn tool_record(&self, tool: u32) -> Result<Option<&Tool>, Problem> {
        let record = self.machine.tools.get(&tool);
        if tool != 0 && !self.machine.tools.is_empty() && record.is_none() {
            return Err(Problem::new(
                "unknown_tool",
                format!("Tool {tool} is absent from the machine tool table"),
            ));
        }
        Ok(record)
    }

    fn offset(&self) -> Result<Xyz, Problem> {
        let mut offset = self
            .machine
            .work_offsets
            .get(self.work_offset)
            .copied()
            .unwrap_or_default();
        if self.interpolation == Interpolation::Joint {
            offset[2] += self.tool_length.as_ref().map_or(0.0, |tool| tool.length_mm);
        }
        finite_point(offset)
    }

    fn work(&self, xyz: Xyz) -> Result<Xyz, Problem> {
        let offset = self.offset()?;
        finite_point(std::array::from_fn(|i| xyz[i] - offset[i]))
    }

    fn machine_point(&self, work: Xyz) -> Result<Xyz, Problem> {
        let offset = self.offset()?;
        finite_point(std::array::from_fn(|i| work[i] + offset[i]))
    }

    fn target(&self, axes: [Option<f64>; 3], g53: bool) -> Result<Xyz, Problem> {
        let mut next = self.xyz;
        let offset = self.offset()?;
        for (i, axis) in axes.into_iter().enumerate() {
            if let Some(value) = axis {
                let base = if g53 {
                    0.0
                } else if self.incremental {
                    self.xyz[i]
                } else {
                    offset[i]
                };
                next[i] = value * self.scale() + base;
            }
        }
        finite_point(next)
    }

    fn rotary_work_offset(&self, axis: usize) -> f64 {
        self.machine.rotary_axes()[axis]
            .and_then(|axis| axis.work_offsets.get(self.work_offset).copied())
            .unwrap_or_default()
    }

    fn rotary_target(&self, words: [Option<f64>; 3], g53: bool) -> Result<Xyz, Problem> {
        let mut target = self.rotary;
        for (axis, word) in words.into_iter().enumerate() {
            let Some(word) = word else { continue };
            if !self.incremental
                && !g53
                && self.machine.rotary_axes()[axis].is_some_and(|a| a.wrapped)
            {
                // A wrapped address names an angle modulo 360. LinuxCNC has
                // turned to it by the word's sign, and later the shorter way
                // round; a turn both rules read alike is under half a
                // revolution, positive for a positive word and negative for
                // a negative one. Any other is refused, not guessed.
                let name = ['A', 'B', 'C'][axis];
                let address = finite(word + self.rotary_work_offset(axis))?;
                let current = self.rotary[axis];
                let mut turn = (address - current).rem_euclid(360.0);
                if turn > 180.0 {
                    turn -= 360.0;
                }
                let agrees = turn == 0.0
                    || (turn > 0.0 && word.is_sign_positive())
                    || (turn < 0.0 && word.is_sign_negative());
                if turn.abs() >= 180.0 - WRAPPED_TURN_EPS_DEG || !agrees {
                    return Err(Problem::new(
                        "ambiguous_wrapped_rotary",
                        format!(
                            "Wrapped {name}{word} from {current:.4}° turns {turn:.4}°: the word's sign and the shorter way disagree, so the turn depends on the controller."
                        ),
                    ));
                }
                target[axis] = finite(current + turn)?;
                continue;
            }
            let base = if g53 {
                0.0
            } else if self.incremental {
                self.rotary[axis]
            } else {
                self.rotary_work_offset(axis)
            };
            target[axis] = finite(word + base)?;
        }
        Ok(target)
    }

    fn orientation_target(&self, target: Xyz, axis: Xyz) -> Result<Xyz, Problem> {
        let orient = self.orient.ok_or_else(|| {
            Problem::new(
                "tcp_orientation_requires_ik",
                "G43.5 IJK requires an orientation inverse kinematics model",
            )
        })?;
        let offsets = std::array::from_fn(|i| self.rotary_work_offset(i));
        let near = finite_point(std::array::from_fn(|i| self.rotary[i] - offsets[i]))?;
        let mut carriage_offsets = self.offset()?;
        carriage_offsets[2] =
            finite(carriage_offsets[2] + self.tool_length.map_or(0., |tool| tool.length_mm))?;
        let angular = orient(
            self.work(target)?,
            axis,
            near,
            offsets,
            carriage_offsets,
            self.tool,
        )
        .map_err(|message| Problem::new("tcp_axis_unreachable", message))?;
        for (axis, angle) in self.machine.rotary_axes().iter().zip(angular) {
            if axis.is_none() && angle != 0.0 {
                return Err(Problem::new(
                    "tcp_axis_unreachable",
                    "Orientation inverse kinematics commanded an unavailable axis",
                ));
            }
        }
        finite_point(std::array::from_fn(|i| angular[i] + offsets[i]))
    }

    fn scale(&self) -> f64 {
        if self.inches {
            MILLIMETERS_PER_INCH
        } else {
            1.0
        }
    }

    fn home(&mut self, block: &Block, code: u16, line: usize) -> Result<(), Problem> {
        let axes = block.axes();
        let words = block.rotaries();
        let specified = axes.iter().any(Option::is_some) || block.has_rotaries();
        if specified {
            let intermediate = self.target(axes, false)?;
            self.linear_with_rotary(
                intermediate,
                self.rotary_target(words, false)?,
                None,
                None,
                line,
            )?;
        }
        let home = if code == 280 {
            self.machine.g28
        } else {
            self.machine.g30
        };
        let target = std::array::from_fn(|i| {
            if !specified || axes[i].is_some() {
                home[i]
            } else {
                self.xyz[i]
            }
        });
        let mut rotary = self.rotary;
        for (i, (axis, word)) in self
            .machine
            .rotary_axes()
            .into_iter()
            .zip(words)
            .enumerate()
        {
            if let Some(axis) = axis
                && (!specified || word.is_some())
            {
                let name = ['A', 'B', 'C'][i];
                rotary[i] = (if code == 280 { axis.g28 } else { axis.g30 }).ok_or_else(|| {
                    Problem::invalid(format!(
                        "{name} home position is required for rotary G28/G30"
                    ))
                })?;
            }
        }
        self.linear_with_rotary(target, rotary, None, None, line)
    }

    fn perform_motion(&mut self, block: &Block, motion: u16, line: usize) -> Result<(), Problem> {
        let g53 = block.g(NONMODAL) == Some(530);
        if g53 && (self.incremental || !matches!(motion, 0 | 10)) {
            return Err(Problem::invalid(
                "G53 requires G0 or G1 in absolute distance mode",
            ));
        }
        if !is_cycle(motion) {
            self.cycle = None;
        }
        match motion {
            0 | 10 => {
                let target = self.target(block.axes(), g53)?;
                let axis = self
                    .is_tool_vector(block, Some(motion))
                    .then(|| normalized_axis(block.centers().map(Option::unwrap_or_default)))
                    .transpose()?;
                let rotary = if let Some(axis) = axis {
                    self.orientation_target(target, axis)?
                } else {
                    self.rotary_target(block.rotaries(), g53)?
                };
                let feed = if motion == 10 {
                    Some(self.feed(
                        block,
                        distance(self.xyz, target),
                        distance(self.rotary, rotary),
                    )?)
                } else {
                    None
                };
                let before = self.report.segments.len();
                self.linear_with_rotary(target, rotary, feed, None, line)?;
                if self.trace.is_some()
                    && motion == 0
                    && !g53
                    && (block.word(b'X').is_some() || block.word(b'Y').is_some())
                {
                    let z = self.work(target)?[2];
                    if let Some(trace) = &mut self.trace {
                        trace.xy_rapids.push((line, z));
                    }
                }
                if let Some(axis) = axis
                    && let Some(segment) = self.report.segments.get_mut(before)
                {
                    segment.tool_axis = Some(axis);
                }
            }
            20 | 30 => self.arc(block, motion == 20, line)?,
            50 => self.spline(block, line)?,
            331 => self.rigid_tap(block, line)?,
            800 => {}
            _ => self.run_cycle(block, motion, line)?,
        }
        self.motion = motion;
        Ok(())
    }

    fn feed(&self, block: &Block, length: f64, degrees: f64) -> Result<MotionFeed, Problem> {
        let pure_rotary = length == 0.0 && degrees > 0.0;
        if self.feed_mode == FeedMode::InverseTime {
            let f = required(
                block.word(b'F'),
                "G93 requires a new F word for each feed or arc",
            )?;
            if f == 0.0 {
                return Err(Problem::new("feed_zero", "Inverse-time F must be positive"));
            }
            let mut rate = MotionFeed {
                inverse_time: Some(f),
                ..MotionFeed::default()
            };
            if pure_rotary {
                rate.deg_min = Some(finite(degrees * f)?);
            } else {
                rate.mm_min = Some(finite(length * f)?);
            }
            Ok(rate)
        } else {
            self.modal_feed(pure_rotary)
        }
    }

    fn modal_feed(&self, pure_rotary: bool) -> Result<MotionFeed, Problem> {
        let value = if pure_rotary {
            self.modal_angular_feed
        } else {
            self.modal_linear_feed
        };
        if value == 0.0 {
            return Err(Problem::new(
                "feed_zero",
                "Feed motion requires a positive feed rate",
            ));
        }
        let (effective, per_rev) = if self.feed_mode == FeedMode::PerRev {
            let measured = (self.spindle_direction != SpindleDirection::Off
                && self.spindle_rpm > 0.0)
                .then(|| finite(value * self.spindle_rpm))
                .transpose()?;
            (measured, Some(value))
        } else {
            (Some(value), None)
        };
        Ok(MotionFeed {
            mm_min: if pure_rotary { None } else { effective },
            deg_min: if pure_rotary { effective } else { None },
            per_rev,
            ..MotionFeed::default()
        })
    }

    fn segment(&self, kind: SegmentKind, line: usize) -> Segment {
        let [a, b, c] = self.rotary;
        Segment {
            kind,
            start_work: [0.0; 3],
            end_work: [0.0; 3],
            start_machine: self.xyz,
            end_machine: self.xyz,
            start_a: 0.0,
            end_a: 0.0,
            start_machine_a: a,
            end_machine_a: a,
            start_bc: [0.; 2],
            end_bc: [0.; 2],
            start_machine_bc: [b, c],
            end_machine_bc: [b, c],
            interpolation: self.interpolation,
            tool_axis: None,
            semantic: None,
            compensation: None,
            arc: None,
            spline: None,
            feed_mm_min: None,
            feed_deg_min: None,
            inverse_time: None,
            feed_per_rev: None,
            spindle_rpm: self.spindle_rpm,
            spindle_direction: self.spindle_direction,
            tool: self.tool,
            tool_length_offset: self.tool_length,
            work_offset: self.work_offset.into(),
            coolant: self.coolant,
            line,
            cycle: None,
            cycle_motion: None,
            dwell_seconds: None,
        }
    }

    fn linear(
        &mut self,
        end_machine: Xyz,
        feed: Option<f64>,
        cycle: Option<u16>,
        line: usize,
    ) -> Result<(), Problem> {
        self.linear_with_rotary(
            end_machine,
            self.rotary,
            feed.map(MotionFeed::linear),
            cycle,
            line,
        )
    }

    fn linear_with_rotary(
        &mut self,
        end_machine: Xyz,
        end_rotary: Xyz,
        feed: Option<MotionFeed>,
        cycle: Option<u16>,
        line: usize,
    ) -> Result<(), Problem> {
        if end_rotary == self.rotary {
            if end_machine == self.xyz {
                return Ok(());
            }
            // TCP frame conversion can leave a few ulps on the two
            // coordinates that a stationary-rotary cycle leaves unchanged.
            if cycle.is_some()
                && self.interpolation == Interpolation::Tcp
                && distance(end_machine, self.xyz) <= 1e-9
            {
                self.xyz = end_machine;
                return Ok(());
            }
        }
        let mut segment = self.segment(
            match (cycle, feed) {
                (Some(_), _) => SegmentKind::CycleDerived,
                (None, Some(_)) => SegmentKind::Feed,
                (None, None) => SegmentKind::Rapid,
            },
            line,
        );
        segment.end_machine = finite_point(end_machine)?;
        let [a, b, c] = end_rotary;
        segment.end_machine_a = a;
        segment.end_machine_bc = [b, c];
        if let Some(feed) = feed {
            feed.record(&mut segment);
        }
        if let Some(code) = cycle {
            segment.cycle = Some(g_name(code));
            segment.cycle_motion = Some(if feed.is_some() {
                CycleMotion::Feed
            } else {
                CycleMotion::Rapid
            });
        }
        self.append(segment, distance(self.xyz, end_machine))
    }

    fn dwell(&mut self, seconds: f64, cycle: Option<u16>, line: usize) -> Result<(), Problem> {
        let mut segment = self.segment(
            if cycle.is_some() {
                SegmentKind::CycleDerived
            } else {
                SegmentKind::Dwell
            },
            line,
        );
        segment.dwell_seconds = Some(seconds);
        if let Some(code) = cycle {
            segment.cycle = Some(g_name(code));
            segment.cycle_motion = Some(CycleMotion::Dwell);
        }
        self.append(segment, 0.0)
    }

    fn arc(&mut self, block: &Block, clockwise: bool, line: usize) -> Result<(), Problem> {
        let end_machine = self.target(block.axes(), false)?;
        let end_rotary = self.rotary_target(block.rotaries(), false)?;
        let start = self.work(self.xyz)?;
        let end = self.work(end_machine)?;
        let [a, b, axial] = plane_axes(self.plane);
        let centers = block.centers();
        let turns = whole_number(block.word(b'P').unwrap_or(1.0), "Arc turns P")?;
        if turns == 0 {
            return Err(Problem::invalid("Arc turns P must be positive"));
        }
        let path = if let Some(radius) = block.word(b'R') {
            if centers.iter().any(Option::is_some) {
                return Err(Problem::invalid("R-format arcs cannot contain I, J, or K"));
            }
            ArcPath::from_radius(
                start,
                end,
                finite(radius * self.scale())?,
                self.plane,
                clockwise,
                turns,
            )
            .map_err(|err| Problem::new(err.code(), err.to_string()))?
        } else {
            if centers[axial].is_some() || (centers[a].is_none() && centers[b].is_none()) {
                return Err(Problem::invalid(
                    "Arc center requires I, J, or K for the active plane",
                ));
            }
            let mut center = start;
            for i in [a, b] {
                center[i] = if self.absolute_center {
                    required(centers[i], "G90.1 requires both in-plane arc center words")?
                        * self.scale()
                } else {
                    start[i] + centers[i].unwrap_or_default() * self.scale()
                };
            }
            let path = ArcPath::new(
                start,
                end,
                finite_point(center)?,
                self.plane,
                clockwise,
                turns,
            )
            .ok_or_else(|| Problem::new("invalid_arc", "Arc center or endpoints are degenerate"))?;
            path.validate_center(self.inches)
                .map_err(|err| Problem::new(err.code(), err.to_string()))?;
            path
        };
        let mut segment = self.segment(
            if clockwise {
                SegmentKind::ArcCw
            } else {
                SegmentKind::ArcCcw
            },
            line,
        );
        segment.end_machine = end_machine;
        let [a, b, c] = end_rotary;
        segment.end_machine_a = a;
        segment.end_machine_bc = [b, c];
        segment.arc = Some(Arc {
            center_work: path.center,
            center_machine: self.machine_point(path.center)?,
            plane: self.plane,
            turns,
            sweep_radians: path.sweep,
        });
        self.feed(block, path.inverse_time_length(), 0.0)?
            .record(&mut segment);
        self.append(segment, path.length())
    }

    fn spline(&mut self, block: &Block, line: usize) -> Result<(), Problem> {
        if self.plane != Plane::Xy || self.feed_mode != FeedMode::PerMin || self.wear.is_some() {
            return Err(Problem::invalid(
                "G5 readback requires G17, G94 and cutter compensation off",
            ));
        }
        let scale = self.scale();
        let incoming = match (block.word(b'I'), block.word(b'J')) {
            (Some(i), Some(j)) => [finite(i * scale)?, finite(j * scale)?],
            (None, None) if self.motion == 50 => self.spline_end_offset.map(|x| -x),
            _ => {
                return Err(Problem::invalid(
                    "Specify I and J together on the first G5 block",
                ));
            }
        };
        let outgoing = [
            finite(required(block.word(b'P'), "G5 requires P")? * scale)?,
            finite(required(block.word(b'Q'), "G5 requires Q")? * scale)?,
        ];
        let end_machine = self.target(block.axes(), false)?;
        let start = self.work(self.xyz)?;
        let end = self.work(end_machine)?;
        let spline = Cubic {
            controls_work: [
                start,
                finite_point([start[0] + incoming[0], start[1] + incoming[1], start[2]])?,
                finite_point([end[0] + outgoing[0], end[1] + outgoing[1], end[2]])?,
                end,
            ],
        };
        let length = spline.length();
        if !length.is_finite() || length <= 0.0 {
            return Err(Problem::invalid("G5 must trace a finite, nonzero curve"));
        }
        let mut segment = self.segment(SegmentKind::Feed, line);
        segment.end_machine = end_machine;
        segment.spline = Some(spline);
        self.feed(block, length, 0.0)?.record(&mut segment);
        self.append(segment, length)?;
        self.spline_end_offset = outgoing;
        Ok(())
    }

    fn append(&mut self, mut segment: Segment, length: f64) -> Result<(), Problem> {
        finite(length)?;
        let start_rotary = segment.start_machine_rotary();
        let end_rotary = segment.end_machine_rotary();
        finite(distance(end_rotary, start_rotary))?;
        finite(self.duration(&segment, length))?;
        segment.start_work = self.work(segment.start_machine)?;
        segment.end_work = self.work(segment.end_machine)?;
        let work = |position: Xyz| {
            finite_point(std::array::from_fn(|i| {
                position[i] - self.rotary_work_offset(i)
            }))
        };
        let [a, b, c] = work(start_rotary)?;
        segment.start_a = a;
        segment.start_bc = [b, c];
        let [a, b, c] = work(end_rotary)?;
        segment.end_a = a;
        segment.end_bc = [b, c];
        self.xyz = segment.end_machine;
        self.rotary = end_rotary;
        self.report.segments.push(segment);
        Ok(())
    }

    fn duration(&self, segment: &Segment, length: f64) -> f64 {
        let start = segment.start_machine_rotary();
        let end = segment.end_machine_rotary();
        if let Some(seconds) = segment.dwell_seconds {
            seconds
        } else if let Some(rate) = segment.inverse_time {
            60.0 / rate
        } else if let Some(rate) = segment.feed_deg_min {
            60.0 * (distance(start, end) / rate)
        } else if segment.is_rapid()
            || (segment.feed_per_rev.is_some() && segment.feed_mm_min.is_none())
        {
            let xyz = 60.0 * (length / self.machine.rapid_rate_mm_min);
            self.machine
                .rotary_axes()
                .iter()
                .enumerate()
                .fold(xyz, |time, (i, axis)| {
                    axis.map_or(time, |axis| {
                        time.max(60.0 * ((end[i] - start[i]).abs() / axis.rapid_rate_deg_min))
                    })
                })
        } else {
            let feed = segment
                .feed_mm_min
                .unwrap_or(self.machine.rapid_rate_mm_min);
            60.0 * (length / feed)
        }
    }

    fn summarize(&mut self) {
        let mut by_tool = BTreeMap::new();
        let mut estimated_seconds = 0.0;
        let mut rotary = self.machine.rotary_axes().map(|axis| {
            axis.map(|axis| RotaryTotals {
                start_machine_deg: axis.initial_deg,
                end_machine_deg: axis.initial_deg,
                net_turns: 0.0,
                travel_deg: 0.0,
            })
        });
        for segment in &self.report.segments {
            let length = if let Some(spline) = segment.spline {
                spline.length()
            } else {
                segment
                    .arc
                    .as_ref()
                    .and_then(|arc| {
                        ArcPath::new(
                            segment.start_work,
                            segment.end_work,
                            arc.center_work,
                            arc.plane,
                            matches!(segment.kind, SegmentKind::ArcCw),
                            arc.turns,
                        )
                    })
                    .map_or_else(
                        || distance(segment.start_machine, segment.end_machine),
                        |path| path.length(),
                    )
            };
            let seconds = estimated_seconds + self.duration(segment, length);
            let tool_totals = by_tool.entry(segment.tool).or_insert(ToolTotals {
                tool: segment.tool,
                rapid_mm: 0.0,
                feed_mm: 0.0,
            });
            let tool_distance = if segment.is_rapid() {
                &mut tool_totals.rapid_mm
            } else {
                &mut tool_totals.feed_mm
            };
            let distance = *tool_distance + length;
            let start = segment.start_machine_rotary();
            let end = segment.end_machine_rotary();
            let angular_distance: Xyz = std::array::from_fn(|i| {
                rotary[i].map_or(0.0, |axis| axis.travel_deg + (end[i] - start[i]).abs())
            });
            if !distance.is_finite()
                || !seconds.is_finite()
                || angular_distance.iter().any(|value| !value.is_finite())
            {
                self.report.diagnostics.push(finding(
                    segment.line,
                    segment.end_machine,
                    numeric_error(),
                ));
                break;
            }
            *tool_distance = distance;
            estimated_seconds = seconds;
            for (i, axis) in rotary.iter_mut().enumerate() {
                if let Some(axis) = axis {
                    axis.end_machine_deg = end[i];
                    axis.net_turns = axis.end_machine_deg / 360.0 - axis.start_machine_deg / 360.0;
                    axis.travel_deg = angular_distance[i];
                }
            }
        }
        let [rotary_a, rotary_b, rotary_c] = rotary;
        self.report.totals = Totals {
            by_tool: by_tool.into_values().collect(),
            estimated_seconds,
            rotary_a,
            rotary_b,
            rotary_c,
        };
    }

    fn event(&self, kind: EventKind, line: usize, code: impl Into<String>) -> Event {
        Event {
            kind,
            line,
            before_segment: self.report.segments.len(),
            code: Some(code.into()),
            ..Event::default()
        }
    }

    fn spindle_event(&mut self, line: usize, code: impl Into<String>) {
        let mut event = self.event(EventKind::SpindleChange, line, code);
        event.spindle_rpm = Some(self.spindle_rpm);
        event.spindle_direction = Some(self.spindle_direction);
        self.report.events.push(event);
    }

    fn coolant_event(&mut self, line: usize, code: impl Into<String>) {
        let mut event = self.event(EventKind::CoolantChange, line, code);
        event.coolant = Some(self.coolant);
        self.report.events.push(event);
    }

    fn stop(&mut self, code: u16, line: usize) {
        let command = format!("M{code}");
        let kind = if matches!(code, 2 | 30) {
            self.set_work_offset("G54", line);
            if self.spindle_direction != SpindleDirection::Off {
                self.spindle_direction = SpindleDirection::Off;
                self.spindle_event(line, &command);
            }
            if self.coolant.mist || self.coolant.flood {
                self.coolant = Coolant {
                    mist: false,
                    flood: false,
                };
                self.coolant_event(line, &command);
            }
            self.report.program_ended = true;
            EventKind::ProgramEnd
        } else {
            EventKind::ProgramStop
        };
        let event = self.event(kind, line, command);
        self.report.events.push(event);
    }
}

#[derive(Clone, Copy, Default)]
struct MotionFeed {
    mm_min: Option<f64>,
    deg_min: Option<f64>,
    inverse_time: Option<f64>,
    per_rev: Option<f64>,
}

impl MotionFeed {
    fn linear(mm_min: f64) -> Self {
        Self {
            mm_min: Some(mm_min),
            ..Self::default()
        }
    }

    fn record(self, segment: &mut Segment) {
        segment.feed_mm_min = self.mm_min;
        segment.feed_deg_min = self.deg_min;
        segment.inverse_time = self.inverse_time;
        segment.feed_per_rev = self.per_rev;
    }
}

fn distance(a: Xyz, b: Xyz) -> f64 {
    chipwise_trig::hypot(chipwise_trig::hypot(a[0] - b[0], a[1] - b[1]), a[2] - b[2])
}

fn normalized_axis(axis: Xyz) -> Result<Xyz, Problem> {
    let largest = axis.into_iter().map(f64::abs).fold(0.0, f64::max);
    if largest == 0.0 {
        return Err(Problem::new(
            "invalid_tool_axis",
            "G43.5 IJK tool axis cannot be the zero vector",
        ));
    }
    let scaled = axis.map(|component| component / largest);
    let norm = distance(scaled, [0.; 3]);
    Ok(scaled.map(|component| component / norm))
}

fn finding(line: usize, xyz: Xyz, problem: Problem) -> Finding {
    Finding {
        severity: Severity::Error,
        code: problem.code.into(),
        line: Some(line),
        xyz: xyz.iter().all(|value| value.is_finite()).then_some(xyz),
        message: problem.message,
    }
}

fn is_arc(code: u16) -> bool {
    matches!(code, 20 | 30)
}

fn is_cycle(code: u16) -> bool {
    matches!(code, 730 | 810 | 820 | 830 | 840 | 850 | 890)
}

fn g_name(code: u16) -> String {
    if code.is_multiple_of(10) {
        format!("G{}", code / 10)
    } else {
        format!("G{}.{}", code / 10, code % 10)
    }
}

fn offset_code(code: u16) -> &'static str {
    match code {
        550 => "G55",
        560 => "G56",
        570 => "G57",
        580 => "G58",
        590 => "G59",
        591 => "G59.1",
        592 => "G59.2",
        593 => "G59.3",
        _ => "G54",
    }
}

fn whole_number(value: f64, word: &str) -> Result<u32, Problem> {
    let rounded = value.round();
    if !(0.0..=f64::from(u32::MAX)).contains(&rounded) || (value - rounded).abs() > 0.0001 {
        return Err(Problem::invalid(format!(
            "{word} requires a nonnegative integer"
        )));
    }
    Ok(rounded as u32)
}

fn required<T>(value: Option<T>, message: &str) -> Result<T, Problem> {
    value.ok_or_else(|| Problem::invalid(message))
}

fn nonnegative(value: f64, word: &str) -> Result<(), Problem> {
    if value < 0.0 {
        return Err(Problem::invalid(format!("{word} cannot be negative")));
    }
    Ok(())
}

fn numeric_error() -> Problem {
    Problem::new(
        "numeric_out_of_range",
        "Calculated motion or timing value is out of range",
    )
}

fn finite(value: f64) -> Result<f64, Problem> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(numeric_error())
    }
}

fn finite_point(value: Xyz) -> Result<Xyz, Problem> {
    if value.iter().all(|value| value.is_finite()) {
        Ok(value)
    } else {
        Err(numeric_error())
    }
}
