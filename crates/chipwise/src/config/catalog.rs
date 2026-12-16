//! The catalog a host or the workbench draws its settings from: operation
//! kinds and the schema of their settings, tools, machines, materials and
//! posts, and the names shown for operations and tools.

use std::{collections::BTreeSet, sync::OnceLock};

use chipwise_cam::{
    Job, Operation, cutting,
    engine::NextRegistry,
    spec::{self, DisplayName, adaptive, settings as fields},
};
use chipwise_post::tcp;
use serde_json::{Map, Value, json};

use super::{Draft, client_param, engine_catalog};

mod geometry;

pub fn libraries() -> &'static Value {
    static LIBRARIES: OnceLock<Value> = OnceLock::new();
    LIBRARIES.get_or_init(|| {
        let catalog = cutting::catalog();
        let materials = rows(&catalog["materials"])
            .map(|material| {
                let id = material["name"].as_str().unwrap_or_default();
                let (name, group) = match id {
                    "aluminum" => ("Aluminum (6061)", "Aluminum"),
                    "aluminum_cast_high_silicon" => {
                        ("High-silicon cast aluminum", "Aluminum")
                    }
                    "a36_hot_rolled" => ("A36 hot rolled steel", "Steel"),
                    "steel_1018" => ("1018 mild steel", "Steel"),
                    "steel_4140" => ("4140 alloy steel", "Steel"),
                    "stainless_steel" => ("Austenitic stainless steel", "Stainless"),
                    "titanium" => ("Ti-6Al-4V (titanium)", "Titanium"),
                    "acetal" => ("Acetal / Delrin (POM)", "Plastics"),
                    "brass" => ("Free-machining brass", "Copper alloys"),
                    "cast_iron" => ("Gray cast iron", "Cast iron"),
                    "machinable_wax" => ("Machinable wax", "Wax"),
                    _ => (id, "Other"),
                };
                json!({"id":id, "name":name, "group":group, "recommendedCoolant":material["recommendedCoolant"],
                "description":material["description"]})
            })
            .collect::<Vec<_>>();
        let machines = rows(&catalog["machines"])
            .map(|machine| {
                let id = machine["name"].as_str().unwrap_or_default();
                let name = match id {
                    "generic-mill" => "Generic LinuxCNC mill",
                    "compact-er11-router" => "Compact ER11 router",
                    "bt30-carousel-vmc" => "BT30 carousel VMC",
                    "pm728vt" => "Precision Matthews PM-728VT",
                    "tormach_770" | "tormach-770" => "Tormach 770",
                    "generic-tcp-trunnion" => "Generic AC trunnion with TCP",
                    "xyz" => "Generic 3-axis mill",
                    "xyz-rigid-tap" => "Generic 3-axis mill with rigid tapping",
                    "xyza-table" => "Generic 4-axis mill, A rotary table",
                    "xyza-table-tcp" => "Generic 4-axis mill, A rotary table with TCP",
                    "xyzac-table-table" => "Generic 5-axis mill, AC table-table",
                    "xyzac-tight" => "Compact 5-axis mill, AC table-table",
                    "xyzbc-head-table" => "Generic 5-axis mill, BC head-table",
                    "xyzbc-head-head" => "Generic 5-axis mill, BC head-head",
                    _ => id,
                };
                let motion = cutting::machine(id).unwrap_or_default();
                let mut view = json!({"id":id, "name":name, "description":machine["description"],
                "powerKw":machine["spindle_power_kw"], "rpmMin":machine["min_rpm"],
                "rpmMax":machine["max_rpm"], "maxFeed":machine["max_feed_mm_min"],
                "rapid":motion["rapid_mm_min"],
                "travelX":motion["travel_mm"][0], "travelY":motion["travel_mm"][1],
                "travelZ":motion["travel_mm"][2],
                "toolSlots":machine["tool_changer"]["capacity"],
                "toolChangeSeconds":machine["tool_changer"]["tool_change_time_s"],
                "coolant":machine["coolant"], "rigidTap":machine["rigid_tapping"],
                "cornerBlendMm":machine["controller_blend"].as_f64()});
                let rotaries: BTreeSet<_> = rows(&machine["rotaries"])
                    .chain(machine.get("rotary"))
                    .filter_map(|axis| axis["name"].as_str())
                    .map(str::to_ascii_uppercase)
                    .collect();
                // Without TCP the post does the pivot arithmetic itself.
                if !rotaries.is_empty() {
                    view["rotaryAxes"] = json!(rotaries);
                    view["tcp"] = json!(machine["tcp"].is_object());
                }
                view
            })
            .collect::<Vec<_>>();
        let tools = tool_views(&catalog["tool_library"]["tools"]);
        let mut operation_kinds = operation_kinds();
        for choice in &mut operation_kinds {
            choice["schema"] = operation_schema(choice);
        }
        json!({"materials":materials, "machines":machines, "tools":tools, "posts":posts(),
            "operationKinds":operation_kinds})
    })
}

pub fn display_kind<'a>(op: &'a Operation, calculated: &Value) -> &'a str {
    if op.kind == spec::OpKind::Roughing
        && let Ok(planner) = adaptive::RoughingPlanner::parse(op.method.as_deref())
    {
        return planner.client_kind();
    }
    let cycles =
        spec::native_spec(op.kind.as_str()).and_then(|strategy| strategy.display.hole_cycles);
    cycles.map_or_else(
        || display_kind_id(op.kind.as_str()),
        |cycles| {
            cycles.kind(
                calculated["operation_kind"].as_str(),
                calculated["peck_mm"].as_f64(),
            )
        },
    )
}

pub fn display_kind_id(kind: &str) -> &str {
    spec::spec_for_display(kind)
        .and_then(|strategy| strategy.client_kinds.first())
        .map_or(kind, |client| client.id)
}

pub fn operation_display_name(draft: Option<&Draft>, op: &Operation, geometry: &Value) -> String {
    let edit = draft.and_then(|draft| draft.ops.get(&op.id));
    if let Some(name) = edit.and_then(|edit| edit.name.as_ref()) {
        return name.clone();
    }
    if !op.name.is_empty() {
        return op.name.clone();
    }
    let kind = edit
        .and_then(|edit| edit.kind.as_deref())
        .unwrap_or_else(|| display_kind(op, op.calculated.as_ref().unwrap_or(&Value::Null)));
    operation_name(kind, geometry)
}

pub fn operation_name(kind: &str, geometry: &Value) -> String {
    match spec::client_display(kind).name {
        DisplayName::Title => title(kind),
        DisplayName::Fixed(name) => name.into(),
        DisplayName::Diameter { name, for_geometry } => {
            let name = for_geometry
                .filter(|(kind, _)| geometry["kind"] == *kind)
                .map_or(name, |(_, name)| name);
            match geometry["diameter"].as_f64() {
                Some(dia) => format!("{name} Ø{} mm", rounded(dia, 100.)),
                None => name.into(),
            }
        }
    }
}

pub fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

pub fn rounded(number: f64, scale: f64) -> f64 {
    if number.abs() >= 1e15 {
        return number;
    }
    (number * scale).round() / scale + 0.0
}

pub fn title(value: &str) -> String {
    let mut chars = value.chars();
    chars
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .chain(chars)
        .collect()
}

pub fn tool_entry<'a>(job: &'a Job, id: &str) -> Option<&'a Value> {
    job.tool_library
        .tools
        .iter()
        .find(|tool| tool["id"] == id)
        .or_else(|| rows(&libraries()["tools"]).find(|tool| tool["id"] == id))
}

pub fn tool_views(tools: &Value) -> Vec<Value> {
    let mut tools = rows(tools)
        .map(|tool| {
            let kind = match tool["type"].as_str() {
                Some("end_mill") => "flat",
                Some("face_mill") => "face",
                Some("bull_mill") => "bullnose",
                Some("barrel_mill") => "barrel",
                Some("ball_mill") => "ball",
                Some("chamfer_mill") => "chamfer",
                Some("spot_drill") => "spot",
                Some("thread_mill") => "threadMill",
                Some(kind) => kind,
                None => "unknown",
            };
            let mut item = tool.clone();
            item["kind"] = json!(kind);
            item["description"] = json!(tool_description(tool));
            if let Ok(recipe) = cutting::CutRecipe::for_tool(tool) {
                item["recipe"] = json!(recipe);
            }
            item["fluteLength"] = tool["flute_length"].clone();
            item["cornerRadius"] = tool["corner_radius"].clone();
            item["pointAngle"] = tool["point_angle"].clone();
            item["pitch"] = tool["pitch_mm"].clone();
            item
        })
        .collect::<Vec<_>>();
    tools.sort_by_key(|tool| tool["number"].as_u64().unwrap_or(u64::MAX));
    tools
}

pub fn operation_kinds() -> Vec<Value> {
    engine_catalog()
        .iter()
        .flat_map(|native| {
            let kind = native["id"].as_str().unwrap_or_default();
            let label = native["display_name"].as_str().unwrap_or(kind);
            let clients = spec::spec_for_display(kind).map_or(&[][..], |spec| spec.client_kinds);
            let mut choices: Vec<_> = clients
                .iter()
                .filter(|client| client.choice)
                .map(|client| (client.id, client.label.unwrap_or(label), client.creates))
                .collect();
            if choices.is_empty() {
                choices.push((
                    clients.first().map_or(kind, |client| client.id),
                    label,
                    None,
                ));
            }
            let mut fields = Vec::new();
            for key in rows(&native["editable_params"]).filter_map(Value::as_str) {
                if key == fields::TABS.native {
                    fields.extend(fields::HOLDING_TABS.iter().map(|setting| setting.client));
                } else if key == fields::TOOL.native {
                    fields.push(fields::TOOL.client);
                } else {
                    fields.push(client_param(key));
                }
            }
            choices.into_iter().map(move |(id, name, creates)| {
                let mut choice =
                    json!({"id":id,"name":name,"nativeKind":kind,"editableParams":fields});
                // A preset adds another kind with its settings already chosen.
                if let Some(create) = creates {
                    let params: Map<String, Value> = create
                        .params
                        .iter()
                        .map(|(setting, value)| (setting.client.to_owned(), json!(value)))
                        .collect();
                    choice["create"] = json!({"kind":create.kind, "params":params});
                }
                for (key, engine) in [
                    ("available", "available"),
                    ("reason", "reason"),
                    ("finishStrategies", "finish_strategies"),
                    ("strategies", "strategies"),
                ] {
                    if let Some(values) = native.get(engine) {
                        choice[key] = values.clone();
                    }
                }
                if spec::picker::withdrawn(kind) {
                    choice["available"] = json!(false);
                    choice["reason"] = json!(spec::picker::WITHDRAWN_REASON);
                } else if id == adaptive::CONTINUOUS_KIND
                    && !crate::plan::registry()
                        .planner(kind)
                        .is_ok_and(|planner| planner.supports_continuous_roughing())
                {
                    choice["available"] = json!(false);
                    choice["reason"] = json!(adaptive::CONTINUOUS_UNAVAILABLE);
                } else if !NextRegistry::production().supports(kind) {
                    choice["available"] = json!(false);
                    choice["reason"] = json!("No strategy available yet.");
                }
                choice
            })
        })
        .collect()
}

pub fn operation_schema(choice: &Value) -> Value {
    let id = choice["id"].as_str().expect("operation choice id");
    let kind = choice["nativeKind"]
        .as_str()
        .expect("native operation kind");
    let strategy = spec::spec_for_display(kind).expect("operation catalog spec");
    let client = strategy.client_kinds.iter().find(|client| client.id == id);
    let inspector_fields = client
        .and_then(|client| client.inspector_fields)
        .unwrap_or(strategy.inspector_fields);
    let visible = strategy
        .inspector_common
        .iter()
        .chain(inspector_fields)
        .copied()
        .collect::<Vec<_>>();
    let hidden = strategy
        .settings
        .iter()
        .copied()
        .filter(|field| !visible.iter().any(|shown| shown.client == field.client));
    let client_overrides = client.map_or(&[][..], |client| client.overrides);
    let editable = &choice["editableParams"];
    let fields = visible
        .iter()
        .copied()
        .map(|field| (field, false))
        .chain(hidden.map(|field| (field, true)))
        .map(|(field, hidden)| {
            let mut label = field.label;
            let mut tier = field.tier;
            let mut choices = field.choices;
            let mut default = field.default;
            let mut visible = None;
            // A field outside the fixed inspector rows stays hidden unless the
            // spec names the tier the workbench renders it at.
            let mut named_tier = None;
            for (key, setting) in strategy.overrides.iter().chain(client_overrides) {
                if *key == field.client {
                    label = setting.label.unwrap_or(label);
                    tier = setting.tier.unwrap_or(tier);
                    named_tier = setting.tier.or(named_tier);
                    choices = setting.choices.unwrap_or(choices);
                    default = setting.default.or(default);
                    visible = setting.visible_when.or(visible);
                }
            }
            let (value_kind, input_type) = schema_value_kind(field.kind);
            let is_choice = input_type == "choice" || !choices.is_empty();
            let choices = is_choice.then(|| {
                if hidden {
                    return Vec::new();
                }
                choices
                    .iter()
                    .map(|choice| json!({"value":choice.value,"label":choice.label}))
                    .collect::<Vec<_>>()
            });
            let input_type = if choices.is_some() {
                "choice"
            } else if field.compound {
                "compound"
            } else if field.client == fields::TOOL.client {
                "panel"
            } else {
                input_type
            };
            // Tool selection and tabs map through dedicated edit paths. Some
            // native values are already exposed under their native key.
            let native = (field.maps
                || field.client == fields::TOOL.client
                || fields::HOLDING_TABS
                    .iter()
                    .any(|tab| tab.client == field.client)
                || (field.client == field.native
                    && strategy
                        .settings
                        .iter()
                        .any(|setting| setting.client == field.client)))
            .then_some(field.native);
            let default = match default {
                Some(spec::DefaultValue::Number(value)) => json!(value),
                Some(spec::DefaultValue::Text(value)) => json!(value),
                Some(spec::DefaultValue::Bool(value)) => json!(value),
                None => Value::Null,
            };
            let tier = match if hidden {
                named_tier.unwrap_or(spec::Tier::Hidden)
            } else {
                tier
            } {
                spec::Tier::Essential => "essential",
                spec::Tier::Standard => "standard",
                spec::Tier::Advanced => "advanced",
                spec::Tier::Panel => "panel",
                spec::Tier::Hidden => "hidden",
            };
            let display_unit = if hidden {
                unit(field.client)
            } else {
                field.unit.as_str()
            };
            let mut schema_field = json!({
                "key":field.client, "native":native, "label":label, "unit":display_unit,
                "type":input_type, "valueKind":value_kind, "choices":choices, "default":default,
                "tier":tier, "editable":rows(editable).any(|key| key == field.client),
                "family":field.family.as_str(),
            });
            if let Some(widget) = field.widget {
                schema_field["widget"] = json!(widget.as_str());
            }
            if let Some(predicate) = visible.or_else(|| strategy.visibility(field)) {
                schema_field["visibleWhen"] = schema_visibility(predicate);
            }
            schema_field
        })
        .collect::<Vec<_>>();
    let mut targets = json!(strategy.targets);
    targets["geometry"] = geometry::field(strategy.native_kind, id);
    json!({
        "toolTypes":spec::targets::tool_types(strategy.native_kind, id),
        "taps":spec::targets::taps(strategy.native_kind),
        "fields":fields,
        "capabilities":schema_capabilities(&strategy.capabilities),
        "app_supported":schema_cells(strategy.app_supported),
        "targets":targets,
        "heights":spec::heights::HeightSupport::for_client(strategy, id).describe(),
    })
}

fn schema_visibility(predicate: spec::VisibleWhen) -> Value {
    use spec::VisibleWhen;

    match predicate {
        VisibleWhen::Equals { key, value } => json!({"key":key,"equals":value}),
        VisibleWhen::In { key, values } => json!({"key":key,"in":values}),
        VisibleWhen::Truthy { key } => json!({"key":key,"truthy":true}),
        VisibleWhen::All(predicates) => {
            json!({"all":predicates.iter().copied().map(schema_visibility).collect::<Vec<_>>()})
        }
        VisibleWhen::AuthoredOr(predicate) => {
            json!({"authoredOr":schema_visibility(*predicate)})
        }
    }
}

fn schema_value_kind(kind: spec::ValueKind) -> (&'static str, &'static str) {
    use spec::ValueKind;

    match kind {
        ValueKind::Positive => ("Positive", "number"),
        ValueKind::NonNegative => ("NonNegative", "number"),
        ValueKind::Signed => ("Signed", "number"),
        ValueKind::Whole { .. } => ("Whole", "number"),
        ValueKind::Percent => ("Percent", "number"),
        ValueKind::TabCount { .. } => ("TabCount", "number"),
        ValueKind::Slope => ("Slope", "number"),
        ValueKind::Choice(_) => ("Choice", "choice"),
        ValueKind::Bool(_) => ("Bool", "bool"),
        ValueKind::Text => ("Text", "text"),
        ValueKind::Containment => ("Containment", "compound"),
        ValueKind::ProfileStart => ("ProfileStart", "compound"),
        ValueKind::TabPositions => ("TabPositions", "compound"),
        ValueKind::Heights => ("Heights", "compound"),
        ValueKind::PartPoint => ("PartPoint", "compound"),
    }
}

fn schema_capabilities(capabilities: &spec::Capabilities) -> Value {
    let library = capabilities.library.map(|library| match library {
        "RestRough" => "rest-rough".to_owned(),
        _ => library.to_ascii_lowercase(),
    });
    let supported = schema_cells(capabilities.supported);
    json!({"library":library,"supported":supported})
}

fn schema_cells(cells: &[(spec::ChartKind, spec::AxisMode, spec::Machine)]) -> Vec<Value> {
    cells
        .iter()
        .map(|(chart, axis, machine)| {
            let chart = match chart {
                spec::ChartKind::Plane => "plane",
                spec::ChartKind::Tilted => "tilted",
                spec::ChartKind::Cylinder => "cylinder",
            };
            let axis = match axis {
                spec::AxisMode::Fixed => "fixed",
                spec::AxisMode::LeadLean => "lead-lean",
                spec::AxisMode::Radial => "radial",
                spec::AxisMode::SolverOwned => "solver-owned",
            };
            let machine = match machine {
                spec::Machine::Xyz => "xyz",
                spec::Machine::XyzaTable => "xyza-table",
                spec::Machine::XyzacTableTable => "xyzac-table-table",
            };
            json!({"chart":chart,"axis":axis,"machine":machine})
        })
        .collect()
}

pub fn unit(key: &str) -> &'static str {
    fields::display_unit(key).as_str()
}

pub fn tool_description(tool: &Value) -> String {
    let id = tool["id"].as_str().unwrap_or_default();
    if let Some(description) = tool["description"]
        .as_str()
        .filter(|description| !description.trim().is_empty() && *description != id)
    {
        return description.into();
    }
    let name = tool["name"]
        .as_str()
        .filter(|name| !name.trim().is_empty() && *name != id);
    let diameter = tool["diameter"].as_f64();
    let flutes = tool["flutes"].as_u64();
    if let (Some(name), Some(diameter), Some(flutes)) = (name, diameter, flutes)
        && let Some(kind) = name.strip_prefix(&format!("{diameter} mm "))
        && kind.contains("end mill")
        && !kind.contains("flute")
    {
        return format!("{diameter} mm {flutes}-flute {kind}");
    }
    if let Some(name) = name {
        return name.into();
    }
    let kind = match tool["type"].as_str() {
        Some("end_mill") => "flat end mill",
        Some("face_mill") => "face mill",
        Some("ball_mill") => "ball end mill",
        Some("bull_mill") => "corner-radius end mill",
        Some("barrel_mill") => "barrel end mill",
        Some("chamfer_mill") => "chamfer mill",
        Some("thread_mill") => "thread mill",
        Some("spot_drill") => "spot drill",
        Some("drill") => "drill",
        Some("tap") => "tap",
        _ => "cutter",
    };
    match (diameter, flutes) {
        (Some(diameter), Some(flutes)) => format!("{diameter} mm {flutes}-flute {kind}"),
        (Some(diameter), None) => format!("{diameter} mm {kind}"),
        (None, _) => kind.into(),
    }
}

/// The posts to choose from, one per controller. A controller's post
/// without TCP is left out: posting swaps it in by itself on a machine
/// with one rotary and no TCP (`tcp::pivot_for`).
pub fn posts() -> Value {
    let registry = tcp::registry();
    let pivots: BTreeSet<&str> = registry
        .iter()
        .filter_map(|post| post.without_tcp())
        .collect();
    json!(registry
        .iter()
        .filter(|post| !pivots.contains(post.id()))
        .map(|post| {
            let id = match post.id() {
                "linuxcnc-tcp" => "linuxcnc",
                id => id,
            };
            json!({
                "id":id, "name":post.display_name(), "source":"built-in",
                "version":env!("CARGO_PKG_VERSION"), "ext":format!(".{}", post.file_extension()),
                "optionsSchema":post.options_schema(),
            })
        })
        .collect::<Vec<_>>())
}
