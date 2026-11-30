//! Checked plan snapshots for restarting the local workbench.

use std::{borrow::Cow, collections::BTreeMap, io::Write, sync::OnceLock};

use camlib::motion::Event;
use chipwise_post::{PostOptions, Program};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    ExportEligibility, Job, Planned, SetupProgram, force_limit::TransitionEvidence,
    verification::CheckedPlan,
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CachedPlan<'a> {
    job: Cow<'a, Job>,
    plan: Cow<'a, Value>,
    setup_geometry: Cow<'a, Value>,
    programs: Vec<CachedProgram<'a>>,
    operation_outcomes: Cow<'a, [Value]>,
    warnings: Cow<'a, [String]>,
    export: Cow<'a, ExportEligibility>,
    readiness: Cow<'a, Value>,
    post_options: Cow<'a, PostOptions>,
    stock_preview: Cow<'a, Value>,
    checked_reports: Cow<'a, [Value]>,
    checked_blockers: Cow<'a, [String]>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CachedProgram<'a> {
    setup: Cow<'a, str>,
    work_offset: Cow<'a, str>,
    program: Cow<'a, Program>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    transition_bounds: Cow<'a, BTreeMap<String, TransitionEvidence>>,
}

impl Planned {
    /// Write an already checked native plan for a future workbench session.
    /// Execution checkpoints stay with the planner that performed the cuts.
    pub fn write_cache(&self, writer: impl Write) -> Result<(), serde_json::Error> {
        let verified = self.verification.get().ok_or_else(|| {
            <serde_json::Error as serde::ser::Error>::custom("plan has not been verified")
        })?;
        let snapshot = CachedPlan {
            job: Cow::Borrowed(&self.job),
            plan: Cow::Borrowed(&self.plan),
            setup_geometry: Cow::Borrowed(&self.setup_geometry),
            programs: self
                .programs
                .iter()
                .map(|setup| CachedProgram {
                    setup: Cow::Borrowed(&setup.setup),
                    work_offset: Cow::Borrowed(&setup.work_offset),
                    program: Cow::Borrowed(&setup.program),
                    transition_bounds: Cow::Borrowed(&setup.transition_bounds),
                })
                .collect(),
            operation_outcomes: Cow::Borrowed(&self.operation_outcomes),
            warnings: Cow::Borrowed(&self.warnings),
            export: Cow::Borrowed(&self.export),
            readiness: Cow::Borrowed(&self.readiness),
            post_options: Cow::Borrowed(&self.effective_post_options),
            stock_preview: Cow::Borrowed(self.sampled_stock()),
            checked_reports: Cow::Borrowed(&verified.reports),
            checked_blockers: Cow::Borrowed(&verified.blocking_reasons),
        };
        serde_json::to_writer(writer, &snapshot)
    }

    /// Restore a checked plan from a validated cache entry for this engine build.
    /// Posting uses the original native program, including the ordered events.
    pub fn read_cache(bytes: &[u8]) -> Result<Self, serde_json::Error> {
        let snapshot: CachedPlan<'_> = serde_json::from_slice(bytes)?;
        let invalid = |reason| <serde_json::Error as serde::de::Error>::custom(reason);
        if !snapshot.plan["setups"].is_array()
            || !snapshot.setup_geometry["setups"].is_array()
            || !snapshot.stock_preview["setups"].is_array()
            || !snapshot.readiness["blockers"].is_array()
            || snapshot
                .checked_reports
                .iter()
                .any(|report| !report["setup"].is_string() || !report["problems"].is_array())
        {
            return Err(invalid("invalid cached plan documents"));
        }
        let mut programs = snapshot
            .programs
            .into_iter()
            .map(|setup| {
                let mut program = setup.program.into_owned();
                let transition_bounds = setup.transition_bounds.into_owned();
                // The execution stream duplicates committed motions and operation
                // ranges for the workbench. Store them once, in the native program.
                let motions: Vec<_> = program
                    .events
                    .iter()
                    .filter_map(|event| match event {
                        Event::Motion { motion } => Some(motion.clone()),
                        _ => None,
                    })
                    .collect();
                if motions.is_empty()
                    || !motions.windows(2).all(|pair| pair[0].id < pair[1].id)
                    || program
                        .operations
                        .iter()
                        .any(|range| range.start > range.end || range.end > motions.len() as u64)
                {
                    return Err(invalid("invalid cached program motion ranges"));
                }
                if transition_bounds.keys().any(|id| {
                    !program.operations.iter().any(|range| &range.id == id)
                        || !snapshot.job.operations.iter().any(|op| {
                            &op.id == id
                                && op.enabled
                                && op.max_cutting_force_n.is_some()
                                && op.setup == setup.setup.as_ref()
                        })
                }) {
                    return Err(invalid("invalid cached force transition evidence"));
                }
                program.force_limited = transition_bounds.keys().cloned().collect();
                Ok(SetupProgram {
                    setup: setup.setup.into_owned(),
                    work_offset: setup.work_offset.into_owned(),
                    motions,
                    operations: program.operations.clone(),
                    program,
                    // The checked reports carry reference readback evidence. The
                    // workbench generates actual output for the requested post options.
                    posted: None,
                    transition_bounds,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        crate::force_application::refresh_post_prefixes(&mut programs);
        Ok(Self {
            job: snapshot.job.into_owned(),
            plan: snapshot.plan.into_owned(),
            setup_geometry: snapshot.setup_geometry.into_owned().into(),
            programs,
            operation_outcomes: snapshot.operation_outcomes.into_owned(),
            warnings: snapshot.warnings.into_owned(),
            export: snapshot.export.into_owned(),
            readiness: snapshot.readiness.into_owned(),
            effective_post_options: snapshot.post_options.into_owned(),
            simulations: Vec::new(),
            stock_preview: OnceLock::from(snapshot.stock_preview.into_owned()),
            explicit_problems: Vec::new(),
            verification: OnceLock::from(CheckedPlan {
                reports: snapshot.checked_reports.into_owned(),
                blocking_reasons: snapshot.checked_blockers.into_owned(),
                posts: Default::default(),
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Planner, analyse_step, simulate, simulation_preview};

    #[test]
    fn checked_plan_snapshot_round_trips_native_program_and_verification() {
        let part = analyse_step(include_bytes!(
            "../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let planned = Planner::default()
            .plan_preview(&part, Job::default())
            .unwrap();
        assert!(planned.write_cache(Vec::new()).is_err());
        let checked = simulate(&planned);
        let mut bytes = Vec::new();
        planned.write_cache(&mut bytes).unwrap();
        let restored = Planned::read_cache(&bytes).unwrap();
        assert!(!planned.programs.is_empty());
        assert!(restored.simulations.is_empty());
        assert_eq!(
            serde_json::to_value(&restored).unwrap(),
            serde_json::to_value(&planned).unwrap()
        );
        assert_eq!(simulate(&restored), checked);
        assert_eq!(simulation_preview(&restored), simulation_preview(&planned));
        for (restored_program, original_program) in restored.programs.iter().zip(&planned.programs)
        {
            let post = chipwise_post::lookup(&planned.job.postprocessor).unwrap();
            assert_eq!(
                post.post(&restored_program.program, &restored.effective_post_options)
                    .unwrap()
                    .text,
                post.post(&original_program.program, &planned.effective_post_options)
                    .unwrap()
                    .text,
            );
        }
    }

    #[test]
    fn checked_force_snapshot_preserves_transition_evidence_and_posted_policy() {
        let part = analyse_step(include_bytes!("../../../cam/samples/bracket.step")).unwrap();
        let nominal = Planner::default()
            .plan_preview(&part, Job::default())
            .unwrap();
        let id = &nominal
            .job
            .operations
            .iter()
            .find(|op| op.kind == "roughing" && op.status.as_deref() == Some("generated"))
            .unwrap()
            .id;
        let limit = 1000.;
        let capped = nominal.force_limited_preview(id, limit).unwrap().unwrap();
        simulate(&capped);
        let mut bytes = Vec::new();
        capped.write_cache(&mut bytes).unwrap();
        let restored = Planned::read_cache(&bytes).unwrap();
        let rebound = crate::force_limit::verify(&restored, id, limit).unwrap();
        assert!(rebound.transitions.is_some() && rebound.peak_n <= limit);
        let post = chipwise_post::lookup(&restored.job.postprocessor).unwrap();
        for (saved, original) in restored.programs.iter().zip(&capped.programs) {
            assert_eq!(saved.program.force_limited, original.program.force_limited);
            assert_eq!(
                saved.program.force_stock_prefix,
                original.program.force_stock_prefix
            );
            assert_eq!(
                post.post(&saved.program, &restored.effective_post_options)
                    .unwrap()
                    .text,
                post.post(&original.program, &capped.effective_post_options)
                    .unwrap()
                    .text,
            );
        }
    }
}
