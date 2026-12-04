//! Production bridge from live roughing inputs to the prepared connector audit.
mod floor;
mod inputs;
mod poses;
mod prepared;

use chipwise_cam::{
    Operation,
    engine::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation},
};
use chipwise_camcore::{
    link::{OrderingMode, PreparedStream, StockLinking},
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::{
        CollisionResponse, MoveFeeds, OpInput, PlanError, PlanErrorKind, Projection, Stage,
    },
};
use chipwise_ops_prismatic::adaptive::link_options;
use chipwise_toolpath::{OpId, ToolId};
use serde_json::Value;

use crate::{
    clearance::ClearedColumns,
    eval,
    plan::{self, FrontMode, Planned},
    section::Level,
};

/// One chronological level in physical chart millimetres. The adapter
/// validates links and commits the certified swept output after each level.
pub trait LevelPlanner: Send + Sync {
    fn plan(&self, level: &Level, incoming: &ClearedColumns) -> Result<Planned, String>;
}

/// The interim S5 kernel. Polygon flow can supply another LevelPlanner.
pub struct Wavefront;

impl LevelPlanner for Wavefront {
    fn plan(&self, level: &Level, incoming: &ClearedColumns) -> Result<Planned, String> {
        eval::with_posted_model(Some(incoming.model), || {
            plan::plan_with_stock(
                level,
                FrontMode {
                    wavefront: true,
                    ..FrontMode::run9()
                },
                Some(incoming),
            )
        })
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
                "Only constant-feed steady engagement is available for experimental adaptive."
                    .into(),
            ));
        }
        let rpm = resolved(op, "spindle_rpm")
            .as_f64()
            .filter(|rpm| rpm.is_finite() && *rpm > 0.0)
            .ok_or_else(|| {
                invalid("Experimental adaptive requires a positive spindle speed.".into())
            })?;
        let recipe = inputs::Recipe::resolve(&input).map_err(invalid)?;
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
                ramp: recipe.entry_feed,
                link: recipe.cut_feed,
                retract: recipe.cut_feed,
                rapid: None,
            },
            clearance_margin,
            parameters: Default::default(),
        };
        chain(&operation, options).map(|planned| planned.with_spindle_rpm(rpm))
    }
}

struct LivePattern<'a> {
    recipe: &'a inputs::Recipe<'a>,
    planner: &'a dyn LevelPlanner,
    tool: ToolId,
    clearance_margin: f64,
}

impl Pattern for LivePattern<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Err(PlanError::new(
            ctx.op,
            Stage::Pattern,
            None,
            PlanErrorKind::InvalidInput,
            "Experimental adaptive requires the prepared connector audit.",
        ))
    }

    fn prepared_posted_step(&self) -> Option<f64> {
        Some(crate::tolerance::POSTED_TOLERANCE_MM)
    }

    fn generate_prepared(&self, ctx: &PatternCtx<'_>) -> Result<PreparedStream, PlanError> {
        self.prepare(ctx).map_err(|message| {
            PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::InvalidInput,
                message,
            )
        })
    }
}

impl LivePattern<'_> {
    fn prepare(&self, ctx: &PatternCtx<'_>) -> Result<PreparedStream, String> {
        let mut prepared =
            prepared::Schedule::new(ctx.op.clone(), self.tool.clone(), self.recipe.frame.axis);
        let schedule = self.recipe.schedule(ctx)?;
        let mut passes = Vec::new();
        let mut incoming = None;
        let model = self.recipe.stock_model(ctx)?;
        for (index, scheduled) in schedule.into_iter().enumerate() {
            ctx.cancellation
                .check(ctx.op, Stage::Pattern)
                .map_err(|err| err.to_string())?;
            let mut level = self.recipe.level(ctx, index, &scheduled)?;
            if incoming.is_none() {
                incoming = ClearedColumns::new(&level, model);
            }
            let stock = incoming
                .as_mut()
                .ok_or("Live stock enclosure exceeds spike limits")?;
            if scheduled.source == "floor" {
                floor::admit(&mut level, stock);
            }
            let mut plan = self.planner.plan(&level, stock)?;
            prepared.bridge(
                index,
                passes.len(),
                &plan.after_path,
                &self.recipe.frame,
                stock,
                self.clearance_margin,
            )?;
            let checks = plan.certify_links_with_choice(&level, stock, Some(true))?;
            let transfer = poses::append(
                &plan.after_path,
                &level,
                &self.recipe.frame,
                model,
                &mut passes,
            )?;
            if checks.omitted_cut_chords > 0
                || checks.omitted_entry_chords > 0
                || !checks.uncertified_chords.is_empty()
            {
                return Err(format!("Level {index} is missing certified source motion"));
            }
            prepared.append(
                index,
                &plan.after_path,
                &transfer,
                &self.recipe.frame,
                model,
            )?;
        }
        if passes.is_empty() {
            return Err("Native adapter did not generate a cutting pass".into());
        }
        if let Some(stock) = incoming.as_ref() {
            prepared.retract(&self.recipe.frame, stock, self.clearance_margin)?;
        }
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
