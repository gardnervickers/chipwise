//! Shared verification finding presentation rules.
pub use crate::problems::{can_accept, record_ids, stock_region_message, stock_review};
use serde_json::Value;

/// Describe residual stock associated with an interrupted cutting path.
pub fn fixture_leftover_message(fixture: &str) -> String {
    format!("Material left around fixture '{fixture}' where cutting was trimmed.")
}

/// Count outstanding stock regions with the same unit as the problem list.
pub fn leftover_count<'a>(problems: impl IntoIterator<Item = &'a Value>) -> usize {
    problems
        .into_iter()
        .filter(|issue| issue["kind"] == "left" && issue["accepted"] != true)
        .count()
}
