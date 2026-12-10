//! Output: the verified NC program of each setup.

use std::collections::{BTreeMap, BTreeSet};

use chipwise_finding::Finding;

use crate::{
    Document, Engine, Error, Plan,
    post::{
        PostHeader, clean_stem, lookup, post_setup_reusing, program_file_name, program_identity,
        program_number, setup_index, tcp_options,
    },
    release::{self, Problem},
    verify::Verification,
};

/// What to post.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct PostRequest {
    /// File name without its extension. The part's file name when `None`.
    pub file_stem: Option<String>,
    /// [Finding::id] of each finding the operator accepted. Only a finding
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
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Posted {
    pub files: Vec<ProgramFile>,
    pub held: Vec<HeldSetup>,
}

impl Engine {
    /// Write each setup's program with the job's post.
    ///
    /// Only what was replayed is released: the verification must be of this
    /// plan and this revision, and each program must be the one its setup's
    /// replay decoded. A setup is held while something in it or in the plan
    /// holds it ([release]); the other setups are posted. A toolpath the
    /// planner left out is not in the program. [Error::Blocked] when every
    /// setup is held.
    pub fn post(
        &self,
        document: &Document,
        plan: &Plan,
        verification: &Verification,
        request: &PostRequest,
    ) -> Result<Posted, Error> {
        if plan.rev() != document.rev()
            || verification.rev() != document.rev()
            || !verification.covers(plan)
        {
            return Err(Error::Stale);
        }
        let planned = plan.planned();
        let mut holds = release::plan_holds(planned);
        holds.extend(
            verification
                .findings()
                .filter(|finding| {
                    let problem = Problem::of(finding);
                    let accepted =
                        release::can_accept(&problem) && request.accepted.contains(&finding.id());
                    release::blocks_post(&problem.accepted(accepted))
                })
                .map(|finding: &Finding| release::Hold::new(finding.setup.clone(), finding.text())),
        );
        let held: Vec<_> = verification
            .setups()
            .iter()
            .filter_map(|simulation| {
                let reasons: Vec<_> = holds
                    .iter()
                    .filter(|hold| hold.holds(simulation.setup()))
                    .map(|hold| hold.text.clone())
                    .collect();
                (!reasons.is_empty()).then(|| HeldSetup {
                    setup: simulation.setup().to_owned(),
                    reasons,
                })
            })
            .collect();
        if !held.is_empty() && held.len() == verification.setups().len() {
            let mut reasons: Vec<_> = holds.into_iter().map(|hold| hold.text).collect();
            reasons.dedup();
            return Err(Error::Blocked(reasons));
        }
        let dialect = lookup(&planned.job.postprocessor).map_err(Error::Post)?;
        let options = tcp_options(planned, None).map_err(Error::Post)?;
        let stem = clean_stem(
            request
                .file_stem
                .as_deref()
                .unwrap_or_else(|| stem_of(&planned.job.step.filename)),
        );
        let mut operation_names: BTreeMap<_, _> = planned
            .job
            .operations
            .iter()
            .filter(|operation| !operation.name.is_empty())
            .map(|operation| (operation.id.clone(), operation.name.clone()))
            .collect();
        // A visit of a multi-orientation operation goes by that operation's name.
        for (visit, parent) in &planned.visit_of {
            if let Some(name) = operation_names.get(parent).cloned() {
                operation_names.insert(visit.clone(), name);
            }
        }
        let several = verification.setups().len() > 1;
        let mut files = Vec::new();
        for simulation in verification.setups() {
            if held.iter().any(|setup| setup.setup == simulation.setup()) {
                continue;
            }
            let replay = simulation.replay();
            let program = planned
                .programs
                .iter()
                .find(|program| program.setup == simulation.setup())
                .ok_or(Error::Stale)?;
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
                replay.lowering.as_ref(),
            )
            .map_err(|error| Error::Post(error.to_string()))?;
            if replay.program.as_deref() != Some(program_identity(&posted.text).as_str()) {
                return Err(Error::Post(format!(
                    "The program of setup {} is not the one that was verified.",
                    simulation.setup()
                )));
            }
            files.push(ProgramFile {
                setup: simulation.setup().to_owned(),
                name: program_file_name(&stem, dialect.file_extension(), several.then_some(index)),
                text: posted.text,
            });
        }
        Ok(Posted { files, held })
    }
}

fn stem_of(filename: &str) -> &str {
    match filename.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ if filename.is_empty() => "program",
        _ => filename,
    }
}
