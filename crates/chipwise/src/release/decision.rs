//! The release boundary shared by the library and server. Replay evidence
//! belongs to a revision checked by the host. Only this layer compares the
//! instructions about to leave the host with the replayed instructions.

use std::collections::BTreeSet;

use chipwise_cam::{Planned, SetupProgram};
use chipwise_finding::{Class, Code, Finding, FindingEvidence, Frame, Severity, code};
use chipwise_post::tcp;
use serde::{Deserialize, Serialize};

use super::{Hold, Problem, blocks_post, can_accept, plan_holds};
use crate::{post::program_identity, program::has_collision, replay::Replay};

/// Evidence kept independently of the host's text, groups and display coordinates.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayEvidence {
    pub program: Option<String>,
    pub coverage: Coverage,
    pub findings: Vec<Finding>,
}

impl ReplayEvidence {
    pub fn from_replay(replay: &Replay) -> Self {
        Self {
            program: replay.program.clone(),
            coverage: Coverage {
                controller_managed_entry: replay.program.is_some()
                    && !replay.motion.tools.is_empty(),
                transferred: replay.transferred,
                stock_chain_complete: replay.stock_coverage.is_complete(),
                decode_stopped: replay.findings().any(chipwise_verify::stops_decoding),
                limitations: replay
                    .findings()
                    .filter(|f| f.class == Class::Inconclusive)
                    .map(|f| f.code.clone())
                    .collect(),
            },
            findings: replay.findings().cloned().collect(),
        }
    }
}

/// Local stock may have been transferred after an earlier break in the
/// chain. A local check does not establish a whole-job result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Coverage {
    /// M6 routes and end positions are nominal. No measurement of the
    /// actual tool changer is available to the interpreter.
    pub controller_managed_entry: bool,
    pub transferred: bool,
    pub stock_chain_complete: bool,
    pub decode_stopped: bool,
    pub limitations: BTreeSet<Code>,
}

/// Each operation in the resolved job, including switched-off ones.
/// Emitted means the candidate has at least one physical motion line for it,
/// even if the file is held. An omission is not itself a release hold.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OperationDecision {
    pub id: String,
    pub requested: bool,
    pub planned: bool,
    pub emitted: bool,
    /// Replay allows removal in volumes explicitly provided for this operation.
    pub authorized_removal: bool,
    pub reason: Option<String>,
    /// Identifies the omission in Plan::planning_findings, independent of wording.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub planning_finding: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupDecision {
    pub setup: String,
    pub operations: Vec<OperationDecision>,
    pub replayed_identity: Option<String>,
    pub program_identity: Option<String>,
    pub coverage: Option<Coverage>,
    /// Each distinct line of `holds`, for showing.
    pub reasons: Vec<String>,
    /// Everything that holds the program, each by its own cause. A host
    /// decides and locates from these, never from the lines.
    pub holds: Vec<HeldBy>,
    pub eligible: bool,
}

/// One thing that holds a setup's program.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct HeldBy {
    /// What holds it.
    #[serde(flatten)]
    pub cause: HoldCause,
    /// The line shown for it.
    pub text: String,
}

/// What holds a program, apart from how it is worded.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum HoldCause {
    /// A blocker the planner or the host reports, by its kind ([Hold]).
    Blocker {
        kind: String,
        target: super::HoldTarget,
    },
    /// A finding: a blocking replay finding nobody accepted, the post's
    /// refusal, or a missing or different replay.
    Finding { finding: FindingEvidence },
}

impl HeldBy {
    fn finding(&self) -> Option<&Finding> {
        match &self.cause {
            HoldCause::Finding { finding } => Some(&finding.finding),
            HoldCause::Blocker { .. } => None,
        }
    }

    /// The line with where its finding is, when the finding says: two holds
    /// worded alike in different places read apart.
    pub fn located(&self) -> String {
        let mut line = self.text.clone();
        if let Some(finding) = self.finding() {
            line.push_str(&place(finding));
        }
        line
    }

    /// No replay covers the program yet.
    pub fn is_verification_pending(&self) -> bool {
        self.finding()
            .is_some_and(|finding| finding.code == code::VERIFICATION_PENDING)
    }
}

impl SetupDecision {
    /// No replay covers this program yet.
    pub fn awaits_verification(&self) -> bool {
        self.holds.iter().any(HeldBy::is_verification_pending)
    }

    /// Something besides a missing replay holds this program.
    pub fn held_for_cause(&self) -> bool {
        self.holds.iter().any(|held| !held.is_verification_pending())
    }

    /// The findings among the holds.
    pub fn findings(&self) -> impl Iterator<Item = &Finding> {
        self.holds.iter().filter_map(HeldBy::finding)
    }
}

/// What the post could produce, before deciding whether to hand it over.
#[doc(hidden)]
pub enum Candidate<'a> {
    Posted(&'a tcp::Posted),
    /// The post's refusal, as [crate::post::failure_finding] gives it.
    Failed(&'a Finding),
    NoMotion,
}

/// Where a finding is, from its typed fields: ` in <operation>`,
/// ` on line <n>` and ` at X <x>, Y <y>, Z <z> mm`, each only when known.
pub(crate) fn place(finding: &Finding) -> String {
    let mut place = String::new();
    if let Some(op) = &finding.op {
        place.push_str(&format!(" in {op}"));
    }
    if let Some(line) = finding.line {
        place.push_str(&format!(" on line {line}"));
    }
    if let Some(at) = finding.at {
        let [x, y, z] = at.xyz;
        place.push_str(&format!(" at X {x:.3}, Y {y:.3}, Z {z:.3} mm"));
        if at.frame == Frame::Part {
            place.push_str(" in part coordinates");
        }
    }
    place
}

/// A hold repeated exactly is held once; equal words from different causes,
/// or from findings in different places, are different holds.
fn add_hold(holds: &mut Vec<HeldBy>, cause: HoldCause, text: String) {
    let held = HeldBy { cause, text };
    if !holds.contains(&held) {
        holds.push(held);
    }
}

/// Each distinct line of the holds, in order.
fn lines(holds: &[HeldBy]) -> Vec<String> {
    let mut lines = Vec::<String>::new();
    for held in holds {
        if !lines.contains(&held.text) {
            lines.push(held.text.clone());
        }
    }
    lines
}

/// A hold about whether the evidence belongs to this program.
fn stale(code: Code, setup: &str) -> Finding {
    Finding {
        setup: Some(setup.to_owned()),
        ..Finding::new(code, Class::Stale, Severity::Error)
    }
}

/// The host checks freshness before supplying evidence. Extra holds are
/// reserved for host errors, for example failure to prepare the job.
#[doc(hidden)]
pub fn decide(
    planned: &Planned,
    setup: &SetupProgram,
    replay: Option<&ReplayEvidence>,
    candidate: Candidate<'_>,
    accepted: &BTreeSet<String>,
    extra: &[Hold],
) -> SetupDecision {
    let mut holds = Vec::<HeldBy>::new();
    let mut hold = |cause, text| add_hold(&mut holds, cause, text);
    let finding = |finding: &Finding| HoldCause::Finding {
        finding: finding.into(),
    };
    for reason in plan_holds(planned)
        .iter()
        .chain(extra)
        .filter(|h| h.holds(&setup.setup))
    {
        hold(
            HoldCause::Blocker {
                kind: reason.kind.clone(),
                target: reason.target.clone(),
            },
            reason.text.clone(),
        );
    }
    let mut emitted = BTreeSet::new();
    let program_identity = match candidate {
        Candidate::Posted(program) => {
            emitted.extend(
                program
                    .move_lines
                    .iter()
                    .filter(|m| m.lines.is_some())
                    .map(|m| m.operation),
            );
            Some(program_identity(&program.text))
        }
        Candidate::Failed(refusal) => {
            hold(finding(refusal), refusal.text());
            None
        }
        Candidate::NoMotion => None,
    };
    if has_collision(planned, &setup.setup) {
        hold(
            HoldCause::Blocker {
                kind: "collision".into(),
                target: Default::default(),
            },
            "Resolve the toolpath collision before posting.".into(),
        );
    }
    if let Some(replay) = replay {
        for found in &replay.findings {
            let problem = Problem::of(found);
            let reviewed = can_accept(&problem) && accepted.contains(&found.id());
            if blocks_post(&problem.accepted(reviewed)) {
                hold(finding(found), found.text());
            }
        }
        if program_identity.is_some() && replay.program != program_identity {
            let differs = stale(code::PROGRAM_DIFFERS, &setup.setup);
            hold(finding(&differs), differs.text());
        }
    } else if !setup.toolpaths.is_empty() {
        let pending = stale(code::VERIFICATION_PENDING, &setup.setup);
        hold(finding(&pending), pending.text());
    }
    let reasons = lines(&holds);
    let operations = planned
        .job
        .operations
        .iter()
        .filter(|op| op.setup == setup.setup)
        .map(|op| {
            let matches = || {
                setup
                    .toolpaths
                    .iter()
                    .enumerate()
                    .filter(|(_, path)| path.op.0 == op.id)
            };
            let planned_motion = matches().next().is_some();
            let outcome = planned
                .operation_outcomes
                .iter()
                .find(|outcome| outcome["id"] == op.id && outcome["setup"] == setup.setup);
            let reason = outcome
                .and_then(|outcome| outcome["reason"].as_str())
                .map(str::to_owned);
            OperationDecision {
                id: op.id.clone(),
                requested: op.enabled,
                authorized_removal: setup
                    .authorized_removal
                    .get(&op.id)
                    .is_some_and(|volumes| !volumes.is_empty()),
                planned: planned_motion,
                emitted: matches().any(|(i, _)| emitted.contains(&i)),
                reason,
                planning_finding: outcome
                    .and_then(|outcome| outcome.planning_finding.as_ref())
                    .map(Finding::id),
            }
        })
        .collect();
    SetupDecision {
        setup: setup.setup.clone(),
        operations,
        eligible: program_identity.is_some() && holds.is_empty(),
        program_identity,
        replayed_identity: replay.and_then(|r| r.program.clone()),
        coverage: replay.map(|r| r.coverage.clone()),
        reasons,
        holds,
    }
}

#[cfg(test)]
mod tests {
    use chipwise_finding::{At, Frame};

    use super::*;

    fn decision(holds: Vec<HeldBy>) -> SetupDecision {
        SetupDecision {
            setup: "top".into(),
            operations: Vec::new(),
            replayed_identity: None,
            program_identity: None,
            coverage: None,
            reasons: lines(&holds),
            holds,
            eligible: false,
        }
    }

    fn found(finding: &Finding) -> HoldCause {
        HoldCause::Finding {
            finding: finding.into(),
        }
    }

    /// A program waiting only on its replay reads as checking; any other
    /// hold reads as held. Both are read from each hold's cause, so a
    /// blocker worded exactly as the missing replay is still a blocker,
    /// though the two show as one line.
    #[test]
    fn a_missing_replay_is_told_from_other_holds_by_cause_not_words() {
        let pending = stale(code::VERIFICATION_PENDING, "top");
        let line = pending.text();
        let mut holds = Vec::new();
        add_hold(&mut holds, found(&pending), line.clone());
        let waiting = decision(holds.clone());
        assert!(waiting.awaits_verification() && !waiting.held_for_cause());

        let blocker = HoldCause::Blocker {
            kind: "fixture".into(),
            target: Default::default(),
        };
        add_hold(&mut holds, blocker, line.clone());
        let both = decision(holds);
        assert_eq!(both.reasons, [line]);
        assert_eq!(both.holds.len(), 2);
        assert!(both.awaits_verification() && both.held_for_cause());

        let refused = Finding {
            setup: Some("top".into()),
            ..Finding::new(
                Code::scoped(code::POST, "unsupported_machine"),
                Class::Unsupported,
                Severity::Error,
            )
        };
        let mut holds = Vec::new();
        add_hold(&mut holds, found(&refused), "Setup top: no TCP".into());
        let refused = decision(holds);
        assert!(!refused.awaits_verification() && refused.held_for_cause());
        assert_eq!(refused.findings().count(), 1);
        assert!(!decision(Vec::new()).held_for_cause());
    }

    /// Two findings worded alike in different places are two holds, each
    /// with its own identity, shown as one line; the same finding held
    /// twice is one hold.
    #[test]
    fn findings_with_the_same_words_in_different_places_are_held_apart() {
        let gouge = |z| Finding {
            setup: Some("top".into()),
            op: Some("finish".into()),
            at: Some(At {
                frame: Frame::Setup,
                xyz: [1.0, 2.0, z],
            }),
            ..Finding::new(code::GOUGE, Class::Gouge, Severity::Error)
        };
        let (high, low) = (gouge(-1.0), gouge(-4.0));
        assert_eq!(high.text(), low.text());
        let mut holds = Vec::new();
        for finding in [&high, &low, &high] {
            add_hold(&mut holds, found(finding), finding.text());
        }
        let held = decision(holds);
        assert_eq!(held.reasons, [high.text()]);
        let ids: Vec<_> = held.findings().map(Finding::id).collect();
        assert_eq!(ids, [high.id(), low.id()]);
        assert!(held.held_for_cause());

        let value = serde_json::to_value(&held.holds[1]).unwrap();
        assert_eq!(value["type"], "finding");
        assert_eq!(value["finding"]["id"], low.id());
        assert_eq!(value["finding"]["at"]["xyz"][2], -4.0);
        assert_eq!(value["text"], low.text());
    }
}
