use crate::{Operation, SetupProgram, problems::problem};
use camlib::motion::Event;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashSet};

pub(crate) fn warnings(
    capacity: u32,
    programs: &[SetupProgram],
    operations: &[Operation],
    user_tools: &[Value],
) -> Vec<(String, Value)> {
    let assignments = |program: &SetupProgram| {
        program
            .program
            .events
            .iter()
            .filter_map(|event| match event {
                Event::ToolChange { tool, number, .. } => Some((tool.clone(), *number)),
                _ => None,
            })
            .collect::<BTreeMap<_, _>>()
    };
    let used = programs
        .iter()
        .flat_map(assignments)
        .collect::<BTreeMap<_, _>>();
    let occupied = used
        .values()
        .copied()
        .map(u64::from)
        .chain(user_tools.iter().filter_map(|tool| {
            tool["number"]
                .as_u64()
                .or_else(|| tool["tool_number"].as_u64())
        }))
        .collect::<BTreeSet<_>>();
    let suggested = used
        .iter()
        .filter(|(_, number)| **number > capacity)
        .map(|(tool, _)| tool)
        .zip((1..=capacity).filter(|slot| !occupied.contains(&u64::from(*slot))))
        .collect::<BTreeMap<_, _>>();
    let mut warnings = Vec::new();
    for program in programs {
        let assignments = assignments(program);
        let mut reported = HashSet::new();
        for op in operations.iter().filter(|op| op.setup == program.setup) {
            for id in &op.tool_ids {
                let Some(&number) = assignments.get(id).filter(|number| **number > capacity) else {
                    continue;
                };
                if !reported.insert(id) {
                    continue;
                }
                let slot = suggested.get(id).copied();
                let label = slot.map_or_else(
                    || format!("Free a changer slot in T1–T{capacity}, then renumber {id}"),
                    |slot| format!("Renumber {id} to T{slot} in the tool library and load it in slot {slot}"),
                );
                let mut warning = problem(
                    "tool_changer_capacity",
                    &op.id,
                    None,
                    None,
                    None,
                    &format!(
                        "T{number} is outside this machine’s {capacity}-slot tool changer. {label}."
                    ),
                );
                warning["severity"] = json!("warning");
                warning["with"] = json!("tool changer");
                warning["fix"] = json!({"label":label, "toolId":id, "number":slot});
                warnings.push((program.setup.clone(), warning));
            }
        }
    }
    warnings
}
