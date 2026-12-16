//! Production bridge from live roughing inputs to the prepared connector audit.
mod drive;
mod inputs;
mod prepared;
mod region;
mod shoulder;
mod taper;

use std::sync::{Arc, Mutex};

use chipwise_cam::engine::{
    AdaptiveGap, AdaptiveGapReason, NextPlanError, NextPlanInput, NextPlanner, PlanChain,
    PlanOperation, PlannedOperation,
};
use chipwise_cam::spec::adaptive::{self, RoughingPlanner, Traversal, TraversalUse};
use chipwise_camcore::{
    link::{OrderingMode, PreparedStream, StockLinking, TransferTiming},
    pattern::{Pass, Pattern, PatternCtx, PreparedJudge},
    pipeline::{
        CollisionResponse, MoveFeeds, OpInput, PlanError, PlanErrorKind, Projection, Stage,
    },
};
use chipwise_ops_prismatic::adaptive::link_options;
use chipwise_toolpath::{OpId, ToolId};
use serde_json::Value;

use crate::section::{Level, LevelPlan, PathPoint, PostedModel};

/// Plans one chronological level in physical chart millimetres. The adapter
/// offers what it proposes to the judge.
pub trait LevelPlanner: Send + Sync {
    fn plan(&self, level: &Level) -> Result<LevelPlan, String>;

    /// Plan a return to a shelf after a deeper cut. The probe covers the
    /// entire cutter on a straight stroke. Propose complete coverage even
    /// in air; the caller owns omission and linking.
    fn plan_revisit(
        &self,
        level: &Level,
        _in_air: &dyn Fn(crate::Point, crate::Point) -> bool,
    ) -> Result<LevelPlan, String> {
        self.plan(level)
    }

    /// Plan cleanup of a thin wall against stock already cleared below it.
    fn plan_taper_wall(&self, level: &Level) -> Result<LevelPlan, String> {
        self.plan(level)
    }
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
    supports_continuous: bool,
    settings: Settings,
}

impl NativeAdapter {
    /// Native operation selection. Unmarked operations retain PolygonFlow.
    pub fn built_in(settings: Settings) -> Self {
        Self {
            planner: Box::new(crate::PolygonFlow),
            supports_continuous: true,
            settings,
        }
    }

    /// A replacement for the default generator. A custom level planner
    /// has no implicit authority to handle the experimental method.
    pub fn new(planner: impl LevelPlanner + 'static, settings: Settings) -> Self {
        Self {
            planner: Box::new(planner),
            supports_continuous: false,
            settings,
        }
    }
}

impl NextPlanner for NativeAdapter {
    fn supports_continuous_roughing(&self) -> bool {
        self.supports_continuous
    }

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
        let method = op.roughing_planner().map_err(invalid)?;
        let name = match method {
            RoughingPlanner::Wavefront => adaptive::LABEL,
            RoughingPlanner::Continuous if self.supports_continuous => adaptive::CONTINUOUS_LABEL,
            RoughingPlanner::Continuous => {
                return Err(invalid(adaptive::CONTINUOUS_UNAVAILABLE.into()));
            }
        };
        if self.settings.load_control != LoadControl::SteadyEngagement {
            return Err(invalid(format!(
                "{name} only cuts at a constant feed with steady engagement."
            )));
        }
        let tool = input.require_tool_id("Native adapter requires a resolved tool ID")?;
        // Publishing stamps the spindle speed independently of the path.
        let rpm = op
            .stamp_spindle_speed(Arc::new(|op| {
                resolved(op, "spindle_rpm")
                    .as_f64()
                    .filter(|rpm| rpm.is_finite() && *rpm > 0.0)
            }))
            .ok_or_else(|| invalid(format!("{name} requires a positive spindle speed.")))?;
        let (objective, cutting) = inputs::resolve(&input, name).map_err(invalid)?;
        input.plan_intent(tool, objective, chain, |goal| {
            let recipe = inputs::Recipe {
                goal,
                cutting,
                method,
            };
            self.generate(&input, chain, tool, rpm, recipe)
        })
    }
}

impl NativeAdapter {
    fn generate(
        &self,
        input: &NextPlanInput<'_>,
        chain: &PlanChain<'_>,
        tool: &str,
        rpm: f64,
        recipe: inputs::Recipe<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let op = input.operation;
        let invalid = |message| NextPlanError::Input {
            operation: op.id().to_owned(),
            message,
        };
        // Leave one output step for work-frame transformation and NC rounding.
        let rapid_floor =
            input.roughing_clearance().map_err(invalid)? + crate::tolerance::POSTED_TOLERANCE_MM;
        let chart = recipe.goal.frame.chart();
        let axis = recipe.goal.frame.policy();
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
        let frame = recipe.goal.frame;
        let machine = input.job().machine_model().map_err(invalid)?;
        let rapid_feed = machine.machine().max_rapid_mm_min.unwrap_or(machine_feed);
        let timing = TransferTiming::held(
            machine,
            chipwise_cam::engine::environment::setup_mount(input.resolved_setup)
                .map_err(invalid)?,
            frame.axis,
            input.job().exact_link_corners(),
        );
        let pattern = LivePattern {
            recipe: &recipe,
            planner: self.planner.as_ref(),
            tool: ToolId(tool.into()),
            clearance_margin,
            rapid_floor,
            heights: input.authored_heights().map_err(invalid)?,
            timing: &timing,
            rapid_feed,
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
            depth: recipe.goal.params.floor,
            feeds: MoveFeeds {
                cut: recipe.cutting.cut_feed,
                lead: recipe.cutting.cut_feed,
                plunge: recipe.cutting.entry_feed,
                ramp: recipe.cutting.ramp_feed,
                link: recipe.cutting.cut_feed,
                retract: recipe.cutting.cut_feed,
                rapid: None,
            },
            clearance_margin,
            parameters: Default::default(),
        };
        let result = chain(&operation, options);
        let gaps = pattern.gaps.into_inner().expect("prepared gap collection");
        let omitted_floor = pattern
            .omitted_floor
            .into_inner()
            .expect("omitted roughing floor");
        // The links were chosen with the feeds' values. The plan stands while
        // every arrival, tried in the order the feeds as they are give, comes
        // out on the way it did.
        let choices = pattern.choices.into_inner().expect("arrival choices");
        // Failed trials can become admissible after a feed edit. Their
        // arrival choices stay in the reuse decision. Geometry in Continuous
        // and order in Compare also depend on the actual elapsed times.
        let compared_at = (recipe.method == RoughingPlanner::Continuous
            || recipe.goal.traversal == Traversal::Compare)
            .then_some([
                recipe.cutting.cut_feed,
                recipe.cutting.entry_feed,
                recipe.cutting.ramp_feed,
            ]);
        op.ask(Arc::new(move |op| {
            inputs::feeds(op, machine_feed).is_ok_and(|feeds| {
                let now = rates(&timing, frame, machine_feed, feeds);
                compared_at.is_none_or(|original| feeds == original)
                    && choices.iter().all(|choice| choice.holds(now))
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
                if recipe.goal.vise_limited() {
                    planned = planned.with_roughing_vise_limit();
                }
                match gaps {
                    Some(GapReport::Generated { gaps, used, floor_note }) => {
                        if let Some(note) = floor_note {
                            planned = planned.with_execution_note(note);
                        }
                        if recipe.goal.traversal != Traversal::LevelFirst {
                            planned = planned.with_roughing_order(used);
                        }
                        planned.with_adaptive_gaps(gaps)
                    }
                    _ => planned,
                }
            }),
        }
    }
}

enum GapReport {
    Generated {
        gaps: Vec<AdaptiveGap>,
        used: TraversalUse,
        floor_note: Option<String>,
    },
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
    timing: &'a TransferTiming,
    /// Nominal rapid rate for the opt-in traversal comparison.
    rapid_feed: f64,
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
            "Native roughing requires the prepared connector audit.",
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

impl PreparationError {
    fn into_plan_error(self, ctx: &PatternCtx<'_>) -> PlanError {
        match self {
            Self::Input(message) => preparation_input_error(ctx, message),
            Self::Planning(error) => *error,
        }
    }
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

#[derive(Clone, Default)]
struct CutProgress {
    tail: Option<PathPoint>,
    passes: usize,
    withheld: usize,
    cut_depths: Vec<u64>,
    cut_above: Vec<Vec<crate::Point>>,
    /// Stock below which an earlier pass could not arrive.
    shadows: Vec<(f64, Vec<crate::Point>)>,
}

/// Only a successful trial changes the accepted prefix. Tapers can also
/// propose a smaller core. A shoulder always keeps both complete floors.
enum Trial {
    Taper(Box<taper::TrialSlab>),
    Shoulder(shoulder::Trial),
}

impl Trial {
    fn bounds(&self) -> chipwise_geom::Aabb2 {
        match self {
            Self::Taper(t) => t.bounds,
            Self::Shoulder(t) => t.bounds,
        }
    }

    fn intermediate(&self, usual: &[inputs::Scheduled]) -> Option<Self> {
        match self {
            Self::Taper(t) => t.intermediate(usual).map(|s| Self::Taper(Box::new(s))),
            Self::Shoulder(_) => None,
        }
    }

    fn description(&self) -> &'static str {
        match self {
            Self::Taper(_) => "taper",
            Self::Shoulder(_) => "shoulder",
        }
    }

    fn direct(self, usual: &[inputs::Scheduled]) -> Vec<Self> {
        let Self::Taper(t) = self else {
            return vec![self];
        };
        // A disconnected base still needs the other work at its normal depth.
        let base = usual.last().expect("taper slab has a base");
        let deepest = t.scoped_at(usual, t.walls.len().saturating_sub(1));
        let scoped = (t.walls.len() > 3).then(|| t.intermediate(usual)).flatten();
        (base.section.centre_domain.components().len() == 1)
            .then_some(Self::Taper(t))
            .into_iter()
            .chain(
                deepest
                    .into_iter()
                    .chain(scoped)
                    .map(|s| Self::Taper(Box::new(s))),
            )
            .collect()
    }
}

enum LevelAdmission<'a> {
    Standard,
    Shoulder {
        revisit: bool,
    },
    Core {
        target: &'a chipwise_geom::Region2,
        scoped: bool,
        observe: bool,
    },
    Wall {
        target: &'a chipwise_geom::Region2,
        observe: bool,
    },
    Continuation(chipwise_geom::Aabb2),
}

impl<'a> LevelAdmission<'a> {
    fn observe(&self) -> bool {
        matches!(
            self,
            Self::Core { observe: true, .. } | Self::Wall { observe: true, .. }
        )
    }

    fn target(&self) -> Option<&'a chipwise_geom::Region2> {
        match self {
            Self::Core { target, .. } | Self::Wall { target, .. } => Some(target),
            Self::Standard | Self::Shoulder { .. } | Self::Continuation(_) => None,
        }
    }
}

struct StagedTrial {
    branch: prepared::Schedule,
    progress: CutProgress,
    material: taper::CoverageObservation,
}

/// Only the branch that the judge actually kept contributes to the order
/// readout. A withdrawn trial leaves the standard group to be planned.
enum KeptOrder {
    LevelFirst,
    DepthFirst,
}

impl LivePattern<'_> {
    /// Choose links with the actual cutting, entry and ramp rates.
    fn rates(&self) -> drive::Rates<'_> {
        rates(
            self.timing,
            self.recipe.goal.frame,
            self.travel_feed,
            [
                self.recipe.cutting.cut_feed,
                self.recipe.cutting.entry_feed,
                self.recipe.cutting.ramp_feed,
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
        prepared.map_err(|error| error.into_plan_error(ctx))
    }

    fn prepare(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &mut dyn PreparedJudge,
    ) -> Result<PreparedStream, PreparationError> {
        let mut progress = CutProgress::default();
        let mut prepared = prepared::Schedule::new(
            ctx.op.clone(),
            self.tool.clone(),
            self.recipe.goal.frame.axis,
        );
        prepared.travel_feed = Some(self.travel_feed);
        let mut clock = StageClock::default();
        let mut stops = self.recipe.floor_stops();
        let inputs::Schedule {
            levels: schedule,
            mut shoulders,
            omitted_floor,
        } = clock.time(0, || self.recipe.schedule(ctx, &stops))?;
        // The stock may already have been faced. The top of the cut
        // schedule is a useful crossing plane even without a picked shelf.
        if let Some(top) = schedule
            .iter()
            .map(|item| item.level.top)
            .max_by(f64::total_cmp)
        {
            stops.retain(|&z| z < top);
            stops.push(top);
            stops.sort_by(f64::total_cmp);
        }
        let removable = schedule
            .iter()
            .any(|scheduled| !scheduled.section.removable.components().is_empty());
        let model = self.recipe.stock_model(ctx)?;
        // Commits preserve the stock's sampling grid. Use the same reserve
        // for every crossing and the final clearance plane.
        let travel_clearance =
            chipwise_camcore::link::travel_clearance(Some(judge.stock()), ctx.tolerance.total());
        let above_blank = model.blank_max[2] + self.clearance_margin.max(travel_clearance);
        let heights = drive::Heights {
            stops: &stops,
            blank_top: model.blank_max[2],
            above_blank,
            rapid_floor: self.rapid_floor,
            travel_clearance,
            retract: self.heights.retract,
            feed: self.heights.feed,
            retraction: self.heights.retraction,
            outside_only: self.recipe.goal.outside_only,
            ramp_angle: self.recipe.goal.ramp_angle,
            rates: self.rates(),
            // Continuous binds the exact rates. Retaining every rejected
            // alternative to replay arrival order on a changed rate buys no reuse.
            choices: (self.recipe.method == RoughingPlanner::Wavefront).then_some(&self.choices),
        };
        let mut index = 0;
        let mut extra_levels = 0;
        let mut used = TraversalUse::default();
        while index < schedule.len() {
            let first = index + extra_levels;
            let mut end = index;
            let trial = if let Some(shoulder) = shoulders.remove(&index) {
                end += shoulder.original_len - 1;
                extra_levels += shoulder.levels.len().saturating_sub(shoulder.original_len);
                Some(Trial::Shoulder(shoulder))
            } else if let Some(base) = taper::base_after(&schedule, index)
                && !heights.outside_only
                && self.recipe.goal.traversal != Traversal::LevelFirst
            {
                end = base;
                clock
                    .time(0, || {
                        taper::candidate(
                            &schedule[end],
                            &schedule[index..end],
                            ctx.cutter.profile().max_radius(),
                            ctx.tolerance.total(),
                        )
                    })
                    .map(|slab| Trial::Taper(Box::new(slab)))
            } else {
                None
            };
            let accepted = if let Some(trial) = trial {
                let prepare = if self.recipe.goal.traversal == Traversal::Compare {
                    Self::prepare_compare
                } else {
                    Self::prepare_direct
                };
                let kept = prepare(
                    self,
                    ctx,
                    judge,
                    first,
                    &schedule[index..=end],
                    trial,
                    heights,
                    model,
                    &mut prepared,
                    &mut progress,
                    &mut clock,
                )?;
                match kept {
                    Some(KeptOrder::DepthFirst) => used.depth_first += 1,
                    Some(KeptOrder::LevelFirst) | None => used.level_first += 1,
                }
                kept.is_some()
            } else {
                false
            };
            if !accepted {
                for (index, scheduled) in (first..).zip(&schedule[index..=end]) {
                    self.prepare_level(
                        ctx,
                        judge,
                        index,
                        scheduled,
                        heights,
                        model,
                        &mut prepared,
                        &mut progress,
                        &mut clock,
                        LevelAdmission::Standard,
                    )?;
                }
            }
            index = end + 1;
        }
        let CutProgress {
            tail,
            passes: pass_count,
            withheld,
            ..
        } = progress;
        // Stock left only in fragments too small to be worth a cut, or only
        // where this tool cannot go, is nothing left to rough, not a
        // planning failure. Stock in regions narrower than the planner's
        // minimum clearing width is not: the tool fits there, and the
        // refusal reports it. Nor is stock the tool cannot reach inside a
        // picked area: that area is what the operation was asked to cut.
        let picked = self.recipe.goal.clearing_region().is_some();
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
                    .offer(
                        judge,
                        tail,
                        &path,
                        0,
                        pass_count,
                        &self.recipe.goal.frame,
                        model,
                    )
                    .map_err(|_| "Prepared terminal retract has no clear axial column")?;
            }
        }
        clock.report(&ctx.op.0);
        let floor_note = self
            .recipe
            .floor_clearance_note(&prepared.stream, ctx.cutter.profile().max_radius());
        *self.gaps.lock().expect("prepared gap collection") = Some(GapReport::Generated {
            gaps: prepared.gaps,
            used,
            floor_note,
        });
        Ok(prepared.stream)
    }

    fn axial_limit(&self, ctx: &PatternCtx<'_>) -> prepared::AxialLimit {
        prepared::AxialLimit {
            stepdown: self.recipe.goal.params.stepdown,
            radius: ctx.cutter.profile().max_radius(),
            flute: ctx.cutter.flute_length(),
            tolerance: ctx.tolerance.total(),
        }
    }

    /// Compare both orders from the same accepted prefix, retaining their
    /// original offers. Neither stock reads nor arrival choices are erased
    /// by a withdrawn trial because they also control reuse of the decision.
    #[allow(clippy::too_many_arguments)]
    fn prepare_compare(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &mut dyn PreparedJudge,
        first: usize,
        usual: &[inputs::Scheduled],
        trial: Trial,
        heights: drive::Heights<'_>,
        model: PostedModel,
        prepared: &mut prepared::Schedule,
        progress: &mut CutProgress,
        clock: &mut StageClock,
    ) -> Result<Option<KeptOrder>, PreparationError> {
        let base = usual
            .iter()
            .min_by(|a, b| a.level.depth.total_cmp(&b.level.depth))
            .expect("trial has a base");
        let timing = std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some();
        let radius = ctx.cutter.profile().max_radius();
        let reserve = radius + ctx.tolerance.total() + judge.stock().sampling_error();
        let kind = trial.description();
        let bounds = trial.bounds().expanded(reserve);
        let observation_level = chipwise_ops_prismatic::adaptive::RoughingLevel {
            // Both orders can touch stock above the programmed slab
            // during entry. Compare those columns up to the blank top.
            top: heights.blank_top,
            depth: base.level.depth,
        };
        let mut try_stage = |judge: &mut dyn PreparedJudge, trial: &Trial| {
            self.stage_trial(
                ctx,
                judge,
                first,
                usual,
                trial,
                heights,
                model,
                prepared,
                progress,
                clock,
                bounds,
                observation_level,
            )
        };
        let intermediate = trial.intermediate(usual);
        let mut staged = try_stage(judge, &trial)?;
        let tried_intermediate = staged.is_none();
        if staged.is_none()
            && let Some(intermediate) = &intermediate
        {
            staged = try_stage(judge, intermediate)?;
        }
        if staged.is_none() {
            if timing {
                eprintln!(
                    "adaptive {kind} slab {first} depth {:.3}: fallback",
                    base.level.depth
                );
            }
            return Ok(None);
        }

        let mut canonical = prepared.branch(None);
        let mut original = progress.clone();
        let mut reference = None;
        judge.try_group(&mut |judge| {
            for (offset, scheduled) in usual.iter().enumerate() {
                self.prepare_level(
                    ctx,
                    judge,
                    first + offset,
                    scheduled,
                    heights,
                    model,
                    &mut canonical,
                    &mut original,
                    clock,
                    LevelAdmission::Standard,
                )
                .map_err(|error| error.into_plan_error(ctx))?;
            }
            reference =
                self.recipe
                    .taper_observations(ctx, judge.stock(), bounds, observation_level);
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            Ok(false)
        })?;
        let seconds = |branch: &prepared::Schedule, tail| {
            branch.seconds(self.rapid_feed)
                + drive::retract(tail, heights)
                    .map_or(0.0, |path| heights.rates.path_seconds(tail, &path))
        };
        let usual_time = seconds(&canonical, original.tail);
        let qualifies = |staged: &StagedTrial| {
            let trial_time = seconds(&staged.branch, staged.progress.tail);
            let same_outside = staged.branch.same_removal_outside(
                &canonical,
                &self.recipe.goal.frame,
                bounds,
                reserve,
            );
            let alike = trial_time < usual_time
                && same_outside
                && reference.as_ref().is_some_and(|standard| {
                    staged
                        .material
                        .no_worse_than(standard, ctx.tolerance.total())
                });
            if timing {
                eprintln!(
                    "adaptive {kind} slab {first} depth {:.3}: deep {:.3} s, standard {:.3} s, {}",
                    base.level.depth,
                    trial_time,
                    usual_time,
                    if alike { "qualified" } else { "fallback" },
                );
                if !same_outside {
                    eprintln!(
                        "adaptive {kind} stock comparison: removing sweeps differ outside the crop"
                    );
                }
            }
            alike
        };
        let mut qualified = staged.filter(&qualifies);
        if qualified.is_none()
            && !tried_intermediate
            && let Some(intermediate) = &intermediate
        {
            qualified = self
                .stage_trial(
                    ctx,
                    judge,
                    first,
                    usual,
                    intermediate,
                    heights,
                    model,
                    prepared,
                    progress,
                    clock,
                    bounds,
                    observation_level,
                )?
                .filter(&qualifies);
        }

        let (desired, next, depth_first) = match qualified {
            Some(staged) => (staged.branch, staged.progress, true),
            None => (canonical, original, false),
        };
        let kept = judge.try_group(&mut |judge| {
            let repeated = desired.repeat_offers(judge);
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            Ok(repeated)
        })?;
        if kept {
            if timing && depth_first {
                eprintln!(
                    "adaptive {kind} slab {first} depth {:.3}: accepted depth-first",
                    base.level.depth
                );
            }
            prepared.take_branch(desired);
            *progress = next;
        }
        Ok(kept.then_some(if depth_first {
            KeptOrder::DepthFirst
        } else {
            KeptOrder::LevelFirst
        }))
    }

    /// Keep the accepted chronological prefix directly, without constructing
    /// another stream or replaying accepted offers.
    #[allow(clippy::too_many_arguments)]
    fn prepare_direct(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &mut dyn PreparedJudge,
        first: usize,
        usual: &[inputs::Scheduled],
        full: Trial,
        heights: drive::Heights<'_>,
        model: PostedModel,
        prepared: &mut prepared::Schedule,
        progress: &mut CutProgress,
        clock: &mut StageClock,
    ) -> Result<Option<KeptOrder>, PreparationError> {
        let base = usual
            .iter()
            .min_by(|a, b| a.level.depth.total_cmp(&b.level.depth))
            .expect("trial has a base");
        let timing = std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some();
        let radius = ctx.cutter.profile().max_radius();
        let reserve = radius + ctx.tolerance.total() + judge.stock().sampling_error();
        let kind = full.description();
        let bounds = full.bounds().expanded(reserve);
        for trial in full.direct(usual) {
            let mut branch =
                prepared.branch(matches!(trial, Trial::Taper(_)).then(|| self.axial_limit(ctx)));
            let mut candidate = progress.clone();
            let kept = judge.try_group(&mut |judge| {
                let planned = self.plan_trial(
                    ctx,
                    judge,
                    first,
                    usual,
                    &trial,
                    heights,
                    model,
                    &mut branch,
                    &mut candidate,
                    clock,
                    bounds,
                    Some(reserve),
                );
                ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                if !matches!(planned, Ok(true)) {
                    if timing {
                        match planned {
                            Err(error) => eprintln!(
                                "adaptive {kind} direct slab {first}: {}",
                                error.into_plan_error(ctx)
                            ),
                            Ok(_) => eprintln!(
                                "adaptive {kind} direct slab {first}: refused order at {:.3}",
                                base.level.depth
                            ),
                        }
                    }
                    return Ok(false);
                }
                if let Some(path) = drive::retract(candidate.tail, heights) {
                    if branch
                        .offer(
                            judge,
                            candidate.tail,
                            &path,
                            0,
                            candidate.passes,
                            &self.recipe.goal.frame,
                            model,
                        )
                        .is_err()
                    {
                        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                        return Ok(false);
                    }
                    candidate.tail = path.last().copied();
                }
                ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                Ok(true)
            })?;
            if kept {
                if timing {
                    eprintln!(
                        "adaptive {kind} slab {first} depth {:.3}: accepted depth-first",
                        base.level.depth
                    );
                }
                prepared.take_branch(branch);
                *progress = candidate;
                return Ok(Some(KeptOrder::DepthFirst));
            }
        }
        if timing {
            eprintln!(
                "adaptive {kind} direct slab {first} depth {:.3}: fallback",
                base.level.depth
            );
        }
        Ok(None)
    }

    #[allow(clippy::too_many_arguments)]
    fn plan_trial(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &mut dyn PreparedJudge,
        first: usize,
        usual: &[inputs::Scheduled],
        trial: &Trial,
        heights: drive::Heights<'_>,
        model: PostedModel,
        branch: &mut prepared::Schedule,
        candidate: &mut CutProgress,
        clock: &mut StageClock,
        bounds: chipwise_geom::Aabb2,
        direct_reserve: Option<f64>,
    ) -> Result<bool, PreparationError> {
        let trial = match trial {
            Trial::Shoulder(shelf) => {
                for (offset, scheduled) in shelf.levels.iter().enumerate() {
                    // Ordinary top-down cuts and the original shelf follow
                    // the standard rules. Only the shared descent crosses
                    // an uncut shelf and needs the additional axial proof.
                    let mut descent = (offset == shelf.crossing)
                        .then(|| branch.branch(Some(self.axial_limit(ctx))));
                    let accepted = self.prepare_level(
                        ctx,
                        judge,
                        first + offset,
                        scheduled,
                        heights,
                        model,
                        descent.as_mut().unwrap_or(branch),
                        candidate,
                        clock,
                        LevelAdmission::Shoulder {
                            revisit: offset == shelf.crossing + 1,
                        },
                    )?;
                    if !accepted {
                        return Ok(false);
                    }
                    if let Some(descent) = descent {
                        branch.take_branch(descent);
                    }
                }
                if self.recipe.method == RoughingPlanner::Continuous && direct_reserve.is_some() {
                    // Compare already checks the result against ordinary
                    // levels. A direct return needs proof that the new
                    // footprint did not discard a strip at the shelf.
                    let shelf = &shelf.levels[shelf.crossing + 1];
                    let mut budget = taper::COVERAGE_BOX_BUDGET;
                    if !taper::target_clear(
                        ctx,
                        judge.stock(),
                        &shelf.section.removable,
                        shelf.level.depth,
                        heights.blank_top,
                        &mut budget,
                    )? {
                        return Ok(false);
                    }
                }
                return Ok(branch.removal_confined(
                    &self.recipe.goal.frame,
                    bounds,
                    ctx.cutter.profile().max_radius()
                        + ctx.tolerance.total()
                        + judge.stock().sampling_error(),
                ));
            }
            Trial::Taper(t) => t,
        };
        let core = trial
            .core
            .as_ref()
            .unwrap_or_else(|| usual.last().expect("taper slab has a base"));
        if !self.prepare_level(
            ctx,
            judge,
            first,
            core,
            heights,
            model,
            branch,
            candidate,
            clock,
            LevelAdmission::Core {
                target: &trial.floor_target,
                scoped: trial.core.is_some(),
                observe: direct_reserve.is_none(),
            },
        )? {
            return Ok(false);
        }
        let mut cut_above = candidate.cut_above.clone();
        if direct_reserve.is_some() && trial.first_remaining < usual.len() {
            // The preceding ordinary section can see suspended stock
            // outside the local core. Retain its full read enclosure when
            // generating the unchanged lower levels on the live stock.
            cut_above.extend(inputs::polylines(
                &usual[trial.first_remaining - 1].section.stock,
            )?);
        }
        for (offset, wall) in trial.walls.iter().enumerate() {
            if !self.prepare_level(
                ctx,
                judge,
                first + offset + 1,
                wall,
                heights,
                model,
                branch,
                candidate,
                clock,
                LevelAdmission::Wall {
                    target: &wall.section.removable,
                    observe: direct_reserve.is_none(),
                },
            )? {
                return Ok(false);
            }
        }
        if let Some(reserve) = direct_reserve {
            if !branch.removal_confined(&self.recipe.goal.frame, bounds, reserve) {
                return Ok(false);
            }
            // Certify the reordered interval. The original lower levels
            // still cut their own targets in order on the resulting stock.
            let targets = std::iter::once((core.level.depth, &trial.floor_target)).chain(
                trial
                    .walls
                    .iter()
                    .map(|wall| (wall.level.depth, &wall.section.removable)),
            );
            let mut budget = taper::COVERAGE_BOX_BUDGET;
            for (depth, target) in targets {
                if !clock.time(2, || {
                    taper::target_clear(
                        ctx,
                        judge.stock(),
                        target,
                        depth,
                        heights.blank_top,
                        &mut budget,
                    )
                })? {
                    if std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() {
                        eprintln!(
                            "adaptive taper direct slab {first}: unresolved target at {depth:.3}"
                        );
                    }
                    return Ok(false);
                }
            }
        }
        candidate.cut_above = cut_above;
        for (offset, scheduled) in usual.iter().enumerate().skip(trial.first_remaining) {
            if !self.prepare_level(
                ctx,
                judge,
                first + offset,
                scheduled,
                heights,
                model,
                branch,
                candidate,
                clock,
                LevelAdmission::Continuation(bounds),
            )? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    #[allow(clippy::too_many_arguments)]
    fn stage_trial(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &mut dyn PreparedJudge,
        first: usize,
        usual: &[inputs::Scheduled],
        trial: &Trial,
        heights: drive::Heights<'_>,
        model: PostedModel,
        prepared: &prepared::Schedule,
        progress: &CutProgress,
        clock: &mut StageClock,
        bounds: chipwise_geom::Aabb2,
        observation_level: chipwise_ops_prismatic::adaptive::RoughingLevel,
    ) -> Result<Option<StagedTrial>, PlanError> {
        let timing = std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some();
        let mut branch =
            prepared.branch(matches!(trial, Trial::Taper(_)).then(|| self.axial_limit(ctx)));
        let mut candidate = progress.clone();
        let mut material = None;
        judge.try_group(&mut |judge| {
            let result = (|| -> Result<bool, PreparationError> {
                self.plan_trial(
                    ctx,
                    judge,
                    first,
                    usual,
                    trial,
                    heights,
                    model,
                    &mut branch,
                    &mut candidate,
                    clock,
                    bounds,
                    None,
                )
            })();
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            if matches!(result, Ok(true)) {
                // Check the actual next retract before the speculative
                // path can be used, including at the end of an operation.
                let mut exit_clear = true;
                if let Some(path) = drive::retract(candidate.tail, heights) {
                    exit_clear = false;
                    let mut exit = branch.branch(None);
                    judge.try_group(&mut |judge| {
                        exit_clear = exit
                            .offer(
                                judge,
                                candidate.tail,
                                &path,
                                0,
                                candidate.passes,
                                &self.recipe.goal.frame,
                                model,
                            )
                            .is_ok();
                        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                        Ok(false)
                    })?;
                }
                if exit_clear {
                    material = self.recipe.taper_observations(
                        ctx,
                        judge.stock(),
                        bounds,
                        observation_level,
                    );
                } else if timing {
                    eprintln!("adaptive taper stock comparison: candidate exit refused");
                }
            }
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            Ok(false)
        })?;
        Ok(material.map(|material| StagedTrial {
            branch,
            progress: candidate,
            material,
        }))
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_level(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &mut dyn PreparedJudge,
        index: usize,
        scheduled: &inputs::Scheduled,
        heights: drive::Heights<'_>,
        model: PostedModel,
        prepared: &mut prepared::Schedule,
        progress: &mut CutProgress,
        clock: &mut StageClock,
        admission: LevelAdmission<'_>,
    ) -> Result<bool, PreparationError> {
        ctx.cancellation
            .check(ctx.op, Stage::Pattern)
            .map_err(|err| err.to_string())?;
        let coverage = admission.target();
        let axial_scope = match admission {
            LevelAdmission::Continuation(bounds) => Some(bounds),
            _ => None,
        };
        let wavefront = self.recipe.method == RoughingPlanner::Wavefront;
        let revisit = matches!(admission, LevelAdmission::Shoulder { revisit: true });
        let wall = matches!(admission, LevelAdmission::Wall { .. });
        let local_core = matches!(admission, LevelAdmission::Core { scoped: true, .. });
        let restricted = wall || local_core;
        let mut level = clock.time(1, || self.recipe.level(ctx, index, scheduled))?;
        // The judge carries the one stock model: the incoming stock
        // after every accepted move.
        let cut_here = progress.cut_depths.contains(&level.depth.to_bits());
        let cut_below = progress
            .cut_depths
            .iter()
            .any(|&depth| f64::from_bits(depth) < level.depth);
        // A rest level with nothing to remove plans no pass whatever
        // stock stands, so it is not rolled against the live stock.
        if let Some(target) = coverage.filter(|_| restricted) {
            if target.components().is_empty() {
                return Ok(false);
            }
            clock.time(1, || self.recipe.taper_wall(ctx, judge, &mut level, target))?;
        } else if !(self.recipe.goal.rest && level.section.removable_polylines.is_empty()) {
            clock.time(1, || {
                self.recipe.roll(
                    ctx,
                    judge,
                    &mut level,
                    cut_here,
                    // Wavefront's shoulder return proposes full rows and
                    // proves any omitted prefix is air. Continuous instead
                    // regenerates on the post-descent footprint.
                    cut_below && !(wavefront && revisit),
                    &progress.cut_above,
                )
            })?;
        }
        // Diagnostic: write each level's section for inspection.
        if let Some(dir) = std::env::var_os("CHIPWISE_CAM_LEVEL_DUMP") {
            let name = format!("{}.{index}.json", ctx.op.0);
            if let Ok(json) = serde_json::to_vec(&level) {
                let _ = std::fs::write(std::path::Path::new(&dir).join(name), json);
            }
        }
        let shadow: Vec<_> = progress
            .shadows
            .iter()
            .filter(|(depth, _)| level.depth < *depth)
            .map(|(_, ring)| ring.clone())
            .collect();
        if !shadow.is_empty() {
            level.section =
                crate::polygon_flow::shadowed(&level.section, &shadow, level.tool_radius);
        }
        // From the deeper cuts, the stock inside the programmed wall band
        // was cleared below the tip plane. Try the contour while this
        // stronger clearance is still the relevant evidence.
        // The independent contour generator has no Continuous engagement
        // evidence. In that mode the kernel owns the entire wall target.
        let mut contour_passes = if wavefront && wall {
            let passes = self.finish_wall(
                ctx, judge, index, &level, heights, model, prepared, progress, clock, 0, true,
            )?;
            if passes > 0 {
                self.recipe.taper_wall(
                    ctx,
                    judge,
                    &mut level,
                    coverage.expect("taper wall target"),
                )?;
            }
            passes
        } else {
            0
        };
        let plan = clock.time(3, || {
            if !wavefront {
                let rates = self.rates();
                crate::polygon_flow::continuous(
                    &level,
                    wall,
                    &|| ctx.cancellation.is_cancelled(),
                    &|points, link| rates.level_seconds(level.depth, points, link),
                )
                .map(Some)
            } else if revisit {
                shoulder::return_plan(ctx, judge.stock(), &self.recipe, &level, self.planner)
            } else if wall {
                self.planner.plan_taper_wall(&level).map(Some)
            } else {
                self.planner.plan(&level).map(Some)
            }
        })?;
        let Some(plan) = plan else {
            return Ok(false);
        };
        let LevelPlan {
            passes,
            entries,
            proposed,
            wall_domain,
            gaps,
        } = plan;
        let gaps = gaps.into_iter().filter(|gap| {
            // Refinement limits the centre domain to the selected pocket.
            // Material outside that scope belongs to the base levels.
            !scheduled.source.refinement() || gap.reason != AdaptiveGapReason::OutsideToolReach
        });
        let driven = clock.time(4, || {
            self.drive_level(
                ctx,
                judge,
                index,
                &level,
                passes,
                entries,
                proposed,
                heights,
                model,
                prepared,
                &mut progress.tail,
                progress.passes + contour_passes,
                wall,
                false,
                axial_scope,
                wall_domain.as_deref(),
            )
        })?;
        if matches!(admission, LevelAdmission::Shoulder { .. })
            && (!driven.missed.is_empty() || driven.withheld > 0)
        {
            return Ok(false);
        }
        if wavefront && (wall || local_core) && contour_passes == 0 && driven.passes > 0 {
            contour_passes = self.finish_wall(
                ctx,
                judge,
                index,
                &level,
                heights,
                model,
                prepared,
                progress,
                clock,
                driven.passes,
                wall,
            )?;
        }
        {
            ctx.cancellation
                .check(ctx.op, Stage::Pattern)
                .map_err(|err| err.to_string())?;
            // Diagnostic: how much of the level's material the real
            // stock still holds after its accepted cuts.
            if std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() && driven.passes > 0 {
                let standing = self.recipe.standing(ctx, judge, &level, true)?;
                let left =
                    crate::polygon_flow::standing(&level.section.removable_polylines, &standing);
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
            if matches!(admission, LevelAdmission::Continuation(_)) && !uncut.is_empty() {
                if std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() {
                    eprintln!(
                        "adaptive taper continuation {index} depth {:.3}: uncertified arrival",
                        level.depth
                    );
                }
                return Ok(false);
            }
            if let Some(target) = coverage {
                let covered = uncut.is_empty()
                    && (!admission.observe()
                        || self
                            .recipe
                            .taper_coverage(ctx, judge, level.depth, target)?);
                if !covered {
                    if std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() {
                        eprintln!(
                            "adaptive taper level {index} depth {:.3}: {}",
                            level.depth,
                            if uncut.is_empty() {
                                "standing target stock"
                            } else {
                                "uncertified arrival"
                            },
                        );
                    }
                    return Ok(false);
                }
            }
            // The levels below cannot arrive through it either.
            progress.shadows.extend(
                uncut
                    .iter()
                    .flat_map(|gap| gap.rings.iter().map(|ring| (level.depth, ring.clone()))),
            );
            prepared.add_gaps(&self.recipe.goal.frame, gaps.chain(uncut));
            if driven.passes + contour_passes > 0 {
                progress.cut_depths.push(level.depth.to_bits());
                progress.cut_above = level.section.stock_polylines.clone();
            }
            progress.passes += driven.passes + contour_passes;
            progress.withheld += driven.withheld;
        }
        Ok(true)
    }

    /// Thin wall stock can be cleared by a pass along the legal centre
    /// boundary before falling back to a guided fill. It is an
    /// optional cut. Keep only sectors whose load and arrivals passed the
    /// chronological audit. The guide and final comparison still decide
    /// whether the wall's original target is covered.
    #[allow(clippy::too_many_arguments)]
    fn finish_wall(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &mut dyn PreparedJudge,
        index: usize,
        level: &Level,
        heights: drive::Heights<'_>,
        model: PostedModel,
        prepared: &mut prepared::Schedule,
        progress: &mut CutProgress,
        clock: &mut StageClock,
        prefix: usize,
        ascending: bool,
    ) -> Result<usize, PlanError> {
        let pitch = inputs::standing_pitch(ctx, judge.stock().sampling_error());
        let passes = taper::wall_contours(level, progress.tail, pitch);
        if passes.is_empty() {
            return Ok(0);
        }
        let mut passes = Some(passes);
        let mut contour = prepared.branch(Some(prepared::AxialLimit {
            stepdown: self.recipe.goal.params.stepdown,
            radius: level.tool_radius,
            flute: ctx.cutter.flute_length(),
            tolerance: ctx.tolerance.total(),
        }));
        let mut tail = progress.tail;
        let mut count = 0;
        let mut incomplete = false;
        let kept = judge.try_group(&mut |judge| {
            let result = clock.time(4, || {
                self.drive_level(
                    ctx,
                    judge,
                    index,
                    level,
                    passes.take().expect("one contour trial"),
                    Vec::new(),
                    Vec::new(),
                    heights,
                    model,
                    &mut contour,
                    &mut tail,
                    progress.passes + prefix,
                    ascending,
                    true,
                    None,
                    None,
                )
            });
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            if let Ok(driven) = result
                && driven.passes > 0
            {
                count = driven.passes;
                incomplete = !driven.missed.is_empty();
                return Ok(true);
            }
            Ok(false)
        })?;
        if std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() {
            eprintln!(
                "adaptive taper wall contour {index} depth {:.3}: {}",
                level.depth,
                if !kept {
                    "refused"
                } else if incomplete {
                    "partially accepted"
                } else {
                    "accepted"
                },
            );
        }
        if kept {
            prepared.take_branch(contour);
            progress.tail = tail;
            return Ok(count);
        }
        Ok(0)
    }

    #[allow(clippy::too_many_arguments)]
    fn drive_level(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &mut dyn PreparedJudge,
        index: usize,
        level: &Level,
        passes: Vec<impl Into<crate::section::LevelPass>>,
        entries: Vec<crate::section::HelixEntry>,
        proposed: Vec<Option<Vec<crate::Point>>>,
        heights: drive::Heights<'_>,
        model: PostedModel,
        prepared: &mut prepared::Schedule,
        tail: &mut Option<PathPoint>,
        first_pass: usize,
        wall: bool,
        finish: bool,
        axial_scope: Option<chipwise_geom::Aabb2>,
        wall_domain: Option<&[Vec<crate::Point>]>,
    ) -> Result<drive::Driven, String> {
        let frame = inputs::landing_frame(ctx, level.depth)?;
        drive::level(
            self.recipe.method,
            level,
            judge,
            || ctx.cancellation.is_cancelled(),
            |judge, from, to| {
                let turn = chipwise_stockview::Region::FlatCutterSweep {
                    from,
                    to,
                    axis: self.recipe.goal.frame.axis,
                    radius: level.tool_radius,
                    flute: model.flute_length_mm,
                };
                !ctx.cancellation.is_cancelled()
                    && judge.stock().proves_clear(&turn, ctx.tolerance.total())
            },
            |judge, start| {
                if wall || finish || ctx.cancellation.is_cancelled() {
                    return None;
                }
                let stock = judge.stock();
                let pitch = inputs::standing_pitch(ctx, stock.sampling_error());
                drive::outside_start(stock, &frame, start, level.tool_radius, pitch)
            },
            |judge, start| {
                if !wall || ctx.cancellation.is_cancelled() {
                    return None;
                }
                let stock = judge.stock();
                let pitch = inputs::standing_pitch(ctx, stock.sampling_error());
                drive::side_lead(
                    stock,
                    &frame,
                    start,
                    level,
                    pitch,
                    heights.blank_top,
                    self.recipe.goal.params.stepdown.min(model.flute_length_mm),
                    || ctx.cancellation.is_cancelled(),
                )
            },
            |judge, from, to| {
                let Some(domain) = wall_domain else {
                    return false;
                };
                let abandoned = || ctx.cancellation.is_cancelled();
                if abandoned() || !drive::wall_chord_in_domain(domain, from, to) {
                    return false;
                }
                let stock = judge.stock();
                let max_axial = self.recipe.goal.params.stepdown.min(model.flute_length_mm);
                // Both sides of the same sweep are eligible. The prepared
                // offer also checks axial load and audits the posted move.
                drive::wall_band_clear(stock, &frame, from, to, level, max_axial, &abandoned)
                    || drive::wall_band_clear(stock, &frame, to, from, level, max_axial, &abandoned)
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
            tail,
            heights,
            first_pass,
            &mut |judge, from, path, pass| {
                self.recipe.check_landing(ctx, judge, level, from, path)?;
                prepared.offer_checked(
                    judge,
                    from,
                    path,
                    index,
                    pass,
                    &self.recipe.goal.frame,
                    model,
                    axial_scope,
                    |stock, leg| {
                        if !finish || leg.kind != chipwise_toolpath::MoveKind::Cut {
                            return true;
                        }
                        let unlift = |point| {
                            frame
                                .inverse()
                                .apply_point(chipwise_geom::PointIn::new(point))
                                .into_inner()
                        };
                        let from = unlift(leg.from);
                        let to = unlift(leg.to);
                        let cut_plane = -crate::tolerance::POSTED_TOLERANCE_MM;
                        let rounding = 64.0
                            * f64::EPSILON
                            * (1.0 + leg.from.abs().max(leg.to.abs()).max_element());
                        (from.z - cut_plane).abs().max((to.z - cut_plane).abs()) <= rounding
                            && drive::wall_band_clear(
                                stock,
                                &frame,
                                from.truncate().to_array(),
                                to.truncate().to_array(),
                                level,
                                self.recipe.goal.params.stepdown.min(model.flute_length_mm),
                                &|| ctx.cancellation.is_cancelled(),
                            )
                    },
                )
            },
        )
    }
}

fn preparation_input_error(ctx: &PatternCtx<'_>, message: impl Into<String>) -> PlanError {
    PlanError::new(
        ctx.op,
        Stage::Pattern,
        None,
        PlanErrorKind::InvalidInput,
        message,
    )
}

/// Initial planning and reuse must agree about the speed of every link.
fn rates(
    timing: &TransferTiming,
    frame: chipwise_cam::engine::OperationFrame,
    max_feed: f64,
    [cut, entry, ramp]: [f64; 3],
) -> drive::Rates<'_> {
    drive::Rates {
        timing,
        frame,
        feeds: prepared::Feeds {
            cut,
            entry,
            ramp,
            travel: max_feed.max(cut),
        },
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

#[test]
fn only_the_dual_native_registration_accepts_continuous() {
    let settings = Settings::default();
    assert!(NativeAdapter::built_in(settings).supports_continuous_roughing());
    assert!(!NativeAdapter::new(crate::PolygonFlow, settings).supports_continuous_roughing());
}
