//! Native STEP recognition, operation planning and stock verification.

mod arc_feed;
mod catalogs;
pub mod cutting;
mod execution;
mod feature_coverage;
mod finish_scope;
mod finish_entry;
mod fixture_planning;
pub mod fixtures;
pub mod job;
mod job_policy;
mod model;
mod operation_chamfer;
mod operation_metadata;
mod operation_order;
mod operation_patterns;
mod operation_settings;
mod operation_targets;
mod persisted_plan;
pub use operation_settings::{
    FinishAllowance, OperationPreferences, OperationTargets, TargetFilter,
};
pub mod plan;
mod planner_cache;
mod problems;
mod settings;
pub mod strategy;
mod timing;
mod tool_slots;
pub mod verification;

pub use arc_feed::ArcFeedSummary;
pub use catalogs::job_library as effective_tool_library;
pub use model::{
    Bounds, Coolant, GeometryFrame, Job, Operation, OperationRegion, Origin, OriginAxis, OriginXY,
    OriginZ, Reference, Setup, SetupFixture, SideOffsets, StepReference, Stock, ToolLibrary,
    UnderPart, WorkOffsetSource, Workholding,
};
pub use settings::{JobPreferences, MachineOverrides, ToolSelection};

pub use fixtures::{Fixture, FixtureKind, Fixtures};

use camlib::motion::Motion;
use chipwise_post::{OperationRange, PostOptions, Program, WorkOffset};
pub use planner_cache::Planner;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use specify_core::{api, mesh, part};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, OnceLock},
};
use uuid::Uuid;

pub struct Part {
    pub sha256: String,
    pub bbox: Bounds,
    pub analysis: Value,
    pub mesh: Value,
}

impl Part {
    pub fn summary(&self) -> Value {
        let mut features = BTreeMap::<&str, usize>::new();
        for family in self.analysis["features"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|feature| feature["family"].as_str())
        {
            *features.entry(family).or_default() += 1;
        }
        json!({
            "sha256": self.sha256,
            "bbox": self.bbox,
            "features": features,
            "mesh": self.mesh,
            "faces": self.analysis["faces"],
        })
    }
}

pub fn analyse_step(bytes: &[u8]) -> Result<Part, String> {
    let sha256 = format!("{:x}", Sha256::digest(bytes));
    let loaded = {
        let _timing = timing::stage("STEP parse");
        part::load_bytes("uploaded STEP", bytes.to_vec()).map_err(|error| error.to_string())?
    };
    let analysis = {
        let _timing = timing::stage("STEP analysis");
        api::analyse(&loaded).map_err(|error| error.to_string())?
    };
    let _timing = timing::stage("STEP mesh");
    // Camlib admits at most 0.1 mm of surface error. Bound the generator's nominal
    // deflection well inside this limit, with room for measurement and coordinate rounding.
    let deflection = mesh::deflection(&loaded).min(0.04);
    let mut mesh = if deflection < mesh::deflection(&loaded) {
        mesh::mesh_with(&loaded, |face, _| {
            mesh::face_mesh(&loaded, face, deflection)
        })
    } else {
        api::mesh(&loaded)
    };
    mesh["deflection_mm"] = json!(deflection);
    let [min, max] = serde_json::from_value(mesh["bbox"].clone())
        .map_err(|error| format!("part bounds: {error}"))?;
    let bbox = Bounds { min, max }.validate("part")?;
    Ok(Part {
        sha256,
        bbox,
        analysis,
        mesh,
    })
}

#[derive(Clone, Serialize)]
pub struct SetupProgram {
    pub setup: String,
    pub work_offset: String,
    pub motions: Vec<Motion>,
    pub operations: Vec<OperationRange>,
    #[serde(skip)]
    pub(crate) finish_entries: Vec<finish_entry::OperationRange>,
    #[serde(skip)]
    pub program: Program,
    #[serde(skip)]
    pub posted: Option<Arc<chipwise_post::PostedProgram>>,
}

#[derive(Clone, serde::Deserialize, Serialize)]
pub struct ExportEligibility {
    pub eligible: bool,
    pub blocking_reasons: Vec<String>,
}

#[derive(Serialize)]
pub struct Planned {
    pub job: Job,
    pub plan: Value,
    #[serde(skip)]
    setup_geometry: Arc<Value>,
    pub programs: Vec<SetupProgram>,
    pub operation_outcomes: Vec<Value>,
    pub warnings: Vec<String>,
    pub export: ExportEligibility,
    pub readiness: Value,
    #[serde(skip)]
    pub effective_post_options: PostOptions,
    #[serde(skip)]
    simulations: Vec<Arc<execution::RunResult>>,
    #[serde(skip)]
    stock_preview: OnceLock<Value>,
    #[serde(skip)]
    explicit_problems: Vec<(String, Value)>,
    #[serde(skip)]
    verification: OnceLock<verification::CheckedPlan>,
}

pub fn simulate(planned: &Planned) -> Value {
    simulate_with_progress(planned, |_| {})
}

/// Sample checked end stock for display while the full comparison runs.
pub fn simulation_preview(planned: &Planned) -> Value {
    planned.sampled_stock().clone()
}

/// Compare checked end stock and read back the reference post. Progress stops
/// short of 100 until the API has published the completed result.
pub fn simulate_with_progress(planned: &Planned, progress: impl Fn(u8) + Sync) -> Value {
    let checked = planned
        .verification
        .get_or_init(|| verification::check_plan(planned, &progress));
    progress(90);
    let problems: Vec<_> = checked
        .reports
        .iter()
        .flat_map(|setup| setup["problems"].as_array().into_iter().flatten())
        .collect();
    let export = planned.checked_export();
    json!({
        "setups": checked.reports, "problems": problems,
        "leftoverCount": verification::leftover_count(problems.iter().copied()),
        "readiness": planned.checked_readiness(&export), "export": export
    })
}

impl Planned {
    fn sampled_stock(&self) -> &Value {
        self.stock_preview.get_or_init(|| {
            json!({"setups":self.simulations.iter().map(|result| result.simulation.preview()).collect::<Vec<_>>()})
        })
    }

    /// Resolve an edited target selection against the same setup geometry as this plan.
    /// Only a geometry refusal blocks the edit. Tool or cutting-data issues remain editable.
    pub fn validate_target_edit(
        &self,
        mut job: Job,
        id: &str,
        bounds: Bounds,
    ) -> Result<(), String> {
        let mut geometry = (*self.setup_geometry).clone();
        normalize_operations(&mut geometry, &mut job, bounds)?;
        let target = geometry["setups"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|setup| setup["operations"].as_array().into_iter().flatten())
            .find(|op| op["id"] == id)
            .ok_or("Geometry selection was not applied. This setup no longer has the operation's geometry.")?;
        if let Some(reason) = target["refusal"].as_str() {
            return Err(format!("Geometry selection was not applied. {reason}"));
        }
        Ok(())
    }

    fn checked(&self) -> &verification::CheckedPlan {
        self.verification
            .get_or_init(|| verification::check_plan(self, &|_| {}))
    }

    fn checked_export(&self) -> ExportEligibility {
        let mut blocking_reasons = self.export.blocking_reasons.clone();
        for reason in &self.checked().blocking_reasons {
            if !blocking_reasons.contains(reason) {
                blocking_reasons.push(reason.clone());
            }
        }
        ExportEligibility {
            eligible: blocking_reasons.is_empty(),
            blocking_reasons,
        }
    }

    fn checked_readiness(&self, export: &ExportEligibility) -> Value {
        let mut readiness = self.readiness.clone();
        if !export.eligible {
            readiness["state"] = json!("blocked");
        }
        readiness["leftoverCount"] = json!(verification::leftover_count(
            self.checked()
                .reports
                .iter()
                .flat_map(|setup| setup["problems"].as_array().into_iter().flatten())
        ));
        readiness["warnings"] = json!(self
            .checked()
            .reports
            .iter()
            .flat_map(|setup| setup["problems"].as_array().into_iter().flatten())
            .filter(|issue| issue["severity"] == "warning" && issue["accepted"] != true)
            .collect::<Vec<_>>());
        let blockers = readiness["blockers"]
            .as_array_mut()
            .expect("readiness blockers");
        for issue in self
            .checked()
            .reports
            .iter()
            .flat_map(|setup| setup["problems"].as_array().into_iter().flatten())
            .filter(|issue| {
                issue["severity"] == "error"
                    || issue["finishedSurface"] == true && issue["accepted"] != true
            })
        {
            let blocker = json!({
                "kind":issue["kind"], "text":issue["message"], "fix":issue["fix"],
                "target":{"setup":issue["setup"],"op":issue["op"],"problem":issue["id"]}
            });
            if !blockers.contains(&blocker) {
                blockers.push(blocker);
            }
        }
        readiness
    }

    /// Acknowledge a current finding by ID and return the persisted job for rechecking.
    pub fn accept_problem(&self, id: &str) -> Result<Job, String> {
        let issue = self
            .checked()
            .reports
            .iter()
            .flat_map(|setup| setup["problems"].as_array().into_iter().flatten())
            .find(|problem| problem["id"] == id && problems::can_accept(problem))
            .ok_or("No current reviewable verification finding with that ID")?;
        let key = problems::acceptance_key(issue, id);
        let mut job = self.job.clone();
        if !job.accepted_problems.contains(&key) {
            job.accepted_problems.push(key);
        }
        Ok(job)
    }
}

pub fn operation_catalog() -> Value {
    let cut = ["spindle_rpm", "feed_mm_min", "stickout_mm"];
    let kinds = [
        (
            "facing",
            "Face stock",
            &[
                "tool",
                "plunge_mm_min",
                "stepdown_mm",
                "stepover_mm",
                "floor_z_mm",
                "surface_finish_ra",
                "pattern",
                "pass_angle_deg",
                "linking",
                "cut_direction",
            ][..],
        ),
        (
            "roughing",
            "3D roughing",
            &[
                "tool",
                "plunge_mm_min",
                "stepdown_mm",
                "stepover_mm",
                "floor_z_mm",
                "radial_allowance_mm",
                "bottom_allowance_mm",
                "strategy",
                "max_engagement_pct",
                "cut_direction",
            ],
        ),
        (
            "parallel_finish",
            "3D parallel finishing",
            &[
                "tool",
                "plunge_mm_min",
                "stepover_mm",
                "surface_finish_ra",
                "finish_strategy",
                "floor_z_mm",
                "cut_direction",
            ],
        ),
        (
            "waterline_finish",
            "3D waterline finishing",
            &[
                "tool",
                "plunge_mm_min",
                "stepdown_mm",
                "surface_finish_ra",
                "finish_strategy",
                "floor_z_mm",
                "cut_direction",
            ],
        ),
        (
            "scallop_finish",
            "3D scallop finishing",
            &[
                "tool",
                "plunge_mm_min",
                "stepover_mm",
                "surface_finish_ra",
                "finish_strategy",
                "floor_z_mm",
                "cut_direction",
            ],
        ),
        ("pencil", "Pencil finish", &["tool", "plunge_mm_min", "stepover_mm", "floor_z_mm", "cut_direction"]),
        ("rest_finish", "3D rest finishing", &["tool", "plunge_mm_min", "stepover_mm", "floor_z_mm", "cut_direction"]),
        (
            "flat_finish",
            "Finish flat faces",
            &[
                "tool",
                "plunge_mm_min",
                "stepover_mm",
                "surface_finish_ra",
                "pattern",
                "pass_angle_deg",
                "linking",
                "cut_direction",
            ],
        ),
        (
            "outside_profile",
            "Outside profile",
            &[
                "tool",
                "plunge_mm_min",
                "stepdown_mm",
                "floor_z_mm",
                "cut_direction",
                "tabs",
                "surface_finish_ra",
                "breakthrough_mm",
                "lead_in_type",
                "lead_in_mm",
                "lead_out_type",
                "lead_out_mm",
                "start_point",
                "containment",
            ],
        ),
        ("spot", "Spot drill", &["tool"]),
        ("tap", "Tap", &["tool", "tap_mode"]),
        (
            "holes",
            "Drill or bore holes",
            &[
                "tool",
                "peck_mm",
                "plunge_mm_min",
                "stepdown_mm",
                "stepover_mm",
            ],
        ),
        (
            "counterbore",
            "Counterbore",
            &["tool", "plunge_mm_min", "stepdown_mm", "stepover_mm"],
        ),
        (
            "slot",
            "Mill slot",
            &[
                "tool",
                "plunge_mm_min",
                "stepdown_mm",
                "stepover_mm",
                "strategy",
                "max_engagement_pct",
                "cut_direction",
            ],
        ),
        (
            "thread",
            "Thread mill",
            &["tool", "plunge_mm_min", "radial_passes", "spring_passes"],
        ),
        (
            "wall_finish",
            "Finish walls",
            &[
                "tool",
                "plunge_mm_min",
                "stepdown_mm",
                "floor_z_mm",
                "radial_allowance_mm",
                "bottom_allowance_mm",
                "cut_direction",
                "surface_finish_ra",
            ],
        ),
        (
            "edge_chamfer",
            "Chamfer edges",
            &[
                "tool",
                "plunge_mm_min",
                "width_mm",
                "angle_deg",
                "cut_direction",
            ],
        ),
    ];
    let mut catalog: Vec<_> = kinds.into_iter().map(|(kind, name, extras)| {
        let fields = cut.iter().chain(extras).chain(["clearance_z_mm"].iter()).filter(|key| kind != "tap" || **key != "feed_mm_min");
        let mut result = json!({"id":kind, "display_name":name, "editable_params": fields.collect::<Vec<_>>()});
        if matches!(kind, "pencil" | "rest_finish") {
            result["available"] = json!(true);
        }
        if matches!(kind, "parallel_finish" | "waterline_finish" | "scallop_finish") {
            result["finish_strategies"] = json!(["parallel", "waterline", "scallop", "pencil", "rest"]);
        }
        if kind == "holes" {
            result["parameter_condition"] = json!({"peck_mm":"drilling", "plunge_mm_min":"bore", "stepdown_mm":"bore", "stepover_mm":"bore"});
        }
        if matches!(kind, "roughing" | "slot") {
            result["strategies"] = strategy::capabilities()["operations"]["roughing"]["choices"].clone();
        }
        result
    }).collect();
    catalog.extend([
        ("rest", "Rest pocket"),
        ("restRough", "Rest rough"),
    ].into_iter().map(|(id, name)| json!({
        "id":id, "display_name":name, "editable_params":[],
        "available":false, "reason":unavailable_operation_reason(id),
    })));
    Value::Array(catalog)
}

pub fn unavailable_operation_reason(kind: &str) -> Option<&'static str> {
    match kind {
        "rest" | "rest_pocket" =>
            Some("Rest pocket cannot yet limit a pass to stock left by a previous pocket. Select the remaining floor for a flat finish with a smaller cutter."),
        "restRough" | "rest_rough" | "rest-rough" =>
            Some("The 3D rougher plans against the full stock and part envelope. For bulk cleanup, use a smaller cutter in an additional 3D roughing operation. For finishing, use 3D rest finishing to target stock verified above the part."),
        _ => None,
    }
}

pub fn plan(part: &Part, job: Job) -> Result<Planned, String> {
    let mut planned = Planner::default().plan_preview(part, job)?;
    planned.export = planned.checked_export();
    planned.readiness = planned.checked_readiness(&planned.export);
    let checked = planned.verification.get().expect("plan was checked");
    for program in &mut planned.programs {
        program.posted = checked.posts.get(&program.setup).cloned();
    }
    Ok(planned)
}

fn plan_inner(part: &Part, mut job: Job, cache: &mut Planner) -> Result<Planned, String> {
    job.validate(&part.sha256)?;
    job.step.sha256.clone_from(&part.sha256);
    cutting::validate_material(&job.material)?;
    if job.tools.max_stickout.is_some_and(|mm| !mm.is_finite() || mm <= 0.) {
        return Err("tools.maxStickout must be finite and positive".into());
    }
    let machine = catalogs::machine_profile(&job.machine)?;
    let coolant = settings::coolant_setting(&job, machine);
    let effective_coolant = coolant.value;
    let effective_post_options = settings::post_options(&job, effective_coolant)?;
    job.machine.clone_from(&machine.name);
    let machine_profile = job.machine_overrides.resolve(&job.machine)?;
    let tool_slots = job.machine_overrides.effective_tool_slots(machine);
    let rigid_tap = job.rigid_tapping();
    let stock = job.stock.bounds(part.bbox)?;
    let rough_from = job
        .setups
        .first()
        .map_or_else(|| "top".to_owned(), |setup| setup.side.clone());
    let plastic = cutting::is_plastic_material(&job.material);
    let plastic_finish = job.prefs.plastic_finish.unwrap_or(plastic);
    let finish_outer = plastic_finish || settings::has_side_stock(part.bbox, stock, &rough_from);
    let primary_frame = plan::setup_coordinates(
        part.bbox,
        &job.stock,
        &job.setups.first().cloned().unwrap_or_default(),
    )?;
    let primary_fixture = job.effective_workholding(job.setups.first());
    let flip_grip = job
        .fixtures
        .effective_grip(
            Some(primary_fixture.into()),
            primary_frame.stock.max[2] - primary_frame.stock.min[2],
        )
        .filter(|depth| *depth > 0.);
    let options = plan::Options {
        stock: Some(stock),
        rough_from: rough_from.clone(),
        second_side: job.setups.is_empty()
            || job.setups.iter().any(|setup| setup.secondary_roughing),
        setups: settings::effective_setups(&job),
        origin: job.origin,
        finish_outer,
        flip_grip,
        tap_threads: !job.operations.iter().any(|operation| {
            operation.kind == "thread"
                && operation.targets.is_none()
                && operation.geometry.is_none()
                && operation
                    .id
                    .starts_with(&format!("{}-thread-", operation.setup))
        }),
        ..plan::Options::default()
    };
    let setup_geometry = {
        let _timing = timing::stage("setup geometry");
        cache.geometry(part, &options)?
    };
    let mut geometry = (*setup_geometry).clone();
    cache.retain_setups(&geometry);
    let stock_result = settings::stock_result(part.bbox, stock, &rough_from);
    geometry["stock_result"] = json!(stock_result);
    let mut warnings = geometry["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect::<Vec<_>>();
    let mut operations = normalize_operations(&mut geometry, &mut job, part.bbox)?;
    let mut library = catalogs::job_library(&job)?;
    library["material"] = json!(job.material);
    library["machine_id"] = json!(job.machine);
    library["machine"] = cutting::cam_machine(&machine_profile, machine);
    library["calculator_machine"] = json!(machine_profile);
    library["rigid_tap"] = json!(rigid_tap);
    library["plastic_finish"] = json!(plastic_finish);
    library["plastic_finish_source"] = json!(if job.prefs.plastic_finish.is_some() { "job" } else { "auto" });
    library["no_dwell_drill"] = json!(plastic);
    library["shortest_stickout"] = json!(
        job.tools
            .shortest_stickout
            .unwrap_or(job.material == "titanium")
    );
    library["max_stickout_mm"] = json!(job.tools.max_stickout);
    library["tools_restricted"] = json!(job.tools.restrict || job.tool_library.only_use_these);
    library["machine"]["rigid_tapping"] = json!(rigid_tap);
    library["postprocessor"] = json!(job.postprocessor);
    library["prefs"] = json!(job.prefs);
    let drill_breakthrough = job.prefs.drill_breakthrough_mm.unwrap_or(0.5);
    library["drill_breakthrough_mm"] = json!(drill_breakthrough);
    let (walls, floors) = job.prefs.finish_allowance.values();
    library["finish_allowance_walls"] = json!(walls);
    library["finish_allowance_floors"] = json!(floors);
    library["overrides"] = json!(
        job.operations
            .iter()
            .map(|operation| {
                let mut overrides = operation.overrides.clone();
                overrides.remove(operation_targets::WORKBENCH_TARGETS);
                (&operation.id, overrides)
            })
            .collect::<BTreeMap<_, _>>()
    );
    library["coolant"] = json!(effective_coolant);
    library["coolant_setting"] = json!(coolant);
    let (workholding, workholding_source) = job.workholding_setting(None);
    let (under_part, under_part_source) = job.under_part_setting(None);
    geometry["job_settings"] = json!({
        "material":{"value":job.material,"source":"job"},
        "coolant":coolant,
        "machine":{"value":{
            "profileId":job.machine,
            "powerKw":machine_profile.spindle_power_kw,
            "rpmMin":machine_profile.min_rpm,
            "rpmMax":machine_profile.max_rpm,
            "maxFeed":machine_profile.max_feed_mm_min,
            "rigidTap":library["rigid_tap"],
            "toolSlots":tool_slots,
        },"source":"job"},
        "shortestStickout":{"value":library["shortest_stickout"],"source":if job.tools.shortest_stickout.is_some() {"job"} else {"auto"}},
        "maxStickout":{"value":library["max_stickout_mm"],"source":if job.tools.max_stickout.is_some() {"job"} else {"auto"}},
        "plasticFinish":{"value":library["plastic_finish"],"source":library["plastic_finish_source"]},
        "finishToleranceMm":{"value":job.prefs.finish_tolerance_mm.unwrap_or(0.1),"source":if job.prefs.finish_tolerance_mm.is_some() {"job"} else {"auto"}},
        "stock":{"value":job.stock,"source":"job","result":geometry["stock_result"]},
        "workholding":{"value":workholding,"source":workholding_source},
        "under_part":{"value":under_part,"source":under_part_source},
        "drill_breakthrough_mm":{"value":drill_breakthrough,"unit":"mm",
            "source":if job.prefs.drill_breakthrough_mm.is_some() {"job"} else {"auto"}},
        "wcs":{"value":job.post_options.work_offset.or(job.wcs).map(|wcs| wcs.code()),
            "source":if job.wcs.is_some() || job.post_options.work_offset.is_some() {"job"} else {"auto"}},
        "origin":{"value":job.origin,"source":if job.origin.is_some() {"job"} else {"auto"}},
        "tools":{"value":job.tools,"source":"job"},
    });
    library["retract_mm"] = json!(job.post_options.retract_mm);
    library["safe_z_mm"] = json!(job.post_options.safe_z_mm);
    {
        let _timing = timing::stage("floor rest planning");
        job::split_floor_regions(&mut geometry, &library)?;
    }
    let (native_jobs, notes, mut calculated) = {
        let _timing = timing::stage("feeds and operation preparation");
        job::jobs(&geometry, &library)?
    };
    warnings.extend(notes);
    operation_order::publish_order(&mut job.operations, &native_jobs);
    let mut programs = Vec::new();
    let mut grouped_regions = HashMap::new();
    let mut cutting_operations = HashSet::new();
    let mut operation_tools = HashMap::<String, Vec<String>>::new();
    let mut simulations = Vec::new();
    let mut incoming_stock = stock;
    for setup in geometry["setups"]
        .as_array_mut()
        .ok_or("invalid setup geometry")?
    {
        setup["finish_tolerance_mm"] = json!(job.prefs.finish_tolerance_mm.unwrap_or(0.1));
        let setup_id = setup["id"].as_str().ok_or("setup has no id")?.to_owned();
        let offset = setup["work_offset"].as_str().unwrap_or("G54").to_owned();
        let native = native_jobs.iter().find(|native| native.setup == setup_id);
        if let Some(native) = native {
            for operation in native.manifest["operations"]
                .as_array()
                .into_iter()
                .flatten()
            {
                if let Some(id) = operation["id"].as_str() {
                    operations
                        .get_mut(native.operation_id(id))
                        .expect("known operation")["status"] = json!("pending");
                }
            }
            warnings.extend(native.notes.iter().cloned());
        }
        let evidence = execution::Evidence {
            material: &job.material,
            coolant: effective_coolant,
            stock_result: (setup["side"] == rough_from).then_some(stock_result.as_str()),
            calculated: &calculated,
        };
        let result = cache.execute(native, setup, offset, evidence)?;
        if let Some(bounds) = plan::stock_bounds(incoming_stock, setup, false) {
            setup["incoming_stock"] = json!(bounds);
        }
        if job.setups.len() > 1
            && simulations.is_empty()
            && let Some(bounds) = result.simulation.remaining_stock()
            && let Some(model) = plan::stock_bounds(bounds, setup, true)
        {
            incoming_stock = model;
        }
        cutting_operations.extend(result.cutting_operations.iter().cloned());
        if let Some(native) = native {
            for (id, centers) in &result.tab_previews {
                if let Some(values) = calculated.get_mut(id) {
                    values["tabPreview"] = json!(centers);
                }
            }
            for (id, (status, reason)) in &result.outcomes {
                if matches!(*status, "generated" | "skipped" | "warning")
                    && let Some(reason) = reason
                {
                    warnings.push(format!("{}: {reason}", native.operation_id(id)));
                }
                if let Some(values) = calculated.get_mut(id) {
                    values["status"] = json!(status);
                    values["reason"] = json!(reason);
                }
                let outcome = operations
                    .get_mut(native.operation_id(id))
                    .expect("known operation");
                if outcome["status"] != "refused"
                    && (outcome["status"] != "uncertain" || *status == "refused")
                {
                    outcome["status"] = json!(status);
                    outcome["reason"] = json!(reason);
                }
            }
            for (id, reason) in &native.refusals {
                let outcome = operations
                    .get_mut(native.operation_id(id))
                    .expect("known refused operation");
                outcome["status"] = json!(if calculated
                    .get(id)
                    .is_some_and(|value| value["issue"] == "noTool")
                {
                    "noTool"
                } else {
                    "refused"
                });
                outcome["reason"] = json!(reason);
            }
        }
        if let Some(mut program) = result.program.clone() {
            // Names are presentation data. Bind them even when the setup's
            // motions were reused from the cache.
            let names = &mut program.program.operation_names;
            names.extend(
                setup["operations"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|op| {
                        Some((op["id"].as_str()?.to_owned(), op["name"].as_str()?.to_owned()))
                    }),
            );
            if let Some(native) = native {
                for (id, parent) in &native.parents {
                    if let Some(name) = names.get(parent).cloned() {
                        names.insert(id.clone(), name);
                    }
                }
            }
            for range in &program.operations {
                let tools = operation_tools.entry(range.id.clone()).or_default();
                for motion in &program.motions[range.start as usize..range.end as usize] {
                    if !tools.contains(&motion.tool) {
                        tools.push(motion.tool.clone());
                    }
                }
            }
            programs.push(program);
        }
        simulations.push(result);
        setup.as_object_mut().expect("setup object").remove("avoid");
        setup.as_object_mut().expect("setup object").remove("scene");
        for op in setup["operations"].as_array_mut().into_iter().flatten() {
            let id = op["id"].as_str().expect("known operation ID").to_owned();
            let kind = op["kind"]
                .as_str()
                .expect("known operation kind")
                .to_owned();
            let enabled = op["enabled"] != false;
            let op = op.as_object_mut().expect("operation object");
            op.remove("positions");
            op.remove("indices");
            op.remove("face_ranges");
            if let Some(regions) = op.get_mut("regions").and_then(Value::as_array_mut) {
                let mut details = Vec::with_capacity(regions.len());
                let mut region_values = Vec::with_capacity(regions.len());
                for (index, region) in regions.iter_mut().enumerate() {
                    let region_id = format!("{id}-{index}");
                    let values = calculated.remove(&region_id).unwrap_or_default();
                    let status = values["status"].as_str().unwrap_or(if enabled {
                        "refused"
                    } else {
                        "disabled"
                    });
                    let detail = operation_metadata::region(
                        region_id,
                        &kind,
                        region,
                        &values,
                        status,
                        values["reason"].as_str().map(str::to_owned),
                    );
                    region["id"] = json!(detail.id);
                    region["name"] = json!(detail.name);
                    if let Some(region) = region.as_object_mut() {
                        region.remove("positions");
                        region.remove("indices");
                        region.remove("face_ranges");
                        region.remove("floor_rest_region");
                    }
                    details.push(detail);
                    region_values.push(values);
                }
                if let Some(summary) = operation_metadata::common_calculation(&region_values) {
                    calculated.insert(id.clone(), summary);
                }
                grouped_regions.insert(id, details);
            }
        }
    }
    let mut operation_outcomes = Vec::with_capacity(job.operations.len());
    let mut blocking_reasons = Vec::new();
    let mut blockers = Vec::new();
    for operation in &mut job.operations {
        operation.regions = grouped_regions.remove(&operation.id).unwrap_or_default();
        operation.tool_ids = operation_tools.remove(&operation.id).unwrap_or_default();
        let prior = operation.calculated.take();
        operation.calculated = calculated.remove(&operation.id);
        if operation.kind == "holes"
            && operation.enabled
            && let Some(details) = &mut operation.calculated
        {
            operation_metadata::record_hole_strategy(
                prior.as_ref(),
                details,
                operation.overrides.contains_key("tool"),
            );
        }
        let manual_reason = operation.calculated.as_ref().and_then(|values| {
            (values["manual"] == true).then(|| {
                values["reason"]
                    .as_str()
                    .unwrap_or("No compatible tapping cycle")
                    .to_owned()
            })
        });
        let tagged = operation
            .calculated
            .as_mut()
            .and_then(Value::as_object_mut)
            .and_then(|values| values.remove("params"));
        let details = operation.calculated.as_ref().unwrap_or(&Value::Null);
        operation.params = if !details.is_null() || !operation.overrides.is_empty() {
            settings::parameters(details, &operation.overrides)
        } else {
            Value::Null
        };
        if let Some(tags) = tagged.and_then(|value| value.as_object().cloned()) {
            if operation.params.is_null() {
                operation.params = json!({});
            }
            operation
                .params
                .as_object_mut()
                .expect("tagged operation parameters")
                .extend(tags);
        }
        operation.params["rigidTap"] = settings::rigid_tap_param(rigid_tap);
        operation.readouts = details["readouts"].clone();
        let mut outcome = operations.remove(&operation.id).expect("known operation");
        if let Some(preview) = details.get("tabPreview").filter(|preview| preview.is_array()) {
            outcome["tabPreview"] = preview.clone();
        }
        if let Some(reason) = manual_reason {
            outcome["status"] = json!("manual");
            outcome["reason"] = json!(reason);
        }
        if let Some(params) = operation
            .calculated
            .as_ref()
            .and_then(|values| values.get("fixtureParams"))
        {
            outcome["params"] = params.clone();
        }
        if let Some(settings) = &operation.calculated
            && let Some(skipped) = settings.get("skippedFeatures")
        {
            outcome["skippedFeatures"] = skipped.clone();
            if settings["status"] == "skipped" {
                outcome["status"] = json!("skipped");
                outcome["reason"] =
                    json!("All hole features in this operation were deferred by keep-outs");
            }
        }
        if outcome["status"] == "requested" {
            outcome["status"] = if details["issue"] == "noTool" {
                json!("noTool")
            } else {
                json!("refused")
            };
            let prefix = format!("{}: ", operation.id);
            let messages: Vec<&str> = warnings
                .iter()
                .filter_map(|note| note.strip_prefix(&prefix))
                .collect();
            outcome["reason"] = json!(if messages.is_empty() {
                "no supported toolpath could be prepared".into()
            } else {
                messages.join(". ")
            });
        }
        if details["issue"] == "note" && outcome["status"] == "refused" {
            outcome["status"] = json!("skipped");
        }
        if matches!(outcome["status"].as_str(), Some("generated" | "skipped" | "warning"))
            && let Some(warning) = details["finishReachWarning"].as_str()
        {
            let reason = outcome["reason"].as_str().map_or_else(
                || warning.to_owned(),
                |reason| format!("{warning} {reason}"),
            );
            outcome["status"] = json!("warning");
            outcome["reason"] = json!(reason);
        }
        if outcome["status"] == "refused" {
            for (key, value) in &operation.overrides {
                let affected = match details["field"].as_str() {
                    Some("stepdown") => key == "stepdown_mm",
                    Some("floorZ") => key == "floor_z_mm",
                    Some("clearance") => key == "clearance_z_mm",
                    _ => true,
                };
                if !affected || key == operation_targets::WORKBENCH_TARGETS {
                    continue;
                }
                let calc = operation
                    .params
                    .get(key)
                    .and_then(|tag| tag.get("calc"))
                    .cloned();
                operation.params[key] = json!({"value":value,"source":"override",
                    "valid":false,"calc":calc,"message":outcome["reason"]});
            }
        }
        if matches!(
            outcome["status"].as_str(),
            Some("refused" | "uncertain" | "pending" | "noTool")
        ) {
            blocking_reasons.push(format!(
                "{}: {}",
                operation.id,
                outcome["reason"]
                    .as_str()
                    .unwrap_or("operation was not verified")
            ));
        }
        if let Some(issue) = details["issue"].as_str().filter(|issue| *issue != "note") {
            outcome["issue"] = json!(issue);
            outcome["fix"] = details["fix"].clone();
            let field = details["field"].as_str();
            if field == Some("stepdown") {
                outcome["fix"]["patch"] = json!({
                    "op":operation.id,
                    "params":{"stepdown":{"source":"calc"}},
                });
            } else if let Some(name @ ("feed" | "plunge" | "rpm" | "retractFeed")) = field
                && !details["suggested"].is_null()
            {
                outcome["fix"]["patch"] = json!({
                    "op":operation.id,
                    "params":{(name):details["suggested"]},
                });
            }
            if let Some(name) = field
                && let Some(parameter) = operation.params.get_mut(match name {
                    "floorZ" => "floor_z_mm",
                    "clearance" => "clearance_z_mm",
                    _ => name,
                })
            {
                parameter["valid"] = json!(false);
                parameter["message"] = outcome["reason"].clone();
                parameter["suggested"] = details["suggested"].clone();
            }
            blockers.push(json!({
                "kind": issue, "text": outcome["reason"], "fix": outcome["fix"],
                "target": {"op":operation.id,"field":field}
            }));
        } else if matches!(
            outcome["status"].as_str(),
            Some("refused" | "uncertain" | "pending")
        ) {
            blockers.push(json!({"kind":outcome["status"],"text":outcome["reason"],"target":{"op":operation.id}}));
        }
        operation.status = outcome["status"].as_str().map(String::from);
        operation.reason = outcome["reason"].as_str().map(String::from);
        if let Some(geometry) = geometry["setups"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .flat_map(|setup| setup["operations"].as_array_mut().into_iter().flatten())
            .find(|op| op["id"] == operation.id)
        {
            geometry["params"] = operation.params.clone();
            geometry["readouts"] = operation.readouts.clone();
            if let Some(preview) = outcome.get("tabPreview") {
                geometry["tabPreview"] = preview.clone();
            }
            geometry["status"] = outcome["status"].clone();
            if let Some(reason) = &operation.reason {
                geometry["reason"] = json!(reason);
            }
        }
        operation_outcomes.push(outcome);
    }
    let mut explicit_problems: Vec<_> = job
        .operations
        .iter_mut()
        .filter_map(|operation| {
            let issue = operation
                .calculated
                .as_mut()?
                .as_object_mut()?
                .remove("verificationProblem")?;
            Some((operation.setup.clone(), issue))
        })
        .collect();
    if let Some(capacity) = tool_slots
        && effective_post_options.tool_change_policy == chipwise_post::ToolChangePolicy::Machine
    {
        explicit_problems.extend(tool_slots::warnings(
            capacity,
            &programs,
            &job.operations,
            &job.tool_library.tools,
        ));
    }
    if simulations.len() > 1 {
        warnings.push("Each setup's tool contact is checked against its own stock envelope. Final margin review credits material that a checked opposing setup clears.".into());
    }
    warnings.extend(feature_coverage::notes(
        &part.analysis,
        &mut geometry,
        &operation_outcomes,
        &cutting_operations,
        &options.rough_from,
    ));
    if programs.is_empty() {
        blockers.push(json!({"kind":"planning","text":"No checked program contains motions"}));
        blocking_reasons.push("no checked program contains motions".into());
    }
    let export = ExportEligibility {
        eligible: blocking_reasons.is_empty(),
        blocking_reasons,
    };
    Ok(Planned {
        job,
        plan: geometry,
        setup_geometry,
        programs,
        operation_outcomes,
        readiness: json!({"state":if export.eligible {"ready"} else {"blocked"},"blockers":blockers,"notes":warnings}),
        warnings,
        export,
        effective_post_options,
        simulations,
        stock_preview: OnceLock::new(),
        explicit_problems,
        verification: OnceLock::new(),
    })
}

fn normalize_operations(
    plan: &mut Value,
    job: &mut Job,
    part: Bounds,
) -> Result<HashMap<String, Value>, String> {
    let mut authored = HashMap::new();
    for mut operation in std::mem::take(&mut job.operations) {
        if operation.targets.is_some() {
            if operation.kind == "adaptive" {
                operation
                    .overrides
                    .entry("strategy")
                    .or_insert(json!("adaptive"));
            }
            if let Some(strategy) = operation_targets::finish_alias(&operation.kind) {
                operation
                    .overrides
                    .entry("finish_strategy")
                    .or_insert(json!(strategy));
            }
            if let Some(kind) = operation_targets::canonical_kind(&operation.kind) {
                operation.kind = kind.into();
            }
        }
        if operation.geometry.is_some() || operation.targets.is_some() {
            if operation.id.is_empty() {
                operation.id = Uuid::new_v4().to_string();
            }
            if Uuid::parse_str(&operation.id).is_err() {
                return Err(format!("user operation {} needs a UUID", operation.id));
            }
        }
        let key = operation.id.clone();
        if key.is_empty() || authored.insert(key, operation).is_some() {
            return Err("operation IDs must be nonempty and unique".into());
        }
    }
    let mut outcomes = HashMap::new();
    let setups = plan["setups"].as_array_mut().ok_or("plan has no setups")?;
    let auto = job.setups.is_empty();
    let mut used_offsets = job
        .setups
        .iter()
        .filter(|setup| setup.has_work_offset_override())
        .map(|setup| setup.work_offset.clone())
        .collect::<HashSet<_>>();
    let job_offset = settings::job_work_offset(job);
    let mut next_offset = job_offset.unwrap_or(WorkOffset::G54).number() as usize - 1;
    let mut normalized_setups = Vec::new();
    for (setup_index, document) in setups.iter_mut().enumerate() {
        let id = document["id"]
            .as_str()
            .ok_or("missing setup ID")?
            .to_owned();
        let side = document["side"]
            .as_str()
            .ok_or("missing setup side")?
            .to_owned();
        let mut setup = if auto {
            Setup {
                id: id.clone(),
                side,
                secondary_roughing: setup_index > 0
                    && document["operations"]
                        .as_array()
                        .is_some_and(|ops| ops.iter().any(|op| op["kind"] == "roughing")),
                ..Setup::default()
            }
        } else {
            job.setups
                .iter()
                .find(|setup| setup.id == id)
                .ok_or("invalid setup ID")?
                .clone()
        };
        let (workholding, source) = job.workholding_setting(Some(&setup));
        let offset_source = if setup.has_work_offset_override() {
            WorkOffsetSource::Override
        } else {
            let codes = WorkOffset::CODES;
            let inherited = job_offset.filter(|_| setup_index == 0);
            let offset = inherited
                .map(WorkOffset::code)
                .or_else(|| {
                    codes[next_offset..]
                        .iter()
                        .chain(&codes[..next_offset])
                        .copied()
                        .find(|offset| !used_offsets.contains(*offset))
                })
                .ok_or("no work offset is available for the setup")?;
            setup.work_offset = offset.into();
            used_offsets.insert(setup.work_offset.clone());
            if inherited.is_some() {
                WorkOffsetSource::Job
            } else {
                WorkOffsetSource::Auto
            }
        };
        let offset_number = setup.offset_number()?;
        next_offset = offset_number as usize % WorkOffset::CODES.len();
        setup.work_offset_source = Some(offset_source);
        document["work_offset"] = json!(setup.work_offset);
        document["work_offset_number"] = json!(offset_number);
        document["work_offset_source"] = json!(offset_source);
        normalized_setups.push(setup.clone());
        document["workholding"] = json!({"value":workholding,"source":source});
        let (under_part, source) = job.under_part_setting(Some(&setup));
        document["under_part"] = json!({"value":under_part,"source":source});
        fixtures::resolve(document, &job.fixtures, Some(workholding.into()), part)?;
        let frame = GeometryFrame {
            side: setup.side.clone(),
            origin_model: serde_json::from_value(document["origin_model"].clone())
                .map_err(|error| format!("setup origin: {error}"))?,
        };
        let transform = plan::setup_transform(document)?;

        let ops = document["operations"]
            .as_array_mut()
            .ok_or("setup has no operations")?;
        let templates = std::mem::take(ops);
        let roughing = templates.iter().find(|op| op["kind"] == "roughing");
        let mut entries = Vec::new();
        let mut auto_deburr = job
            .prefs
            .auto_chamfer
            .then(|| {
                templates
                    .iter()
                    .filter(|template| {
                        template["kind"] == "edge_chamfer"
                            && template["auto_deburr"] == true
                            && template["target_filter"] != "edgeSelection"
                    })
                    .cloned()
                    .map(|mut template| {
                        template["from_job_preference"] = json!(true);
                        template
                    })
                    .collect::<Vec<_>>()
            })
            .filter(|regions| !regions.is_empty());
        // A single stable preference-driven operation can cover several Z levels.
        let old_deburr_id = operation_id(&id, "edge_chamfer", &json!({"target_key":"job-deburr"}));
        if auto_deburr.is_none() {
            authored.remove(&old_deburr_id);
        }
        for (index, mut geometry) in templates.iter().cloned().enumerate() {
            if geometry["auto_deburr"] == true {
                if geometry["target_filter"] == "edgeSelection" {
                    continue;
                }
                let Some(regions) = auto_deburr.take() else {
                    continue;
                };
                geometry =
                    json!({"kind":"edge_chamfer","target_key":"job-deburr","regions":regions});
            }
            let kind = geometry["kind"]
                .as_str()
                .ok_or("missing operation kind")?
                .to_owned();
            let operation_id = operation_id(&id, &kind, &geometry);
            let mut operation = authored.remove(&operation_id).unwrap_or_default();
            operation.id = operation_id;
            operation.setup = id.clone();
            operation.kind = kind;
            operation.order.get_or_insert(index as u32);
            apply_workbench_targets(&mut geometry, &operation, &templates);
            operation_metadata::name_operation(&mut operation, &geometry);
            bind_operation(&mut geometry, &operation);
            entries.push((operation, geometry));
        }
        let mut user_ids = authored
            .values()
            .filter(|op| op.setup == id && (op.geometry.is_some() || op.targets.is_some()))
            .map(|op| op.id.clone())
            .collect::<Vec<_>>();
        user_ids.sort();
        for operation_id in user_ids {
            let mut operation = authored
                .remove(&operation_id)
                .expect("known user operation");
            operation.order.get_or_insert(entries.len() as u32);
            let selected = operation.targets.is_some()
                || operation
                    .geometry
                    .as_ref()
                    .is_some_and(|geometry| geometry.get("template").is_some());
            let mut geometry = match if selected {
                operation_targets::geometry(&operation, &templates)
            } else {
                settings::reframe_geometry(&operation, &frame, &transform)
                    .and_then(|source| user_geometry(&operation.kind, &source, roughing))
            } {
                Ok(geometry) => {
                    if !selected {
                        operation
                            .geometry_frame
                            .get_or_insert_with(|| frame.clone());
                    }
                    geometry
                }
                Err(error) => json!({"refusal": error}),
            };
            apply_workbench_targets(&mut geometry, &operation, &templates);
            operation_metadata::name_operation(&mut operation, &geometry);
            bind_operation(&mut geometry, &operation);
            entries.push((operation, geometry));
        }
        entries.sort_by(|(a, _), (b, _)| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
        for (operation, mut geometry) in entries {
            geometry["params"]["rigidTap"] = settings::rigid_tap_param(job.rigid_tapping());
            let status = if operation.enabled {
                "requested"
            } else {
                "disabled"
            };
            let outcome = json!({"id":operation.id, "setup":operation.setup, "kind":operation.kind, "name":operation.name, "status":status});
            if outcomes.insert(operation.id.clone(), outcome).is_some() {
                return Err("generated operation identities are ambiguous".into());
            }
            ops.push(geometry);
            job.operations.push(operation);
        }
    }
    let mut stale: Vec<_> = authored.into_values().collect();
    stale.sort_by(|a, b| a.id.cmp(&b.id));
    for mut operation in stale {
        if matches!(operation.kind.as_str(), "facing" | "wall_finish")
            && operation.geometry.is_none()
            && operation.targets.is_none()
            && operation.enabled
            && operation.overrides.is_empty()
            && setups.iter().any(|setup| setup["id"] == operation.setup)
        {
            continue;
        }
        operation_metadata::name_operation(&mut operation, &Value::Null);
        let status = if operation.enabled {
            "refused"
        } else {
            "disabled"
        };
        outcomes.insert(operation.id.clone(), json!({"id":operation.id, "setup":operation.setup, "kind":operation.kind, "name":operation.name, "status":status,
            "reason":"saved operation no longer matches the STEP geometry or a configured setup"}));
        job.operations.push(operation);
    }
    job.setups = normalized_setups;
    Ok(outcomes)
}

fn operation_id(setup: &str, kind: &str, geometry: &Value) -> String {
    let mut features: Vec<_> = geometry["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    features.sort_unstable();
    let target = geometry
        .get("edge_ids")
        .or_else(|| geometry.get("faces"))
        .or_else(|| {
            if kind == "spot" {
                None
            } else {
                geometry.get("target_key")
            }
        });
    let fingerprint = if let Some(target) = target {
        json!([
            features,
            geometry["diameter"],
            geometry["spec"],
            target,
            geometry["boundaries"]
        ])
    } else {
        json!([features, geometry["diameter"], geometry["spec"]])
    };
    let hash = format!("{:x}", Sha256::digest(fingerprint.to_string()));
    format!("{setup}-{kind}-{}", &hash[..16])
}

fn bind_operation(geometry: &mut Value, operation: &Operation) {
    geometry["id"] = json!(operation.id);
    geometry["kind"] = json!(operation.kind);
    geometry["name"] = json!(operation.name);
    geometry["enabled"] = json!(operation.enabled);
    if operation.geometry.is_some() || operation.targets.is_some() {
        geometry["user_authored"] = json!(true);
    }
}

fn user_geometry(kind: &str, source: &Value, roughing: Option<&Value>) -> Result<Value, String> {
    let object = source
        .as_object()
        .ok_or("user operation geometry must be an object")?;
    if let Some(refusal) = object.get("refusal").and_then(Value::as_str) {
        return Err(refusal.to_owned());
    }
    let mut geometry = json!({});
    let keys: &[&str] = match kind {
        "facing" => &["floor_z"],
        "holes" => &[
            "centers",
            "diameter",
            "top_z",
            "bore_top_z",
            "bottom_z",
            "bottom",
            "exit_clear_mm",
        ],
        "counterbore" => &["centers", "diameter", "top_z", "floor_z"],
        "slot" => &["a", "b", "width", "top_z", "floor_z", "bottom"],
        "roughing" | "parallel_finish" => {
            geometry = roughing
                .filter(|target| target.get("refusal").is_none())
                .ok_or("no qualified setup surface is available")?
                .clone();
            &["floor_z"]
        }
        _ => return Err("this operation kind cannot be authored directly".into()),
    };
    for (key, value) in object {
        if !keys.contains(&key.as_str()) {
            return Err(format!("unknown geometry field {key}"));
        }
        geometry[key] = value.clone();
    }
    if kind == "holes" && geometry["bore_top_z"].is_null() {
        geometry["bore_top_z"] = geometry["top_z"].clone();
    }
    Ok(geometry)
}

fn apply_workbench_targets(geometry: &mut Value, operation: &Operation, templates: &[Value]) {
    let Some(targets) = operation.overrides.get(operation_targets::WORKBENCH_TARGETS) else {
        return;
    };
    if geometry.get("refusal").is_some() {
        return;
    }
    if let Some(refusal) = targets["refusal"].as_str() {
        geometry["refusal"] = json!(refusal);
        return;
    }
    if let Some(selection) = targets.get("selection") {
        let resolved = serde_json::from_value(selection.clone())
            .map_err(|error| format!("Invalid operation targets: {error}"))
            .and_then(|selection| operation_targets::retarget(operation, geometry, templates, selection));
        match resolved {
            Ok(selected) => *geometry = selected,
            Err(refusal) => geometry["refusal"] = json!(refusal),
        }
        return;
    }
    let Some(selected) = targets["features"]
        .as_array()
        .filter(|selected| !selected.is_empty())
    else {
        return;
    };
    let Some(features) = geometry["features"].as_array() else {
        geometry["refusal"] = json!("This operation cannot isolate the selected features.");
        return;
    };
    if !selected.iter().all(|id| features.contains(id)) {
        geometry["refusal"] =
            json!("The selected features do not match this setup's operation geometry.");
        return;
    }
    if selected.len() == features.len() {
        return;
    }
    let Some(centers) = geometry["centers"]
        .as_array()
        .filter(|centers| centers.len() == features.len())
    else {
        geometry["refusal"] = json!("This operation cannot isolate a subset of its features.");
        return;
    };
    let (features, centers): (Vec<_>, Vec<_>) = features
        .iter()
        .zip(centers)
        .filter(|(feature, _)| selected.contains(feature))
        .map(|(feature, center)| (feature.clone(), center.clone()))
        .unzip();
    geometry["features"] = json!(features);
    geometry["centers"] = json!(centers);
}
