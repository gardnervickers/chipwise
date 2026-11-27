use chipwise_gcode::contract::{Limits, MachineConfig, PlannedProgram, Report, Tolerances};
use serde::de::DeserializeOwned;

fn example<T: DeserializeOwned>(name: &str) -> T {
    let opening = format!("<!-- example: {name} -->\n\n```json\n");
    let document = include_str!("../CONTRACT.md");
    let (_, block) = document
        .split_once(&opening)
        .unwrap_or_else(|| panic!("missing {name} example"));
    let (json, _) = block.split_once("\n```").expect("JSON code fence");
    serde_json::from_str(json).unwrap_or_else(|error| panic!("{name}: {error}"))
}

#[test]
fn contract_examples_deserialize() {
    let _: MachineConfig = example("machine");
    let _: Limits = example("limits");
    let _: PlannedProgram = example("planned");
    let _: Tolerances = example("tolerances");
    let _: Report = example("report");
}
