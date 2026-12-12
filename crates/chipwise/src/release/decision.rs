//! The release boundary shared by the library and server. Replay evidence
//! belongs to a revision checked by the host. Only this layer compares the
//! instructions about to leave the host with the replayed instructions.

use std::collections::BTreeSet;

use chipwise_cam::{Planned, SetupProgram};
use chipwise_finding::{Class, Code, Finding};
use chipwise_post::tcp;
use serde::{Deserialize, Serialize};

use super::{Hold, Problem, blocks_post, can_accept, plan_holds};
use crate::{post::program_identity, program::has_collision, replay::Replay};

pub const VERIFICATION_PENDING: &str = "Run verification for the current job revision";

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupDecision {
    pub setup: String,
    pub operations: Vec<OperationDecision>,
    pub replayed_identity: Option<String>,
    pub program_identity: Option<String>,
    pub coverage: Option<Coverage>,
    pub reasons: Vec<String>,
    pub eligible: bool,
}

/// What the post could produce, before deciding whether to hand it over.
#[doc(hidden)]
pub enum Candidate<'a> {
    Posted(&'a tcp::Posted),
    Failed(&'a str),
    NoMotion,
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
    let mut reasons = Vec::new();
    let mut hold = |reason: String| {
        if !reasons.contains(&reason) {
            reasons.push(reason);
        }
    };
    for reason in plan_holds(planned)
        .iter()
        .chain(extra)
        .filter(|h| h.holds(&setup.setup))
    {
        hold(reason.text.clone());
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
        Candidate::Failed(reason) => {
            hold(format!("Setup {}: {reason}", setup.setup));
            None
        }
        Candidate::NoMotion => None,
    };
    if has_collision(planned, &setup.setup) {
        hold("Resolve the toolpath collision before posting.".into());
    }
    if let Some(replay) = replay {
        for finding in &replay.findings {
            let problem = Problem::of(finding);
            let reviewed = can_accept(&problem) && accepted.contains(&finding.id());
            if blocks_post(&problem.accepted(reviewed)) {
                hold(finding.text());
            }
        }
        if program_identity.is_some() && replay.program != program_identity {
            hold(format!(
                "Setup {}: this program differs from the one verification replayed. Verify again.",
                setup.setup
            ));
        }
    } else if !setup.toolpaths.is_empty() {
        hold(VERIFICATION_PENDING.into());
    }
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
        eligible: program_identity.is_some() && reasons.is_empty(),
        program_identity,
        replayed_identity: replay.and_then(|r| r.program.clone()),
        coverage: replay.map(|r| r.coverage.clone()),
        reasons,
    }
}
