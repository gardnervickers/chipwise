//! The configuration layer: the editable job a host or the workbench changes
//! through settings, and its adapter to the native CAM planner. No HTTP; the
//! server is one client of it.
//!
//! Native hosts use [crate::Document::apply] to submit an [Edit] and
//! [crate::Document::resolve] to inspect effective options and geometry
//! after planning that document. [commands] and [owned_settings] expose
//! the same method and option metadata used by the workbench.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
};

mod bulk_feeds;
pub mod catalog;
mod compat;
mod edits;
mod resolve;
pub use chipwise_cam::{
    GeometryChain, OpenClosure, Orientation, TargetFilter,
    authoring::{Command, CommandId, Method, commands, owned_settings},
    finish_selection::{AvoidSpec, BoundarySource, BoundarySpec, HeightSpec},
    spec::{Setting, Unit, ValueKind, heights, settings},
};
pub use chipwise_camcore::select::{Avoid, AvoidGeometry, ToolContainment};
pub use edits::{Applied, Edit, OptionValue};
pub use resolve::{OptionSource, ResolvedOperation, ResolvedOption};
mod setups;

#[cfg(test)]
mod tests;
mod tool_library;
pub use tool_library::{operation_stickout_max, validate_shop_tool};

use chipwise_cam::{
    BarAxis, Bounds, Coolant, Fixtures, Job, Operation, OperationTargets, Origin, OriginXY,
    OriginZ, Part, Planned, Reference, Setup, SetupFixture, Size, Stock, StockAccuracy, authoring,
    cutting,
    feature_groups::{self, GroupOverride},
    spec::{self, OpKind, adaptive, settings as fields},
};
use chipwise_post::WorkOffset;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

const OPERATION_NAME_LIMIT: usize = 160;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Draft {
    pub engine: Job,
    pub settings: Value,
    pub fixtures: Value,
    #[serde(default)]
    pub ops: BTreeMap<String, OpEdit>,
    #[serde(default)]
    pub setup_fixtures: BTreeMap<String, String>,
    /// Authored origin, work offset and note of each setup after the first,
    /// in client keys. The first setup's origin and offset are the job settings.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub setup_settings: BTreeMap<String, Value>,
    #[serde(default)]
    deleted: BTreeSet<String>,
    #[serde(default)]
    pub accepted: BTreeSet<String>,
    /// Checked stock decisions for each setup. New region keys have a `region:`
    /// prefix. Older files may have setup-wide keys here or in `accepted`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub stock_reviews: BTreeMap<String, BTreeSet<String>>,
    /// Saved operations that did not plan from the job file they were
    /// loaded with. Each stays listed, refused, until it plans or is deleted.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    unloaded: BTreeSet<String>,
    /// Native IDs in the captured automatic shop tool pool. Older saved jobs
    /// may instead carry their last pool in the engine's restricted library.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shop_tool_pool: Option<Vec<String>>,
    /// The server's current shop projections for explicit capture or selection.
    #[serde(skip)]
    pub shop_tools: Vec<Value>,
}

/// Why an unmatched operation is listed without a toolpath.
pub const UNLOADED_REASON: &str =
    "The part, setup or preceding cuts no longer produce this operation.";

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct OpEdit {
    pub name: Option<String>,
    pub kind: Option<String>,
    pub params: Map<String, Value>,
    pub tool_id: Option<String>,
    pub duplicate_of: Option<String>,
    ordered: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub enabled_edited: bool,
}

/// Read a saved workbench draft of any supported job version. Its engine
/// job goes through the same reader as a standalone job file.
pub fn read_draft(mut file: Value) -> Result<Draft, authoring::JobFileError> {
    let engine = file
        .get_mut("engine")
        .filter(|engine| engine.is_object())
        .map(Value::take)
        .ok_or_else(|| authoring::JobFileError::Malformed("missing engine job".into()))?;
    let engine = authoring::read_job_value(engine)?;
    file["engine"] = serde_json::to_value(&engine)
        .map_err(|error| authoring::JobFileError::Malformed(error.to_string()))?;
    let mut draft: Draft = serde_json::from_value(file)
        .map_err(|error| authoring::JobFileError::Malformed(error.to_string()))?;
    // Draft metadata cannot replace the engine's saved roughing method.
    // Check before stamping so a conflict cannot quietly change the plan.
    for op in &draft.engine.operations {
        if let Some(kind) = draft.ops.get(&op.id).and_then(|edit| edit.kind.as_deref()) {
            let kind = catalog::display_kind_id(kind);
            if (op.kind == OpKind::Roughing || kind == adaptive::KIND)
                && op.method.as_deref() != Some(kind)
            {
                return Err(authoring::JobFileError::Malformed(format!(
                    "Operation {} has conflicting roughing methods.",
                    op.id
                )));
            }
        }
    }
    if draft.settings["tools"]["shopOnly"] == true
        && draft.shop_tool_pool.is_none()
        && draft.engine.tools.restrict
    {
        draft.shop_tool_pool = Some(draft.engine.tools.allowed.clone());
    }
    draft.stamp_authoring();
    // A saved selection without a snapshot adopts the library recipe once.
    // Never turn a previous calculation or a rendered tool ID into a choice.
    let mut catalog = None;
    for op in &mut draft.engine.operations {
        if let Some(recipe) = op.recipe {
            recipe
                .validate()
                .map_err(authoring::JobFileError::Malformed)?;
            continue;
        }
        if let Some(id) = draft
            .ops
            .get(&op.id)
            .and_then(|edit| edit.tool_id.as_deref())
            .or_else(|| {
                op.overrides
                    .get(fields::TOOL.native)
                    .and_then(Value::as_str)
            })
        {
            let tools = catalog.get_or_insert_with(|| {
                chipwise_cam::effective_tool_library(&Job {
                    tool_library: draft.engine.tool_library.clone(),
                    ..Job::default()
                })
            });
            let tools = tools
                .as_ref()
                .map_err(|e| authoring::JobFileError::Malformed(e.clone()))?;
            op.recipe = selected_recipe(tools, id).map_err(authoring::JobFileError::Malformed)?;
        }
    }
    Ok(draft)
}

fn selected_recipe(catalog: &Value, id: &str) -> Result<Option<cutting::CutRecipe>, String> {
    let number = id
        .strip_prefix('T')
        .and_then(|digits| digits.parse::<u64>().ok());
    catalog["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|tool| tool["id"] == id || number.is_some_and(|n| tool["number"] == n))
        .map(cutting::CutRecipe::for_tool)
        .transpose()
}

impl Draft {
    /// Job preferences currently applied by the planner, including edits
    /// that have not gone through planning yet.
    pub fn operation_preferences(&self) -> Result<chipwise_cam::JobPreferences, serde_json::Error> {
        compat::operation_preferences(&self.settings)
    }

    pub fn new(filename: &str, sha: &str) -> Self {
        let mut engine = Job::default();
        engine.coolant = Coolant::Off;
        engine.step.filename = filename.to_owned();
        engine.step.sha256 = sha.to_owned();
        let tools = cutting::default_library()["tools"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        Self {
            settings: json!({
                "material":engine.material,
                "machine":{"profileId":engine.machine},
                "post":engine.postprocessor,
                "coolant":engine.coolant,
                "stock":{"mode":"offset","sides":2.,"top":1.,"bottom":1.},
                "prefs":{"cutDirection":"climb","autoChamfer":false,"plasticFinish":false,"keepOperationOrder":true,
                    "finishAllowance":engine.prefs.finish_allowance},
                "tools":{"restrict":false,"shortestStickout":false,
                    "allowed":tools.iter().filter_map(|tool| tool["id"].as_str()).collect::<Vec<_>>()},
                "simulation":{"tolerance":engine.finish_tolerance_mm,"accuracy":engine.stock_accuracy}
            }),
            engine,
            fixtures: json!({"items":[]}),
            ops: BTreeMap::new(),
            setup_fixtures: BTreeMap::new(),
            setup_settings: BTreeMap::new(),
            deleted: BTreeSet::new(),
            accepted: BTreeSet::new(),
            stock_reviews: BTreeMap::new(),
            unloaded: BTreeSet::new(),
            shop_tool_pool: None,
            shop_tools: Vec::new(),
        }
    }

    pub fn is_deleted(&self, id: &str) -> bool {
        self.deleted.contains(id)
    }

    pub fn ordered_operations(&self, setup: &str) -> Vec<&Operation> {
        let mut operations = self
            .engine
            .operations
            .iter()
            .filter(|op| op.setup == setup && !self.is_deleted(&op.id))
            .collect::<Vec<_>>();
        operations.sort_by_key(|op| op.order.unwrap_or(u32::MAX));
        operations
    }

    /// Project the draft's settings and edits into the native job.
    pub fn prepare(&self, part: &Part) -> Result<Job, String> {
        self.prepare_job(part)
    }

    /// The setup and operation list comes only from the document.
    pub fn prepare_for_plan(&self, part: &Part) -> Result<Job, String> {
        self.prepare(part)
    }

    /// Cutting values for an explicit, one-shot calculator request. Only
    /// expose fields this operation accepts. Pinned milling increments already
    /// constrain the calculator and must not be reset by the resulting edit.
    pub fn calculate_cut(
        &self,
        part: &Part,
        id: &str,
        registry: &chipwise_cam::engine::NextRegistry,
    ) -> Result<Vec<Value>, String> {
        let job = self.prepare(part)?;
        let op = chipwise_cam::Planner::default().calculate_cut(part, job, id, registry)?;
        let cut = op.calculated.as_ref().ok_or("Missing calculator result.")?;
        let mut values = Vec::new();
        for field in [
            &fields::SPINDLE_RPM,
            &fields::FEED,
            &fields::PLUNGE,
            &fields::STEPDOWN,
            &fields::STEPOVER,
            &fields::RADIAL_PASSES,
        ] {
            if !supports_parameter(op.kind.as_str(), field.native) {
                continue;
            }
            if [fields::STEPDOWN.native, fields::STEPOVER.native].contains(&field.native)
                && op.overrides.contains_key(field.native)
            {
                continue;
            }
            let value = &cut[field.native];
            if !value.as_f64().is_some_and(|v| v > 0.0 && v.is_finite()) {
                continue;
            }
            values.push(json!({"key":field.client, "label":field.label,
                "unit":catalog::unit(field.client), "value":value}));
        }
        if values.is_empty() {
            return Err("This operation has no applicable cutting values.".into());
        }
        Ok(values)
    }

    fn prepare_job(&self, part: &Part) -> Result<Job, String> {
        let mut job = self.engine.clone();
        let settings = &self.settings;
        validate_settings(settings)?;
        if let Some(tolerance) = settings["simulation"]["tolerance"].as_f64() {
            job.finish_tolerance_mm = tolerance;
        }
        job.stock_accuracy = stock_accuracy(settings)?;
        job.material = string(&settings["material"], "material")?.into();
        // A part opened empty has no machine until one is picked, and plans
        // no setup without one.
        job.machine = match &settings["machine"]["profileId"] {
            Value::Null if job.setups.is_empty() => job.machine,
            Value::Null => {
                return Err("Pick a machine for this job before planning its setups".into());
            }
            profile => cutting::machine_profile(string(profile, "machine.profileId")?)?.name,
        };
        job.postprocessor = string(&settings["post"], "post")?.into();
        crate::post::lookup(&job.postprocessor)?;
        job.coolant = if settings["coolant"].is_null() {
            Coolant::default()
        } else {
            serde_json::from_value(settings["coolant"].clone())
                .map_err(|_| "coolant must be auto, flood, mist, air or off")?
        };
        // Job settings own the coolant mode. Preserve authored output mappings.
        job.post_options.coolant = None;

        // Each setup owns its zero and work offset (its setup settings).
        job.post_options.work_offset = None;
        job.stock = native_stock(&settings["stock"], part.bbox)?;
        let workholding = settings.get("workholding");
        let legacy_job_mode = job.workholding.is_none() && workholding.is_some();
        if let Some(choice) = workholding {
            job.workholding = Some(native_workholding(choice)?);
        }
        // A setup's rotary line comes from its own setting, resolved on the part.
        for setup in &mut job.setups {
            setup.fixture_clearance = match self
                .setup_settings
                .get(&setup.id)
                .map(|values| &values["fixtureClearance"])
                .filter(|value| !value.is_null())
            {
                Some(value) => Some(setup_fixture_clearance(value)?),
                None => None,
            };
            setup.vise = match self
                .setup_settings
                .get(&setup.id)
                .map(|values| &values["vise"])
                .filter(|value| value.is_object())
            {
                Some(value) => Some(setup_vise(value)?),
                None => None,
            };
            setup.rotary_axis = match self
                .setup_settings
                .get(&setup.id)
                .map(|values| &values["rotaryAxis"])
                .filter(|value| !value.is_null())
            {
                Some(value) => Some(chipwise_cam::rotary_plan::rotary_line(part, value)?),
                None => None,
            };
        }
        // Authored values replace the fallbacks the last plan stored.
        let mut authored = BTreeSet::new();
        for setup in &mut job.setups {
            let Some(values) = self.setup_settings.get(&setup.id) else {
                continue;
            };
            if let Some(origin) = values.get("origin") {
                setup.origin = compat::configure_origin(native_origin(origin)?, origin)?;
            }
            if let Some(offset) = values["wcs"].as_str() {
                setup.work_offset = offset.into();
                authored.insert(offset.to_owned());
            }
        }
        // Older workbench files used one offset for every setup. Keep distinct
        // saved assignments and have the engine allocate any duplicates, and
        // reallocate an assigned offset that a setup's authored offset now uses.
        let mut used_offsets = BTreeSet::new();
        for (index, setup) in job.setups.iter_mut().enumerate() {
            let own = self
                .setup_settings
                .get(&setup.id)
                .is_some_and(|values| values["wcs"].is_string());
            if !setup.work_offset.is_empty()
                && (!own && authored.contains(&setup.work_offset)
                    || !used_offsets.insert(setup.work_offset.clone()))
            {
                setup.work_offset.clear();
            }
            if index == 0 && legacy_job_mode {
                // Older workbench files can carry a stale copy of their primary
                // fixture after using the job picker.
                setup.fixture = None;
            } else if let Some(fixture) = self.setup_fixtures.get(&setup.id) {
                setup.fixture = Some(setup_fixture(fixture)?);
            } else if legacy_job_mode {
                // A previous plan can have copied the job default into a setup.
                setup.fixture = None;
            }
        }
        let primary = job.setups.first().cloned().unwrap_or_default();
        let frame = chipwise_cam::plan::setup_coordinates(part.bbox, &job.stock, &primary)?;
        job.fixtures = native_fixtures(&self.fixtures)?;
        if !job.setups.is_empty() {
            let ids = job
                .setups
                .iter()
                .map(|setup| setup.id.as_str())
                .collect::<BTreeSet<_>>();
            for item in self.fixtures["items"].as_array().into_iter().flatten() {
                if let Some(unknown) = fixture_setups(item)?
                    .into_iter()
                    .find(|id| !ids.contains(id))
                {
                    return Err(format!(
                        "fixture {} names unknown setup {unknown}",
                        item["id"]
                    ));
                }
            }
        }
        job.fixtures.validate_for_setup(
            part.bbox,
            &frame,
            Some(job.effective_workholding(Some(&primary)).into()),
        )?;

        let mut job = compat::apply_job_settings(job, settings)?;
        if settings["prefs"]["keepOperationOrder"].is_null() {
            job.prefs.keep_operation_order = true;
        }
        if settings["tools"]["shopOnly"] == true {
            let pool = self
                .shop_tool_pool
                .as_ref()
                .ok_or("Capture the shop tools for this job before planning.")?;
            let catalog = self.tool_catalog()?;
            let mut allowed: BTreeSet<_> = pool.iter().cloned().collect();
            // A restriction applies to automatic choices. Preserve explicit
            // assignments even when the source was removed or the pool refreshed.
            allowed.extend(job.operations.iter().filter_map(|op| {
                let id = self
                    .ops
                    .get(&op.id)
                    .and_then(|edit| edit.tool_id.as_deref())
                    .or_else(|| {
                        op.overrides
                            .get(fields::TOOL.native)
                            .and_then(Value::as_str)
                    })?;
                catalog::rows(&catalog["tools"]).find(|tool| {
                    tool["id"] == id
                        || id
                            .strip_prefix('T')
                            .and_then(|number| number.parse::<u64>().ok())
                            .is_some_and(|number| tool["number"] == number)
                })?["id"]
                    .as_str()
                    .map(str::to_owned)
            }));
            job.tools.restrict = true;
            job.tools.allowed = allowed.into_iter().collect();
        }
        if job.tools.restrict {
            let available = chipwise_cam::effective_tool_library(&job)?;
            for id in &job.tools.allowed {
                let number = id
                    .strip_prefix('T')
                    .and_then(|text| text.parse::<u64>().ok());
                if !available["tools"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|tool| {
                        tool["id"] == *id
                            || number.is_some_and(|n| tool["number"].as_u64() == Some(n))
                    })
                {
                    return Err("The tool selection includes a cutter outside the library.".into());
                }
            }
        }

        for op in &mut job.operations {
            clear_cut(op);
            // The planner reads a switched-off suggestion's status so it
            // shapes the targets it shaped in the plan that switched it off.
            if !self.switched_off(op) {
                op.status = None;
            }
            if op.enabled {
                op.reason = None;
            }
            op.regions.clear();
            if self.is_deleted(&op.id) {
                op.enabled = false;
            }
            if let Some(edit) = self.ops.get(&op.id) {
                apply_op_edit(op, edit, settings)?;
                carry_refused_options(op, edit);
            }
            // A hidden generated operation remains in the engine job to suppress
            // its template. It must no longer supply geometry to a live consumer.
            if let Some(source) = op
                .chain_source()
                .filter(|id| self.is_deleted(id))
                .map(str::to_owned)
            {
                op.unresolved_targets
                    .get_or_insert_with(Default::default)
                    .chain_source = Some(source);
            }
            resolve_linked_picks(op, &job.setups, part)?;
            chipwise_cam::finish_selection::normalize_slopes(&mut op.overrides);
        }
        // A stock that cannot hold the part, such as a bar too short for it
        // and its stick-out from the chuck, is refused here rather than
        // left for every operation's plan to fail on. A picked stock body
        // replaces it when the job is planned.
        if job.bodies.stock.is_none() {
            let stock = chipwise_cam::rotary_plan::held_stock(&job, part)?;
            stock.bounds(part.bbox)?;
            // A vise grip the setup's stock cannot take is refused with the
            // range it can, rather than left for planning to fail on.
            for setup in &job.setups {
                if let Some(vise) = &setup.vise {
                    let frame = chipwise_cam::plan::setup_coordinates(part.bbox, &stock, setup)?;
                    vise.check_grip(frame.stock.max[2] - frame.stock.min[2])?;
                }
            }
        }
        Ok(job)
    }

    /// Omit operation results when saving a draft without a current plan.
    pub fn omit_operation_results(&mut self) {
        self.unloaded.clear();
        for index in 0..self.engine.operations.len() {
            // Disabled suggestions can still shape other operations on reopen.
            let switched_off = self.switched_off(&self.engine.operations[index]);
            let op = &mut self.engine.operations[index];
            if !switched_off {
                op.status = None;
                op.reason = None;
            }
            clear_cut(op);
            op.regions.clear();
            op.tool_ids.clear();
            op.planned_order = None;
        }
    }

    pub fn reconcile(&mut self, planned: &Planned) {
        let mut engine = planned.job.clone();
        engine.post_options = self.engine.post_options.clone();
        if self.engine.workholding.is_none()
            && self.settings.get("workholding").is_some()
            && let Some(primary) = engine.setups.first()
        {
            // Keep the migrated job mode on subsequent edits and restores.
            self.setup_fixtures.remove(&primary.id);
        }
        let previous: BTreeMap<_, _> = self
            .engine
            .operations
            .iter()
            .map(|op| (&op.id, op))
            .collect();
        engine.operations = planned
            .job
            .operations
            .iter()
            .map(|result| {
                let mut op = result.clone();
                // Geometry restrictions passed to the engine are derived from the raw
                // edits. Keep their unfiltered templates so resetting edits is reversible.
                if let Some(before) = previous.get(&op.id) {
                    op.targets.clone_from(&before.targets);
                    op.geometry = before.geometry.clone();
                    op.geometry_frame = before.geometry_frame.clone();
                    op.overrides = before.overrides.clone();
                    op.group_overrides.clone_from(&before.group_overrides);
                    op.unresolved_targets.clone_from(&before.unresolved_targets);
                    if self.is_deleted(&op.id) {
                        op.enabled = before.enabled;
                    }
                } else {
                    // A suggested operation has no pins yet. What the planner
                    // left in its overrides (resolved heights) was computed.
                    op.overrides = Map::new();
                }
                op
            })
            .collect();
        for setup in &mut engine.setups {
            let Some(before) = self
                .engine
                .setups
                .iter()
                .find(|before| before.id == setup.id)
            else {
                continue;
            };
            let values = self.setup_settings.get(&setup.id);
            // A computed rotary zero must follow a stock edit or reversal.
            // Keep the underlying choice, never pin the resolved STEP point.
            if values.is_some_and(|v| v.get("origin").is_some())
                || !setup.three_axis
                    && (setup.rotary_axis.is_some() || matches!(engine.stock, Stock::Round { .. }))
            {
                setup.origin = before.origin;
            }
            if values.is_some_and(|v| v.get("wcs").is_some()) {
                setup.work_offset.clone_from(&before.work_offset);
            }
        }
        // A row belongs to the document until the operator deletes it.
        // An edit or reimport may leave it unmatched. Preserve its inputs,
        // inclusion and position independently of its ID or previous status.
        let planned_ids: BTreeSet<_> = engine.operations.iter().map(|op| op.id.clone()).collect();
        let mut unloaded = BTreeSet::new();
        for before in &self.engine.operations {
            if planned_ids.contains(&before.id) {
                continue;
            }
            let mut op = before.clone();
            if self.is_deleted(&before.id) {
                op.enabled = false;
            } else {
                unloaded.insert(before.id.clone());
            }
            op.status = Some(if op.enabled { "refused" } else { "disabled" }.into());
            if op.enabled {
                op.reason = Some(UNLOADED_REASON.into());
            }
            op.tool_ids.clear();
            clear_cut(&mut op);
            op.regions.clear();
            engine.operations.push(op);
        }
        self.unloaded = unloaded;
        if !self.settings["machine"]["profileId"].is_null() {
            self.settings["machine"]["profileId"] = json!(engine.machine);
        }
        self.settings["prefs"]["keepOperationOrder"] = json!(engine.prefs.keep_operation_order);
        self.engine = engine;
        self.stamp_authoring();
    }

    /// Whether the last plan, rather than the operator, switched this
    /// suggested operation off. An operation disabled by hand in a job file
    /// still carries the status of the plan that last ran it.
    pub fn switched_off(&self, op: &Operation) -> bool {
        chipwise_cam::switched_off(op)
            && !self.is_deleted(&op.id)
            && !self.ops.get(&op.id).is_some_and(|edit| edit.enabled_edited)
    }

    /// Record each operation's command and method from the workbench kind
    /// chosen for it, or from its dispatch kind.
    pub fn stamp_authoring(&mut self) {
        for op in &mut self.engine.operations {
            let chosen = self.ops.get(&op.id).and_then(|edit| edit.kind.as_deref());
            authoring::stamp(op, chosen);
        }
    }

    /// The command and method an operation is edited as, after a kind
    /// chosen in this edit.
    fn authored_method(
        &self,
        op_id: &str,
        chosen: Option<&str>,
    ) -> Option<(OpKind, authoring::CommandId, &'static authoring::Method)> {
        let op = self.engine.operations.iter().find(|op| op.id == op_id)?;
        let chosen = chosen.or_else(|| self.ops.get(op_id)?.kind.as_deref());
        let (command, method) = authoring::derive_method_with(op, chosen)?;
        Some((op.kind, command, method))
    }

    /// Check the options an add or edit request pins against the declared
    /// settings of the operation's method. Only fields the request touches
    /// are reported, so an earlier saved value never blocks another edit.
    pub fn check_options(
        &self,
        action: &str,
        op_id: Option<&str>,
        body: &Value,
    ) -> Result<(), Vec<authoring::OptionError>> {
        let Some(params) = body.get("params").and_then(Value::as_object) else {
            return Ok(());
        };
        let chosen = body.get("kind").and_then(Value::as_str);
        let method = match action {
            "add" => chosen.and_then(|client| {
                let (command, method) = authoring::method_for_client(client)?;
                let kind = native_kind(client).parse().ok()?;
                Some((kind, command, method))
            }),
            "edit" => op_id.and_then(|id| self.authored_method(id, chosen)),
            _ => None,
        };
        let Some((kind, command, method)) = method else {
            return Ok(());
        };
        let mut pinned = op_id
            .and_then(|id| self.ops.get(id))
            .filter(|_| chosen.is_none())
            .map(|edit| edit.params.clone())
            .unwrap_or_default();
        let mut touched = BTreeSet::new();
        let mut submitted = BTreeMap::new();
        for (stored, value) in params {
            let setting = value.get("value").unwrap_or(value);
            let key = measurement_key(client_param(stored), setting);
            if let Some(other) = companion_key(key) {
                if submitted.contains_key(other) || submitted.contains_key(key) {
                    return Err(vec![authoring::OptionError {
                        field: stored.clone(),
                        reason: "Choose either a measurement or a number for this field.".into(),
                    }]);
                }
                pinned.remove(other);
                submitted.insert(key, stored);
            }
            // A calculated value or a cleared finish limit removes the pin.
            if value["source"] == "calc" && value.get("value").is_none()
                || is_finish_setting(key) && setting.is_null()
            {
                pinned.remove(key);
                continue;
            }
            touched.insert(key.to_owned());
            touched.insert(stored.clone());
            pinned.insert(key.into(), setting.clone());
        }
        let slopes = [fields::SLOPE_MIN.client, fields::SLOPE_MAX.client];
        let errors: Vec<_> =
            authoring::validate_options_for_kind(kind, command, method.id, &pinned)
                .err()
                .unwrap_or_default()
                .into_iter()
                .filter(|error| {
                    touched.contains(&error.field)
                        || slopes.contains(&error.field.as_str())
                            && slopes.iter().any(|slope| touched.contains(*slope))
                })
                .map(|mut error| {
                    if let Some(key) = submitted.get(error.field.as_str()) {
                        error.field = (*key).clone();
                    }
                    error
                })
                .collect();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    /// A pinned cutter side changes wall finishing to profile cutting. Removing
    /// a common depth can also make previously compatible picks disagree.
    /// Hosts need the same setup geometry as for an explicit pick in either case.
    pub fn edits_contour_depth(&self, id: &str, body: &Value) -> bool {
        if body.get("targets").is_some() {
            return false; // Replacing or clearing picks is checked separately.
        }
        let Ok(index) = self.operation_index(id) else {
            return false;
        };
        let op = &self.engine.operations[index];
        if op.kind != OpKind::OutsideProfile
            || !op.targets.as_ref().is_some_and(|t| {
                t.face_contours.is_some()
                    || t.chain_source.is_some()
                    || !t.chains.is_empty()
                    || !t.faces.is_empty()
                    || !t.face_references.is_empty()
                    || !t.features.is_empty()
            })
        {
            return false;
        }
        body["reset"] == "all"
            || [&fields::SIDE, &fields::FLOOR_Z, &fields::HEIGHTS]
                .iter()
                .any(|field| {
                    body["params"].get(field.client).is_some()
                        || body["params"].get(field.native).is_some()
                        || body["reset"].as_array().is_some_and(|keys| {
                            keys.iter()
                                .any(|key| key == field.client || key == field.native)
                        })
                })
    }

    pub fn edit(
        &mut self,
        action: &str,
        op_id: Option<&str>,
        body: &Value,
        prior: Option<&Planned>,
        part: &Part,
    ) -> Result<Value, String> {
        object(body, "request")?;
        if action == "copy_shop_tool" {
            return self.add_shop_tool(body);
        }
        if body.get("shopTool").is_some() || body.get("shopSnapshot").is_some() {
            if action != "edit" || body.get(fields::TOOL.client).is_some() {
                return Err(
                    "Select either a job tool or a shop tool on an existing operation.".into(),
                );
            }
            let operation = op_id.ok_or("missing operation ID")?;
            let mut next = self.clone();
            let tool = next.select_shop_tool(operation, body)?;
            let mut edit = body.clone();
            let fields = edit.as_object_mut().expect("validated edit object");
            fields.remove("shopTool");
            fields.remove("shopSnapshot");
            fields.insert(fields::TOOL.client.into(), json!(tool));
            let result = next.edit(action, op_id, &edit, prior, part)?;
            *self = next;
            return Ok(result);
        }
        for key in ["roughing_planner", "strategy"] {
            if body["params"].get(key).is_some() {
                return Err(format!("Unknown option {key}."));
            }
        }
        if let Some(groups) = body.get("groupOverrides") {
            if action != "edit" {
                return Err("Set geometry group overrides on an existing operation.".into());
            }
            if body.as_object().is_some_and(|fields| {
                fields
                    .keys()
                    .any(|key| key != "groupOverrides" && key != "rev")
            }) {
                return Err(
                    "Edit geometry group overrides separately from other operation settings."
                        .into(),
                );
            }
            let id = op_id.ok_or("missing operation ID")?;
            self.replace_group_overrides(id, groups, prior, part)?;
            return Ok(json!({"opId":id}));
        }
        let result = match action {
            "settings" => {
                let machine = &body["machine"];
                if ["select", "shopId", "shopName"]
                    .iter()
                    .any(|&key| machine.get(key).is_some())
                {
                    return Err("Choose the saved machine through the Shop".into());
                }
                if let Some(profile) = machine.get("profileId")
                    && *profile != self.settings["machine"]["profileId"]
                    && let Some(previous) = self.settings["machine"].as_object_mut()
                {
                    previous.remove("rotarySign");
                    if previous.remove("shopId").is_some() {
                        previous.remove("shopName");
                        previous.retain(|field, _| !compat::machine_field(field));
                    }
                }
                if body.get("origin").is_some() || body.get("wcs").is_some() {
                    return Err(
                        "A setup's zero and work offset are set on the setup, not the job".into(),
                    );
                }
                if body["prefs"]["finishAllowance"].is_object()
                    && !self.settings["prefs"]["finishAllowance"].is_object()
                {
                    let previous = self.settings["prefs"]["finishAllowance"].as_f64();
                    self.settings["prefs"]["finishAllowance"] = previous.map_or_else(
                        || json!(chipwise_cam::JobPreferences::default().finish_allowance),
                        |mm| json!({"walls":mm,"floors":mm}),
                    );
                }
                let shop_only = body["tools"]["shopOnly"] == true;
                let refresh = body["refreshShopTools"] == true;
                if refresh && !shop_only {
                    return Err(
                        "Enable only shop tools when refreshing the captured tool pool.".into(),
                    );
                }
                if shop_only && (refresh || self.shop_tool_pool.is_none()) {
                    self.capture_shop_tool_pool()?;
                }
                let patch;
                let settings = if body.get("refreshShopTools").is_some() {
                    patch = {
                        let mut patch = body.clone();
                        patch
                            .as_object_mut()
                            .expect("validated settings")
                            .remove("refreshShopTools");
                        patch
                    };
                    &patch
                } else {
                    body
                };
                merge(&mut self.settings, settings);
                if let Some(material) = body["material"].as_str() {
                    if !cutting::catalog()["materials"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|entry| entry["name"] == material)
                    {
                        return Err(format!("unknown material {material:?}"));
                    }
                }
                object(&self.settings["prefs"], "prefs")?;
                if let Some(choice) = body.get("workholding") {
                    self.engine.workholding = Some(native_workholding(choice)?);
                    if let Some(primary) = self.engine.setups.first_mut() {
                        primary.fixture = None;
                        self.setup_fixtures.remove(&primary.id);
                    }
                }
                self.prepare(part)?;
                json!({})
            }
            "fixtures" => {
                let previous = std::mem::replace(&mut self.fixtures, body.clone());
                if let Err(reason) = self.prepare(part) {
                    self.fixtures = previous;
                    return Err(reason);
                }
                json!({})
            }
            "tool" => self.save_tool(op_id.ok_or("missing tool ID")?, body)?,
            "add" => {
                let kind = string(&body["kind"], "kind")?;
                if spec::picker::withdrawn(kind) {
                    return Err(spec::picker::WITHDRAWN_REASON.into());
                }
                let native_kind = native_kind(kind);
                if !supports_kind(native_kind) {
                    return Err(chipwise_cam::unavailable_operation_reason(native_kind)
                        .map_or_else(
                            || format!("{kind} has no native machining operation."),
                            str::to_owned,
                        ));
                }
                let setup = self.setup(string(&body["setup"], "setup")?)?.id.clone();
                let after = optional_text(body, "after")?;
                let before = optional_text(body, "before")?;
                let id = Uuid::new_v4().to_string();
                let name =
                    self.available_operation_name(&catalog::operation_name(kind, &Value::Null), "");
                let edit = OpEdit {
                    kind: Some(kind.into()),
                    ..OpEdit::default()
                };
                let targets = decode_targets(body.get("targets").unwrap_or(&json!({})))?;
                let mut operation = Operation {
                    id: id.clone(),
                    name,
                    setup,
                    targets: Some(targets),
                    ..Operation::new(
                        native_kind
                            .parse()
                            .map_err(|error: spec::UnknownOpKind| error.to_string())?,
                    )
                };
                if operation.kind == OpKind::Roughing {
                    authoring::stamp(&mut operation, Some(kind));
                }
                self.insert(operation, edit, after, before)?;
                self.edit_op(Some(part), &id, body)?;
                // Automatic filters remain authorable and resolve with the plan.
                // Check explicit geometry picks before committing the new operation.
                if body["targets"]["empty"] != true
                    && has_explicit_targets(&body["targets"])
                    && let Some(plan) = prior
                {
                    plan.validate_target_edit(self.prepare(part)?, &id, part)?;
                }
                json!({"opId":id})
            }
            "bulk_feeds" => self.bulk_feeds(body)?,
            "edit" => {
                let id = op_id.ok_or("missing operation ID")?;
                let notice = self.edit_op(Some(part), id, body)?;
                if body["targets"]["empty"] != true
                    && (has_targets(&body["targets"]) || self.edits_contour_depth(id, body))
                    && let Some(plan) = prior
                {
                    plan.validate_target_edit(self.prepare(part)?, id, part)?;
                }
                json!({"opId":id,"notice":notice})
            }
            "delete" => {
                let id = op_id.ok_or("missing operation ID")?;
                // Consumers retain the missing source ID for repair. The resolver
                // refuses the affected selections, including indirect dependents.
                let index = self.operation_index(id)?;
                if is_authored(&self.engine.operations[index]) {
                    self.engine.operations.remove(index);
                    self.ops.remove(id);
                } else {
                    self.deleted.insert(id.into());
                }
                json!({})
            }
            "duplicate" => {
                let id = op_id.ok_or("missing operation ID")?;
                let index = self.operation_index(id)?;
                let mut op = self.engine.operations[index].clone();
                if spec::picker::withdrawn_kind(op.kind) {
                    return Err(spec::picker::WITHDRAWN_REASON.into());
                }
                validate_op_selections(&op, self.ops.get(id), Some(part))?;
                let mut edit = self.ops.get(id).cloned().unwrap_or_default();
                edit.duplicate_of = Some(id.into());
                let source = catalog::operation_display_name(Some(self), &op, &Value::Null);
                let name = self.available_operation_name(&source, " copy");
                op = op.copy_for_insert();
                op.name.clone_from(&name);
                if edit.name.is_some() {
                    edit.name = Some(name);
                }
                op.id = Uuid::new_v4().to_string();
                let new_id = op.id.clone();
                self.insert(op, edit, Some(id), None)?;
                json!({"opId":new_id})
            }
            "reorder" => {
                let setup = string(&body["setup"], "setup")?;
                self.setup(setup)?;
                if let Some(op) = optional_text(body, "op")? {
                    // Move relative to the current order, which a client view may not show yet.
                    let delta = body["by"].as_i64().ok_or("by must be an integer")?;
                    let mut order = self.visible_in_setup(setup);
                    let from = order
                        .iter()
                        .position(|id| id == op)
                        .ok_or("That operation is no longer available in this setup.")?;
                    let last = order.len() as i64 - 1;
                    let to = (from as i64 + delta).clamp(0, last) as usize;
                    let moved = order.remove(from);
                    order.insert(to, moved);
                    self.order_ops(&order.iter().map(String::as_str).collect::<Vec<_>>());
                    return Ok(json!({}));
                }
                let order = body["order"]
                    .as_array()
                    .ok_or("order must be an array of operation IDs")?
                    .iter()
                    .map(|id| string(id, "operation ID"))
                    .collect::<Result<Vec<_>, _>>()?;
                let expected = self.visible_in_setup(setup);
                if order.len() != expected.len()
                    || order.iter().copied().collect::<BTreeSet<_>>()
                        != expected.iter().map(String::as_str).collect()
                {
                    return Err(
                        "order must list every visible operation of the setup exactly once".into(),
                    );
                }
                self.order_ops(&order);
                json!({})
            }
            "bodies" => {
                // Each slot sent is replaced; null leaves it to be generated.
                let mut selection =
                    serde_json::to_value(&self.engine.bodies).map_err(|error| error.to_string())?;
                for (key, value) in object(body, "bodies")? {
                    selection[key.as_str()] = value.clone();
                }
                let selection: chipwise_cam::bodies::BodySelection =
                    serde_json::from_value(selection)
                        .map_err(|error| format!("bodies: {error}"))?;
                // Another product of the STEP is made the part as a new
                // model is, through the job's model change.
                chipwise_cam::bodies::machined(part, &selection)?;
                self.engine.bodies = selection.clone();
                json!({"bodies": selection})
            }
            "setup" => self.create_setup(body, part)?,
            "setupEdit" => self.edit_setup(op_id.ok_or("missing setup ID")?, body, part)?,
            "setupDelete" => self.delete_setup(op_id.ok_or("missing setup ID")?, body)?,
            "setupSettings" => {
                let id = op_id.ok_or("missing setup ID")?;
                let previous = (
                    self.settings.clone(),
                    self.setup_settings.clone(),
                    self.setup_fixtures.clone(),
                );
                if let Err(reason) = self
                    .setup_settings(id, body)
                    .and_then(|()| self.prepare(part).map(drop))
                {
                    (self.settings, self.setup_settings, self.setup_fixtures) = previous;
                    return Err(reason);
                }
                json!({"setupId":id})
            }
            _ => return Err(format!("unknown edit action {action}")),
        };
        Ok(result)
    }

    fn replace_group_overrides(
        &mut self,
        id: &str,
        raw: &Value,
        prior: Option<&Planned>,
        part: &Part,
    ) -> Result<(), String> {
        let index = self.operation_index(id)?;
        let op = &self.engine.operations[index];
        let mut overrides: Vec<GroupOverride> = serde_json::from_value(raw.clone())
            .map_err(|error| format!("Invalid geometry group overrides: {error}"))?;
        for group in &mut overrides {
            group.selector.faces.sort_unstable();
        }
        // Clearing obsolete entries is always possible, even when the
        // operation can no longer resolve the complete set of groups.
        let surface =
            feature_groups::surface_roles(op.kind).contains(&feature_groups::SurfaceRole::Avoid);
        let mut saved_rows = op.group_overrides.iter();
        let removal_only = overrides
            .iter()
            .map(|pin| 1 + pin.params.len())
            .sum::<usize>()
            < op.group_overrides
                .iter()
                .map(|pin| 1 + pin.params.len())
                .sum()
            && overrides.iter().all(|pin| {
                (surface || !pin.params.is_empty())
                    && saved_rows.any(|saved| {
                        let mut faces = saved.selector.faces.clone();
                        faces.sort_unstable();
                        saved.role == pin.role
                            && faces == pin.selector.faces
                            && pin.params.iter().all(|(key, value)| {
                                saved.params.get(key).is_some_and(|old| {
                                    old == value
                                        || old
                                            .as_f64()
                                            .zip(value.as_f64())
                                            .is_some_and(|(old, value)| old == value)
                                })
                            })
                    })
            })
            && overrides
                .iter()
                .map(|pin| (pin.role, &pin.selector.faces))
                .collect::<BTreeSet<_>>()
                .len()
                == overrides.len();
        if surface && !overrides.is_empty() && !removal_only {
            let key = fields::STOCK_TO_LEAVE.native;
            let base = op
                .overrides
                .get(key)
                .and_then(Value::as_f64)
                .or_else(|| op.params[key]["value"].as_f64())
                .unwrap_or(0.0);
            // A repair may leave other detached rows in place. Keep those
            // rows visible and unresolved until each has been repaired.
            let available = feature_groups::surface_faces(part)?;
            let mut saved = op.group_overrides.iter().collect::<Vec<_>>();
            let current: Vec<_> = overrides
                .iter()
                .filter(|row| {
                    if row
                        .selector
                        .faces
                        .iter()
                        .any(|face| !available.contains(face))
                        && let Some(index) = saved.iter().position(|original| original == row)
                    {
                        saved.remove(index);
                        return false;
                    }
                    true
                })
                .cloned()
                .collect();
            feature_groups::validate_surface(op.kind, part, &current, base)?;
        } else if !overrides.is_empty() && !removal_only {
            let plan = prior.ok_or("Wait for the current plan before editing geometry groups.")?;
            if plan.job.step.sha256 != self.engine.step.sha256
                || plan.job.step.product != self.engine.step.product
                || plan.job.bodies.part != self.engine.bodies.part
            {
                return Err("The plan's geometry groups belong to a different part.".into());
            }
            let geometry = catalog::rows(&plan.plan["setups"])
                .find(|setup| setup["id"] == op.setup)
                .and_then(|setup| {
                    catalog::rows(&setup["operations"]).find(|geometry| geometry["id"] == id)
                })
                .ok_or("This operation has no resolved geometry groups in the current plan.")?;
            if op.kind == OpKind::OutsideProfile {
                feature_groups::validate_contour_edit(geometry, &overrides, &op.group_overrides)?;
            } else {
                let base = op
                    .overrides
                    .get(fields::LEAVE_FLOORS.native)
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                feature_groups::validate_at_axial_stock(op.kind, geometry, &overrides, base)?;
            }
        }
        self.engine.operations[index].group_overrides = overrides;
        Ok(())
    }

    /// Adds a setup with a part face toward the tool. Returns the setup's
    /// ID: the face's name, numbered when another setup already has it.
    pub fn add_setup(&mut self, face: &str, fixture: Option<&str>) -> Result<String, String> {
        let axes = chipwise_cam::SetupAxes::facing(face).ok_or("unknown setup side")?;
        let fixture = fixture.map(setup_fixture).transpose()?;
        let id = (1..)
            .map(|n| {
                if n == 1 {
                    face.to_owned()
                } else {
                    format!("{face}-{n}")
                }
            })
            .find(|id| !self.engine.setups.iter().any(|setup| setup.id == *id))
            .expect("an unused setup ID");
        self.engine.setups.push(Setup {
            id: id.clone(),
            axes,
            fixture,
            secondary_roughing: face == "bottom",
            ..Setup::default()
        });
        Ok(id)
    }

    fn setup(&self, id: &str) -> Result<&Setup, String> {
        self.engine
            .setups
            .iter()
            .find(|setup| setup.id == id)
            .ok_or_else(|| format!("unknown setup {id:?}"))
    }

    fn operation_index(&self, id: &str) -> Result<usize, String> {
        if !self.is_deleted(id)
            && let Some(index) = self.engine.operations.iter().position(|op| op.id == id)
        {
            return Ok(index);
        }
        Err("That operation is no longer available in this job.".into())
    }

    // An authored label can live on the operation or on its edited overlay.
    // Allocate against the same names the operator sees across the whole job.
    fn available_operation_name(&self, base: &str, suffix: &str) -> String {
        let existing: BTreeSet<_> = self
            .engine
            .operations
            .iter()
            .filter(|op| !self.is_deleted(&op.id))
            .map(|op| catalog::operation_display_name(Some(self), op, &Value::Null))
            .collect();
        (1..)
            .map(|n| {
                let end = if n == 1 {
                    suffix.to_owned()
                } else {
                    format!("{suffix} {n}")
                };
                let mut name: String = base
                    .chars()
                    .take(OPERATION_NAME_LIMIT - end.chars().count())
                    .collect();
                name.push_str(&end);
                name
            })
            .find(|name| !existing.contains(name))
            .unwrap()
    }

    fn visible_in_setup(&self, setup: &str) -> Vec<String> {
        self.ordered_operations(setup)
            .into_iter()
            .map(|op| op.id.clone())
            .collect()
    }

    fn order_ops(&mut self, order: &[&str]) {
        // Appending, inserting and duplicating all assign an explicit
        // position, just like dragging a row. Do not let the next plan
        // restore the recognition order over that choice. Typed edits
        // retain the native job, the workbench prepares it from settings.
        self.engine.prefs.keep_operation_order = true;
        self.settings["prefs"]["keepOperationOrder"] = json!(true);
        for (position, id) in order.iter().enumerate() {
            if let Some(op) = self.engine.operations.iter_mut().find(|op| op.id == *id) {
                op.order = Some(position as u32);
                op.planned_order = None;
                self.ops.entry((*id).into()).or_default().ordered = true;
            }
        }
    }

    fn insert(
        &mut self,
        op: Operation,
        edit: OpEdit,
        after: Option<&str>,
        before: Option<&str>,
    ) -> Result<(), String> {
        let mut order = self.visible_in_setup(&op.setup);
        let index = match (after, before) {
            (Some(_), Some(_)) => {
                return Err("Choose either before or after for the new toolpath.".into());
            }
            (None, Some(before)) => order
                .iter()
                .position(|id| id == before)
                .ok_or("before must refer to an operation in the same setup")?,
            (Some(after), None) => order
                .iter()
                .position(|id| id == after)
                .map(|index| index + 1)
                .ok_or("after must refer to an operation in the same setup")?,
            (None, None) => order.len(),
        };
        order.insert(index, op.id.clone());
        self.ops.insert(op.id.clone(), edit);
        self.engine.operations.push(op);
        self.order_ops(&order.iter().map(String::as_str).collect::<Vec<_>>());
        Ok(())
    }

    /// Change an operation to another method in place. It keeps its ID,
    /// place and enabled state. Pins the new method also owns are kept and
    /// the rest are dropped, from the engine job and from the authored params
    /// alike. Picks the new method cannot use wait as unresolved and are never
    /// widened. Returns the dropped pins in workbench spelling.
    pub fn change_method(&mut self, id: &str, body: &Value) -> Result<Value, String> {
        object(body, "request")?;
        let command: authoring::CommandId = serde_json::from_value(body["command"].clone())
            .map_err(|_| "Choose a known command for the operation.".to_owned())?;
        let method_id = string(&body["method"], "method")?;
        let label = authoring::command(command).label;
        let method = authoring::find_method(command, method_id)
            .ok_or_else(|| format!("{label} has no method {method_id:?}."))?;
        if method.kind.is_some_and(spec::picker::withdrawn) {
            return Err(spec::picker::WITHDRAWN_REASON.into());
        }
        let kind = method
            .kind
            .filter(|_| method.available() && authoring::kind_for(command, method.id).is_some())
            .ok_or_else(|| format!("{} is not available yet.", method.label))?;
        let index = self.operation_index(id)?;
        let op = &mut self.engine.operations[index];
        let mut removed: BTreeSet<String> = authoring::change_method(op, command, method.id)
            .iter()
            .map(|key| client_param(key).to_owned())
            .collect();
        let owned = authoring::owned_settings(command, method.id);
        let edit = self.ops.entry(id.into()).or_default();
        edit.params.retain(|key, _| {
            let keep = authoring::keeps_pin(&owned, key);
            if !keep {
                removed.insert(client_param(key).to_owned());
            }
            keep
        });
        edit.kind = Some(kind.into());
        Ok(json!({"removed": removed}))
    }

    fn edit_op(
        &mut self,
        part: Option<&Part>,
        id: &str,
        body: &Value,
    ) -> Result<Option<String>, String> {
        for limit in [
            &fields::BOUNDARY,
            &fields::AVOID,
            &fields::HEIGHT,
            &fields::CONTAINMENT,
        ] {
            let key = limit.client;
            if body.get(key).is_some() {
                return Err(format!("Operation {key} belongs in params."));
            }
        }
        let orientation = body
            .get("orientation")
            .map(|value| serde_json::from_value(value.clone()))
            .transpose()
            .map_err(|error| format!("Invalid operation orientation: {error}"))?;
        let index = self.operation_index(id)?;
        self.validate_flat_finish_edit(index, body)?;
        let stickout_reset = self.check_stickout_edit(index, body)?;
        // The duplicate-at-angle action can precede the copy's first plan.
        // Resolve its authored mount, never a previous revision's preview.
        // An explicit replacement side or selection belongs to the new view.
        let original = &self.engine.operations[index];
        let carried = orientation.and_then(|next| {
            if original.kind != OpKind::OutsideProfile
                || original.orientation == next
                || body.get("targets").is_some()
                || body["params"].get(fields::SIDE.client).is_some()
                || body["reset"] == "all"
                || body["reset"]
                    .as_array()
                    .is_some_and(|keys| keys.iter().any(|k| k == fields::SIDE.client))
                || !original
                    .targets
                    .as_ref()
                    .is_some_and(|t| t.chains.iter().any(|c| !c.closed) || t.chain_source.is_some())
            {
                return None;
            }
            let part = part?;
            self.prepare(part)
                .ok()?
                .reindexed_contour_targets(part, original, next)
        });
        // A tool selection copies its current recipe. A later material change,
        // tool library edit or replan cannot modify that copy.
        let recipe = if let Some(id) = body[fields::TOOL.client].as_str() {
            selected_recipe(&self.tool_catalog()?, id)?
        } else {
            None
        };
        let op = &mut self.engine.operations[index];
        let edit = self.ops.entry(id.into()).or_default();
        if stickout_reset.is_some() {
            reset_op_param(op, edit, fields::STICKOUT.client);
        }
        // A saved invalid selection keeps the operation refused, but must not
        // stop the user from renaming, disabling or otherwise editing it.
        let saved = selection_issues(op, Some(edit), part);
        let projected = unchanged_height_projections(op, edit, body);
        if let Some(reset) = body.get("reset") {
            if reset == "all" {
                op.roughing_depth = heights::RoughingDepth::for_kind(op.kind);
                edit.params.clear();
                edit.tool_id = None;
                clear_cut(op);
                op.recipe = None;
                op.overrides.clear();
            } else {
                for key in reset.as_array().ok_or("reset must be an array or all")? {
                    let key = client_param(string(key, "reset parameter")?);
                    reset_except_projections(op, edit, key, &projected);
                }
            }
        }
        if let Some(params) = body.get("params") {
            let params = object(params, "params")?;
            if params.contains_key(fields::BOUNDARY.client)
                && params.contains_key(fields::CONTAINMENT.client)
            {
                return Err(
                    "Supply only one boundary. Use reset to clear a previous setting.".into(),
                );
            }
            let levels = params
                .get(fields::HEIGHTS.client)
                .map(|value| value.get("value").unwrap_or(value));
            if let Some(raw) = params
                .get(fields::HEIGHT.client)
                .map(|raw| raw.get("value").unwrap_or(raw))
                .filter(|v| !v.is_null())
                && let Some(band) = heights::HeightSupport::for_spec(op.kind.spec()).band
                && let Some(pins) =
                    levels.or_else(|| saved_selection(op, Some(edit), fields::HEIGHTS.native))
            {
                let limits = HeightSpec::parse(op.kind.as_str(), raw)?;
                if band
                    .pins(&limits)
                    .any(|(slot, _)| pins[slot.as_str()]["from"].is_string())
                {
                    return Err("Set each height once, in Heights or in the selection band.".into());
                }
            }
            if let Some(levels) = levels {
                for (slot, alias) in HEIGHT_ALIASES {
                    if levels.get(slot).is_some()
                        && params.keys().any(|key| client_param(key) == alias.client)
                    {
                        return Err(format!(
                            "Set {slot} once, in Heights or as a separate level."
                        ));
                    }
                }
            }
            if uses_planar_pattern(op.kind)
                && params.contains_key(fields::PATTERN.client)
                && !params.contains_key(fields::LINKING.client)
            {
                reset_op_param(op, edit, fields::LINKING.client);
            }
            for (stored, value) in params {
                let key = client_param(stored);
                if key != stored
                    && is_finish_setting(key)
                    && params.get(key).is_some_and(|other| {
                        other.get("value").unwrap_or(other) != value.get("value").unwrap_or(value)
                    })
                {
                    return Err(format!("Conflicting values for {key}."));
                }
                if key.len() > 80 {
                    return Err("parameter key is too long".into());
                }
                let setting = value.get("value").unwrap_or(value);
                let key = measurement_key(key, setting);
                let mut named;
                let setting = if key == fields::HEIGHTS.client && !projected.is_empty() {
                    named = setting.clone();
                    let pins = named.as_object_mut().expect("projected height slots");
                    for slot in &projected {
                        pins.remove(*slot);
                    }
                    if pins.is_empty() {
                        continue;
                    }
                    &named
                } else {
                    setting
                };
                if key == fields::HEIGHTS.client {
                    if !params.contains_key(fields::HEIGHT.client) {
                        clear_band_pins(
                            op,
                            edit,
                            |slot| setting.get(slot.as_str()).is_some(),
                            false,
                        );
                    }
                    for (slot, alias) in HEIGHT_ALIASES {
                        if setting.get(slot).is_some() {
                            reset_op_param(op, edit, alias.client);
                        }
                    }
                }
                if fields::by_client(key).is_some_and(edits::holding_tab) {
                    seed_holding_tabs(op, edit);
                }
                if value["source"] == "calc" && value.get("value").is_none()
                    || is_finish_setting(key) && setting.is_null()
                {
                    reset_op_param(op, edit, key);
                } else {
                    // Both spellings address the same boundary. Replacing either
                    // must also remove the native copy saved by the last plan.
                    if key == fields::BOUNDARY.client {
                        reset_op_param(op, edit, fields::CONTAINMENT.client);
                    } else if key == fields::CONTAINMENT.client {
                        reset_op_param(op, edit, fields::BOUNDARY.client);
                    }
                    if companion_key(key).is_some() {
                        reset_op_param(op, edit, key);
                    }
                    if let Some(native) =
                        native_param(op.kind.as_str(), key).filter(|native| *native != key)
                    {
                        // The draft stores client keys and the engine stores native keys.
                        // Replace either older spelling when the operator edits the field.
                        edit.params.remove(native);
                        if !is_finish_setting(key) {
                            op.overrides.remove(key);
                        }
                    }
                    edit.params.insert(key.into(), setting.clone());
                }
            }
        }
        if let Some(enabled) = body.get("enabled") {
            op.enabled = enabled.as_bool().ok_or("enabled must be boolean")?;
            edit.enabled_edited = true;
        }
        if let Some(name) = optional_text(body, "name")? {
            if name.trim().is_empty() || name.chars().count() > OPERATION_NAME_LIMIT {
                return Err(format!(
                    "name must contain between 1 and {OPERATION_NAME_LIMIT} characters"
                ));
            }
            edit.name = Some(name.into());
        }
        if let Some(tool) = body.get(fields::TOOL.client) {
            edit.tool_id = optional_text(body, fields::TOOL.client)?.map(str::to_owned);
            clear_cut(op);
            op.recipe = recipe;
            if tool.is_null() {
                op.overrides.remove(fields::TOOL.native);
            }
        }
        if let Some(targets) = body.get("targets") {
            if !targets.is_null() && targets != &json!({}) {
                op.set_targets(decode_targets(targets)?);
            } else {
                op.set_targets(OperationTargets {
                    empty: true,
                    ..Default::default()
                });
            }
        }
        if body.get("targets").is_some() {
            op.unresolved_targets = None;
        }
        if let Some(orientation) = orientation {
            if let Some(targets) = carried {
                op.set_targets(targets);
            }
            op.orientation = orientation;
        }
        let touched = |native: &str| {
            body["params"].as_object().is_some_and(|params| {
                params
                    .keys()
                    .any(|key| client_param(key) == client_param(native))
            })
        };
        selection_issues(op, Some(edit), part)
            .into_iter()
            .find(|(key, _)| touched(key) || saved.iter().all(|(old, _)| old != key))
            .map_or(Ok(stickout_reset), |(_, reason)| Err(reason))
    }

    fn check_stickout_edit(&self, index: usize, body: &Value) -> Result<Option<String>, String> {
        let pin = body["params"].as_object().and_then(|params| {
            params
                .iter()
                .find(|(key, _)| client_param(key) == fields::STICKOUT.client)
                .map(|(_, value)| value)
        });
        let selected_tool = body[fields::TOOL.client].as_str();
        if pin.is_none() && selected_tool.is_none() {
            return Ok(None);
        }
        let op = &self.engine.operations[index];
        let edit = self.ops.get(&op.id);
        let catalog = self.tool_catalog()?;
        let lookup = |id: &str| {
            let number = id
                .strip_prefix('T')
                .and_then(|digits| digits.parse::<u64>().ok());
            catalog["tools"].as_array()?.iter().find(|tool| {
                tool["id"] == id || number.is_some_and(|number| tool["number"] == number)
            })
        };
        let current_tool = edit
            .and_then(|edit| edit.tool_id.as_deref())
            .or_else(|| op.overrides.get(fields::TOOL.native)?.as_str())
            .or_else(|| op.calculated.as_ref()?[fields::TOOL.native].as_str())
            .and_then(lookup);
        let tool = if body.get(fields::TOOL.client).is_some() {
            selected_tool.and_then(lookup)
        } else {
            current_tool
        };
        let limit = operation_stickout_max(&self.settings, self.engine.tools.max_stickout, tool);
        if let Some(value) = pin {
            if value["source"] == "calc" && value.get("value").is_none() {
                return Ok(None);
            }
            let value = value.get("value").unwrap_or(value);
            if spec::is_part_pick(value) {
                return Ok(None);
            }
            let Some(amount) = value
                .as_f64()
                .filter(|amount| amount.is_finite() && *amount > 0.)
            else {
                return Err("Enter a positive stickout in mm.".into());
            };
            if let Some(limit) = limit.filter(|limit| amount > *limit) {
                return Err(format!(
                    "Stickout must be greater than zero and at most {limit:.3} mm for this tool and job."
                ));
            }
            return Ok(None);
        }
        let carried = edit
            .and_then(|edit| {
                edit.params
                    .get(fields::STICKOUT.client)
                    .or_else(|| edit.params.get(fields::STICKOUT.native))
            })
            .or_else(|| op.overrides.get(fields::STICKOUT.native))
            .and_then(Value::as_f64);
        let changed =
            tool.is_some() && tool.map(|tool| &tool["id"]) != current_tool.map(|tool| &tool["id"]);
        Ok(carried.zip(limit).filter(|(amount, limit)| changed && *amount > *limit).map(|(amount, limit)| {
            format!("Stickout returned to automatic. The limit for this tool and job is {limit:.3} mm. The previous setting was {amount:.3} mm.")
        }))
    }

    fn validate_flat_finish_edit(&self, index: usize, body: &Value) -> Result<(), String> {
        let op = &self.engine.operations[index];
        if op.kind != OpKind::FlatFinish {
            return Ok(());
        }
        let edit = self.ops.get(&op.id);
        let reset_tool = body["reset"] == "all"
            || body["reset"].as_array().is_some_and(|keys| {
                keys.iter().any(|key| {
                    key.as_str()
                        .is_some_and(|key| key == fields::TOOL.native || key == fields::TOOL.client)
                })
            });
        let tool_id = match body.get(fields::TOOL.client) {
            Some(tool) => tool.as_str(),
            None if reset_tool => None,
            None => edit
                .and_then(|edit| edit.tool_id.as_deref())
                .or_else(|| {
                    op.overrides
                        .get(fields::TOOL.native)
                        .and_then(Value::as_str)
                })
                .or_else(|| op.calculated.as_ref()?.get(fields::TOOL.native)?.as_str()),
        };
        for (stored, value) in body["params"].as_object().into_iter().flatten() {
            let key = client_param(stored);
            let limited = key == fields::STEPDOWN.client || key == fields::STEPOVER.client;
            if !limited || value["source"] == "calc" && value.get("value").is_none() {
                continue;
            }
            let value = value.get("value").unwrap_or(value);
            let message = if key == fields::STEPOVER.client
                && let Some(id) = tool_id
            {
                let number = id
                    .strip_prefix('T')
                    .and_then(|digits| digits.parse::<u64>().ok());
                let catalog = self.tool_catalog()?;
                let tool = catalog["tools"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|tool| tool["id"] == id || number.is_some_and(|n| tool["number"] == n));
                flat_finish_range_error(key, value, tool)
            } else {
                flat_finish_range_error(key, value, None)
            };
            if let Some(message) = message.or_else(|| param_error(key, value, &self.settings)) {
                return Err(message);
            }
        }
        Ok(())
    }

    pub fn limitations_details(&self) -> Vec<Limitation> {
        let mut limitations = Vec::new();
        let settings = &self.settings;
        let rules = [
            (
                settings["stock"]["mode"] == "body",
                "stock.mode",
                "Stock from STEP body geometry",
            ),
            (
                matches!(
                    settings["prefs"]["pocketRoughing"].as_str(),
                    Some("adaptive" | "offset" | "zigzag")
                ) && !compat::job_field("prefs", "pocketRoughing"),
                "prefs.pocketRoughing",
                "Job-wide pocket roughing strategy",
            ),
            (
                settings["prefs"]["maxEngagementPct"].is_number()
                    && !compat::job_field("prefs", "maxEngagementPct"),
                "prefs.maxEngagementPct",
                "Job-wide radial engagement percentage",
            ),
            (
                !settings["prefs"]["finishAllowance"].is_null()
                    && !compat::job_field("prefs", "finishAllowance"),
                "prefs.finishAllowance",
                "Job-wide finish allowance",
            ),
            (
                settings["prefs"]["cutDirection"] == "conventional"
                    && !compat::job_field("prefs", "cutDirection"),
                "prefs.cutDirection",
                "Job-wide conventional cut direction",
            ),
            (
                settings["prefs"]["autoChamfer"] == true
                    && !compat::job_field("prefs", "autoChamfer"),
                "prefs.autoChamfer",
                "Automatic deburr suggestion",
            ),
            (
                settings["prefs"]["plasticFinish"] == true && !compat::plastic_finish(),
                "prefs.plasticFinish",
                "Single full-depth plastic finishing",
            ),
            (
                settings["tools"]["maxStickout"].is_number()
                    && !compat::job_field("tools", "maxStickout"),
                "tools.maxStickout",
                "Maximum permitted tool stickout",
            ),
        ];
        for (active, field, label) in rules {
            if active {
                limitations.push(Limitation {
                    text: format!("{label} is saved and awaits native engine support."),
                    field: field.into(),
                    op: None,
                });
            }
        }
        for (field, value) in settings["machine"].as_object().into_iter().flatten() {
            if !matches!(field.as_str(), "profileId" | "shopId" | "shopName")
                && !value.is_null()
                && !compat::machine_field(field)
            {
                limitations.push(Limitation {
                    text: format!(
                        "Per-job machine limits: {field} is saved and awaits native engine support."
                    ),
                    field: format!("machine.{field}"),
                    op: None,
                });
            }
        }
        for op in &self.engine.operations {
            if !op.enabled || self.is_deleted(&op.id) {
                continue;
            }
            if let Some(edit) = self.ops.get(&op.id) {
                for (key, value) in &edit.params {
                    if awaiting_param(op.kind.as_str(), key, value, &edit.params) {
                        limitations.push(Limitation {
                            text: format!("{key} is saved and awaits native engine support."),
                            field: key.clone(),
                            op: Some(op.id.clone()),
                        });
                    }
                }
            }
        }
        limitations
    }
}

pub struct Limitation {
    pub text: String,
    pub field: String,
    pub op: Option<String>,
}

fn object<'a>(value: &'a Value, field: &str) -> Result<&'a Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| format!("{field} must be an object"))
}

fn string<'a>(value: &'a Value, field: &str) -> Result<&'a str, String> {
    value
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{field} must be nonempty text"))
}

fn optional_text<'a>(value: &'a Value, field: &str) -> Result<Option<&'a str>, String> {
    value
        .get(field)
        .filter(|value| !value.is_null())
        .map(|value| string(value, field))
        .transpose()
}

fn number(value: &Value, field: &str) -> Result<f64, String> {
    value
        .as_f64()
        .filter(|value| value.is_finite() && value.abs() <= 1e6)
        .ok_or_else(|| format!("{field} must be a finite number within ±1000000"))
}

fn optional_number(value: &Value, field: &str) -> Result<Option<f64>, String> {
    value
        .get(field)
        .filter(|value| !value.is_null())
        .map(|value| number(value, field))
        .transpose()
}

fn array_numbers<const N: usize>(value: &Value, field: &str) -> Result<[f64; N], String> {
    let values = value
        .as_array()
        .filter(|values| values.len() == N)
        .ok_or_else(|| format!("{field} must contain {N} numbers"))?;
    let mut output = [0.; N];
    for (index, value) in values.iter().enumerate() {
        output[index] = number(value, field)?;
    }
    Ok(output)
}

fn merge(target: &mut Value, patch: &Value) {
    if let (Some(target), Some(patch)) = (target.as_object_mut(), patch.as_object()) {
        for (key, value) in patch {
            merge(target.entry(key.clone()).or_insert(Value::Null), value);
        }
    } else {
        *target = patch.clone();
    }
}

/// The job's simulation stock accuracy; Normal when the settings name none.
pub fn stock_accuracy(settings: &Value) -> Result<StockAccuracy, String> {
    match &settings["simulation"]["accuracy"] {
        Value::Null => Ok(StockAccuracy::default()),
        value => match serde_json::from_value(value.clone()) {
            Ok(StockAccuracy::Custom(mm)) if !mm.is_finite() || mm <= 0.0 => {
                Err("simulation.accuracy.custom must be a positive spacing in mm".into())
            }
            Ok(accuracy) => Ok(accuracy),
            Err(_) => Err(
                "simulation.accuracy must be normal, fine, finest or a custom spacing in mm".into(),
            ),
        },
    }
}

fn validate_settings(settings: &Value) -> Result<(), String> {
    stock_accuracy(settings)?;
    for group in ["machine", "stock", "prefs", "tools"] {
        object(&settings[group], group)?;
    }
    if !settings["simulation"].is_null() {
        object(&settings["simulation"], "simulation")?;
    }
    for (group, fields) in [
        (
            "machine",
            &[
                "powerKw",
                "rpmMin",
                "rpmMax",
                "maxFeed",
                "cornerBlendMm",
                "rapid",
                "travelX",
                "travelY",
                "travelZ",
                "toolSlots",
            ][..],
        ),
        ("prefs", &["maxEngagementPct"][..]),
        ("tools", &["maxStickout"][..]),
        ("simulation", &["tolerance"][..]),
    ] {
        for field in fields {
            if *field == "cornerBlendMm" && settings[group][field] == "unbounded" {
                continue;
            }
            let Some(value) = optional_number(&settings[group], field)? else {
                continue;
            };
            if value <= 0. {
                return Err(format!("{group}.{field} must be positive"));
            }
            if group == "simulation" && !(1e-7..=1.).contains(&value) {
                return Err("simulation.tolerance must be between 0.0000001 and 1 mm".into());
            }
            if *field == "maxEngagementPct" && value > 100. {
                return Err("prefs.maxEngagementPct must be at most 100".into());
            }
            if *field == "toolSlots" && value.fract() != 0. {
                return Err("machine.toolSlots must be an integer".into());
            }
        }
    }
    let allowance = &settings["prefs"]["finishAllowance"];
    let allowances = match allowance {
        Value::Null => vec![],
        Value::Object(fields) if fields.len() == 2 => {
            vec![&allowance["walls"], &allowance["floors"]]
        }
        _ => vec![allowance],
    };
    if allowances.iter().any(|allowance| {
        number(allowance, "finishAllowance").is_err() || allowance.as_f64().is_some_and(|x| x < 0.)
    }) {
        return Err("prefs.finishAllowance must be nonnegative millimetres or an object with nonnegative walls and floors".into());
    }
    let machine = &settings["machine"];
    if let (Some(min), Some(max)) = (machine["rpmMin"].as_f64(), machine["rpmMax"].as_f64())
        && min > max
    {
        return Err("machine.rpmMin must be at most machine.rpmMax".into());
    }
    for (group, fields) in [
        ("machine", &["rigidTap"][..]),
        (
            "prefs",
            &["autoChamfer", "plasticFinish", "keepOperationOrder"][..],
        ),
        ("tools", &["restrict", "shortestStickout", "shopOnly"][..]),
    ] {
        for field in fields {
            if !settings[group][*field].is_null() && !settings[group][*field].is_boolean() {
                return Err(format!("{group}.{field} must be boolean"));
            }
        }
    }
    for (field, options) in [
        ("pocketRoughing", &["adaptive"][..]),
        ("cutDirection", &["climb", "conventional"][..]),
    ] {
        if let Some(value) = optional_text(&settings["prefs"], field)?
            && !options.contains(&value)
        {
            return Err(format!("unsupported prefs.{field} value {value:?}"));
        }
    }
    if let Some(value) = settings["tools"]
        .get("allowed")
        .filter(|value| !value.is_null())
    {
        for id in value
            .as_array()
            .ok_or("tools.allowed must contain tool IDs")?
        {
            string(id, "tool ID")?;
        }
    }
    Ok(())
}

impl Draft {
    /// Applies one setup's authored settings. A null value restores the
    /// planner's fallback.
    fn setup_settings(&mut self, id: &str, body: &Value) -> Result<(), String> {
        let index = self
            .engine
            .setups
            .iter()
            .position(|setup| setup.id == id)
            .ok_or_else(|| format!("unknown setup {id}"))?;
        let (_, refused) = settable(&self.engine.setups[index]);
        let mut values = self.setup_settings.remove(id).unwrap_or_else(|| json!({}));
        for (key, value) in object(body, "setup settings")? {
            if let Some(reason) = refused.get(key).filter(|_| !value.is_null()) {
                return Err(reason.as_str().unwrap_or_default().into());
            }
            match key.as_str() {
                "origin" if !value.is_null() => {
                    object(value, "origin")?;
                    compat::configure_origin(native_origin(value)?, value)?;
                }
                "wcs" if !value.is_null() => {
                    if !WorkOffset::CODES.contains(&string(value, "wcs")?) {
                        return Err("work offset must be G54 through G59.3".into());
                    }
                }
                "fixture" if !value.is_null() => {
                    setup_fixture(string(value, "fixture")?)?;
                }
                "note" if !value.is_null() => {
                    string(value, "note")?;
                }
                "rotaryAxis" if !value.is_null() => {
                    chipwise_cam::rotary_plan::AxisSetting::parse(value)?;
                }
                // Only the vise values sent change; null clears one.
                "vise" if !value.is_null() => {
                    let mut vise = values["vise"].as_object().cloned().unwrap_or_default();
                    for (field, field_value) in object(value, "vise")? {
                        if field_value.is_null() {
                            vise.remove(field);
                        } else {
                            vise.insert(field.clone(), field_value.clone());
                        }
                    }
                    let vise = Value::Object(vise);
                    setup_vise(&vise)?;
                    values["vise"] = vise;
                    continue;
                }
                "fixtureClearance" if !value.is_null() => {
                    setup_fixture_clearance(value)?;
                }
                "origin" | "wcs" | "fixture" | "note" | "rotaryAxis" | "vise"
                | "fixtureClearance" => {}
                _ => return Err(format!("unknown setup setting {key}")),
            }
            match (key.as_str(), index) {
                ("fixture", _) => match value.as_str() {
                    Some(fixture) => {
                        self.setup_fixtures.insert(id.into(), fixture.into());
                    }
                    None => {
                        self.setup_fixtures.remove(id);
                    }
                },
                _ if value.is_null() => {
                    values.as_object_mut().expect("setup settings").remove(key);
                }
                _ => values[key] = value.clone(),
            }
        }
        if values.as_object().is_some_and(|values| !values.is_empty()) {
            self.setup_settings.insert(id.into(), values);
        }
        // Two setups cannot both claim an offset; one the planner gave is
        // given again elsewhere.
        let mut offsets = BTreeMap::new();
        for (setup, values) in &self.setup_settings {
            if let Some(offset) = values["wcs"].as_str()
                && let Some(other) = offsets.insert(offset, setup)
            {
                return Err(format!(
                    "work offset {offset} is already used by setup {other}"
                ));
            }
        }
        Ok(())
    }
}

/// The setupSettings fields a setup accepts, and the reason for each field it
/// refuses. The command and the snapshot both use this.
pub fn settable(_setup: &Setup) -> (Vec<&'static str>, Map<String, Value>) {
    (
        vec![
            "origin",
            "wcs",
            "fixture",
            "note",
            "rotaryAxis",
            "vise",
            "fixtureClearance",
        ],
        Map::new(),
    )
}

/// The setup IDs a fixture item names; empty when it applies to every setup.
fn fixture_setups(item: &Value) -> Result<Vec<&str>, String> {
    let invalid = || {
        format!(
            "fixture {} setup must be a setup ID or a list of them",
            item["id"]
        )
    };
    match &item["setup"] {
        Value::Null => Ok(vec![]),
        Value::String(id) => Ok(vec![id.as_str()]),
        Value::Array(ids) => ids
            .iter()
            .map(|id| id.as_str().ok_or_else(invalid))
            .collect(),
        _ => Err(invalid()),
    }
}

fn native_origin(origin: &Value) -> Result<Origin, String> {
    if let Some(custom) = origin.get("custom").filter(|value| !value.is_null()) {
        array_numbers::<3>(custom, "origin.custom")?;
        return Ok(Origin::default());
    }
    let x = optional_text(origin, "x")?.unwrap_or("min");
    let y = optional_text(origin, "y")?.unwrap_or("min");
    if !["min", "center", "max"].contains(&x) || !["min", "center", "max"].contains(&y) {
        return Err("origin X and Y must be min, center or max".into());
    }
    let xy = match (x, y) {
        ("center", "center") => OriginXY::Center,
        ("max", "min") => OriginXY::MaxMin,
        ("min", "max") => OriginXY::MinMax,
        ("max", "max") => OriginXY::MaxMax,
        _ => OriginXY::MinMin,
    };
    let z = optional_text(origin, "z")?.unwrap_or("stockTop");
    if !["stockTop", "partTop", "bottom", "top", "center"].contains(&z) {
        return Err("origin Z must be stockTop, partTop, top, center or bottom".into());
    }
    if let Some(offset) = origin.get("offset").filter(|value| !value.is_null()) {
        array_numbers::<3>(offset, "origin.offset")?;
    }
    // X and Y measure from the stock box unless `ref` (or the snapshot's
    // `reference`) names the part. Z top and bottom follow the referenced box.
    let named = match optional_text(origin, "ref")? {
        Some(reference) => Some(reference),
        None => optional_text(origin, "reference")?,
    };
    let (reference, z) = match (named, z) {
        (None, "partTop") => (Reference::Part, OriginZ::Top),
        (None, "bottom") => (Reference::Stock, OriginZ::Bottom),
        (None, "center") => (Reference::Stock, OriginZ::Center),
        (None, _) => (Reference::Stock, OriginZ::Top),
        (Some(reference), z) => (
            match reference {
                "stock" => Reference::Stock,
                "part" => Reference::Part,
                _ => return Err("origin ref must be stock or part".into()),
            },
            match z {
                "stockTop" => OriginZ::StockTop,
                "partTop" => OriginZ::PartTop,
                "bottom" => OriginZ::Bottom,
                "center" => OriginZ::Center,
                _ => OriginZ::Top,
            },
        ),
    };
    Ok(Origin {
        reference,
        xy,
        z,
        ..Origin::default()
    })
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct StockPlacement {
    anchor: StockAnchor,
    offset: f64,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "snake_case")]
enum StockAnchor {
    Minus,
    #[default]
    Center,
    Plus,
}

impl From<StockPlacement> for chipwise_cam::Place {
    fn from(value: StockPlacement) -> Self {
        match value.anchor {
            StockAnchor::Minus => Self::FromMin(value.offset),
            StockAnchor::Center => Self::Centered(-value.offset),
            StockAnchor::Plus => Self::FromMax(value.offset),
        }
    }
}

fn stock_placement<T: serde::de::DeserializeOwned + Default>(value: &Value) -> Result<T, String> {
    if value.is_null() {
        return Ok(T::default());
    }
    serde_json::from_value(value.clone()).map_err(|error| format!("stock placement: {error}"))
}

/// The engine stock for the workbench's stock setting.
fn native_stock(value: &Value, part: Bounds) -> Result<Stock, String> {
    Ok(match optional_text(value, "mode")?.unwrap_or("offset") {
        "offset" => {
            let side = optional_number(value, "sides")?.unwrap_or(0.);
            let per = &value["perSide"];
            if !per.is_null() {
                object(per, "stock.perSide")?;
            }
            let low = [
                optional_number(per, "minX")?.unwrap_or(side),
                optional_number(per, "minY")?.unwrap_or(side),
                optional_number(value, "bottom")?.unwrap_or(0.),
            ];
            let high = [
                optional_number(per, "maxX")?.unwrap_or(side),
                optional_number(per, "maxY")?.unwrap_or(side),
                optional_number(value, "top")?.unwrap_or(0.),
            ];
            if low.iter().chain(&high).any(|amount| *amount < 0.) {
                return Err("stock offsets must be nonnegative".into());
            }
            Stock::grown(low, high)
        }
        "box" => {
            let placement: [StockPlacement; 3] = stock_placement(&value["placement"])?;
            let place = placement.map(Into::into);
            match (value["size"].is_null(), value["extra"].is_null()) {
                (false, true) => Stock::Fixed {
                    size: array_numbers(&value["size"], "stock.size")?,
                    place,
                },
                (true, false) => Stock::RelativeBox {
                    extra: array_numbers(&value["extra"], "stock.extra")?,
                    place,
                },
                _ => return Err("box stock needs either dimensions or total extra".into()),
            }
        }
        "explicit" => Stock::Bounds {
            min: array_numbers(&value["min"], "stock.min")?,
            max: array_numbers(&value["max"], "stock.max")?,
        },
        "cylinder" => {
            // Round bar along a part axis. The length is the part's extent
            // along that axis plus an equal allowance at each end.
            let axis = match optional_text(value, "axis")?.unwrap_or("z") {
                "x" => BarAxis::X,
                "y" => BarAxis::Y,
                "z" => BarAxis::Z,
                _ => return Err("stock.axis must be x, y or z".into()),
            };
            let place = if value["axialPlacement"].is_null() {
                None
            } else {
                Some(stock_placement::<StockPlacement>(&value["axialPlacement"])?.into())
            };
            let length = match (
                optional_number(value, "extraLength")?,
                optional_number(value, "ends")?,
                optional_number(value, "height")?,
            ) {
                (Some(extra), None, None) => Size::Grow(extra / 2.),
                (None, Some(ends), _) if place.is_none() => Size::Grow(ends),
                (None, None, Some(length)) if place.is_none() => {
                    Size::Fixed(length.max(part.max[axis.index()] - part.min[axis.index()]))
                }
                (None, None, Some(length)) => Size::Fixed(length),
                (None, None, None) => Size::Grow(0.),
                _ => return Err("bar stock takes one length or total extra".into()),
            };
            // A bar given by its diameter, or grown round the part by a
            // radial allowance so it follows a changed model.
            let diameter = match (
                optional_number(value, "diameter")?,
                optional_number(value, "grow")?,
            ) {
                (Some(_), Some(_)) => {
                    return Err("stock takes a diameter or a radial grow, not both".into());
                }
                (Some(diameter), None) => Size::Fixed(diameter),
                (None, Some(grow)) => Size::Grow(grow),
                (None, None) => return Err("stock needs a diameter or a radial grow".into()),
            };
            // The chuck's setting makes the held end stick out.
            Stock::Round {
                axis,
                diameter,
                length,
                stick_out: [0.; 2],
                place: place.or_else(|| (!value["extraLength"].is_null()).then(Default::default)),
            }
        }
        "body" => Stock::Bounds {
            min: part.min,
            max: part.max,
        },
        _ => return Err("stock mode must be offset, box, explicit, cylinder or body".into()),
    })
}

/// How far, in mm, every tool keeps from a setup's fixtures.
fn setup_fixture_clearance(value: &Value) -> Result<f64, String> {
    value
        .as_f64()
        .filter(|mm| (0.0..=50.0).contains(mm))
        .ok_or_else(|| "fixture clearance must be between 0 and 50 mm".into())
}

/// A setup's own vise, from its saved settings.
fn setup_vise(value: &Value) -> Result<chipwise_cam::fixtures::Vise, String> {
    let mut vise = value.clone();
    checked_vise(&mut vise)?;
    serde_json::from_value(vise).map_err(|error| format!("setup vise: {error}"))
}

fn setup_fixture(fixture: &str) -> Result<SetupFixture, String> {
    match fixture {
        "vise" => Ok(SetupFixture::Vise),
        "clamp" | "clamps" => Ok(SetupFixture::Clamp),
        "plate" => Ok(SetupFixture::Plate),
        "none" => Ok(SetupFixture::None),
        _ => Err("fixture must be vise, clamps, plate or none".into()),
    }
}

fn native_workholding(choice: &Value) -> Result<chipwise_cam::Workholding, String> {
    serde_json::from_value(choice.clone())
        .map_err(|_| "workholding must be none, vise, clamps or plate".into())
}

/// A vise's values in range, with cleared values dropped.
fn checked_vise(vise: &mut Value) -> Result<(), String> {
    object(vise, "vise")?;
    for field in [
        "gripDepth",
        "jawWidth",
        "jawThickness",
        "clearance",
        "underStockClearance",
    ] {
        let min = if matches!(field, "gripDepth" | "clearance" | "underStockClearance") {
            0.
        } else {
            0.0001
        };
        if optional_number(vise, field)?.is_some_and(|value| !(min..=1e6).contains(&value)) {
            return Err(format!("vise.{field} must be between {min} and 1000000 mm"));
        }
    }
    if optional_text(vise, "axis")?.is_some_and(|axis| !["X", "Y", "x", "y"].contains(&axis)) {
        return Err("vise.axis must be X or Y".into());
    }
    vise.as_object_mut()
        .expect("vise object")
        .retain(|_, value| !value.is_null());
    Ok(())
}

fn native_fixtures(authored: &Value) -> Result<Fixtures, String> {
    let mut native = authored.clone();
    object(&native, "fixtures")?;
    let records = native["items"]
        .as_array_mut()
        .ok_or("fixtures.items must be an array")?;
    for record in records {
        object(record, "fixture")?;
        if !["clamp", "keepout", "box"].contains(&string(&record["kind"], "fixture.kind")?) {
            return Err("fixture kind must be clamp, keepout or box".into());
        }
        // Clearing an optional control sends null. Treat it like an absent field.
        for key in ["appliesTo", "setup"] {
            if record[key].is_null() {
                record.as_object_mut().expect("fixture object").remove(key);
            }
        }
    }
    if native.get("vise").is_some_and(|vise| !vise.is_null()) {
        return Err("A vise is set on each setup's workholding, not on the job.".into());
    }
    if let Some(fields) = native.as_object_mut() {
        fields.remove("vise");
    }
    serde_json::from_value(native)
        .map(Fixtures::Config)
        .map_err(|error| format!("fixtures: {error}"))
}

/// Workbench grouping of the ordered `faces` into independent face sets, as
/// the length of each consecutive run. Grouping preserves authoring order without changing the cut.
const FACE_SET_SIZES: &str = "faceSetSizes";

pub fn has_targets(targets: &Value) -> bool {
    targets["filter"].is_string()
        || targets["filter"]
            .as_array()
            .is_some_and(|ids| !ids.is_empty())
        || has_explicit_targets(targets)
}

pub fn has_explicit_targets(targets: &Value) -> bool {
    targets["whole"] == true
        || targets["empty"] == true
        || targets["axial"].is_object()
        || targets["swarf"].is_object()
        || targets["faceContours"].is_object()
        || targets["traceGuide"]
            .as_array()
            .is_some_and(|points| !points.is_empty())
        || targets["slotGuides"]
            .as_array()
            .is_some_and(|guides| !guides.is_empty())
        || targets["chainSource"].is_string()
        || [
            "faces",
            "edges",
            "features",
            "chains",
            "stockChains",
            "chainUses",
            "face_references",
            "edge_references",
        ]
        .iter()
        .any(|key| targets[key].as_array().is_some_and(|ids| !ids.is_empty()))
}

fn decode_targets(value: &Value) -> Result<OperationTargets, String> {
    let mut native = value.clone();
    let grouped = native.get(FACE_SET_SIZES).is_some_and(|v| !v.is_null());
    if !grouped && let Some(fields) = native.as_object_mut() {
        fields.remove(FACE_SET_SIZES);
    }
    let mut targets: OperationTargets = serde_json::from_value(native).map_err(|error| {
        if grouped {
            format!("targets with face sets: {error}")
        } else {
            format!("targets: {error}")
        }
    })?;
    if grouped && targets.face_set_sizes.is_empty() && !targets.faces.is_empty() {
        return Err("The face sets do not cover the selected faces.".into());
    }
    targets.validate_face_sets()?;
    if targets.face_set_sizes.len() == 1 {
        targets.face_set_sizes.clear();
    }
    let filters: &[String] = match &targets.filter {
        Some(TargetFilter::One(filter)) => std::slice::from_ref(filter),
        Some(TargetFilter::Many(filters)) => filters,
        None => &[],
    };
    if filters.iter().any(|filter| {
        !spec::specs().iter().any(|strategy| {
            strategy
                .targets
                .filters
                .iter()
                .any(|preset| preset.as_str() == filter)
        })
    }) {
        return Err("unrecognized geometry filter".into());
    }
    Ok(targets)
}

fn is_authored(op: &Operation) -> bool {
    op.geometry.is_some() || op.targets.is_some()
}

pub fn native_kind(kind: &str) -> &str {
    spec::spec_for_client(kind).map_or(kind, |strategy| strategy.native_kind.as_str())
}

pub fn is_finish_setting(key: &str) -> bool {
    fields::FINISH_LIMITS
        .iter()
        .any(|setting| setting.client == key)
}

// An authored override replaces the underlying native value. Preserve both
// spellings *within* that layer so conflicting saved slopes can be refused.
fn selection_layer<'a>(
    op: &'a Operation,
    edit: Option<&'a OpEdit>,
    key: &str,
) -> &'a Map<String, Value> {
    let native = chipwise_cam::finish_selection::native_key(key);
    edit.map(|edit| &edit.params)
        .filter(|params| params.contains_key(native) || params.contains_key(client_param(native)))
        .unwrap_or(&op.overrides)
}

pub fn saved_selection<'a>(
    op: &'a Operation,
    edit: Option<&'a OpEdit>,
    native: &str,
) -> Option<&'a Value> {
    let layer = selection_layer(op, edit, native);
    layer
        .get(client_param(native))
        .or_else(|| layer.get(native))
}

pub fn selection_issues(
    op: &Operation,
    edit: Option<&OpEdit>,
    part: Option<&Part>,
) -> Vec<(&'static str, String)> {
    chipwise_cam::finish_selection::issues(op.kind.as_str(), part, |key| {
        selection_layer(op, edit, key).get(key)
    })
}

fn validate_op_selections(
    op: &Operation,
    edit: Option<&OpEdit>,
    part: Option<&Part>,
) -> Result<(), String> {
    selection_issues(op, edit, part)
        .into_iter()
        .next()
        .map_or(Ok(()), |(_, reason)| Err(reason))
}

fn uses_planar_pattern(kind: OpKind) -> bool {
    matches!(kind, OpKind::Facing | OpKind::FlatFinish)
}

// Computed values belong to the cutter and settings that produced them.
// An editor may render a draft before the next plan completes.
fn clear_cut(op: &mut Operation) {
    op.calculated = None;
    op.params = Value::Null;
    op.readouts = Value::Null;
}

fn measurement_key<'a>(key: &'a str, value: &Value) -> &'a str {
    fields::LINKED_MEASUREMENTS
        .iter()
        .find(|(number, _)| number.client == key && value.is_object())
        .map_or(key, |(_, pick)| pick.client)
}

fn companion_key(key: &str) -> Option<&'static str> {
    fields::LINKED_MEASUREMENTS
        .iter()
        .find_map(|(number, pick)| {
            if key == number.client {
                Some(pick.client)
            } else {
                (key == pick.client).then_some(number.client)
            }
        })
}

fn seed_holding_tabs(op: &Operation, edit: &mut OpEdit) -> bool {
    let Some(tabs) = op
        .overrides
        .get(fields::TABS.native)
        .filter(|v| v.is_object())
    else {
        return false;
    };
    edit.params
        .entry(fields::TABS.client)
        .or_insert(json!(true));
    for setting in &fields::HOLDING_TABS[1..] {
        if let Some(value) = tabs.get(setting.native) {
            edit.params
                .entry(setting.client)
                .or_insert_with(|| value.clone());
        }
    }
    if tabs.get(fields::TAB_SPACING.native).is_some() {
        edit.params
            .entry(fields::TAB_PLACEMENT.client)
            .or_insert_with(|| json!("spacing"));
    }
    true
}

const HEIGHT_ALIASES: [(&str, &Setting); 2] = [
    (heights::Slot::Bottom.as_str(), &fields::FLOOR_Z),
    (heights::Slot::Clearance.as_str(), &fields::CLEARANCE),
];

/// A compound edit echoes the displayed Origin levels. Keep the native
/// input when that level has not moved. Never infer ownership from readouts
/// or from a coincident, explicitly authored named pin.
fn unchanged_height_projections(op: &Operation, edit: &OpEdit, body: &Value) -> Vec<&'static str> {
    let mut preserved = Vec::new();
    let Some(value) = body["params"].get(fields::HEIGHTS.client) else {
        return preserved;
    };
    let levels = value.get("value").unwrap_or(value);
    let named = saved_selection(op, Some(edit), fields::HEIGHTS.native);
    let mut keep = |slot: &'static str, z: f64, source: &Setting| {
        let change_source = body["reset"] == "all"
            || body["reset"].as_array().is_some_and(|keys| {
                keys.iter().any(|k| {
                    k == source.client
                        || k == source.native
                        || k == "heights.bottom" && slot == heights::Slot::Bottom.as_str()
                })
            });
        if change_source || named.is_some_and(|pins| pins[slot]["from"].is_string()) {
            return;
        }
        let pin = &levels[slot];
        if pin["from"] == heights::Reference::Origin.as_str()
            && pin.get("offset").map_or(z == 0., |v| v.as_f64() == Some(z))
            && pin
                .as_object()
                .is_some_and(|p| p.keys().all(|k| matches!(k.as_str(), "from" | "offset")))
        {
            preserved.push(slot);
        }
    };
    for (slot, alias) in HEIGHT_ALIASES {
        if let Some(z) = saved_selection(op, Some(edit), alias.native).and_then(Value::as_f64) {
            keep(slot, z, alias);
        }
    }
    if let Some(band) = heights::HeightSupport::for_spec(op.kind.spec()).band
        && let Some(limits) = saved_selection(op, Some(edit), fields::HEIGHT.native)
            .and_then(|raw| HeightSpec::parse(op.kind.as_str(), raw).ok())
    {
        for (slot, z) in band.pins(&limits) {
            keep(slot.as_str(), z, &fields::HEIGHT);
        }
    }
    preserved
}

/// Drop only the selection coordinates owned by the edited slots. A
/// malformed selection stays refused until explicitly cleared as a whole.
fn clear_band_pins(
    op: &mut Operation,
    edit: &mut OpEdit,
    clear: impl Fn(heights::Slot) -> bool,
    clear_contact: bool,
) {
    let Some(band) = heights::HeightSupport::for_spec(op.kind.spec()).band else {
        return;
    };
    let Some(raw) = saved_selection(op, Some(edit), fields::HEIGHT.native) else {
        return;
    };
    let Ok(limits) = HeightSpec::parse(op.kind.as_str(), raw) else {
        return;
    };
    let drop_top = clear(heights::Slot::Top);
    let drop_bottom = match band {
        heights::Band::Flat => clear(heights::Slot::Bottom),
        heights::Band::Contact => clear_contact,
    };
    if !(drop_top && limits.top.is_some() || drop_bottom && limits.bottom.is_some()) {
        return;
    }
    let mut remaining = Map::new();
    for (index, (slot, level, remove)) in [
        (heights::Slot::Bottom, limits.bottom, drop_bottom),
        (heights::Slot::Top, limits.top, drop_top),
    ]
    .into_iter()
    .enumerate()
    {
        if !remove && level.is_some() {
            let value = if raw.is_array() {
                &raw[index]
            } else {
                &raw[slot.as_str()]
            };
            remaining.insert(slot.as_str().into(), value.clone());
        }
    }
    reset_op_param(op, edit, fields::HEIGHT.client);
    if !remaining.is_empty() {
        edit.params
            .insert(fields::HEIGHT.client.into(), Value::Object(remaining));
    }
}

fn reset_op_param(op: &mut Operation, edit: &mut OpEdit, key: &str) {
    reset_except_projections(op, edit, key, &[]);
}

fn reset_except_projections(op: &mut Operation, edit: &mut OpEdit, key: &str, projected: &[&str]) {
    if fields::by_client(key).is_some_and(edits::holding_tab) {
        seed_holding_tabs(op, edit);
    }
    if key == fields::PREPARED_START.client {
        reset_op_param(op, edit, fields::REQUIRE_PREPARED_START.client);
    }
    if key == "height.bottom" {
        clear_band_pins(op, edit, |_| false, true);
        return;
    }
    if key == fields::HEIGHTS.client || key == "heights.bottom" {
        clear_band_pins(
            op,
            edit,
            |slot| {
                (key == fields::HEIGHTS.client || slot == heights::Slot::Bottom)
                    && !projected.contains(&slot.as_str())
            },
            false,
        );
        if !projected.contains(&heights::Slot::Bottom.as_str()) {
            reset_op_param(op, edit, fields::FLOOR_Z.client);
        }
        if key == "heights.bottom" {
            // Clearing the last travel pin also resets the sparse heights
            // object. Only an intentional depth reset changes the basis.
            op.roughing_depth = heights::RoughingDepth::for_kind(op.kind);
            for map in [&mut edit.params, &mut op.overrides] {
                if let Some(levels) = map.get_mut(heights::KEY).and_then(Value::as_object_mut) {
                    levels.remove("bottom");
                    if levels.is_empty() {
                        map.remove(heights::KEY);
                    }
                }
            }
            if let Some(params) = op.params.as_object_mut() {
                params.remove(heights::KEY);
            }
            return;
        }
        if !projected.contains(&heights::Slot::Clearance.as_str()) {
            reset_op_param(op, edit, fields::CLEARANCE.client);
        }
    }
    let companion = companion_key(key);
    let keep = |stored: &str| {
        let client = client_param(stored);
        client != key && Some(client) != companion
    };
    edit.params.retain(|stored, _| keep(stored));
    if key == fields::TOOL.client || key == fields::TOOL.native {
        edit.tool_id = None;
        clear_cut(op);
        op.recipe = None;
        op.overrides.remove(fields::TOOL.native);
    }
    if fields::HOLDING_TABS
        .iter()
        .any(|setting| setting.client == key)
    {
        op.overrides.remove(fields::TABS.native);
    }
    if uses_planar_pattern(op.kind)
        && (key == fields::PATTERN.client || key == fields::LINKING.client)
    {
        edit.params.remove(fields::LINKING.client);
        op.overrides.remove(fields::LINKING.native);
    }
    // A withdrawn option no longer has an active editor or native_param,
    // but either spelling may still be pinned on the saved operation.
    op.overrides.retain(|native, _| keep(native));
    // The draft is presented while the replacement plan is running. Do not
    // carry forward the last plan's parameter tags for a reset setting.
    if let Some(params) = op.params.as_object_mut() {
        params.retain(|stored, _| keep(stored));
    }
}

fn apply_op_edit(op: &mut Operation, edit: &OpEdit, settings: &Value) -> Result<(), String> {
    // Keep the chosen workbench method available during the first calculation.
    if let Some(kind) = edit.kind.as_deref() {
        authoring::stamp(op, Some(kind));
    }
    // The hole method a person chose holds the planner to that cutter type.
    if let Some(method) = edit
        .kind
        .as_deref()
        .and_then(chipwise_cam::spec::targets::hole_method)
    {
        op.overrides.insert("hole_method".into(), json!(method));
    }
    op.overrides.retain(|key, _| {
        let native = chipwise_cam::finish_selection::native_key(key);
        !is_finish_setting(client_param(native))
            || !(edit.params.contains_key(native) || edit.params.contains_key(client_param(native)))
    });
    for (key, value) in &edit.params {
        // Selection limits are inputs to the planner even when malformed or
        // unsupported. Dropping one here could generate an unrestricted cut.
        if is_finish_setting(client_param(key))
            || op.kind == OpKind::Thread && fields::unsupported_thread_setting(key)
        {
            op.overrides.insert(key.clone(), value.clone());
            continue;
        }
        // Saved Face and Flat finish jobs may still pin linking. The native
        // resolver uses it to read a previous traversal or refuse a conflict.
        if uses_planar_pattern(op.kind) && key == fields::LINKING.client {
            op.overrides
                .insert(fields::LINKING.native.into(), value.clone());
            continue;
        }
        let Some(property) = native_param(op.kind.as_str(), key) else {
            continue;
        };
        if param_error(key, value, settings).is_none()
            && !awaiting_param(op.kind.as_str(), key, value, &edit.params)
        {
            let value = match value.as_str() {
                Some("oneWay") if property == fields::LINKING.native => json!("one-way"),
                Some(point) if property == fields::START_POINT.native && point != "auto" => {
                    json!(profile_start_xy(point))
                }
                _ => value.clone(),
            };
            let client = client_param(property);
            if client != property {
                op.overrides.remove(client);
            }
            op.overrides.insert(property.into(), value);
        }
    }
    if supports_parameter(op.kind.as_str(), fields::TABS.native) {
        match edit
            .params
            .get(fields::TABS.client)
            .and_then(Value::as_bool)
        {
            Some(true) => {
                let placement = edit
                    .params
                    .get(fields::TAB_PLACEMENT.client)
                    .and_then(Value::as_str)
                    .unwrap_or("auto");
                let mut tabs = json!({
                    (fields::TAB_WIDTH.native):edit.params.get(fields::TAB_WIDTH.client).cloned().unwrap_or(json!(3)),
                    (fields::TAB_HEIGHT.native):edit.params.get(fields::TAB_HEIGHT.client).cloned().unwrap_or(json!(1)),
                    (fields::TAB_PLACEMENT.native):placement,
                });
                if let Some(plane) = edit.params.get(fields::TAB_PLANE.client) {
                    tabs[fields::TAB_PLANE.native] = plane.clone();
                }
                tabs[fields::TAB_SHAPE.native] = edit
                    .params
                    .get(fields::TAB_SHAPE.client)
                    .cloned()
                    .unwrap_or(json!("rectangle"));
                let (input, fallback) = match placement {
                    "spacing" => (&fields::TAB_SPACING, json!(50)),
                    "auto" | "evenly" | "auto evenly" => (&fields::TAB_COUNT, json!(4)),
                    _ => (&fields::TAB_POSITIONS, json!([])),
                };
                tabs[input.native] = edit.params.get(input.client).cloned().unwrap_or(fallback);
                op.overrides.insert(fields::TABS.native.into(), tabs);
            }
            Some(false) => {
                op.overrides.insert(fields::TABS.native.into(), Value::Null);
            }
            None => {}
        }
    }
    if let Some(tool_id) = &edit.tool_id {
        let native_id = tool_id
            .strip_prefix('T')
            .and_then(|digits| digits.parse::<u64>().ok())
            .and_then(|number| {
                cutting::default_library()["tools"]
                    .as_array()?
                    .iter()
                    .find(|tool| tool["number"].as_u64() == Some(number))?["id"]
                    .as_str()
                    .map(str::to_owned)
            });
        op.overrides.insert(
            fields::TOOL.native.into(),
            json!(native_id.as_ref().unwrap_or(tool_id)),
        );
    }
    Ok(())
}

/// Pass saved options the operation's method refuses on to the planner,
/// which refuses that operation alone and names the field.
fn carry_refused_options(op: &mut Operation, edit: &OpEdit) {
    let Some((command, method)) = authoring::derive_method_with(op, edit.kind.as_deref()) else {
        return;
    };
    let Err(errors) = authoring::value_problems(command, method.id, &edit.params) else {
        return;
    };
    for error in errors {
        let key = native_param(op.kind.as_str(), &error.field).unwrap_or(&error.field);
        op.overrides
            .insert(key.to_owned(), edit.params[&error.field].clone());
    }
}

pub fn awaiting_param(kind: &str, key: &str, value: &Value, all: &Map<String, Value>) -> bool {
    if is_finish_setting(client_param(key))
        || value.is_null()
        || key == fields::DWELL.client && value.as_f64() == Some(0.)
    {
        return false;
    }
    if fields::HOLDING_TABS
        .iter()
        .any(|setting| setting.client == key)
    {
        return all.get(fields::TABS.client) == Some(&json!(true))
            && !supports_parameter(kind, fields::TABS.native);
    }
    native_param(kind, key).is_none()
}

fn supports_parameter(kind: &str, parameter: &str) -> bool {
    engine_kind(kind).is_some_and(|operation| {
        operation["editable_params"]
            .as_array()
            .is_some_and(|keys| keys.iter().any(|key| key == parameter))
    })
}

pub fn supports_kind(kind: &str) -> bool {
    engine_kind(kind).is_some()
}

pub fn engine_catalog() -> &'static [Value] {
    static CATALOG: OnceLock<Value> = OnceLock::new();
    CATALOG
        .get_or_init(chipwise_cam::operation_catalog)
        .as_array()
        .expect("native operation catalog is an array")
}

fn engine_kind(kind: &str) -> Option<&'static Value> {
    engine_catalog()
        .iter()
        .find(|operation| operation["id"] == kind && operation["available"] != false)
}

pub fn client_param(key: &str) -> &str {
    fields::mapped()
        .find(|setting| setting.native == key)
        .map_or(key, |setting| setting.client)
}

pub fn native_param(kind: &str, key: &str) -> Option<&'static str> {
    let setting =
        fields::mapped().find(|setting| setting.client == key || setting.native == key)?;
    supports_parameter(kind, setting.native).then_some(setting.native)
}

pub fn flat_finish_param_max(key: &str, tool: Option<&Value>) -> Option<f64> {
    if key == fields::STEPDOWN.client {
        Some(cutting::FLAT_FINISH_MAX_STEPDOWN_MM)
    } else if key == fields::STEPOVER.client {
        cutting::flat_finish_max_stepover_mm(tool?)
    } else {
        None
    }
}

pub fn flat_finish_range_error(key: &str, value: &Value, tool: Option<&Value>) -> Option<String> {
    let max = flat_finish_param_max(key, tool)?;
    let amount = value.as_f64()?;
    (!(0.0 < amount && amount <= max)).then(|| {
        if key == fields::STEPDOWN.client {
            format!("Finishing stepdown limit must be greater than zero and at most {max:.2} mm.")
        } else {
            format!("Finishing stepover must be greater than zero and at most {max} mm.")
        }
    })
}

fn profile_start_xy(point: &str) -> Option<[f64; 2]> {
    let (x, y) = point.split_once(',')?;
    let xy = [x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?];
    xy.iter().all(|axis| axis.is_finite()).then_some(xy)
}

pub fn param_error(key: &str, value: &Value, settings: &Value) -> Option<String> {
    let field = fields::by_client(client_param(key)).filter(|field| field.server_validates)?;
    let kind = field.kind;
    match kind {
        ValueKind::Text => return None,
        ValueKind::Bool(message) => return (!value.is_boolean()).then(|| message.into()),
        ValueKind::Choice(choices) => {
            return (!value.as_str().is_some_and(|v| choices.contains(&v))).then(|| {
                field.choice_error.map_or_else(
                    || format!("Choose one of {}.", choices.join(", ")),
                    String::from,
                )
            });
        }
        ValueKind::PartPoint => {
            // A point, or a face or a place along an edge kept linked (#83).
            return (!value.is_null() && !spec::is_part_pick(value))
                .then(|| "Pick a face, an edge or a point on the part.".into());
        }
        ValueKind::Heights => {
            return if value.is_null() {
                None
            } else {
                chipwise_cam::engine::spec::heights::Heights::parse(value).err()
            };
        }
        ValueKind::TabPositions => {
            return value
                .as_array()
                .is_none_or(|items| {
                    items
                        .iter()
                        .any(|item| array_numbers::<2>(item, "tab position").is_err())
                })
                .then(|| "Each tab position must contain X and Y.".into());
        }
        ValueKind::Slope => {
            return (!value.is_null()
                && !value
                    .as_f64()
                    .is_some_and(|angle| (0.0..=90.0).contains(&angle)))
            .then(|| "Finishing slope must be between 0 and 90 degrees.".into());
        }
        ValueKind::Containment => {
            if value.is_null() {
                return None;
            }
            return chipwise_cam::finish_selection::validate_containment(value).err();
        }
        ValueKind::ProfileStart => {
            return match value.as_str() {
                Some("auto") => None,
                Some(point) if profile_start_xy(point).is_some() => None,
                _ if array_numbers::<2>(value, "profile start").is_ok() => None,
                // A point picked on a part edge: the edge and how far along it.
                _ if (value["edge"].is_string() || value["edge"].is_u64())
                    && value["at"]
                        .as_f64()
                        .is_some_and(|at| (0.0..=1.0).contains(&at)) =>
                {
                    None
                }
                _ => Some("Enter auto or an X,Y start point in setup coordinates.".into()),
            };
        }
        ValueKind::Positive
        | ValueKind::NonNegative
        | ValueKind::Signed
        | ValueKind::Whole { .. }
        | ValueKind::Percent
        | ValueKind::TabCount { .. } => {}
    }

    let Ok(value) = number(value, field.client) else {
        return Some("Enter a finite number.".into());
    };
    let allows_zero = matches!(
        kind,
        ValueKind::NonNegative | ValueKind::Whole { allows_zero: true }
    );
    if kind != ValueKind::Signed {
        if allows_zero && value < 0. {
            return Some("Enter zero or a positive number.".into());
        }
        if !allows_zero && value <= 0. {
            return Some("Enter a positive number.".into());
        }
    }
    if matches!(kind, ValueKind::Whole { .. } | ValueKind::TabCount { .. }) && value.fract() != 0. {
        return Some("Enter a whole number.".into());
    }
    if kind == ValueKind::Percent && value > 100. {
        return Some("Enter a percentage up to 100.".into());
    }
    if let ValueKind::TabCount { max } = kind
        && value > f64::from(max)
    {
        return Some(format!("Enter a tab count up to {max}."));
    }

    if !matches!(field.unit, Unit::MmPerMin | Unit::Rpm) {
        return None;
    }
    let machine = &settings["machine"];
    let profile = machine["profileId"]
        .as_str()
        .and_then(|id| cutting::machine_profile(id).ok());
    if field.unit == Unit::MmPerMin {
        return machine["maxFeed"]
            .as_f64()
            .or_else(|| profile.as_ref().map(|p| p.max_feed_mm_min))
            .is_some_and(|max| value > max)
            .then(|| "The requested feed exceeds the machine's maximum feed.".into());
    }
    let min = machine["rpmMin"]
        .as_f64()
        .or_else(|| profile.as_ref().map(|p| p.min_rpm))
        .unwrap_or(0.)
        .max(1.);
    let max = machine["rpmMax"]
        .as_f64()
        .or_else(|| profile.as_ref().map(|p| p.max_rpm))
        .unwrap_or(f64::MAX);
    (value < min || value > max)
        .then(|| format!("Enter a spindle speed between {min} and {max} RPM."))
}

/// A reference picked on the part becomes a point in the part's
/// frame for this plan, read again from the face or edge every time (#83).
fn picked_point(pick: &Value, id: &str, setups: &[Setup], part: &Part) -> Result<Value, String> {
    let down = setups
        .iter()
        .find(|setup| setup.id == id)
        .map_or([0.0, 0.0, -1.0], |setup| setup.axes.z.direction.map(|v| -v));
    let point = chipwise_cam::spec::resolve_part_pick(part, pick, down)
        .ok_or("The picked face or edge is no longer on the part. Pick it again.")?;
    Ok(json!(point))
}

fn resolve_linked_picks(op: &mut Operation, setups: &[Setup], part: &Part) -> Result<(), String> {
    for field in fields::PART_POINTS {
        let key = field.native;
        if let Some(pick) = op.overrides.get(key).filter(|pick| pick.is_object()) {
            let point = picked_point(pick, &op.setup, setups, part)?;
            op.overrides.insert(key.into(), point);
        }
    }
    Ok(())
}
