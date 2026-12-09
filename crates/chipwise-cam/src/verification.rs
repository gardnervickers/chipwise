//! Shared verification finding presentation rules.
pub use crate::problems::{can_accept, record_ids, stock_region_message, stock_review};
use serde_json::Value;

/// Describe residual stock associated with an interrupted cutting path.
pub fn fixture_leftover_message(fixture: &str) -> String {
    format!("Material left around fixture '{fixture}' where cutting was trimmed.")
}

/// Count outstanding stock regions with the same unit as the problem list:
/// the places the program leaves the part unfinished. Not counted, though
/// each is still listed: a roughing level's gap (`gapReason`), which the
/// toolpaths after it are there to clear, and the round an inside corner
/// keeps from the cutter's radius (`radiusMm`), which no program can cut
/// sharp.
pub fn leftover_count<'a>(problems: impl IntoIterator<Item = &'a Value>) -> usize {
    problems
        .into_iter()
        .filter(|issue| leaves_part_unfinished(issue) && issue["accepted"] != true)
        .count()
}

/// Whether a stock-left row is a place the program leaves the part
/// unfinished, as [leftover_count] counts them.
pub fn leaves_part_unfinished(issue: &Value) -> bool {
    issue["kind"] == "left" && issue["gapReason"].is_null() && issue["radiusMm"].is_null()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A roughing gap and a corner's round are listed but leave nothing
    /// unfinished; material a fixture kept the cutter off does.
    #[test]
    fn only_what_the_program_leaves_unfinished_is_counted() {
        let rows = [
            json!({"kind":"left","severity":"note","gapReason":"outside_tool_reach","areaMm2":0.25}),
            json!({"kind":"left","severity":"note","radiusMm":5.0,"remainingMm":2.07}),
            json!({"kind":"left","severity":"note","fixture":"clamp-1"}),
            // A piece the holder can't reach, left uncut: no corner radius.
            json!({"kind":"left","severity":"note","wallLeftover":"Wall band 1","radiusMm":null}),
            json!({"kind":"left","severity":"note","fixture":"clamp-2","accepted":true}),
            json!({"kind":"gouge","severity":"error"}),
        ];
        assert_eq!(leftover_count(&rows), 2);
    }
}
