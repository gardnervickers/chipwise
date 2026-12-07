//! Production bridge from live roughing inputs to the prepared connector audit.
mod drive;
mod inputs;
mod prepared;
mod region;

use std::sync::Mutex;

use chipwise_cam::{
    Operation,
    engine::{
        AdaptiveGap, AdaptiveGapReason, NextPlanError, NextPlanInput, NextPlanner, PlanChain,
        PlannedOperation,
    },
};
use chipwise_camcore::{
    link::{OrderingMode, PreparedStream, StockLinking},
    pattern::{Pass, Pattern, PatternCtx, PreparedJudge},
    pipeline::{
        CollisionResponse, MoveFeeds, OpInput, PlanError, PlanErrorKind, Projection, Stage,
    },
};
use chipwise_ops_prismatic::adaptive::link_options;
use chipwise_toolpath::{OpId, ToolId};
use serde_json::Value;

use crate::{clearance::ClearedColumns, plan::Planned, section::Level};

/// How far below a plane the incoming stock must end before the enclosure
/// treats a column as open down to that plane.
const OPEN_GUARD_MM: f64 = 0.25;

fn open_guard() -> f64 {
    // Diagnostic override, for reproducing what the guard prevents.
    std::env::var("CHIPWISE_CAM_OPEN_GUARD_MM")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(OPEN_GUARD_MM)
}

/// One chronological level in physical chart millimetres. The adapter
/// validates links and commits the certified swept output after each level.
pub trait LevelPlanner: Send + Sync {
    fn plan(&self, level: &Level, incoming: &ClearedColumns) -> Result<Planned, String>;
}

/// Reserved planner setting. Every admitted preview uses constant cut feed.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LoadControl {
    #[default]
    SteadyEngagement,
    Balanced,
    SteadyChipLoad,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Settings {
    pub load_control: LoadControl,
}

pub struct NativeAdapter {
    planner: Box<dyn LevelPlanner>,
    settings: Settings,
}

impl NativeAdapter {
    pub fn new(planner: impl LevelPlanner + 'static, settings: Settings) -> Self {
        Self {
            planner: Box::new(planner),
            settings,
        }
    }
}

impl NextPlanner for NativeAdapter {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let op = input.operation;
        let invalid = |message| NextPlanError::Input {
            operation: op.id.clone(),
            message,
        };
        if self.settings.load_control != LoadControl::SteadyEngagement {
            return Err(invalid(
                "Adaptive Wavefront only cuts at a constant feed with steady engagement.".into(),
            ));
        }
        let rpm = resolved(op, "spindle_rpm")
            .as_f64()
            .filter(|rpm| rpm.is_finite() && *rpm > 0.0)
            .ok_or_else(|| {
                invalid("Adaptive Wavefront requires a positive spindle speed.".into())
            })?;
        let recipe = inputs::Recipe::resolve(&input).map_err(invalid)?;
        // Leave one output step for work-frame transformation and NC rounding.
        // The setup's clearance is a height along the setup's axis. An
        // indexed operation travels along its own, above the stock there.
        let rapid_floor = match op.orientation {
            Some(_) => None,
            None => Some(
                input.roughing_work_clearance_z().map_err(invalid)?
                    + crate::tolerance::POSTED_TOLERANCE_MM,
            ),
        };
        let chart = recipe.frame.chart();
        let axis = recipe.frame.policy();
        let tool = input
            .tool
            .and_then(|tool| tool["id"].as_str())
            .ok_or_else(|| invalid("Native adapter requires a resolved tool ID".into()))?;
        let mut options = link_options();
        options.ordering = OrderingMode::AsPrepared;
        options.stock_linking = StockLinking::Rolling;
        options.allow_partial_coverage = false;
        let clearance_margin = options.safe_distance + options.retract_distance;
        let pattern = LivePattern {
            recipe: &recipe,
            planner: self.planner.as_ref(),
            tool: ToolId(tool.into()),
            clearance_margin,
            rapid_floor,
            heights: input.authored_heights().map_err(invalid)?,
            machine_rates: (
                input.machine.max_feed_mm_min,
                input
                    .machine_definition
                    .max_rapid_mm_min
                    .unwrap_or(input.machine.max_feed_mm_min),
            ),
            gaps: Mutex::new(None),
        };
        let operation = OpInput {
            op: OpId(op.id.clone()),
            tool: ToolId(tool.into()),
            chart: &chart,
            region: None,
            pattern: &pattern,
            policy: &axis,
            projection: Projection::CheckOnly,
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            allowance: 0.0,
            depth: recipe.params.floor,
            feeds: MoveFeeds {
                cut: recipe.cut_feed,
                lead: recipe.cut_feed,
                plunge: recipe.entry_feed,
                ramp: recipe.ramp_feed,
                link: recipe.cut_feed,
                retract: recipe.cut_feed,
                rapid: None,
            },
            clearance_margin,
            parameters: Default::default(),
        };
        let result = chain(&operation, options);
        let gaps = pattern.gaps.into_inner().expect("prepared gap collection");
        match (result, gaps) {
            (Err(_), Some(GapReport::NoCuts(gaps))) if !gaps.is_empty() => {
                Err(NextPlanError::NoAdaptiveCuts {
                    operation: op.id.clone(),
                    gaps,
                })
            }
            (result, gaps) => result.map(|planned| {
                let planned = planned.with_spindle_rpm(rpm);
                match gaps {
                    Some(GapReport::Generated(gaps)) => planned.with_adaptive_gaps(gaps),
                    _ => planned,
                }
            }),
        }
    }
}

enum GapReport {
    Generated(Vec<AdaptiveGap>),
    NoCuts(Vec<AdaptiveGap>),
}

struct LivePattern<'a> {
    recipe: &'a inputs::Recipe<'a>,
    planner: &'a dyn LevelPlanner,
    tool: ToolId,
    clearance_margin: f64,
    /// `None` for travel just above the stock along the operation's axis.
    rapid_floor: Option<f64>,
    heights: chipwise_cam::engine::AuthoredHeights,
    /// The machine's top feed and rapid rate, mm/min.
    machine_rates: (f64, f64),
    // The synchronous chain receives motion through Pattern and hands the
    // operation's certified level sidecars back to the caller here.
    gaps: Mutex<Option<GapReport>>,
}

impl Pattern for LivePattern<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Err(PlanError::new(
            ctx.op,
            Stage::Pattern,
            None,
            PlanErrorKind::InvalidInput,
            "Adaptive Wavefront requires the prepared connector audit.",
        ))
    }

    fn prepared_posted_step(&self) -> Option<f64> {
        Some(crate::tolerance::POSTED_TOLERANCE_MM)
    }

    fn generate_prepared(&self, ctx: &PatternCtx<'_>) -> Result<PreparedStream, PlanError> {
        self.generate(ctx, None)
    }

    fn generate_prepared_judged(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &mut dyn PreparedJudge,
    ) -> Result<PreparedStream, PlanError> {
        self.generate(ctx, Some(judge))
    }
}

/// Where an operation's planning time went, printed with
/// `CHIPWISE_CAM_TIMINGS`.
#[derive(Default)]
struct StageClock([std::time::Duration; 5]);

impl StageClock {
    const STAGES: [&'static str; 5] = [
        "sections",
        "level",
        "stock above",
        "plan",
        "links and audit",
    ];

    fn time<T>(&mut self, stage: usize, work: impl FnOnce() -> T) -> T {
        let start = std::time::Instant::now();
        let out = work();
        self.0[stage] += start.elapsed();
        out
    }

    fn report(&self, op: &str) {
        if std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() {
            let stages: Vec<String> = Self::STAGES
                .iter()
                .zip(self.0)
                .map(|(name, spent)| format!("{name} {:.0} ms", spent.as_secs_f64() * 1e3))
                .collect();
            eprintln!("adaptive stages {op}: {}", stages.join(", "));
        }
    }
}

const NO_MATERIAL: &str = "Nothing left to rough.";
/// Area, in mm², below which a leftover piece is a fragment that no pass
/// needs to remove.
const FRAGMENT_REMOVAL_MM2: f64 = 0.5;

impl LivePattern<'_> {
    fn rates(&self, model: crate::clearance::PostedModel) -> drive::Rates {
        let (feed, rapid) = self.machine_rates;
        drive::Rates {
            rapid,
            // Never slower in air than in the cut.
            travel: feed.max(model.cut_feed_mm_min),
            cut: model.cut_feed_mm_min,
            entry: model.entry_feed_mm_min,
        }
    }

    fn generate(
        &self,
        ctx: &PatternCtx<'_>,
        judge: Option<&mut dyn PreparedJudge>,
    ) -> Result<PreparedStream, PlanError> {
        self.prepare(ctx, judge).map_err(|message| {
            let kind = if message == NO_MATERIAL {
                PlanErrorKind::NoMaterialRemaining
            } else {
                PlanErrorKind::InvalidInput
            };
            PlanError::new(ctx.op, Stage::Pattern, None, kind, message)
        })
    }

    fn prepare(
        &self,
        ctx: &PatternCtx<'_>,
        mut judge: Option<&mut dyn PreparedJudge>,
    ) -> Result<PreparedStream, String> {
        // Diagnostic: link with the adapter's own stock model, as before
        // the judge existed.
        if std::env::var_os("CHIPWISE_CAM_PRIVATE_LINKS").is_some() {
            judge = None;
        }
        let mut tail = None;
        let mut judged = false;
        let mut prepared =
            prepared::Schedule::new(ctx.op.clone(), self.tool.clone(), self.recipe.frame.axis);
        let mut clock = StageClock::default();
        let schedule = clock.time(0, || self.recipe.schedule(ctx))?;
        let removable = schedule
            .iter()
            .any(|scheduled| !scheduled.section.removable.components().is_empty());
        let mut pass_count = 0;
        // Depths that accepted cuts have been made at.
        let mut cut_depths: Vec<u64> = Vec::new();
        let mut incoming = None;
        let model = self.recipe.stock_model(ctx)?;
        let rapid_floor = self
            .rapid_floor
            .unwrap_or(model.blank_max[2] + self.clearance_margin);
        for (index, scheduled) in schedule.into_iter().enumerate() {
            ctx.cancellation
                .check(ctx.op, Stage::Pattern)
                .map_err(|err| err.to_string())?;
            let mut level = clock.time(1, || self.recipe.level(ctx, index, &scheduled))?;
            if let Some(judge) = judge.as_deref() {
                // The judge carries the one stock model: the incoming stock
                // after every accepted move.
                let cut_here = cut_depths.contains(&level.depth.to_bits());
                clock.time(1, || self.recipe.roll(ctx, judge, &mut level, cut_here))?;
            }
            // Diagnostic: write each level's section for inspection.
            if let Some(dir) = std::env::var_os("CHIPWISE_CAM_LEVEL_DUMP") {
                let name = format!("{}.{index}.json", ctx.op.0);
                if let Ok(json) = serde_json::to_vec(&level) {
                    let _ = std::fs::write(std::path::Path::new(&dir).join(name), json);
                }
            }
            if incoming.is_none() {
                incoming = ClearedColumns::new(&level, model);
            }
            let stock = incoming
                .as_mut()
                .ok_or("Live stock enclosure exceeds adapter limits")?;
            // The enclosure starts as a full box. Open the columns the real
            // stock leaves empty at this level's top and floor: the corners
            // round a bar, and what earlier operations cut away. Without
            // the projection the box stands, which is safe.
            //
            // A column is opened down to a plane only when the stock ends a
            // guard below it. A plane that coincides with a stock face (the
            // level top on a faced blank) has a skin of real stock within
            // the stock model's tolerance of it; the projection at the plane
            // itself can miss that skin, and travel placed on it grazes.
            // Only the private-grid links read these heights; the judge
            // asks the real stock.
            let private_links = judge.is_none();
            clock.time(2, || {
                for plane in [level.top, level.depth]
                    .into_iter()
                    .filter(|_| private_links)
                {
                    if let Ok((above, error)) = self.recipe.stock_above(ctx, plane - open_guard()) {
                        stock.open_above(&above, plane, error);
                    }
                }
            });
            let mut plan = clock.time(3, || self.planner.plan(&level, stock))?;
            let gaps = plan.take_gaps().filter(|gap| {
                // Refinement limits the centre domain to the selected pocket.
                // Material outside that scope belongs to the base levels.
                scheduled.source != "additional"
                    || gap.reason != AdaptiveGapReason::OutsideToolReach
            });
            if let Some(judge) = judge.as_deref_mut().filter(|_| plan.asks_judge()) {
                // The judge holds the real stock after every accepted leg
                // and decides each arrival. The enclosure only records the
                // cuts for the planner's next level.
                judged = true;
                prepared.travel_feed = Some(self.rates(model).travel);
                let heights = drive::Heights {
                    above_blank: model.blank_max[2] + self.clearance_margin,
                    rapid_floor,
                    retract: self.heights.retract,
                    feed: self.heights.feed,
                    full_retraction: self.heights.full_retraction,
                    rates: self.rates(model),
                };
                let (passes, entries, proposed) = plan.into_passes()?;
                let driven = clock.time(4, || {
                    drive::level(
                        &level,
                        passes,
                        entries,
                        proposed,
                        stock,
                        &mut tail,
                        heights,
                        pass_count,
                        &mut |from, path, pass| {
                            prepared.offer(
                                judge,
                                from,
                                path,
                                index,
                                pass,
                                &self.recipe.frame,
                                model,
                            )
                        },
                    )
                })?;
                // What a skipped pass was to remove is reported where the
                // real stock still holds it.
                let uncut = if driven.missed.is_empty() {
                    Vec::new()
                } else {
                    let standing = self.recipe.standing(ctx, judge, level.depth, true)?;
                    crate::polygon_flow::uncut_gaps(&level, &standing, &driven.missed)
                };
                prepared.add_gaps(&self.recipe.frame, gaps.chain(uncut));
                if driven.passes > 0 {
                    cut_depths.push(level.depth.to_bits());
                }
                pass_count += driven.passes;
                continue;
            }
            let mut certified = if plan.uses_field_links() {
                // Connect the first actual cut to the preceding certified
                // pose. A failed first station can then be skipped by the
                // same arrival search used for the rest of the floor.
                let mut staged = stock.clone();
                let certified =
                    plan.certify_from(&level, &mut staged, rapid_floor, prepared.tail())?;
                if certified.exit_ready {
                    *stock = staged;
                    certified
                } else {
                    certified.leave_for_later(&level, stock)
                }
            } else {
                let bridge_start = prepared.stream.legs.len();
                let bridge = prepared.bridge(
                    index,
                    pass_count,
                    plan.anchor(),
                    &self.recipe.frame,
                    stock,
                    self.clearance_margin,
                    rapid_floor,
                );
                let certified = plan.certify(&level, stock, rapid_floor)?;
                if certified.path.is_empty() {
                    prepared.stream.legs.truncate(bridge_start);
                } else {
                    bridge?;
                }
                certified
            };
            let skipped = std::mem::take(&mut certified.skipped);
            prepared.append(
                index,
                pass_count,
                &certified,
                &self.recipe.frame,
                model,
                gaps.chain(skipped),
            )?;
            pass_count += certified.pass_ends.len();
        }
        // Stock left only in fragments too small to be worth a cut, or only
        // where this tool cannot go, is nothing left to rough, not a
        // planning failure. Stock in regions narrower than the planner's
        // minimum clearing width is not: the tool fits there, and the
        // refusal reports it.
        if pass_count == 0
            && (!removable
                || prepared.gaps.iter().all(|gap| {
                    gap.area_mm2 < FRAGMENT_REMOVAL_MM2
                        || matches!(
                            gap.reason,
                            AdaptiveGapReason::OutsideToolReach
                                | AdaptiveGapReason::CentreClearanceMargin
                        )
                }))
        {
            return Err(NO_MATERIAL.into());
        }
        if pass_count == 0 {
            *self.gaps.lock().expect("prepared gap collection") =
                Some(GapReport::NoCuts(prepared.gaps));
            return Err("Native adapter did not generate a cutting pass".into());
        }
        if let (true, Some(judge)) = (judged, judge) {
            let heights = drive::Heights {
                above_blank: model.blank_max[2] + self.clearance_margin,
                rapid_floor,
                retract: self.heights.retract,
                feed: self.heights.feed,
                full_retraction: self.heights.full_retraction,
                rates: self.rates(model),
            };
            if let Some(path) = drive::retract(tail, heights) {
                prepared
                    .offer(judge, tail, &path, 0, pass_count, &self.recipe.frame, model)
                    .map_err(|_| "Prepared terminal retract has no clear axial column")?;
            }
        } else if let Some(stock) = incoming.as_ref() {
            prepared.retract(&self.recipe.frame, stock, self.clearance_margin)?;
        }
        clock.report(&ctx.op.0);
        *self.gaps.lock().expect("prepared gap collection") =
            Some(GapReport::Generated(prepared.gaps));
        Ok(prepared.stream)
    }
}

fn resolved<'a>(op: &'a Operation, key: &str) -> &'a Value {
    op.params[key]
        .get("value")
        .or_else(|| op.overrides.get(key))
        .or_else(|| {
            op.calculated
                .as_ref()
                .and_then(|calculated| calculated.get(key))
        })
        .unwrap_or(&Value::Null)
}
