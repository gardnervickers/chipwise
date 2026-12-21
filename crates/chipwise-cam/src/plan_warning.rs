//! Plan-wide notes for the operator, each with what it is about. A host
//! groups and locates them from [PlanWarning::code] and
//! [PlanWarning::target], never from the wording; [std::fmt::Display] gives
//! the full line as the planner has always written it.
use serde::{Deserialize, Serialize};
use std::fmt;

/// What a [PlanWarning] is about.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum WarningTarget {
    /// The job as a whole.
    Job,
    /// The operation with this id.
    Operation(String),
    /// The recognized STEP feature with this id. A Specify answer can name
    /// a feature the analysis does not have.
    Feature(String),
}

/// Stable name of a [PlanWarning]: rewording the message never changes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanWarningCode {
    /// No part mesh: hole approaches and through-hole exits were not checked.
    NoMesh,
    /// A tapped-hole answer names no recognized feature.
    TappedSelectionUnmatched,
    /// A tapped-hole answer has no recognized thread size or pitch.
    ThreadSizeUnrecognized,
    /// A tapped-hole answer has a depth that cannot be read.
    ThreadDepthUnreadable,
    /// A STEP-authored thread lacks its size, pitch or usable length.
    ThreadDetailsMissing,
    /// A through hole ends inside the part bounds without a confirmed plain exit.
    ThroughHoleShort,
    /// A thread has no pilot smaller than its major diameter.
    ThreadPilotTooLarge,
    /// A thread is deeper than the bore, or leaves no usable length.
    ThreadTooDeep,
    /// A toolpath uses controller wear compensation (G41/G42).
    WearCompensation,
    /// Planning information about a feature without a dedicated path or a
    /// named part of that feature the template omits. Mirrors the `skipped` list.
    FeatureSkipped,
    /// A default strategy limitation in the primary setup, without a claim
    /// about the remaining material or the effect of other operations.
    FeatureRoughingLimit,
}

/// One plan-wide note for the operator.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanWarning {
    pub code: PlanWarningCode,
    pub target: WarningTarget,
    /// The note without the target it is about.
    pub message: String,
    /// A feature's label, such as `Ø6 mm hole`, shown before its id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl PlanWarning {
    pub fn job(code: PlanWarningCode, message: impl Into<String>) -> Self {
        Self::new(code, WarningTarget::Job, message)
    }

    pub fn operation(
        code: PlanWarningCode,
        id: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self::new(code, WarningTarget::Operation(id.into()), message)
    }

    pub fn feature(
        code: PlanWarningCode,
        id: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self::new(code, WarningTarget::Feature(id.into()), message)
    }

    fn new(code: PlanWarningCode, target: WarningTarget, message: impl Into<String>) -> Self {
        Self {
            code,
            target,
            message: message.into(),
            name: None,
        }
    }

    /// The same note with its target's label.
    pub fn named(self, name: Option<String>) -> Self {
        Self { name, ..self }
    }
}

impl fmt::Display for PlanWarning {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = &self.message;
        match (&self.target, &self.name) {
            (WarningTarget::Job, _) => formatter.write_str(message),
            (WarningTarget::Operation(id) | WarningTarget::Feature(id), None) => {
                write!(formatter, "{id}: {message}")
            }
            (WarningTarget::Operation(id) | WarningTarget::Feature(id), Some(name)) => {
                write!(formatter, "{name} ({id}): {message}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_line_puts_the_target_before_the_message() {
        let op = PlanWarning::operation(PlanWarningCode::WearCompensation, "op: 7", "Uses G41.");
        assert_eq!(op.to_string(), "op: 7: Uses G41.");
        let named = PlanWarning::feature(PlanWarningCode::FeatureSkipped, "q", "Not cut.")
            .named(Some("Ø3 mm hole".into()));
        assert_eq!(named.to_string(), "Ø3 mm hole (q): Not cut.");
        let job = PlanWarning::job(PlanWarningCode::NoMesh, "no mesh: unchecked");
        assert_eq!(job.to_string(), "no mesh: unchecked");
    }

    #[test]
    fn a_warning_keeps_its_target_through_json() {
        let warning = PlanWarning::feature(PlanWarningCode::ThreadTooDeep, "hole:é 9", "too deep");
        let value = serde_json::to_value(&warning).unwrap();
        assert_eq!(
            value,
            json!({"code":"thread_too_deep", "target":{"kind":"feature", "id":"hole:é 9"},
                "message":"too deep"})
        );
        assert_eq!(
            serde_json::from_value::<PlanWarning>(value).unwrap(),
            warning
        );
        let job = serde_json::to_value(PlanWarning::job(PlanWarningCode::NoMesh, "x")).unwrap();
        assert_eq!(job["target"], json!({"kind":"job"}));
        let back = serde_json::from_value::<PlanWarning>(job).unwrap();
        assert_eq!(back.target, WarningTarget::Job);
    }
}
