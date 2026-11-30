//! Constrained smoothing on each checked piece. The numerical proposal uses
//! arc-length weighted spherical averages and, with a machine profile,
//! averages on an unwrapped inverse branch. Every accepted pose is relocated
//! and recertified by the caller before the resulting rates are checked again.

use chipwise_geom::{
    Point3, Unit3, Vec3,
    tolerance::{ToleranceStage, ToleranceUse},
};
use chipwise_kinematics::{JointName, Joints};
use chipwise_toolpath::{Feed, PoseSample};

#[cfg(test)]
mod cache_tests;
mod rates;
#[cfg(test)]
mod tests;

use rates::MachineRates;

use super::{OpInput, PlanEnv, PlanError, PlanErrorKind, Stage, orientation::slerp, stats};

const PROJECT_PASSES: usize = 192;
const RELOCATE_PASSES: usize = 16;
const BLEND_STEPS: usize = 10;
const ANGLE_ROUNDOFF: f64 = 2e-12;

/// Smoothing and rate limits for each uninterrupted cutting piece.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SmoothingOptions {
    /// Maximum part-frame axis turn in radians per millimetre of tip travel.
    /// Zero permits only a constant axis.
    pub max_turn_per_mm: f64,
}

impl SmoothingOptions {
    pub(super) fn adjust(
        &self,
        samples: &mut [PoseSample],
        pinned: &[bool],
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        mut relocate: impl FnMut(usize, Unit3) -> Result<Option<PoseSample>, PlanError>,
        checks: (
            impl FnMut(usize, &PoseSample) -> Result<bool, PlanError>,
            impl FnMut(usize, &PoseSample, &PoseSample) -> Result<Option<ToleranceUse>, PlanError>,
        ),
    ) -> Result<ToleranceUse, PlanError> {
        if samples.len() != pinned.len() {
            return Err(error(
                job,
                samples.first().map(|s| s.tip),
                "Supply a smoothing pin decision for each pose.",
            ));
        }
        if pinned.iter().all(|&pinned| pinned) {
            self.validate(samples, job, env)?;
            return Ok(ToleranceUse::default());
        }
        let (mut pose_ok, mut check_edge) = checks;
        let model = self.rate_model(samples, job, env)?;
        let baseline = samples.to_vec();
        let mut weights = pinned
            .iter()
            .map(|&pin| if pin { 0.0 } else { 1.0 })
            .collect::<Vec<_>>();
        let mut axes = baseline
            .iter()
            .map(|sample| sample.axis)
            .collect::<Vec<_>>();
        let geometry = Chords::new(samples, job, model.is_some())?;
        let solver = Smoother {
            job,
            env,
            model,
            max_turn: self.max_turn_per_mm,
        };
        solver.smooth_noise(&geometry, &mut axes, &weights);
        let mut blocked = None;
        let mut pose_checked = vec![true; samples.len()];
        let mut certificates = vec![None; samples.len().saturating_sub(1)];
        for round in 0..RELOCATE_PASSES {
            stats::record(|work| work.smoothing_iterations += 1);
            env.cancellation.check(&job.op, Stage::Smoothing)?;
            let geometry = Chords::new(samples, job, solver.model.is_some())?;
            solver.project_rates(&geometry, &mut axes, &weights, round == 0)?;
            for (i, (axis, sample)) in axes.iter_mut().zip(&mut *samples).enumerate() {
                if axis.angle_to(&sample.axis) <= ANGLE_ROUNDOFF {
                    *axis = sample.axis;
                    continue;
                }
                let candidate = solver.next_pose(i, &baseline[i], *axis, 0, &mut relocate)?;
                if candidate.axis.angle_to(axis) > ANGLE_ROUNDOFF {
                    // The admitted pose becomes a soft anchor. Subsequent
                    // projections move its neighbors first, then may revisit it.
                    soften(&mut weights[i]);
                }
                *axis = candidate.axis;
                if candidate != *sample {
                    *sample = candidate;
                    pose_checked[i] = *sample == baseline[i];
                    invalidate_adjacent(&mut certificates, i);
                }
            }
            let geometry = Chords::new(samples, job, solver.model.is_some())?;
            if solver.check(&geometry, &axes).is_some() {
                continue;
            }

            // Relocation can shorten a chord and require several numerical
            // repairs. Evaluate the expensive safety predicates only when
            // the entire candidate field can actually meet the rates.
            let mut revised_pose = false;
            for (i, sample) in samples.iter_mut().enumerate() {
                if pose_checked[i] {
                    continue;
                }
                env.cancellation.check(&job.op, Stage::Smoothing)?;
                if !pose_ok(i, sample)? {
                    let candidate =
                        solver.next_pose(i, &baseline[i], sample.axis, 1, &mut |i, axis| {
                            let Some(pose) = relocate(i, axis)? else {
                                return Ok(None);
                            };
                            Ok(pose_ok(i, &pose)?.then_some(pose))
                        })?;
                    axes[i] = candidate.axis;
                    *sample = candidate;
                    soften(&mut weights[i]);
                    invalidate_adjacent(&mut certificates, i);
                    revised_pose = true;
                }
                pose_checked[i] = true;
            }
            if revised_pose {
                let geometry = Chords::new(samples, job, solver.model.is_some())?;
                if solver.check(&geometry, &axes).is_some() {
                    continue;
                }
            }

            // Check the coordinated field, never transient chords between
            // the old and new fields. Only certificates for edges that
            // survived every repair are returned.
            blocked = None;
            let mut backoff = vec![false; samples.len()];
            for (i, (pair, cert)) in samples.windows(2).zip(&mut certificates).enumerate() {
                if cert.is_none() {
                    *cert = if pair == &baseline[i..=i + 1] {
                        Some(ToleranceUse::default())
                    } else {
                        check_edge(i, &pair[0], &pair[1])?
                    };
                }
                if cert.is_none() {
                    blocked.get_or_insert(i + 1);
                    backoff[i] |= pair[0] != baseline[i];
                    backoff[i + 1] |= pair[1] != baseline[i + 1];
                }
            }
            if blocked.is_none() {
                let mut used = ToleranceUse::default();
                for cert in certificates.iter().flatten() {
                    used.merge(cert);
                }
                return Ok(used);
            }
            for (i, _) in backoff
                .into_iter()
                .enumerate()
                .filter(|&(_, backoff)| backoff)
            {
                let original = baseline[i].axis;
                axes[i] =
                    slerp(original, axes[i], 0.5).map_or(original, |axis| solver.project(axis));
                soften(&mut weights[i]);
            }
        }

        if solver.validate(&baseline).is_ok() {
            samples.clone_from_slice(&baseline);
            return Ok(ToleranceUse::default());
        }
        solver.validate(samples)?;
        if let Some(i) = blocked {
            return Err(error(
                job,
                Some(samples[i].tip),
                format!(
                    "Cannot smooth sample {i}: an adjacent chord could not certify gouge, clearance or contact accuracy at the rate limit."
                ),
            ));
        }
        Err(error(
            job,
            samples.first().map(|sample| sample.tip),
            "The smoothed piece did not converge to a fully checked field.",
        ))
    }

    pub(super) fn validate(
        &self,
        samples: &[PoseSample],
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
    ) -> Result<(), PlanError> {
        let model = self.rate_model(samples, job, env)?;
        Smoother {
            job,
            env,
            model,
            max_turn: self.max_turn_per_mm,
        }
        .validate(samples)
    }

    fn rate_model<'a>(
        &self,
        samples: &[PoseSample],
        job: &OpInput<'_>,
        env: &'a PlanEnv<'_>,
    ) -> Result<Option<MachineRates<'a>>, PlanError> {
        env.cancellation.check(&job.op, Stage::Smoothing)?;
        let location = samples.first().map(|s| s.tip);
        if !self.max_turn_per_mm.is_finite() || self.max_turn_per_mm < 0.0 {
            return Err(PlanError::new(
                &job.op,
                Stage::Smoothing,
                location,
                PlanErrorKind::InvalidInput,
                "Supply a finite nonnegative axis turn limit in radians per millimetre.",
            ));
        }
        env.admissible
            .machine()
            .map(|profile| MachineRates::new(profile, job, location))
            .transpose()
    }
}

struct Smoother<'a, 'job, 'env> {
    job: &'a OpInput<'job>,
    env: &'a PlanEnv<'env>,
    model: Option<MachineRates<'a>>,
    max_turn: f64,
}

impl Smoother<'_, '_, '_> {
    fn next_pose(
        &self,
        index: usize,
        original: &PoseSample,
        target: Unit3,
        first_step: usize,
        try_pose: &mut impl FnMut(usize, Unit3) -> Result<Option<PoseSample>, PlanError>,
    ) -> Result<PoseSample, PlanError> {
        for step in first_step..BLEND_STEPS {
            let blend = 0.5_f64.powi(step as i32);
            let Some(axis) = slerp(original.axis, target, blend) else {
                break;
            };
            let candidate = if step == 0 { axis } else { self.project(axis) };
            if original.axis.angle_to(&candidate) <= ANGLE_ROUNDOFF {
                break;
            }
            if let Some(pose) = try_pose(index, candidate)? {
                return Ok(pose);
            }
        }
        Ok(original.clone())
    }

    fn smooth_noise(&self, geometry: &Chords, axes: &mut [Unit3], weights: &[f64]) {
        for _ in 0..2 {
            let previous = axes.to_vec();
            for (i, neighbors) in previous.windows(3).enumerate() {
                let at = i + 1;
                if weights[at] == 0.0 {
                    continue;
                }
                let fraction = geometry.fraction(i, at, i + 2, false);
                if let Some(axis) = slerp(neighbors[0], neighbors[2], fraction)
                    .and_then(|middle| slerp(neighbors[1], middle, 0.35))
                {
                    axes[at] = self.project(axis);
                }
            }
        }
    }

    fn project_rates(
        &self,
        geometry: &Chords,
        axes: &mut [Unit3],
        weights: &[f64],
        headroom: bool,
    ) -> Result<(), PlanError> {
        if self.max_turn == 0.0 {
            stats::record(|work| work.smoothing_rate_passes += 1);
            if let Some(reference) = weights
                .iter()
                .position(|&weight| weight == 0.0)
                .map(|i| axes[i])
                .or_else(|| Unit3::new(axes.iter().map(|axis| axis.get()).sum::<Vec3>()))
            {
                for (axis, &weight) in axes.iter_mut().zip(weights) {
                    if weight > 0.0 {
                        *axis = self.project(reference);
                    }
                }
            }
            return Ok(());
        }
        // A small reserve helps when the first re-locate shortens a tip
        // chord. Repairs use the new spacing and a smaller reserve so
        // re-location does not converge to the limit from the wrong side.
        let scale = if headroom { 0.96 } else { 0.97 };
        for pass in 0..PROJECT_PASSES {
            stats::record(|work| work.smoothing_rate_passes += 1);
            self.env
                .cancellation
                .check(&self.job.op, Stage::Smoothing)?;
            let mut movement: f64 = 0.0;
            for parity in [pass % 2, 1 - pass % 2] {
                for i in (parity..axes.len().saturating_sub(1)).step_by(2) {
                    let distance = geometry.tips[i].distance(geometry.tips[i + 1]);
                    let limit = self.max_turn * distance * scale;
                    let angle = axes[i].angle_to(&axes[i + 1]);
                    let sum = weights[i] + weights[i + 1];
                    if angle <= limit + ANGLE_ROUNDOFF || sum == 0.0 {
                        continue;
                    }
                    let excess = ((angle - limit) / angle).min(1.0);
                    let [a, b] = [axes[i], axes[i + 1]];
                    for (index, from, to) in [(i, a, b), (i + 1, b, a)] {
                        if weights[index] == 0.0 {
                            continue;
                        }
                        if let Some(axis) = slerp(from, to, excess * weights[index] / sum) {
                            let axis = self.project(axis);
                            movement = movement.max(axes[index].angle_to(&axis));
                            axes[index] = axis;
                        }
                    }
                }
            }
            if pass % 24 == 23 && self.check_geometry(geometry, axes, scale).is_some() {
                movement = movement.max(self.clamp_envelope(geometry, axes, weights, scale));
            }
            let mut joint_failure = false;
            if let Some(model) = &self.model {
                let trace = model.trace(geometry, axes);
                if let Some(failure) = trace.worst {
                    joint_failure = true;
                    let previous = axes.to_vec();
                    for i in 0..axes.len() {
                        let affected = trace.affected.get(i).copied().unwrap_or(false)
                            || (trace.joints.len() != axes.len() && i.abs_diff(failure.at) <= 2);
                        if !affected || weights[i] == 0.0 {
                            continue;
                        }
                        let left = i.saturating_sub(1);
                        let right = (i + 1).min(axes.len() - 1);
                        let fraction = if left == i || right == i {
                            0.5
                        } else {
                            geometry.fraction(left, i, right, true)
                        };
                        let target = if trace.joints.len() == axes.len() {
                            model.axis(interpolate(
                                trace.joints[left],
                                trace.joints[right],
                                fraction,
                            ))
                        } else {
                            slerp(previous[left], previous[right], fraction)
                        };
                        if let Some(axis) = target
                            .and_then(|target| slerp(previous[i], target, 0.55 * weights[i].sqrt()))
                        {
                            let axis = self.project(axis);
                            movement = movement.max(axes[i].angle_to(&axis));
                            axes[i] = axis;
                        }
                    }
                }
            }
            if (!joint_failure && self.check_geometry(geometry, axes, scale).is_none())
                || movement <= ANGLE_ROUNDOFF
            {
                break;
            }
        }
        Ok(())
    }

    fn clamp_envelope(
        &self,
        geometry: &Chords,
        axes: &mut [Unit3],
        weights: &[f64],
        scale: f64,
    ) -> f64 {
        // Pair projections can propagate very slowly along a long run of
        // saturated chords. Sweep from either side independently, then
        // split the correction so neither end dominates the requested field.
        let mut forward = axes.to_vec();
        let mut backward = axes.to_vec();
        let clamp = |field: &mut [Unit3], from: usize, at: usize| {
            if weights[at] == 0.0 {
                return;
            }
            let max = geometry.tips[from].distance(geometry.tips[at]) * self.max_turn * scale;
            let angle = field[from].angle_to(&field[at]);
            if angle > max + ANGLE_ROUNDOFF
                && let Some(axis) = slerp(field[from], field[at], max / angle)
            {
                field[at] = self.project(axis);
            }
        };
        for i in 1..axes.len() {
            clamp(&mut forward, i - 1, i);
        }
        for i in (1..axes.len()).rev() {
            clamp(&mut backward, i, i - 1);
        }
        let mut movement: f64 = 0.0;
        for (i, axis) in axes.iter_mut().enumerate() {
            if weights[i] == 0.0 {
                continue;
            }
            if let Some(midpoint) = slerp(forward[i], backward[i], 0.5)
                && let Some(candidate) = slerp(*axis, midpoint, weights[i].sqrt())
            {
                let next = self.project(candidate);
                movement = movement.max(axis.angle_to(&next));
                *axis = next;
            }
        }
        movement
    }

    fn project(&self, axis: Unit3) -> Unit3 {
        let axis = self
            .job
            .policy
            .tilt_limit()
            .map_or(axis, |cone| cone.project(axis).axis);
        self.env.admissible.project(axis).axis
    }

    fn validate(&self, samples: &[PoseSample]) -> Result<(), PlanError> {
        self.env
            .cancellation
            .check(&self.job.op, Stage::Smoothing)?;
        let geometry = Chords::new(samples, self.job, self.model.is_some())?;
        let axes: Vec<_> = samples.iter().map(|sample| sample.axis).collect();
        if let Some(failure) = self.check(&geometry, &axes) {
            return Err(error(
                self.job,
                Some(samples[failure.at].tip),
                failure.message(),
            ));
        }
        Ok(())
    }

    fn check(&self, geometry: &Chords, axes: &[Unit3]) -> Option<Violation> {
        self.check_geometry(geometry, axes, 1.0).or_else(|| {
            self.model
                .as_ref()
                .and_then(|model| model.trace(geometry, axes).worst)
        })
    }

    fn check_geometry(&self, geometry: &Chords, axes: &[Unit3], scale: f64) -> Option<Violation> {
        let share = self.env.tolerance.share(ToleranceStage::Orientation);
        let reach = self.env.assembly.reach();
        for (i, &axis) in axes.iter().enumerate() {
            let admissible = |axis| {
                let projection = self.env.admissible.project(axis);
                (0.0..=std::f64::consts::PI).contains(&projection.error_rad)
                    && 2.0 * reach * (projection.error_rad / 2.0).sin() <= share
            };
            if !admissible(axis) {
                return Some(Violation::new(i, Limit::Admissibility));
            }
            if let Some(previous) = i.checked_sub(1).map(|from| axes[from]) {
                let angle = previous.angle_to(&axis);
                let length = geometry.tips[i].distance(geometry.tips[i - 1]);
                let limit = self.max_turn * length * scale;
                if angle > limit + ANGLE_ROUNDOFF {
                    return Some(Violation::new(i, Limit::Turn));
                }
                if angle > ANGLE_ROUNDOFF
                    && [0.25, 0.5, 0.75]
                        .into_iter()
                        .any(|f| slerp(previous, axis, f).is_none_or(|probe| !admissible(probe)))
                {
                    return Some(Violation::new(i, Limit::Admissibility));
                }
            }
        }
        None
    }
}

fn invalidate_adjacent(certificates: &mut [Option<ToleranceUse>], sample: usize) {
    let end = (sample + 1).min(certificates.len());
    certificates[sample.saturating_sub(1)..end].fill(None);
}

fn soften(weight: &mut f64) {
    if *weight > 0.0 {
        *weight = (*weight * 0.25).max(1.0 / 64.0);
    }
}

struct Chords {
    tips: Vec<Point3>,
    distances: Vec<f64>,
    times: Vec<f64>,
}

impl Chords {
    fn new(samples: &[PoseSample], job: &OpInput<'_>, timed: bool) -> Result<Self, PlanError> {
        let mut distances = vec![0.0];
        let mut times = vec![0.0];
        let mut distance = 0.0;
        let mut time = 0.0;
        for pair in samples.windows(2) {
            let length = pair[0].tip.distance(pair[1].tip);
            distance += length;
            if !distance.is_finite() {
                return Err(error(
                    job,
                    Some(pair[1].tip),
                    "The resolved tip travel must be finite.",
                ));
            }
            distances.push(distance);
            if timed {
                let Feed::PerMinute(feed) = pair[1].feed else {
                    return Err(error(
                        job,
                        Some(pair[1].tip),
                        "Joint rate checks need a programmed feed in mm/min.",
                    ));
                };
                let seconds = length / (feed / 60.0);
                let arrival = time + seconds;
                if !(feed.is_finite()
                    && feed > 0.0
                    && arrival.is_finite()
                    && (length == 0.0 || arrival > time))
                {
                    return Err(error(
                        job,
                        Some(pair[1].tip),
                        "The programmed chord time must be finite and representable.",
                    ));
                }
                time = arrival;
                times.push(time);
            }
        }
        Ok(Self {
            tips: samples.iter().map(|s| s.tip).collect(),
            distances,
            times,
        })
    }

    fn fraction(&self, from: usize, at: usize, to: usize, timed: bool) -> f64 {
        let parameters = if timed { &self.times } else { &self.distances };
        let span = parameters[to] - parameters[from];
        if span > 0.0 {
            (parameters[at] - parameters[from]) / span
        } else {
            (at - from) as f64 / (to - from) as f64
        }
    }
}

fn interpolate(from: Joints, to: Joints, fraction: f64) -> Joints {
    std::array::from_fn(|i| (to[i] - from[i]).mul_add(fraction, from[i]))
}

struct Violation {
    at: usize,
    limit: Limit,
    ratio: f64,
}

enum Limit {
    Admissibility,
    Turn,
    Inverse,
    Rate(JointName),
    Acceleration(JointName),
}

impl Violation {
    fn new(at: usize, limit: Limit) -> Self {
        Self {
            at,
            limit,
            ratio: f64::INFINITY,
        }
    }

    fn message(&self) -> String {
        let reason = match self.limit {
            Limit::Admissibility => "the smoothed chord leaves the machine's admissible set".into(),
            Limit::Turn => {
                "the part-frame axis turn exceeds the limit at the resolved tip spacing".into()
            }
            Limit::Inverse => "no continuous inverse branch and winding were found".into(),
            Limit::Rate(joint) => format!(
                "joint {} exceeds its rate at the programmed feed",
                joint.as_str().to_ascii_uppercase()
            ),
            Limit::Acceleration(joint) => format!(
                "joint {} exceeds its acceleration at the programmed feed",
                joint.as_str().to_ascii_uppercase()
            ),
        };
        format!("Cannot smooth sample {}: {reason}.", self.at)
    }
}

fn error(job: &OpInput<'_>, location: Option<Point3>, message: impl Into<String>) -> PlanError {
    PlanError::new(
        &job.op,
        Stage::Smoothing,
        location,
        PlanErrorKind::ToleranceNotAchievable,
        message,
    )
}
