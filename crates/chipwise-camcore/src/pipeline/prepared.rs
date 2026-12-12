//! Audit the assembled prepared path against the operation's chronological stock.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, mpsc},
    time::Instant,
};

use chipwise_contact::{
    ClearanceChecker, ClearanceScene, Contact, LevelCertificate, ObstacleKind, PoseCurve,
    SweepOptions, SweepStatus,
};
use chipwise_cutter::{Assembly, CutterShape};
use chipwise_geom::{Point3, Unit3};
use chipwise_stockview::{
    CommitOptions, CutterColumnVerdict, FlatCutterSweep, StockTimingSummary, StockView, ToolTable,
    swept_stock_probe,
};
use chipwise_toolpath::{OpId, ToolId, Toolpath};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::link::{PreparedAudit, PreparedIntent, PreparedLeg, PreparedStream};
use crate::pattern::PatternCtx;

use super::{
    CancellationToken, FixedAxisCurve, OpInput, PlanEnv, PlanError, PlanErrorKind, PoseHitKind,
    PoseObstacles, Projection, Stage,
};
use chipwise_geom::tolerance::ToleranceBudget;

/// A witnessed collision on a canonical move, in part coordinates.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PathCollision {
    /// Canonical span index.
    pub span: usize,
    /// Move index within the span.
    pub item: usize,
    /// Fraction of the move from its start to its end.
    pub fraction: f64,
    /// Programmed tip position at the finding in the part frame.
    pub at: Point3,
    /// Plain one-line description for the machinist.
    pub text: String,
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

/// Inputs to the chronological audit that may be shared with its thread.
struct AuditScope<'a> {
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
}

/// The audit as the planner sees it while generating: one walk over the
/// accepted legs, which a refused offer leaves where it was.
struct Judge<'a> {
    scope: &'a AuditScope<'a>,
    walk: Option<Walk<'a>>,
    run: AuditRun,
    accepted: Vec<PreparedLeg>,
    accepted_axis: Option<Unit3>,
    offers: usize,
    refused: usize,
    elapsed_ms: f64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AuditMode {
    Offer,
    Strict,
    Preview,
}

impl<'a> Judge<'a> {
    fn new(scope: &'a AuditScope<'a>) -> Self {
        Self {
            scope,
            walk: None,
            run: AuditRun {
                collisions: Vec::new(),
                first_refusal: None,
                verdict: Ok(()),
                report: PreparedAudit::default(),
                stock_timings: scope.timing.then(BTreeMap::new),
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
        let before = (walk.successor.clone(), walk.index);
        let report = (mode == AuditMode::Offer).then(|| self.run.report.clone());
        let result = walk.audit(scope, axis, legs, &mut self.run, mode);
        self.elapsed_ms += start.elapsed().as_secs_f64() * 1_000.0;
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
                let leg = (walk.index - before.1).saturating_sub(1);
                if let Some(report) = report {
                    (walk.successor, walk.index) = before;
                    self.run.report = report;
                }
                Err((leg, error))
            }
        }
    }

    fn finish(mut self, verdict: Result<(), (usize, PlanError)>) -> AuditRun {
        if let Some(walk) = self.walk.take() {
            if self.scope.timing {
                eprintln!(
                    "prepared audit: {} of {} moves committed in runs, {} cleared by {} level certificates",
                    walk.batched,
                    walk.index,
                    LEVEL_CERTIFIED.swap(0, std::sync::atomic::Ordering::Relaxed),
                    walk.levels.values().filter(|level| level.is_some()).count(),
                );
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
        self.walk(axis, legs, AuditMode::Offer)
            .map_err(|(leg, error)| {
                self.refused += 1;
                crate::pattern::PreparedRefusal { leg, error }
            })
    }

    fn stock(&self) -> &dyn StockView {
        self.walk
            .as_ref()
            .and_then(|walk| walk.successor.as_deref())
            .unwrap_or(self.scope.incoming)
    }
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
            successor: None,
            retired: Retired::spawn(),
            index: 0,
            batched: 0,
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
    fn retire(mut self) {
        self.successor = None;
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
    successor: Option<Arc<dyn StockView>>,
    retired: Retired,
    index: usize,
    /// Moves committed to the stock in runs, for the timing report.
    batched: usize,
    /// Fixed-scene certificates by tool axis and tip height.
    levels: HashMap<([u64; 3], i64), Option<LevelCertificate<'a>>>,
}

impl Walk<'_> {
    fn audit(
        &mut self,
        scope: &AuditScope<'_>,
        axis: Unit3,
        legs: &[PreparedLeg],
        run: &mut AuditRun,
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
        let levels = &self.levels;
        let cross_check = std::env::var_os("CHIPWISE_CAM_LEVEL_CERT_CHECK").is_some();
        let (checker, sweep) = (&self.checker, self.sweep);
        // The fixed scene and machine bodies do not depend on the evolving
        // stock. Certify each batch in parallel, then walk the stock in order
        // so the first failing leg and its witness are unchanged.
        for chunk in legs.chunks(SCENE_BATCH) {
            scope.cancellation.check(scope.op, Stage::Linking)?;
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
                        let swept = certify_clearance(
                            leg,
                            &curve,
                            checker,
                            sweep,
                            "fixed scene assembly contact",
                            status_only,
                        )
                        .and_then(|()| {
                            certify_gouge(leg, &curve, checker, sweep, "part gouge")
                        });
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
                        }
                        findings.check(Err(witness))?;
                    }
                    Ok(findings)
                })
                .collect();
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
                    && let Some(next) = self.commit_run(scope, axis, &rest[..run_len])
                {
                    for leg in &rest[..run_len] {
                        let row = run.report.levels.entry(leg.source.level).or_default();
                        row.audited += 1;
                        row.clear += 1;
                    }
                    self.index += run_len;
                    self.batched += run_len;
                    if let Some(next) = next
                        && let Some(old) = self.successor.replace(next)
                    {
                        self.retired.drop_later(old);
                    }
                    fixed.nth(run_len - 1);
                    rest = &rest[run_len..];
                    continue;
                }
                rest = tail;
                let fixed = fixed.next().expect("a scene result for each leg");
                scope.cancellation.check(scope.op, Stage::Linking)?;
                let index = self.index;
                self.index += 1;
                let row = run.report.levels.entry(leg.source.level).or_default();
                row.audited += 1;
                let result = fixed.and_then(|mut findings| {
                    let next = self.leg(scope, axis, leg, &curve(leg), &mut findings, run)?;
                    Ok((next, findings))
                });
                let row = run.report.levels.entry(leg.source.level).or_default();
                let (next, findings) = match result {
                    Ok(result) => result,
                    Err(witness) => {
                        if witness.depth.is_some() {
                            row.contacts += 1;
                        } else {
                            row.unresolved += 1;
                        }
                        return Err(witness.error(leg, scope.op, index));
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
                        run.collisions.push(PathCollision {
                            span: index,
                            item: 0,
                            fraction,
                            at: curve(leg).pose(fraction).tip,
                            text,
                        });
                        if run.first_refusal.is_none() {
                            run.first_refusal = Some(Box::new(witness.error(leg, scope.op, index)));
                        }
                    }
                    run.collisions[start..].sort_by(|a, b| a.fraction.total_cmp(&b.fraction));
                }
                if next.is_some() {
                    if let Some(old) = std::mem::replace(&mut self.successor, next) {
                        self.retired.drop_later(old);
                    }
                }
            }
        }
        Ok(())
    }

    /// Replay a run of removing moves into the stock with one commit.
    ///
    /// The per-move walk commits each move on its own, and a commit costs
    /// far more than the sweep it applies. This gives the same stock when
    /// nothing needs a finding: every non-cutting component clears the stock
    /// as it stands before the run (which only shrinks during it), and the
    /// replay reports no collision. Otherwise it returns `None` and the
    /// caller walks the moves one at a time, which attributes any finding.
    /// `Some(None)` is a clean run that removed nothing.
    fn commit_run(
        &self,
        scope: &AuditScope<'_>,
        axis: Unit3,
        legs: &[PreparedLeg],
    ) -> Option<Option<Arc<dyn StockView>>> {
        let stock = self.successor.as_deref().unwrap_or(scope.incoming);
        if !legs.iter().all(|leg| {
            let curve = FixedAxisCurve::new(leg.curve(), axis);
            swept_stock_probe(stock, &curve, scope.assembly, true, 0.0).is_clear()
        }) {
            return None;
        }
        let stream = PreparedStream {
            op: scope.op.clone(),
            tool: scope.tool.clone(),
            axis,
            legs: legs.to_vec(),
        }
        .assemble(scope.op, scope.tool)
        .ok()?;
        let next = stock
            .commit_prepared(&stream, &self.tools, self.commit)
            .ok()?;
        let actual = next.last_commit()?;
        if actual.collisions_for_motion(false).next().is_some() {
            return None;
        }
        Some((actual.removed_mm3 > 0.0).then_some(next))
    }

    fn leg(
        &self,
        scope: &AuditScope<'_>,
        axis: Unit3,
        leg: &PreparedLeg,
        curve: &FixedAxisCurve,
        findings: &mut LegFindings,
        run: &mut AuditRun,
    ) -> Result<Option<Arc<dyn StockView>>, Witness> {
        let stock = self.successor.as_deref().unwrap_or(scope.incoming);
        let mut columns_tested = 0;
        let mut check = || {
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
                    "stock assembly contact",
                    false,
                ))?;
            }
            let travel = leg.intent == PreparedIntent::Travel;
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
                let check = stock.audit_flat_cutter(FlatCutterSweep {
                    from: leg.from.to_array(),
                    to: leg.to.to_array(),
                    axis: cardinal(axis),
                    radius_mm: diameter / 2.0,
                    flute_mm: cutter.flute_length(),
                    tolerance_mm: scope.step,
                });
                columns_tested += check.columns_tested;
                match check.verdict {
                    CutterColumnVerdict::Clear => {}
                    CutterColumnVerdict::Contact {
                        point,
                        depth_mm,
                        fraction,
                    } => {
                        let at = Point3::from_array(point);
                        findings.check(Err(Witness {
                            finding: Some((
                                fraction,
                                "Cutter collides with remaining stock during travel.".into(),
                            )),
                            at,
                            detail: "dexel stock cutter contact (depth is a certified lower bound)"
                                .into(),
                            depth: Some(depth_mm),
                            contact: None,
                        }))?;
                    }
                    CutterColumnVerdict::Unresolved => {
                        return Err(Witness::unknown(
                            leg.from,
                            "Dexel stock cutter contact unresolved",
                        ));
                    }
                }
            }
            // Travel removes nothing, so its replay only looks for a
            // non-cutting component in the stock, which the certificate
            // above has already excluded.
            if travel && certified {
                return Ok(None);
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
                .commit_prepared(&single, &self.tools, self.commit)
                .map_err(|e| Witness::unknown(leg.from, e))?;
            let actual = next
                .last_commit()
                .ok_or_else(|| Witness::unknown(leg.from, "Stock replay returned no record"))?;
            // For travel the independent column audit above decides cutter
            // clearance. The replay still checks every non-cutting component.
            let mut replay_collision = false;
            for hit in actual.collisions_for_motion(travel) {
                replay_collision = true;
                let at = Point3::from_array(hit.location);
                let [start, end] = actual.time_s;
                let fraction = if end > start {
                    ((hit.t - start) / (end - start)).clamp(0.0, 1.0)
                } else {
                    leg.nearest_fraction(at)
                };
                let mut witness = Witness::unknown(at, format!("stock replay collision {hit:?}"));
                witness.finding = Some((
                    fraction,
                    format!("{:?} collides with remaining stock.", hit.component),
                ));
                findings.check(Err(witness))?;
            }
            // The simulator's travel replay includes zero-tolerance cutter
            // collisions. Its provisional removals must never enter the stock
            // used by the next move. Likewise a shank/holder replay collision
            // can remove non-cutting stock, making that successor unusable.
            Ok((!travel && !replay_collision && actual.removed_mm3 > 0.0).then_some(next))
        };
        let result = if let Some(timings) = run.stock_timings.as_mut() {
            timings.entry(leg.source.level).or_default().measure(check)
        } else {
            check()
        };
        let row = run.report.levels.entry(leg.source.level).or_default();
        row.columns_tested += columns_tested;
        result
    }
}

/// The column audit takes a tool axis that is exactly a machine axis. An
/// axis reached by rotating a setup carries rounding in its zero and unit
/// components; within this bound the cutter's far end moves by far less
/// than the audit's tolerance, so the components are taken as exact.
fn cardinal(axis: Unit3) -> [f64; 3] {
    const ROUNDING: f64 = 1e-9;
    axis.get().to_array().map(|v| {
        if v.abs() < ROUNDING {
            0.0
        } else if (v.abs() - 1.0).abs() < ROUNDING {
            v.signum()
        } else {
            v
        }
    })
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

struct Witness {
    finding: Option<(f64, String)>,
    at: Point3,
    detail: String,
    depth: Option<f64>,
    contact: Option<Contact>,
}

impl Witness {
    fn unknown(at: Point3, detail: impl ToString) -> Self {
        Self {
            finding: None,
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
        label: &str,
        status: SweepStatus<T>,
        contact: impl FnOnce(T) -> (f64, Option<Contact>),
    ) -> Result<(), Self> {
        match status {
            SweepStatus::Clear => Ok(()),
            SweepStatus::Violation { s, report } => {
                let (depth, contact) = contact(report);
                let text = match &contact {
                    Some(hit) => super::preview::assembly_collision_text(hit),
                    None if label == "part gouge" => "Cutter gouges the part.".into(),
                    None => "Tool assembly has insufficient clearance.".into(),
                };
                Err(Self {
                    finding: Some((s, text)),
                    at: curve.pose(s).tip,
                    detail: label.into(),
                    depth: Some(depth.max(0.0)),
                    contact,
                })
            }
            SweepStatus::Unknown { s_range } => {
                let s = s_range[0].midpoint(s_range[1]);
                Err(Self {
                    finding: Some((s, format!("Could not verify {label} here."))),
                    ..Self::unknown(
                        curve.pose(s).tip,
                        format!("{label} unresolved on {s_range:?}"),
                    )
                })
            }
        }
    }
}

fn certify_clearance(
    leg: &PreparedLeg,
    curve: &dyn PoseCurve,
    checker: &ClearanceChecker<'_>,
    sweep: SweepOptions,
    label: &str,
    status_only: bool,
) -> Result<(), Witness> {
    let result = if status_only {
        checker.swept_clearance_status(curve, sweep)
    } else {
        checker.swept_clearance(curve, sweep)
    }
    .map_err(|e| Witness::unknown(leg.from, e))?;
    Witness::report(curve, label, result.status, |report| {
        (-report.min_margin, report.worst)
    })
}

fn certify_gouge(
    leg: &PreparedLeg,
    curve: &dyn PoseCurve,
    checker: &ClearanceChecker<'_>,
    sweep: SweepOptions,
    label: &str,
) -> Result<(), Witness> {
    let result = checker
        .swept_gouge(curve, sweep)
        .map_err(|e| Witness::unknown(leg.from, e))?;
    Witness::report(curve, label, result.status, |report| (report.depth, None))
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
