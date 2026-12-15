//! In-memory clearance evidence for resolving, editing and relinking passes.
use super::{
    Linked, Linker, OpInput, Owed, PlanEnv, PlanError, PlanOptions, PlanStats, ResolvedOperation,
    ResolvedPass, ResolvedPasses, SplitReason, finish_plan, linker, resolution_shortcuts,
    resolve_with_options, stats,
};
use chipwise_geom::{Curve3, tolerance::ToleranceUse};
use chipwise_toolpath::Toolpath;

type Scope<'a> = linker::CutContext<'a, 'a>;

/// What the check of one pass covers.
#[derive(Clone)]
struct Evidence<'a> {
    /// Where its cutting moves were checked, if they were.
    scope: Option<Scope<'a>>,
    /// Whether linking may screen entries and skip sweeping a retraced cut
    /// on the strength of the check.
    shortcuts: bool,
    /// Moves made since the check, by index, ascending. They owe a check in
    /// the scope's scene.
    changed: Vec<usize>,
}

impl Evidence<'_> {
    fn none() -> Self {
        Self {
            scope: None,
            shortcuts: true,
            changed: Vec::new(),
        }
    }
}

impl Evidence<'_> {
    fn owed(&self, live: Scope<'_>) -> Owed {
        self.scope.map_or(Owed::ALL, |checked| checked.owed(live))
    }
}

/// Resolved passes, each with the evidence that its cutting moves were
/// checked, for edits and relinking without checking again what is proven.
///
/// Only the pipeline makes evidence: by resolving passes, or by checking
/// what they owe when they are linked. It belongs to its pass and covers
/// the fixed scene, assembly and tolerance, and the avoid zones on the part,
/// that the pass was checked in. Each is borrowed while the evidence
/// stands, and linking in any other owes the checks it differs by. Stock,
/// links, the machine and previews are checked as linking always checks
/// them.
///
/// Passes may be reordered and removed with their evidence. A pass edited
/// through [Self::pass_mut] loses its evidence before the edit can begin,
/// so an edit that unwinds leaves it owing a full check, as do new passes.
/// [Self::keep_samples] and [Self::stop_within] keep the evidence of the
/// moves they keep whole or along a proven straight move, and owe only
/// the moves they make.
pub struct CheckedPasses<'a> {
    passes: Vec<ResolvedPass>,
    evidence: Vec<Evidence<'a>>,
}

impl std::fmt::Debug for CheckedPasses<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let checked: Vec<_> = self
            .evidence
            .iter()
            .map(|evidence| evidence.scope.is_some() && evidence.changed.is_empty())
            .collect();
        f.debug_struct("CheckedPasses")
            .field("passes", &self.passes.len())
            .field("checked", &checked)
            .finish()
    }
}

impl<'a> CheckedPasses<'a> {
    /// Resolve `job` in `env` as [resolve_with_options] does, each pass
    /// proven where it was resolved. The rest of the resolution is returned
    /// without its passes.
    pub fn resolve<'j: 'a, 'e: 'a>(
        job: &OpInput<'j>,
        env: &PlanEnv<'e>,
        options: &PlanOptions,
    ) -> Result<(Self, ResolvedOperation), PlanError> {
        let resolved = resolve_with_options(job, env, options)?;
        Ok(Self::from_resolved(job, env, options, resolved))
    }

    pub(super) fn from_resolved<'j: 'a, 'e: 'a>(
        job: &OpInput<'j>,
        env: &PlanEnv<'e>,
        options: &PlanOptions,
        mut resolved: ResolvedOperation,
    ) -> (Self, ResolvedOperation) {
        let passes = std::mem::take(&mut resolved.passes);
        let shortcuts = resolution_shortcuts(job, options);
        (
            Self::checked(passes, Scope::of(job, env), shortcuts),
            resolved,
        )
    }

    /// Passes checked in `scope`.
    fn checked(passes: Vec<ResolvedPass>, scope: Scope<'a>, shortcuts: bool) -> Self {
        let evidence = Evidence {
            scope: Some(scope),
            shortcuts,
            changed: Vec::new(),
        };
        Self {
            evidence: vec![evidence; passes.len()],
            passes,
        }
    }

    /// Supplied passes, such as restored or authored ones, with no evidence.
    pub fn unchecked(passes: Vec<ResolvedPass>) -> Self {
        Self {
            evidence: vec![Evidence::none(); passes.len()],
            passes,
        }
    }

    /// The passes in order.
    pub fn as_slice(&self) -> &[ResolvedPass] {
        &self.passes
    }

    /// The number of passes.
    pub fn len(&self) -> usize {
        self.passes.len()
    }

    /// Whether there are no passes.
    pub fn is_empty(&self) -> bool {
        self.passes.is_empty()
    }

    /// The passes, without their evidence.
    pub fn into_passes(self) -> Vec<ResolvedPass> {
        self.passes
    }

    /// Whether every cutting move of pass `index` is proven for `job` in
    /// `env`, so linking there sweeps none of them again.
    pub fn is_proven(&self, index: usize, job: &OpInput<'_>, env: &PlanEnv<'_>) -> bool {
        let evidence = &self.evidence[index];
        evidence.changed.is_empty() && !evidence.owed(Scope::of(job, env)).any(true)
    }

    /// Append a pass, which owes a full check.
    pub fn push(&mut self, pass: ResolvedPass) {
        self.passes.push(pass);
        self.evidence.push(Evidence::none());
    }

    /// Insert a pass at `index`, which owes a full check.
    pub fn insert(&mut self, index: usize, pass: ResolvedPass) {
        self.passes.insert(index, pass);
        self.evidence.insert(index, Evidence::none());
    }

    /// Append `other`'s passes, each with its own evidence.
    pub fn extend(&mut self, other: Self) {
        self.passes.extend(other.passes);
        self.evidence.extend(other.evidence);
    }

    /// Remove and return pass `index`.
    pub fn remove(&mut self, index: usize) -> ResolvedPass {
        self.evidence.remove(index);
        self.passes.remove(index)
    }

    /// Keep the passes `keep` accepts, in order. `keep` sees every pass
    /// before any is removed, so if it unwinds none is.
    pub fn retain(&mut self, mut keep: impl FnMut(&ResolvedPass) -> bool) {
        let kept: Vec<bool> = self.passes.iter().map(&mut keep).collect();
        let mut flags = kept.iter().copied();
        self.passes.retain(|_| flags.next() == Some(true));
        let mut flags = kept.iter().copied();
        self.evidence.retain(|_| flags.next() == Some(true));
    }

    /// Keep the passes at the indices in `order`, in that order.
    ///
    /// # Panics
    ///
    /// When an index is out of range or listed twice, before any change.
    pub fn arrange(&mut self, order: &[usize]) {
        let mut listed = vec![false; self.passes.len()];
        for &index in order {
            assert!(
                index < listed.len() && !std::mem::replace(&mut listed[index], true),
                "pass {index} is out of range or listed twice"
            );
        }
        let passes = std::mem::take(&mut self.passes);
        let evidence = std::mem::take(&mut self.evidence);
        let mut slots: Vec<_> = passes.into_iter().zip(evidence).map(Some).collect();
        let (passes, evidence): (Vec<_>, Vec<_>) = order
            .iter()
            .filter_map(|&index| slots[index].take())
            .unzip();
        self.passes = passes;
        self.evidence = evidence;
    }

    /// Edit pass `index`. It loses its evidence first, so it owes a full
    /// check however the edit ends.
    pub fn pass_mut(&mut self, index: usize) -> &mut ResolvedPass {
        let pass = &mut self.passes[index];
        self.evidence[index] = Evidence::none();
        pass
    }

    /// Keep only the samples of pass `index` listed in `keep`. A kept pair
    /// that had samples between them is joined by a straight move, which
    /// owes a check. Moves kept whole keep their evidence. A pass that no
    /// longer starts or ends where it did has a trimmed end there.
    ///
    /// # Panics
    ///
    /// Unless `keep` lists two or more of the pass's samples in increasing
    /// order, before any change.
    pub fn keep_samples(&mut self, index: usize, keep: &[usize]) {
        let pass = &mut self.passes[index];
        let n = pass.samples.len();
        assert!(
            keep.len() >= 2
                && keep.windows(2).all(|pair| pair[0] < pair[1])
                && keep[keep.len() - 1] < n,
            "keep two or more samples of the pass in increasing order"
        );
        let evidence = &mut self.evidence[index];
        if evidence.scope.is_some() {
            evidence.changed = keep
                .windows(2)
                .enumerate()
                .filter(|(_, pair)| {
                    pair[1] != pair[0] + 1 || evidence.changed.binary_search(&pair[0]).is_ok()
                })
                .map(|(moved, _)| moved)
                .collect();
        }
        if pass.curves.len() + 1 == n {
            pass.curves = keep
                .windows(2)
                .map(|pair| {
                    if pair[1] == pair[0] + 1 {
                        pass.curves[pair[0]]
                    } else {
                        Curve3::Line {
                            from: pass.samples[pair[0]].tip,
                            to: pass.samples[pair[1]].tip,
                        }
                    }
                })
                .collect();
        }
        if keep[0] != 0 {
            pass.split_before = Some(SplitReason::PoseCollision);
        }
        if keep[keep.len() - 1] != n - 1 {
            pass.split_after = Some(SplitReason::PoseCollision);
        }
        pick(&mut pass.samples, keep, n);
        pick(&mut pass.axis_decisions, keep, n);
        pick(&mut pass.off_contact, keep, n);
        if let Some(parameters) = pass.guide_parameters.as_mut() {
            pick(parameters, keep, n);
        }
    }

    /// Keep pass `index` up to fraction `at` of its move `motion`, which
    /// becomes a trimmed end as a trim at an obstacle leaves it. What is kept
    /// of a straight move at one tool axis lies on that move, so it keeps
    /// the move's evidence; a shortened move whose axis turns owes a check.
    ///
    /// # Panics
    ///
    /// When the move is past the end, `at` is not in (0, 1], or an arc or
    /// helix would be cut short, before any change.
    pub fn stop_within(&mut self, index: usize, motion: usize, at: f64) {
        let pass = &mut self.passes[index];
        let n = pass.samples.len();
        assert!(
            motion < n.saturating_sub(1) && at > 0.0 && at <= 1.0,
            "stop within a move of the pass, more than none of it"
        );
        let straight = pass
            .curves
            .get(motion)
            .is_none_or(|curve| matches!(curve, Curve3::Line { .. }));
        assert!(at == 1.0 || straight, "an arc or helix is kept whole");
        let [from, to] = [&pass.samples[motion], &pass.samples[motion + 1]];
        let shortened = at < 1.0;
        let turns = from.axis != to.axis;
        let (start, tip) = (from.tip, from.tip.lerp(to.tip, at));
        let end = motion + 2;
        let parameter = pass
            .guide_parameters
            .as_ref()
            .filter(|values| values.len() == n)
            .map(|values| values[motion] + (values[motion + 1] - values[motion]) * at);
        let evidence = &mut self.evidence[index];
        evidence.changed.retain(|&changed| changed <= motion);
        if shortened && turns && evidence.changed.last() != Some(&motion) {
            evidence.changed.push(motion);
        }
        truncate(&mut pass.samples, end, n);
        truncate(&mut pass.curves, end - 1, n - 1);
        truncate(&mut pass.axis_decisions, end, n);
        truncate(&mut pass.off_contact, end, n);
        if let Some(values) = pass.guide_parameters.as_mut() {
            truncate(values, end, n);
        }
        if shortened {
            if let Some(last) = pass.samples.last_mut() {
                last.tip = tip;
                last.contact = None;
            }
            if pass.off_contact.len() == end {
                pass.off_contact[end - 1] = None;
            }
            if let (Some(values), Some(parameter)) = (pass.guide_parameters.as_mut(), parameter) {
                values[end - 1] = parameter;
            }
            if let Some(curve) = pass.curves.get_mut(motion) {
                *curve = Curve3::Line {
                    from: start,
                    to: tip,
                };
            }
        }
        if shortened || end < n {
            pass.split_after = Some(SplitReason::PoseCollision);
        }
    }

    /// Link the passes for `job` in `env`, as [super::link_resolved] does, after
    /// checking in pass order only what their evidence does not cover
    /// there. What passes is kept as evidence, so a retry owes nothing for
    /// it. The linker is offered the passes as [ResolvedPasses] proven in
    /// this scene, and keeps its own stock, link and machine checks.
    pub fn link<'j: 'a, 'e: 'a>(
        &mut self,
        job: &OpInput<'j>,
        env: &mut PlanEnv<'e>,
        linker: &dyn Linker,
        tolerance: ToleranceUse,
    ) -> Result<Linked<Toolpath>, PlanError> {
        stats::log_timings(&job.op, "link", |stats| {
            self.link_inner(job, env, linker, tolerance, stats)
        })
    }

    /// [Self::link], with stage times and deterministic work counts,
    /// rechecks included.
    pub fn link_with_stats<'j: 'a, 'e: 'a>(
        &mut self,
        job: &OpInput<'j>,
        env: &mut PlanEnv<'e>,
        linker: &dyn Linker,
        tolerance: ToleranceUse,
    ) -> Result<(Linked<Toolpath>, PlanStats), PlanError> {
        let mut stats = PlanStats::default();
        let path = self.link_inner(job, env, linker, tolerance, Some(&mut stats))?;
        Ok((path, stats))
    }

    fn link_inner<'j: 'a, 'e: 'a>(
        &mut self,
        job: &OpInput<'j>,
        env: &mut PlanEnv<'e>,
        linker: &dyn Linker,
        tolerance: ToleranceUse,
        stats: Option<&mut PlanStats>,
    ) -> Result<Linked<Toolpath>, PlanError> {
        let live = Scope::of(job, env);
        finish_plan(job, env, tolerance, stats, |env| {
            self.recheck(job, env, live)?;
            let shortcuts = self.evidence.iter().all(|evidence| evidence.shortcuts);
            let passes = ResolvedPasses::new(&self.passes, job, env, shortcuts);
            linker.link_resolved(passes, job, env)
        })
    }

    /// Update the scope and the changed-motion list together. In particular
    /// a failure at a later move in a new job must not leave an earlier edit
    /// marked checked in the previous job.
    fn recheck(
        &mut self,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        live: Scope<'a>,
    ) -> Result<(), PlanError> {
        let pieces = self
            .passes
            .iter()
            .zip(&self.evidence)
            .map(|(pass, proof)| (pass, proof.owed(live), proof.changed.as_slice()));
        linker::check_edits(pieces, job, env)?;
        for proof in &mut self.evidence {
            proof.scope = Some(live);
            proof.changed.clear();
        }
        Ok(())
    }
}

/// Keep the listed indices of a per-sample vector of `n` entries.
fn pick<T>(items: &mut Vec<T>, keep: &[usize], n: usize) {
    if items.len() == n {
        let mut index = 0;
        items.retain(|_| {
            let kept = keep.binary_search(&index).is_ok();
            index += 1;
            kept
        });
    }
}

/// Keep the first `len` entries of a vector of `n`.
fn truncate<T>(items: &mut Vec<T>, len: usize, n: usize) {
    if items.len() == n {
        items.truncate(len);
    }
}
