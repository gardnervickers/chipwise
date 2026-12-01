//! Batch independent motions while retaining per-motion reports and work counts.

use chipwise_contact::{
    ClearanceScene, ContactError, PoseCurve, SweepOptions, swept_clearance_batch, swept_gouge_batch,
};
use chipwise_cutter::Assembly;

use super::{PlanWork, resolve::bad_parameter};

pub(crate) enum SweepBlock {
    Collision(f64),
    Gouge(f64),
}

impl SweepBlock {
    pub(crate) fn parameter(self) -> f64 {
        match self {
            Self::Collision(s) | Self::Gouge(s) => s,
        }
    }
}

pub(crate) type MotionCheck = (Result<Option<SweepBlock>, ContactError>, PlanWork);

/// Only motions that clear assembly collision go on to check cutting gouge.
/// The caller accounts for work when it consumes each result.
pub(crate) fn scene_sweeps<C: PoseCurve>(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    curves: &[C],
    options: SweepOptions,
    gouge_tolerance: f64,
) -> Vec<MotionCheck> {
    if curves.is_empty() {
        return Vec::new();
    }
    let mut gouge_inputs = Vec::new();
    let mut results: Vec<_> = swept_clearance_batch(scene, assembly, curves, options)
        .into_iter()
        .zip(curves)
        .enumerate()
        .map(|(i, (report, curve))| match report {
            Err(error) => (Err(error), PlanWork::default()),
            Ok(report) => {
                let block = bad_parameter(report.status).map(SweepBlock::Collision);
                if block.is_none() {
                    gouge_inputs.push((i, curve));
                }
                (
                    Ok(block),
                    PlanWork {
                        swept_checks: 1,
                        sweep_evaluations: report.evaluations,
                        ..PlanWork::default()
                    },
                )
            }
        })
        .collect();
    if !gouge_inputs.is_empty() {
        let gouge_curves: Vec<_> = gouge_inputs.iter().map(|&(_, curve)| curve).collect();
        let reports = swept_gouge_batch(
            scene,
            assembly,
            &gouge_curves,
            SweepOptions {
                tolerance: gouge_tolerance,
                ..options
            },
        );
        for ((i, _), report) in gouge_inputs.into_iter().zip(reports) {
            let (outcome, work) = &mut results[i];
            *outcome = report.map(|report| {
                work.swept_checks += 1;
                work.sweep_evaluations += report.evaluations;
                bad_parameter(report.status).map(SweepBlock::Gouge)
            });
        }
    }
    results
}
