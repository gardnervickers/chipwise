use chipwise_toolpath::PoseSample;

use super::{PassResolver, PlanError, Stage, linear_move, pose, stats};

impl PassResolver<'_, '_, '_> {
    pub(super) fn explicit_chord_clear(
        &self,
        from: &PoseSample,
        to: &PoseSample,
    ) -> Result<bool, PlanError> {
        let motion = linear_move(
            self.context.job,
            self.context.env,
            Stage::Clearance,
            pose(from),
            pose(to),
        )?;
        // Reuse the prepared assembly and check both rules in one traversal.
        // If the combined bound is inconclusive, the caller still runs the
        // original independent sweeps and reports their diagnostics.
        stats::record(|work| work.bounded_path_checks += 1);
        Ok(self.checker.move_clear(&motion))
    }

    /// Check runs of explicit, fixed-axis lines with a shared travel bound.
    /// A failed envelope is inconclusive. Its constituent chords go through
    /// the ordinary checks, which identify the precise failing location.
    pub(super) fn bound_explicit_path(
        &self,
        samples: &[PoseSample],
    ) -> Result<Vec<bool>, PlanError> {
        const MAX_CHORDS: usize = 64;
        const MAX_TRAVEL: f64 = 0.75;

        let chord_count = samples.len().saturating_sub(1);
        let mut certified = vec![false; chord_count];
        let mut start = 0;
        while start < chord_count {
            self.context
                .env
                .cancellation
                .check(&self.context.job.op, Stage::Clearance)?;
            let mut end = start;
            let mut travel = 0.0;
            let mut scale: f64 = 1.0;
            while end < chord_count && end - start < MAX_CHORDS {
                let from = samples[end].tip;
                let to = samples[end + 1].tip;
                let length = from.distance(to);
                if travel + length > MAX_TRAVEL {
                    break;
                }
                travel += length;
                scale = scale.max(from.abs().max(to.abs()).max_element());
                end += 1;
            }
            if end - start >= 2 {
                let poses = [start, end].map(|index| (samples[index].tip, samples[index].axis));
                // Every point of the assembly translates by the tool-tip
                // displacement at a fixed axis. Total chord length bounds
                // all those displacements even on a returning path.
                let roundoff = 32.0 * f64::EPSILON * scale * (end - start) as f64;
                stats::record(|work| work.bounded_path_checks += 1);
                if self
                    .checker
                    .path_clear(&poses, &[travel + roundoff])
                    .is_ok()
                {
                    certified[start..end].fill(true);
                }
            }
            start = end.max(start + 1);
        }
        Ok(certified)
    }
}
