//! Linker boundary and the direct retract reference.

use chipwise_contact::{
    ClearanceScene, LinearMove, PoseCurve, SweepOptions, ToolPose, swept_clearance, swept_gouge,
};
use chipwise_cutter::Assembly;
use chipwise_finding::{Class, Code, Finding, Severity};
use chipwise_geom::{Aabb3, Curve3, Point3, TriMesh, Unit3, Vec3, tolerance::ToleranceBudget};
use chipwise_toolpath::{
    Clearance, InterpRule, Move, MoveKind, MoveTag, Pose, PoseSample, RepositionReason, Span,
    Toolpath, ValidationCode,
};
use serde::{Deserialize, Serialize};

use crate::{
    pattern::SchedulingConstraints,
    select::{
        Avoid,
        obstacles::{AvoidMeshes, AvoidScenes},
    },
};

use super::{
    OpInput, PlanEnv, PlanError, PlanErrorKind, PlanWork, ResolvedPass, Stage,
    resolve::{bad_parameter, linear_move, pose, sweep_options},
    stats,
    sweeps::{SweepBlock, scene_sweeps},
    validation_options,
};

#[cfg(test)]
mod tests;

/// What linking made: the motion or path, and the cuts left out of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Linked<T> {
    /// The linked motion, or the validated path made of it.
    pub path: T,
    /// Cuts left out of `path`, in the order the linker reports them.
    pub omitted: Vec<OmittedCut>,
}

impl<T> Linked<T> {
    /// Motion that leaves no cut out.
    pub fn whole(path: T) -> Self {
        Self {
            path,
            omitted: Vec::new(),
        }
    }

    /// The same omissions with the path changed by `f`.
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Linked<U> {
        Linked {
            path: f(self.path),
            omitted: self.omitted,
        }
    }
}

/// Cutting the linker left out of a path it kept. The rest of the path
/// stands, so its finding has class [Class::Skipped] and severity
/// [Severity::Note]; a host decides what more it means.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OmittedCut {
    /// One piece, or the pieces of a band linked with partial coverage.
    pub scope: Omission,
    /// Why, as the refusal's finding: its stable code, the operation, the
    /// part-frame witness when the refusal had one, what it measured and,
    /// as `detail`, its words.
    pub finding: Finding,
    /// Exact piece counts by finding code for a band with mixed refusals.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub causes: Vec<(Code, usize)>,
    /// Representative rejected pieces. Never used to reconstruct motion.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub traces: Vec<OmissionTrace>,
    /// This detail is already included in a band's counts and traces.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub counted_in_band: bool,
    /// Exact interval of a resolved piece when only part of it was left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval: Option<OmittedInterval>,
}

/// Positions in the directed, seam-resolved piece presented to the linker.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OmittedInterval {
    /// Operation-local index of the resolved piece, before scheduling.
    pub piece_index: usize,
    /// Whether scheduling reversed the resolved piece.
    pub reversed: bool,
    /// First omitted station as (curve index, fraction of nominal length).
    pub start: (usize, f64),
    /// End of the omission. The piece end is (number of curves, 0).
    pub end: (usize, f64),
}

/// Sampled tool tips in part coordinates. Draw as separate dots, never
/// interpolate across unsampled bends, gaps or non-cutting moves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OmissionTrace {
    /// Refusal for this particular piece, even in a mixed band.
    pub code: Code,
    /// Tip samples, in order, on the original cutting curves.
    pub tips: Vec<[f64; 3]>,
}

/// How much an [OmittedCut] leaves out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Omission {
    /// One piece left out.
    Piece,
    /// `left` of the band's `of` cut sections were passed over or left out.
    /// The count follows linking, so a split stroke can contribute several
    /// sections. The finding is the first of the most common refusals.
    Band {
        /// Sections passed over or left out.
        left: usize,
        /// Total linked and omitted sections after splits and backoff.
        of: usize,
    },
}

impl OmittedCut {
    /// Retain bounded geometry even on very dense finishes.
    pub const MAX_TRACES: usize = 48;

    /// The piece `error` refused.
    pub fn piece(error: &PlanError) -> Self {
        let mut finding = error.finding();
        finding.class = Class::Skipped;
        finding.severity = Severity::Note;
        Self {
            scope: Omission::Piece,
            finding,
            causes: Vec::new(),
            traces: error
                .omitted
                .as_deref()
                .map(|cut| cut.traces.clone())
                .unwrap_or_default(),
            counted_in_band: false,
            interval: error.omitted.as_deref().and_then(|cut| cut.interval),
        }
    }

    /// One note for a band with `of` linked and omitted sections, or
    /// `None` when no sections were omitted.
    pub(crate) fn band(pieces: Vec<Self>, of: usize) -> Option<Self> {
        // Keep the first of the commonest reasons as the primary finding.
        // A stock height at an entry is a measurement, not a different cause.
        let mut causes = Vec::new();
        for (index, piece) in pieces.iter().enumerate() {
            let code = &piece.finding.code;
            match causes.iter_mut().find(|(other, _, _)| other == code) {
                Some((_, count, _)) => *count += 1,
                None => causes.push((code.clone(), 1usize, index)),
            }
        }
        let common = causes
            .iter()
            .max_by_key(|(_, count, index)| (*count, std::cmp::Reverse(*index)))?
            .2;
        Some(Self {
            scope: Omission::Band {
                left: pieces.len(),
                of,
            },
            finding: pieces[common].finding.clone(),
            causes: causes
                .into_iter()
                .map(|(code, count, _)| (code, count))
                .collect(),
            traces: pieces
                .into_iter()
                .flat_map(|piece| piece.traces)
                .take(Self::MAX_TRACES)
                .collect(),
            counted_in_band: false,
            interval: None,
        })
    }

    /// The part-frame witness, when the refusal had one.
    pub fn at(&self) -> Option<Point3> {
        self.finding.at.map(|at| Point3::from_array(at.xyz))
    }
}

impl PlanError {
    /// Capture only this rejected piece, never an inferred connector.
    pub(crate) fn with_cut(mut self, pass: &ResolvedPass) -> Self {
        let curves = || {
            pass.samples
                .windows(2)
                .enumerate()
                .filter(|(_, pair)| pair[1].kind == MoveKind::Cut)
                .map(|(i, pair)| resolved_curve(pass, i, pair))
        };
        let length: f64 = curves().map(|curve| curve.length()).sum();
        let mut cut = OmittedCut::piece(&self);
        if length.is_finite() && length > 0.0 {
            let steps = (length / 0.8).ceil().clamp(4.0, 48.0) as usize;
            let mut tips = Vec::with_capacity(steps + 1);
            let mut start = 0.0;
            for curve in curves() {
                let end = start + curve.length();
                while tips.len() < steps {
                    let at = length * (tips.len() as f64 / steps as f64);
                    if at > end {
                        break;
                    }
                    tips.push(curve.point_at(at - start).to_array());
                }
                start = end;
            }
            tips.push(curves().next_back().unwrap().end().to_array());
            cut.traces.push(OmissionTrace {
                code: cut.finding.code.clone(),
                tips,
            });
        }
        self.omitted = Some(Box::new(cut));
        self
    }
}

/// Convert ordered checked pass pieces to canonical motion. A linker owns
/// entry, exit, order and clearance of every connector it supplies.
pub trait Linker: Send + Sync {
    /// Link passes in the operation's scene and stock state.
    fn link(
        &self,
        passes: &[ResolvedPass],
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
    ) -> Result<Linked<Vec<Span>>, PlanError>;

    /// Expose a known transfer limit for advisory pass scheduling.
    fn scheduling_constraints(&self) -> Option<SchedulingConstraints> {
        None
    }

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
    /// this environment's fixed scene and the avoid zones of the job it
    /// planned. A linker given a job with other avoid zones, or another part
    /// whose faces make them, checks those.
    fn link_resolved(
        &self,
        passes: ResolvedPasses<'_, '_>,
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
    ) -> Result<Linked<Vec<Span>>, PlanError> {
        self.link(passes.passes, job, env)
    }
}

/// Passes whose cutting moves, straight or curved, the pipeline checked in
/// one fixed scene and one job's avoid zones on one part: by resolution, or
/// by [check_supplied_cuts] for supplied passes.
pub struct ResolvedPasses<'passes, 'scene> {
    passes: &'passes [ResolvedPass],
    context: CutContext<'passes, 'scene>,
    /// Whether linking may also lean on that check to screen entries and
    /// to skip sweeping a link that retraces a cut in the fixed scene.
    shortcuts: bool,
    /// The current resolver produced the directed contact interval marks.
    /// Rechecking supplied cuts alone cannot establish those relationships.
    prepared_contacts: &'passes [(usize, usize)],
}

/// Inputs to the cutting sweeps. The borrows keep their identities live.
/// This describes a check's scope, never evidence that a pass was checked.
#[derive(Clone, Copy)]
pub(super) struct CutContext<'job, 'scene> {
    avoid: &'job [Avoid],
    scene: &'scene ClearanceScene<'scene>,
    /// Face avoid zones are built from this part's faces, not the scene's.
    part: &'scene TriMesh,
    assembly: &'scene Assembly,
    tolerance: ToleranceBudget,
}

impl<'job, 'scene> CutContext<'job, 'scene> {
    pub(super) fn of(job: &OpInput<'job>, env: &PlanEnv<'scene>) -> Self {
        Self {
            avoid: &job.selection().avoid,
            scene: env.scene,
            part: env.part,
            assembly: env.assembly,
            tolerance: env.tolerance,
        }
    }

    /// A new fixed fixture need not invalidate an unchanged keep-out. Both
    /// kinds of check depend on the assembly, tolerance and contact backend.
    pub(super) fn owed(&self, live: CutContext<'_, '_>) -> Owed {
        let common = std::ptr::eq(self.assembly, live.assembly)
            && self.tolerance == live.tolerance
            && self.scene.backend() == live.scene.backend();
        Owed {
            scene: !common || !std::ptr::eq(self.scene, live.scene),
            avoid: !live.avoid.is_empty()
                && (!common
                    || !std::ptr::eq(self.part, live.part)
                    || !(std::ptr::eq(self.avoid, live.avoid) || self.avoid == live.avoid)),
        }
    }
}

impl<'passes, 'scene> ResolvedPasses<'passes, 'scene> {
    pub(super) fn new(
        passes: &'passes [ResolvedPass],
        job: &'passes OpInput<'_>,
        env: &PlanEnv<'scene>,
        shortcuts: bool,
    ) -> Self {
        Self {
            passes,
            context: CutContext::of(job, env),
            shortcuts,
            prepared_contacts: &[],
        }
    }

    pub(super) fn with_prepared_contacts(mut self, joins: &'passes [(usize, usize)]) -> Self {
        self.prepared_contacts = joins;
        self
    }

    pub(crate) fn prepared_contacts(
        &self,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
    ) -> &'passes [(usize, usize)] {
        if self.owed(job, env).any(true) {
            &[]
        } else {
            self.prepared_contacts
        }
    }

    /// View the pipeline's passes in pattern order.
    pub fn as_slice(&self) -> &'passes [ResolvedPass] {
        self.passes
    }

    /// The sweeps a cutting move emitted exactly as supplied still needs
    /// for `job` in `env`. The fixed scene is proven for the same scene,
    /// assembly and tolerance, and the avoid zones in it only for the same
    /// zones on the same part, whose faces a face zone is made of.
    pub(crate) fn owed(&self, job: &OpInput<'_>, env: &PlanEnv<'_>) -> Owed {
        self.context.owed(CutContext::of(job, env))
    }

    /// Whether linking `job` in `env` may screen entries and skip the
    /// fixed-scene sweep of a retraced cut on the strength of the
    /// pipeline's check. The cut audit itself follows [Self::owed].
    pub(crate) fn shortcuts(&self, job: &OpInput<'_>, env: &PlanEnv<'_>) -> bool {
        self.shortcuts && !self.owed(job, env).scene
    }
}

/// Sweeps a cutting move still needs before it is emitted: in the fixed
/// scene, and against the avoid zones of the job it is emitted for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Owed {
    pub(crate) scene: bool,
    pub(crate) avoid: bool,
}

impl Owed {
    pub(crate) const ALL: Self = Self {
        scene: true,
        avoid: true,
    };

    /// Whether any sweep is owed, for a job that has avoid zones when
    /// `avoid` holds.
    pub(crate) fn any(self, avoid: bool) -> bool {
        self.scene || self.avoid && avoid
    }
}

/// What each emitted cutting move needs: `supplied` for one emitted exactly
/// as supplied, `changed` for one emitted at another axis or, for an arc or
/// helix, reversed. Reversing a line moves the tool through the same poses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CutAudit {
    pub(crate) supplied: Owed,
    pub(crate) changed: Owed,
}

impl CutAudit {
    pub(crate) const ALL: Self = Self {
        supplied: Owed::ALL,
        changed: Owed::ALL,
    };

    /// Proof for moves emitted as supplied, none for any other.
    pub(crate) fn proven(supplied: Owed) -> Self {
        Self {
            supplied,
            changed: Owed::ALL,
        }
    }

    /// What a cutting move along `curve` owes, emitted at its supplied axes
    /// when `axes` holds, in a pass `reversed` from how it was supplied.
    fn owed(self, curve: &Curve3, reversed: bool, axes: bool) -> Owed {
        let exact = matches!(curve, Curve3::Line { .. }) || !reversed;
        if exact && axes {
            self.supplied
        } else {
            self.changed
        }
    }
}

/// Toy-strategy and test linker. Withdraws along the tool axis, checks a
/// direct traverse at clearance, then feeds in axially.
#[derive(Debug, Clone, Copy, Default)]
pub struct DirectRetractLinker;

const AXIS_ROUNDOFF: f64 = 1.0e-12;

/// Tool motion along a validated curve at a single part-frame axis.
#[derive(Clone, Copy)]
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

    fn owned(&self) -> Option<(Box<dyn PoseCurve>, usize)> {
        Some((Box::new(*self), size_of::<Self>()))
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
    ) -> Result<Linked<Vec<Span>>, PlanError> {
        link_direct(passes, job, env, CutAudit::ALL).map(Linked::whole)
    }

    fn link_resolved(
        &self,
        passes: ResolvedPasses<'_, '_>,
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
    ) -> Result<Linked<Vec<Span>>, PlanError> {
        let audit = CutAudit::proven(passes.owed(job, env));
        link_direct(passes.as_slice(), job, env, audit).map(Linked::whole)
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
    let pieces: Vec<_> = passes.iter().map(|pass| (pass, false)).collect();
    sweep_cuts(&pieces, job, env, CutAudit::ALL)
}

/// Audit edited pieces in execution order. Changed moves owe both checks.
/// Every other move owes just the checks invalidated by the new context.
/// The caller commits the new evidence only after the entire audit succeeds.
pub(super) fn check_edits<'a>(
    pieces: impl Iterator<Item = (&'a ResolvedPass, Owed, &'a [usize])>,
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
) -> Result<(), PlanError> {
    let mut pending = pieces
        .filter(|(_, owed, changed)| {
            owed.any(!job.selection().avoid.is_empty()) || !changed.is_empty()
        })
        .peekable();
    if pending.peek().is_none() {
        return Ok(());
    }
    with_direct(job, env, None, false, |mut checker| {
        for (pass, owed, changed) in pending {
            env.cancellation.check(&job.op, Stage::Linking)?;
            checker.pass = Some(pass.info.id);
            checker.ends(pass)?;
            checker.checked_cuts(pass, None, false, CutAudit::proven(owed), changed)?;
        }
        Ok(())
    })
}

/// Sweep the cutting moves of validated `pieces`, each flagged when
/// reversed from how it was supplied, for whatever `audit` says they still
/// need. Nothing is built when no move needs anything.
pub(crate) fn audit_cuts(
    pieces: &[(&ResolvedPass, bool)],
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    audit: CutAudit,
) -> Result<(), PlanError> {
    let avoid = !job.selection().avoid.is_empty();
    let owes = |&(pass, reversed): &(&ResolvedPass, bool)| {
        pass.samples.windows(2).enumerate().any(|(index, pair)| {
            pair[1].kind.is_cutting()
                && audit
                    .owed(&resolved_curve(pass, index, pair), reversed, true)
                    .any(avoid)
        })
    };
    if !pieces.iter().any(owes) {
        return Ok(());
    }
    sweep_cuts(pieces, job, env, audit)
}

fn sweep_cuts(
    pieces: &[(&ResolvedPass, bool)],
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    audit: CutAudit,
) -> Result<(), PlanError> {
    with_direct(job, env, None, false, |mut checker| {
        for &(pass, reversed) in pieces {
            env.cancellation.check(&job.op, Stage::Linking)?;
            checker.pass = Some(pass.info.id);
            checker.ends(pass)?;
            checker.checked_cuts(pass, None, reversed, audit, &[])?;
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

/// Link with direct retracts, sweeping each cutting move for what `audit`
/// says it still needs.
fn link_direct(
    passes: &[ResolvedPass],
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    audit: CutAudit,
) -> Result<Vec<Span>, PlanError> {
    let include_fixture_support = passes.iter().any(ResolvedPass::has_fixture_split);
    let spans = with_direct(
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
                linker.checked_cuts(pass, fixed, false, audit, &[])?;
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
    )?;
    // This reference implementation can also be called outside the
    // pipeline. Its plane and support estimates cannot approve motion.
    let Some(stock) = env.stock else {
        if env
            .scene
            .obstacles()
            .any(|body| body.kind == chipwise_contact::ObstacleKind::Stock)
        {
            return Err(PlanError::new(
                &job.op,
                Stage::Linking,
                None,
                PlanErrorKind::CollisionUnresolved,
                "A stock obstacle needs its incoming stock view.",
            ));
        }
        return Ok(spans);
    };
    let path = Toolpath {
        op: job.op.clone(),
        tool: job.tool.clone(),
        spans,
        tolerance: Default::default(),
    };
    crate::link::certify_stock_path(stock, env.assembly, &path, env.tolerance, &env.cancellation)?;
    Ok(path.spans)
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
    /// one axis is emitted for the pass, otherwise at the supplied axes,
    /// for what `audit` says it still needs. A `reversed` pass was supplied
    /// the other way round.
    fn checked_cuts(
        &self,
        pass: &ResolvedPass,
        fixed: Option<Unit3>,
        reversed: bool,
        audit: CutAudit,
        changed: &[usize],
    ) -> Result<(), PlanError> {
        let (job, env) = (self.job, self.env);
        let avoid = self.avoids.is_some();
        if changed.is_empty() && !audit.supplied.any(avoid) && !audit.changed.any(avoid) {
            return Ok(());
        }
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
                let curve = resolved_curve(pass, index, pair);
                let line = matches!(curve, Curve3::Line { .. });
                let axes = from.axis == pair[0].axis && to.axis == pair[1].axis;
                let owed = if changed.binary_search(&index).is_ok() {
                    Owed::ALL
                } else {
                    audit.owed(&curve, reversed, axes)
                };
                let owed = Owed {
                    avoid: owed.avoid && self.avoids.is_some(),
                    ..owed
                };
                if !owed.scene && !owed.avoid {
                    return None;
                }
                let check = env.cancellation.check(&job.op, Stage::Linking);
                Some(check.and_then(|()| {
                    let motion = if line {
                        KnownMotion::Linear(linear_move(job, env, Stage::Linking, from, to)?)
                    } else {
                        KnownMotion::Fixed(FixedAxisCurve::new(curve, from.axis))
                    };
                    Ok((motion, from.tip, owed))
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
        self.checked_path(&motion, from.tip, false, Owed::ALL)
    }

    fn checked_path(
        &self,
        motion: &dyn PoseCurve,
        start: Point3,
        cut: bool,
        owed: Owed,
    ) -> Result<(), PlanError> {
        let options = sweep_options(self.env);
        let map = |error| PlanError::contact(&self.job.op, Stage::Linking, Some(start), error);
        if let Some(avoids) = self.avoids.filter(|_| owed.avoid)
            && let Some(hit) = avoids
                .sweep_hit(self.env.assembly, motion, options)
                .map_err(map)?
        {
            return Err(hit.error(self.job, Stage::Linking, self.pass));
        }
        if !owed.scene {
            return Ok(());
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

    /// Sweep a batch of cutting moves, each for what it still needs,
    /// reporting the first failure in order.
    fn checked_paths(
        &self,
        checks: &[Result<(KnownMotion, Point3, Owed), PlanError>],
    ) -> Result<(), PlanError> {
        if let [check] = checks {
            let (motion, start, owed) = check.as_ref().map_err(Clone::clone)?;
            return self.checked_path(motion.curve(), *start, true, *owed);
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
                let (motion, start, owed) = check.as_ref().ok()?;
                Some((i, motion.curve(), *start, *owed))
            })
            .collect();
        let map =
            |start, error| PlanError::contact(&self.job.op, Stage::Linking, Some(start), error);
        if let Some(avoid) = self.avoids {
            let avoiding: Vec<_> = pending.iter().filter(|check| check.3.avoid).collect();
            let curves: Vec<_> = avoiding.iter().map(|check| check.1).collect();
            let hits = avoid.sweep_hits(self.env.assembly, &curves, options);
            for (&&(i, _, start, _), (hit, work)) in avoiding.iter().zip(hits) {
                results[i].1.merge(work);
                results[i].0 = match hit {
                    Err(error) => Err(map(start, error)),
                    Ok(Some(hit)) => Err(hit.error(self.job, Stage::Linking, self.pass)),
                    Ok(None) => Ok(()),
                };
            }
        }
        pending.retain(|&(i, _, _, owed)| owed.scene && results[i].0.is_ok());
        let pending: Vec<_> = pending
            .into_iter()
            .map(|(i, curve, start, _)| (i, curve, start))
            .collect();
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
        let mut tag = tag.clone();
        if kind == MoveKind::Retract
            && from
                .axis
                .get()
                .to_array()
                .into_iter()
                .filter(|&v| v != 0.)
                .count()
                > 1
        {
            tag.axial_rise =
                chipwise_toolpath::AxialRise::new(from.tip, to.tip, from.axis).map(Box::new);
        }
        self.line(from, to, kind, &tag);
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
