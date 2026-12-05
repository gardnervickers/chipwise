//! Audit the assembled prepared path against the operation's chronological stock.

use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Instant,
};

use chipwise_contact::{
    ClearanceChecker, ClearanceScene, Contact, ObstacleKind, PoseCurve, SweepOptions, SweepStatus,
};
use chipwise_cutter::{Assembly, CutterShape};
use chipwise_geom::{Point3, Unit3};
use chipwise_stockview::{
    CommitOptions, CutterColumnVerdict, FlatCutterSweep, StockTimingSummary, StockView, ToolTable,
    swept_stock_clear,
};
use chipwise_toolpath::{OpId, ToolId, Toolpath};
use rayon::prelude::*;

use crate::link::{PreparedAudit, PreparedIntent, PreparedLeg, PreparedStream};
use crate::pattern::PatternCtx;

use super::{
    CancellationToken, FixedAxisCurve, OpInput, PlanEnv, PlanError, PlanErrorKind, PoseObstacles,
    Projection, Stage,
};
use chipwise_geom::tolerance::ToleranceBudget;

pub(super) fn finish(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    step: f64,
) -> Result<Toolpath, PlanError> {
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
    let abort = AtomicBool::new(false);
    // Settled legs never change, so the chronological audit walks them while
    // the planner generates later levels. Its verdict is only consulted after
    // the complete stream passes assembly and validation, as before.
    let (path, stream, run) = std::thread::scope(|threads| {
        let (sender, receiver) = mpsc::channel::<(Unit3, Vec<PreparedLeg>)>();
        let (shared, stopped) = (&scope, &abort);
        // The audit thread is outside the caller's Rayon pool. Give it a pool
        // of the caller's size when that differs from the global one.
        let workers = rayon::current_num_threads();
        let auditor = threads.spawn(move || {
            let audit = || shared.run(receiver, stopped);
            if workers == rayon::current_num_threads() {
                return audit();
            }
            match rayon::ThreadPoolBuilder::new().num_threads(workers).build() {
                Ok(pool) => pool.install(audit),
                Err(_) => audit(),
            }
        });
        let stop = |sender: mpsc::Sender<_>, auditor: std::thread::ScopedJoinHandle<'_, _>| {
            abort.store(true, Ordering::Relaxed);
            drop(sender);
            let _: AuditRun = auditor.join().expect("prepared audit thread");
        };
        let mut sent = Vec::new();
        let generated = job.pattern.generate_prepared_settling(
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
            &mut |stream: &PreparedStream| {
                if let Some(settled) = stream.legs.get(sent.len()..)
                    && !settled.is_empty()
                {
                    sent.extend_from_slice(settled);
                    let _ = sender.send((stream.axis, settled.to_vec()));
                }
            },
        );
        let checked = generated.and_then(|stream| {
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
        });
        let (path, stream) = match checked {
            Ok(checked) => checked,
            Err(error) => {
                stop(sender, auditor);
                return Err(error);
            }
        };
        if timing {
            eprintln!(
                "prepared audit: generated {} legs in {:.3} ms",
                stream.legs.len(),
                generate.elapsed().as_secs_f64() * 1000.0,
            );
        }
        let settled = stream
            .legs
            .get(..sent.len())
            .is_some_and(|legs| legs.iter().zip(&sent).all(|(a, b)| same_leg(a, b)));
        if !settled {
            // A planner revised motion it had reported as settled. Audit the
            // final stream from the incoming stock instead.
            stop(sender, auditor);
            let (sender, receiver) = mpsc::channel();
            let _ = sender.send((stream.axis, stream.legs.clone()));
            drop(sender);
            let run = scope.run(receiver, &AtomicBool::new(false));
            return Ok((path, stream, run));
        }
        if sent.len() < stream.legs.len() {
            let _ = sender.send((stream.axis, stream.legs[sent.len()..].to_vec()));
        }
        drop(sender);
        let run = auditor.join().expect("prepared audit thread");
        Ok((path, stream, run))
    })?;
    let AuditRun {
        verdict,
        mut report,
        stock_timings,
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
    Ok(path)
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
    verdict: Result<(), PlanError>,
    report: PreparedAudit,
    stock_timings: Option<BTreeMap<u32, StockTimingSummary>>,
}

impl AuditScope<'_> {
    /// Audit legs in arrival order until the sender closes or `abort` is set.
    fn run(&self, legs: mpsc::Receiver<(Unit3, Vec<PreparedLeg>)>, abort: &AtomicBool) -> AuditRun {
        let mut run = AuditRun {
            verdict: Ok(()),
            report: PreparedAudit::default(),
            stock_timings: self.timing.then(BTreeMap::new),
        };
        let mut walk = None;
        let mut elapsed = 0.0;
        for (axis, batch) in legs {
            if abort.load(Ordering::Relaxed) {
                break;
            }
            if run.verdict.is_err() {
                continue;
            }
            let start = Instant::now();
            let walk = match &mut walk {
                Some(walk) => walk,
                None => match self.walk() {
                    Ok(created) => walk.insert(created),
                    Err(error) => {
                        run.verdict = Err(error);
                        continue;
                    }
                },
            };
            run.verdict = walk.audit(self, axis, &batch, &mut run, abort);
            elapsed += start.elapsed().as_secs_f64() * 1_000.0;
        }
        if let Some(walk) = walk {
            walk.retire();
        }
        run.report.audit_ms = elapsed;
        run
    }

    fn walk(&self) -> Result<Walk<'_>, PlanError> {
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
struct Walk<'a> {
    checker: ClearanceChecker<'a>,
    sweep: SweepOptions,
    tools: ToolTable,
    commit: CommitOptions,
    successor: Option<Arc<dyn StockView>>,
    retired: Retired,
    index: usize,
}

impl Walk<'_> {
    fn audit(
        &mut self,
        scope: &AuditScope<'_>,
        axis: Unit3,
        legs: &[PreparedLeg],
        run: &mut AuditRun,
        abort: &AtomicBool,
    ) -> Result<(), PlanError> {
        let curve = |leg: &PreparedLeg| FixedAxisCurve::new(leg.curve(), axis);
        let (checker, sweep) = (&self.checker, self.sweep);
        // The fixed scene and machine bodies do not depend on the evolving
        // stock. Certify each batch in parallel, then walk the stock in order
        // so the first failing leg and its witness are unchanged.
        for chunk in legs.chunks(SCENE_BATCH) {
            if abort.load(Ordering::Relaxed) {
                return Ok(());
            }
            scope.cancellation.check(scope.op, Stage::Linking)?;
            let fixed: Vec<_> = chunk
                .par_iter()
                .map(|leg| {
                    let curve = curve(leg);
                    certify_scene(leg, &curve, checker, sweep)?;
                    match scope
                        .pose_obstacles
                        .and_then(|machine| machine.motion_hit(curve.pose(0.0), curve.pose(1.0)))
                    {
                        Some(hit) => Err(Witness::unknown(hit.location, hit)),
                        None => Ok(()),
                    }
                })
                .collect();
            for (leg, fixed) in chunk.iter().zip(fixed) {
                scope.cancellation.check(scope.op, Stage::Linking)?;
                let index = self.index;
                self.index += 1;
                let next = self
                    .leg(scope, axis, leg, &curve(leg), fixed, run)
                    .map_err(|witness| {
                        let depth = witness.depth.map_or_else(
                            || "contact depth unavailable".into(),
                            |depth| format!("contact depth {depth:.9} mm"),
                        );
                        let row = run.report.levels.entry(leg.source.level).or_default();
                        if witness.depth.is_some() {
                            row.contacts += 1;
                        } else {
                            row.unresolved += 1;
                        }
                        let mut error = leg.error(
                            scope.op,
                            index,
                            witness.at,
                            PlanErrorKind::CollisionUnresolved,
                            format!("{}, {depth}", witness.detail),
                        );
                        error.assembly_contact = witness.contact.map(Box::new);
                        error
                    })?;
                if next.is_some() {
                    if let Some(old) = std::mem::replace(&mut self.successor, next) {
                        self.retired.drop_later(old);
                    }
                }
            }
        }
        Ok(())
    }

    fn leg(
        &self,
        scope: &AuditScope<'_>,
        axis: Unit3,
        leg: &PreparedLeg,
        curve: &FixedAxisCurve,
        fixed: Result<(), Witness>,
        run: &mut AuditRun,
    ) -> Result<Option<Arc<dyn StockView>>, Witness> {
        let row = run.report.levels.entry(leg.source.level).or_default();
        row.audited += 1;
        let stock = self.successor.as_deref().unwrap_or(scope.incoming);
        let mut columns_tested = 0;
        let check = || {
            fixed?;
            if !swept_stock_clear(stock, curve, scope.assembly, true, 0.0) {
                let mut local = ClearanceScene::with_backend(scope.scene.backend());
                let source = stock
                    .distance_source()
                    .map_err(|e| Witness::unknown(leg.from, e))?;
                local
                    .add_source("replayed stock", ObstacleKind::Stock, source, 0.0, 0.0)
                    .map_err(|e| Witness::unknown(leg.from, e))?;
                let checker = ClearanceChecker::new(&local, scope.assembly, self.sweep)
                    .map_err(|e| Witness::unknown(leg.from, e))?;
                certify_clearance(leg, curve, &checker, self.sweep, "stock assembly contact")?;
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
                    axis: axis.get().to_array(),
                    radius_mm: diameter / 2.0,
                    flute_mm: cutter.flute_length(),
                    tolerance_mm: scope.step,
                });
                columns_tested += check.columns_tested;
                match check.verdict {
                    CutterColumnVerdict::Clear => {}
                    CutterColumnVerdict::Contact { point, depth_mm } => {
                        return Err(Witness {
                            at: Point3::from_array(point),
                            detail: "dexel stock cutter contact (depth is a certified lower bound)"
                                .into(),
                            depth: Some(depth_mm),
                            contact: None,
                        });
                    }
                    CutterColumnVerdict::Unresolved => {
                        return Err(Witness::unknown(
                            leg.from,
                            "Dexel stock cutter contact unresolved",
                        ));
                    }
                }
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
            let collision = if travel {
                actual.non_cutting_collision()
            } else {
                actual.collisions.first()
            };
            if let Some(hit) = collision {
                return Err(Witness::unknown(
                    Point3::from_array(hit.location),
                    format!("stock replay collision {hit:?}"),
                ));
            }
            // The simulator's travel replay includes zero-tolerance cutter
            // collisions. Its provisional removals must never enter the stock
            // used by the next move. The column audit decides cutter contact.
            Ok((!travel && actual.removed_mm3 > 0.0).then_some(next))
        };
        let result = if let Some(timings) = run.stock_timings.as_mut() {
            timings.entry(leg.source.level).or_default().measure(check)
        } else {
            check()
        };
        let row = run.report.levels.entry(leg.source.level).or_default();
        row.columns_tested += columns_tested;
        let next = result?;
        row.clear += 1;
        Ok(next)
    }
}

struct Witness {
    at: Point3,
    detail: String,
    depth: Option<f64>,
    contact: Option<Contact>,
}

impl Witness {
    fn unknown(at: Point3, detail: impl ToString) -> Self {
        Self {
            at,
            detail: detail.to_string(),
            depth: None,
            contact: None,
        }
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
                Err(Self {
                    at: curve.pose(s).tip,
                    detail: label.into(),
                    depth: Some(depth.max(0.0)),
                    contact,
                })
            }
            SweepStatus::Unknown { s_range } => Err(Self::unknown(
                curve.pose(s_range[0].midpoint(s_range[1])).tip,
                format!("{label} unresolved on {s_range:?}"),
            )),
        }
    }
}

fn certify_clearance(
    leg: &PreparedLeg,
    curve: &dyn PoseCurve,
    checker: &ClearanceChecker<'_>,
    sweep: SweepOptions,
    label: &str,
) -> Result<(), Witness> {
    let result = checker
        .swept_clearance(curve, sweep)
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

fn certify_scene(
    leg: &PreparedLeg,
    curve: &dyn PoseCurve,
    checker: &ClearanceChecker<'_>,
    sweep: SweepOptions,
) -> Result<(), Witness> {
    certify_clearance(leg, curve, checker, sweep, "fixed scene assembly contact")?;
    certify_gouge(leg, curve, checker, sweep, "part gouge")
}
