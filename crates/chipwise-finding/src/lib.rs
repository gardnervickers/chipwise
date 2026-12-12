//! The one record every check reports.
//!
//! A [Finding] says what is wrong, where it is and how it was measured. The
//! planner, the posted-program replay, the post and the hosts all exchange
//! this type, so a host decides and locates from typed fields and never from
//! the wording of a message.
//!
//! - [Code] names the finding. It is stable: rewording a message never
//!   changes it, and [Finding::id] derives from the code and the location.
//! - [Class] and [Severity] carry the decision: what blocks posting
//!   ([Finding::blocks_post]) and what the simulation marks as dangerous
//!   ([Finding::dangerous]).
//! - [Finding::text] is the default plain line. A host may render its own.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub mod code;
mod text;

/// A point or vector in millimetres.
pub type Point = [f64; 3];

/// Stable name of a finding, such as `replay.gouge`.
///
/// The part before the first dot names the layer that reports it. Codes this
/// crate knows are constants in [code]; a layer with an open set of
/// conditions (the controller decoder) scopes its own with [Code::scoped].
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Code(Cow<'static, str>);

impl Code {
    /// A code known at compile time.
    pub const fn new(code: &'static str) -> Self {
        Self(Cow::Borrowed(code))
    }

    /// `scope.name`, for a layer that names its own conditions.
    pub fn scoped(scope: &str, name: &str) -> Self {
        Self(Cow::Owned(format!("{scope}.{name}")))
    }

    /// The whole code.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The reporting layer: the part before the first dot.
    pub fn scope(&self) -> &str {
        self.0.split_once('.').map_or(&self.0, |(scope, _)| scope)
    }

    /// The condition within its layer: the part after the first dot.
    pub fn name(&self) -> &str {
        self.0.split_once('.').map_or(&self.0, |(_, name)| name)
    }
}

impl std::fmt::Display for Code {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// What kind of thing is wrong. Decisions key on this, never on text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    /// Something that must not touch does: the holder, the shank, or the
    /// cutter at rapid meets stock, the part, a fixture or the machine.
    Collision,
    /// The cutter removes material inside the part beyond the tolerance.
    Gouge,
    /// Stock is left beyond the allowance where a cut was asked for.
    Excess,
    /// An explicit operation-specific volume is exempt from gouge checks.
    AuthorizedRemoval,
    /// A requested cut, or part of one, has no motion.
    Skipped,
    /// The machine cannot reach a commanded pose.
    Unreachable,
    /// The post or the controller cannot express or run the motion.
    Unsupported,
    /// The check could not settle the question at its resolution.
    Inconclusive,
    /// The evidence does not belong to the inputs it is shown with.
    Stale,
}

/// How much a finding matters to the release decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Posting is blocked while it stands.
    Error,
    /// Needs the operator's attention.
    Warning,
    /// For the record.
    Note,
}

/// The frame a location is expressed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Frame {
    /// The setup's work frame with every rotary at zero.
    Setup,
    /// The part model's own frame.
    Part,
}

/// Where a finding is.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct At {
    /// Frame of `xyz`.
    pub frame: Frame,
    /// Witness point in millimetres.
    pub xyz: Point,
}

/// Axis-aligned extent of a region finding, in the frame of [Finding::at].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bounds {
    /// Lowest corner.
    pub min: Point,
    /// Highest corner.
    pub max: Point,
}

/// A position in an operation's canonical motion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Span {
    /// Zero-based span.
    pub span: u32,
    /// Zero-based move or sample in that span.
    pub index: u32,
}

/// The part of the tool assembly involved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolPart {
    /// The fluted length.
    Cutter,
    /// The shank above the flutes.
    Shank,
    /// The holder.
    Holder,
}

/// What the tool assembly met, or what the finding is about.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "name", rename_all = "snake_case")]
pub enum Body {
    /// Stock still standing.
    Stock,
    /// The finished part.
    Part,
    /// A named fixture.
    Fixture(String),
    /// A named machine body.
    Machine(String),
}

impl Body {
    /// `stock`, `part`, `fixture` or `machine`, without the body's name.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Stock => "stock",
            Self::Part => "part",
            Self::Fixture(_) => "fixture",
            Self::Machine(_) => "machine",
        }
    }
}

/// One thing a check found.
///
/// Only `code`, `class` and `severity` are always present. A check fills in
/// every other field it knows; a host must cope with any of them missing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    /// Stable name of the condition.
    pub code: Code,
    /// What kind of thing is wrong.
    pub class: Class,
    /// Its weight in the release decision.
    pub severity: Severity,
    /// Setup it belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<String>,
    /// Operation it belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op: Option<String>,
    /// Where it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<At>,
    /// Extent, for a finding about a region.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Bounds>,
    /// One-based physical line of the posted program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    /// Position in the operation's canonical motion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Span>,
    /// Program time in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t: Option<f64>,
    /// The measured value in millimetres: a gouge depth, a stock thickness.
    /// An angle, in degrees, where the code says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed: Option<f64>,
    /// The value it was judged against, in the unit of `observed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    /// Sampling pitch of the check in millimetres: detail finer than this
    /// was not resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<f64>,
    /// Volume involved, in cubic millimetres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_mm3: Option<f64>,
    /// The face of the part involved, by its number in the part's mesh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face: Option<usize>,
    /// The part of the tool assembly involved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_part: Option<ToolPart>,
    /// The named machine body involved, when the machine and not the tool
    /// assembly makes the contact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_part: Option<String>,
    /// What it met.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Body>,
    /// Identity of a region across replays, from the check that found it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// Words from the reporting layer, for a condition this crate has no
    /// line for. Shown to people; never matched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// [Finding::id] of the finding this one follows from. The check went
    /// on without something that finding reports missing, so this one may
    /// not stand once that is put right: resolve that one first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caused_by: Option<String>,
}

/// A producer's finding with the identity it had before host presentation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FindingEvidence {
    /// Stable identity of the finding.
    pub id: String,
    /// Original frame, witness, measurements, and replay time.
    #[serde(flatten)]
    pub finding: Finding,
}

impl From<&Finding> for FindingEvidence {
    fn from(finding: &Finding) -> Self {
        Self {
            id: finding.id(),
            finding: finding.clone(),
        }
    }
}

impl Finding {
    /// A finding with no location or measurement yet.
    pub fn new(code: Code, class: Class, severity: Severity) -> Self {
        Self {
            code,
            class,
            severity,
            setup: None,
            op: None,
            at: None,
            bounds: None,
            line: None,
            source: None,
            t: None,
            observed: None,
            limit: None,
            resolution: None,
            volume_mm3: None,
            face: None,
            tool_part: None,
            machine_part: None,
            body: None,
            fingerprint: None,
            detail: None,
            caused_by: None,
        }
    }

    /// Posting is blocked while this finding stands.
    pub fn blocks_post(&self) -> bool {
        self.severity == Severity::Error
    }

    /// Dangerous to run: the simulation marks it and pauses there.
    pub fn dangerous(&self) -> bool {
        self.severity == Severity::Error && matches!(self.class, Class::Collision | Class::Gouge)
    }

    /// Identity of this finding across replays of the same job.
    ///
    /// It covers the code, the setup, the operation and the place: a
    /// region's fingerprint when the check supplies one, otherwise the
    /// witness point to a micrometre. It leaves out the wording, the
    /// program line and the time, so rewording a message or editing an
    /// earlier operation keeps the id, and a finding that moves gets a new one.
    pub fn id(&self) -> String {
        let mut hash = Sha256::new();
        let mut field = |value: &str| {
            hash.update((value.len() as u64).to_le_bytes());
            hash.update(value.as_bytes());
        };
        field(self.code.as_str());
        field(self.setup.as_deref().unwrap_or_default());
        field(self.op.as_deref().unwrap_or_default());
        match (&self.fingerprint, self.at) {
            (Some(fingerprint), _) => field(fingerprint),
            (None, Some(at)) => {
                let [x, y, z] = at.xyz.map(|value| (value * 1000.0).round() as i64);
                field(&format!("{:?}:{x}:{y}:{z}", at.frame));
            }
            (None, None) => field(""),
        }
        let digest = hash.finalize();
        digest[..12]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// One plain line that says what is wrong.
    pub fn text(&self) -> String {
        text::line(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gouge() -> Finding {
        Finding {
            setup: Some("top".into()),
            op: Some("finish".into()),
            at: Some(At {
                frame: Frame::Setup,
                xyz: [1.0, 2.0, -3.0],
            }),
            observed: Some(0.2),
            limit: Some(0.05),
            ..Finding::new(code::GOUGE, Class::Gouge, Severity::Error)
        }
    }

    #[test]
    fn a_code_splits_into_its_layer_and_condition() {
        let code = Code::scoped("controller", "joint_limit");
        assert_eq!(code.as_str(), "controller.joint_limit");
        assert_eq!(code.scope(), "controller");
        assert_eq!(code.name(), "joint_limit");
        assert_eq!(code::GOUGE.scope(), "replay");
    }

    #[test]
    fn the_id_follows_the_place_and_not_the_wording_line_or_time() {
        let finding = gouge();
        let reworded = Finding {
            detail: Some("different words".into()),
            line: Some(412),
            t: Some(93.5),
            observed: Some(0.21),
            ..finding.clone()
        };
        assert_eq!(finding.id(), reworded.id());

        let moved = Finding {
            at: Some(At {
                frame: Frame::Setup,
                xyz: [1.0, 2.0, -3.002],
            }),
            ..finding.clone()
        };
        assert_ne!(finding.id(), moved.id());
        for other in [
            Finding {
                op: Some("rough".into()),
                ..finding.clone()
            },
            Finding {
                setup: Some("bottom".into()),
                ..finding.clone()
            },
            Finding {
                code: code::GOUGE_WITHIN_MESH,
                ..finding.clone()
            },
        ] {
            assert_ne!(finding.id(), other.id());
        }
    }

    #[test]
    fn a_region_is_identified_by_its_fingerprint() {
        let region = Finding {
            fingerprint: Some("cells".into()),
            ..gouge()
        };
        let drifted = Finding {
            at: Some(At {
                frame: Frame::Setup,
                xyz: [1.4, 2.0, -3.0],
            }),
            ..region.clone()
        };
        assert_eq!(region.id(), drifted.id());
        assert_ne!(region.id(), gouge().id());
    }

    #[test]
    fn only_errors_block_and_only_contact_is_dangerous() {
        let gouge = gouge();
        assert!(gouge.blocks_post() && gouge.dangerous());
        let within_mesh = Finding::new(
            code::GOUGE_WITHIN_MESH,
            Class::Inconclusive,
            Severity::Warning,
        );
        assert!(!within_mesh.blocks_post() && !within_mesh.dangerous());
        let limit = Finding::new(
            Code::scoped("controller", "joint_limit"),
            Class::Unreachable,
            Severity::Error,
        );
        assert!(limit.blocks_post() && !limit.dangerous());
    }

    #[test]
    fn the_record_round_trips_with_absent_fields_left_out() {
        let finding = Finding {
            tool_part: Some(ToolPart::Holder),
            body: Some(Body::Fixture("vise".into())),
            ..gouge()
        };
        let value = serde_json::to_value(&finding).unwrap();
        assert_eq!(value["code"], "replay.gouge");
        assert_eq!(value["class"], "gouge");
        assert_eq!(value["at"]["frame"], "setup");
        assert_eq!(value["toolPart"], "holder");
        assert_eq!(
            value["body"],
            serde_json::json!({"kind":"fixture","name":"vise"})
        );
        assert!(value.get("line").is_none());
        let back: Finding = serde_json::from_value(value).unwrap();
        assert_eq!(back, finding);
    }
}
