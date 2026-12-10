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

use crate::section::{Level, LevelPlan, PostedModel};

/// Plans one chronological level in physical chart millimetres. The adapter
/// offers what it proposes to the judge.
pub trait LevelPlanner: Send + Sync {
    fn plan(&self, level: &Level) -> Result<LevelPlan, String>;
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
        // Every move is decided against the judge's stock; there is no
        // other stock model to plan against.
        Pattern::generate(self, ctx).map(|_| unreachable!("generate refuses"))
    }

    fn generate_prepared_judged(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &mut dyn PreparedJudge,
    ) -> Result<PreparedStream, PlanError> {
        self.generate(ctx, judge)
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
    fn rates(&self, model: PostedModel) -> drive::Rates {
        let (feed, rapid) = self.machine_rates;
        drive::Rates {
            rapid,
            // Never slower in air than in the cut.
            travel: feed.max(model.cut_feed_mm_min),
            cut: model.cut_feed_mm_min,
            entry: model.entry_feed_mm_min,
            ramp: model.ramp_feed_mm_min,
        }
    }

    fn generate(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &mut dyn PreparedJudge,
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
        judge: &mut dyn PreparedJudge,
    ) -> Result<PreparedStream, String> {
        let mut tail = None;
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
        // Stock that a level left because no pass could arrive at it, with
        // that level's depth.
        let mut shadows: Vec<(f64, Vec<crate::Point>)> = Vec::new();
        let model = self.recipe.stock_model(ctx)?;
        let rapid_floor = self
            .rapid_floor
            .unwrap_or(model.blank_max[2] + self.clearance_margin);
        // The depth and gaps of the last level, when it made no pass and
        // left nothing uncut: a rest level repeating its removable region
        // does the same.
        let mut idle: Option<(f64, Vec<crate::section::LevelGap>)> = None;
        for (index, mut scheduled) in schedule.into_iter().enumerate() {
            ctx.cancellation
                .check(ctx.op, Stage::Pattern)
                .map_err(|err| err.to_string())?;
            if let Some(above) = scheduled.repeats {
                if let Some((_, gaps)) = idle.take().filter(|(depth, _)| *depth == above) {
                    let depth = scheduled.level.depth;
                    let gaps: Vec<_> = gaps
                        .into_iter()
                        .map(|gap| crate::section::LevelGap { depth, ..gap })
                        .collect();
                    prepared.add_gaps(&self.recipe.frame, gaps.iter().cloned());
                    idle = Some((depth, gaps));
                    continue;
                }
                scheduled.section = clock.time(0, || self.recipe.section(ctx, scheduled.level))?;
            }
            let mut level = clock.time(1, || self.recipe.level(ctx, index, &scheduled))?;
            // The judge carries the one stock model: the incoming stock
            // after every accepted move.
            let cut_here = cut_depths.contains(&level.depth.to_bits());
            let cut_below = cut_depths
                .iter()
                .any(|&depth| f64::from_bits(depth) < level.depth);
            // A rest level with nothing to remove plans no pass whatever
            // stock stands, so it is not rolled against the live stock.
            if !(self.recipe.rest() && level.section.removable_polylines.is_empty()) {
                clock.time(1, || {
                    self.recipe
                        .roll(ctx, judge, &mut level, cut_here, cut_below)
                })?;
            }
            // Diagnostic: write each level's section for inspection.
            if let Some(dir) = std::env::var_os("CHIPWISE_CAM_LEVEL_DUMP") {
                let name = format!("{}.{index}.json", ctx.op.0);
                if let Ok(json) = serde_json::to_vec(&level) {
                    let _ = std::fs::write(std::path::Path::new(&dir).join(name), json);
                }
            }
            let shadow: Vec<_> = shadows
                .iter()
                .filter(|(depth, _)| level.depth < *depth)
                .map(|(_, ring)| ring.clone())
                .collect();
            if !shadow.is_empty() {
                level.section =
                    crate::polygon_flow::shadowed(&level.section, &shadow, level.tool_radius);
            }
            let plan = clock.time(3, || self.planner.plan(&level))?;
            let LevelPlan {
                passes,
                entries,
                proposed,
                gaps,
            } = plan;
            let gaps = gaps.into_iter().filter(|gap| {
                // Refinement limits the centre domain to the selected pocket.
                // Material outside that scope belongs to the base levels.
                scheduled.source != "additional"
                    || gap.reason != AdaptiveGapReason::OutsideToolReach
            });
            {
                // The judge holds the real stock after every accepted leg
                // and decides each arrival. The enclosure only records the
                // cuts for the planner's next level.
                prepared.travel_feed = Some(self.rates(model).travel);
                let heights = drive::Heights {
                    blank_top: model.blank_max[2],
                    above_blank: model.blank_max[2] + self.clearance_margin,
                    rapid_floor,
                    retract: self.heights.retract,
                    feed: self.heights.feed,
                    full_retraction: self.heights.full_retraction,
                    rates: self.rates(model),
                };
                let driven = clock.time(4, || {
                    drive::level(
                        &level,
                        passes,
                        entries,
                        proposed,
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
                // Diagnostic: how much of the level's material the real
                // stock still holds after its accepted cuts.
                if std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() && driven.passes > 0 {
                    let standing = self.recipe.standing(ctx, judge, &level, true)?;
                    let left = crate::polygon_flow::standing(
                        &level.section.removable_polylines,
                        &standing,
                    );
                    eprintln!(
                        "adaptive level {index} depth {:.3}: {:.1} of {:.1} mm2 still standing",
                        level.depth,
                        crate::section::area(&left),
                        crate::section::area(&level.section.removable_polylines),
                    );
                }
                // What a skipped pass was to remove is reported where the
                // real stock still holds it.
                let uncut = if driven.missed.is_empty() {
                    Vec::new()
                } else {
                    let standing = self.recipe.standing(ctx, judge, &level, true)?;
                    crate::polygon_flow::uncut_gaps(&level, &standing, &driven.missed)
                };
                // The levels below cannot arrive through it either.
                shadows.extend(
                    uncut
                        .iter()
                        .flat_map(|gap| gap.rings.iter().map(|ring| (level.depth, ring.clone()))),
                );
                let gaps: Vec<_> = gaps.collect();
                idle =
                    (driven.passes == 0 && uncut.is_empty()).then(|| (level.depth, gaps.clone()));
                prepared.add_gaps(&self.recipe.frame, gaps.into_iter().chain(uncut));
                if driven.passes > 0 {
                    cut_depths.push(level.depth.to_bits());
                }
                pass_count += driven.passes;
            }
        }
        // Stock left only in fragments too small to be worth a cut, or only
        // where this tool cannot go, is nothing left to rough, not a
        // planning failure. Stock in regions narrower than the planner's
        // minimum clearing width is not: the tool fits there, and the
        // refusal reports it. Nor is stock the tool cannot reach inside a
        // picked area: that area is what the operation was asked to cut.
        let picked = self.recipe.clearing_region().is_some();
        if pass_count == 0
            && (!removable
                || prepared.gaps.iter().all(|gap| {
                    gap.area_mm2 < FRAGMENT_REMOVAL_MM2
                        || !picked
                            && matches!(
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
        {
            let heights = drive::Heights {
                blank_top: model.blank_max[2],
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
