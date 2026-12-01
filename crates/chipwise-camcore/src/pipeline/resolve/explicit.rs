use std::collections::HashSet;

use chipwise_toolpath::{Feed, MoveKind, PoseSample};
use rayon::prelude::*;

use super::{PassResolver, PlanError, Stage, fixed_cut_chord, linear_move, pose, stats};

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
        const CHUNK: usize = 512;

        let chord_count = samples.len().saturating_sub(1);
        let mut certified = vec![false; chord_count];
        let mut cuts = HashSet::new();
        let retraces: Vec<_> = samples
            .windows(2)
            .map(|pair| {
                let [from, to] = [&pair[0], &pair[1]];
                let Some(key) = fixed_cut_chord(from, to) else {
                    return false;
                };
                if to.kind.is_cutting() {
                    cuts.insert(key);
                }
                to.kind == MoveKind::Link && to.feed != Feed::Rapid && cuts.contains(&key)
            })
            .collect();
        let level = self.planar_clearance.for_path(self.context.env, samples);
        let enabled = stats::enabled();
        let checks: Vec<_> = certified
            .par_chunks_mut(CHUNK)
            .enumerate()
            .map(|(i, certified)| {
                let start = i * CHUNK;
                let end = start + certified.len();
                stats::measure(enabled, || {
                    let samples = &samples[start..=end];
                    let retraces = &retraces[start..end];
                    if let Some(level) = &level {
                        let mut open_probes_clear =
                            self.checker.open_probe_checker(samples[0].axis);
                        for ((clear, &retrace), pair) in
                            certified.iter_mut().zip(retraces).zip(samples.windows(2))
                        {
                            let [from, to] = [pair[0].tip, pair[1].tip];
                            *clear = !retrace
                                && level.segment_clear(from, to)
                                && (!level.has_open_boundary
                                    || open_probes_clear(
                                        from.midpoint(to),
                                        from.distance(to) * 0.5,
                                    ));
                        }
                        stats::record(|work| {
                            work.planar_path_chords += certified.iter().filter(|&&ok| ok).count();
                        });
                    }
                    self.bound_batch(samples, retraces, certified)
                })
            })
            .collect();
        for (result, work) in checks {
            stats::record(|total| total.merge(work));
            result?;
        }
        Ok(certified)
    }

    fn bound_batch(
        &self,
        samples: &[PoseSample],
        retraces: &[bool],
        certified: &mut [bool],
    ) -> Result<(), PlanError> {
        const MAX_CHORDS: usize = 64;
        const MAX_TRAVEL: f64 = 0.75;

        let mut start = 0;
        while start < certified.len() {
            self.context
                .env
                .cancellation
                .check(&self.context.job.op, Stage::Clearance)?;
            if certified[start] || retraces[start] {
                // The forward resolver still requires a checked earlier
                // instance before allowing any fed retrace to reuse it.
                start += 1;
                continue;
            }
            let mut end = start;
            let mut travel = 0.0;
            let mut scale: f64 = 1.0;
            while end < certified.len()
                && !certified[end]
                && !retraces[end]
                && end - start < MAX_CHORDS
            {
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
            let batched = if end - start >= 2 {
                let poses = [start, end].map(|index| (samples[index].tip, samples[index].axis));
                // Every point of the assembly translates by the tool-tip
                // displacement at a fixed axis. Total chord length bounds
                // all those displacements even on a returning path.
                let roundoff = 32.0 * f64::EPSILON * scale * (end - start) as f64;
                stats::record(|work| work.bounded_path_checks += 1);
                self.checker
                    .path_clear(&poses, &[travel + roundoff])
                    .is_ok()
            } else {
                false
            };
            end = end.max(start + 1);
            if batched {
                certified[start..end].fill(true);
            } else {
                for i in start..end {
                    certified[i] = self.explicit_chord_clear(&samples[i], &samples[i + 1])?;
                }
            }
            start = end;
        }
        Ok(())
    }
}
