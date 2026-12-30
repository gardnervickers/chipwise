//! Audit the assembled prepared path against the operation's chronological stock.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, mpsc},
    time::Instant,
};

use chipwise_contact::{
    ClearanceChecker, ClearanceScene, Contact, LevelCertificate, ObstacleKind, PoseCurve,
    SweepOptions, SweepStatus, ToolPose,
};
use chipwise_cutter::{Assembly, CutterShape};
use chipwise_finding::{At, Body, Class, Code, Finding, Frame, MoveFraction, Severity, ToolPart};
use chipwise_geom::{Aabb3, Curve3, Point3, Unit3};
use chipwise_stockview::{
    CommitOptions, Component, Presence, Region, StockHandoff, StockTimingSummary, StockView,
    ToolTable, swept_stock_probe,
};
use chipwise_toolpath::{OpId, ToolId, Toolpath};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::link::{PreparedAudit, PreparedIntent, PreparedLeg, PreparedStream};
use crate::{
    motion::{MotionHead, MotionTrial},
    pattern::PatternCtx,
};

use super::{
    CancellationToken, FixedAxisCurve, OpInput, PlanEnv, PlanError, PlanErrorKind, PoseHitKind,
    PoseObstacles, Projection, Stage,
};
use chipwise_geom::tolerance::{ToleranceBudget, ToleranceStage};

/// A witnessed collision on a canonical move, in part coordinates.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PathCollision {
    /// Canonical span index.
    pub span: usize,
    /// Move index within the span.
    pub item: usize,
    /// Fraction of the move's own curve from its start to its end.
    pub fraction: f64,
    /// Programmed tip position at the finding in the part frame.
    pub at: Point3,
    /// Plain one-line description for the machinist.
    pub text: String,
    /// What met what, as the check that found it reports it. It carries no
    /// place and no words: those are the fields above.
    pub cause: Finding,
}

impl PathCollision {
    /// A contact on move `item` of `span`, with the cause its check gives.
    pub fn new(
        span: usize,
        item: usize,
        fraction: f64,
        at: Point3,
        text: impl Into<String>,
        cause: Finding,
    ) -> Self {
        Self {
            span,
            item,
            fraction,
            at,
            text: text.into(),
            // Spans move as the path is published, so the station is kept
            // only on this record.
            cause: Finding {
                at: None,
                source: None,
                move_fraction: None,
                detail: None,
                ..cause
            },
        }
    }

    /// A contact the refusal `error` describes, kept on the path in its words.
    pub fn refused(span: usize, item: usize, fraction: f64, at: Point3, error: &PlanError) -> Self {
        Self::new(
            span,
            item,
            fraction,
            at,
            error.message.clone(),
            error.finding(),
        )
    }

    /// Station of a tip on a chord of a constant-feed curve. Project the
    /// tip into the curve plane. Replay progress disambiguates the winding
    /// of the angle, including a return to the start on a later revolution.
    /// A straight move has one chord and uniform speed.
    pub fn replay_fraction(curve: &Curve3, tip: Point3, progress: f64) -> f64 {
        let (&from, &center, &normal) = match curve {
            Curve3::Line { .. } => return progress,
            Curve3::Arc {
                from,
                center,
                normal,
                ..
            }
            | Curve3::Helix {
                from,
                center,
                normal,
                ..
            } => (from, center, normal),
        };
        let axis = normal.get();
        let planar = |p: Point3| {
            let offset = p - center;
            offset - axis * offset.dot(axis)
        };
        let (start, toward) = (planar(from), planar(tip));
        let angle = chipwise_trig::atan2(start.cross(toward).dot(axis), start.dot(toward));
        let sweep = curve.sweep().expect("circular curve");
        let tau = std::f64::consts::TAU;
        let turn = ((progress * sweep - angle) / tau).round();
        ((angle + tau * turn) / sweep).clamp(0.0, 1.0)
    }

    /// The cause of a part of the tool meeting standing stock.
    pub fn stock_contact(component: Component) -> Finding {
        Finding {
            tool_part: Some(match component {
                Component::Cutter => ToolPart::Cutter,
                Component::Shank => ToolPart::Shank,
                Component::Holder => ToolPart::Holder,
            }),
            body: Some(Body::Stock),
            ..cause("stock_contact", Class::Collision)
        }
    }

    /// The contact at its part-frame witness and its station on the
    /// canonical move. The host supplies the setup.
    pub fn finding(&self) -> Finding {
        let source = u32::try_from(self.span)
            .ok()
            .zip(u32::try_from(self.item).ok())
            .map(|(span, index)| chipwise_finding::Span { span, index });
        Finding {
            at: Some(At {
                frame: Frame::Part,
                xyz: self.at.to_array(),
            }),
            source,
            move_fraction: MoveFraction::new(self.fraction),
            detail: Some(self.text.clone()),
            ..self.cause.clone()
        }
    }
}

/// A kept contact's cause where no refusal carries it.
fn cause(name: &str, class: Class) -> Finding {
    Finding::new(Code::scoped("plan", name), class, Severity::Error)
}

/// The cutter removes material inside the part, `depth` mm deep.
pub(super) fn part_gouge(depth: f64) -> Finding {
    Finding {
        tool_part: Some(ToolPart::Cutter),
        body: Some(Body::Part),
        observed: Some(depth),
        ..cause("part_gouge", Class::Gouge)
    }
}

/// The cutter could not be certified clear of the part.
pub(super) fn part_gouge_unverified() -> Finding {
    Finding {
        tool_part: Some(ToolPart::Cutter),
        body: Some(Body::Part),
        ..cause("part_gouge_unverified", Class::Inconclusive)
    }
}

/// An assembled path for inspection. Any collision blocks posting.
#[derive(Debug)]
pub struct PreparedPreview {
    /// The complete validated path supplied by the planner.
    pub path: Toolpath,
    /// Collision witnesses on the final motion in execution order.
    pub collisions: Vec<PathCollision>,
    /// Original diagnostic for the first contact, including tool geometry.
    pub first_refusal: Option<Box<PlanError>>,
    /// The audit's stock, for the commit of `path` on the incoming stock
    /// (see [chipwise_stockview::StockSnapshot::commit_audited]): that
    /// stock cut by the path's legs in order, from the first, as far as
    /// the audit cut them all. `None` when it left one out or met a
    /// contact.
    pub audited: Option<StockHandoff>,
}

/// Audit final prepared motion for inspection. Tentative links must still
/// pass their audit. An unresolved sweep on the final path blocks posting.
pub fn preview_prepared(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
) -> Result<PreparedPreview, PlanError> {
    let step = job.pattern.prepared_posted_step().ok_or_else(|| {
        PlanError::new(
            &job.op,
            Stage::Pattern,
            None,
            PlanErrorKind::InvalidInput,
            "Collision preview requires prepared motion.",
        )
    })?;
    finish_path(job, env, step, AuditMode::Preview)
}

pub(super) fn finish(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    step: f64,
) -> Result<Toolpath, PlanError> {
    finish_path(job, env, step, AuditMode::Strict).map(|preview| preview.path)
}

fn finish_path(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    step: f64,
    mode: AuditMode,
) -> Result<PreparedPreview, PlanError> {
    let invalid = |message| {
        PlanError::new(
            &job.op,
            Stage::Pattern,
            None,
            PlanErrorKind::InvalidInput,
            message,
        )
    };
    if !matches!(job.projection, Projection::CheckOnly)
        || job.region.is_some()
        || job.selection().has_filters()
        || !job.selection().avoid.is_empty()
        || job.fit_located_arcs
        || !(step.is_finite() && step > 0.0 && step <= env.tolerance.total())
    {
        return Err(invalid(
            "Prepared motion needs check-only fixed-axis input, no clipping, and a valid posting step.",
        ));
    }
    let incoming = env
        .stock
        .ok_or_else(|| invalid("Prepared motion needs replayable incoming stock."))?;
    env.cancellation.check(&job.op, Stage::Pattern)?;
    let timing = std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some();
    let scope = AuditScope {
        job,
        scene: env.scene,
        pose_obstacles: env.pose_obstacles,
        assembly: env.assembly,
        cancellation: &env.cancellation,
        incoming,
        op: &job.op,
        tool: &job.tool,
        tolerance: &env.tolerance,
        step,
        timing,
    };
    let generate = Instant::now();
    let mut judge = Judge::new(&scope);
    let generated = job.pattern.generate_prepared_judged(
        &PatternCtx {
            op: &job.op,
            chart: job.chart,
            region: None,
            cutter: env.assembly.cutter(),
            tolerance: &env.tolerance,
            stock: env.stock,
            depth: job.depth,
            cancellation: &env.cancellation,
        },
        &mut judge,
    );
    let (path, stream) = generated.and_then(|stream| {
        let path = stream.assemble(&job.op, &job.tool)?;
        let validation = super::validation_options(env);
        path.validate(&validation).map_err(|errors| {
            let first = &errors[0];
            PlanError::new(
                &job.op,
                Stage::Validation,
                first.location,
                PlanErrorKind::Validation,
                first.to_string(),
            )
        })?;
        // Assembly requires a nonempty stream. Check its axis even if
        // the whole stream matches an already audited prefix.
        job.check_explicit_axis(stream.legs[0].from, stream.axis)?;
        if !env
            .admissible
            .contains(stream.axis, validation.axis_continuity)
        {
            return Err(invalid("The machine cannot reach the prepared tool axis."));
        }
        Ok((path, stream))
    })?;
    if timing {
        eprintln!(
            "prepared audit: generated {} legs in {:.3} ms, {} accepted from {} offers, {} refused",
            stream.legs.len(),
            generate.elapsed().as_secs_f64() * 1000.0,
            judge.accepted.len(),
            judge.offers,
            judge.refused,
        );
    }
    let settled = judge.accepted.is_empty()
        || judge.accepted_axis == Some(stream.axis)
            && stream.legs.get(..judge.accepted.len()).is_some_and(|legs| {
                legs.iter()
                    .zip(&judge.accepted)
                    .all(|(a, b)| same_leg(a, b))
            });
    if !settled {
        // The planner returned motion other than what it had accepted.
        // Audit the final stream from the incoming stock instead.
        judge = Judge::new(&scope);
    }
    // What the planner did not offer is audited now. A refusal here keeps
    // the attempted prefix in the report.
    let verdict = judge.walk(stream.axis, &stream.legs[judge.accepted.len()..], mode);
    let run = judge.finish(verdict);
    let AuditRun {
        verdict,
        mut report,
        stock_timings,
        collisions,
        first_refusal,
        audited,
    } = run;
    for leg in &stream.legs {
        report.levels.entry(leg.source.level).or_default();
    }
    if let Some(stock_timings) = stock_timings {
        for (level, summary) in stock_timings {
            for (phase, count, elapsed) in summary.phases() {
                eprintln!(
                    "chipwise-stockview timing: {} prepared audit level {level} {phase} {count} calls {:.3} ms total",
                    path.op.0,
                    elapsed.as_secs_f64() * 1000.0,
                );
            }
        }
        eprintln!(
            "prepared audit: end after {:.3} ms auditing, {:.3} ms after generation began",
            report.audit_ms,
            generate.elapsed().as_secs_f64() * 1000.0,
        );
    }
    report.failure = verdict.as_ref().err().map(ToString::to_string);
    job.pattern.record_prepared_audit(&report)?;
    verdict?;
    Ok(PreparedPreview {
        path,
        collisions,
        first_refusal,
        audited,
    })
}

fn same_leg(a: &PreparedLeg, b: &PreparedLeg) -> bool {
    a.from == b.from
        && a.to == b.to
        && a.kind == b.kind
        && a.feed == b.feed
        && a.intent == b.intent
        && a.turn == b.turn
        && (a.source.level, a.source.pass, a.source.chord)
            == (b.source.level, b.source.pass, b.source.chord)
}

/// Legs whose fixed-scene clearance is certified together before the
/// chronological stock walk. Bounds the work done past a failing leg.
const SCENE_BATCH: usize = 256;

/// What the walk's stock takes of legs it has cleared.
enum Taken {
    /// The stock after them, and after the legs not taken before them.
    Cut(Arc<dyn StockView>),
    /// The stock after them alone: the legs not taken before them are left
    /// out of it.
    Alone(Arc<dyn StockView>),
    /// They remove nothing from the stock and meet nothing in it.
    Nothing,
    /// The stock does not take what they did: a contact, or travel that cut.
    Untaken,
}

/// Inputs to the chronological audit that may be shared with its thread.
struct AuditScope<'a> {
    job: &'a OpInput<'a>,
    scene: &'a ClearanceScene<'a>,
    pose_obstacles: Option<&'a dyn PoseObstacles>,
    assembly: &'a Assembly,
    cancellation: &'a CancellationToken,
    incoming: &'a dyn StockView,
    op: &'a OpId,
    tool: &'a ToolId,
    tolerance: &'a ToleranceBudget,
    step: f64,
    timing: bool,
}

struct AuditRun {
    collisions: Vec<PathCollision>,
    first_refusal: Option<Box<PlanError>>,
    verdict: Result<(), PlanError>,
    report: PreparedAudit,
    stock_timings: Option<BTreeMap<u32, StockTimingSummary>>,
    /// See [PreparedPreview::audited].
    audited: Option<StockHandoff>,
}

impl AuditRun {
    fn merge_report(&mut self, suffix: PreparedAudit) {
        for (level, added) in suffix.levels {
            let row = self.report.levels.entry(level).or_default();
            row.audited += added.audited;
            row.clear += added.clear;
            row.contacts += added.contacts;
            row.unresolved += added.unresolved;
            row.columns_tested += added.columns_tested;
        }
    }
}

/// The audit as the planner sees it while generating: one walk over the
/// accepted legs, which a refused offer leaves where it was.
struct Judge<'a> {
    scope: &'a AuditScope<'a>,
    walk: Option<Walk<'a>>,
    motion: MotionHead<WalkState>,
    run: AuditRun,
    accepted: Vec<PreparedLeg>,
    accepted_axis: Option<Unit3>,
    offers: usize,
    refused: usize,
    elapsed_ms: f64,
}

/// Expose the branch through the judge for the duration of a group callback.
struct Group<'j, 'a> {
    judge: &'j mut Judge<'a>,
    trial: Option<MotionTrial<WalkState>>,
    report: Option<PreparedAudit>,
    accepted: (usize, Option<Unit3>),
    had_walk: bool,
}

impl<'j, 'a> Group<'j, 'a> {
    fn new(judge: &'j mut Judge<'a>) -> Self {
        let mut trial = judge.motion.fork();
        std::mem::swap(&mut judge.motion, trial.head_mut());
        Self {
            report: Some(std::mem::take(&mut judge.run.report)),
            accepted: (judge.accepted.len(), judge.accepted_axis),
            had_walk: judge.walk.is_some(),
            judge,
            trial: Some(trial),
        }
    }

    fn restore_head(&mut self) -> Option<MotionTrial<WalkState>> {
        let mut trial = self.trial.take()?;
        std::mem::swap(&mut self.judge.motion, trial.head_mut());
        Some(trial)
    }

    fn finish(mut self, take: bool) -> Result<bool, PlanError> {
        if !take {
            return Ok(false);
        }
        let trial = self.restore_head().expect("group trial");
        let scope = self.judge.scope;
        let result = self.judge.motion.publish(
            trial,
            || scope.cancellation.check(scope.op, Stage::Linking),
            || stale_motion(scope.op),
        );
        retire_trial(&self.judge.walk, &self.judge.motion, result)?;
        let report = self.report.take().expect("group report");
        let suffix = std::mem::replace(&mut self.judge.run.report, report);
        self.judge.run.merge_report(suffix);
        Ok(true)
    }
}

impl Drop for Group<'_, '_> {
    fn drop(&mut self) {
        if let Some(trial) = self.restore_head()
            && let Some(walk) = &self.judge.walk
        {
            walk.retire_replaced(Some(trial.into_state()), self.judge.motion.state());
        }
        if let Some(report) = self.report.take() {
            self.judge.run.report = report;
            self.judge.accepted.truncate(self.accepted.0);
            self.judge.accepted_axis = self.accepted.1;
            if !self.had_walk
                && let Some(walk) = self.judge.walk.take()
            {
                walk.retire();
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AuditMode {
    Offer,
    Strict,
    Preview,
}

// Restrict early termination to an identified geometric failure before
// any removal. Keep the full audit for invalid input, missing evidence,
// resource limits, and any failure without a matching command station.
fn refused_arrival(legs: &[PreparedLeg], failed: usize, error: &PlanError) -> bool {
    use super::{LinkRefusal, StockMotionFailure};
    use chipwise_stockview::proof::Reason;

    matches!(error.link_refusal, Some(LinkRefusal::StockMotion {
        leg: Some((span, 0)),
        failure: StockMotionFailure::Contact { .. } | StockMotionFailure::Unresolved {
            component: Some(_),
            reason: Reason::Boundary | Reason::Contact,
        },
    }) if span == failed)
        && legs.get(..=failed).is_some_and(|prefix| {
            prefix
                .iter()
                .all(|leg| leg.intent != PreparedIntent::Remove)
        })
}

impl<'a> Judge<'a> {
    fn new(scope: &'a AuditScope<'a>) -> Self {
        Self {
            scope,
            walk: None,
            motion: MotionHead::new(WalkState {
                proof: None,
                successor: None,
                unswept: 0,
                whole: scope.incoming.handoff().is_some(),
                axis: None,
                batched: 0,
            }),
            run: AuditRun {
                collisions: Vec::new(),
                first_refusal: None,
                verdict: Ok(()),
                report: PreparedAudit::default(),
                stock_timings: scope.timing.then(BTreeMap::new),
                audited: None,
            },
            accepted: Vec::new(),
            accepted_axis: None,
            offers: 0,
            refused: 0,
            elapsed_ms: 0.0,
        }
    }

    /// Audit `legs` after the accepted ones. On refusal, the first refused
    /// leg's index comes back with the error, and for a tentative offer the walk
    /// and its report are put back as they were.
    fn walk(
        &mut self,
        axis: Unit3,
        legs: &[PreparedLeg],
        mode: AuditMode,
    ) -> Result<(), (usize, PlanError)> {
        if legs.is_empty() {
            return Ok(());
        }
        let start = Instant::now();
        let scope = self.scope;
        let walk = match &mut self.walk {
            Some(walk) => walk,
            None => self.walk.insert(scope.walk().map_err(|error| (0, error))?),
        };
        let mut trial = self.motion.fork();
        let mut index = self.motion.end();
        let mut report = PreparedAudit::default();
        // Every check is against the incoming head. Certify the original
        // offer, including whole-path validation, before committing a long
        // speculative cut behind an approach that may already be refused.
        let certify = |state: &mut WalkState, failed: &mut Option<usize>| {
            let path = PreparedStream {
                op: scope.op.clone(),
                tool: scope.tool.clone(),
                axis,
                legs: legs.to_vec(),
            }
            .assemble(scope.op, scope.tool)?;
            crate::link::certify_offer(
                &mut state.proof,
                scope.incoming,
                scope.assembly,
                &path,
                *scope.tolerance,
                scope.cancellation,
                failed.insert(0),
            )
        };
        // An assembly failure has no command index. Keep the audit index in that case.
        let mut failed = None;
        let early = (mode == AuditMode::Offer && legs[0].intent != PreparedIntent::Remove)
            .then(|| certify(trial.state_mut(), &mut failed));
        // A geometric travel refusal stops this trial. Keep scene, machine
        // and ray checks through that leg, including their same-leg priority.
        // No truncated trial can publish, even if all those checks succeed.
        let audit = match (&early, failed) {
            (Some(Err(error)), Some(k)) if refused_arrival(legs, k, error) => &legs[..=k],
            _ => legs,
        };
        let result = walk
            .audit(
                scope,
                axis,
                &self.accepted,
                audit,
                trial.state_mut(),
                &mut index,
                &mut self.run,
                &mut report,
                mode,
            )
            .and_then(|()| {
                scope.cancellation.check(scope.op, Stage::Linking)?;
                let verdict = match early {
                    Some(result) => result,
                    None if self.run.collisions.is_empty() => {
                        certify(trial.state_mut(), &mut failed)
                    }
                    None => return Ok(()),
                };
                if verdict.is_err()
                    && let Some(k) = failed
                {
                    index = self.motion.end() + k + 1;
                }
                verdict
            });
        self.elapsed_ms += start.elapsed().as_secs_f64() * 1_000.0;
        let published = match result {
            Ok(()) => {
                trial.record(index);
                self.motion.publish(
                    trial,
                    || scope.cancellation.check(scope.op, Stage::Linking),
                    || stale_motion(scope.op),
                )
            }
            Err(error) => Err((error, trial.into_state())),
        };
        let result = retire_trial(&self.walk, &self.motion, published);
        if mode != AuditMode::Offer || result.is_ok() {
            self.run.merge_report(report);
        }
        match result {
            Ok(()) => {
                // A final fixed-axis stream can reuse this prefix only when
                // all accepted offers used that same axis.
                self.accepted_axis = if self.accepted.is_empty() {
                    Some(axis)
                } else {
                    self.accepted_axis.filter(|prior| *prior == axis)
                };
                self.accepted.extend_from_slice(legs);
                Ok(())
            }
            Err(error) => {
                let leg = (index - self.motion.end()).saturating_sub(1);
                Err((leg, error))
            }
        }
    }

    fn finish(mut self, verdict: Result<(), (usize, PlanError)>) -> AuditRun {
        if let Some(walk) = self.walk.take() {
            let state = self.motion.state();
            if self.scope.timing {
                eprintln!(
                    "prepared audit: {} of {} moves committed in runs, {} cleared by {} level certificates",
                    state.batched,
                    self.run
                        .report
                        .levels
                        .values()
                        .map(|row| row.audited)
                        .sum::<usize>(),
                    LEVEL_CERTIFIED.swap(0, std::sync::atomic::Ordering::Relaxed),
                    walk.levels.values().filter(|level| level.is_some()).count(),
                );
            }
            // A path with a contact stages no stock, and a refused one none.
            if verdict.is_ok() && self.run.collisions.is_empty() && state.whole {
                self.run.audited = state.successor.as_ref().and_then(|stock| stock.handoff());
            }
            walk.retire();
        }
        self.run.verdict = verdict.map_err(|(_, error)| error);
        self.run.report.audit_ms = self.elapsed_ms;
        self.run
    }
}

impl crate::pattern::PreparedJudge for Judge<'_> {
    fn offer(
        &mut self,
        axis: Unit3,
        legs: &[PreparedLeg],
    ) -> Result<(), crate::pattern::PreparedRefusal> {
        self.offers += 1;
        // Reject a conflicting offer before it can advance the stock
        // and become the input to the next offered leg.
        let axis_check = legs.first().map_or(Ok(()), |leg| {
            self.scope.job.check_explicit_axis(leg.from, axis)
        });
        axis_check
            .map_err(|error| (0, error))
            .and_then(|()| self.walk(axis, legs, AuditMode::Offer))
            .map_err(|(leg, error)| {
                self.refused += 1;
                crate::pattern::PreparedRefusal { leg, error }
            })
    }

    fn try_group(
        &mut self,
        work: &mut dyn FnMut(&mut dyn crate::pattern::PreparedJudge) -> Result<bool, PlanError>,
    ) -> Result<bool, PlanError> {
        let group = Group::new(self);
        let take = work(group.judge)?;
        group.finish(take)
    }

    fn stock(&self) -> &dyn StockView {
        self.motion
            .state()
            .successor
            .as_deref()
            .unwrap_or(self.scope.incoming)
    }
}

/// Retire discarded stock only if the accepted head no longer owns it.
fn retire_trial(
    walk: &Option<Walk<'_>>,
    motion: &MotionHead<WalkState>,
    result: Result<Option<WalkState>, (PlanError, WalkState)>,
) -> Result<(), PlanError> {
    let (retired, result) = match result {
        Ok(previous) => (previous, Ok(())),
        Err((error, rejected)) => (Some(rejected), Err(error)),
    };
    if let Some(walk) = walk {
        walk.retire_replaced(retired, motion.state());
    }
    result
}

fn stale_motion(op: &OpId) -> PlanError {
    PlanError::new(
        op,
        Stage::Linking,
        None,
        PlanErrorKind::InvalidInput,
        "Prepared motion no longer follows the accepted prefix.",
    )
}

impl<'a> AuditScope<'a> {
    fn walk(&self) -> Result<Walk<'a>, PlanError> {
        let init_error = |detail: &str| {
            PlanError::new(
                self.op,
                Stage::Linking,
                None,
                PlanErrorKind::InvalidInput,
                detail,
            )
        };
        let sweep = SweepOptions {
            tolerance: self.step,
            ..SweepOptions::default()
        };
        let checker = ClearanceChecker::new(self.scene, self.assembly, sweep)
            .map_err(|e| init_error(&e.to_string()))?;
        let mut tools = ToolTable::new();
        tools.insert(self.tool.clone(), self.assembly.clone());
        let commit = CommitOptions {
            budget: self
                .tolerance
                .scaled_to(self.step)
                .map_err(|e| init_error(&e.to_string()))?,
            ..CommitOptions::default()
        };
        Ok(Walk {
            checker,
            sweep,
            tools,
            commit,
            retired: Retired::spawn(),
            levels: HashMap::new(),
        })
    }
}

/// Frees replaced stock snapshots off the walk's thread. Each holds every
/// ray history the next move rewrote, so freeing them is a serial cost.
struct Retired {
    sender: Option<mpsc::Sender<Arc<dyn StockView>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Retired {
    fn spawn() -> Self {
        let (sender, receiver) = mpsc::channel::<Arc<dyn StockView>>();
        let thread = std::thread::Builder::new()
            .name("prepared-audit-retire".into())
            .spawn(move || receiver.into_iter().for_each(drop))
            .ok();
        Self {
            sender: thread.is_some().then_some(sender),
            thread,
        }
    }

    fn drop_later(&self, stock: Arc<dyn StockView>) {
        if let Some(sender) = &self.sender {
            // A closed channel hands the snapshot back; drop it here instead.
            let _ = sender.send(stock);
        }
    }
}

impl Walk<'_> {
    fn retire_replaced(&self, old: Option<WalkState>, current: &WalkState) {
        if let Some(stock) = old.and_then(|old| old.successor)
            && !current
                .successor
                .as_ref()
                .is_some_and(|next| Arc::ptr_eq(&stock, next))
        {
            self.retired.drop_later(stock);
        }
    }

    fn retire(mut self) {
        self.retired.sender = None;
        if let Some(thread) = self.retired.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The chronological stock walk over every leg received so far.
/// Moves the level certificate cleared, for the timing report.
static LEVEL_CERTIFIED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A tool axis as a hashable key.
fn axis_key(axis: Unit3) -> [u64; 3] {
    axis.get().to_array().map(f64::to_bits)
}

/// Points on one chart level can project back to slightly different
/// heights on a tilted axis. Use a sub-micron bin for lookup only.
/// The certificate is built at the original height and checks both
/// unrounded endpoints. An inconclusive result still takes the sweep.
fn level_key(axis: Unit3, from: Point3, to: Point3) -> Option<i64> {
    const BIN_MM: f64 = 1e-8;
    let a = from.dot(axis.get());
    let b = to.dot(axis.get());
    ((a - b).abs() <= BIN_MM).then(|| (a / BIN_MM).round() as i64)
}

struct Walk<'a> {
    checker: ClearanceChecker<'a>,
    sweep: SweepOptions,
    tools: ToolTable,
    commit: CommitOptions,
    retired: Retired,
    /// Fixed-scene certificates by tool axis and tip height.
    levels: HashMap<([u64; 3], i64), Option<LevelCertificate<'a>>>,
}

#[derive(Clone)]
struct WalkState {
    proof: Option<chipwise_stockview::motion::StockMotion>,
    successor: Option<Arc<dyn StockView>>,
    /// Length of the trailing air motion to include in the next commit.
    /// These legs are already stored in the caller's path.
    unswept: usize,
    /// Whether the stock still represents the whole path.
    whole: bool,
    axis: Option<Unit3>,
    batched: usize,
}

/// Pending air can cross the boundary between earlier offers and this one.
struct Pending<'a> {
    before: &'a [PreparedLeg],
    current: &'a [PreparedLeg],
}

impl Pending<'_> {
    fn with(&self, next: &[PreparedLeg]) -> Vec<PreparedLeg> {
        [self.before, self.current, next].concat()
    }
}

impl Walk<'_> {
    /// Stock replay chords spend Fitting. For turns, use the operation's
    /// share (capped by its tessellation allowance), so this audit and the
    /// final commit can make the very same sweeps. StockView insets removal
    /// evidence by the chord bound, profile bound and Post share, including
    /// any straight cuts committed with this turn. Use the full Post share
    /// here so a mixed run only grants less clearance for those lines.
    ///
    /// Keep the posted step for profile acceptance, all straight-only runs,
    /// the analytic scene/assembly checks and every travel probe. Handoff
    /// still requires the stock model's independent exact sweep comparison.
    fn replay(&self, scope: &AuditScope<'_>, curved: bool) -> CommitOptions {
        if !curved {
            return self.commit;
        }
        let shares = ToleranceStage::ALL.map(|stage| match stage {
            ToleranceStage::Fitting => scope
                .tolerance
                .share(stage)
                .min(scope.tolerance.share(ToleranceStage::Tessellation)),
            ToleranceStage::Post => scope.tolerance.share(stage),
            _ => self.commit.budget.share(stage),
        });
        let Ok(budget) = ToleranceBudget::new(scope.tolerance.total(), shares) else {
            return self.commit;
        };
        CommitOptions {
            budget,
            ..self.commit
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn audit(
        &mut self,
        scope: &AuditScope<'_>,
        axis: Unit3,
        prefix: &[PreparedLeg],
        legs: &[PreparedLeg],
        state: &mut WalkState,
        index: &mut usize,
        run: &mut AuditRun,
        report: &mut PreparedAudit,
        mode: AuditMode,
    ) -> Result<(), PlanError> {
        let keep_collisions = mode == AuditMode::Preview;
        // The planner reads only which leg of a refused offer failed, never
        // its witness. A collision sweep there needs only its status, which
        // stops resolving a buried holder's depth at the first witness.
        let status_only = mode == AuditMode::Offer;
        let curve = |leg: &PreparedLeg| FixedAxisCurve::new(leg.curve(), axis);
        // Moves at one height share a certificate against the fixed scene.
        let level_of = |leg: &PreparedLeg| {
            if leg.turn.is_some() {
                return None;
            }
            level_key(axis, leg.from, leg.to).map(|height| (axis_key(axis), height))
        };
        for leg in legs {
            if let Some(key) = level_of(leg) {
                self.levels.entry(key).or_insert_with(|| {
                    self.checker
                        .level_certificate(axis, leg.from.dot(axis.get()))
                });
            }
        }
        let cross_check = std::env::var_os("CHIPWISE_CAM_LEVEL_CERT_CHECK").is_some();
        // The fixed scene and machine bodies do not depend on the evolving
        // stock. Certify each batch in parallel, then walk the stock in order
        // so the first failing leg and its witness are unchanged.
        debug_assert_eq!(*index, prefix.len());
        let unswept = |state: &WalkState, index: usize| {
            let start = index - state.unswept;
            let cut = prefix.len();
            Pending {
                before: &prefix[start.min(cut)..],
                current: &legs[start.saturating_sub(cut)..index - cut],
            }
        };
        for chunk in legs.chunks(SCENE_BATCH) {
            scope.cancellation.check(scope.op, Stage::Linking)?;
            let levels = &self.levels;
            let (checker, sweep) = (&self.checker, self.sweep);
            let fixed: Vec<_> = chunk
                .par_iter()
                .map(|leg| -> Result<LegFindings, Witness> {
                    let curve = curve(leg);
                    let mut findings = LegFindings::new(keep_collisions);
                    let certified = level_of(leg)
                        .and_then(|key| levels.get(&key))
                        .and_then(Option::as_ref)
                        .is_some_and(|level| level.move_clear(leg.from, leg.to));
                    if certified {
                        LEVEL_CERTIFIED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                    // The swept reports alone give a verdict and a witness;
                    // a move the level certificate clears does not need one.
                    if !certified || cross_check {
                        let cancellation = scope.cancellation;
                        let swept = certify_clearance(
                            leg,
                            &curve,
                            checker,
                            sweep,
                            Certificate::Scene,
                            status_only,
                            cancellation,
                        )
                        .and_then(|()| certify_gouge(leg, &curve, checker, sweep, cancellation));
                        if certified && swept.is_err() {
                            // Diagnostic only: the certificate disagrees.
                            eprintln!(
                                "level certificate cleared a move the swept reports refuse: {:?} to {:?}",
                                leg.from, leg.to
                            );
                        }
                        if !certified {
                            findings.check(swept)?;
                        }
                    }
                    if let Some(hit) = scope
                        .pose_obstacles
                        .and_then(|machine| machine.motion_hit(curve.pose(0.0), curve.pose(1.0)))
                    {
                        let mut witness = Witness::unknown(hit.location, &hit);
                        let fraction = leg.nearest_fraction(hit.location);
                        // A machine provider checks the straight chord. Its
                        // interior can be far from an arc or helix with the
                        // same endpoints; only report a hit on the actual move.
                        if !hit.unresolved
                            && hit.kind == PoseHitKind::Body
                            && curve.pose(fraction).tip.distance(hit.location) <= 1e-8
                        {
                            witness.finding = Some((fraction, hit.to_string()));
                            witness.cause = Some(
                                PlanError::machine(scope.op, Stage::Linking, hit.clone()).finding(),
                            );
                        }
                        findings.check(Err(witness))?;
                    }
                    Ok(findings)
                })
                .collect();
            // A sweep that cancellation stopped part-way reports no verdict.
            scope.cancellation.check(scope.op, Stage::Linking)?;
            let mut fixed = fixed.into_iter();
            let mut rest = chunk;
            while let Some((leg, tail)) = rest.split_first() {
                // A run of removing moves that the fixed scene cleared is
                // replayed into the stock as one commit when that is plain.
                let run_len = rest
                    .iter()
                    .zip(fixed.as_slice())
                    .take_while(|(leg, fixed)| {
                        leg.intent == PreparedIntent::Remove
                            && fixed
                                .as_ref()
                                .is_ok_and(|findings| findings.contacts.is_empty())
                    })
                    .count();
                if run_len > 1
                    && let Some(taken) = self.commit_run(
                        scope,
                        axis,
                        &rest[..run_len],
                        state,
                        unswept(state, *index),
                    )
                {
                    for leg in &rest[..run_len] {
                        let row = report.levels.entry(leg.source.level).or_default();
                        row.audited += 1;
                        row.clear += 1;
                    }
                    *index += run_len;
                    state.batched += run_len;
                    self.take(state, axis, run_len, taken);
                    fixed.nth(run_len - 1);
                    rest = &rest[run_len..];
                    continue;
                }
                rest = tail;
                let fixed = fixed.next().expect("a scene result for each leg");
                scope.cancellation.check(scope.op, Stage::Linking)?;
                let station = *index;
                *index += 1;
                let row = report.levels.entry(leg.source.level).or_default();
                row.audited += 1;
                let result = fixed.and_then(|mut findings| {
                    let taken = self.leg(
                        scope,
                        axis,
                        leg,
                        &curve(leg),
                        &mut findings,
                        run,
                        report,
                        state,
                        unswept(state, station),
                    )?;
                    Ok((taken, findings))
                });
                let row = report.levels.entry(leg.source.level).or_default();
                let (taken, findings) = match result {
                    Ok(result) => result,
                    Err(witness) => {
                        scope.cancellation.check(scope.op, Stage::Linking)?;
                        if witness.depth.is_some() {
                            row.contacts += 1;
                        } else {
                            row.unresolved += 1;
                        }
                        return Err(witness.error(leg, scope.op, station));
                    }
                };
                if findings.contacts.is_empty() {
                    row.clear += 1;
                } else {
                    if findings
                        .contacts
                        .iter()
                        .any(|witness| witness.depth.is_some())
                    {
                        row.contacts += 1;
                    } else {
                        row.unresolved += 1;
                    }
                    let start = run.collisions.len();
                    for mut witness in findings.contacts {
                        let (fraction, text) = witness.finding.take().expect("located finding");
                        let cause = witness.cause.take();
                        let error = witness.error(leg, scope.op, station);
                        // The refusal names an assembly contact it carries.
                        // A check that knows more says so itself.
                        run.collisions.push(PathCollision::new(
                            station,
                            0,
                            fraction,
                            curve(leg).pose(fraction).tip,
                            text,
                            cause.unwrap_or_else(|| error.finding()),
                        ));
                        if run.first_refusal.is_none() {
                            run.first_refusal = Some(Box::new(error));
                        }
                    }
                    run.collisions[start..].sort_by(|a, b| a.fraction.total_cmp(&b.fraction));
                }
                self.take(state, axis, 1, taken);
            }
        }
        Ok(())
    }

    /// Advance branch-local stock past the actual motion audited.
    fn take(&self, state: &mut WalkState, axis: Unit3, count: usize, taken: Taken) {
        let next = match taken {
            Taken::Cut(next) => {
                state.unswept = 0;
                Some(next)
            }
            Taken::Alone(next) => {
                state.whole = false;
                Some(next)
            }
            Taken::Nothing => {
                state.unswept += count;
                None
            }
            Taken::Untaken => {
                state.whole = false;
                None
            }
        };
        if state
            .axis
            .replace(axis)
            .is_some_and(|before| before != axis)
        {
            state.whole = false;
        }
        if !state.whole {
            // Nothing is handed on, so nothing more is swept for it.
            state.unswept = 0;
        }
        if let Some(next) = next
            && let Some(old) = state.successor.replace(next)
        {
            self.retired.drop_later(old);
        }
    }

    /// Commit `legs` on `stock` as one stream, unless the commit meets it.
    fn commit_clean(
        &self,
        scope: &AuditScope<'_>,
        stock: &dyn StockView,
        axis: Unit3,
        legs: Vec<PreparedLeg>,
    ) -> Option<Arc<dyn StockView>> {
        let commit = self.replay(scope, legs.iter().any(|leg| leg.turn.is_some()));
        let stream = PreparedStream {
            op: scope.op.clone(),
            tool: scope.tool.clone(),
            axis,
            legs,
        }
        .assemble(scope.op, scope.tool)
        .ok()?;
        let next = stock.commit_prepared(&stream, &self.tools, commit).ok()?;
        next.last_commit()?.collisions.is_empty().then_some(next)
    }

    /// Replay a run of removing moves into the stock with one commit.
    ///
    /// The per-move walk commits each move on its own, and a commit costs
    /// far more than the sweep it applies. This gives the same stock when
    /// nothing needs a finding: every non-cutting component clears the stock
    /// as it stands before the run (which only shrinks during it), and the
    /// replay reports no collision. Otherwise it returns `None` and the
    /// caller walks the moves one at a time, which attributes any finding.
    /// The legs not taken yet are swept first in the same commit.
    fn commit_run(
        &self,
        scope: &AuditScope<'_>,
        axis: Unit3,
        legs: &[PreparedLeg],
        state: &WalkState,
        pending: Pending<'_>,
    ) -> Option<Taken> {
        let stock = state.successor.as_deref().unwrap_or(scope.incoming);
        if !legs.iter().all(|leg| {
            let curve = FixedAxisCurve::new(leg.curve(), axis);
            swept_stock_probe(stock, &curve, scope.assembly, true, 0.0).is_clear()
        }) {
            return None;
        }
        let removed = |next: &Arc<dyn StockView>| {
            next.last_commit()
                .is_some_and(|actual| actual.removed_mm3 > 0.0)
        };
        if state.unswept != 0
            && state.axis == Some(axis)
            && let Some(next) = self.commit_clean(scope, stock, axis, pending.with(legs))
        {
            return Some(if removed(&next) {
                Taken::Cut(next)
            } else {
                Taken::Nothing
            });
        }
        // Without the legs not taken yet, if any, as the walk is without them.
        let next = self.commit_clean(scope, stock, axis, legs.to_vec())?;
        Some(match (removed(&next), state.unswept == 0) {
            (true, true) => Taken::Cut(next),
            (true, false) => Taken::Alone(next),
            (false, true) => Taken::Nothing,
            (false, false) => Taken::Untaken,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn leg(
        &self,
        scope: &AuditScope<'_>,
        axis: Unit3,
        leg: &PreparedLeg,
        curve: &FixedAxisCurve,
        findings: &mut LegFindings,
        run: &mut AuditRun,
        report: &mut PreparedAudit,
        state: &WalkState,
        pending: Pending<'_>,
    ) -> Result<Taken, Witness> {
        let stock = state.successor.as_deref().unwrap_or(scope.incoming);
        let mut columns_tested = 0;
        let mut check = || {
            // Whether the column audit already reported the cutter in stock.
            let mut cutter_met = false;
            // Exact on the stock's own rays for straight fixed-axis moves, the
            // box certificate otherwise.
            let certified = swept_stock_probe(stock, curve, scope.assembly, true, 0.0).is_clear();
            if !certified {
                let mut local = ClearanceScene::with_backend(scope.scene.backend());
                let source = stock
                    .distance_source()
                    .map_err(|e| Witness::unknown(leg.from, e))?;
                local
                    .add_source("replayed stock", ObstacleKind::Stock, source, 0.0, 0.0)
                    .map_err(|e| Witness::unknown(leg.from, e))?;
                let checker = ClearanceChecker::new(&local, scope.assembly, self.sweep)
                    .map_err(|e| Witness::unknown(leg.from, e))?;
                findings.check(certify_clearance(
                    leg,
                    curve,
                    &checker,
                    self.sweep,
                    Certificate::Stock,
                    false,
                    scope.cancellation,
                ))?;
            }
            let travel = leg.intent != PreparedIntent::Remove;
            if travel {
                // Assembly refuses circular travel; the column audit is straight.
                if leg.turn.is_some() {
                    return Err(Witness::unknown(
                        leg.from,
                        "Dexel cutter audit needs straight travel",
                    ));
                }
                let cutter = scope.assembly.cutter();
                let CutterShape::Flat { diameter } = cutter.shape() else {
                    return Err(Witness::unknown(
                        leg.from,
                        "Dexel cutter audit needs a flat cylindrical cutter",
                    ));
                };
                let check = stock.probe(
                    &Region::FlatCutterSweep {
                        from: leg.from,
                        to: leg.to,
                        axis,
                        radius: diameter / 2.0,
                        flute: cutter.flute_length(),
                    },
                    scope.step,
                );
                columns_tested += check.columns_tested;
                match check.presence {
                    Presence::Clear => {}
                    Presence::Material {
                        witness: at,
                        depth_mm,
                        fraction,
                    } => {
                        let fraction = fraction.unwrap_or_else(|| leg.nearest_fraction(at));
                        cutter_met = true;
                        findings.check(Err(Witness {
                            finding: Some((
                                fraction,
                                "Cutter collides with remaining stock during travel.".into(),
                            )),
                            cause: Some(Finding {
                                observed: Some(depth_mm),
                                ..PathCollision::stock_contact(Component::Cutter)
                            }),
                            at,
                            detail: "dexel stock cutter contact (depth is a certified lower bound)"
                                .into(),
                            depth: Some(depth_mm),
                            contact: None,
                        }))?;
                    }
                    Presence::Unknown => {
                        return Err(Witness::unknown(
                            leg.from,
                            "Dexel stock cutter contact unresolved",
                        ));
                    }
                }
            }
            // Travel removes nothing, but is replayed unless no stock stands
            // anywhere the replay could meet it: the certificate above leaves
            // the cutter out, the column audit lets it sit the model's
            // sampling error into stock, and neither proves clear what the
            // replay's swept tool meets (#531).
            if travel && travel_box_clear(stock, scope.assembly, leg, axis, self.commit.budget) {
                return Ok(Taken::Nothing);
            }
            // The same one-move span that stream assembly emits for this leg.
            let single = PreparedStream {
                op: scope.op.clone(),
                tool: scope.tool.clone(),
                axis,
                legs: vec![*leg],
            }
            .assemble(scope.op, scope.tool)
            .map_err(|e| Witness::unknown(leg.from, e))?;
            let next = stock
                .commit_prepared(&single, &self.tools, self.replay(scope, leg.turn.is_some()))
                .map_err(|e| Witness::unknown(leg.from, e))?;
            let actual = next
                .last_commit()
                .ok_or_else(|| Witness::unknown(leg.from, "Stock replay returned no record"))?;
            // The replay meets the stock as this leg found it, on its own
            // rays, and keeps a contact by the posted replay's own rule. The
            // column audit above cannot clear a graze it resolves, and the
            // posted replay would report one (#531). Every component's
            // contact refuses the leg, the cutter's on travel too; one the
            // column audit reported is not reported again.
            let mut replay_collision = false;
            for hit in &actual.collisions {
                replay_collision = true;
                if cutter_met && hit.component == Component::Cutter {
                    continue;
                }
                let at = Point3::from_array(hit.location);
                let [start, end] = actual.time_s;
                let fraction = if end > start {
                    let time = ((hit.t - start) / (end - start)).clamp(0.0, 1.0);
                    replayed_station(leg, actual.move_count, time)
                } else {
                    leg.nearest_fraction(at)
                };
                let mut witness = Witness::unknown(at, format!("stock replay collision {hit:?}"));
                witness.finding = Some((
                    fraction,
                    format!("{:?} collides with remaining stock.", hit.component),
                ));
                witness.cause = Some(Finding {
                    volume_mm3: Some(hit.volume_mm3),
                    ..PathCollision::stock_contact(hit.component)
                });
                findings.check(Err(witness))?;
            }
            // The simulator's travel replay includes zero-tolerance cutter
            // collisions. Its provisional removals must never enter the stock
            // used by the next move. Likewise a shank/holder replay collision
            // can remove non-cutting stock, making that successor unusable.
            Ok(if replay_collision || travel && actual.removed_mm3 > 0.0 {
                Taken::Untaken
            } else if actual.removed_mm3 > 0.0 {
                // The legs not taken yet go first, as the walk is without them.
                if state.unswept == 0 {
                    Taken::Cut(next)
                } else if state.axis != Some(axis) {
                    Taken::Alone(next)
                } else {
                    self.commit_clean(scope, stock, axis, pending.with(std::slice::from_ref(leg)))
                        .map_or(Taken::Alone(next), Taken::Cut)
                }
            } else {
                Taken::Nothing
            })
        };
        let result = if let Some(timings) = run.stock_timings.as_mut() {
            timings.entry(leg.source.level).or_default().measure(check)
        } else {
            check()
        };
        let row = report.levels.entry(leg.source.level).or_default();
        row.columns_tested += columns_tested;
        result
    }
}

/// Whether no stock stands where a straight travel leg's replay could meet
/// it: the box round every band of the tool at both ends of the leg, grown
/// by the most the replay's swept tool exceeds it, its budget, and by the
/// stock's sampling error, holds no stock.
fn travel_box_clear(
    stock: &dyn StockView,
    assembly: &Assembly,
    leg: &PreparedLeg,
    axis: Unit3,
    budget: ToleranceBudget,
) -> bool {
    let bands = assembly.bounding_cylinders();
    let low = bands
        .iter()
        .map(|band| band.z_low)
        .fold(f64::INFINITY, f64::min);
    let high = bands
        .iter()
        .map(|band| band.z_high)
        .fold(f64::NEG_INFINITY, f64::max);
    let radius = bands.iter().map(|band| band.r_max).fold(0.0, f64::max);
    if leg.turn.is_some() || !(low.is_finite() && high.is_finite()) {
        return false;
    }
    let along = axis.get();
    let ends = [leg.from, leg.to].map(|tip| [tip + along * low, tip + along * high]);
    let bounds = Aabb3::from_points(ends.into_iter().flatten())
        .expanded(radius + budget.total() + stock.sampling_error());
    stock.probe(&Region::Box(bounds), 0.0).is_clear()
}

/// A tentative offer or a strict audit stops on its first witness. A
/// preview can record contacts and unresolved sweep intervals. A query
/// without a valid sweep position still fails the operation.
struct LegFindings {
    keep: bool,
    contacts: Vec<Witness>,
}

impl LegFindings {
    fn new(keep: bool) -> Self {
        Self {
            keep,
            contacts: Vec::new(),
        }
    }

    fn check(&mut self, result: Result<(), Witness>) -> Result<(), Witness> {
        match result {
            Err(hit) if self.keep && hit.finding.is_some() => {
                self.contacts.push(hit);
                Ok(())
            }
            result => result,
        }
    }
}

/// What a sweep certifies a leg against.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Certificate {
    /// The assembly against the fixed scene.
    Scene,
    /// The cutter against the part.
    Gouge,
    /// The assembly against the replayed stock.
    Stock,
}

impl Certificate {
    fn label(self) -> &'static str {
        match self {
            Self::Scene => "fixed scene assembly contact",
            Self::Gouge => "part gouge",
            Self::Stock => "stock assembly contact",
        }
    }

    /// The cause of a sweep this certificate could not settle, where the
    /// refusal for it does not say what was being cleared of what.
    fn unverified(self) -> Option<Finding> {
        match self {
            Self::Scene => None,
            Self::Gouge => Some(part_gouge_unverified()),
            Self::Stock => Some(Finding {
                body: Some(Body::Stock),
                ..cause("stock_clearance", Class::Inconclusive)
            }),
        }
    }
}

/// The leg's own station where its replay had the tool at `time`, a fraction
/// of the replay. The replay runs the leg as `chords` equal chords at one
/// feed, so the time names a chord and a place on it. Use the angular position on
/// that lap of a circular move, even when several laps coincide.
fn replayed_station(leg: &PreparedLeg, chords: usize, time: f64) -> f64 {
    let chords = chords.max(1) as f64;
    let curve = leg.curve();
    let length = curve.length();
    let end = |index: f64| {
        if index >= chords {
            curve.end()
        } else {
            curve.point_at(length * index / chords)
        }
    };
    let index = (time * chords).floor().min(chords - 1.0);
    let tip = end(index).lerp(end(index + 1.0), time * chords - index);
    PathCollision::replay_fraction(&curve, tip, time)
}

struct Witness {
    finding: Option<(f64, String)>,
    /// What met what, where the check knows more than its refusal says.
    cause: Option<Finding>,
    at: Point3,
    detail: String,
    depth: Option<f64>,
    contact: Option<Contact>,
}

impl Witness {
    fn unknown(at: Point3, detail: impl ToString) -> Self {
        Self {
            finding: None,
            cause: None,
            at,
            detail: detail.to_string(),
            depth: None,
            contact: None,
        }
    }

    fn error(self, leg: &PreparedLeg, op: &OpId, index: usize) -> PlanError {
        let depth = self.depth.map_or_else(
            || "contact depth unavailable".into(),
            |depth| format!("contact depth {depth:.9} mm"),
        );
        let mut error = leg.error(
            op,
            index,
            self.at,
            PlanErrorKind::CollisionUnresolved,
            format!("{}, {depth}", self.detail),
        );
        error.assembly_contact = self.contact.map(Box::new);
        error
    }

    fn report<T>(
        curve: &dyn PoseCurve,
        certificate: Certificate,
        status: SweepStatus<T>,
        contact: impl FnOnce(T) -> (f64, Option<Contact>),
    ) -> Result<(), Self> {
        let label = certificate.label();
        match status {
            SweepStatus::Clear => Ok(()),
            SweepStatus::Violation { s, report } => {
                let (depth, contact) = contact(report);
                let depth = depth.max(0.0);
                let (text, cause) = match (&contact, certificate) {
                    (Some(hit), _) => (super::preview::assembly_collision_text(hit), None),
                    (None, Certificate::Gouge) => {
                        ("Cutter gouges the part.".into(), Some(part_gouge(depth)))
                    }
                    (None, _) => ("Tool assembly has insufficient clearance.".into(), None),
                };
                Err(Self {
                    finding: Some((s, text)),
                    cause,
                    at: curve.pose(s).tip,
                    detail: label.into(),
                    depth: Some(depth),
                    contact,
                })
            }
            SweepStatus::Unknown { s_range } => {
                let s = s_range[0].midpoint(s_range[1]);
                Err(Self {
                    finding: Some((s, format!("Could not verify {label} here."))),
                    cause: certificate.unverified(),
                    ..Self::unknown(
                        curve.pose(s).tip,
                        format!("{label} unresolved on {s_range:?}"),
                    )
                })
            }
        }
    }
}

/// A move abandoned once the operation is cancelled. A swept report asks
/// before every pose, so a cancelled audit stops each running sweep at its
/// next pose, unresolved, instead of resolving it to the end (#460).
struct Cancellable<'a> {
    curve: &'a dyn PoseCurve,
    cancellation: &'a CancellationToken,
}

impl PoseCurve for Cancellable<'_> {
    fn pose(&self, s: f64) -> ToolPose {
        self.curve.pose(s)
    }

    fn abandoned(&self) -> bool {
        self.cancellation.is_cancelled() || self.curve.abandoned()
    }

    fn displacement_bound(&self, s0: f64, s1: f64) -> f64 {
        self.curve.displacement_bound(s0, s1)
    }

    fn covered_radius(&self) -> Option<f64> {
        self.curve.covered_radius()
    }

    fn fixed_curve(&self) -> Option<(Curve3, Unit3)> {
        self.curve.fixed_curve()
    }

    fn fixed_axis_bounds(&self) -> Option<(Aabb3, Unit3)> {
        self.curve.fixed_axis_bounds()
    }
}

fn certify_clearance(
    leg: &PreparedLeg,
    curve: &dyn PoseCurve,
    checker: &ClearanceChecker<'_>,
    sweep: SweepOptions,
    certificate: Certificate,
    status_only: bool,
    cancellation: &CancellationToken,
) -> Result<(), Witness> {
    let swept = Cancellable {
        curve,
        cancellation,
    };
    let result = if status_only {
        checker.swept_clearance_status(&swept, sweep)
    } else {
        checker.swept_clearance(&swept, sweep)
    }
    .map_err(|e| Witness::unknown(leg.from, e))?;
    Witness::report(curve, certificate, result.status, |report| {
        (-report.min_margin, report.worst)
    })
}

fn certify_gouge(
    leg: &PreparedLeg,
    curve: &dyn PoseCurve,
    checker: &ClearanceChecker<'_>,
    sweep: SweepOptions,
    cancellation: &CancellationToken,
) -> Result<(), Witness> {
    let swept = Cancellable {
        curve,
        cancellation,
    };
    let result = checker
        .swept_gouge(&swept, sweep)
        .map_err(|e| Witness::unknown(leg.from, e))?;
    Witness::report(curve, Certificate::Gouge, result.status, |report| {
        (report.depth, None)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A kept contact is identified by its station and by what met what.
    /// Two passes through one point are two contacts, and other words for
    /// one of them are the same contact.
    #[test]
    fn kept_contacts_at_one_point_differ_by_station_and_not_by_wording() {
        let at = Point3::new(1.0, 2.0, -3.0);
        let holder = || PathCollision::stock_contact(Component::Holder);
        let hit = |span, item, fraction, text: &str| {
            PathCollision::new(span, item, fraction, at, text, holder())
        };
        let finding = hit(2, 0, 0.25, "Holder collides with remaining stock.").finding();
        let witness = At {
            frame: Frame::Part,
            xyz: at.to_array(),
        };
        assert_eq!(finding.at, Some(witness));
        let station = chipwise_finding::Span { span: 2, index: 0 };
        assert_eq!(finding.source, Some(station));
        assert_eq!(finding.move_fraction.map(MoveFraction::get), Some(0.25));
        assert_eq!(finding.tool_part, Some(ToolPart::Holder));
        assert_eq!(finding.body, Some(Body::Stock));
        assert!(finding.blocks_post() && finding.dangerous());
        assert_eq!(finding.id(), hit(2, 0, 0.25, "Reworded.").finding().id());

        let mut ids = std::collections::BTreeSet::from([finding.id()]);
        let cutter = PathCollision::stock_contact(Component::Cutter);
        for other in [
            hit(3, 0, 0.25, ""),
            hit(2, 1, 0.25, ""),
            hit(2, 0, 0.75, ""),
            PathCollision::new(2, 0, 0.25, at, "", cutter),
            PathCollision::new(2, 0, 0.25, at, "", part_gouge(0.1)),
            PathCollision::new(2, 0, 0.25, at, "", part_gouge_unverified()),
        ] {
            assert!(ids.insert(other.finding().id()), "{other:?}");
        }

        // A cause that arrives with a place of its own keeps none of it.
        let placed = Finding {
            at: Some(At {
                frame: Frame::Setup,
                xyz: [9.0; 3],
            }),
            source: Some(chipwise_finding::Span { span: 9, index: 9 }),
            move_fraction: Some(MoveFraction::END),
            detail: Some("elsewhere".into()),
            ..holder()
        };
        let kept = PathCollision::new(2, 0, 0.25, at, "", placed);
        assert_eq!(kept.finding().id(), finding.id());
        assert_eq!(kept.finding().at, Some(witness));
    }

    /// The replay of a leg reports when it met stock. The station kept is
    /// where on the leg the tool then was: the same fraction on a line, and
    /// on an arc the point of the arc nearest the chord the replay ran.
    #[test]
    fn a_replay_time_becomes_the_station_nearest_the_replayed_tip() {
        use crate::link::{PreparedSource, PreparedTurn};
        use chipwise_toolpath::{Feed, MoveKind};

        let leg = |to, turn| PreparedLeg {
            from: Point3::new(10.0, 0.0, 0.0),
            to,
            turn,
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(100.0),
            intent: PreparedIntent::Remove,
            source: PreparedSource {
                level: 0,
                pass: 0,
                chord: 0,
            },
        };
        let line = leg(Point3::new(-10.0, 0.0, 0.0), None);
        for time in [0.0, 0.3, 1.0] {
            assert!((replayed_station(&line, 1, time) - time).abs() < 1e-12);
        }

        // A half circle of radius 10 replayed as two chords. A quarter of
        // the way along the first chord the tool is at (7.5, 2.5), which is
        // nearest the arc at atan(1/3), not at an eighth of the sweep.
        let turn = PreparedTurn {
            center: Point3::ZERO,
            normal: Unit3::Z,
            turns: 0,
        };
        let half = leg(Point3::new(-10.0, 0.0, 0.0), Some(turn));
        let station = replayed_station(&half, 2, 0.125);
        let expected = chipwise_trig::atan(1.0 / 3.0) / std::f64::consts::PI;
        assert!((station - expected).abs() < 1e-9, "{station}");
        assert!((station - 0.125).abs() > 1e-3);
        for (time, end) in [(0.0, 0.0), (0.5, 0.5), (1.0, 1.0)] {
            assert!((replayed_station(&half, 2, time) - end).abs() < 1e-9);
        }

        // A full circle ends where it starts: the last chord's end is the
        // end of the leg, not its start.
        let circle = leg(Point3::new(10.0, 0.0, 0.0), Some(turn));
        assert!(replayed_station(&circle, 4, 0.0) < 1e-9);
        assert!((replayed_station(&circle, 4, 1.0) - 1.0).abs() < 1e-9);

        // The same chord on either of two laps has the same radial angle,
        // but its canonical station belongs to the lap actually replayed.
        let twice = leg(circle.to, Some(PreparedTurn { turns: 1, ..turn }));
        for lap in [0.0, 1.0] {
            let time = (lap + 0.0625) * 0.5;
            let expected = (lap + chipwise_trig::atan(1.0 / 3.0) / std::f64::consts::TAU) * 0.5;
            let station = replayed_station(&twice, 8, time);
            assert!(
                (station - expected).abs() < 1e-9,
                "{lap}: {station} != {expected}"
            );
        }
    }

    #[test]
    fn tilted_level_uses_one_certificate_across_projection_roundoff() {
        let axis = Unit3::new(Point3::new(0.0, -8.0, 15.0)).unwrap();
        let along = axis.get().cross(Point3::X);
        let point = |y: f64| axis.get() * -2.75 + along * y;
        let key = level_key(axis, point(0.0), point(1.0)).unwrap();
        for i in -50..50 {
            let y = f64::from(i);
            assert_eq!(level_key(axis, point(y), point(y + 1.0)), Some(key));
        }
        let higher = axis.get() * 0.001;
        assert_ne!(
            level_key(axis, point(0.0) + higher, point(1.0) + higher),
            Some(key)
        );
        assert_eq!(level_key(axis, point(0.0), point(1.0) + higher), None);
    }

    /// Cancellation reaches a sweep the audit is already running: the sweep
    /// stops at its next pose, unresolved. Left alone, the same sweeps
    /// resolve the move clear. Tilted as at A28 and upright alike (#460).
    #[test]
    fn cancellation_stops_a_running_sweep_at_its_next_pose() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        use chipwise_cutter::{AssemblyGeometry, Cutter};
        use chipwise_geom::{FaceId, FaceInfo, SurfaceHint, TriMesh, Vec3};

        /// The move without its fixed-axis shortcuts, so each sweep samples
        /// poses, counting the poses asked for.
        struct Counted<'a>(&'a dyn PoseCurve, AtomicUsize);

        impl PoseCurve for Counted<'_> {
            fn pose(&self, s: f64) -> ToolPose {
                self.1.fetch_add(1, Ordering::Relaxed);
                self.0.pose(s)
            }

            fn displacement_bound(&self, s0: f64, s1: f64) -> f64 {
                self.0.displacement_bound(s0, s1)
            }
        }

        let corner = |i: usize| {
            Point3::new(
                if i & 1 == 0 { -10.0 } else { 10.0 },
                if i & 2 == 0 { -10.0 } else { 10.0 },
                if i & 4 == 0 { -10.0 } else { 0.0 },
            )
        };
        let faces = vec![
            [0, 2, 1],
            [1, 2, 3],
            [4, 5, 6],
            [5, 7, 6],
            [0, 1, 4],
            [1, 5, 4],
            [2, 6, 3],
            [3, 6, 7],
            [0, 4, 2],
            [2, 4, 6],
            [1, 3, 5],
            [3, 7, 5],
        ];
        let face_of = vec![FaceId(0); faces.len()];
        let info = vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        }];
        let block = TriMesh::new(
            (0..8).map(corner).collect(),
            faces,
            face_of,
            info,
            Default::default(),
        )
        .unwrap();
        let mut scene = ClearanceScene::new();
        scene.add_part("block", &block, 0.0, 0.0).unwrap();
        let assembly = Assembly::new(
            Cutter::new(CutterShape::Flat { diameter: 2.0 }, 4.0).unwrap(),
            AssemblyGeometry {
                stickout: 10.0,
                shank_diameter: 2.0,
                neck: None,
                gauge_length: None,
                spindle_nose: None,
            },
            None,
        )
        .unwrap();
        // The posted step the roughing audit sweeps at.
        let sweep = SweepOptions {
            tolerance: 1e-4,
            ..SweepOptions::default()
        };
        let checker = ClearanceChecker::new(&scene, &assembly, sweep).unwrap();
        let (sin, cos) = chipwise_trig::sin_cos(28f64.to_radians());
        // A 10 mm move beside the block's +Y wall, the tip 0.5 mm off it
        // and the tool leaning away from it.
        for axis in [Vec3::new(0.0, sin, cos), Vec3::Z] {
            let axis = Unit3::new(axis).unwrap();
            let line = Curve3::Line {
                from: Point3::new(-5.0, 11.5, -5.0),
                to: Point3::new(5.0, 11.5, -5.0),
            };
            let fixed = FixedAxisCurve::new(line, axis);
            let run = |cancelled: bool| {
                let cancellation = CancellationToken::default();
                if cancelled {
                    cancellation.cancel();
                }
                let counted = Counted(&fixed, AtomicUsize::new(0));
                let curve = Cancellable {
                    curve: &counted,
                    cancellation: &cancellation,
                };
                fn status<R>(status: SweepStatus<R>) -> &'static str {
                    match status {
                        SweepStatus::Clear => "clear",
                        SweepStatus::Violation { .. } => "violation",
                        SweepStatus::Unknown { .. } => "unknown",
                    }
                }
                let gouge = status(checker.swept_gouge(&curve, sweep).unwrap().status);
                let clearance = status(checker.swept_clearance(&curve, sweep).unwrap().status);
                (gouge, clearance, counted.1.into_inner())
            };
            let (gouge, clearance, poses) = run(false);
            assert_eq!((gouge, clearance), ("clear", "clear"), "{axis:?}");
            assert!(poses > 4, "{axis:?}: {poses} poses");
            let (gouge, clearance, poses) = run(true);
            assert_eq!((gouge, clearance), ("unknown", "unknown"), "{axis:?}");
            assert_eq!(poses, 0, "{axis:?}");
        }
    }
}
