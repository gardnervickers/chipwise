//! Setup-sheet facts from LinuxCNC readback of a posted file.

use std::{
    collections::BTreeSet,
    ops::Bound::{Excluded, Included},
};

use chipwise_gcode::{
    contract::{EventKind, Severity},
    linuxcnc::{source_lines, TracedProgram},
};

pub struct ProgramFacts {
    pub approach_z_mm: Option<f64>,
    pub tool_numbers: BTreeSet<u32>,
    // One-based source lines. Section bounds come from the checked post.
    bottoms: Vec<Option<f64>>,
    operations: Vec<OperationBlock>,
}

struct OperationBlock {
    header: usize,
    end: usize,
    highest_rapid_z_mm: Option<f64>,
}

impl ProgramFacts {
    pub fn bottom_z_mm(&self, start: usize, end: usize) -> Option<f64> {
        self.bottoms
            .get(start..=end)?
            .iter()
            .flatten()
            .copied()
            .reduce(f64::min)
    }

    pub fn highest_rapid_z_mm(&self, start: usize, end: usize) -> Option<f64> {
        let index = self.operations.partition_point(|op| op.header <= start);
        let block = self.operations.get(index.checked_sub(1)?)?;
        (start <= end && end <= block.end)
            .then_some(block.highest_rapid_z_mm)
            .flatten()
    }
}

fn op_header(line: &str) -> bool {
    line.trim()
        .strip_prefix("(OP ")
        .and_then(|comment| comment.strip_suffix(')'))
        .and_then(|comment| comment.split_once(':'))
        .is_some_and(|(number, _)| number.parse::<usize>().is_ok())
}

fn record_max(highest: &mut Option<f64>, z: f64) {
    *highest = Some(highest.map_or(z, |previous| previous.max(z)));
}

/// Extract per-file and per-operation facts. Home and machine-coordinate
/// motion do not contribute to the work-coordinate heights.
pub fn extract_program_facts(text: &str, readback: &TracedProgram) -> ProgramFacts {
    let TracedProgram { program, trace } = readback;
    let line_count = source_lines(text).count();
    let decoded_end = program
        .diagnostics
        .iter()
        .find(|finding| finding.severity == Severity::Error)
        .map_or(line_count, |finding| {
            finding.line.unwrap_or(0).saturating_sub(1).min(line_count)
        });
    let mut headers = source_lines(text)
        .enumerate()
        .filter_map(|(index, line)| op_header(line).then_some(index + 1))
        .peekable();
    let mut operations = Vec::new();
    while let Some(header) = headers.next() {
        let end = headers.peek().map_or(line_count, |next| next - 1);
        if end <= decoded_end {
            operations.push(OperationBlock {
                header,
                end,
                highest_rapid_z_mm: None,
            });
        }
    }
    let mut bottoms = vec![None; decoded_end + 1];
    let mut controller_lines = trace.machine_motion_lines.clone();
    controller_lines.extend(
        program
            .events
            .iter()
            .filter(|event| event.kind == EventKind::ToolChange)
            .map(|event| event.line),
    );
    let mut last_work_line = 0;
    for segment in &program.segments {
        if segment.line > decoded_end
            || segment.is_dwell()
            || trace.machine_motion_lines.contains(&segment.line)
        {
            continue;
        }
        // A positioning rapid from a controller-managed pose contributes its
        // commanded destination, since the incoming Z can depend on the machine.
        let rapid = segment.is_rapid();
        let entering_work = last_work_line == 0
            || controller_lines
                .range((Excluded(last_work_line), Included(segment.line)))
                .next()
                .is_some();
        let (min_z, max_z) = if rapid && entering_work {
            let z = segment.end_work[2];
            (z, z)
        } else {
            segment.work_z_range()
        };
        last_work_line = segment.line;
        let bottom = &mut bottoms[segment.line];
        *bottom = Some(bottom.map_or(min_z, |previous: f64| previous.min(min_z)));
        if rapid {
            record_rapid(&mut operations, segment.line, max_z);
        }
    }
    let mut approach_z_mm = None;
    let mut xy_rapids = trace.xy_rapids.iter().copied().peekable();
    for change in program
        .events
        .iter()
        .filter(|event| event.kind == EventKind::ToolChange)
    {
        while xy_rapids
            .next_if(|&(line, _)| line <= change.line)
            .is_some()
        {}
        if let Some(&(line, z)) = xy_rapids.peek().filter(|&&(line, _)| line <= decoded_end) {
            approach_z_mm.get_or_insert(z);
            // The entry traverse can be a zero-length command in readback.
            record_rapid(&mut operations, line, z);
        }
    }
    ProgramFacts {
        approach_z_mm,
        tool_numbers: trace.tool_words.clone(),
        bottoms,
        operations,
    }
}

fn record_rapid(operations: &mut [OperationBlock], line: usize, z: f64) {
    let index = operations.partition_point(|op| op.header < line);
    if let Some(block) = index
        .checked_sub(1)
        .and_then(|i| operations.get_mut(i))
        .filter(|block| line <= block.end)
    {
        record_max(&mut block.highest_rapid_z_mm, z);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_gcode::{contract::MachineConfig, linuxcnc::interpret_with_block_trace};

    #[test]
    fn interprets_zero_length_entry_cycle_rapids_and_tool_words() {
        let text = concat!(
            "G21 G90 G17 G54\n",
            "(OP 1: Drill T90)\n",
            "N30t7m6 ; T91\n",
            "G0 Z12\n",
            "X0 Y0\n",
            "G98 G81 X3 Z-5 R16 F100\n",
            "G80\n",
            "G53 G0 Z600\n",
            "(OP 2: Finish)\n",
            "G0 X3 Y0 Z4\n",
            "G1 Z-3\n",
            "G0 Z5\n",
            "T8\n",
            "M30\n",
        );
        let mut config = MachineConfig::default();
        config.work_offsets.insert("G54".into(), [0.0, 0.0, 100.0]);
        config.tool_change_xyz_by_line.insert(3, [0.0, 0.0, 112.0]);
        let readback = interpret_with_block_trace(text, &config);
        let facts = extract_program_facts(text, &readback);
        assert_eq!(facts.tool_numbers, BTreeSet::from([7, 8]));
        assert_eq!(facts.approach_z_mm, Some(12.0));
        assert_eq!(facts.highest_rapid_z_mm(2, 7), Some(16.0));
        assert_eq!(facts.bottom_z_mm(6, 7), Some(-5.0));
        assert_eq!(facts.highest_rapid_z_mm(10, 12), Some(5.0));
        assert_eq!(facts.highest_rapid_z_mm(6, 10), None);
    }

    #[test]
    fn uses_arc_interior_and_both_ends_of_work_rapids() {
        let text = concat!(
            "(OP 1: Profile)\n",
            "G18 G90.1 G0 X23 Z14\n",
            "G3 X17 Z14 I20 K10 F100\n",
            "(OP 2: Traverse)\n",
            "G0 X23 Z12\n",
            "M30\n",
        );
        let readback = interpret_with_block_trace(text, &MachineConfig::default());
        assert!(readback.program.diagnostics.is_empty());
        let facts = extract_program_facts(text, &readback);
        assert_eq!(facts.bottom_z_mm(3, 3), Some(5.0));
        assert_eq!(facts.highest_rapid_z_mm(5, 5), Some(14.0));
    }
}
