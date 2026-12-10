//! Which of the feeds calculator's messages the workbench shows as warnings.
//!
//! The calculator's messages are plain sentences shared with the Fusion
//! add-ins and Python, without a type. Most say how a number was worked out
//! or give general advice ("use air blast", "the bore feed accounts for its
//! orbit"); those are not problems and the workbench does not show them.
//! A message is shown only when the calculation failed (it is then why the
//! toolpath has no feeds) or when it starts with an entry of
//! `calculator-warnings.allow.json`, each a real problem the user can act
//! on, with its reason. The ratchet `tests/calculator_warnings.rs` keeps that
//! list short.

use std::sync::OnceLock;

use serde::Deserialize;
use serde_json::Value;

/// One calculator message that is a real problem, and why it is one.
#[derive(Debug, Deserialize)]
pub(crate) struct Problem {
    pub(crate) prefix: String,
    /// Read by the ratchet, which requires one for every entry.
    #[allow(dead_code)]
    pub(crate) reason: String,
}

/// The calculator messages that are real problems.
pub(crate) fn problems() -> &'static [Problem] {
    static PROBLEMS: OnceLock<Vec<Problem>> = OnceLock::new();
    PROBLEMS.get_or_init(|| {
        serde_json::from_str(include_str!("calculator-warnings.allow.json"))
            .expect("calculator warning allowlist")
    })
}

/// Whether a message from a calculation that succeeded is a real problem.
pub(crate) fn is_problem(note: &str) -> bool {
    problems()
        .iter()
        .any(|problem| note.starts_with(&problem.prefix))
}

/// Whether the calculation gave no feeds at all, so its messages say why.
pub(crate) fn declined(calculated: &Value) -> bool {
    !calculated["feed_mm_min"].is_number() && !calculated["spindle_rpm"].is_number()
}
