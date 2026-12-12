//! Typed operation edits for a native job. The same draft handlers check
//! options, retarget geometry and change methods for the workbench.
use super::*;
use crate::{Document, Error, Rev};

/// Values in native units. Settings and their accepted kinds are declared in
/// [settings]. The absence of a pin is a separate [Edit::Reset].
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
#[non_exhaustive]
pub enum OptionValue {
    Number(f64),
    Flag(bool),
    Text(String),
    Point([f64; 3]),
    /// For a part-point setting, resolve the deepest point on this face
    /// in the current setup and store its part coordinates.
    Face {
        face: String,
    },
    /// A fraction along an edge. A profile start retains the edge.
    /// A part-point setting stores the corresponding part coordinates.
    Edge {
        edge: String,
        at: f64,
    },
    Start([f64; 2]),
    Positions(Vec<[f64; 2]>),
    Heights(Box<heights::Heights>),
    Height(HeightSpec),
    Boundary(BoundarySpec),
    Avoid(Vec<AvoidSpec>),
    #[serde(rename_all = "camelCase")]
    Containment {
        min_x: f64,
        min_y: f64,
        max_x: f64,
        max_y: f64,
    },
}

impl OptionValue {
    pub(super) fn read(field: &Setting, value: &Value) -> Option<Self> {
        if field.client == fields::BOUNDARY.client {
            return serde_json::from_value(value.clone())
                .ok()
                .map(Self::Boundary);
        }
        if field.client == fields::AVOID.client {
            return serde_json::from_value(value.clone()).ok().map(Self::Avoid);
        }
        if field.client == fields::HEIGHT.client {
            return serde_json::from_value(value.clone()).ok().map(Self::Height);
        }
        match field.kind {
            ValueKind::Heights => serde_json::from_value(value.clone())
                .ok()
                .map(Self::Heights),
            ValueKind::PartPoint | ValueKind::ProfileStart if value.is_object() => {
                let id = |key: &str| {
                    value[key]
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| value[key].as_u64().map(|n| n.to_string()))
                };
                if let Some(edge) = id("edge") {
                    Some(Self::Edge {
                        edge,
                        at: value["at"].as_f64()?,
                    })
                } else if let Some(face) = id("face") {
                    Some(Self::Face { face })
                } else {
                    spec::part_point(&value["point"]).map(Self::Point)
                }
            }
            ValueKind::PartPoint => spec::part_point(value).map(Self::Point),
            ValueKind::TabPositions => serde_json::from_value(value.clone())
                .ok()
                .map(Self::Positions),
            ValueKind::ProfileStart if value.is_array() => {
                serde_json::from_value(value.clone()).ok().map(Self::Start)
            }
            ValueKind::Containment => Some(Self::Containment {
                min_x: value["minX"].as_f64()?,
                min_y: value["minY"].as_f64()?,
                max_x: value["maxX"].as_f64()?,
                max_y: value["maxY"].as_f64()?,
            }),
            ValueKind::Text | ValueKind::Choice(_) | ValueKind::ProfileStart => {
                value.as_str().map(|s| Self::Text(s.into()))
            }
            ValueKind::Bool(_) => value.as_bool().map(Self::Flag),
            _ => value.as_f64().map(Self::Number),
        }
    }

    fn checked(&self, field: &Setting, settings: &Value) -> Result<Value, String> {
        let value = serde_json::to_value(self).map_err(|e| e.to_string())?;
        if Self::read(field, &value).as_ref() != Some(self) {
            return Err(format!(
                "{} needs a finite value of the declared type.",
                field.label
            ));
        }
        if let Some(message) = param_error(field.client, &value, settings) {
            return Err(format!("{}: {message}", field.label));
        }
        if let (ValueKind::Whole { .. } | ValueKind::TabCount { .. }, Self::Number(n)) =
            (field.kind, self)
        {
            if n.fract() != 0. || *n < 0. || *n >= u64::MAX as f64 {
                return Err("Expected a whole number.".into());
            }
            return Ok(json!(*n as u64));
        }
        Ok(value)
    }
}

pub(super) fn holding_tab(field: &Setting) -> bool {
    fields::HOLDING_TABS
        .iter()
        .any(|known| std::ptr::eq(*known, field))
}

/// A single atomic operation edit. Use [commands] and [owned_settings] to
/// enumerate methods and options. A failed edit leaves the revision intact.
#[non_exhaustive]
pub enum Edit<'a> {
    Add {
        setup: &'a str,
        command: CommandId,
        method: &'a str,
        targets: OperationTargets,
    },
    Method {
        operation: &'a str,
        command: CommandId,
        method: &'a str,
    },
    Set {
        operation: &'a str,
        setting: &'static Setting,
        value: OptionValue,
    },
    Reset {
        operation: &'a str,
        setting: &'static Setting,
    },
    Targets {
        operation: &'a str,
        targets: OperationTargets,
    },
    Orientation {
        operation: &'a str,
        orientation: Option<Orientation>,
    },
    Rename {
        operation: &'a str,
        name: &'a str,
    },
    Enable {
        operation: &'a str,
        enabled: bool,
    },
    Duplicate(&'a str),
    Delete(&'a str),
    Reorder {
        setup: &'a str,
        order: &'a [String],
    },
}

/// Result of one committed change. Adds and duplicates return the new ID.
#[derive(Debug)]
#[non_exhaustive]
pub struct Applied {
    pub rev: Rev,
    pub operation: Option<String>,
    pub notice: Option<String>,
}

impl Document {
    /// Validate an operation edit against the part and its method before
    /// committing it. Geometry and machine feasibility are checked at planning.
    pub fn apply(&mut self, edit: Edit<'_>) -> Result<Applied, Error> {
        let mut draft = Draft::new(&self.job().step.filename, self.part().sha256());
        draft.engine = self.job().clone();
        // A document has no host engine yet. Check authored machine limits
        // here, leaving the catalog-specific limits to the engine.
        draft.settings["machine"] = json!(draft.engine.machine_overrides);
        let (operation, notice) = draft
            .apply_operation(edit, self.part().inner())
            .map_err(Error::InvalidJob)?;
        let rev = self.edit(move |job| *job = draft.engine);
        Ok(Applied {
            rev,
            operation,
            notice,
        })
    }
}

impl Draft {
    fn apply_operation(
        &mut self,
        edit: Edit<'_>,
        part: &Part,
    ) -> Result<(Option<String>, Option<String>), String> {
        use Edit::*;
        let (action, id, body) = match edit {
            Add {
                setup,
                command,
                method,
                targets,
            } => {
                let kind = authoring::find_method(command, method)
                    .and_then(|found| found.kind)
                    .ok_or("Unknown or unavailable operation method.")?;
                (
                    "add",
                    None,
                    json!({"kind":kind,"setup":setup,"targets":targets}),
                )
            }
            Method {
                operation,
                command,
                method,
            } => {
                self.change_method(operation, &json!({"command":command,"method":method}))?;
                ("edit", Some(operation), json!({}))
            }
            Set {
                operation,
                setting,
                value,
            } => {
                self.prepare_field(operation, setting)?;
                let mut value = value.checked(setting, &self.settings)?;
                if setting.kind == ValueKind::PartPoint && value.is_object() {
                    let op = &self.engine.operations[self.operation_index(operation)?];
                    value = picked_point(&value, &op.setup, &self.engine.setups, part)?;
                }
                let body = if setting.client == fields::TOOL.client {
                    json!({(setting.client):value})
                } else {
                    json!({"params":{(setting.client):value}})
                };
                ("edit", Some(operation), body)
            }
            Reset { operation, setting } => {
                self.prepare_field(operation, setting)?;
                ("edit", Some(operation), json!({"reset":[setting.client]}))
            }
            Targets { operation, targets } => ("edit", Some(operation), json!({"targets":targets})),
            Orientation {
                operation,
                orientation,
            } => {
                let raw = json!(orientation);
                if serde_json::from_value::<Option<chipwise_cam::Orientation>>(raw.clone()).ok()
                    != Some(orientation)
                {
                    return Err("Orientation requires finite coordinates.".into());
                }
                ("edit", Some(operation), json!({"orientation":raw}))
            }
            Rename { operation, name } => ("edit", Some(operation), json!({"name":name})),
            Enable { operation, enabled } => ("edit", Some(operation), json!({"enabled":enabled})),
            Duplicate(id) => ("duplicate", Some(id), json!({})),
            Delete(id) => {
                if !is_authored(&self.engine.operations[self.operation_index(id)?]) {
                    return Err("Disable a suggested operation to keep it out of the plan.".into());
                }
                ("delete", Some(id), json!({}))
            }
            Reorder { setup, order } => ("reorder", None, json!({"setup":setup,"order":order})),
        };
        self.check_options(action, id, &body).map_err(|errors| {
            errors
                .into_iter()
                .map(|e| format!("{}: {}", e.field, e.reason))
                .collect::<Vec<_>>()
                .join(". ")
        })?;
        let result = self.edit(action, id, &body, None, part)?;
        if action == "reorder" {
            self.engine.prefs.keep_operation_order = true;
        }
        let operation = result["opId"].as_str().or(id).map(str::to_owned);
        if let Some(id) = &operation {
            if let Some(edit) = self.ops.get(id) {
                let index = self.operation_index(id)?;
                let op = &mut self.engine.operations[index];
                if let Some(name) = &edit.name {
                    op.name.clone_from(name);
                }
                apply_op_edit(op, edit, &self.settings)?;
                chipwise_cam::finish_selection::normalize_slopes(&mut op.overrides);
                if let Some(key) = body
                    .get("params")
                    .and_then(Value::as_object)
                    .and_then(|params| params.keys().next())
                {
                    let field = fields::by_client(key).ok_or("Unknown setting.")?;
                    let applied = if holding_tab(field) {
                        op.overrides.get(fields::TABS.native).is_some_and(|tabs| {
                            key == fields::TABS.client || tabs.get(field.native).is_some()
                        })
                    } else {
                        key != fields::STRATEGY.client
                            && (op.overrides.contains_key(field.native)
                                || op.overrides.contains_key(key))
                    };
                    if !applied {
                        return Err(format!("{} cannot be applied to this method.", field.label));
                    }
                }
            }
        }
        Ok((operation, result["notice"].as_str().map(str::to_owned)))
    }

    fn prepare_field(&mut self, id: &str, field: &'static Setting) -> Result<(), String> {
        let (command, method) = self
            .authored_method(id, None)
            .ok_or("Unknown operation or method.")?;
        if !owned_settings(command, method.id)
            .iter()
            .any(|known| std::ptr::eq(*known, field))
        {
            return Err(format!(
                "{} is not an option of {}.",
                field.label, method.label
            ));
        }
        // Tabs live in one native object. Seed the panel fields so an edit
        // to one dimension or a reset keeps its siblings.
        if holding_tab(field) {
            let op = &self.engine.operations[self.operation_index(id)?];
            if let Some(tabs) = op
                .overrides
                .get(fields::TABS.native)
                .filter(|t| t.is_object())
            {
                let params = &mut self.ops.entry(id.into()).or_default().params;
                params.insert(fields::TABS.client.into(), json!(true));
                for child in fields::HOLDING_TABS.iter().skip(1) {
                    if let Some(value) = tabs.get(child.native) {
                        params.insert(child.client.into(), value.clone());
                    }
                }
            } else if field.client != fields::TABS.client {
                return Err("Enable holding tabs before editing their dimensions.".into());
            }
        }
        Ok(())
    }
}
