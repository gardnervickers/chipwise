//! Editable section 8 job state and its adapter to the native CAM planner.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
};

mod compat;
#[cfg(test)]
mod tests;

use chipwise_cam::{
    Bounds, Coolant, Fixture, FixtureKind, Job, Operation, Origin, OriginXY, OriginZ, Part,
    Planned, Reference, Setup, Stock, cutting,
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
                "coolant":"off",
                "wcs":"G54",
                "origin":{"x":"min","y":"min","z":"stockTop"},
                "stock":{"mode":"offset","sides":2.,"top":1.,"bottom":1.},
                "prefs":{"cutDirection":"climb","autoChamfer":false,"plasticFinish":false},
                "tools":{"restrict":false,"shortestStickout":true,
                    "allowed":tools.iter().filter_map(|tool| tool["id"].as_str()).collect::<Vec<_>>()},
                "simulation":{"tolerance":0.02}
            }),
            engine,
            fixtures: json!({"items":[]}),
            ops: BTreeMap::new(),
            setup_fixtures: BTreeMap::new(),
            deleted: BTreeSet::new(),
            accepted: BTreeSet::new(),
            plastic_finish_edited: false,
        }
    }

    pub fn is_deleted(&self, id: &str) -> bool {
        self.deleted.contains(id)
    }

    pub fn prepare(&self, part: &Part) -> Result<Job, String> {
        let mut job = self.engine.clone();
        let settings = &self.settings;
        validate_settings(settings)?;
        job.material = string(&settings["material"], "material")?.into();
        job.machine = string(&settings["machine"]["profileId"], "machine.profileId")?.into();
        cutting::machine_profile(&job.machine)?;
        job.postprocessor = string(&settings["post"], "post")?.into();
        if chipwise_post::lookup(&job.postprocessor).is_none() {
            return Err(format!("unknown post {}", job.postprocessor));
        }
        job.coolant = serde_json::from_value::<Coolant>(settings["coolant"].clone())
            .map_err(|_| "coolant must be flood, mist, air or off")?;
        job.post_options.coolant = None;
        if matches!(job.coolant, Coolant::Air) && job.post_options.air_output.is_none() {
            job.post_options.air_via_m7 = true;
        }

        let wcs = string(&settings["wcs"], "wcs")?;
        if !WorkOffset::CODES.contains(&wcs) {
            return Err("work offset must be G54 through G59.3".into());
        }
        job.post_options.work_offset = None;
        let origin =
            compat::configure_origin(native_origin(&settings["origin"])?, &settings["origin"])?;
        job.stock = native_stock(&settings["stock"], part.bbox)?;
        for setup in &mut job.setups {
            setup.work_offset = wcs.into();
        }
        if let Some(first) = job.setups.first_mut() {
            first.origin = origin;
        } else if wcs != "G54" || !is_default_origin(&settings["origin"]) {
            job.setups.push(Setup {
                work_offset: wcs.into(),
                origin,
                ..Setup::default()
            });
        }
        let primary = job.setups.first().cloned().unwrap_or_default();
        let frame = chipwise_cam::plan::setup_coordinates(part.bbox, &job.stock, &primary)?;
        let model_fixtures = native_fixtures(&self.fixtures, &frame)?;
        job.fixtures = compat::fixtures(&self.fixtures, model_fixtures)?;
        if !compat::scoped_fixtures()
            && let Some(clamp_top) = items(&self.fixtures)?.iter().try_fold(
                None::<f64>,
                |top, fixture| -> Result<Option<f64>, String> {
                    if fixture["kind"] != "clamp" && fixture["kind"] != "box" {
                        return Ok(top);
                    }
                    let (_, z_max) = fixture_height(fixture, &frame)?;
                    Ok(Some(top.map_or(z_max, |top| top.max(z_max))))
                },
            )?
        {
            job.post_options.safe_z_mm = Some(
                job.post_options
                    .safe_z_mm
                    .unwrap_or(f64::NEG_INFINITY)
                    .max(clamp_top + 5.),
            );
        }

        if settings["tools"]["restrict"] == true {
            let available = cutting::default_library();
            let allowed = settings["tools"]["allowed"]
                .as_array()
                .ok_or("tools.allowed must be an array")?;
            let requested: BTreeSet<&str> = allowed
                .iter()
                .map(|value| string(value, "tools.allowed entry"))
                .collect::<Result<_, _>>()?;
            let mut seen = BTreeSet::new();
            job.tool_library.tools = available["tools"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|tool| {
                    let id = tool["id"].as_str().unwrap_or_default();
                    let alias = format!("T{}", tool["number"]);
                    let mut selected = false;
                    for key in [id, alias.as_str()] {
                        if let Some(key) = requested.get(key) {
                            seen.insert(*key);
                            selected = true;
                        }
                    }
                    selected
                })
                .cloned()
                .collect();
            if !requested.is_subset(&seen) {
                return Err("The tool selection includes a cutter outside the library.".into());
            }
            job.tool_library.only_use_these = true;
        } else {
            job.tool_library.only_use_these = false;
            job.tool_library.tools.clear();
        }

        for op in &mut job.operations {
            op.calculated = None;
            if self.is_deleted(&op.id) {
                op.enabled = false;
            }
            if let Some(edit) = self.ops.get(&op.id) {
                apply_op_edit(op, edit, settings, part)?;
            }
        }
        // A name or a saved, unsupported display parameter does not change the CAM inputs.
        // Keep authored operations, disabled suggestions, and actual native edits.
        job.operations.retain(|op| {
            !op.enabled
                || op.geometry.is_some()
                || !op.overrides.is_empty()
                || self
                    .ops
                    .get(&op.id)
                    .is_some_and(|edit| edit.ordered || edit.targets.is_some())
        });
        compat::apply_job_settings(job, settings)
    }

    pub fn reconcile(&mut self, planned: &Planned) {
        let mut engine = planned.job.clone();
        engine.post_options = self.engine.post_options.clone();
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
                    op.overrides = before.overrides.clone();
                    op.enabled = before.enabled;
                }
                op
            })
            .collect();
        self.engine = engine;
        for setup in &planned.job.setups {
            self.setup_fixtures
                .entry(setup.id.clone())
                .or_insert_with(|| "vise".into());
        }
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
                self.prepare(part)?;
                json!({})
            }
            "fixtures" => {
                self.fixtures = body.clone();
                self.prepare(part)?;
                json!({})
            }
            "add" => {
                let kind = string(&body["kind"], "kind")?;
                let setup = self.setup(string(&body["setup"], "setup")?)?.id.clone();
                let after = optional_text(body, "after")?;
                let id = Uuid::new_v4().to_string();
                let edit = OpEdit {
                    kind: Some(kind.into()),
                    targets: Some(validate_targets(body.get("targets").unwrap_or(&json!({})))?),
                    ..OpEdit::default()
                };
                let kind = native_kind(kind);
                let geometry = suggested_template(prior, &setup, kind, &edit, part);
                self.insert(
                    Operation {
                        id: id.clone(),
                        setup,
                        kind: kind.into(),
                        geometry: Some(geometry),
                        ..Operation::default()
                    },
                    edit,
                    after,
                )?;
                self.edit_op(&id, body)?;
                json!({"opId":id})
            }
            "edit" => {
                let id = op_id.ok_or("missing operation ID")?;
                self.edit_op(id, body)?;
                let index = self.operation_index(id)?;
                if body.get("targets").is_some()
                    && self.engine.operations[index].geometry.is_some()
                    && let Some(edit) = self.ops.get(id).filter(|edit| edit.duplicate_of.is_none())
                {
                    let operation = &mut self.engine.operations[index];
                    operation.geometry = Some(suggested_template(
                        prior,
                        &operation.setup,
                        &operation.kind,
                        edit,
                        part,
                    ));
                }
                json!({"opId":id})
            }
            "delete" => {
                let id = op_id.ok_or("missing operation ID")?;
                let index = self.operation_index(id)?;
                if self.engine.operations[index].geometry.is_some() {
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
                let mut edit = self.ops.get(id).cloned().unwrap_or_default();
                edit.duplicate_of = Some(id.into());
                if let Some(name) = &mut edit.name {
                    name.push_str(" copy");
                }
                op.id = Uuid::new_v4().to_string();
                op.calculated = None;
                if op.geometry.is_none() {
                    op.geometry = Some(json!({"template":id}));
                }
                let new_id = op.id.clone();
                self.insert(op, edit, Some(id))?;
                json!({"opId":new_id})
            }
            "reorder" => {
                let setup = string(&body["setup"], "setup")?;
                self.setup(setup)?;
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
            "suggest" => self.suggest(body)?,
            "setup" => {
                let side = string(&body["side"], "side")?;
                if !["top", "bottom", "front", "back", "left", "right"].contains(&side) {
                    return Err("unknown setup side".into());
                }
                if self.engine.setups.iter().any(|setup| setup.side == side) {
                    return Err(format!("{side} setup already exists"));
                }
                let fixture = optional_text(body, "fixture")?.unwrap_or("vise");
                if !["vise", "clamp", "none"].contains(&fixture) {
                    return Err("fixture must be vise, clamp or none".into());
                }
                self.engine.setups.push(Setup {
                    id: side.into(),
                    side: side.into(),
                    origin: Origin {
                        reference: Reference::Part,
                        ..Origin::default()
                    },
                    secondary_roughing: side == "bottom",
                    ..Setup::default()
                });
                self.setup_fixtures.insert(side.into(), fixture.into());
                json!({"setupId":side})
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
        let mut ops: Vec<_> = self
            .engine
            .operations
            .iter()
            .filter(|op| op.setup == setup && !self.is_deleted(&op.id))
            .collect();
        ops.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
        ops.into_iter().map(|op| op.id.clone()).collect()
    }

    fn order_ops(&mut self, order: &[&str]) {
        for (position, id) in order.iter().enumerate() {
            if let Some(op) = self.engine.operations.iter_mut().find(|op| op.id == *id) {
                op.order = Some(position as u32);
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

    fn edit_op(&mut self, id: &str, body: &Value) -> Result<(), String> {
        let index = self.operation_index(id)?;
        let op = &mut self.engine.operations[index];
        let edit = self.ops.entry(id.into()).or_default();
        if let Some(reset) = body.get("reset") {
            if reset == "all" {
                edit.params.clear();
                edit.tool_id = None;
                op.overrides.clear();
            } else {
                for key in reset.as_array().ok_or("reset must be an array or all")? {
                    let key = string(key, "reset parameter")?;
                    edit.params.remove(key);
                    if matches!(key, "toolId" | "tool") {
                        edit.tool_id = None;
                        op.overrides.remove("tool");
                    }
                    if let Some(native) = native_param(&op.kind, key) {
                        op.overrides.remove(native);
                    }
                }
            }
        }
        if let Some(params) = body.get("params") {
            for (key, value) in object(params, "params")? {
                let key: &str = key;
                if key.len() > 80 {
                    return Err("parameter key is too long".into());
                }
                edit.params
                    .insert(key.into(), value.get("value").unwrap_or(value).clone());
            }
        }
        if let Some(enabled) = body.get("enabled") {
            op.enabled = enabled.as_bool().ok_or("enabled must be boolean")?;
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
            edit.targets = Some(validate_targets(targets)?);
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
            let edited = self.ops.remove(&op.id).is_some() || !op.enabled;
            if op.geometry.is_some() {
                removed.push(op.id.clone());
                false
            } else {
                op.enabled = true;
                op.overrides.clear();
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
                settings["prefs"]["finishAllowance"].is_number()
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
                settings["tools"]["maxStickout"].is_number(),
                "tools.maxStickout",
                "Maximum permitted tool stickout",
            ),
            (
                settings["simulation"]["tolerance"]
                    .as_f64()
                    .is_some_and(|value| value != 0.02),
                "simulation.tolerance",
                "Configurable simulation tolerance",
            ),
            (
                !self.fixtures["vise"].is_null() && !compat::scoped_fixtures(),
                "fixtures.vise",
                "Vise grip depth and jaw geometry",
            ),
            (
                items(&self.fixtures)
                    .is_ok_and(|items| items.iter().any(|fixture| fixture["appliesTo"].is_array()))
                    && !compat::scoped_fixtures(),
                "fixtures",
                "Operation-specific fixture scopes",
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
        if compat::scoped_fixtures()
            && !self.fixtures["vise"].is_null()
            && !compat::vise_complete(&self.fixtures["vise"])
        {
            limitations.push(Limitation {
                text: "Enter both the vise grip depth and the jaw width.".into(),
                field: "fixtures.vise".into(),
                op: None,
            });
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
    for group in ["machine", "origin", "stock", "prefs", "tools", "simulation"] {
        object(&settings[group], group)?;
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
        ("prefs", &["maxEngagementPct", "finishAllowance"][..]),
        ("tools", &["maxStickout"][..]),
        ("simulation", &["tolerance"][..]),
    ] {
        for field in fields {
            let Some(value) = optional_number(&settings[group], field)? else {
                continue;
            };
            let zero = matches!(*field, "rpmMin" | "finishAllowance");
            if if zero { value < 0. } else { value <= 0. } {
                return Err(format!(
                    "{group}.{field} must be {}",
                    if zero { "nonnegative" } else { "positive" }
                ));
            }
            if *field == "maxEngagementPct" && value > 100. {
                return Err("prefs.maxEngagementPct must be at most 100".into());
            }
            if *field == "toolSlots" && value.fract() != 0. {
                return Err("machine.toolSlots must be an integer".into());
            }
        }
    }
    let machine = &settings["machine"];
    if let (Some(min), Some(max)) = (machine["rpmMin"].as_f64(), machine["rpmMax"].as_f64())
        && min > max
    {
        return Err("machine.rpmMin must be at most machine.rpmMax".into());
    }
    for (group, fields) in [
        ("machine", &["rigidTap"][..]),
        ("prefs", &["autoChamfer", "plasticFinish"][..]),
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
        _ => return Err("stock mode must be offset, box, cylinder or body".into()),
    })
}

fn items(fixtures: &Value) -> Result<&[Value], String> {
    fixtures["items"]
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| "fixtures.items must be an array".into())
}

fn fixture_height(
    fixture: &Value,
    frame: &chipwise_cam::plan::SetupCoordinates,
) -> Result<(f64, f64), String> {
    let z_min = optional_number(fixture, "zMin")?;
    let z_max = optional_number(fixture, "zMax")?;
    let height = optional_number(fixture, "height")?;
    match (z_min, z_max, height) {
        (Some(min), Some(max), _) if min < max => Ok((min, max)),
        (None, None, Some(height)) if height > 0. => {
            let base = frame.stock.max[2];
            Ok((base, base + height))
        }
        (None, None, None) => Ok((frame.stock.min[2], frame.stock.max[2])),
        _ => Err("fixture needs positive height or an ordered Z range".into()),
    }
}

fn native_fixtures(
    fixtures: &Value,
    frame: &chipwise_cam::plan::SetupCoordinates,
) -> Result<Vec<Fixture>, String> {
    let records = items(fixtures)?;
    if records.len() > 256 {
        return Err("at most 256 fixture items are supported".into());
    }
    if let Some(vise) = fixtures.get("vise").filter(|vise| !vise.is_null()) {
        object(vise, "vise")?;
        for field in ["gripDepth", "jawWidth"] {
            if optional_number(vise, field)?.is_some_and(|value| value <= 0.) {
                return Err(format!("vise.{field} must be positive"));
            }
        }
        if optional_text(vise, "axis")?.is_some_and(|axis| !["X", "Y"].contains(&axis)) {
            return Err("vise.axis must be X or Y".into());
        }
    }
    let model = |point: [f64; 3]| -> [f64; 3] {
        std::array::from_fn(|axis| {
            frame.origin_model[axis]
                + (0..3)
                    .map(|j| frame.rotation[j][axis] * point[j])
                    .sum::<f64>()
        })
    };
    let mut ids = BTreeSet::new();
    let mut result = Vec::new();
    for fixture in records {
        let id = string(&fixture["id"], "fixture.id")?;
        if !ids.insert(id) {
            return Err(format!("duplicate fixture ID {id:?}"));
        }
        let kind = match string(&fixture["kind"], "fixture.kind")? {
            "clamp" => FixtureKind::Clamp,
            "keepout" => FixtureKind::Keepout,
            "box" => FixtureKind::Vise,
            _ => return Err("fixture kind must be clamp, keepout or box".into()),
        };
        let [x, y] = array_numbers(&fixture["center"], "fixture.center")?;
        let [width, length] = array_numbers(&fixture["size"], "fixture.size")?;
        if width <= 0. || length <= 0. {
            return Err("fixture sizes must be positive".into());
        }
        let (base, top) = fixture_height(fixture, frame)?;
        if let Some(applies) = fixture
            .get("appliesTo")
            .filter(|applies| !applies.is_null() && *applies != "all")
        {
            let applies = applies
                .as_array()
                .ok_or("fixture.appliesTo must be all or an array of operation IDs")?;
            for op in applies {
                string(op, "fixture operation ID")?;
            }
            if applies.is_empty() {
                continue;
            }
        }
        let a = model([x - width / 2., y - length / 2., base]);
        let b = model([x + width / 2., y + length / 2., top]);
        result.push(Fixture {
            min: std::array::from_fn(|axis| a[axis].min(b[axis])),
            max: std::array::from_fn(|axis| a[axis].max(b[axis])),
            label: optional_text(fixture, "name")?.unwrap_or(id).into(),
            kind,
        });
    }
    Ok(result)
}

fn validate_targets(value: &Value) -> Result<Value, String> {
    for (key, selection) in object(value, "targets")? {
        match key.as_str() {
            "faces" | "edges" | "features" => {
                for id in selection
                    .as_array()
                    .ok_or("geometry targets must be arrays of IDs")?
                {
                    string(id, "geometry target ID")?;
                }
            }
            "filter" => {
                if !["allTopFaces", "allHoleEdges", "allOuterTopEdges"]
                    .contains(&string(selection, "targets.filter")?)
                {
                    return Err("unrecognized geometry filter".into());
                }
            }
            _ => return Err(format!("unknown target {key:?}")),
        }
    }
    Ok(value.clone())
}

fn native_kind(kind: &str) -> &str {
    match kind {
        "drill" | "peck" => "holes",
        "bore" => "counterbore",
        "threadMill" => "thread",
        "rough3d" => "roughing",
        "parallel" => "parallel_finish",
        "contour" => "outside_profile",
        "flatFinish" => "flat_finish",
        "waterline" => "waterline_finish",
        "scallop" => "scallop_finish",
        "chamfer" => "edge_chamfer",
        kind => kind,
    }
}

fn native_targets(targets: &Value, part: &Part) -> Result<Vec<String>, String> {
    let mut features = BTreeSet::new();
    for feature in targets["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        features.insert(feature.to_owned());
    }
    if let Some(faces) = targets["faces"]
        .as_array()
        .filter(|faces| !faces.is_empty())
    {
        for face in faces {
            let id = face.as_str().unwrap_or_default();
            let numeric = id.strip_prefix("face-").unwrap_or(id).parse::<u64>();
            let Ok(numeric) = numeric else {
                return Err("face selection does not identify a native feature".into());
            };
            let matching: Vec<&str> = part.analysis["features"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|feature| {
                    feature["faces"]
                        .as_array()
                        .is_some_and(|faces| faces.contains(&json!(numeric)))
                })
                .filter_map(|feature| feature["id"].as_str())
                .collect();
            if let [feature] = matching.as_slice() {
                features.insert((*feature).to_owned());
            } else {
                return Err(format!("{id} does not identify one native feature"));
            }
        }
    }
    if targets["filter"].is_string()
        || targets["edges"]
            .as_array()
            .is_some_and(|edges| !edges.is_empty())
    {
        return Err("selected edge or face filter is awaiting native engine support".into());
    }
    Ok(features.into_iter().collect())
}

fn suggested_template(
    planned: Option<&Planned>,
    setup: &str,
    kind: &str,
    edit: &OpEdit,
    part: &Part,
) -> Value {
    let features = match edit
        .targets
        .as_ref()
        .map(|targets| native_targets(targets, part))
        .transpose()
    {
        Ok(features) => features.unwrap_or_default(),
        Err(message) => return json!({"refusal":message}),
    };
    let candidates: Vec<_> = planned
        .into_iter()
        .flat_map(|prior| prior.plan["setups"].as_array().into_iter().flatten())
        .filter(|candidate| candidate["id"] == setup)
        .flat_map(|setup| setup["operations"].as_array().into_iter().flatten())
        .filter(|op| {
            op["kind"] == kind
                && op.get("refusal").is_none()
                && op["user_authored"] != true
                && features.iter().all(|id| {
                    op["features"]
                        .as_array()
                        .is_some_and(|known| known.contains(&json!(id)))
                })
        })
        .filter_map(|op| op["id"].as_str())
        .collect();
    match candidates.as_slice() {
        [id] => json!({"template":id}),
        [] => {
            json!({"refusal":"No equivalent operation on qualified geometry is available from the native engine."})
        }
        _ => json!({"refusal":"Choose feature targets from a single compatible native operation."}),
    }
}

fn apply_op_edit(
    op: &mut Operation,
    edit: &OpEdit,
    settings: &Value,
    part: &Part,
) -> Result<(), String> {
    for (key, value) in &edit.params {
        let Some(property) = native_param(&op.kind, key) else {
            continue;
        };
        if param_error(key, value, settings).is_none()
            && !awaiting_param(&op.kind, key, value, &edit.params)
        {
            let value = match (key.as_str(), value.as_str()) {
                ("strategy", Some("zigzag")) => json!("raster"),
                ("linking", Some("oneWay")) => json!("one-way"),
                _ => value.clone(),
            };
            op.overrides.insert(property.into(), value);
        }
    }
    if supports_parameter(&op.kind, "tabs") && edit.params.get("holdingTabs") == Some(&json!(true))
    {
        let tabs = json!({
            "count":edit.params.get("tabCount").cloned().unwrap_or(json!(4)),
            "width":edit.params.get("tabWidth").cloned().unwrap_or(json!(3)),
            "height":edit.params.get("tabHeight").cloned().unwrap_or(json!(1)),
            "placement":edit.params.get("tabPlacement").cloned().unwrap_or(json!("auto")),
        });
        op.overrides.insert("tabs".into(), tabs);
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
    if let Some(targets) = &edit.targets
        && !compat::select_authored_geometry(op, edit)?
    {
        let selection = match native_targets(targets, part) {
            Ok(features) => json!({"features":features}),
            Err(refusal) => json!({"refusal":refusal}),
        };
        op.overrides.insert("__workbench_targets".into(), selection);
    }
    Ok(())
}

fn awaiting_param(kind: &str, key: &str, value: &Value, all: &Map<String, Value>) -> bool {
    if value.is_null() || key == "dwell" && value.as_f64() == Some(0.) {
        return false;
    }
    if matches!(
        key,
        "holdingTabs" | "tabCount" | "tabWidth" | "tabHeight" | "tabPlacement" | "tabPositions"
    ) {
        return all.get("holdingTabs") == Some(&json!(true))
            && (!supports_parameter(kind, "tabs")
                || key == "tabPositions"
                    && value
                        .as_array()
                        .is_some_and(|positions| !positions.is_empty())
                || key == "tabPlacement" && value != "auto");
    }
    native_param(kind, key).is_none()
        || key == "strategy"
            && (value == "adaptive" && !supports_parameter(kind, "max_engagement_pct")
                || value == "rest")
}

fn supports_parameter(kind: &str, parameter: &str) -> bool {
    static CATALOG: OnceLock<Value> = OnceLock::new();
    CATALOG
        .get_or_init(chipwise_cam::operation_catalog)
        .as_array()
        .into_iter()
        .flatten()
        .any(|operation| {
            operation["id"] == kind
                && operation["editable_params"]
                    .as_array()
                    .is_some_and(|keys| keys.iter().any(|key| key == parameter))
        })
}

pub fn native_param(kind: &str, key: &str) -> Option<&'static str> {
    let parameter = match key {
        "feed" | "feed_mm_min" => "feed_mm_min",
        "rpm" | "spindle_rpm" => "spindle_rpm",
        "plunge" | "plunge_mm_min" => "plunge_mm_min",
        "stepdown" | "stepdown_mm" => "stepdown_mm",
        "stepover" | "stepover_mm" => "stepover_mm",
        "peck" | "peck_mm" => "peck_mm",
        "leaveWalls" | "radial_allowance_mm" => "radial_allowance_mm",
        "leaveFloors" | "bottom_allowance_mm" => "bottom_allowance_mm",
        "strategy" => "strategy",
        "radialPasses" | "radial_passes" => "radial_passes",
        "springPasses" | "spring_passes" => "spring_passes",
        "ra" | "surface_finish_ra" => "surface_finish_ra",
        "radialEngagementPct" | "max_engagement_pct" => "max_engagement_pct",
        "passAngle" | "pass_angle_deg" => "pass_angle_deg",
        "linking" => "linking",
        "cutDirection" | "cut_direction" => "cut_direction",
        "clearance" | "clearance_z_mm" => "clearance_z_mm",
        "pattern" => "pattern",
        "chamferWidth" | "width_mm" => "width_mm",
        "angle" | "angle_deg" => "angle_deg",
        _ => return None,
    };
    supports_parameter(kind, parameter).then_some(parameter)
}

pub fn param_error(key: &str, value: &Value, settings: &Value) -> Option<String> {
    if key == "strategy" {
        if !matches!(
            value.as_str(),
            Some("adaptive" | "offset" | "zigzag" | "raster" | "automatic" | "rest")
        ) {
            return Some("Choose a supported strategy.".into());
        }
        return None;
    }
    if key == "holdingTabs" {
        return (!value.is_boolean()).then(|| "Choose whether to leave holding tabs.".into());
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
    if key == "containment" {
        if value.is_null() {
            return None;
        }
        let bounds = ["minX", "maxX", "minY", "maxY"].map(|field| value[field].as_f64());
        return (!matches!(bounds, [Some(a), Some(b), Some(c), Some(d)] if a < b && c < d))
            .then(|| "Containment needs ordered X and Y bounds.".into());
    }
    let allows_zero = matches!(
        key,
        "peck"
            | "peck_mm"
            | "dwell"
            | "passAngle"
            | "springPasses"
            | "spring_passes"
            | "leaveWalls"
            | "leaveFloors"
            | "radial_allowance_mm"
            | "bottom_allowance_mm"
    );
    let signed = matches!(
        key,
        "clearance" | "retract" | "passAngle" | "tipOffset" | "retractR"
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
                | "stepoverPct"
                | "radialEngagementPct"
                | "radialPasses"
                | "radial_passes"
                | "stickout"
                | "lead"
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
    let machine = &settings["machine"];
    let profile = machine["profileId"]
        .as_str()
        .and_then(|id| cutting::machine_profile(id).ok());
    if matches!(key, "feed" | "feed_mm_min" | "plunge" | "plunge_mm_min")
        && machine["maxFeed"]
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
        if value.round() < min.max(1.) || value.round() > max {
            return Some(format!(
                "Enter a spindle speed between {} and {max} RPM.",
                min.max(1.)
            ));
        }
    }
    None
}
