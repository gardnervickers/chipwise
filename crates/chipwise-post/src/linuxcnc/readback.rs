use super::{AirControl, Post, PostCoolant, Program, ToolChangePolicy};
use camlib::motion::Event;
use chipwise_gcode::contract::{Coolant, Limits, MachineConfig, Severity, Tolerances};
use std::borrow::Cow;

impl Post<'_> {
    pub(super) fn verify_output(&self, source: &str, program: &Program) -> Result<usize, String> {
        let offset = self
            .options
            .work_offset
            .or(self.source_offset)
            .ok_or("missing setup work offset")?
            .code();
        let tools = program
            .events
            .iter()
            .filter_map(|event| match event {
                Event::ToolChange { number, .. } => Some(*number),
                _ => None,
            })
            .collect::<Vec<_>>();
        let config = self.verifier_machine(program, tools.first().copied());
        let digital_air = match self.air_control {
            Some(AirControl::DigitalOutput(pin)) => Some(pin),
            _ => None,
        };
        let source = verification_source(source, digital_air);
        let limits = Limits {
            rpm_min: Some(self.machine.min_spindle_rpm),
            rpm_max: Some(self.machine.max_spindle_rpm),
            max_feed_mm_min: Some(self.machine.max_feed_mm_min),
            allowed_tools: Some(tools),
            ..Default::default()
        };
        let report =
            chipwise_gcode::verify(&source, &config, &limits, None, &Tolerances::default());
        if let Some(finding) =
            report
                .findings
                .as_deref()
                .unwrap_or_default()
                .iter()
                .find(|finding| {
                    // G1 can also encode a feed-controlled clearance traverse.
                    // Its planned motion carries the clearance classification.
                    finding.severity == Severity::Error
                        && !(finding.code == "cut_with_spindle_off"
                            && finding.line.is_some_and(|line| {
                                self.fed_clearance_lines.binary_search(&line).is_ok()
                            }))
                })
        {
            return Err(match finding.line {
                Some(line) => format!(
                    "G-code verification failed at line {line}. {}",
                    finding.message
                ),
                None => format!("G-code verification failed. {}", finding.message),
            });
        }
        let mut transitions = self.coolant_transitions.iter().peekable();
        let mut mode = PostCoolant::Off;
        for segment in &report.program.segments {
            while let Some(&(_, next)) = transitions.next_if(|(line, _)| *line <= segment.line) {
                mode = next;
            }
            let expected_coolant = Coolant {
                mist: mode == PostCoolant::Mist
                    || (mode == PostCoolant::Air
                        && matches!(self.air_control, Some(AirControl::MistRelay))),
                flood: mode == PostCoolant::Flood,
            };
            if segment.work_offset != offset || segment.coolant != expected_coolant {
                return Err(format!(
                    "Work offset or coolant differs from the post state at line {}",
                    segment.line
                ));
            }
        }
        Ok(report.program.segments.len())
    }

    fn verifier_machine(&self, program: &Program, first_tool: Option<u32>) -> MachineConfig {
        let mut machine = MachineConfig {
            initial_machine_xyz: program.initial_position_mm,
            ..Default::default()
        };
        if self.options.tool_change_policy == ToolChangePolicy::Preloaded {
            machine.initial_tool = first_tool;
            return machine;
        }
        let mut changes = self.tool_changes.iter().peekable();
        let mut motions = 0;
        for event in &program.events {
            match event {
                Event::Motion { .. } => motions += 1,
                Event::ToolChange {
                    number,
                    position_after_mm,
                    ..
                } => {
                    if let Some(change) = changes.next_if(|change| {
                        change.number == *number && change.before_motion == motions
                    }) {
                        machine
                            .tool_change_xyz_by_line
                            .insert(change.line, *position_after_mm);
                        machine
                            .tool_change_retract_lines
                            .extend(change.retract_line);
                    }
                }
                _ => {}
            }
        }
        machine
    }
}

/// Preserve physical line numbers while hiding the post's configured digital
/// air blocks from an interpreter that models coolant relays only.
pub fn verification_source(source: &str, digital_air: Option<u32>) -> Cow<'_, str> {
    let Some(pin) = digital_air else {
        return Cow::Borrowed(source);
    };
    let air_blocks = [format!("M64 P{pin}"), format!("M65 P{pin}")];
    let mut verified = String::with_capacity(source.len());
    for line in source.split_inclusive('\n') {
        let content = line.trim_end_matches('\n');
        let block = content
            .split_once(' ')
            .filter(|(prefix, _)| {
                prefix.strip_prefix('N').is_some_and(|sequence| {
                    !sequence.is_empty() && sequence.bytes().all(|byte| byte.is_ascii_digit())
                })
            })
            .map_or(content, |(_, block)| block);
        if air_blocks.iter().any(|air| air == block) {
            verified.push('\n');
        } else {
            verified.push_str(line);
        }
    }
    Cow::Owned(verified)
}
