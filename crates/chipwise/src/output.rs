//! Output: the verified NC program of each setup.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    Document, Engine, Error, Plan,
    post::{
        PostHeader, clean_stem, failure_finding, lookup, post_setup_reusing, program_file_name,
        program_number, resolved_options, setup_index,
    },
    release::{self, Candidate, ReplayEvidence, SetupDecision},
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

/// A setup whose program is held, and what holds it, one line each.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct HeldSetup {
    pub setup: String,
    pub reasons: Vec<String>,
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
    /// toolpaths from the plan. Returns [Error::Blocked] when every setup
    /// is held.
    pub fn post(
        &self,
        document: &Document,
        plan: &Plan,
        verification: &Verification,
        request: &PostRequest,
    ) -> Result<Posted, Error> {
        let posted = self.evaluate_post(document, plan, verification, request)?;
        if posted.files.is_empty() {
            let mut reasons = posted
                .held
                .into_iter()
                .flat_map(|held| held.reasons)
                .collect::<Vec<_>>();
            reasons.dedup();
            if reasons.is_empty() {
                reasons.push(chipwise_cam::NO_TOOLPATHS.to_owned());
            }
            return Err(Error::Blocked(reasons));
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
                release::decide(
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
                    held.push(HeldSetup {
                        setup: program.setup.clone(),
                        reasons: decision.reasons.clone(),
                    });
                }
                decisions.push(decision);
                continue;
            }
            let index = setup_index(planned, program);
            let number = program_number(planned.effective_post_options.program_number, index)
                .map_err(Error::Post)?;
            let posted = post_setup_reusing(
                document.part().inner(),
                planned,
                program,
                dialect.as_ref(),
                &options,
                PostHeader {
                    number,
                    comment: None,
                    operation_names: &operation_names,
                },
                replay.and_then(|r| r.lowering.as_ref()),
            )
            .map_err(|error| failure_finding(&error, program));
            let decision = assess(match &posted {
                Ok(candidate) => Candidate::Posted(candidate),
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
                    text: posted.expect("eligible program").text,
                });
            } else {
                held.push(HeldSetup {
                    setup: program.setup.clone(),
                    reasons: decision.reasons.clone(),
                });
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
