//! Establish where program motion resumes after the controller-managed
//! change. Nothing in the NC describes the route through G28/M6 or the
//! travel from that unknown pose to the programmed entry coordinates.

use crate::post::Lowering;
use chipwise_gcode::contract::MachineConfig;
use chipwise_kinematics::{Kinematics, Point, TcpMove, add, dot};

/// The post writes these as separate absolute metric blocks. Read only
/// that form. A lateral move before establishing Z is not an entry.
fn positioned(blocks: &[&str], floor: f64) -> Option<Point> {
    let start = blocks.iter().position(|block| block.starts_with("G0 "))?;
    let z = blocks[start].strip_prefix("G0 Z")?.parse::<f64>().ok()?;
    let (x, y) = blocks
        .get(start + 1)?
        .strip_prefix("G0 X")?
        .split_once(" Y")?;
    let point = [x.parse().ok()?, y.parse().ok()?, z];
    (point.into_iter().all(f64::is_finite) && z + 1e-8 >= floor).then_some(point)
}

fn precision(lowering: &Lowering) -> Result<usize, String> {
    let output = &lowering.setup().lowering;
    let decimals = lowering
        .certified()
        .linear_decimals
        .or_else(|| {
            output
                .machine
                .machine()
                .additional_fields
                .get("decimals")?
                .as_u64()?
                .try_into()
                .ok()
        })
        .unwrap_or(lowering.dialect()?.descriptor().linear_decimals);
    if decimals > 9 {
        return Err("Unsupported tool change position precision".into());
    }
    Ok(decimals)
}

fn rounded(value: f64, decimals: usize) -> Result<f64, String> {
    format!("{value:.decimals$}")
        .parse()
        .map_err(|_| "Invalid entry coordinate".into())
}

/// A job with explicit startup joints, head kinematics, or a collision
/// preview may have no programmed Z and XY entry. Reconstruct the nominal
/// command from the setup and the first lowered tip at controller precision.
fn nominal(
    lowering: &Lowering,
    machine: &dyn Kinematics,
    first: &TcpMove,
    gauge: f64,
    decimals: usize,
) -> Result<Point, String> {
    let output = &lowering.setup().lowering;
    let frame = output.setup().work_from_part;
    let [x, y, z, ..] = first.from;
    let mut tip = [0.; 3];
    for (i, v) in tip.iter_mut().enumerate() {
        let [a, b, c, d] = std::array::from_fn(|j| frame[4 * i + j]);
        let work = dot([a, b, c], [x, y, z]) + d;
        *v = rounded(work, decimals)?;
    }
    let [x, y, z, ..] = machine.joints_for_tip(tip, first.from, gauge);
    Ok([x, y, z])
}

/// Bind each physical T/M6 to the tool required by the job. Only the
/// configured incremental Z retract immediately preceding a tool change
/// belongs to the unmodelled controller route.
pub(super) fn configure(
    lowering: &Lowering,
    source: &[&str],
    machine: &dyn Kinematics,
    config: &mut MachineConfig,
) -> Result<Vec<usize>, String> {
    let resolved = lowering.setup();
    let output = &resolved.lowering;
    let options = output.options();
    let decimals = precision(lowering)?;
    // Controller coordinates lie on a decimal grid. Ordinary XYZ entries
    // use the nearest representable setup plane. A table or a certified
    // lateral rapid has a hard lower bound, even after rounding.
    let entry = options
        .xyz_entry_clearance_z
        .map(|z| rounded(z, decimals))
        .transpose()?;
    let rotary = !machine.rotary().is_empty();
    let mut turns = Vec::new();
    let mut previous = None;
    let mut changes = output.lowered.items.iter().filter_map(|item| {
        if matches!(
            item,
            chipwise_kinematics::LoweredItem::Event(
                chipwise_toolpath::MachineEvent::ToolChange { .. }
            )
        ) {
            // A commanded reload of the same tool still loses position.
            previous = None;
        }
        let first = super::item_moves(item).first()?;
        (previous.replace(first.tool) != Some(first.tool)).then_some(first)
    });
    let mut blocks = source
        .iter()
        .enumerate()
        .filter_map(|(i, block)| {
            let number = block
                .strip_prefix('T')?
                .strip_suffix(" M6")?
                .parse::<u32>()
                .ok()?;
            Some((i, number))
        })
        .peekable();
    while let Some((i, number)) = blocks.next() {
        let line = i + 1;
        let first = changes
            .next()
            .ok_or_else(|| format!("Unexpected tool change on line {line}"))?;
        let id = &output.lowered.tools[first.tool].id.0;
        let assignment = &resolved.assignments[id];
        if number != assignment.number {
            return Err(format!(
                "Expected tool {} on line {line}",
                assignment.number
            ));
        }
        if lowering.certified().g28 {
            if i < 2 || source[i - 2..i] != ["G91 G28 Z0", "G90"] {
                return Err(format!("Expected G28 Z retract before line {line}"));
            }
            config.tool_change_retract_lines.insert(line - 2);
        }
        if rotary {
            if !source
                .get(line)
                .is_some_and(|block| rotary_rapid(block, false))
            {
                return Err(format!("Expected rotary positioning after line {line}"));
            }
            turns.push(line + 1);
        }
        let after_turn = line + usize::from(rotary);
        let end = blocks.peek().map_or(source.len(), |(i, _)| *i);
        let resume = source
            .get(after_turn..end)
            .ok_or("Missing tool-change positioning")?;
        let gauge = config
            .tools
            .get(&number)
            .ok_or("Missing setup tool record")?
            .length_mm;
        let mut offset = output.setup().work_offset.unwrap_or_default();
        let floor = options
            .table_clearance_z
            .or_else(|| {
                options
                    .xyz_rapid_clearance_by_op
                    .get(&output.lowered.ops[first.op].0)
                    .copied()
            })
            .or(entry);
        let position = if let Some(floor) = floor {
            offset[2] += gauge;
            let expected_length = format!("G43 H{}", assignment.length_register);
            if resume.first().copied() != Some(expected_length.as_str()) {
                return Err(format!("Missing length compensation after line {line}"));
            }
            positioned(resume, floor)
                .ok_or_else(|| format!("Expected Z clearance then XY after line {line}"))?
        } else {
            if config.tcp.is_none() {
                offset[2] += gauge;
            }
            nominal(lowering, machine, first, gauge, decimals)?
        };
        config
            .tool_change_xyz_by_line
            .insert(line, add(position, offset));
    }
    if changes.next().is_some() {
        return Err("Missing tool change in posted program".into());
    }
    if options.table_clearance_z.is_some() {
        // The shutdown turn has no following operation. Replay the turn
        // itself, but exclude it from the correspondence to lowered moves.
        let (i, _) = source
            .iter()
            .enumerate()
            .rfind(|(_, block)| block.starts_with("G0 "))
            .filter(|(i, block)| rotary_rapid(block, true) && source[..*i].contains(&"M5 M9"))
            .ok_or("Missing table return to zero after spindle shutdown")?;
        turns.push(i + 1);
    }
    Ok(turns)
}

fn rotary_rapid(block: &str, zero: bool) -> bool {
    block.strip_prefix("G0 ").is_some_and(|words| {
        !words.is_empty()
            && words.split(' ').all(|word| {
                word.strip_prefix(['A', 'B', 'C'])
                    .and_then(|value| value.parse::<f64>().ok())
                    .is_some_and(|value| value.is_finite() && (!zero || value == 0.))
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_pure_rotary_rapid_can_be_a_table_park() {
        assert!(rotary_rapid("G0 C0 A0", true));
        assert!(rotary_rapid("G0 A-12.5", false));
        assert!(!rotary_rapid("G0 A-12.5", true));
        assert!(!rotary_rapid("G0 A0 X3", false));
        assert!(!rotary_rapid("G1 B0", true));
    }

    #[test]
    fn entry_requires_z_before_xy_and_respects_the_setup_floor() {
        let z = "G0 Z12.25";
        let xy = "G0 X-2 Y3.5";
        assert_eq!(
            positioned(&["G43 H1", "S6000 M3", z, xy], 12.25),
            Some([-2., 3.5, 12.25])
        );
        assert_eq!(positioned(&[xy, z, xy], 12.), None);
        assert_eq!(positioned(&[z, xy], 13.), None);
        assert_eq!(positioned(&["G0 Z12 X0", xy], 12.), None);
    }
}
