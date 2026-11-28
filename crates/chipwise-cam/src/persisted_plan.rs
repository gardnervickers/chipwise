//! Checked plan snapshots for restarting the local workbench.

use std::{borrow::Cow, io::Write, sync::OnceLock};

use camlib::motion::Event;
use chipwise_post::{PostOptions, Program};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{ExportEligibility, Job, Planned, SetupProgram, verification::CheckedPlan};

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
    entry_ranges: Cow<'a, [crate::finish_entry::OperationRange]>,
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
                    entry_ranges: Cow::Borrowed(&setup.entry_ranges),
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
        let programs = snapshot
            .programs
            .into_iter()
            .map(|setup| {
                let program = setup.program.into_owned();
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
                let audited_motions = setup.entry_ranges.iter().try_fold(0, |start, entry| {
                    (entry.motions.start == start && entry.motions.end > start)
                        .then_some(entry.motions.end)
                });
                if motions.is_empty()
                    || !motions.windows(2).all(|pair| pair[0].id < pair[1].id)
                    || program
                        .operations
                        .iter()
                        .any(|range| range.start > range.end || range.end > motions.len() as u64)
                    || audited_motions != Some(motions.len())
                {
                    return Err(invalid("invalid cached program motion ranges"));
                }
                Ok(SetupProgram {
                    setup: setup.setup.into_owned(),
                    work_offset: setup.work_offset.into_owned(),
                    motions,
                    operations: program.operations.clone(),
                    entry_ranges: setup.entry_ranges.into_owned(),
                    program,
                    // The checked reports carry reference readback evidence. The
                    // workbench generates actual output for the requested post options.
                    posted: None,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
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
}
