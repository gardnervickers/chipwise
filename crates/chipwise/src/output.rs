//! Output: the verified NC program of each setup.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    Document, Engine, Error, Plan,
    post::{
        PostHeader, clean_stem, export_setup, failure_finding, lookup, program_file_name,
        program_number, resolved_options, setup_index,
    },
    release::{self, CheckedCandidate as Candidate, HeldBy, ReplayEvidence, SetupDecision},
    verify::Verification,
};

/// What to post.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct PostRequest {
    /// File name without its extension. The part's file name when `None`.
    pub file_stem: Option<String>,
    /// Candidate overrides. Changing instructions requires a new replay.
    pub options: Option<chipwise_post::tcp::Options>,
    /// [chipwise_finding::Finding::id] of each finding the operator accepted. Only a finding
    /// that [release::can_accept] allows is accepted.
    pub accepted: BTreeSet<String>,
}

/// One setup's NC program.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProgramFile {
    pub setup: String,
    pub name: String,
    pub text: String,
}

/// A setup whose program is held, and everything that holds it, each by its
/// own cause.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct HeldSetup {
    pub setup: String,
    pub holds: Vec<HeldBy>,
}

impl HeldSetup {
    /// The setup a decision holds, or `None` when nothing holds it.
    pub fn of(decision: &SetupDecision) -> Option<Self> {
        (!decision.holds.is_empty()).then(|| Self {
            setup: decision.setup.clone(),
            holds: decision.holds.clone(),
        })
    }

    /// One line for each hold, naming the setup and, for a finding, where
    /// it is. Holds worded alike stay separate lines.
    pub fn lines(&self) -> impl Iterator<Item = String> + '_ {
        self.holds
            .iter()
            .map(|held| format!("Setup {}: {}", self.setup, held.located()))
    }
}

/// What a post released, and the setups it held.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Posted {
    pub files: Vec<ProgramFile>,
    pub held: Vec<HeldSetup>,
    pub decisions: Vec<SetupDecision>,
}

impl Engine {
    /// Write each setup's program with the job's post.
    ///
    /// Verification must cover this plan for this document snapshot. Each
    /// released program must match the one replay decoded for its setup.
    /// Posts the setups that pass the [release] checks and includes only
    /// toolpaths from the plan. Returns [Error::Blocked] with every held
    /// setup when no program is released.
    pub fn post(
        &self,
        document: &Document,
        plan: &Plan,
        verification: &Verification,
        request: &PostRequest,
    ) -> Result<Posted, Error> {
        let posted = self.evaluate_post(document, plan, verification, request)?;
        if posted.files.is_empty() {
            return Err(Error::Blocked(
                posted.decisions.iter().filter_map(HeldSetup::of).collect(),
            ));
        }
        Ok(posted)
    }

    /// Return every decision, even when there are no releasable files.
    pub fn evaluate_post(
        &self,
        document: &Document,
        plan: &Plan,
        verification: &Verification,
        request: &PostRequest,
    ) -> Result<Posted, Error> {
        if !plan.matches_document(document) || !verification.covers(plan) {
            return Err(Error::Stale);
        }
        let planned = plan.planned();
        let mut held = Vec::new();
        let mut decisions = Vec::new();
        let dialect = lookup(&planned.job.postprocessor).map_err(Error::Post)?;
        let options = resolved_options(planned, request.options.clone().unwrap_or_default())
            .map_err(Error::Post)?;
        let stem = clean_stem(
            request
                .file_stem
                .as_deref()
                .unwrap_or_else(|| stem_of(&planned.job.step.filename)),
        );
        let operation_names: BTreeMap<_, _> = planned
            .job
            .operations
            .iter()
            .filter(|operation| !operation.name.is_empty())
            .map(|operation| (operation.id.clone(), operation.name.clone()))
            .collect();
        let several = verification.setups().len() > 1;
        let mut files = Vec::new();
        for program in &planned.programs {
            let replay = verification
                .setups()
                .iter()
                .find(|sim| sim.setup() == program.setup)
                .map(|sim| sim.replay());
            let evidence = replay.map(ReplayEvidence::from_replay);
            let assess = |candidate| {
                release::decide_checked(
                    planned,
                    program,
                    evidence.as_ref(),
                    candidate,
                    &request.accepted,
                    &[],
                )
            };
            if program.toolpaths.is_empty()
                || crate::program::has_collision(planned, &program.setup)
            {
                let decision = assess(Candidate::NoMotion);
                if !program.toolpaths.is_empty() {
                    held.extend(HeldSetup::of(&decision));
                }
                decisions.push(decision);
                continue;
            }
            let index = setup_index(planned, program);
            let number = program_number(planned.effective_post_options.program_number, index)
                .map_err(Error::Post)?;
            let posted = export_setup(
                document.part().inner(),
                planned,
                program,
                &options,
                PostHeader {
                    number,
                    comment: None,
                    operation_names: &operation_names,
                },
                replay.and_then(|r| r.lowering.as_ref()),
                &self.replay.postings,
            )
            .map_err(|error| failure_finding(&error, program));
            let decision = assess(match &posted {
                Ok(candidate) => {
                    Candidate::Posted(&candidate.text, candidate.emitted.iter().copied().collect())
                }
                Err(finding) => Candidate::Failed(finding),
            });
            if decision.eligible {
                files.push(ProgramFile {
                    setup: program.setup.clone(),
                    name: program_file_name(
                        &stem,
                        dialect.file_extension(),
                        several.then_some(index),
                    ),
                    text: match std::sync::Arc::try_unwrap(posted.expect("eligible program")) {
                        Ok(p) => p.text,
                        Err(p) => p.text.clone(),
                    },
                });
            } else {
                held.extend(HeldSetup::of(&decision));
            }
            decisions.push(decision);
        }
        Ok(Posted {
            files,
            held,
            decisions,
        })
    }
}

fn stem_of(filename: &str) -> &str {
    match filename.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ if filename.is_empty() => "program",
        _ => filename,
    }
}

#[cfg(test)]
mod tests {
    use chipwise_finding::{At, Class, Finding, Frame, Severity, code};

    use super::*;
    use crate::release::HoldCause;

    fn decision(setup: &str, holds: Vec<HeldBy>) -> SetupDecision {
        SetupDecision {
            setup: setup.into(),
            operations: Vec::new(),
            replayed_identity: None,
            program_identity: None,
            coverage: None,
            reasons: Vec::new(),
            eligible: holds.is_empty(),
            holds,
        }
    }

    /// A blocked post keeps every hold of every setup with its own cause
    /// and place. Holds worded alike, in one setup or in two, in either
    /// frame, or by a blocker with no place, are never merged by their words.
    #[test]
    fn a_blocked_post_keeps_each_hold_apart_when_the_words_match() {
        let gouge = |setup: &str, frame, z| Finding {
            setup: Some(setup.into()),
            op: Some(format!("{setup}-finish")),
            line: Some(12),
            at: Some(At {
                frame,
                xyz: [1.0, 2.0, z],
            }),
            ..Finding::new(code::GOUGE, Class::Gouge, Severity::Error)
        };
        let held = |finding: &Finding| HeldBy {
            cause: HoldCause::Finding {
                finding: finding.into(),
            },
            text: finding.text(),
        };
        let fixture = HeldBy {
            cause: HoldCause::Blocker {
                kind: "fixture".into(),
                target: Default::default(),
            },
            text: "A fixture overlaps the stock".into(),
        };
        let high = gouge("top", Frame::Setup, -1.0);
        let low = gouge("top", Frame::Setup, -4.0);
        let under = gouge("bottom", Frame::Part, -1.0);
        assert!(high.text() == low.text() && low.text() == under.text());
        let decisions = [
            decision("top", vec![held(&high), held(&low), fixture.clone()]),
            decision("bottom", vec![held(&under), fixture.clone()]),
            decision("side", Vec::new()),
        ];
        let error = Error::Blocked(decisions.iter().filter_map(HeldSetup::of).collect());
        let Error::Blocked(blocked) = &error else {
            unreachable!()
        };
        let setups: Vec<_> = blocked.iter().map(|held| held.setup.as_str()).collect();
        assert_eq!(setups, ["top", "bottom"]);
        assert_eq!(blocked[0].holds, decisions[0].holds);
        assert_eq!(blocked[1].holds, decisions[1].holds);
        let lines: Vec<_> = blocked.iter().flat_map(HeldSetup::lines).collect();
        let cut = high.text();
        assert_eq!(
            lines,
            [
                format!(
                    "Setup top: {cut} in top-finish on line 12 at X 1.000, Y 2.000, Z -1.000 mm"
                ),
                format!(
                    "Setup top: {cut} in top-finish on line 12 at X 1.000, Y 2.000, Z -4.000 mm"
                ),
                "Setup top: A fixture overlaps the stock".into(),
                format!(
                    "Setup bottom: {cut} in bottom-finish on line 12 at X 1.000, Y 2.000, Z -1.000 mm in part coordinates"
                ),
                "Setup bottom: A fixture overlaps the stock".into(),
            ]
        );
        assert_eq!(
            error.to_string(),
            format!("Posting is blocked: {}", lines.join("; "))
        );
        assert_eq!(error.code(), "blocked");
        assert_eq!(
            Error::Blocked(Vec::new()).to_string(),
            format!("Posting is blocked: {}", chipwise_cam::NO_TOOLPATHS)
        );
    }
}
