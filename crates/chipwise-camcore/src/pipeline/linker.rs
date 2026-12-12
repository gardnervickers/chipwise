//! Linker boundary and the direct retract reference.

use chipwise_contact::{
    ClearanceScene, LinearMove, PoseCurve, SweepOptions, ToolPose, swept_clearance, swept_gouge,
};
use chipwise_cutter::Assembly;
use chipwise_geom::{Aabb3, Curve3, Point3, Unit3, Vec3, tolerance::ToleranceBudget};
use chipwise_toolpath::{
    Clearance, InterpRule, Move, MoveKind, MoveTag, Pose, PoseSample, RepositionReason, Span,
    Toolpath, ValidationCode,
};

use crate::select::obstacles::{AvoidMeshes, AvoidScenes};

use super::{
    OpInput, PlanEnv, PlanError, PlanErrorKind, PlanWork, ResolvedPass, Stage,
    resolve::{bad_parameter, linear_move, pose, sweep_options},
    stats,
    sweeps::{SweepBlock, scene_sweeps},
    validation_options,
};

#[cfg(test)]
mod tests;

/// Convert ordered checked pass pieces to canonical motion. A linker owns
/// entry, exit, order and clearance of every connector it supplies.
pub trait Linker: Send + Sync {
    /// Link passes in the operation's scene and stock state.
    fn link(
        &self,
        passes: &[ResolvedPass],
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
    ) -> Result<Vec<Span>, PlanError>;

    /// Include connector inputs in an operation fingerprint. Custom linkers
    /// may provide a stable, complete encoding of their settings and stock use.
    fn fingerprint(
        &self,
        h: &mut super::FingerprintHasher,
        _stock: Option<super::StockFingerprint>,
    ) {
        h.mark_uncacheable();
    }

    /// Link passes whose every cutting move the pipeline checked against
    /// this environment's fixed scene. The evidence names no job, so a
    /// linker still checks the avoid zones of the job it is given.
    fn link_resolved(
        &self,
        passes: ResolvedPasses<'_, '_>,
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
    ) -> Result<Vec<Span>, PlanError> {
        self.link(passes.passes, job, env)
    }
}

/// Passes whose cutting moves, straight or curved, the pipeline checked in
/// one fixed scene: by resolution, or by [check_supplied_cuts] for supplied
/// passes.
pub struct ResolvedPasses<'passes, 'scene> {
    passes: &'passes [ResolvedPass],
    scene: &'scene ClearanceScene<'scene>,
    assembly: &'scene Assembly,
    tolerance: ToleranceBudget,
}

impl<'passes, 'scene> ResolvedPasses<'passes, 'scene> {
    pub(super) fn new(passes: &'passes [ResolvedPass], env: &PlanEnv<'scene>) -> Self {
        Self {
            passes,
            scene: env.scene,
            assembly: env.assembly,
            tolerance: env.tolerance,
        }
    }

    /// View the pipeline's passes in pattern order.
    pub fn as_slice(&self) -> &'passes [ResolvedPass] {
        self.passes
    }

    /// Whether the cutting moves were swept in `env`'s fixed scene, assembly
    /// and tolerance. Avoid zones belong to a job and are not covered.
    pub(crate) fn verified_in(&self, env: &PlanEnv<'_>) -> bool {
        std::ptr::eq(self.scene, env.scene)
            && std::ptr::eq(self.assembly, env.assembly)
            && self.tolerance == env.tolerance
    }
}

/// Toy-strategy and test linker. Withdraws along the tool axis, checks a
/// direct traverse at clearance, then feeds in axially.
#[derive(Debug, Clone, Copy, Default)]
pub struct DirectRetractLinker;

const AXIS_ROUNDOFF: f64 = 1.0e-12;

/// Tool motion along a validated curve at a single part-frame axis.
pub(crate) struct FixedAxisCurve {
    curve: Curve3,
    axis: Unit3,
    length: f64,
    travel: f64,
    roundoff: f64,
}

pub(super) enum KnownMotion {
    Fixed(FixedAxisCurve),
    Linear(LinearMove),
}

impl KnownMotion {
    pub(super) fn curve(&self) -> &dyn PoseCurve {
        match self {
            Self::Fixed(motion) => motion,
            Self::Linear(motion) => motion,
        }
    }
}

impl FixedAxisCurve {
    pub(crate) fn new(curve: Curve3, axis: Unit3) -> Self {
        let length = curve.length();
        let from = curve.start();
        let to = curve.end();
        let scale = from.abs().max(to.abs()).max_element().max(length);
        let (correction, scale) = match curve {
            Curve3::Line { .. } => (0.0, scale),
            Curve3::Arc { center, normal, .. } | Curve3::Helix { center, normal, .. } => {
                let n = normal.get().normalize();
                let projected_radius = |point: Point3| {
                    let radius = point - center;
                    norm(radius - n * radius.dot(n))
                };
                let radial = (projected_radius(from) - projected_radius(to)).abs();
                let correction = if matches!(curve, Curve3::Arc { .. }) {
                    radial + (to - from).dot(n).abs()
                } else {
                    // A helix includes its axial rise in nominal length.
                    // A roundoff-closed helix may also have a small transverse
                    // endpoint residual even when the two radii coincide.
                    radial.max(4.0 * f64::EPSILON * scale)
                };
                (correction, scale.max(center.abs().max_element()))
            }
        };
        Self {
            curve,
            axis,
            length,
            travel: length + correction,
            roundoff: 64.0 * f64::EPSILON * scale,
        }
    }
}

impl PoseCurve for FixedAxisCurve {
    fn pose(&self, s: f64) -> ToolPose {
        ToolPose {
            tip: self.curve.point_at(s * self.length),
            axis: self.axis,
        }
    }

    fn displacement_bound(&self, s0: f64, s1: f64) -> f64 {
        let span = (s1 - s0).abs();
        // Curve3 evaluates a nominal circular motion plus an affine endpoint
        // correction. Both lengths scale with the parameter interval. With
        // a fixed axis, every point in the assembly has the same translation.
        if span == 0.0 {
            0.0
        } else {
            self.travel * span + self.roundoff
        }
    }

    fn fixed_curve(&self) -> Option<(Curve3, Unit3)> {
        Some((self.curve, self.axis))
    }

    fn fixed_axis_bounds(&self) -> Option<(Aabb3, Unit3)> {
        Some((self.curve.bounds().expanded(self.roundoff), self.axis))
    }
}

fn norm(v: Vec3) -> f64 {
    v.x.hypot(v.y).hypot(v.z)
}

impl Linker for DirectRetractLinker {
    fn fingerprint(
        &self,
        h: &mut super::FingerprintHasher,
        stock: Option<super::StockFingerprint>,
    ) {
        h.write_str("chipwise/direct-retract");
        if stock.is_some() {
            h.mark_uncacheable();
        }
    }

    fn link(
        &self,
        passes: &[ResolvedPass],
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
    ) -> Result<Vec<Span>, PlanError> {
        link_direct(passes, job, env, false)
    }

    fn link_resolved(
        &self,
        passes: ResolvedPasses<'_, '_>,
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
    ) -> Result<Vec<Span>, PlanError> {
        let verified = passes.verified_in(env);
        link_direct(passes.as_slice(), job, env, verified)
    }
}

/// Check every cutting move of supplied passes, straight or curved, at fixed
/// or varying axes, against the fixed scene and the job's avoid zones, as
/// resolution does for the passes it produces. Stock and machine travel stay
/// with the linker's and the machine's own policies.
pub(super) fn check_supplied_cuts(
    passes: &[ResolvedPass],
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
) -> Result<(), PlanError> {
    with_direct(job, env, None, false, |mut checker| {
        for pass in passes {
            env.cancellation.check(&job.op, Stage::Linking)?;
            checker.pass = Some(pass.info.id);
            checker.ends(pass)?;
            checker.checked_cuts(pass, None, false)?;
        }
        Ok(())
    })
}

fn with_direct<T>(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    stock_bounds: Option<Aabb3>,
    include_fixture_support: bool,
    run: impl FnOnce(Direct<'_, '_, '_>) -> Result<T, PlanError>,
) -> Result<T, PlanError> {
    let avoid_meshes = AvoidMeshes::for_job(job, env.part, Stage::Linking, env.tolerance.total())?;
    let avoids = avoid_meshes
        .as_ref()
        .map(|meshes| meshes.scenes(job, Stage::Linking, env.scene.backend()))
        .transpose()?;
    run(Direct {
        job,
        env,
        stock_bounds,
        avoid_meshes: avoid_meshes.as_ref(),
        avoids: avoids.as_ref(),
        include_fixture_support,
        pass: None,
        spans: Vec::new(),
    })
}

/// Link with direct retracts. With `verified`, the pipeline already checked
/// each supplied cutting move in this scene, so without avoid zones only
/// moves emitted at another axis are swept again.
fn link_direct(
    passes: &[ResolvedPass],
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    verified: bool,
) -> Result<Vec<Span>, PlanError> {
    let include_fixture_support = passes.iter().any(ResolvedPass::has_fixture_split);
    with_direct(
        job,
        env,
        env.stock_bounds(),
        include_fixture_support,
        |mut linker| {
            let mut previous = None;
            for pass in passes {
                env.cancellation.check(&job.op, Stage::Linking)?;
                linker.pass = Some(pass.info.id);
                let (first, last) = linker.ends(pass)?;
                if let Some(sample) = pass
                    .samples
                    .iter()
                    .skip(1)
                    .find(|sample| !sample.kind.is_cutting())
                {
                    return Err(linker.error(
                        Some(sample.tip),
                        PlanErrorKind::InvalidInput,
                        "Use the standard linker to certify supplied links against stock.",
                    ));
                }
                let fixed = pass
                    .samples
                    .iter()
                    .all(|sample| first.axis.angle_to(&sample.axis) <= AXIS_ROUNDOFF)
                    .then_some(first.axis);
                let start = pose(first);
                let end = ToolPose {
                    tip: last.tip,
                    axis: fixed.unwrap_or(last.axis),
                };
                linker.checked_cuts(pass, fixed, verified)?;
                let top = linker.retract(start)?;
                let tag = MoveTag {
                    pass: Some(pass.info.id),
                    ..MoveTag::default()
                };
                if let Some(from) = previous {
                    linker.traverse(from, top, &tag)?;
                }
                linker.axial(top, start, MoveKind::Plunge, &tag)?;
                resolved_spans(pass, fixed, job, env, &mut linker.spans);
                let raised = linker.retract(end)?;
                linker.axial(end, raised, MoveKind::Retract, &tag)?;
                previous = Some(raised);
            }
            Ok(linker.spans)
        },
    )
}

struct Direct<'a, 'job, 'env> {
    job: &'a OpInput<'job>,
    env: &'a PlanEnv<'env>,
    stock_bounds: Option<Aabb3>,
    avoid_meshes: Option<&'a AvoidMeshes<'a>>,
    avoids: Option<&'a AvoidScenes<'a>>,
    include_fixture_support: bool,
    pass: Option<u32>,
    spans: Vec<Span>,
}

impl Direct<'_, '_, '_> {
    fn error(&self, location: Option<Point3>, kind: PlanErrorKind, message: &str) -> PlanError {
        PlanError::new(&self.job.op, Stage::Linking, location, kind, message)
    }

    fn retract(&self, pose: ToolPose) -> Result<ToolPose, PlanError> {
        let axis = pose.axis.get();
        let top = self.support(pose.tip, pose.axis);
        let lift = top.max(0.0) + self.job.clearance_margin + self.job.allowance;
        let tip = pose.tip + axis * lift;
        if !tip.is_finite() || tip == pose.tip {
            return Err(self.error(
                Some(pose.tip),
                PlanErrorKind::ToleranceNotAchievable,
                "The retract distance cannot be represented at this location.",
            ));
        }
        Ok(ToolPose {
            tip,
            axis: pose.axis,
        })
    }

    /// The first and last poses of a well-formed pass.
    fn ends<'p>(
        &self,
        pass: &'p ResolvedPass,
    ) -> Result<(&'p PoseSample, &'p PoseSample), PlanError> {
        let ends = pass.samples.first().zip(pass.samples.last());
        let Some(ends) = ends.filter(|_| {
            pass.samples.len() >= 2 && pass.samples.iter().all(|sample| sample.tip.is_finite())
        }) else {
            return Err(self.error(
                pass.samples.first().map(|sample| sample.tip),
                PlanErrorKind::InvalidInput,
                "A resolved pass needs two or more finite poses.",
            ));
        };
        validate_resolved_curves(pass, self.job, self.env)?;
        Ok(ends)
    }

    /// Sweep each cutting move of a pass as it is emitted: at `fixed` when
    /// one axis is emitted for the pass, otherwise at the supplied axes.
    /// With `verified`, moves emitted exactly as supplied were already swept
    /// in the fixed scene. That evidence is bound to no job, so moves are
    /// swept again whenever this job has avoid zones.
    fn checked_cuts(
        &self,
        pass: &ResolvedPass,
        fixed: Option<Unit3>,
        verified: bool,
    ) -> Result<(), PlanError> {
        let (job, env) = (self.job, self.env);
        let verified = verified && self.avoids.is_none();
        let checks = pass
            .samples
            .windows(2)
            .enumerate()
            .filter(|(_, pair)| pair[1].kind.is_cutting())
            .filter_map(|(index, pair)| {
                let [from, to] = [&pair[0], &pair[1]].map(|sample| ToolPose {
                    axis: fixed.unwrap_or(sample.axis),
                    ..pose(sample)
                });
                if verified && from.axis == pair[0].axis && to.axis == pair[1].axis {
                    return None;
                }
                let check = env.cancellation.check(&job.op, Stage::Linking);
                Some(check.and_then(|()| {
                    match resolved_curve(pass, index, pair) {
                        Curve3::Line { .. } => linear_move(job, env, Stage::Linking, from, to)
                            .map(|motion| (KnownMotion::Linear(motion), from.tip)),
                        curve => Ok((
                            KnownMotion::Fixed(FixedAxisCurve::new(curve, from.axis)),
                            from.tip,
                        )),
                    }
                }))
            });
        const MOTIONS_PER_BATCH: usize = 64;
        let mut batch = Vec::new();
        for check in checks {
            batch.push(check);
            if batch.len() == MOTIONS_PER_BATCH {
                self.checked_paths(&batch)?;
                batch.clear();
            }
        }
        self.checked_paths(&batch)
    }

    fn checked(&self, from: ToolPose, to: ToolPose) -> Result<(), PlanError> {
        let motion = linear_move(self.job, self.env, Stage::Linking, from, to)?;
        self.checked_path(&motion, from.tip, false)
    }

    fn checked_path(
        &self,
        motion: &dyn PoseCurve,
        start: Point3,
        cut: bool,
    ) -> Result<(), PlanError> {
        let options = sweep_options(self.env);
        let map = |error| PlanError::contact(&self.job.op, Stage::Linking, Some(start), error);
        if let Some(avoids) = self.avoids
            && let Some(hit) = avoids
                .sweep_hit(self.env.assembly, motion, options)
                .map_err(map)?
        {
            return Err(hit.error(self.job, Stage::Linking, self.pass));
        }
        let report =
            swept_clearance(self.env.scene, self.env.assembly, motion, options).map_err(map)?;
        stats::sweep_evaluations(report.evaluations);
        if let Some(s) = bad_parameter(report.status) {
            return Err(self.sweep_error(motion, SweepBlock::Collision(s), cut));
        }
        let report = swept_gouge(
            self.env.scene,
            self.env.assembly,
            motion,
            SweepOptions {
                tolerance: self.env.tolerance.total(),
                ..options
            },
        )
        .map_err(map)?;
        stats::sweep_evaluations(report.evaluations);
        if let Some(s) = bad_parameter(report.status) {
            return Err(self.sweep_error(motion, SweepBlock::Gouge(s), cut));
        }
        Ok(())
    }

    /// Sweep a batch of cutting moves, reporting the first failure in order.
    fn checked_paths(
        &self,
        checks: &[Result<(KnownMotion, Point3), PlanError>],
    ) -> Result<(), PlanError> {
        if let [check] = checks {
            let (motion, start) = check.as_ref().map_err(Clone::clone)?;
            return self.checked_path(motion.curve(), *start, true);
        }
        let options = sweep_options(self.env);
        let mut results: Vec<_> = checks
            .iter()
            .map(|check| {
                (
                    check.as_ref().map(|_| ()).map_err(Clone::clone),
                    PlanWork::default(),
                )
            })
            .collect();
        let mut pending: Vec<_> = checks
            .iter()
            .enumerate()
            .filter_map(|(i, check)| {
                let (motion, start) = check.as_ref().ok()?;
                Some((i, motion.curve(), *start))
            })
            .collect();
        let map =
            |start, error| PlanError::contact(&self.job.op, Stage::Linking, Some(start), error);
        if let Some(avoid) = self.avoids {
            let curves: Vec<_> = pending.iter().map(|&(_, curve, _)| curve).collect();
            let hits = avoid.sweep_hits(self.env.assembly, &curves, options);
            for (&(i, _, start), (hit, work)) in pending.iter().zip(hits) {
                results[i].1.merge(work);
                results[i].0 = match hit {
                    Err(error) => Err(map(start, error)),
                    Ok(Some(hit)) => Err(hit.error(self.job, Stage::Linking, self.pass)),
                    Ok(None) => Ok(()),
                };
            }
            pending.retain(|&(i, _, _)| results[i].0.is_ok());
        }
        let curves: Vec<_> = pending.iter().map(|&(_, curve, _)| curve).collect();
        let reports = scene_sweeps(
            self.env.scene,
            self.env.assembly,
            &curves,
            options,
            self.env.tolerance.total(),
        );
        for ((i, curve, start), (report, work)) in pending.into_iter().zip(reports) {
            results[i].1.merge(work);
            results[i].0 = match report {
                Err(error) => Err(map(start, error)),
                Ok(Some(block)) => Err(self.sweep_error(curve, block, true)),
                Ok(None) => Ok(()),
            };
        }
        for (result, work) in results {
            stats::record(|total| total.merge(work));
            result?;
        }
        Ok(())
    }

    fn sweep_error(&self, motion: &dyn PoseCurve, block: SweepBlock, cut: bool) -> PlanError {
        let message = match (&block, cut) {
            (SweepBlock::Collision(_), false) => "The direct link cannot clear the tool assembly.",
            (SweepBlock::Gouge(_), false) => {
                "The direct link cannot clear the part and its machining allowance."
            }
            (SweepBlock::Collision(_), true) => {
                "A cutting move cannot clear the part and fixed obstacles."
            }
            (SweepBlock::Gouge(_), true) => "A cutting move gouges the part beyond its tolerance.",
        };
        let at = motion.pose(block.parameter()).tip;
        self.error(Some(at), PlanErrorKind::CollisionUnresolved, message)
    }

    fn axial(
        &mut self,
        from: ToolPose,
        to: ToolPose,
        kind: MoveKind,
        tag: &MoveTag,
    ) -> Result<(), PlanError> {
        stats::link_candidate();
        self.checked(from, to)?;
        self.line(from, to, kind, tag);
        Ok(())
    }

    fn line(&mut self, from: ToolPose, to: ToolPose, kind: MoveKind, tag: &MoveTag) {
        self.spans.push(Span::ConstantAxis {
            axis: from.axis,
            moves: vec![Move {
                curve: Curve3::Line {
                    from: from.tip,
                    to: to.tip,
                },
                kind,
                feed: self.job.feeds.for_kind(kind),
                tag: tag.clone(),
            }],
        });
    }

    fn traverse(&mut self, from: ToolPose, to: ToolPose, tag: &MoveTag) -> Result<(), PlanError> {
        let angle = from.axis.angle_to(&to.axis);
        if angle <= AXIS_ROUNDOFF
            && from.tip.distance(to.tip) <= validation_options(self.env).continuity
        {
            return Ok(());
        }
        stats::link_candidate();
        let via = self.clearance_plane(from, to).ok_or_else(|| {
            self.error(
                Some(from.tip),
                PlanErrorKind::CollisionUnresolved,
                "The direct traverse has no common clearance plane above the part and stock.",
            )
        })?;
        self.checked(from, to)?;
        if angle <= AXIS_ROUNDOFF {
            if from.axis != to.axis {
                self.checked(
                    from,
                    ToolPose {
                        axis: from.axis,
                        ..to
                    },
                )?;
            }
            self.line(from, to, MoveKind::Rapid, tag);
        } else {
            self.spans.push(Span::Reposition {
                from: Pose {
                    tip: from.tip,
                    axis: from.axis,
                },
                to: Pose {
                    tip: to.tip,
                    axis: to.axis,
                },
                via,
                reason: RepositionReason::OrientationChange,
            });
        }
        Ok(())
    }

    fn support(&self, origin: Point3, axis: Unit3) -> f64 {
        let direction = axis.get();
        let fixtures = self.include_fixture_support.then(|| {
            self.env.fixture_bounds().map(|bounds| {
                let corner = Point3::select(direction.cmplt(Vec3::ZERO), bounds.min, bounds.max);
                (corner - origin).dot(direction)
            })
        });
        self.env
            .bound_vertices(self.stock_bounds)
            .chain(self.avoid_meshes.into_iter().flat_map(AvoidMeshes::support))
            .map(|p| (p - origin).dot(direction))
            .chain(fixtures.into_iter().flatten())
            .fold(f64::NEG_INFINITY, f64::max)
    }

    fn clearance_plane(&self, from: ToolPose, to: ToolPose) -> Option<Clearance> {
        let arc = from.axis.angle_to(&to.axis);
        let middle = Unit3::new(from.axis.get() + to.axis.get());
        let bands = self.env.assembly.bounding_cylinders();
        [Some(from.axis), Some(to.axis), middle]
            .into_iter()
            .flatten()
            .find_map(|normal| {
                // Triangle inequality bounds all intervening axes by the closer
                // endpoint. Use a stock support half-space and the
                // worst assembly projection permitted by that angular bound.
                let tilt = (from.axis.angle_to(&normal).max(to.axis.angle_to(&normal)) + arc / 2.0)
                    .min(std::f64::consts::PI);
                let cos = tilt.cos();
                let radial = tilt.min(std::f64::consts::FRAC_PI_2).sin();
                let forward = bands
                    .iter()
                    .map(|b| {
                        let axial = if cos < 0.0 {
                            (b.z_high * cos).min(b.z_low)
                        } else {
                            (b.z_low * cos).min(b.z_low)
                        };
                        axial - b.r_max * radial
                    })
                    .fold(0.0, f64::min);
                let level = self.support(from.tip, normal) + self.job.allowance;
                let tip_support = (to.tip - from.tip).dot(normal.get()).min(0.0);
                (tip_support + forward > level).then_some(Clearance::Plane {
                    point: from.tip + normal.get() * level,
                    normal,
                })
            })
    }
}

pub(crate) fn validate_resolved_curves(
    pass: &ResolvedPass,
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
) -> Result<(), PlanError> {
    if pass.curves.is_empty() {
        return Ok(());
    }
    let invalid = |tip, message| {
        PlanError::new(
            &job.op,
            Stage::Linking,
            tip,
            PlanErrorKind::InvalidInput,
            message,
        )
    };
    if pass.curves.len() != pass.samples.len().saturating_sub(1) {
        return Err(invalid(
            pass.samples.first().map(|sample| sample.tip),
            "Supply one resolved curve per pair of consecutive poses.",
        ));
    }
    for (curve, pair) in pass.curves.iter().zip(pass.samples.windows(2)) {
        let at = Some(pair[0].tip);
        if curve.start() != pair[0].tip || curve.end() != pair[1].tip {
            return Err(invalid(
                at,
                "Resolved curve endpoints must match their tool tips.",
            ));
        }
        if !matches!(curve, Curve3::Line { .. })
            && (pair[0].axis != pair[1].axis
                || curve.validate(validation_options(env).continuity).is_err())
        {
            return Err(invalid(
                at,
                "A resolved arc or helix needs valid geometry and a constant tool axis.",
            ));
        }
    }
    Ok(())
}

pub(crate) fn resolved_curve(pass: &ResolvedPass, index: usize, pair: &[PoseSample]) -> Curve3 {
    pass.curves.get(index).copied().unwrap_or(Curve3::Line {
        from: pair[0].tip,
        to: pair[1].tip,
    })
}

pub(crate) fn resolved_spans(
    pass: &ResolvedPass,
    fixed: Option<Unit3>,
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    spans: &mut Vec<Span>,
) {
    let fixed_span = |start, end, axis| Span::ConstantAxis {
        axis,
        moves: pass.samples[start..=end]
            .windows(2)
            .enumerate()
            .map(|(offset, pair)| Move {
                curve: resolved_curve(pass, start + offset, pair),
                kind: pair[1].kind,
                feed: pair[1].feed,
                tag: pair[1].tag.clone(),
            })
            .collect(),
    };
    if let Some(axis) = fixed {
        spans.push(fixed_span(0, pass.samples.len() - 1, axis));
        return;
    }
    let chord_axis = |index: usize| {
        (!matches!(pass.curves.get(index), None | Some(Curve3::Line { .. })))
            .then(|| pass.samples[index].axis)
    };
    let mut start = 0;
    while start + 1 < pass.samples.len() {
        let axis = chord_axis(start);
        let mut end = start + 1;
        while end + 1 < pass.samples.len() && chord_axis(end) == axis {
            end += 1;
        }
        if let Some(axis) = axis {
            spans.push(fixed_span(start, end, axis));
        } else {
            super::simultaneous_spans(&pass.samples[start..=end], job, env, spans);
        }
        start = end;
    }
}

pub(crate) fn simultaneous_spans(
    samples: &[PoseSample],
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    spans: &mut Vec<Span>,
) {
    // Adaptive contact uses certificates per interval. Its samples may
    // have very unequal spacing at the boundary between intervals.
    // Start a new span at corners the canonical three-sample heuristic
    // cannot interpret. No chord or sample is removed.
    let rule = InterpRule::TipLinearAxisSlerp;
    let candidate = Toolpath {
        op: job.op.clone(),
        tool: job.tool.clone(),
        spans: vec![Span::Simultaneous {
            samples: samples.to_vec(),
            rule,
        }],
        tolerance: Default::default(),
    };
    let mut start = 0;
    if let Err(errors) = candidate.validate(&validation_options(env)) {
        for error in errors {
            if matches!(
                error.code,
                ValidationCode::TipSpacing | ValidationCode::AxisSpacing
            ) && let Some(end) = error.item
                && end > start
            {
                spans.push(Span::Simultaneous {
                    samples: simultaneous_samples(&samples[start..=end]),
                    rule,
                });
                start = end;
            }
        }
    }
    spans.push(Span::Simultaneous {
        samples: simultaneous_samples(&samples[start..]),
        rule,
    });
}

fn simultaneous_samples(samples: &[PoseSample]) -> Vec<PoseSample> {
    let mut result = samples.to_vec();
    if let [first, second, ..] = result.as_mut_slice() {
        first.kind = second.kind;
        first.feed = second.feed;
        first.tag = second.tag.clone();
    }
    result
}
