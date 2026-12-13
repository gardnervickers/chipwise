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
///
/// Timing lookups use the whole move. A [MoveFraction] locates a station within it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Span {
    /// Zero-based span.
    pub span: u32,
    /// Zero-based move or sample in that span.
    pub index: u32,
}

/// Which visit to a witnessed point in a hole cycle was checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CycleStroke {
    /// Motion intent on that visit.
    pub phase: CyclePhase,
    /// Zero-based visit to this point in this phase of this hole, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visit: Option<u32>,
}

/// Intent of a stroke of a hole cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CyclePhase {
    /// Approach or rapid reentry.
    Rapid,
    /// Inter-hole or lateral motion.
    Link,
    /// Feeding into the hole.
    Plunge,
    /// A withdrawal or chip-breaking lift.
    Retract,
}

/// A known position along one move: 0 at its start, 1 at its end.
///
/// The parameter belongs to the original curve and survives changes in
/// feed or playback time. It serializes as a finite number in `[0, 1]`
/// with either sign of zero represented as positive zero.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "f64")]
pub struct MoveFraction(f64);

impl MoveFraction {
    /// The start of the move.
    pub const START: Self = Self(0.0);
    /// The end of the move.
    pub const END: Self = Self(1.0);

    /// `fraction` along the move, or `None` unless it is finite and within
    /// `[0, 1]`.
    pub fn new(fraction: f64) -> Option<Self> {
        (0.0..=1.0)
            .contains(&fraction)
            .then_some(Self(if fraction == 0.0 { 0.0 } else { fraction }))
    }

    /// The fraction as a number.
    pub fn get(self) -> f64 {
        self.0
    }
}

impl TryFrom<f64> for MoveFraction {
    type Error = &'static str;

    fn try_from(fraction: f64) -> Result<Self, Self::Error> {
        Self::new(fraction).ok_or("expected a finite move fraction between 0 and 1")
    }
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
    /// The move in the operation's canonical motion. It names the whole
    /// move: timing lookups key on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Span>,
    /// A visit within a compound hole item, when the check knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cycle_stroke: Option<CycleStroke>,
    /// Where along the `source` move or identified stroke, when the check knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub move_fraction: Option<MoveFraction>,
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
            cycle_stroke: None,
            move_fraction: None,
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
    /// witness point to a micrometre. A finding without a fingerprint is also
    /// told apart by its move, where along that move, and what made the
    /// contact. A fingerprint alone places a region, so how the region was
    /// sampled or which motion stands for it never changes its id. It leaves
    /// out the wording, the program line, the measurements and the time, so
    /// rewording a message or editing an earlier operation keeps the id, and
    /// a finding that moves gets a new one.
    pub fn id(&self) -> String {
        let mut hash = Sha256::new();
        let mut field = |value: &[u8]| {
            hash.update((value.len() as u64).to_le_bytes());
            hash.update(value);
        };
        field(self.code.as_str().as_bytes());
        field(self.setup.as_deref().unwrap_or_default().as_bytes());
        field(self.op.as_deref().unwrap_or_default().as_bytes());
        match (&self.fingerprint, self.at) {
            (Some(fingerprint), _) => field(fingerprint.as_bytes()),
            (None, Some(at)) => {
                let [x, y, z] = at.xyz.map(|value| (value * 1000.0).round() as i64);
                field(format!("{:?}:{x}:{y}:{z}", at.frame).as_bytes());
            }
            (None, None) => field(b""),
        }
        // Each further part is a name then its value, and only when present,
        // so a finding without them keeps the id it had before they existed.
        if self.fingerprint.is_none() {
            if let Some(source) = self.source {
                field(b"source");
                field(&source.span.to_le_bytes());
                field(&source.index.to_le_bytes());
            }
            if let Some(stroke) = self.cycle_stroke {
                field(b"cycle_stroke");
                field(match stroke.phase {
                    CyclePhase::Rapid => b"rapid",
                    CyclePhase::Link => b"link",
                    CyclePhase::Plunge => b"plunge",
                    CyclePhase::Retract => b"retract",
                });
                if let Some(visit) = stroke.visit {
                    field(b"visit");
                    field(&visit.to_le_bytes());
                }
            }
            if let Some(fraction) = self.move_fraction {
                field(b"move_fraction");
                field(&fraction.get().to_bits().to_le_bytes());
            }
            if let Some(tool_part) = self.tool_part {
                field(b"tool_part");
                let name = match tool_part {
                    ToolPart::Cutter => "cutter",
                    ToolPart::Shank => "shank",
                    ToolPart::Holder => "holder",
                };
                field(name.as_bytes());
            }
            if let Some(machine_part) = &self.machine_part {
                field(b"machine_part");
                field(machine_part.as_bytes());
            }
            if let Some(body) = &self.body {
                field(b"body");
                field(body.kind().as_bytes());
                let name = match body {
                    Body::Stock | Body::Part => "",
                    Body::Fixture(name) | Body::Machine(name) => name,
                };
                field(name.as_bytes());
            }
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

        // Sampling and the motion chosen to stand for the region drift
        // between replays; the fingerprint holds.
        let resampled = Finding {
            source: Some(Span { span: 4, index: 17 }),
            move_fraction: MoveFraction::new(0.3),
            tool_part: Some(ToolPart::Shank),
            machine_part: Some("spindle".into()),
            body: Some(Body::Part),
            ..drifted
        };
        assert_eq!(region.id(), resampled.id());
    }

    fn contact() -> Finding {
        Finding {
            setup: Some("top".into()),
            op: Some("finish".into()),
            at: gouge().at,
            source: Some(Span { span: 2, index: 9 }),
            move_fraction: MoveFraction::new(0.25),
            tool_part: Some(ToolPart::Holder),
            body: Some(Body::Stock),
            ..Finding::new(code::TOOL_CONTACT, Class::Collision, Severity::Error)
        }
    }

    #[test]
    fn a_move_fraction_is_a_finite_number_from_zero_to_one() {
        for valid in [0.0, 0.25, 1.0, f64::MIN_POSITIVE] {
            assert_eq!(MoveFraction::new(valid).map(MoveFraction::get), Some(valid));
        }
        for invalid in [
            -f64::MIN_POSITIVE,
            -0.5,
            1.0 + f64::EPSILON,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            assert_eq!(MoveFraction::new(invalid), None);
            assert!(MoveFraction::try_from(invalid).is_err());
        }
        assert_eq!(MoveFraction::START.get(), 0.0);
        assert_eq!(MoveFraction::END.get(), 1.0);
    }

    #[test]
    fn negative_zero_is_the_start_of_the_move() {
        let zero = MoveFraction::new(-0.0).unwrap();
        assert_eq!(zero.get().to_bits(), 0.0f64.to_bits());
        assert_eq!(zero, MoveFraction::START);

        let back: MoveFraction = serde_json::from_str("-0.0").unwrap();
        assert!(back.get().is_sign_positive());
        assert_eq!(serde_json::to_string(&back).unwrap(), "0.0");

        let signed = Finding {
            move_fraction: Some(back),
            ..contact()
        };
        let unsigned = Finding {
            move_fraction: Some(MoveFraction::START),
            ..contact()
        };
        assert_eq!(signed.id(), unsigned.id());
    }

    #[test]
    fn a_move_fraction_serializes_as_a_checked_number() {
        let value = serde_json::to_value(contact()).unwrap();
        assert_eq!(value["moveFraction"], serde_json::json!(0.25));
        assert_eq!(value["source"], serde_json::json!({"span": 2, "index": 9}));
        let back: Finding = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(back, contact());

        let whole: MoveFraction = serde_json::from_str("1").unwrap();
        assert_eq!(whole, MoveFraction::END);
        for invalid in [
            serde_json::json!(1.5),
            serde_json::json!(-0.1),
            serde_json::json!("0.5"),
        ] {
            let mut value = value.clone();
            value["moveFraction"] = invalid;
            assert!(serde_json::from_value::<Finding>(value).is_err());
        }

        let mut absent = value;
        absent.as_object_mut().unwrap().remove("moveFraction");
        let back: Finding = serde_json::from_value(absent).unwrap();
        assert_eq!(back.move_fraction, None);
    }

    #[test]
    fn contacts_at_one_point_keep_their_own_stations_and_participants() {
        let mut ids = std::collections::BTreeSet::from([contact().id()]);
        let changes: &[fn(&mut Finding)] = &[
            |f| f.source.as_mut().unwrap().index += 1,
            |f| f.source.as_mut().unwrap().span += 1,
            |f| f.move_fraction = MoveFraction::new(0.75),
            |f| f.move_fraction = None,
            |f| f.move_fraction = Some(MoveFraction::START),
            |f| f.tool_part = Some(ToolPart::Shank),
            |f| f.tool_part = None,
            |f| f.body = Some(Body::Part),
            |f| f.body = Some(Body::Fixture("vise".into())),
            |f| f.body = Some(Body::Machine("vise".into())),
            |f| f.body = None,
            |f| f.machine_part = Some("spindle".into()),
            |f| f.machine_part = Some("table".into()),
        ];
        for change in changes {
            let mut changed = contact();
            change(&mut changed);
            assert!(ids.insert(changed.id()), "{changed:?}");
        }
    }

    #[test]
    fn refusals_without_a_point_differ_by_their_move() {
        let refusal = |index| Finding {
            source: Some(Span { span: 0, index }),
            ..Finding::new(
                Code::scoped(code::CONTROLLER, "joint_limit"),
                Class::Unreachable,
                Severity::Error,
            )
        };
        assert_ne!(refusal(3).id(), refusal(4).id());
        assert_ne!(
            refusal(3).id(),
            Finding {
                source: None,
                ..refusal(3)
            }
            .id()
        );
    }

    #[test]
    fn a_contact_id_leaves_out_wording_line_measurement_and_time() {
        let contact = contact();
        let remeasured = Finding {
            detail: Some("different words".into()),
            line: Some(412),
            t: Some(93.5),
            observed: Some(0.4),
            limit: Some(0.1),
            resolution: Some(0.05),
            volume_mm3: Some(2.0),
            caused_by: Some("other".into()),
            ..contact.clone()
        };
        assert_eq!(contact.id(), remeasured.id());
    }

    #[test]
    fn evidence_carries_the_station_and_its_id_to_a_host() {
        let first = contact();
        let second = Finding {
            source: Some(Span { span: 2, index: 10 }),
            ..first.clone()
        };
        let evidence: Vec<FindingEvidence> = [&first, &second].map(FindingEvidence::from).into();
        assert_ne!(evidence[0].id, evidence[1].id);

        let value = serde_json::to_value(&evidence[0]).unwrap();
        assert_eq!(value["id"], first.id());
        assert_eq!(value["moveFraction"], serde_json::json!(0.25));
        let back: FindingEvidence = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(back, evidence[0]);
        assert_eq!(back.finding.id(), back.id);

        let mut invalid = value;
        invalid["moveFraction"] = serde_json::json!(2.0);
        assert!(serde_json::from_value::<FindingEvidence>(invalid).is_err());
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
