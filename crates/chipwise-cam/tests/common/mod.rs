use chipwise_cam::{Job, cutting::default_library};
use serde_json::json;

/// Fixture cutter for manifold jobs that retain stock on the top deck.
pub fn with_manifold_cutter(mut job: Job) -> Job {
    let library = default_library();
    let mut tool = library["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == "em6")
        .unwrap()
        .clone();
    tool["flute_length"] = json!(24.);
    job.tool_library.tools.push(tool);
    job
}
