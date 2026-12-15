//! Preserve analytic chart runs and optionally fit checked contact polylines.

use std::ops::Range;

use chipwise_contact::PoseCurve;
use chipwise_geom::Unit3;
use chipwise_geom::{
    Curve3, Polyline3,
    plane2d::fit::fit_arcs_3d_reported,
    tolerance::{ToleranceStage, ToleranceUse},
};
use chipwise_toolpath::PoseSample;

use super::{
    FixedAxisCurve, PassResolver, PlanError, PlanWork, ResolveCtx, ResolvedPass, Stage, WorkGuide,
    record, scene_sweeps, stats,
};
type FittedRun = (Vec<(usize, Curve3)>, f64);
type JoinCandidate = (Range<usize>, Curve3, Unit3);
type CheckedJoin = (Result<Option<Curve3>, PlanError>, PlanWork);

fn apply_curves(piece: &mut ResolvedPass, chords: Vec<(usize, Curve3)>) {
    let indices = std::iter::once(0).chain(chords.iter().map(|(i, _)| *i));
    piece.samples = indices.clone().map(|i| piece.samples[i].clone()).collect();
    if let Some(parameters) = &mut piece.guide_parameters {
        *parameters = indices.clone().map(|i| parameters[i]).collect();
    }
    if !piece.axis_decisions.is_empty() {
        piece.axis_decisions = indices.clone().map(|i| piece.axis_decisions[i]).collect();
    }
    if !piece.off_contact.is_empty() {
        piece.off_contact = indices.map(|i| piece.off_contact[i]).collect();
    }
    piece.curves = chords.into_iter().map(|(_, curve)| curve).collect();
    for (sample, curve) in piece.samples.iter_mut().skip(1).zip(&piece.curves) {
        if sample.tip != curve.end() {
            sample.tip = curve.end();
            sample.contact = None;
            sample.tag.source.clear();
        }
    }
}

impl PassResolver<'_, '_, '_> {
    fn prepare_checked_curve(
        &self,
        curve: Curve3,
        axis: Unit3,
        stage: Stage,
        depth: f64,
        check_only: bool,
    ) -> Result<Option<FixedAxisCurve>, PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        env.cancellation.check(&job.op, stage)?;
        if curve
            .validate(super::super::validation_options(env).continuity)
            .is_err()
        {
            return Ok(None);
        }
        let motion = FixedAxisCurve::new(curve, axis);
        if self.has_filters && self.selection_chord(&motion, depth, check_only).is_some() {
            return Ok(None);
        }
        Ok(Some(motion))
    }

    fn checked_curve(
        &self,
        curve: Curve3,
        axis: Unit3,
        stage: Stage,
        depth: f64,
        check_only: bool,
    ) -> Result<bool, PlanError> {
        let Some(motion) = self.prepare_checked_curve(curve, axis, stage, depth, check_only)?
        else {
            return Ok(false);
        };
        self.motion_gouge_bound(&motion, stage, self.context.env.tolerance.total())
            .map(|bound| bound.is_some())
    }

    fn check_chart_joins(&self, candidates: &[JoinCandidate], depth: f64) -> Vec<CheckedJoin> {
        let stage = Stage::Clearance;
        let enabled = stats::enabled();
        if candidates.len() < 2 || self.avoids.is_some() {
            // Keep the original clearance, avoid-zone, gouge ordering for
            // diagnostics when an avoid scene is present.
            return candidates
                .iter()
                .map(|&(_, curve, axis)| {
                    stats::measure(enabled, || {
                        self.checked_curve(curve, axis, stage, depth, true)
                            .map(|clear| clear.then_some(curve))
                    })
                })
                .collect();
        }
        let prepared: Vec<_> = candidates
            .iter()
            .map(|&(_, curve, axis)| {
                stats::measure(enabled, || {
                    self.prepare_checked_curve(curve, axis, stage, depth, true)
                })
            })
            .collect();
        let ResolveCtx { job, env, sweep } = self.context;
        let mut reports = {
            let motions: Vec<_> = prepared
                .iter()
                .filter_map(|(motion, _)| motion.as_ref().ok()?.as_ref())
                .collect();
            scene_sweeps(
                env.scene,
                env.assembly,
                &motions,
                sweep,
                env.tolerance.total(),
            )
            .into_iter()
        };
        prepared
            .into_iter()
            .zip(candidates)
            .map(|((motion, mut work), &(_, curve, _))| {
                let result = motion.and_then(|motion| {
                    let Some(motion) = motion else {
                        return Ok(None);
                    };
                    let (report, sweeps) = reports.next().expect("one report per eligible curve");
                    work.merge(sweeps);
                    report
                        .map(|block| block.is_none().then_some(curve))
                        .map_err(|error| {
                            PlanError::contact(&job.op, stage, Some(motion.pose(1.0).tip), error)
                        })
                });
                (result, work)
            })
            .collect()
    }

    pub(super) fn join_chart_arcs(
        &self,
        piece: &mut ResolvedPass,
        guide: &WorkGuide,
    ) -> Result<(), PlanError> {
        let Some(parameters) = &piece.guide_parameters else {
            return Ok(());
        };
        let curves = &piece.curves;
        let source_at = |i: usize| {
            guide
                .field
                .source_at(parameters[i].midpoint(parameters[i + 1]) - guide.original_start)
        };
        let mut candidates = Vec::new();
        let mut start = 0;
        while start < curves.len() {
            let Some(mut sweep) = curves[start].sweep().filter(|&sweep| sweep > 0.0) else {
                start += 1;
                continue;
            };
            let source = source_at(start);
            let axis = piece.samples[start].axis;
            let mut end = start + 1;
            while end < curves.len()
                && std::mem::discriminant(&curves[end]) == std::mem::discriminant(&curves[start])
                && source_at(end) == source
                && piece.samples[end + 1].axis == axis
            {
                sweep += curves[end].sweep().unwrap_or(0.0);
                end += 1;
            }
            if end == start + 1 {
                start = end;
                continue;
            }
            let to = piece.samples[end].tip;
            let joined = match curves[start] {
                Curve3::Arc {
                    from,
                    center,
                    normal,
                    ..
                } => Curve3::Arc {
                    from,
                    to,
                    center,
                    normal,
                },
                Curve3::Helix {
                    from,
                    center,
                    normal,
                    ..
                } => Curve3::Helix {
                    from,
                    to,
                    center,
                    normal,
                    turns: 0,
                },
                line => line,
            };
            if joined
                .sweep()
                .is_some_and(|angle| (angle - sweep).abs() <= 1.0e-9)
            {
                candidates.push((start..end, joined, axis));
            }
            start = end;
        }
        if candidates.is_empty() {
            return Ok(());
        }
        // A planar clearance level certifies whole joined curves at once.
        // Check only the candidates it cannot prove in the exact scene.
        let independent_avoid_check = self.avoids.is_some_and(|avoid| avoid.only_retained_flats());
        let level = ((!self.has_filters && self.avoids.is_none()) || independent_avoid_check)
            .then(|| {
                self.planar_clearance
                    .for_path(self.context.env, &piece.samples)
            })
            .flatten();
        let certified: Vec<bool> = candidates
            .iter()
            .map(|&(_, curve, axis)| {
                let planar = level.as_ref().is_some_and(|level| {
                    curve
                        .validate(super::super::validation_options(self.context.env).continuity)
                        .is_ok()
                        && if level.has_open_boundary {
                            level.curve_clear(curve).is_some_and(|(midpoint, travel)| {
                                self.checker.open_probes_clear(midpoint, axis, travel)
                            })
                        } else {
                            level.orbit_clear(curve)
                        }
                });
                if !planar || !independent_avoid_check {
                    return Ok(planar);
                }
                let motion = FixedAxisCurve::new(curve, axis);
                if self.has_filters
                    && self
                        .selection_chord(&motion, piece.info.depth, true)
                        .is_some()
                {
                    return Ok(false);
                }
                // The planar level certifies the fixed scene only. Extending
                // it to a joined curve must still check the exact sweep of
                // that curve against the separate retained-stock obstacles.
                self.avoid_sweep(&motion, Stage::Clearance)
                    .map(|hit| hit.is_none())
            })
            .collect::<Result<_, _>>()?;
        let unproven: Vec<_> = candidates
            .iter()
            .zip(&certified)
            .filter(|&(_, &certified)| !certified)
            .map(|(candidate, _)| candidate.clone())
            .collect();
        let mut unproven = self
            .check_chart_joins(&unproven, piece.info.depth)
            .into_iter();
        let checked: Vec<CheckedJoin> = candidates
            .iter()
            .zip(certified)
            .map(|(&(_, curve, _), certified)| {
                if certified {
                    (Ok(Some(curve)), PlanWork::default())
                } else {
                    unproven.next().expect("one check per unproven candidate")
                }
            })
            .collect();
        let mut output = Vec::new();
        let mut end = 0;
        for ((run, _, _), (result, work)) in candidates.into_iter().zip(checked) {
            stats::record(|total| total.merge(work));
            if let Some(curve) = result? {
                output.extend((end..run.start).map(|i| (i + 1, curves[i])));
                output.push((run.end, curve));
                end = run.end;
            }
        }
        if end > 0 {
            output.extend((end..curves.len()).map(|i| (i + 1, curves[i])));
            apply_curves(piece, output);
        }
        Ok(())
    }

    pub(super) fn fit(
        &self,
        piece: &mut ResolvedPass,
        tolerance: &mut ToleranceUse,
    ) -> Result<(), PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        let samples = &piece.samples;
        let limit = env.tolerance.share(ToleranceStage::Fitting);
        if limit == 0.0 || samples.len() < 3 || !piece.off_contact.is_empty() {
            return Ok(());
        }
        let mut output = Vec::new();
        let mut deviation: f64 = 0.0;
        let mut start = 0;
        while start + 1 < samples.len() {
            env.cancellation.check(&job.op, Stage::Fitting)?;
            let mut end = start + 1;
            let arriving = &samples[end];
            if samples[start].axis == arriving.axis && samples[start].tip != arriving.tip {
                while let Some(next) = samples.get(end + 1)
                    && next.axis == arriving.axis
                    && next.kind == arriving.kind
                    && next.feed == arriving.feed
                    && next.tag.compensation == arriving.tag.compensation
                    && next.tip != samples[end].tip
                {
                    end += 1;
                }
            }
            if end > start + 1
                && let Some((curves, bound)) =
                    self.fit_run(&samples[start..=end], limit, piece.info.depth)?
            {
                output.extend(curves.into_iter().map(|(i, curve)| (start + i, curve)));
                deviation = deviation.max(bound);
            } else {
                output.extend((start..end).map(|i| {
                    (
                        i + 1,
                        Curve3::Line {
                            from: samples[i].tip,
                            to: samples[i + 1].tip,
                        },
                    )
                }));
            }
            start = end;
        }
        if output
            .iter()
            .any(|(_, curve)| !matches!(curve, Curve3::Line { .. }))
        {
            record(
                job,
                tolerance,
                ToleranceStage::Fitting,
                Stage::Fitting,
                samples.first().map(|sample| sample.tip),
                deviation,
            )?;
            apply_curves(piece, output);
        }
        Ok(())
    }

    fn fit_run(
        &self,
        samples: &[PoseSample],
        limit: f64,
        depth: f64,
    ) -> Result<Option<FittedRun>, PlanError> {
        let Ok(path) = Polyline3::new(samples.iter().map(|sample| sample.tip).collect()) else {
            return Ok(None);
        };
        let Ok(fitted) = fit_arcs_3d_reported(&path, limit, limit) else {
            return Ok(None);
        };
        if fitted
            .curves
            .iter()
            .all(|curve| matches!(curve, Curve3::Line { .. }))
        {
            return Ok(None);
        }
        let mut output = Vec::with_capacity(fitted.curves.len());
        let mut start = 0;
        for (index, &curve) in fitted.curves.iter().enumerate() {
            // The fitter may project internal joins onto the fitted plane.
            // Keep each join's closest original pose for guide attribution.
            let mut end = samples.len() - 1;
            if index + 1 < fitted.curves.len() {
                let Some((i, sample)) =
                    samples.iter().enumerate().take(end).skip(start + 1).min_by(
                        |(_, a), (_, b)| {
                            a.tip
                                .distance(curve.end())
                                .total_cmp(&b.tip.distance(curve.end()))
                        },
                    )
                else {
                    return Ok(None);
                };
                if sample.tip.distance(curve.end()) > limit {
                    return Ok(None);
                }
                end = i;
            }
            if end <= start
                || !self.checked_curve(curve, samples[start].axis, Stage::Fitting, depth, false)?
            {
                return Ok(None);
            }
            output.push((end, curve));
            start = end;
        }
        Ok(Some((output, fitted.approximation.normalization_error_mm)))
    }
}
