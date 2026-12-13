//! Production bridge from live roughing inputs to the prepared connector audit.
mod drive;
mod inputs;
mod prepared;
mod region;

use std::sync::{Arc, Mutex};

use chipwise_cam::engine::{
    AdaptiveGap, AdaptiveGapReason, NextPlanError, NextPlanInput, NextPlanner, PlanChain,
    PlanOperation, PlannedOperation,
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

use crate::section::{Level, LevelPlan};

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
            operation: op.id().to_owned(),
            message,
        };
        if self.settings.load_control != LoadControl::SteadyEngagement {
            return Err(invalid(
                "Adaptive Wavefront only cuts at a constant feed with steady engagement.".into(),
            ));
        }
        let tool = input.require_tool_id("Native adapter requires a resolved tool ID")?;
        // Publishing stamps the spindle speed independently of the path.
        let rpm = op
            .stamp_spindle_speed(Arc::new(|op| {
                resolved(op, "spindle_rpm")
                    .as_f64()
                    .filter(|rpm| rpm.is_finite() && *rpm > 0.0)
            }))
            .ok_or_else(|| {
                invalid("Adaptive Wavefront requires a positive spindle speed.".into())
            })?;
        let recipe = inputs::Recipe::resolve(&input).map_err(invalid)?;
        // Leave one output step for work-frame transformation and NC rounding.
        let rapid_floor =
            input.roughing_clearance().map_err(invalid)? + crate::tolerance::POSTED_TOLERANCE_MM;
        let chart = recipe.frame.chart();
        let axis = recipe.frame.policy();
        let mut options = link_options();
        options.schedule.ordering = OrderingMode::AsPrepared;
        options.stock.linking = StockLinking::Rolling;
        options.schedule.allow_partial_coverage = false;
        let clearance_margin = options.clearance.safe_distance + options.clearance.retract_distance;
        let machine_feed = input.machine.max_feed_mm_min;
        // Never slower in air than in the cut.
        let travel_feed = op
            .stamp(
                &[chipwise_toolpath::MoveKind::Link],
                Arc::new(move |op| {
                    inputs::feeds(op, machine_feed)
                        .ok()
                        .map(|[cut, ..]| machine_feed.max(cut))
                }),
            )
            .ok_or_else(|| invalid("Cut and entry feed must be positive".into()))?;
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
            omitted_floor: Mutex::new(None),
            travel_feed,
            choices: Mutex::new(Vec::new()),
        };
        let operation = OpInput {
            op: OpId(op.id().to_owned()),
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
        let omitted_floor = pattern.omitted_floor.into_inner().expect("omitted roughing floor");
        // The links were chosen with the feeds' values. The plan stands while
        // every arrival, tried in the order the feeds as they are give, comes
        // out on the way it did.
        let choices = pattern.choices.into_inner().expect("arrival choices");
        let machine_rates = pattern.machine_rates;
        op.ask(Arc::new(move |op| {
            inputs::feeds(op, machine_feed).is_ok_and(|feeds| {
                let now = rates(machine_rates, feeds);
                choices.iter().all(|choice| choice.holds(now))
            })
        }));
        match (result, gaps) {
            (Err(_), Some(GapReport::NoCuts(gaps))) if !gaps.is_empty() => {
                Err(NextPlanError::NoAdaptiveCuts {
                    operation: op.id().to_owned(),
                    gaps,
                })
            }
            (result, gaps) => result.map(|planned| {
                let mut planned = planned.with_spindle_rpm(rpm);
                if let Some(depth) = omitted_floor {
                    planned = planned.with_execution_note(format!(
                        "Picked roughing floor at Z{depth:.3} mm omitted. The tool cannot reach that level with the programmed allowances."
                    ));
                }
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
    rapid_floor: f64,
    heights: chipwise_cam::engine::AuthoredHeights,
    /// The machine's top feed and rapid rate, mm/min.
    machine_rates: (f64, f64),
    // The synchronous chain receives motion through Pattern and hands the
    // operation's certified level sidecars back to the caller here.
    gaps: Mutex<Option<GapReport>>,
    /// Picked floor refused by the section solver after shallower cuts were kept.
    omitted_floor: Mutex<Option<f64>>,
    /// Feed for level travel in air.
    travel_feed: f64,
    /// How each arrival was chosen with the feeds' values.
    choices: Mutex<Vec<drive::Choice>>,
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

// The level planner and route preparation report generic input failures.
// Keep those distinct from the schedule's typed planning evidence.
enum PreparationError {
    Input(String),
    Planning(Box<PlanError>),
}

impl From<String> for PreparationError {
    fn from(message: String) -> Self {
        Self::Input(message)
    }
}

impl From<&str> for PreparationError {
    fn from(message: &str) -> Self {
        Self::Input(message.to_owned())
    }
}

impl From<PlanError> for PreparationError {
    fn from(error: PlanError) -> Self {
        Self::Planning(Box::new(error))
    }
}

const NO_MATERIAL: &str = "Nothing left to rough.";
const OUTSIDE_ONLY_NO_CUTS: &str = "No entry from outside the stock. Turn off Outside entry only in Linking or change the machining area.";
/// Area, in mm², below which a leftover piece is a fragment that no pass
/// needs to remove.
const FRAGMENT_REMOVAL_MM2: f64 = 0.5;

impl LivePattern<'_> {
    /// Choose links with the actual cutting, entry and ramp rates.
    fn rates(&self) -> drive::Rates {
        rates(
            self.machine_rates,
            [
                self.recipe.cut_feed,
                self.recipe.entry_feed,
                self.recipe.ramp_feed,
            ],
        )
    }

    fn generate(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &mut dyn PreparedJudge,
    ) -> Result<PreparedStream, PlanError> {
        let prepared = self.prepare(ctx, judge);
        // Preserve cancellation even when an inner schedule returned a string.
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        prepared.map_err(|error| match error {
            PreparationError::Input(message) => preparation_input_error(ctx, message),
            PreparationError::Planning(error) => *error,
        })
    }

    fn prepare(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &mut dyn PreparedJudge,
    ) -> Result<PreparedStream, PreparationError> {
        let mut tail = None;
        let mut prepared =
            prepared::Schedule::new(ctx.op.clone(), self.tool.clone(), self.recipe.frame.axis);
        let mut clock = StageClock::default();
        let (schedule, omitted_floor) = clock.time(0, || self.recipe.schedule(ctx))?;
        let removable = schedule
            .iter()
            .any(|scheduled| !scheduled.section.removable.components().is_empty());
        let mut pass_count = 0;
        // Entries outside-only entry held back.
        let mut withheld = 0;
        // Depths that accepted cuts have been made at.
        let mut cut_depths: Vec<u64> = Vec::new();
        // The stock outline of the last level that cut.
        let mut cut_above = Vec::new();
        // Stock that a level left because no pass could arrive at it, with
        // that level's depth.
        let mut shadows: Vec<(f64, Vec<crate::Point>)> = Vec::new();
        let model = self.recipe.stock_model(ctx)?;
        // Commits preserve the stock's sampling grid. Use the same reserve
        // for every crossing and the final clearance plane.
        let travel_clearance =
            chipwise_camcore::link::travel_clearance(Some(judge.stock()), ctx.tolerance.total());
        let above_blank = model.blank_max[2] + self.clearance_margin.max(travel_clearance);
        let heights = drive::Heights {
            blank_top: model.blank_max[2],
            above_blank,
            rapid_floor: self.rapid_floor,
            travel_clearance,
            retract: self.heights.retract,
            feed: self.heights.feed,
            retraction: self.heights.retraction,
            outside_only: self.recipe.outside_only,
            rates: self.rates(),
            choices: Some(&self.choices),
        };
        for (index, scheduled) in schedule.into_iter().enumerate() {
            ctx.cancellation
                .check(ctx.op, Stage::Pattern)
                .map_err(|err| err.to_string())?;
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
                        .roll(ctx, judge, &mut level, cut_here, cut_below, &cut_above)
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
                prepared.travel_feed = Some(self.travel_feed);
                let driven = clock.time(4, || {
                    let frame = inputs::landing_frame(ctx, level.depth)?;
                    drive::level(
                        &level,
                        judge,
                        |judge, start| {
                            if ctx.cancellation.is_cancelled() {
                                return None;
                            }
                            let stock = judge.stock();
                            let pitch = inputs::standing_pitch(ctx, stock.sampling_error());
                            drive::outside_start(stock, &frame, start, level.tool_radius, pitch)
                        },
                        |judge, centre, reach, range| {
                            if ctx.cancellation.is_cancelled() {
                                return range[1];
                            }
                            let stock = judge.stock();
                            let pitch = inputs::standing_pitch(ctx, stock.sampling_error());
                            let lift = |[x, y]: crate::Point, depth| {
                                let at = chipwise_geom::Point2::new(x, y);
                                ctx.chart.lift(at, depth).ok().map(|lifted| lifted.point)
                            };
                            drive::clear_above(stock, lift, centre, reach, pitch, range)
                        },
                        |judge| {
                            // Unread is not outside.
                            if ctx.cancellation.is_cancelled() {
                                return None;
                            }
                            let stock = judge.stock();
                            let pitch = inputs::standing_pitch(ctx, stock.sampling_error());
                            drive::stock_footprint(stock, &frame, pitch)
                        },
                        passes,
                        entries,
                        proposed,
                        &mut tail,
                        heights,
                        pass_count,
                        &mut |judge, from, path, pass| {
                            // Once cancelled, every way is refused unread; the
                            // check after the level ends the operation.
                            if ctx.cancellation.is_cancelled() {
                                return Err(0);
                            }
                            self.recipe.check_landing(ctx, judge, &level, from, path)?;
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
                ctx.cancellation
                    .check(ctx.op, Stage::Pattern)
                    .map_err(|err| err.to_string())?;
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
                prepared.add_gaps(&self.recipe.frame, gaps.chain(uncut));
                if driven.passes > 0 {
                    cut_depths.push(level.depth.to_bits());
                    cut_above = level.section.stock_polylines.clone();
                }
                pass_count += driven.passes;
                withheld += driven.withheld;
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
            && let Some(floor) = omitted_floor
        {
            return Err(floor.refusal.into());
        }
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
            return Err(PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::NoMaterialRemaining,
                NO_MATERIAL,
            )
            .into());
        }
        if pass_count == 0 && withheld > 0 {
            return Err(PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::NoAdmissibleEntry,
                OUTSIDE_ONLY_NO_CUTS,
            )
            .into());
        }
        if pass_count == 0 {
            *self.gaps.lock().expect("prepared gap collection") =
                Some(GapReport::NoCuts(prepared.gaps));
            return Err("Native adapter did not generate a cutting pass".into());
        }
        *self.omitted_floor.lock().expect("omitted roughing floor") =
            omitted_floor.map(|floor| floor.depth);
        {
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

fn preparation_input_error(ctx: &PatternCtx<'_>, message: impl Into<String>) -> PlanError {
    PlanError::new(ctx.op, Stage::Pattern, None, PlanErrorKind::InvalidInput, message)
}

/// The rates a level's links are timed with, from the machine's top feed
/// and rapid rate and the cut, entry and ramp feeds.
fn rates((feed, rapid): (f64, f64), [cut, entry, ramp]: [f64; 3]) -> drive::Rates {
    drive::Rates {
        rapid,
        // Never slower in air than in the cut.
        travel: feed.max(cut),
        cut,
        entry,
        ramp,
    }
}

fn resolved<'a>(op: PlanOperation<'a>, key: &str) -> &'a Value {
    op.params()
        .get(key)
        .and_then(|param| param.get("value"))
        .or_else(|| op.overrides().get(key))
        .or_else(|| op.calculated().get(key))
        .unwrap_or(&Value::Null)
}
