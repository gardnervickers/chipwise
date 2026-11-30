//! Interpret the posted XYZ and unwrapped XYZA subset of LinuxCNC RS274NGC.

mod cycle;
mod lex;
#[cfg(test)]
mod tests;

pub use crate::geometry::MIN_ARC_RADIUS_MM;
pub use cycle::PECK_BACKOFF_MM;

use crate::contract::*;
use crate::geometry::{ArcPath, plane_axes};
use lex::*;
use std::collections::BTreeMap;

const MAX_EXPANDED_SUB_BLOCKS: usize = 100_000;
const MILLIMETERS_PER_INCH: f64 = 25.4;

/// Expand a LinuxCNC program into commanded motions, preserving physical source
/// line numbers. An invalid or unsupported block ends the usable prefix.
pub fn interpret(source: &str, machine: &MachineConfig) -> InterpretedProgram {
    let mut interpreter = Interpreter::new(machine);
    if let Some(message) = machine.validation_error() {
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
        interpreter
            .report
            .diagnostics
            .push(finding(line, interpreter.xyz, problem));
    }
    interpreter.summarize();
    interpreter.report
}

struct Interpreter<'a> {
    machine: &'a MachineConfig,
    report: InterpretedProgram,
    xyz: Xyz,
    a: f64,
    work_offset: &'static str,
    tool: Option<u32>,
    selected_tool: Option<u32>,
    tool_length: Option<ToolLengthOffset>,
    spindle_rpm: f64,
    spindle_direction: SpindleDirection,
    coolant: Coolant,
    motion: u16,
    cycle: Option<cycle::Cycle>,
    cycle_dwell_seconds: f64,
    plane: Plane,
    inches: bool,
    incremental: bool,
    absolute_center: bool,
    inverse_time: bool,
    feed_mm_min: f64,
    feed_deg_min: f64,
    retract_to_initial: bool,
}

impl<'a> Interpreter<'a> {
    fn new(machine: &'a MachineConfig) -> Self {
        Self {
            machine,
            report: InterpretedProgram::default(),
            xyz: machine.initial_machine_xyz,
            a: machine
                .rotary_a
                .as_ref()
                .map_or(0.0, |axis| axis.initial_deg),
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
            cycle: None,
            cycle_dwell_seconds: 0.0,
            plane: Plane::Xy,
            inches: false,
            incremental: false,
            absolute_center: false,
            inverse_time: false,
            feed_mm_min: 0.0,
            feed_deg_min: 0.0,
            retract_to_initial: false,
        }
    }

    fn run(&mut self, source: &str) -> Result<(), (usize, Problem)> {
        let mut previous_cr = false;
        let lines: Vec<&str> = source
            .split_inclusive(['\r', '\n'])
            .filter_map(|raw| {
                let skip = previous_cr && raw == "\n";
                previous_cr = raw.ends_with('\r');
                (!skip).then_some(raw.trim_end_matches(['\r', '\n']))
            })
            .collect();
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
            let line = i + 1;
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
                self.machine.rotary_a.is_some(),
            )
            .map_err(|err| (line, err))?;
            i += 1;
            match parsed {
                Line::Skip => {}
                Line::Percent if subroutine.is_none() && return_to.is_none() && wrapped => {
                    return Ok(());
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
        Ok(())
    }

    fn execute(&mut self, block: &Block, line: usize) -> Result<(), Problem> {
        let motion = self.motion_for(block)?;
        Self::validate_words(block, motion)?;
        if self.machine.tool_change_retract_lines.contains(&line)
            && (block.g(NONMODAL) != Some(280)
                || block.g(DISTANCE) != Some(910)
                || block.axes() != [None, None, Some(0.)]
                || block.word(b'A').is_some())
        {
            return Err(Problem::invalid(
                "Expected an incremental Z-only G28 tool-change retract",
            ));
        }
        let before_segment = self.report.segments.len();
        let before_event = self.report.events.len();
        let start = self.xyz;
        let start_a = self.a;
        if let Err(error) = self.execute_ordered(block, motion, line) {
            self.xyz = start;
            self.a = start_a;
            self.report.segments.truncate(before_segment);
            self.report.events.truncate(before_event);
            return Err(error);
        }
        Ok(())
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
            self.inverse_time = mode == 930;
            if !self.inverse_time {
                self.feed_mm_min = 0.0;
                self.feed_deg_min = 0.0;
            }
        }
        if let Some(feed) = block.word(b'F') {
            nonnegative(feed, "Feed F")?;
            if !self.inverse_time {
                self.feed_mm_min = finite(feed * self.scale())?;
                self.feed_deg_min = feed;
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
        let axes = block.axes().iter().any(Option::is_some) || block.word(b'A').is_some();
        let home = matches!(block.g(NONMODAL), Some(280 | 300));
        let explicit = block.g(MOTION);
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

    fn validate_words(block: &Block, motion: Option<u16>) -> Result<(), Problem> {
        let arc = motion.is_some_and(is_arc);
        let cycle = motion.is_some_and(is_cycle);
        let peck = matches!(motion, Some(730 | 830));
        let cycle_dwell = matches!(motion, Some(820 | 840 | 890));
        let dwell = block.g(NONMODAL) == Some(40);
        let blend = block.g(PATH_CONTROL) == Some(640);
        if block.g(NONMODAL) == Some(921)
            && (block.axes().iter().any(Option::is_some) || block.word(b'A').is_some())
        {
            return Err(Problem::invalid("G92.1 does not accept axis words"));
        }
        if block.word(b'A').is_some() && (cycle || motion == Some(331)) {
            return Err(Problem::invalid(
                "Rotary A is unsupported in canned cycles and rigid tapping",
            ));
        }
        let digital_output = block.m(DIGITAL_OUTPUT).is_some();
        if digital_output {
            if dwell || arc || cycle_dwell || blend {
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
        for (word, accepted) in [
            (b'H', block.g(TOOL_LENGTH) == Some(430)),
            (b'I', arc),
            (b'J', arc),
            (b'K', arc || motion == Some(331)),
            (b'L', cycle),
            (b'P', dwell || arc || cycle_dwell || blend || digital_output),
            (b'Q', peck || blend),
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
        }
        if block.m(TOOL_CHANGE).is_some() {
            let tool = required(self.selected_tool, "M6 requires a selected T number")?;
            if self.spindle_direction != SpindleDirection::Off {
                self.spindle_direction = SpindleDirection::Off;
                self.spindle_event(line, "M6");
            }
            self.tool = (tool != 0).then_some(tool);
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

    fn set_tool_length(&mut self, block: &Block, code: u16, line: usize) -> Result<(), Problem> {
        self.tool_length = if code == 430 {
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
        offset[2] += self.tool_length.as_ref().map_or(0.0, |tool| tool.length_mm);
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

    fn a_work_offset(&self) -> f64 {
        self.machine
            .rotary_a
            .as_ref()
            .and_then(|axis| axis.work_offsets.get(self.work_offset).copied())
            .unwrap_or_default()
    }

    fn a_target(&self, word: Option<f64>, g53: bool) -> Result<f64, Problem> {
        let Some(word) = word else {
            return Ok(self.a);
        };
        let base = if g53 {
            0.0
        } else if self.incremental {
            self.a
        } else {
            self.a_work_offset()
        };
        finite(word + base)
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
        let a_word = block.word(b'A');
        let specified = axes.iter().any(Option::is_some) || a_word.is_some();
        if specified {
            let intermediate = self.target(axes, false)?;
            self.linear_with_a(
                intermediate,
                self.a_target(a_word, false)?,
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
        let a = if let Some(axis) = &self.machine.rotary_a
            && (!specified || a_word.is_some())
        {
            if code == 280 { axis.g28 } else { axis.g30 }
                .ok_or_else(|| Problem::invalid("A home position is required for rotary G28/G30"))?
        } else {
            self.a
        };
        self.linear_with_a(target, a, None, None, line)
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
                let a = self.a_target(block.word(b'A'), g53)?;
                let feed = if motion == 10 {
                    Some(self.feed(block, distance(self.xyz, target), (self.a - a).abs())?)
                } else {
                    None
                };
                self.linear_with_a(target, a, feed, None, line)?;
            }
            20 | 30 => self.arc(block, motion == 20, line)?,
            331 => self.rigid_tap(block, line)?,
            800 => {}
            _ => self.run_cycle(block, motion, line)?,
        }
        self.motion = motion;
        Ok(())
    }

    fn feed(&self, block: &Block, length: f64, degrees: f64) -> Result<MotionFeed, Problem> {
        let pure_rotary = length == 0.0 && degrees > 0.0;
        if self.inverse_time {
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
            let value = if pure_rotary {
                self.feed_deg_min
            } else {
                self.feed_mm_min
            };
            if value == 0.0 {
                return Err(Problem::new(
                    "feed_zero",
                    "Feed motion requires a positive feed rate",
                ));
            }
            Ok(if pure_rotary {
                MotionFeed {
                    deg_min: Some(value),
                    ..MotionFeed::default()
                }
            } else {
                MotionFeed::linear(value)
            })
        }
    }

    fn segment(&self, kind: SegmentKind, line: usize) -> Segment {
        Segment {
            kind,
            start_work: [0.0; 3],
            end_work: [0.0; 3],
            start_machine: self.xyz,
            end_machine: self.xyz,
            start_a: 0.0,
            end_a: 0.0,
            start_machine_a: self.a,
            end_machine_a: self.a,
            arc: None,
            feed_mm_min: None,
            feed_deg_min: None,
            inverse_time: None,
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
        self.linear_with_a(
            end_machine,
            self.a,
            feed.map(MotionFeed::linear),
            cycle,
            line,
        )
    }

    fn linear_with_a(
        &mut self,
        end_machine: Xyz,
        end_a: f64,
        feed: Option<MotionFeed>,
        cycle: Option<u16>,
        line: usize,
    ) -> Result<(), Problem> {
        if end_machine == self.xyz && end_a == self.a {
            return Ok(());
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
        segment.end_machine_a = end_a;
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
        let end_a = self.a_target(block.word(b'A'), false)?;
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
        segment.end_machine_a = end_a;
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

    fn append(&mut self, mut segment: Segment, length: f64) -> Result<(), Problem> {
        finite(length)?;
        finite(segment.end_machine_a - segment.start_machine_a)?;
        finite(self.duration(&segment, length))?;
        segment.start_work = self.work(segment.start_machine)?;
        segment.end_work = self.work(segment.end_machine)?;
        segment.start_a = finite(segment.start_machine_a - self.a_work_offset())?;
        segment.end_a = finite(segment.end_machine_a - self.a_work_offset())?;
        self.xyz = segment.end_machine;
        self.a = segment.end_machine_a;
        self.report.segments.push(segment);
        Ok(())
    }

    fn duration(&self, segment: &Segment, length: f64) -> f64 {
        let degrees = (segment.end_machine_a - segment.start_machine_a).abs();
        if let Some(seconds) = segment.dwell_seconds {
            seconds
        } else if let Some(rate) = segment.inverse_time {
            60.0 / rate
        } else if let Some(rate) = segment.feed_deg_min {
            60.0 * (degrees / rate)
        } else if segment.is_rapid() {
            let xyz = 60.0 * (length / self.machine.rapid_rate_mm_min);
            let rotary = self
                .machine
                .rotary_a
                .as_ref()
                .map_or(0.0, |axis| 60.0 * (degrees / axis.rapid_rate_deg_min));
            xyz.max(rotary)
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
        let mut rotary_a = self.machine.rotary_a.as_ref().map(|axis| RotaryTotals {
            start_machine_deg: axis.initial_deg,
            end_machine_deg: axis.initial_deg,
            net_turns: 0.0,
            travel_deg: 0.0,
        });
        for segment in &self.report.segments {
            let length = segment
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
                );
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
            let a_distance = rotary_a.map_or(0.0, |a| {
                a.travel_deg + (segment.end_machine_a - segment.start_machine_a).abs()
            });
            if !distance.is_finite() || !seconds.is_finite() || !a_distance.is_finite() {
                self.report.diagnostics.push(finding(
                    segment.line,
                    segment.end_machine,
                    numeric_error(),
                ));
                break;
            }
            *tool_distance = distance;
            estimated_seconds = seconds;
            if let Some(a) = &mut rotary_a {
                a.end_machine_deg = segment.end_machine_a;
                a.net_turns = a.end_machine_deg / 360.0 - a.start_machine_deg / 360.0;
                a.travel_deg = a_distance;
            }
        }
        self.report.totals = Totals {
            by_tool: by_tool.into_values().collect(),
            estimated_seconds,
            rotary_a,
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
    }
}

fn distance(a: Xyz, b: Xyz) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1]).hypot(a[2] - b[2])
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
