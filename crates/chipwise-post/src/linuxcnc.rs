//! Native LinuxCNC post. The word set and radius tolerance follow camlib's
//! LinuxCNC dialect. The formatted motion blocks go through camlib's decoder.

use crate::{
    Machine, MotionLines, PathMode, PostChecks, PostCoolant, PostError, PostOptions, PostedProgram,
    Postprocessor, Program, TappingMode, ToolChangeLine, ToolChangePolicy, WorkOffset,
    numbers::NumberFormat, options::DEFAULT_BLEND_TOLERANCE_MM,
};
use camlib::{
    motion::{Bounds3, Coolant, Curve, Event, Motion, MoveKind, Plane, SpindleDirection, Vec3},
    post_decode::{Config, Decoder, Rule},
    post_rounding::{RadiusTolerance, circular_words},
};
use chipwise_gcode::linuxcnc::MIN_ARC_RADIUS_MM;
use serde_json::{Value, json};
use std::collections::BTreeMap;

mod drilling;
mod precision;
mod readback;
mod tapping;

pub use precision::LinuxCncPrecision;
pub use readback::verification_source;

const GEOMETRY_TOLERANCE: f64 = 1e-5;
const CHORD_TOLERANCE: f64 = 0.0025;
const RADIUS_TOLERANCE: RadiusTolerance = RadiusTolerance {
    // Keep the source-geometry closure tolerance used by our stock replay.
    written_mm: 0.,
    absolute_mm: 0.00127,
    relative: 0.001,
};

pub struct LinuxCnc;

impl Postprocessor for LinuxCnc {
    fn id(&self) -> &'static str {
        "linuxcnc"
    }

    fn display_name(&self) -> &'static str {
        "LinuxCNC"
    }

    fn file_extension(&self) -> &'static str {
        "ngc"
    }

    fn supports_tapping(&self, mode: TappingMode) -> bool {
        matches!(mode, TappingMode::Rigid | TappingMode::FloatingHolder)
    }

    fn options_schema(&self) -> Value {
        json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "program_number": {"type":"integer", "minimum":1, "maximum":u32::MAX, "title":"Program number"},
                "program_name": {"type":"string", "minLength":1, "maxLength":100, "title":"Program name"},
                "work_offset": {"type":"string", "enum":WorkOffset::CODES, "title":"Work offset"},
                "coolant": {"type":"string", "enum":["flood","mist","air","off"], "title":"Coolant"},
                "air_output": {"type":"integer", "minimum":0, "maximum":63, "title":"Air digital output"},
                "air_via_m7": {"type":"boolean", "default":false, "title":"Use M7 for air"},
                "safe_z_mm": {"type":"number", "minimum":-1e6, "maximum":1e6, "title":"Safe Z in work coordinates (mm)"},
                "retract_mm": {"type":"number", "minimum":0, "maximum":1e6, "title":"Retract above stock (mm)"},
                "tool_change_policy": {"type":"string", "enum":["machine","preloaded"],"default":"machine","title":"Tool change policy"},
                "g28": {"type":"boolean", "default":true, "title":"Retract Z with G28 before M6", "description":"Requires a commissioned LinuxCNC G28 Z position and clearance route"},
                "units": {"type":"string", "enum":["mm","inch"], "default":"mm", "title":"Units"},
                "pathMode": {"type":"string", "enum":["blend","exact"], "default":"blend", "title":"Path mode"},
                "blendTolerance": {"type":"number", "exclusiveMinimum":0, "maximum":1e6, "default":DEFAULT_BLEND_TOLERANCE_MM, "title":"Blend tolerance (mm)"},
                "naiveCamTolerance": {"type":"number", "minimum":0, "maximum":1e6, "default":DEFAULT_BLEND_TOLERANCE_MM, "title":"Naive CAM tolerance (mm)"},
                "line_numbers": {"type":"boolean", "default":false, "title":"Line numbers"},
                "comments": {"type":"boolean", "default":true, "title":"Comments"}
            },
            "allOf": [
                {"not":{"required":["air_output","air_via_m7"], "properties":{"air_via_m7":{"const":true}}}},
                {"if":{"required":["coolant"], "properties":{"coolant":{"const":"air"}}},
                 "then":{"oneOf":[
                    {"required":["air_output"]},
                    {"required":["air_via_m7"], "properties":{"air_via_m7":{"const":true}}}
                 ]}}
            ]
        })
    }

    fn post(&self, program: &Program, options: &PostOptions) -> Result<PostedProgram, PostError> {
        let display_headers;
        let headers = if let Some(headers) = &options.evidence_comments {
            headers
        } else {
            display_headers = program
                .header_comments
                .iter()
                .map(|comment| {
                    if let Some((id, evidence)) = comment
                        .strip_prefix("Cut ")
                        .and_then(|cut| cut.split_once(" - "))
                        && let Some(name) = program.operation_names.get(id)
                    {
                        let room =
                            120usize.saturating_sub("Cut  - ".len() + evidence.chars().count());
                        let label: String = name.chars().take(room).collect();
                        return format!("Cut {label} - {evidence}");
                    }
                    comment.clone()
                })
                .collect::<Vec<_>>();
            &display_headers
        };
        let mut post = Post::new(program, options, headers)?;
        let mut previous_operation = None;
        let last_force_motion = program.events.iter().rposition(|event| {
            matches!(event, Event::Motion { motion } if program.force_limited.contains(&motion.operation))
        });
        let mut operation_number = 0;
        let mut events = program.events.iter().peekable();
        while let Some(event) = events.next() {
            if matches!(event, Event::Coolant { mode: Coolant::Off })
                && post.continues_same_tool(events.clone())
            {
                events.next(); // Skip the other shutdown event as well.
                continue;
            }
            let operation = match (event, events.peek()) {
                (Event::Motion { motion }, _)
                | (Event::Cycle { .. }, Some(Event::Motion { motion })) => {
                    Some(motion.operation.as_str())
                }
                _ => None,
            };
            // Preserve the programmed stock history through the last force
            // check. G61 retains each programmed point while allowing collinear
            // continuation through the force-scheduled motions themselves.
            let index = program.events.len() - events.len() - 1;
            let path = if operation.is_some_and(|id| program.force_limited.contains(id)) {
                EffectivePathControl::ExactPath
            } else if program.force_stock_prefix
                || last_force_motion.is_some_and(|last| index <= last)
            {
                EffectivePathControl::ExactStop
            } else {
                EffectivePathControl::Configured
            };
            post.set_path_control(path);
            if let Some(id) = operation {
                if previous_operation != Some(id) {
                    operation_number += 1;
                    if options.comments {
                        let line = post.lines.len() + 1;
                        let label = options
                            .operation_comments
                            .get(id)
                            .cloned()
                            .or_else(|| {
                                let name = program.operation_names.get(id)?;
                                Some(format!("OP {operation_number}: {name}"))
                            })
                            .unwrap_or_else(|| format!("OP {operation_number}"));
                        post.comment(&label);
                        post.operation_lines.entry(id.into()).or_insert(line);
                    }
                    previous_operation = Some(id);
                }
            }
            let operation_error = |message| PostError {
                operation: operation.map(str::to_owned),
                message,
            };
            if let Some(covers) = post
                .drill_cycle(event, events.clone())
                .map_err(operation_error)?
            {
                for _ in 0..covers {
                    events.next();
                }
            } else if let Event::Motion { motion } = event
                && motion.kind == MoveKind::Tap
            {
                let Some(Event::Motion {
                    motion: return_motion,
                }) = events.next()
                else {
                    return Err(operation_error(
                        "tapping motion requires an immediate return at the tapping feed".into(),
                    ));
                };
                post.tap(motion, return_motion).map_err(operation_error)?;
            } else {
                post.event(event).map_err(operation_error)?;
            }
        }
        post.set_path_control(EffectivePathControl::Configured);
        post.finish(program).map_err(PostError::from)
    }
}

fn distance(a: Vec3, b: Vec3) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1]).hypot(a[2] - b[2])
}

fn finite_pose(position: Vec3) -> bool {
    position.iter().all(|n| n.is_finite() && n.abs() <= 1e6)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EffectivePathControl {
    Configured,
    ExactStop,
    ExactPath,
}

struct Post<'a> {
    machine: &'a Machine,
    options: &'a PostOptions,
    precision: LinuxCncPrecision<'a>,
    path_control: String,
    effective_path_control: EffectivePathControl,
    decoder: Decoder,
    lines: Vec<String>,
    position: Vec3,
    plane: Plane,
    spindle: Option<(f64, f64, SpindleDirection)>,
    coolant: PostCoolant,
    air_control: Option<AirControl>,
    source_offset: Option<WorkOffset>,
    active_tool: Option<(String, u32, u32)>,
    coolant_transitions: Vec<(usize, PostCoolant)>,
    fed_clearance_lines: Vec<usize>,
    tool_comments: &'a BTreeMap<u32, String>,
    motion_bounds: Option<Bounds3>,
    motions: u64,
    readback_blocks: u64,
    linearized_arcs: u64,
    motion_lines: Vec<MotionLines>,
    operation_lines: BTreeMap<String, usize>,
    tool_changes: Vec<ToolChangeLine>,
    tool_assignments: Vec<crate::PostedToolAssignment>,
    rigid_taps: u64,
    floating_taps: u64,
}

#[derive(Clone, Copy)]
enum AirControl {
    DigitalOutput(u32),
    MistRelay,
}

impl<'a> Post<'a> {
    fn new(
        program: &'a Program,
        options: &'a PostOptions,
        header_comments: &[String],
    ) -> Result<Self, String> {
        let machine = &program.machine;
        let position = program.initial_position_mm;
        machine.validate()?;
        options.validate()?;
        if !finite_pose(position) {
            return Err("initial tool position is outside the supported range".into());
        }
        let air_control = if options.coolant == Some(PostCoolant::Air) {
            if options.air_via_m7 {
                Some(AirControl::MistRelay)
            } else {
                options.air_output.map(AirControl::DigitalOutput)
            }
        } else {
            None
        };

        let commands = [
            ("rapid", "G0"),
            ("linear", "G1"),
            ("arc_cw", "G2"),
            ("arc_ccw", "G3"),
            ("plane_xy", "G17"),
            ("plane_xz", "G18"),
            ("plane_yz", "G19"),
        ]
        .into_iter()
        .map(|(effect, code)| Rule {
            effect: effect.into(),
            code: code.into(),
        })
        .collect();
        let decoder = Decoder::new(Config {
            commands,
            axes: ["X".into(), "Y".into(), "Z".into()],
            centers: ["I".into(), "J".into(), "K".into()],
            feed_word: "F".into(),
            parentheses_comments: true,
            radius_tolerance_mm: RADIUS_TOLERANCE.absolute_mm,
            radius_relative_tolerance: RADIUS_TOLERANCE.relative,
            arc_word_mismatch_mm: RADIUS_TOLERANCE.written_mm,
        })?;

        let precision = LinuxCncPrecision::new(machine, options)?;
        let path_control = match options.path_mode {
            PathMode::Exact => "G61.1".into(),
            PathMode::Blend => {
                let format = NumberFormat {
                    decimals: 7,
                    unit: precision.coordinate.unit,
                };
                let p = format
                    .positive_within(options.blend_tolerance, 0., options.blend_tolerance)
                    .map_err(|_| "blendTolerance is too small for the selected output units")?;
                let q = if options.naive_cam_tolerance == 0. {
                    0.
                } else {
                    format
                        .positive_within(
                            options.naive_cam_tolerance,
                            0.,
                            options.naive_cam_tolerance,
                        )
                        .map_err(
                            |_| "naiveCamTolerance is too small for the selected output units",
                        )?
                };
                format!("G64 {} {}", format.word('P', p)?, format.word('Q', q)?)
            }
        };
        let mut post = Self {
            machine,
            options,
            precision,
            path_control,
            effective_path_control: EffectivePathControl::Configured,
            decoder,
            lines: Vec::new(),
            position,
            plane: Plane::Xy,
            spindle: None,
            coolant: PostCoolant::Off,
            air_control,
            source_offset: None,
            active_tool: None,
            coolant_transitions: Vec::new(),
            fed_clearance_lines: Vec::new(),
            tool_comments: &program.tool_comments,
            motion_bounds: None,
            motions: 0,
            readback_blocks: 0,
            linearized_arcs: 0,
            motion_lines: Vec::new(),
            operation_lines: BTreeMap::new(),
            tool_changes: Vec::new(),
            tool_assignments: Vec::new(),
            rigid_taps: 0,
            floating_taps: 0,
        };
        post.check_clearance(position)?;
        if let Some(number) = options.program_number {
            // LinuxCNC O words are flow-control syntax. Keep the program ID inert.
            post.inert_comment(&format!("Program O{number}"));
        }
        if let Some(name) = &options.program_name {
            post.comment(&format!("Name {name}"));
        }
        for comment in &options.setup_comments {
            post.inert_comment(comment);
        }
        for comment in header_comments {
            post.comment(comment);
        }
        for note in &program.notes {
            post.comment(note);
        }
        post.block(post.precision.unit_code());
        for block in [
            "G90", "G91.1", "G17", "G94", "G97", "G40", "G49", "G80", "G92.1",
        ] {
            post.block(block);
        }
        post.restore_path_control();
        post.block("M5");
        post.block("M9");
        if let Some(AirControl::DigitalOutput(pin)) = air_control {
            post.block(format!("M65 P{pin}"));
        }
        Ok(post)
    }

    fn restore_path_control(&mut self) {
        self.block(
            self.path_control_word(self.effective_path_control)
                .to_owned(),
        );
    }

    fn path_control_word(&self, mode: EffectivePathControl) -> &str {
        match mode {
            EffectivePathControl::Configured => &self.path_control,
            EffectivePathControl::ExactStop => "G61.1",
            EffectivePathControl::ExactPath => "G61",
        }
    }

    fn set_path_control(&mut self, mode: EffectivePathControl) {
        let emit =
            self.path_control_word(self.effective_path_control) != self.path_control_word(mode);
        self.effective_path_control = mode;
        if emit {
            self.restore_path_control();
        }
    }

    fn check_clearance(&self, position: Vec3) -> Result<(), String> {
        if let Some(safe_z) = self.options.safe_z_mm
            && position[2] + self.machine.tolerance_mm < safe_z
        {
            return Err(format!(
                "planned tool position {position:?} falls below safe_z_mm {safe_z}"
            ));
        }
        Ok(())
    }

    /// Add the sequence word before decoding motion blocks, so readback uses
    /// exactly the same words as the final file.
    fn numbered(&self, block: &str) -> String {
        if self.options.line_numbers {
            format!("N{} {block}", self.lines.len() + 1)
        } else {
            block.into()
        }
    }

    fn block(&mut self, block: impl AsRef<str>) {
        self.lines.push(self.numbered(block.as_ref()));
    }

    fn comment(&mut self, text: &str) {
        if self.options.comments {
            self.inert_comment(text);
        }
    }

    fn inert_comment(&mut self, text: &str) {
        // Fixed labels precede user text. Keep active-comment and block syntax out.
        let safe: String = text
            .chars()
            .take(120)
            .map(|c| match c {
                'Ø' | 'ø' => 'D',
                '–' | '—' => '-',
                c if c.is_ascii_alphanumeric() || " ._+-/=,:;".contains(c) => c,
                _ => ' ',
            })
            .collect();
        let safe = safe.split_whitespace().collect::<Vec<_>>().join(" ");
        let leader = safe
            .split_once(',')
            .map_or(safe.as_str(), |(keyword, _)| keyword);
        let directive = leader
            .bytes()
            .filter(|byte| !byte.is_ascii_whitespace())
            .map(|byte| byte.to_ascii_uppercase())
            .collect::<Vec<_>>();
        // Commas are useful in the touch-off text, but would otherwise allow
        // a supplied label to be interpreted as an active LinuxCNC comment.
        if matches!(
            directive.as_slice(),
            b"MSG"
                | b"DEBUG"
                | b"PRINT"
                | b"LOG"
                | b"LOGOPEN"
                | b"LOGAPPEND"
                | b"LOGCLOSE"
                | b"PROBEOPEN"
                | b"PROBECLOSE"
                | b"PY"
                | b"PYTHON"
        ) {
            self.block(format!("(CAM {safe})"));
        } else {
            self.block(format!("({safe})"));
        }
    }

    fn words(&self, addresses: &str, values: &[f64]) -> Result<Vec<String>, String> {
        addresses
            .chars()
            .zip(values)
            .map(|(address, &value)| match address {
                'F' => self.precision.feed_word(value),
                'P' => NumberFormat {
                    decimals: self.machine.decimals,
                    unit: 1.,
                }
                .word(address, value),
                _ => self.precision.coordinate.word(address, value),
            })
            .collect()
    }

    fn event(&mut self, event: &Event) -> Result<(), String> {
        match event {
            Event::Motion { motion } => self.motion(motion)?,
            Event::ToolChange {
                tool,
                number,
                length_register,
                position_after_mm,
            } => self.tool_change(tool, *number, *length_register, *position_after_mm)?,
            Event::Spindle { rpm, direction } => self.spindle(*rpm, *direction)?,
            Event::Coolant { mode } => {
                let requested = match mode {
                    Coolant::Off => PostCoolant::Off,
                    Coolant::Flood => self.options.coolant.unwrap_or(PostCoolant::Flood),
                    Coolant::Mist => self.options.coolant.unwrap_or(PostCoolant::Mist),
                };
                self.coolant(requested)?;
            }
            Event::WorkOffset { number } => {
                let offset = WorkOffset::from_number(*number)
                    .ok_or_else(|| format!("unsupported work offset {number}"))?;
                if self.source_offset.is_some_and(|old| old != offset) {
                    return Err("a setup program must use a single work coordinate system".into());
                }
                if self.source_offset.is_none() {
                    self.block(self.options.work_offset.unwrap_or(offset).code());
                    self.source_offset = Some(offset);
                }
            }
            Event::Stop { optional } => self.block(if *optional { "M1" } else { "M0" }),
            Event::Dwell { seconds } => {
                if !seconds.is_finite() || *seconds <= 0. || *seconds > 1e5 {
                    return Err("dwell time must be positive and at most 100000 seconds".into());
                }
                let word = self.words("P", &[*seconds])?.join(" ");
                if parse_word(&word)? <= 0. {
                    return Err(
                        "dwell time rounds to zero at the machine's output precision".into(),
                    );
                }
                self.block(format!("G4 {word}"));
            }
            // Cycle metadata is accompanied by the actual moves and dwell.
            Event::Cycle { .. } => {}
            other => return Err(format!("event unsupported by the LinuxCNC post: {other:?}")),
        }
        Ok(())
    }

    /// The operation planner wraps each path in shutdown and startup events.
    /// Keep the tool running only across an uninterrupted, stationary handoff.
    fn continues_same_tool<'e>(&self, mut following: impl Iterator<Item = &'e Event>) -> bool {
        let Some((tool, number, register)) = &self.active_tool else {
            return false;
        };
        matches!(
            (following.next(), following.next(), following.next()),
            (
                Some(Event::Spindle { rpm: 0., .. }),
                Some(Event::WorkOffset { number: offset }),
                Some(Event::ToolChange {
                    tool: next_tool, number: next_number, length_register, position_after_mm,
                }),
            ) if WorkOffset::from_number(*offset) == self.source_offset
                && next_tool == tool && next_number == number && length_register == register
                && distance(self.position, *position_after_mm) <= self.machine.tolerance_mm
        ) && matches!(following.next(), Some(Event::Spindle { rpm, .. }) if *rpm > 0.)
            && matches!(following.next(), Some(Event::Coolant { .. }))
    }

    fn tool_change(
        &mut self,
        tool: &str,
        number: u32,
        length_register: u32,
        position: Vec3,
    ) -> Result<(), String> {
        if self.source_offset.is_none() || !finite_pose(position) {
            return Err("tool change needs a work offset and valid post-change pose".into());
        }
        if number == 0 || self.machine.max_tool_number.is_some_and(|max| number > max) {
            return Err(format!(
                "tool number {number} is outside the machine's limits"
            ));
        }
        if length_register == 0
            || self
                .machine
                .max_length_register
                .is_some_and(|max| length_register > max)
        {
            return Err(format!(
                "length register {length_register} is outside the machine's limits"
            ));
        }
        let assignment = (tool.to_owned(), number, length_register);
        let same_assignment = self.active_tool.as_ref() == Some(&assignment);
        let same_pose = distance(self.position, position) <= self.machine.tolerance_mm;
        if same_assignment && same_pose {
            return Ok(());
        }
        if self.spindle.is_some() || self.coolant != PostCoolant::Off {
            return Err("turn off the spindle and coolant before a tool change".into());
        }
        self.check_clearance(position)?;
        if let Some(comment) = self
            .options
            .tool_comments
            .get(&number)
            .or_else(|| self.tool_comments.get(&number))
        {
            self.comment(comment);
        }
        match self.options.tool_change_policy {
            ToolChangePolicy::Machine => {
                if !self.machine.tool_changes {
                    return Err("the machine profile disallows M6 tool changes".into());
                }
                let retract_line = if self.options.g28 {
                    self.block("G91 G28 Z0");
                    let line = self.lines.len();
                    self.block("G90");
                    Some(line)
                } else {
                    None
                };
                self.block(format!("T{number}"));
                self.block("M6");
                self.tool_changes.push(ToolChangeLine {
                    line: self.lines.len(),
                    before_motion: self.motion_lines.len(),
                    number,
                    retract_line,
                });
                self.position = position;
            }
            ToolChangePolicy::Preloaded => {
                if self.active_tool.is_some() || !same_pose {
                    return Err(
                        "preloaded policy needs one tool and a stationary initial tool setup"
                            .into(),
                    );
                }
            }
        }
        self.block(format!("G43 H{length_register}"));
        self.tool_assignments.push(crate::PostedToolAssignment {
            number,
            length_register,
            before_motion: self.motion_lines.len(),
            changes_tool: self.options.tool_change_policy == ToolChangePolicy::Machine,
        });
        self.active_tool = Some(assignment);
        Ok(())
    }

    fn spindle(&mut self, rpm: f64, direction: SpindleDirection) -> Result<(), String> {
        if !rpm.is_finite() || rpm < 0. {
            return Err("spindle speed must be finite and nonnegative".into());
        }
        if rpm == 0. {
            if self.spindle.take().is_some() {
                self.block("M5");
            }
            return Ok(());
        }
        let word = self.precision.spindle_word(rpm)?;
        let written = parse_word(&word)?;
        match self.spindle {
            Some((_, previous, active_direction)) if active_direction == direction => {
                if previous != written {
                    self.block(word);
                }
            }
            _ => {
                let code = if direction == SpindleDirection::Cw {
                    "M3"
                } else {
                    "M4"
                };
                self.block(format!("{code} {word}"));
            }
        }
        self.spindle = Some((rpm, written, direction));
        Ok(())
    }

    fn coolant(&mut self, mode: PostCoolant) -> Result<(), String> {
        if self.coolant == mode {
            return Ok(());
        }
        match self.coolant {
            PostCoolant::Flood | PostCoolant::Mist => self.block("M9"),
            PostCoolant::Air => self.air(false)?,
            PostCoolant::Off => {}
        }
        match mode {
            PostCoolant::Flood if self.machine.flood => self.block("M8"),
            PostCoolant::Mist if self.machine.mist => self.block("M7"),
            PostCoolant::Air => self.air(true)?,
            PostCoolant::Off => {}
            _ => {
                return Err("requested coolant mode is unsupported by the selected machine".into());
            }
        }
        self.coolant = mode;
        self.coolant_transitions.push((self.lines.len(), mode));
        Ok(())
    }

    fn air(&mut self, on: bool) -> Result<(), String> {
        match self
            .air_control
            .ok_or("air coolant needs a configured output")?
        {
            AirControl::DigitalOutput(pin) => {
                let code = if on { "M64" } else { "M65" };
                self.block(format!("{code} P{pin}"));
            }
            AirControl::MistRelay => self.block(if on { "M7" } else { "M9" }),
        }
        Ok(())
    }

    fn checked_motion_bounds(
        &self,
        motion: &Motion,
        position: Vec3,
        previous_bounds: Option<Bounds3>,
    ) -> Result<Bounds3, String> {
        if self.source_offset.is_none()
            || self.active_tool.as_ref().map(|(tool, _, _)| tool) != Some(&motion.tool)
        {
            return Err("motion needs the declared work offset and tool active".into());
        }
        if !motion.kind.is_rapid() && self.spindle.is_none() {
            return Err("cutting motion requires a running spindle".into());
        }
        motion.validate_feed(Some(self.machine.max_feed_mm_min))?;
        let start = motion.curve.start();
        if distance(start, position) > self.machine.tolerance_mm {
            return Err(format!(
                "posted position {position:?} differs from planned motion start {start:?}",
            ));
        }
        let bounds = motion.curve.prepare(GEOMETRY_TOLERANCE)?.bounds();
        let combined = previous_bounds.map_or(bounds, |old| Bounds3 {
            min: std::array::from_fn(|axis| old.min[axis].min(bounds.min[axis])),
            max: std::array::from_fn(|axis| old.max[axis].max(bounds.max[axis])),
        });
        if let Some(travel) = self.machine.travel_mm {
            for (axis, limit) in travel.into_iter().enumerate() {
                if combined.max[axis] - combined.min[axis] > limit {
                    return Err(format!(
                        "nominal toolpath span on {} exceeds declared axis travel {limit} mm",
                        ["X", "Y", "Z"][axis],
                    ));
                }
            }
        }

        Ok(combined)
    }

    fn motion(&mut self, motion: &Motion) -> Result<(), String> {
        if matches!(
            motion.kind,
            MoveKind::Tap | MoveKind::Thread | MoveKind::Shift
        ) {
            return Err(format!("unsupported motion kind {:?}", motion.kind));
        }
        let combined = self.checked_motion_bounds(motion, self.position, self.motion_bounds)?;
        let previous_blocks = self.readback_blocks;
        let previous_position = self.position;
        let stationary = match &motion.curve {
            Curve::Line { start, end } => {
                self.line(motion, *start, *end)?;
                self.position == previous_position
            }
            Curve::Arc {
                plane, sweep_rad, ..
            }
            | Curve::Helix {
                plane, sweep_rad, ..
            } => {
                let helix = matches!(motion.curve, Curve::Helix { .. });
                let name = match plane {
                    Plane::Xy => "xy",
                    Plane::Xz => "xz",
                    Plane::Yz => "yz",
                };
                let accepted = self.machine.arcs
                    && (!helix || self.machine.helices)
                    && (self.machine.planes.is_empty()
                        || self.machine.planes.iter().any(|p| p == name))
                    && self
                        .machine
                        .max_sweep_rad
                        .is_none_or(|max| sweep_rad.abs() <= max);
                if !accepted || self.arc(motion, *plane, *sweep_rad, helix).is_err() {
                    let stationary = self.lowered(motion)?;
                    self.linearized_arcs += 1;
                    stationary
                } else {
                    false
                }
            }
        };
        self.motion_bounds = Some(combined);
        let blocks = (self.readback_blocks - previous_blocks) as usize;
        self.motion_lines.push(MotionLines {
            first: self.lines.len() - blocks + 1,
            last: self.lines.len(),
            stationary,
        });
        self.motions += 1;
        Ok(())
    }

    /// Decode the actual numbered motion block independently of the formatter.
    fn decode(&self, block: &str, plane: Plane, feed: Option<f64>) -> Result<Curve, String> {
        let decoded = self
            .decoder
            .decode(
                block,
                self.position,
                Some(self.precision.coordinate.unit),
                Some(plane),
            )?
            .ok_or("motion block could not be decoded")?;
        if decoded.rapid != feed.is_none() {
            return Err("posted block changed rapid/feed semantics".into());
        }
        let expected = feed
            .map(|planned| self.precision.feed_mm_min(planned, None))
            .transpose()?;
        if decoded.feed != expected {
            return Err("posted feed differs from the rounded planned feed".into());
        }
        Ok(decoded.curve)
    }

    fn line(&mut self, motion: &Motion, start: Vec3, end: Vec3) -> Result<(), String> {
        // Omit XY on a vertical move when the controller is already close
        // enough. Rounded arc endpoints can differ by a word; resending XY
        // would introduce a small sideways step.
        let vertical = start[..2] == end[..2]
            && distance(self.position, [end[0], end[1], self.position[2]])
                <= self.machine.tolerance_mm / 2.;
        self.write_line(end, motion.feed_mm_min, vertical, self.machine.tolerance_mm)?;
        if motion.kind.is_rapid() && motion.feed_mm_min.is_some() {
            self.fed_clearance_lines.push(self.lines.len());
        }
        Ok(())
    }

    fn write_line(
        &mut self,
        end: Vec3,
        feed: Option<f64>,
        vertical: bool,
        tolerance: f64,
    ) -> Result<(), String> {
        let (mut addresses, mut values) = if vertical {
            (String::from("Z"), vec![end[2]])
        } else {
            (String::from("XYZ"), end.to_vec())
        };
        let code = if let Some(feed) = feed {
            addresses.push('F');
            values.push(feed);
            "G1"
        } else {
            "G0"
        };
        let block = self.numbered(&format!(
            "{code} {}",
            self.words(&addresses, &values)?.join(" ")
        ));
        let curve = self.decode(&block, self.plane, feed)?;
        let reached = curve.end();
        if distance(reached, end) > tolerance {
            return Err(format!("posted block ends at {reached:?}, planned {end:?}"));
        }
        self.position = reached;
        self.lines.push(block);
        self.readback_blocks += 1;
        Ok(())
    }

    fn arc(
        &mut self,
        motion: &Motion,
        plane: Plane,
        sweep: f64,
        helix: bool,
    ) -> Result<(), String> {
        let (end, offsets) = circular_words(
            &motion.curve,
            self.position,
            self.precision.coordinate.unit,
            self.precision.coordinate.decimals,
            GEOMETRY_TOLERANCE,
            self.machine.tolerance_mm,
            RADIUS_TOLERANCE,
            self.machine.max_sweep_rad.unwrap_or(std::f64::consts::TAU),
        )?;
        let plane_code = match plane {
            Plane::Xy => "G17",
            Plane::Xz => "G18",
            Plane::Yz => "G19",
        };
        let [u, v, axis] = plane.axes();
        let code = if sweep > 0. { "G3" } else { "G2" };
        let (mut addresses, mut values) = (String::new(), vec![]);
        for (i, letter) in ['X', 'Y', 'Z'].into_iter().enumerate() {
            if helix || i != axis {
                addresses.push(letter);
                values.push(end[i]);
            }
        }
        for k in [u, v] {
            addresses.push(['I', 'J', 'K'][k]);
            values.push(offsets[k]);
        }
        let feed = motion.feed_mm_min.ok_or("arc requires a feed")?;
        addresses.push('F');
        values.push(feed);
        let words = format!("{code} {}", self.words(&addresses, &values)?.join(" "));

        // Roll back a plane change if readback rejects this arc and we lower it.
        let previous = self.lines.len();
        if self.plane != plane {
            self.block(plane_code);
        }
        let block = self.numbered(&words);
        let decoded = self.decode(&block, plane, Some(feed)).and_then(|curve| {
            check_arc(&motion.curve, &curve, self.machine.tolerance_mm)?;
            Ok(curve)
        });
        if decoded.is_err() {
            self.lines.truncate(previous);
        }
        self.position = decoded?.end();
        self.plane = plane;
        self.lines.push(block);
        self.readback_blocks += 1;
        Ok(())
    }

    fn lowered(&mut self, motion: &Motion) -> Result<bool, String> {
        let prepared = motion.curve.prepare(GEOMETRY_TOLERANCE)?;
        let (center, sweep, plane) = arc_parameters(&motion.curve)?;
        let [u, v, _] = plane.axes();
        let start = motion.curve.start();
        let end = motion.curve.end();
        let radius = (start[u] - center[u]).hypot(start[v] - center[v]);
        let end_angle = (start[v] - center[v]).atan2(start[u] - center[u]) + sweep;
        let (sin, cos) = end_angle.sin_cos();
        let endpoint_gap =
            (center[u] + radius * cos - end[u]).hypot(center[v] + radius * sin - end[v]);
        // Split the error budget between chord sagitta and XYZ output rounding.
        let chord = CHORD_TOLERANCE.min(self.machine.tolerance_mm / 2.);
        let rounding = self.machine.tolerance_mm - chord - endpoint_gap;
        let step = 4. * (chord / (2. * radius)).min(0.5).sqrt().asin();
        let count = (sweep.abs() / step).ceil().max(1.);
        if count > 100_000. || rounding <= 0. || distance(start, self.position) > rounding {
            return Err("arc cannot be linearized within the post's geometric tolerance".into());
        }
        let posted_start = self.position;
        let mut stationary = true;
        for index in 1..=count as u32 {
            let end = prepared.position(f64::from(index) / count)?;
            self.write_line(end, motion.feed_mm_min, false, rounding)?;
            stationary &= self.position == posted_start;
        }
        Ok(stationary)
    }

    fn finish(mut self, program: &Program) -> Result<PostedProgram, String> {
        let bounds = self.motion_bounds.ok_or("program has no motion to post")?;
        self.check_clearance(self.position)?;
        if self.spindle.is_some() {
            self.block("M5");
        }
        self.coolant(PostCoolant::Off)?;
        self.block("G49");
        self.block("M2");

        let mut warnings = vec![
            "Verify the physical work offset, tool table, tool change route and starting pose at the controller."
                .into(),
        ];
        if self.options.tool_change_policy == ToolChangePolicy::Preloaded {
            warnings.push(
                "Install the specified cutter and select its tool before running this program."
                    .into(),
            );
        }
        if self
            .tool_changes
            .iter()
            .any(|change| change.retract_line.is_some())
        {
            warnings.push(
                "Verify the stored LinuxCNC G28 Z position and clearance route before using the tool-change retract."
                    .into(),
            );
        }
        if self.rigid_taps > 0 {
            warnings.push(
                "G33.1 requires configured spindle synchronization and clearance for spindle reversal overtravel."
                    .into(),
            );
        }
        if self.floating_taps > 0 {
            warnings.push(
                "G84 programs feed as spindle RPM times pitch. Use a floating or tension-compression tapping holder on a controller that supports this cycle."
                    .into(),
            );
        }
        match self.air_control {
            Some(AirControl::DigitalOutput(pin)) => {
                warnings.push(format!(
                    "Air expects LinuxCNC digital output P{pin} wired in HAL."
                ));
            }
            Some(AirControl::MistRelay) => {
                warnings.push("Air expects the M7 mist output wired for air in HAL.".into());
            }
            None => {}
        }
        let text = self.lines.join("\n") + "\n";
        let verified_segments = self.verify_output(&text, program)?;
        let checks = PostChecks {
            motions: self.motions,
            readback_blocks: self.readback_blocks,
            verified_segments,
            linearized_arcs: self.linearized_arcs,
            tolerance_mm: self.machine.tolerance_mm,
            nominal_span_mm: std::array::from_fn(|axis| bounds.max[axis] - bounds.min[axis]),
        };
        Ok(PostedProgram {
            text,
            warnings,
            checks,
            motion_lines: self.motion_lines,
            operation_lines: self.operation_lines,
            tool_changes: self.tool_changes,
            tool_assignments: self.tool_assignments,
        })
    }
}

fn parse_word(word: &str) -> Result<f64, String> {
    word[1..]
        .parse()
        .map_err(|_| format!("invalid value in {word}"))
}

fn arc_parameters(curve: &Curve) -> Result<(Vec3, f64, Plane), String> {
    match *curve {
        Curve::Arc {
            center,
            sweep_rad,
            plane,
            ..
        }
        | Curve::Helix {
            center,
            sweep_rad,
            plane,
            ..
        } => Ok((center, sweep_rad, plane)),
        Curve::Line { .. } => Err("arc decoded as straight motion".into()),
    }
}

fn check_arc(source: &Curve, decoded: &Curve, tolerance: f64) -> Result<(), String> {
    let (source_center, sweep, plane) = arc_parameters(source)?;
    let (posted_center, posted_sweep, posted_plane) = arc_parameters(decoded)?;
    let full_turn = |angle: f64| angle.abs() == std::f64::consts::TAU;
    if plane != posted_plane
        || sweep.signum() != posted_sweep.signum()
        || full_turn(sweep) != full_turn(posted_sweep)
    {
        return Err("posted arc changed plane, direction or winding".into());
    }
    let [u, v, axis] = plane.axes();
    let start = source.start();
    let end = source.end();
    let posted_start = decoded.start();
    let posted_end = decoded.end();
    let radius = |point: Vec3, center: Vec3| (point[u] - center[u]).hypot(point[v] - center[v]);
    let vector_delta = ((start[u] - source_center[u]) - (posted_start[u] - posted_center[u]))
        .hypot((start[v] - source_center[v]) - (posted_start[v] - posted_center[v]));
    let posted_radius = radius(posted_start, posted_center);
    let posted_end_radius = radius(posted_end, posted_center);
    if posted_radius.min(posted_end_radius) < MIN_ARC_RADIUS_MM {
        return Err("formatted IJK radius is below the LinuxCNC minimum".into());
    }
    let spiral = (posted_radius - posted_end_radius).abs();
    let sweep_delta = posted_radius * (sweep - posted_sweep).abs();
    // The centre shift cancels at the start. This bound covers every fraction
    // of the rotation as well as the radius mismatch permitted by LinuxCNC.
    let planar = (start[u] - posted_start[u]).hypot(start[v] - posted_start[v])
        + 2. * (sweep.abs().min(std::f64::consts::PI) / 2.).sin() * vector_delta
        + spiral
        + sweep_delta;
    let axial = (start[axis] - posted_start[axis])
        .abs()
        .max((end[axis] - posted_end[axis]).abs());
    if planar.hypot(axial).max(distance(end, posted_end)) > tolerance {
        return Err("posted arc departs from planned geometry".into());
    }
    Ok(())
}
