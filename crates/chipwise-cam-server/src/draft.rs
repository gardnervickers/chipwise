//! Editable section 8 job state and its adapter to the native CAM planner.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
};

mod bulk_feeds;
mod compat;
#[cfg(test)]
mod tests;
mod tool_library;

use chipwise_cam::{
    Bounds, Coolant, Fixtures, GeneratedSetup, Job, Operation, OperationTargets, Origin, OriginXY,
    OriginZ, Part, Planned, Reference, Setup, SetupFixture, Stock, TargetFilter, cutting,
};
use chipwise_post::WorkOffset;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Draft {
    pub engine: Job,
    pub settings: Value,
    pub fixtures: Value,
    #[serde(default)]
    pub ops: BTreeMap<String, OpEdit>,
    #[serde(default)]
    pub setup_fixtures: BTreeMap<String, String>,
    #[serde(default)]
    deleted: BTreeSet<String>,
    #[serde(default)]
    pub accepted: BTreeSet<String>,
    /// Checked stock decisions for each setup. New region keys have a `region:`
    /// prefix. Older files may have setup-wide keys here or in `accepted`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub stock_reviews: BTreeMap<String, BTreeSet<String>>,
    #[serde(default)]
    plastic_finish_edited: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OpEdit {
    pub name: Option<String>,
    pub kind: Option<String>,
    pub targets: Option<Value>,
    pub params: Map<String, Value>,
    pub tool_id: Option<String>,
    pub duplicate_of: Option<String>,
    ordered: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) enabled_edited: bool,
}

impl Draft {
    pub fn new(filename: &str, sha: &str) -> Self {
        let mut engine = Job::default();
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
                "wcs":"G54",
                "origin":{"x":"min","y":"min","z":"stockTop"},
                "stock":{"mode":"offset","sides":2.,"top":1.,"bottom":1.},
                "prefs":{"cutDirection":"climb","autoChamfer":false,"autoFlip":true,"plasticFinish":false,"keepOperationOrder":false,
                    "finishAllowance":{"walls":0.3,"floors":0.2}},
                "tools":{"restrict":false,"shortestStickout":true,
                    "allowed":tools.iter().filter_map(|tool| tool["id"].as_str()).collect::<Vec<_>>()},
                "simulation":{"tolerance":engine.finish_tolerance_mm}
            }),
            engine,
            fixtures: json!({"items":[]}),
            ops: BTreeMap::new(),
            setup_fixtures: BTreeMap::new(),
            deleted: BTreeSet::new(),
            accepted: BTreeSet::new(),
            stock_reviews: BTreeMap::new(),
            plastic_finish_edited: false,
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
        operations.sort_by_key(|op| (op.planned_order.or(op.order).unwrap_or(u32::MAX), &op.id));
        operations
    }

    pub fn prepare(&self, part: &Part) -> Result<Job, String> {
        let mut job = self.engine.clone();
        let settings = &self.settings;
        validate_settings(settings)?;
        if let Some(tolerance) = settings["simulation"]["tolerance"].as_f64() {
            job.finish_tolerance_mm = tolerance;
        }
        job.material = string(&settings["material"], "material")?.into();
        job.machine = cutting::machine_profile(string(
            &settings["machine"]["profileId"],
            "machine.profileId",
        )?)?
        .name;
        job.postprocessor = string(&settings["post"], "post")?.into();
        crate::output::lookup(&job.postprocessor)?;
        job.coolant = if settings["coolant"].is_null() {
            Coolant::default()
        } else {
            serde_json::from_value(settings["coolant"].clone())
                .map_err(|_| "coolant must be auto, flood, mist, air or off")?
        };
        // Job settings own the coolant mode. Preserve authored output mappings.
        job.post_options.coolant = None;

        let wcs = string(&settings["wcs"], "wcs")?;
        if !WorkOffset::CODES.contains(&wcs) {
            return Err("work offset must be G54 through G59.3".into());
        }
        job.post_options.work_offset = None;
        job.wcs = Some(serde_json::from_value(json!(wcs)).map_err(|error| error.to_string())?);
        let origin =
            compat::configure_origin(native_origin(&settings["origin"])?, &settings["origin"])?;
        job.origin = None; // The workbench owns the primary setup origin and preserves each side's frame.
        job.stock = native_stock(&settings["stock"], part.bbox)?;
        let workholding = settings.get("workholding");
        let legacy_job_mode = job.workholding.is_none() && workholding.is_some();
        if let Some(choice) = workholding {
            job.workholding = Some(native_workholding(choice)?);
        }
        if let Some(first) = job.setups.first_mut() {
            first.work_offset = wcs.into();
            first.origin = origin;
        } else if wcs != "G54" || !is_default_origin(&settings["origin"]) {
            job.setups.push(Setup {
                work_offset: wcs.into(),
                origin,
                ..Setup::default()
            });
        }
        // Older workbench files used one offset for every setup. Keep distinct
        // saved assignments and have the engine allocate any duplicates.
        let mut used_offsets = BTreeSet::new();
        for (index, setup) in job.setups.iter_mut().enumerate() {
            if !setup.work_offset.is_empty() && !used_offsets.insert(setup.work_offset.clone()) {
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
        job.fixtures.validate_for_setup(
            part.bbox,
            &frame,
            Some(job.effective_workholding(Some(&primary)).into()),
        )?;

        let mut job = compat::apply_job_settings(job, settings)?;
        if settings["prefs"]["keepOperationOrder"].is_null() {
            // Older drafts recorded manual ordering only on their operations.
            job.prefs.keep_operation_order = self.ops.values().any(|edit| edit.ordered);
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
            op.calculated = None;
            op.params = Value::Null;
            op.readouts = Value::Null;
            op.status = None;
            if op.enabled {
                op.reason = None;
            }
            op.regions.clear();
            if self.is_deleted(&op.id) {
                op.enabled = false;
            }
            if let Some(edit) = self.ops.get(&op.id) {
                apply_op_edit(op, edit, settings)?;
            }
            chipwise_cam::finish_selection::normalize_slopes(&mut op.overrides);
        }
        // A name or a saved, unsupported display parameter does not change the CAM inputs.
        // Keep authored operations, disabled suggestions, and actual native edits.
        job.operations.retain(|op| {
            !op.enabled
                || is_authored(op)
                || op.orientation.is_some()
                || !op.overrides.is_empty()
                || self.ops.get(&op.id).is_some_and(|edit| {
                    edit.ordered || edit.enabled_edited || edit.targets.is_some()
                })
        });
        Ok(job)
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
                    op.geometry = before.geometry.clone();
                    op.geometry_frame = before.geometry_frame.clone();
                    op.overrides = before.overrides.clone();
                    if self.is_deleted(&op.id) {
                        op.enabled = before.enabled;
                    }
                }
                op
            })
            .collect();
        self.settings["machine"]["profileId"] = json!(engine.machine);
        self.settings["prefs"]["keepOperationOrder"] = json!(engine.prefs.keep_operation_order);
        self.engine = engine;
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
        let result = match action {
            "settings" => {
                if let Some(origin) = body.get("origin") {
                    if origin.get("custom").is_some_and(|value| !value.is_null()) {
                        self.settings["origin"] = json!({});
                    } else if self.settings["origin"].get("custom").is_some() {
                        self.settings["origin"] = json!({"x":"min","y":"min","z":"stockTop"});
                    }
                }
                if body["prefs"]["finishAllowance"].is_object()
                    && !self.settings["prefs"]["finishAllowance"].is_object()
                {
                    let previous = self.settings["prefs"]["finishAllowance"].as_f64();
                    self.settings["prefs"]["finishAllowance"] =
                        json!({"walls":previous.unwrap_or(0.3),"floors":previous.unwrap_or(0.2)});
                }
                merge(&mut self.settings, body);
                if let Some(value) = body["prefs"].get("plasticFinish") {
                    self.plastic_finish_edited = !value.is_null();
                }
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
                if !self.plastic_finish_edited {
                    self.settings["prefs"]["plasticFinish"] =
                        json!(self.settings["material"] == "acetal");
                }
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
                let id = Uuid::new_v4().to_string();
                let base = crate::presentation::operation_name(kind, &Value::Null);
                let existing: BTreeSet<_> = self
                    .engine
                    .operations
                    .iter()
                    .filter(|op| !self.is_deleted(&op.id))
                    .map(|op| {
                        crate::presentation::operation_display_name(Some(self), op, &Value::Null)
                    })
                    .collect();
                let name = if existing.contains(&base) {
                    (2..)
                        .map(|n| format!("{base} {n}"))
                        .find(|candidate| !existing.contains(candidate))
                        .unwrap()
                } else {
                    base
                };
                let edit = OpEdit {
                    kind: Some(kind.into()),
                    targets: Some(validate_targets(body.get("targets").unwrap_or(&json!({})))?),
                    ..OpEdit::default()
                };
                let targets = decode_targets(edit.targets.as_ref().expect("validated targets"))?;
                self.insert(
                    Operation {
                        id: id.clone(),
                        name,
                        setup,
                        kind: native_kind.into(),
                        targets: Some(targets),
                        ..Operation::default()
                    },
                    edit,
                    after,
                )?;
                self.edit_op(Some(part), &id, body)?;
                if let Some(strategy) = match kind {
                    "adaptive" => Some("adaptive"),
                    "pocket" | "pocket_roughing" => Some("pocket"),
                    _ => None,
                } {
                    self.ops
                        .get_mut(&id)
                        .unwrap()
                        .params
                        .entry("strategy")
                        .or_insert(json!(strategy));
                }
                // Automatic filters remain authorable and resolve with the plan.
                // Check explicit geometry picks before committing the new operation.
                if has_explicit_targets(&body["targets"])
                    && let Some(plan) = prior
                {
                    plan.validate_target_edit(self.prepare(part)?, &id, part)?;
                }
                json!({"opId":id})
            }
            "bulk_feeds" => self.bulk_feeds(body)?,
            "edit" => {
                let id = op_id.ok_or("missing operation ID")?;
                self.edit_op(Some(part), id, body)?;
                if has_targets(&body["targets"])
                    && let Some(plan) = prior
                {
                    plan.validate_target_edit(self.prepare(part)?, id, part)?;
                }
                json!({"opId":id})
            }
            "delete" => {
                let id = op_id.ok_or("missing operation ID")?;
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
                validate_op_selections(&op, self.ops.get(id), Some(part))?;
                let mut edit = self.ops.get(id).cloned().unwrap_or_default();
                edit.duplicate_of = Some(id.into());
                if let Some(name) = &mut edit.name {
                    name.push_str(" copy");
                }
                op.id = Uuid::new_v4().to_string();
                op.calculated = None;
                if let Some(targets) = edit.targets.as_ref().filter(|_| supports_kind(&op.kind)) {
                    op.targets = Some(decode_targets(targets)?);
                    op.geometry = None;
                    op.geometry_frame = None;
                } else if !is_authored(&op) {
                    if op
                        .params
                        .get("auto_chamfer")
                        .is_some_and(|tag| tag["value"] == true)
                    {
                        op.targets = Some(OperationTargets {
                            filter: Some(TargetFilter::Many(vec![
                                "allOuterTopEdges".into(),
                                "allHoleEdges".into(),
                            ])),
                            ..OperationTargets::default()
                        });
                    } else {
                        op.geometry = Some(json!({"template":id}));
                    }
                }
                op.params = Value::Null;
                op.readouts = Value::Null;
                op.status = None;
                op.reason = None;
                op.regions.clear();
                let new_id = op.id.clone();
                self.insert(op, edit, Some(id))?;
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
                    self.settings["prefs"]["keepOperationOrder"] = json!(true);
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
                self.settings["prefs"]["keepOperationOrder"] = json!(true);
                json!({})
            }
            "suggest" => self.suggest(body)?,
            "setup" => {
                let side = string(&body["side"], "side")?;
                if !["top", "bottom", "front", "back", "left", "right"].contains(&side) {
                    return Err("unknown setup side".into());
                }
                let fixture = optional_text(body, "fixture")?
                    .map(setup_fixture)
                    .transpose()?;
                let mut manual = Setup {
                    id: side.into(),
                    side: side.into(),
                    fixture,
                    secondary_roughing: side == "bottom",
                    ..Setup::default()
                };
                let setup_id = if let Some(existing) = self
                    .engine
                    .setups
                    .iter_mut()
                    .find(|setup| setup.side == side)
                {
                    if existing.generated != Some(GeneratedSetup::Flip) {
                        return Err(format!("{side} setup already exists"));
                    }
                    manual.id.clone_from(&existing.id);
                    manual.work_offset.clone_from(&existing.work_offset);
                    let id = manual.id.clone();
                    *existing = manual;
                    self.setup_fixtures.remove(&id);
                    // Rebuild the fixture-dependent defaults. Keep operations the
                    // operator explicitly authored on this side.
                    self.engine
                        .operations
                        .retain(|op| op.setup != id || is_authored(op));
                    id
                } else {
                    let id = manual.id.clone();
                    self.engine.setups.push(manual);
                    id
                };
                json!({"setupId":setup_id})
            }
            _ => return Err(format!("unknown edit action {action}")),
        };
        Ok(result)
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

    fn visible_in_setup(&self, setup: &str) -> Vec<String> {
        self.ordered_operations(setup)
            .into_iter()
            .map(|op| op.id.clone())
            .collect()
    }

    fn order_ops(&mut self, order: &[&str]) {
        for (position, id) in order.iter().enumerate() {
            if let Some(op) = self.engine.operations.iter_mut().find(|op| op.id == *id) {
                op.order = Some(position as u32);
                op.planned_order = None;
                self.ops.entry((*id).into()).or_default().ordered = true;
            }
        }
    }

    fn insert(&mut self, op: Operation, edit: OpEdit, after: Option<&str>) -> Result<(), String> {
        let mut order = self.visible_in_setup(&op.setup);
        let index = match after {
            Some(after) => order
                .iter()
                .position(|id| id == after)
                .map(|index| index + 1)
                .ok_or("after must refer to an operation in the same setup")?,
            None => order.len(),
        };
        order.insert(index, op.id.clone());
        self.ops.insert(op.id.clone(), edit);
        self.engine.operations.push(op);
        self.order_ops(&order.iter().map(String::as_str).collect::<Vec<_>>());
        Ok(())
    }

    fn edit_op(&mut self, part: Option<&Part>, id: &str, body: &Value) -> Result<(), String> {
        for key in ["boundary", "avoid", "height", "containment"] {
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
        let op = &mut self.engine.operations[index];
        let edit = self.ops.entry(id.into()).or_default();
        // A saved invalid selection keeps the operation refused, but must not
        // stop the user from renaming, disabling or otherwise editing it.
        let saved = selection_issues(op, Some(edit), part);
        if let Some(reset) = body.get("reset") {
            if reset == "all" {
                edit.params.clear();
                edit.tool_id = None;
                op.overrides.clear();
            } else {
                for key in reset.as_array().ok_or("reset must be an array or all")? {
                    let key = client_param(string(key, "reset parameter")?);
                    reset_op_param(op, edit, key);
                }
            }
        }
        if let Some(params) = body.get("params") {
            let params = object(params, "params")?;
            if params.contains_key("boundary") && params.contains_key("containment") {
                return Err(
                    "Supply only one boundary. Use reset to clear a previous setting.".into(),
                );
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
                if value["source"] == "calc" && value.get("value").is_none()
                    || is_finish_setting(key) && setting.is_null()
                {
                    reset_op_param(op, edit, key);
                } else {
                    // Both spellings address the same boundary. Replacing either
                    // must also remove the native copy saved by the last plan.
                    match key {
                        "boundary" => reset_op_param(op, edit, "containment"),
                        "containment" => reset_op_param(op, edit, "boundary"),
                        _ => {}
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
            if name.trim().is_empty() || name.chars().count() > 160 {
                return Err("name must contain between 1 and 160 characters".into());
            }
            edit.name = Some(name.into());
        }
        if let Some(tool) = body.get("toolId") {
            edit.tool_id = optional_text(body, "toolId")?.map(str::to_owned);
            if tool.is_null() {
                op.overrides.remove("tool");
            }
        }
        if let Some(targets) = body.get("targets") {
            if targets.is_null() {
                edit.targets = None;
                op.overrides.remove("__workbench_targets");
                if op.targets.is_some() {
                    op.targets = Some(OperationTargets::default());
                }
            } else {
                edit.targets = Some(validate_targets(targets)?);
                if is_authored(op) && supports_kind(&op.kind) {
                    op.set_targets(decode_targets(targets)?);
                }
            }
        }
        if let Some(orientation) = orientation {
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
            .map_or(Ok(()), |(_, reason)| Err(reason))
    }

    fn validate_flat_finish_edit(&self, index: usize, body: &Value) -> Result<(), String> {
        let op = &self.engine.operations[index];
        if op.kind != "flat_finish" {
            return Ok(());
        }
        let edit = self.ops.get(&op.id);
        let reset_tool = body["reset"] == "all"
            || body["reset"].as_array().is_some_and(|keys| {
                keys.iter()
                    .any(|key| matches!(key.as_str(), Some("tool" | "toolId")))
            });
        let tool_id = match body.get("toolId") {
            Some(tool) => tool.as_str(),
            None if reset_tool => None,
            None => edit
                .and_then(|edit| edit.tool_id.as_deref())
                .or_else(|| op.overrides.get("tool").and_then(Value::as_str))
                .or_else(|| op.calculated.as_ref()?.get("tool")?.as_str()),
        };
        for (stored, value) in body["params"].as_object().into_iter().flatten() {
            let key = client_param(stored);
            if !matches!(key, "stepdown" | "stepover")
                || value["source"] == "calc" && value.get("value").is_none()
            {
                continue;
            }
            let value = value.get("value").unwrap_or(value);
            let message = if key == "stepover"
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

    fn suggest(&mut self, body: &Value) -> Result<Value, String> {
        let setup = string(&body["setup"], "setup")?;
        self.setup(setup)?;
        let keep_edited = body.get("keepEdited").map_or(Ok(true), |value| {
            value.as_bool().ok_or("keepEdited must be boolean")
        })?;
        let mut added = Vec::new();
        let mut removed = Vec::new();
        let mut changed = Vec::new();
        self.engine.operations.retain_mut(|op| {
            if op.setup != setup {
                return true;
            }
            if self.deleted.remove(&op.id) {
                op.enabled = true;
                added.push(op.id.clone());
            }
            if keep_edited {
                return true;
            }
            let edited =
                self.ops.remove(&op.id).is_some() || !op.enabled || op.orientation.is_some();
            if is_authored(op) {
                removed.push(op.id.clone());
                false
            } else {
                op.enabled = true;
                op.overrides.clear();
                op.orientation = None;
                op.order = None;
                if edited {
                    changed.push(op.id.clone());
                }
                true
            }
        });
        Ok(json!({"diff":{"added":added,"removed":removed,"changed":changed}}))
    }

    pub fn limitations_details(&self) -> Vec<Limitation> {
        let mut limitations = Vec::new();
        let settings = &self.settings;
        let rules = [
            (
                settings["origin"]["custom"].is_array() && !compat::independent_origin(),
                "origin.custom",
                "Custom origin coordinates",
            ),
            (
                mixed_origin(&settings["origin"]) && !compat::independent_origin(),
                "origin.x",
                "Mixed center and edge origin axes",
            ),
            (
                settings["stock"]["mode"] == "cylinder",
                "stock.mode",
                "Cylindrical stock geometry",
            ),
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
            if field != "profileId" && !value.is_null() && !compat::machine_field(field) {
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
                    if awaiting_param(&op.kind, key, value, &edit.params) {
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

fn validate_settings(settings: &Value) -> Result<(), String> {
    for group in ["machine", "origin", "stock", "prefs", "tools"] {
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
            &[
                "autoChamfer",
                "autoFlip",
                "plasticFinish",
                "keepOperationOrder",
            ][..],
        ),
        ("tools", &["restrict", "shortestStickout"][..]),
    ] {
        for field in fields {
            if !settings[group][*field].is_null() && !settings[group][*field].is_boolean() {
                return Err(format!("{group}.{field} must be boolean"));
            }
        }
    }
    for (field, options) in [
        ("pocketRoughing", &["adaptive", "offset", "zigzag"][..]),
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

fn mixed_origin(origin: &Value) -> bool {
    matches!(
        (origin["x"].as_str(), origin["y"].as_str()),
        (Some("center"), Some("min" | "max")) | (Some("min" | "max"), Some("center"))
    )
}

fn is_default_origin(origin: &Value) -> bool {
    origin["x"] == "min"
        && origin["y"] == "min"
        && origin["z"] == "stockTop"
        && origin["custom"].is_null()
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
    let (reference, z) = match optional_text(origin, "z")?.unwrap_or("stockTop") {
        "stockTop" => (Reference::Stock, OriginZ::Top),
        "partTop" => (Reference::Part, OriginZ::Top),
        "bottom" => (Reference::Stock, OriginZ::Bottom),
        _ => return Err("origin Z must be stockTop, partTop or bottom".into()),
    };
    Ok(Origin {
        reference,
        xy,
        z,
        ..Origin::default()
    })
}

fn native_stock(value: &Value, part: Bounds) -> Result<Stock, String> {
    Ok(match optional_text(value, "mode")?.unwrap_or("offset") {
        "offset" => {
            let side = optional_number(value, "sides")?.unwrap_or(0.);
            let per = &value["perSide"];
            if !per.is_null() {
                object(per, "stock.perSide")?;
            }
            let min = [
                optional_number(per, "minX")?.unwrap_or(side),
                optional_number(per, "minY")?.unwrap_or(side),
                optional_number(value, "bottom")?.unwrap_or(0.),
            ];
            let max = [
                optional_number(per, "maxX")?.unwrap_or(side),
                optional_number(per, "maxY")?.unwrap_or(side),
                optional_number(value, "top")?.unwrap_or(0.),
            ];
            if min.iter().chain(&max).any(|amount| *amount < 0.) {
                return Err("stock offsets must be nonnegative".into());
            }
            Stock::Offsets { min, max }
        }
        "box" => Stock::Size {
            size: array_numbers(&value["size"], "stock.size")?,
        },
        "explicit" => Stock::Explicit {
            min: array_numbers(&value["min"], "stock.min")?,
            max: array_numbers(&value["max"], "stock.max")?,
        },
        "cylinder" => {
            // Provide a preview with an enclosing box. Readiness carries the
            // shape limitation so the rectangular preview cannot be exported.
            let diameter = number(&value["diameter"], "stock.diameter")?;
            let height = number(&value["height"], "stock.height")?;
            Stock::Size {
                size: [diameter, diameter, height],
            }
        }
        "body" => Stock::Explicit {
            min: part.min,
            max: part.max,
        },
        _ => return Err("stock mode must be offset, box, explicit, cylinder or body".into()),
    })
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
        if record["appliesTo"].is_null() {
            record
                .as_object_mut()
                .expect("fixture object")
                .remove("appliesTo");
        }
    }
    if let Some(vise) = native.get_mut("vise").filter(|vise| !vise.is_null()) {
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
    }
    serde_json::from_value(native)
        .map(Fixtures::Config)
        .map_err(|error| format!("fixtures: {error}"))
}

fn validate_targets(value: &Value) -> Result<Value, String> {
    decode_targets(value)?;
    Ok(value.clone())
}

pub(crate) fn has_targets(targets: &Value) -> bool {
    targets["filter"].is_string()
        || targets["filter"]
            .as_array()
            .is_some_and(|ids| !ids.is_empty())
        || has_explicit_targets(targets)
}

pub(crate) fn has_explicit_targets(targets: &Value) -> bool {
    ["faces", "edges", "features"]
        .iter()
        .any(|key| targets[key].as_array().is_some_and(|ids| !ids.is_empty()))
}

fn decode_targets(value: &Value) -> Result<OperationTargets, String> {
    let targets: OperationTargets =
        serde_json::from_value(value.clone()).map_err(|error| format!("targets: {error}"))?;
    let filters: &[String] = match &targets.filter {
        Some(TargetFilter::One(filter)) => std::slice::from_ref(filter),
        Some(TargetFilter::Many(filters)) => filters,
        None => &[],
    };
    if filters.iter().any(|filter| {
        !["allTopFaces", "allHoleEdges", "allOuterTopEdges"].contains(&filter.as_str())
    }) {
        return Err("unrecognized geometry filter".into());
    }
    Ok(targets)
}

fn is_authored(op: &Operation) -> bool {
    op.geometry.is_some() || op.targets.is_some()
}

fn native_kind(kind: &str) -> &str {
    match kind {
        "face" => "facing",
        "drill" | "peck" | "bore" => "holes",
        "spot_drill" => "spot",
        "tapping" => "tap",
        "threadMill" | "thread_mill" => "thread",
        "rough3d" | "adaptive" | "pocket" | "pocket_roughing" => "roughing",
        "rest_pocket" => "rest",
        "restRough" | "rest-rough" => "rest_rough",
        "parallel" | "finish_3d" => "parallel_finish",
        "contour" | "profile" => "outside_profile",
        "wallFinish" => "wall_finish",
        "flatFinish" | "floor_finish" | "finish" => "flat_finish",
        "waterline" => "waterline_finish",
        "swarf" => "swarf_finish",
        "scallop" => "scallop_finish",
        "chamfer" | "deburr" => "edge_chamfer",
        kind => kind,
    }
}

fn is_finish_setting(key: &str) -> bool {
    matches!(
        key,
        "boundary" | "containment" | "avoid" | "height" | "slopeMin" | "slopeMax"
    )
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

pub(crate) fn saved_selection<'a>(
    op: &'a Operation,
    edit: Option<&'a OpEdit>,
    native: &str,
) -> Option<&'a Value> {
    let layer = selection_layer(op, edit, native);
    layer
        .get(client_param(native))
        .or_else(|| layer.get(native))
}

pub(crate) fn selection_issues(
    op: &Operation,
    edit: Option<&OpEdit>,
    part: Option<&Part>,
) -> Vec<(&'static str, String)> {
    chipwise_cam::finish_selection::issues(&op.kind, part, |key| {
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

fn reset_op_param(op: &mut Operation, edit: &mut OpEdit, key: &str) {
    edit.params.retain(|stored, _| client_param(stored) != key);
    if matches!(key, "toolId" | "tool") {
        edit.tool_id = None;
        op.overrides.remove("tool");
    }
    if matches!(
        key,
        "holdingTabs" | "tabCount" | "tabWidth" | "tabHeight" | "tabPlacement" | "tabPositions"
    ) {
        op.overrides.remove("tabs");
    }
    if is_finish_setting(key) {
        op.overrides.retain(|native, _| client_param(native) != key);
    } else if let Some(native) = native_param(&op.kind, key) {
        op.overrides.remove(native);
    }
}

fn apply_op_edit(op: &mut Operation, edit: &OpEdit, settings: &Value) -> Result<(), String> {
    if edit.kind.as_deref() == Some("bore") {
        op.overrides.insert("hole_method".into(), json!("bore"));
    }
    op.overrides.retain(|key, _| {
        let native = chipwise_cam::finish_selection::native_key(key);
        !is_finish_setting(client_param(native))
            || !(edit.params.contains_key(native) || edit.params.contains_key(client_param(native)))
    });
    for (key, value) in &edit.params {
        // Selection limits are inputs to the planner even when malformed or
        // unsupported. Dropping one here could generate an unrestricted cut.
        if is_finish_setting(client_param(key)) {
            op.overrides.insert(key.clone(), value.clone());
            continue;
        }
        let Some(property) = native_param(&op.kind, key) else {
            continue;
        };
        if param_error(key, value, settings).is_none()
            && !awaiting_param(&op.kind, key, value, &edit.params)
        {
            let value = match (property, value.as_str()) {
                ("strategy", Some("zigzag")) => json!("raster"),
                ("linking", Some("oneWay")) => json!("one-way"),
                ("start_point", Some(point)) if point != "auto" => json!(profile_start_xy(point)),
                _ => value.clone(),
            };
            op.overrides.insert(property.into(), value);
        }
    }
    if supports_parameter(&op.kind, "tabs") {
        match edit.params.get("holdingTabs").and_then(Value::as_bool) {
            Some(true) => {
                let placement = edit
                    .params
                    .get("tabPlacement")
                    .and_then(Value::as_str)
                    .unwrap_or("auto");
                let mut tabs = json!({
                    "width":edit.params.get("tabWidth").cloned().unwrap_or(json!(3)),
                    "height":edit.params.get("tabHeight").cloned().unwrap_or(json!(1)),
                    "placement":placement,
                });
                if let Some(count) = edit.params.get("tabCount") {
                    tabs["count"] = count.clone();
                } else if placement == "auto" {
                    tabs["count"] = json!(4);
                }
                if placement != "auto" {
                    tabs["positions"] = edit
                        .params
                        .get("tabPositions")
                        .cloned()
                        .unwrap_or(json!([]));
                }
                op.overrides.insert("tabs".into(), tabs);
            }
            Some(false) => {
                op.overrides.insert("tabs".into(), Value::Null);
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
        op.overrides
            .insert("tool".into(), json!(native_id.as_ref().unwrap_or(tool_id)));
    }
    if let Some(targets) = &edit.targets {
        if supports_kind(&op.kind) || !is_authored(op) {
            op.set_targets(decode_targets(targets)?);
        }
    }
    Ok(())
}

fn awaiting_param(kind: &str, key: &str, value: &Value, all: &Map<String, Value>) -> bool {
    if is_finish_setting(client_param(key))
        || value.is_null()
        || key == "dwell" && value.as_f64() == Some(0.)
    {
        return false;
    }
    if matches!(
        key,
        "holdingTabs" | "tabCount" | "tabWidth" | "tabHeight" | "tabPlacement" | "tabPositions"
    ) {
        return all.get("holdingTabs") == Some(&json!(true)) && !supports_parameter(kind, "tabs");
    }
    native_param(kind, key).is_none()
        || key == "strategy"
            && (value == "adaptive" && !supports_parameter(kind, "max_engagement_pct")
                || value == "rest")
}

fn supports_parameter(kind: &str, parameter: &str) -> bool {
    engine_kind(kind).is_some_and(|operation| {
        operation["editable_params"]
            .as_array()
            .is_some_and(|keys| keys.iter().any(|key| key == parameter))
    })
}

fn supports_kind(kind: &str) -> bool {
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

const PARAMETERS: &[(&str, &str)] = &[
    ("feed", "feed_mm_min"),
    ("rpm", "spindle_rpm"),
    ("stickout", "stickout_mm"),
    ("plunge", "plunge_mm_min"),
    ("stepdown", "stepdown_mm"),
    ("stepover", "stepover_mm"),
    ("roughingStepdown", "roughing_stepdown_mm"),
    ("roughingStepover", "roughing_stepover_mm"),
    ("roughingFeed", "roughing_feed_mm_min"),
    ("peck", "peck_mm"),
    ("boreFinishAllowance", "bore_finish_allowance_mm"),
    ("leaveWalls", "radial_allowance_mm"),
    ("leaveFloors", "bottom_allowance_mm"),
    ("strategy", "strategy"),
    ("radialPasses", "radial_passes"),
    ("springPasses", "spring_passes"),
    ("ra", "surface_finish_ra"),
    ("radialEngagementPct", "max_engagement_pct"),
    ("chipClearance", "chip_clearance"),
    ("passAngle", "pass_angle_deg"),
    ("linking", "linking"),
    ("boundaryCleanup", "boundary_cleanup"),
    ("cutDirection", "cut_direction"),
    ("clearance", "clearance_z_mm"),
    ("pattern", "pattern"),
    ("chamferWidth", "width_mm"),
    ("angle", "angle_deg"),
    ("finishStrategy", "finish_strategy"),
    ("floorZ", "floor_z_mm"),
    ("totalDepth", "total_depth_mm"),
    ("slopeMin", "slope_from_deg"),
    ("slopeMax", "slope_to_deg"),
    ("floorOffset", "floor_offset_mm"),
    ("maxSegment", "max_segment_mm"),
    ("maxFanning", "max_fanning_deg_per_mm"),
    ("maxTilt", "max_tilt_deg"),
    ("nearRuledTolerance", "near_ruled_tolerance_mm"),
    ("tapMode", "tap_mode"),
    ("threadDirection", "thread_direction"),
    ("threadHand", "thread_hand"),
    ("pitch", "pitch_mm"),
    ("depthZ", "depth_z_mm"),
    ("holeEntryZ", "hole_entry_z_mm"),
    ("boreEntryZ", "bore_entry_z_mm"),
    ("modelBoreEndZ", "model_bore_end_z_mm"),
    ("modelBoreDepth", "model_bore_depth_mm"),
    ("modelTipLimitZ", "model_tip_limit_z_mm"),
    ("drillPointAngle", "drill_point_angle_deg"),
    ("drillTipLength", "drill_tip_length_mm"),
    ("drillTipZ", "drill_tip_z_mm"),
    ("drillDepth", "drill_depth_mm"),
    ("fullDiameterDepth", "full_diameter_depth_mm"),
    ("depthReference", "depth_reference"),
    ("breakthrough", "breakthrough_mm"),
    ("compensation", "compensation"),
    ("leadInType", "lead_in_type"),
    ("leadInSize", "lead_in_mm"),
    ("leadOutType", "lead_out_type"),
    ("leadOutSize", "lead_out_mm"),
    ("profileStart", "start_point"),
    ("containment", "containment"),
    ("boundary", "boundary"),
    ("avoid", "avoid"),
    ("height", "height"),
    ("restSource", "rest_source"),
    ("referenceDiameter", "reference_diameter_mm"),
    ("referenceCornerRadius", "reference_corner_radius_mm"),
    ("referenceAllowance", "reference_allowance_mm"),
    ("restTolerance", "rest_tolerance_mm"),
    ("restOverlap", "rest_overlap_mm"),
    ("minRestVolume", "minimum_rest_volume_mm3"),
    ("stockToLeave", "stock_to_leave_mm"),
    ("restSlope", "rest_slope_deg"),
    ("offsetPasses", "offset_passes"),
];

pub fn client_param(key: &str) -> &str {
    PARAMETERS
        .iter()
        .find_map(|(client, native)| (*native == key).then_some(*client))
        .unwrap_or(key)
}

pub fn native_param(kind: &str, key: &str) -> Option<&'static str> {
    let parameter = PARAMETERS
        .iter()
        .find_map(|(client, native)| (*client == key || *native == key).then_some(*native))?;
    supports_parameter(kind, parameter).then_some(parameter)
}

pub(crate) fn flat_finish_param_max(key: &str, tool: Option<&Value>) -> Option<f64> {
    match key {
        "stepdown" => Some(cutting::FLAT_FINISH_MAX_STEPDOWN_MM),
        "stepover" => cutting::flat_finish_max_stepover_mm(tool?),
        _ => None,
    }
}

pub(crate) fn flat_finish_range_error(
    key: &str,
    value: &Value,
    tool: Option<&Value>,
) -> Option<String> {
    let max = flat_finish_param_max(key, tool)?;
    let amount = value.as_f64()?;
    (!(0.0 < amount && amount <= max)).then(|| {
        if key == "stepdown" {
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
    let key = client_param(key);
    if key == "strategy" {
        if !matches!(
            value.as_str(),
            Some("adaptive" | "pocket" | "offset" | "zigzag" | "raster" | "automatic" | "rest")
        ) {
            return Some("Choose a supported strategy.".into());
        }
        return None;
    }
    if key == "holdingTabs" {
        return (!value.is_boolean()).then(|| "Choose whether to leave holding tabs.".into());
    }
    if key == "chipClearance" {
        return (!value.is_boolean())
            .then(|| "Choose whether to retract for chip clearance.".into());
    }
    if key == "boundaryCleanup" {
        return (!value.is_boolean())
            .then(|| "Choose whether to include a boundary cleanup pass.".into());
    }
    let choices: Option<&[&str]> = match key {
        "tapMode" => Some(&[
            "rigid",
            "floating",
            "floating_holder",
            "threadMill",
            "manual",
        ]),
        "threadDirection" => Some(&["bottom_up", "top_down"]),
        "threadHand" => Some(&["right", "left"]),
        "finishStrategy" => Some(&["automatic", "parallel", "waterline", "scallop"]),
        "restSource" => Some(&["in_process", "reference_tool"]),
        "pattern" => Some(&["parallel", "zigzag", "offset", "offset-outside-in"]),
        "cutDirection" => Some(&["climb", "conventional"]),
        "compensation" => Some(&["computer", "wear"]),
        "linking" => Some(&["one-way", "oneWay", "zigzag"]),
        "tabPlacement" => Some(&["auto", "positions", "pick", "typed"]),
        "leadInType" | "leadOutType" => Some(&["arc", "arc_with_line", "line", "none"]),
        _ => None,
    };
    if let Some(choices) = choices {
        return (!value.as_str().is_some_and(|v| choices.contains(&v)))
            .then(|| format!("Choose one of {}.", choices.join(", ")));
    }
    if key == "tabPositions" {
        if value.as_array().is_none_or(|items| {
            items
                .iter()
                .any(|item| array_numbers::<2>(item, "tab position").is_err())
        }) {
            return Some("Each tab position must contain X and Y.".into());
        }
        return None;
    }
    if matches!(key, "slopeMin" | "slopeMax" | "restSlope") {
        return (!value.is_null()
            && !value
                .as_f64()
                .is_some_and(|angle| (0.0..=90.0).contains(&angle)))
        .then(|| "Finishing slope must be between 0 and 90 degrees.".into());
    }
    if key == "containment" {
        if value.is_null() {
            return None;
        }
        let bounds = ["minX", "maxX", "minY", "maxY"].map(|field| value[field].as_f64());
        return (!matches!(bounds, [Some(a), Some(b), Some(c), Some(d)] if a < b && c < d))
            .then(|| "Containment needs ordered X and Y bounds.".into());
    }
    if key == "profileStart" {
        return match value.as_str() {
            Some("auto") => None,
            Some(point) if profile_start_xy(point).is_some() => None,
            _ if array_numbers::<2>(value, "profile start").is_ok() => None,
            _ => Some("Enter auto or an X,Y start point in setup coordinates.".into()),
        };
    }
    let allows_zero = matches!(
        key,
        "peck"
            | "peck_mm"
            | "dwell"
            | "passAngle"
            | "springPasses"
            | "spring_passes"
            | "boreFinishAllowance"
            | "leaveWalls"
            | "leaveFloors"
            | "radial_allowance_mm"
            | "bottom_allowance_mm"
            | "breakthrough"
            | "offsetPasses"
            | "referenceCornerRadius"
            | "referenceAllowance"
            | "restOverlap"
            | "minRestVolume"
            | "stockToLeave"
            | "floorOffset"
            | "maxTilt"
    );
    let signed = matches!(
        key,
        "clearance"
            | "clearance_z_mm"
            | "depthZ"
            | "floorZ"
            | "floor_z_mm"
            | "retract"
            | "passAngle"
            | "tipOffset"
            | "retractR"
    );
    let numeric = allows_zero
        || signed
        || matches!(
            key,
            "feed"
                | "feed_mm_min"
                | "rpm"
                | "spindle_rpm"
                | "plunge"
                | "plunge_mm_min"
                | "stepdown"
                | "stepdown_mm"
                | "stepover"
                | "stepover_mm"
                | "roughingStepdown"
                | "roughingStepover"
                | "roughingFeed"
                | "stepoverPct"
                | "radialEngagementPct"
                | "radialPasses"
                | "radial_passes"
                | "stickout"
                | "lead"
                | "leadInSize"
                | "leadOutSize"
                | "ra"
                | "depth"
                | "tabCount"
                | "tabWidth"
                | "tabHeight"
                | "chamferWidth"
                | "angle"
                | "passes"
                | "finishPasses"
                | "finishStepdown"
                | "totalDepth"
                | "referenceDiameter"
                | "restTolerance"
                | "maxSegment"
                | "maxFanning"
                | "nearRuledTolerance"
        );
    if !numeric {
        return None;
    }
    let Ok(value) = number(value, key) else {
        return Some("Enter a finite number.".into());
    };
    if (!signed && value < 0.) || (!signed && !allows_zero && value == 0.) {
        return Some(
            if allows_zero {
                "Enter zero or a positive number."
            } else {
                "Enter a positive number."
            }
            .into(),
        );
    }
    if matches!(
        key,
        "tabCount"
            | "offsetPasses"
            | "passes"
            | "finishPasses"
            | "radialPasses"
            | "radial_passes"
            | "springPasses"
            | "spring_passes"
    ) && value.fract() != 0.
    {
        return Some("Enter a whole number.".into());
    }
    if matches!(key, "radialEngagementPct" | "stepoverPct") && value > 100. {
        return Some("Enter a percentage up to 100.".into());
    }
    if key == "tabCount" && value > 256. {
        return Some("Enter a tab count up to 256.".into());
    }
    let machine = &settings["machine"];
    let profile = machine["profileId"]
        .as_str()
        .and_then(|id| cutting::machine_profile(id).ok());
    if matches!(
        key,
        "feed" | "feed_mm_min" | "plunge" | "plunge_mm_min" | "roughingFeed"
    ) && machine["maxFeed"]
        .as_f64()
        .or_else(|| profile.as_ref().map(|p| p.max_feed_mm_min))
        .is_some_and(|max| value > max)
    {
        return Some("The requested feed exceeds the machine's maximum feed.".into());
    }
    if matches!(key, "rpm" | "spindle_rpm") {
        let min = machine["rpmMin"]
            .as_f64()
            .or_else(|| profile.as_ref().map(|p| p.min_rpm))
            .unwrap_or(0.);
        let max = machine["rpmMax"]
            .as_f64()
            .or_else(|| profile.as_ref().map(|p| p.max_rpm))
            .unwrap_or(f64::MAX);
        if value < min.max(1.) || value > max {
            return Some(format!(
                "Enter a spindle speed between {} and {max} RPM.",
                min.max(1.)
            ));
        }
    }
    None
}
