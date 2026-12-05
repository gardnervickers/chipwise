//! Audit the assembled prepared path against the operation's chronological stock.

use std::{collections::BTreeMap, time::Instant};

use chipwise_contact::{
    ClearanceChecker, ClearanceScene, Contact, ObstacleKind, PoseCurve, SweepOptions, SweepStatus,
};
use chipwise_cutter::CutterShape;
use chipwise_geom::Point3;
use chipwise_stockview::{
    CommitOptions, CutterColumnVerdict, FlatCutterSweep, StockTimingSummary, StockView, ToolTable,
    swept_stock_clear,
};
use chipwise_toolpath::Toolpath;
use rayon::prelude::*;

use crate::link::{PreparedAudit, PreparedIntent, PreparedLeg, PreparedStream};
use crate::pattern::PatternCtx;

use super::{FixedAxisCurve, OpInput, PlanEnv, PlanError, PlanErrorKind, Projection, Stage};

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
    let generate = Instant::now();
    let stream = job.pattern.generate_prepared(&PatternCtx {
        op: &job.op,
        chart: job.chart,
        region: None,
        cutter: env.assembly.cutter(),
        tolerance: &env.tolerance,
        stock: env.stock,
        depth: job.depth,
        cancellation: &env.cancellation,
    })?;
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
    let mut report = PreparedAudit::default();
    for leg in &stream.legs {
        report.levels.entry(leg.source.level).or_default();
    }
    let timing = std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some();
    if timing {
        eprintln!(
            "prepared audit: start after {:.3} ms generating {} legs",
            generate.elapsed().as_secs_f64() * 1000.0,
            stream.legs.len(),
        );
    }
    let mut stock_timings = timing.then(BTreeMap::new);
    let start = Instant::now();
    let verdict = audit(
        env,
        incoming,
        &path,
        &stream,
        step,
        &mut report,
        stock_timings.as_mut(),
    );
    report.audit_ms = start.elapsed().as_secs_f64() * 1_000.0;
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
        eprintln!("prepared audit: end after {:.3} ms", report.audit_ms);
    }
    report.failure = verdict.as_ref().err().map(ToString::to_string);
    job.pattern.record_prepared_audit(&report)?;
    verdict?;
    Ok(path)
}

/// Legs whose fixed-scene clearance is certified together before the
/// chronological stock walk. Bounds the work done past a failing leg.
const SCENE_BATCH: usize = 256;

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

fn audit(
    env: &PlanEnv<'_>,
    incoming: &dyn StockView,
    path: &Toolpath,
    stream: &PreparedStream,
    step: f64,
    report: &mut PreparedAudit,
    mut stock_timings: Option<&mut BTreeMap<u32, StockTimingSummary>>,
) -> Result<(), PlanError> {
    let init_error = |detail: &str| {
        PlanError::new(
            &path.op,
            Stage::Linking,
            None,
            PlanErrorKind::InvalidInput,
            detail,
        )
    };
    let sweep = SweepOptions {
        tolerance: step,
        ..SweepOptions::default()
    };
    let checker = ClearanceChecker::new(env.scene, env.assembly, sweep)
        .map_err(|e| init_error(&e.to_string()))?;
    let mut tools = ToolTable::new();
    tools.insert(path.tool.clone(), env.assembly.clone());
    let commit = CommitOptions {
        budget: env
            .tolerance
            .scaled_to(step)
            .map_err(|e| init_error(&e.to_string()))?,
        ..CommitOptions::default()
    };
    let curve = |leg: &PreparedLeg| {
        FixedAxisCurve::new(
            chipwise_geom::Curve3::Line {
                from: leg.from,
                to: leg.to,
            },
            stream.axis,
        )
    };
    // The fixed scene and machine bodies do not depend on the evolving
    // stock. Certify each batch in parallel, then walk the stock in order
    // so the first failing leg and its witness are unchanged.
    let mut fixed = Vec::new();
    let mut successor = None;
    for (index, (leg, span)) in stream.legs.iter().zip(&path.spans).enumerate() {
        env.cancellation.check(&path.op, Stage::Linking)?;
        if index % SCENE_BATCH == 0 {
            let end = (index + SCENE_BATCH).min(stream.legs.len());
            fixed = stream.legs[index..end]
                .par_iter()
                .map(|leg| {
                    let curve = curve(leg);
                    certify_scene(leg, &curve, &checker, sweep)?;
                    match env
                        .pose_obstacles
                        .and_then(|machine| machine.motion_hit(curve.pose(0.0), curve.pose(1.0)))
                    {
                        Some(hit) => Err(Witness::unknown(hit.location, hit)),
                        None => Ok(()),
                    }
                })
                .collect::<Vec<_>>()
                .into_iter()
                .map(Some)
                .collect();
        }
        let fixed = fixed[index % SCENE_BATCH]
            .take()
            .expect("one fixed-scene verdict per leg");
        let row = report.levels.entry(leg.source.level).or_default();
        row.audited += 1;
        let stock = successor.as_deref().unwrap_or(incoming);
        let curve = curve(leg);
        let check = || {
            fixed?;
            if !swept_stock_clear(stock, &curve, env.assembly, true, 0.0) {
                let mut local = ClearanceScene::with_backend(env.scene.backend());
                let source = stock
                    .distance_source()
                    .map_err(|e| Witness::unknown(leg.from, e))?;
                local
                    .add_source("replayed stock", ObstacleKind::Stock, source, 0.0, 0.0)
                    .map_err(|e| Witness::unknown(leg.from, e))?;
                let checker = ClearanceChecker::new(&local, env.assembly, sweep)
                    .map_err(|e| Witness::unknown(leg.from, e))?;
                certify_clearance(leg, &curve, &checker, sweep, "stock assembly contact")?;
            }
            let travel = leg.intent == PreparedIntent::Travel;
            if travel {
                let cutter = env.assembly.cutter();
                let CutterShape::Flat { diameter } = cutter.shape() else {
                    return Err(Witness::unknown(
                        leg.from,
                        "Dexel cutter audit needs a flat cylindrical cutter",
                    ));
                };
                let check = stock.audit_flat_cutter(FlatCutterSweep {
                    from: leg.from.to_array(),
                    to: leg.to.to_array(),
                    axis: stream.axis.get().to_array(),
                    radius_mm: diameter / 2.0,
                    flute_mm: cutter.flute_length(),
                    tolerance_mm: step,
                });
                row.columns_tested += check.columns_tested;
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
            let single = Toolpath {
                spans: vec![span.clone()],
                op: path.op.clone(),
                tool: path.tool.clone(),
                tolerance: path.tolerance,
            };
            let next = stock
                .commit_prepared(&single, &tools, commit)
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
        let result = if let Some(timings) = stock_timings.as_deref_mut() {
            timings.entry(leg.source.level).or_default().measure(check)
        } else {
            check()
        };
        match result {
            Ok(next) => {
                row.clear += 1;
                if next.is_some() {
                    successor = next;
                }
            }
            Err(witness) => {
                let depth = witness.depth.map_or_else(
                    || "contact depth unavailable".into(),
                    |depth| format!("contact depth {depth:.9} mm"),
                );
                if witness.depth.is_some() {
                    row.contacts += 1;
                } else {
                    row.unresolved += 1;
                }
                let mut error = leg.error(
                    &path.op,
                    index,
                    witness.at,
                    PlanErrorKind::CollisionUnresolved,
                    format!("{}, {depth}", witness.detail),
                );
                error.assembly_contact = witness.contact.map(Box::new);
                return Err(error);
            }
        }
    }
    Ok(())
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
