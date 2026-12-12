//! Which of the feeds calculator's messages the workbench shows as warnings.
//!
//! The calculator's notes say how a number was worked out or give general
//! advice ("use air blast", "the bore feed accounts for its orbit"); those
//! are not problems and the workbench does not show them. Beside them it
//! types each condition the user can act on as a `chipwise_feeds::Cause`,
//! with its code and numbers. A calculation is read by those, never by its
//! words. Its messages are shown only when the calculation failed (they are
//! then why the toolpath has no feeds), or as the causes whose code is an
//! entry of `calculator-warnings.allow.json`, each a real problem the user
//! can act on, with its reason. The ratchet `tests/calculator_warnings.rs`
//! keeps that list short. The spindle's causes are the machine's, said once
//! per tool by the job, never on a toolpath.

use std::sync::OnceLock;

use chipwise_feeds::{Cause, CauseCode};
use serde::Deserialize;
use serde_json::Value;

/// One calculator cause that is a real problem, and why it is one.
#[derive(Debug, Deserialize)]
pub(crate) struct Problem {
    pub(crate) code: CauseCode,
    /// Read by the ratchet, which requires one for every entry.
    #[allow(dead_code)]
    pub(crate) reason: String,
}

/// The calculator causes that are real problems.
pub(crate) fn problems() -> &'static [Problem] {
    static PROBLEMS: OnceLock<Vec<Problem>> = OnceLock::new();
    PROBLEMS.get_or_init(|| {
        serde_json::from_str(include_str!("calculator-warnings.allow.json"))
            .expect("calculator warning allowlist")
    })
}

/// Whether a cause of a calculation that succeeded is a real problem.
pub(crate) fn is_problem(code: CauseCode) -> bool {
    problems().iter().any(|problem| problem.code == code)
}

/// Whether a cause is the spindle's: the machine's, not the toolpath's.
pub(crate) fn spindle(code: CauseCode) -> bool {
    match code {
        CauseCode::SpindleTopSpeed | CauseCode::SpindleSlowed => true,
        CauseCode::ThinChip | CauseCode::Deflection => false,
    }
}

/// The typed causes a calculation, or one of its regions, carries.
pub(crate) fn causes(calculated: &Value) -> Vec<Cause> {
    serde_json::from_value(calculated["causes"].clone()).unwrap_or_default()
}

/// What a toolpath shows of a calculation: every message of one that gave
/// no feeds, otherwise only the causes that are real problems. Neither
/// includes the spindle's causes.
pub(crate) fn warnings<'a>(
    notes: impl IntoIterator<Item = &'a str>,
    causes: &'a [Cause],
    declined: bool,
) -> Vec<&'a str> {
    notes
        .into_iter()
        .filter(|_| declined)
        .chain(
            causes
                .iter()
                .filter(|cause| !spindle(cause.code) && (declined || is_problem(cause.code)))
                .map(|cause| cause.text.as_str()),
        )
        .collect()
}

/// Whether the calculation gave no feeds at all, so its messages say why.
pub(crate) fn declined(calculated: &Value) -> bool {
    !calculated["feed_mm_min"].is_number() && !calculated["spindle_rpm"].is_number()
}
