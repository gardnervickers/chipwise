//! Apply a pass-wide accessibility field to the primary contact samples.

use std::time::Instant;

use chipwise_contact::{
    Locator,
    clearance::{AccessPoint, accessibility_map},
};
use chipwise_toolpath::PoseSample;

use crate::{
    axis::{
        AccessGuideSample, AccessRefusal, AccessRefusalReason, AccessibleOptions, PassPoint,
        accessible::{Layer, choose, chord_reachable, proposals},
    },
    pipeline::precedence::GuideCast,
};

use super::{
    Located, PassResolver, PlanError, SplitReason, Stage, WorkGeometry, WorkPass, policy_point,
    request, stats,
};

pub(super) struct AccessChanges {
    pub changed: Vec<bool>,
    pub skipped: Vec<Option<AccessRefusalReason>>,
    pub refusals: Vec<AccessRefusal>,
}

impl AccessChanges {
    pub(super) fn refuse_edge(
        &mut self,
        pass: u32,
        sample: usize,
        point: PassPoint,
        reason: AccessRefusalReason,
    ) -> SplitReason {
        self.refusals.push(AccessRefusal {
            pass: Some(pass),
            sample,
            guide_parameter: point.guide_parameter,
            location: point.guide,
            reason,
            incoming: true,
        });
        SplitReason::Accessibility { reason }
    }
}

impl PassResolver<'_, '_, '_> {
    pub(super) fn access(
        &self,
        work: &WorkPass,
        located: &mut Located,
        locator: Option<&Locator<'_>>,
        options: AccessibleOptions,
    ) -> Result<f64, PlanError> {
        let job = self.context.job;
        let env = self.context.env;
        let (WorkGeometry::Guide(_), Some(parameters)) =
            (&work.geometry, &located.guide_parameters)
        else {
            return Ok(0.0);
        };
        let limit = job.policy.tilt_limit();
        let allowed = |sample: &PoseSample| {
            env.admissible.contains(sample.axis, 1.0e-12)
                && limit
                    .as_ref()
                    .is_none_or(|set| set.contains(sample.axis, 1.0e-12))
        };
        let machine = env.admissible.machine();
        let mut primary = Vec::with_capacity(located.samples.len());
        let mut points = Vec::with_capacity(located.samples.len());
        let mut casts = Vec::with_capacity(located.samples.len());
        for (i, (&parameter, sample)) in parameters.iter().zip(&located.samples).enumerate() {
            env.cancellation.check(&job.op, Stage::AxisPolicy)?;
            let previous_axis = i.checked_sub(1).map(|i| located.samples[i].axis);
            let normal = located.policy_normals.get(i).copied().flatten();
            let Some((point, projection)) =
                policy_point(work, job, Some(parameter), sample, previous_axis, normal)?
            else {
                return Ok(0.0);
            };
            let (contact_point, normal) = sample
                .contact
                .as_ref()
                .map_or((sample.tip, point.chart_normal), |contact| {
                    (contact.point, contact.normal)
                });
            points.push(AccessPoint {
                point: contact_point,
                normal,
                tip_offset: Some(sample.tip - contact_point),
            });
            let normal_ok = normal.angle_to(&sample.axis) <= options.map.max_angle;
            primary
                .push(allowed(sample) && normal_ok && self.access_pose_clear(sample, projection)?);
            casts.push((point, projection));
        }
        let split_before: Vec<_> = std::iter::once(false)
            .chain(located.splits.iter().map(Option::is_some))
            .collect();
        let rate_ok = located
            .samples
            .windows(2)
            .zip(parameters.windows(2))
            .enumerate()
            .all(|(i, (pair, interval))| {
                split_before[i + 1]
                    || options.can_turn(
                        pair[0].axis,
                        pair[1].axis,
                        interval[1] - interval[0],
                        pair[0].tip.distance(pair[1].tip),
                    ) && chord_reachable(
                        pair[0].axis,
                        pair[1].axis,
                        env.admissible,
                        limit.as_ref(),
                    )
            });
        if primary.iter().all(|&clear| clear) && rate_ok {
            return Ok(0.0);
        }
        let map_start = Instant::now();
        let maps = accessibility_map(env.scene, env.assembly, &points, &options.map)
            .map_err(|error| PlanError::contact(&job.op, Stage::AxisPolicy, None, error))?;
        let map_ms = map_start.elapsed().as_secs_f64() * 1_000.0;
        for map in &maps {
            stats::record(|work| {
                work.access_cells_tested += map.counters.cells_tested;
                work.access_cells_refined += map.counters.cells_refined;
                work.access_cells_pruned += map.counters.cells_pruned;
                work.access_cells_reused += map.counters.cells_reused;
            });
        }
        let mut rows = Vec::with_capacity(maps.len());
        let mut resolved = Vec::with_capacity(maps.len());
        for (i, (map, &(point, projection))) in maps.iter().zip(&casts).enumerate() {
            env.cancellation.check(&job.op, Stage::AxisPolicy)?;
            let sample = &located.samples[i];
            let guide = AccessGuideSample {
                guide: point.guide,
                guide_parameter: point.guide_parameter,
                request: request(job, env, &point)?,
            };
            let alternatives =
                proposals(map, guide.request, env.admissible, limit.as_ref(), options);
            let has_directions = !alternatives.candidates.is_empty();
            let mut layer = Layer::new(guide, alternatives.reason);
            let mut poses = Vec::new();
            if primary[i] {
                layer.add(sample.tip, sample.axis, machine);
            }
            for candidate in alternatives.candidates {
                if candidate.axis == sample.axis {
                    continue;
                }
                let candidate =
                    self.try_relocate(sample, &point, candidate.axis, locator, projection)?;
                if let Some((candidate, normal)) = candidate
                    && (candidate.contact.is_some() || sample.contact.is_none())
                    && candidate
                        .contact
                        .as_ref()
                        .map_or(point.chart_normal, |hit| hit.normal)
                        .angle_to(&candidate.axis)
                        <= options.map.max_angle
                    && self.access_pose_clear(&candidate, projection)?
                {
                    layer.add(candidate.tip, candidate.axis, machine);
                    poses.push((candidate, normal));
                }
            }
            if layer.is_empty() && poses.is_empty() && !primary[i] && has_directions {
                // Keep the distinction when the intersection itself was
                // empty. A relocated pose with an inverse miss is also an
                // admissibility refusal.
                layer.reason = AccessRefusalReason::NoAccess;
            }
            rows.push(layer);
            resolved.push(poses);
        }
        let selected = choose(
            &rows,
            env.admissible,
            limit.as_ref(),
            options,
            &split_before,
        );
        let mut changes = AccessChanges {
            changed: vec![false; located.samples.len()],
            skipped: vec![None; located.samples.len()],
            refusals: selected.refusals,
        };
        for refusal in &mut changes.refusals {
            refusal.pass = Some(work.info.id);
            if refusal.incoming {
                if let Some(i) = refusal.sample.checked_sub(1) {
                    located.splits[i] = Some(SplitReason::Accessibility {
                        reason: refusal.reason,
                    });
                }
            } else {
                changes.skipped[refusal.sample] = Some(refusal.reason);
            }
        }
        for piece in selected.pieces {
            for (i, axis) in piece.samples.zip(piece.axes) {
                if located.samples[i].axis != axis
                    && let Some((sample, normal)) =
                        resolved[i].iter().find(|(sample, _)| sample.axis == axis)
                {
                    located.samples[i] = sample.clone();
                    if let Some(cached) = located.policy_normals.get_mut(i) {
                        *cached = *normal;
                    }
                    changes.changed[i] = true;
                }
            }
        }
        located.access = Some(changes);
        Ok(map_ms)
    }

    fn access_pose_clear(
        &self,
        sample: &PoseSample,
        projection: GuideCast,
    ) -> Result<bool, PlanError> {
        if self.avoids.is_some() && self.avoid_pose(sample, Stage::AxisPolicy)?.is_some() {
            return Ok(false);
        }
        if !matches!(projection, GuideCast::CheckOnly) && sample.contact.is_none() {
            return Ok(false);
        }
        Ok(
            self.pose_clear(&self.pose_report(sample, Stage::AxisPolicy)?)
                && self.machine_pose(sample).is_none(),
        )
    }
}
