//! Headless, preview-only bridge from the production roughing inputs to S5.
mod floor;
mod inputs;
mod poses;
#[cfg(feature = "prepared-native")]
mod prepared;

use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

use chipwise_cam::{
    Job, Operation, Part, Planner, Setup, analyse_step,
    engine::{
        NextPlanError, NextPlanInput, NextPlanner, NextRegistry, PlanChain, PlannedOperation,
        spec::targets::ROUGHING,
    },
};
use chipwise_camcore::{
    link::{OrderingMode, StockLinking},
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::{
        CollisionResponse, MoveFeeds, OpInput, PlanError, PlanErrorKind, Projection, Stage,
    },
};
use chipwise_ops_prismatic::adaptive::link_options;
use chipwise_toolpath::{OpId, ToolId};
use serde_json::{Value, json};

use crate::{
    clearance::ClearedColumns,
    eval,
    plan::{self, FrontMode, Planned},
    section::Level,
    write_json,
};

/// One chronological level in physical chart millimetres. The caller commits
/// only the swept output that passed both the section and scheduled checks.
pub(super) trait LevelPlanner: Send + Sync {
    fn plan(&self, level: &Level, incoming: &ClearedColumns) -> Result<Planned, String>;
}

struct Wavefront;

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

struct Adapter {
    out: PathBuf,
}

impl NextPlanner for Adapter {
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
            planner: &Wavefront,
            out: &self.out,
            #[cfg(feature = "prepared-native")]
            tool: ToolId(tool.into()),
            #[cfg(feature = "prepared-native")]
            op: OpId(op.id.clone()),
            #[cfg(feature = "prepared-native")]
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
        chain(&operation, options)
    }
}

struct LivePattern<'a> {
    recipe: &'a inputs::Recipe<'a>,
    planner: &'a dyn LevelPlanner,
    out: &'a Path,
    #[cfg(feature = "prepared-native")]
    tool: ToolId,
    #[cfg(feature = "prepared-native")]
    op: OpId,
    #[cfg(feature = "prepared-native")]
    clearance_margin: f64,
}

impl Pattern for LivePattern<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let error = |message: String| {
            PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::InvalidInput,
                message,
            )
        };
        self.prepare(
            ctx,
            #[cfg(feature = "prepared-native")]
            None,
        )
        .map_err(error)
    }

    #[cfg(feature = "prepared-native")]
    fn prepared_posted_step(&self) -> Option<f64> {
        Some(crate::tolerance::POSTED_TOLERANCE_MM)
    }

    #[cfg(feature = "prepared-native")]
    fn generate_prepared(
        &self,
        ctx: &PatternCtx<'_>,
    ) -> Result<chipwise_camcore::link::PreparedStream, PlanError> {
        let mut schedule =
            prepared::Schedule::new(ctx.op.clone(), self.tool.clone(), self.recipe.frame.axis);
        self.prepare(ctx, Some(&mut schedule))
            .and_then(|_| save(self.out, "prepared-stream.json", &schedule.stream))
            .map_err(|message| {
                PlanError::new(
                    ctx.op,
                    Stage::Pattern,
                    None,
                    PlanErrorKind::InvalidInput,
                    message,
                )
            })?;
        Ok(schedule.stream)
    }

    #[cfg(feature = "prepared-native")]
    fn record_prepared_audit(
        &self,
        report: &chipwise_camcore::link::PreparedAudit,
    ) -> Result<(), PlanError> {
        save(self.out, "prepared-audit.json", report).map_err(|message| {
            PlanError::new(
                &self.op,
                Stage::Linking,
                None,
                PlanErrorKind::InvalidInput,
                message,
            )
        })
    }
}

impl LivePattern<'_> {
    fn prepare(
        &self,
        ctx: &PatternCtx<'_>,
        #[cfg(feature = "prepared-native")] mut prepared: Option<&mut prepared::Schedule>,
    ) -> Result<Vec<Pass>, String> {
        let schedule = self.recipe.schedule(ctx)?;
        let mut passes = Vec::new();
        let mut levels = Vec::new();
        let mut incoming = None;
        let model = self.recipe.stock_model(ctx)?;
        save(
            self.out,
            "planner-model.json",
            &json!({
                "planner_model": model,
                "frame": self.recipe.frame.frame,
                "cut_direction": "climb",
                "engagement_aim_rad": self.recipe.params.max_engagement,
                "stock_seed": "full enclosure of the live StockView",
                "preview_only": true,
            }),
        )?;
        for (index, scheduled) in schedule.into_iter().enumerate() {
            ctx.cancellation
                .check(ctx.op, Stage::Pattern)
                .map_err(|e| e.to_string())?;
            let input_start = Instant::now();
            let mut level = self.recipe.level(ctx, index, &scheduled)?;
            if incoming.is_none() {
                incoming = ClearedColumns::new(&level, model);
            }
            let stock = incoming
                .as_mut()
                .ok_or("Live stock enclosure exceeds spike limits")?;
            let input_ms = input_start.elapsed().as_secs_f64() * 1e3;
            let mut level_input = serde_json::to_value(&level).map_err(|e| e.to_string())?;
            level_input["section_source"] = json!(scheduled.source);
            save(self.out, format!("level-{index}.json"), &level_input)?;

            let exterior_approach = (scheduled.source == "floor")
                .then(|| floor::admit(&mut level, stock))
                .flatten();
            let mut plan = self.planner.plan(&level, stock)?;
            let planning_ms = plan.plan_wall_ms();
            #[cfg(feature = "prepared-native")]
            if let Some(prepared) = prepared.as_deref_mut() {
                prepared.bridge(
                    index,
                    passes.len(),
                    &plan.after_path,
                    &self.recipe.frame,
                    stock,
                    self.clearance_margin,
                )?;
            }
            let posting_start = Instant::now();
            let checks = plan.certify_links_with_choice(&level, stock, Some(true))?;
            let link_ms = posting_start.elapsed().as_secs_f64() * 1e3;
            let mut receipt = serde_json::to_value(&plan).map_err(|e| e.to_string())?;
            receipt["link_checks"] = serde_json::to_value(&checks).map_err(|e| e.to_string())?;
            receipt["replay_source_entries"] = json!(false);
            receipt["swept_link_certificate_required"] = json!(true);
            receipt["link_tags"] = json!(crate::classify_links(
                &plan.after_path,
                &plan.lead_tags,
                level.depth,
                true,
                &checks.uncertified_chords,
                &checks.boundary_fed_chords,
                plan.link_margin_mm,
            ));
            save(self.out, format!("level-{index}-after.json"), &receipt)?;
            let transfer = poses::append(
                &plan.after_path,
                &level,
                &self.recipe.frame,
                model,
                &mut passes,
            )?;
            #[cfg(feature = "prepared-native")]
            if let Some(prepared) = prepared.as_deref_mut() {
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
            levels.push(json!({
                "level": index, "source": scheduled.source, "input_ms": input_ms,
                    "planning_ms": planning_ms, "link_ms": link_ms,
                "omitted_cut_chords": checks.omitted_cut_chords,
                "omitted_entry_chords": checks.omitted_entry_chords,
                "exterior_approach": exterior_approach,
                "transfers": transfer,
            }));
        }

        #[cfg(feature = "prepared-native")]
        if let Some(prepared) = prepared {
            if let Some(stock) = incoming.as_ref() {
                prepared.retract(&self.recipe.frame, stock, self.clearance_margin)?;
            }
        }
        save(self.out, "schedule.json", &levels)?;
        save(self.out, "native-passes.json", &passes)?;
        if passes.is_empty() {
            return Err("Native adapter did not generate a cutting pass".into());
        }
        Ok(passes)
    }
}

fn save(dir: &Path, name: impl AsRef<Path>, receipt: &impl serde::Serialize) -> Result<(), String> {
    write_json(&dir.join(name), receipt).map_err(|e| e.to_string())
}

fn sample_job(part: &Part, step: &Path) -> Result<(Job, String), String> {
    let mut job = Job {
        setups: vec![Setup::default()],
        ..Job::default()
    };
    job.step.filename = step
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("STEP filename is not UTF-8")?
        .into();
    let mut job = Planner::default()
        .plan_preview_with_registry(part, job, &NextRegistry::default())?
        .job;
    let id = job
        .operations
        .iter()
        .find(|op| op.kind == ROUGHING)
        .ok_or("No default roughing operation")?
        .id
        .clone();
    for op in &mut job.operations {
        op.enabled = op.id == id;
    }
    Ok((job, id))
}

pub(crate) fn run(step: &Path, out: &Path) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(out)?;
    let started = Instant::now();
    let part = analyse_step(&fs::read(step)?)?;
    let (job, id) = sample_job(&part, step)?;
    let prepare_ms = started.elapsed().as_secs_f64() * 1e3;
    let mut registry = NextRegistry::default();
    registry.register(ROUGHING, Adapter { out: out.into() });
    let started = Instant::now();
    let planned = Planner::default().plan_preview_with_registry(&part, job, &registry)?;
    write_json(
        &out.join("outcome.json"),
        &json!({
            "analyse_and_job_ms": prepare_ms, "native_plan_wall_ms": started.elapsed().as_secs_f64() * 1e3,
            "outcomes": planned.operation_outcomes,
            "preview_only": true,
        }),
    )?;
    let path = registry.plan_operation(&planned, &id)?;
    #[cfg(not(feature = "prepared-native"))]
    {
        let passes: Vec<Pass> = crate::read_json(&out.join("native-passes.json"))?;
        let coverage = poses::coverage(&passes, path);
        write_json(&out.join("native-coverage.json"), &coverage)?;
        if coverage.missing != 0 {
            return Err(format!(
                "Native linking did not preserve {} supplied chords",
                coverage.missing
            )
            .into());
        }
    }
    #[cfg(feature = "prepared-native")]
    prepared::post(&part, &planned, path, &id, out)?;
    write_json(&out.join("toolpath.json"), path)?;
    Ok(())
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
