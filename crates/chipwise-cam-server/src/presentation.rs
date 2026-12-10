//! The workbench snapshot and reference data for the section 8 API.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::OnceLock,
};

use chipwise_cam::{
    Coolant, Job, NO_TOOLPATHS, Operation, Part, Planned, cutting,
    engine::NextRegistry,
    spec::{self, CalculatedParams, ChipLoadUnit, DisplayName, settings as fields},
};
use chipwise_toolpath::{MachineEvent, MoveKind, Span};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{
    draft::{
        Draft, client_param, engine_catalog, flat_finish_param_max, flat_finish_range_error,
        has_targets, native_param, param_error,
    },
    geometry, output,
    program::LoweredSetup,
    setup_context::SetupContext,
};

mod calculator_notes;
mod collision_clock;
mod diagnostics;
mod refusal;
mod row_trace;
pub(crate) use row_trace::RowStore;
use row_trace::{RowContext, RowInputs};
pub(crate) use diagnostics::{DiagnosticLabels, tool_description, tool_entry};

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
                "coolant":machine["coolant"], "rigidTap":machine["rigid_tapping"]});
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
        json!({"materials":materials, "machines":machines, "tools":tools, "posts":output::posts(),
            "operationKinds":operation_kinds})
    })
}

fn tool_views(tools: &Value) -> Vec<Value> {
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

pub(crate) fn operation_kinds() -> Vec<Value> {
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
                if !NextRegistry::production().supports(kind) {
                    choice["available"] = json!(false);
                    choice["reason"] = json!("No strategy available yet.");
                }
                choice
            })
        })
        .collect()
}

fn operation_schema(choice: &Value) -> Value {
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
    targets["chainKinds"] = json!(spec::targets::chain_kinds(strategy.native_kind));
    targets["chainExtensions"] = json!(spec::targets::chain_extensions(strategy.native_kind));
    targets["chainClosures"] = json!(spec::targets::chain_closures(strategy.native_kind));
    json!({
        "toolTypes":spec::targets::tool_types(strategy.native_kind),
        "taps":spec::targets::taps(strategy.native_kind),
        "fields":fields,
        "capabilities":schema_capabilities(&strategy.capabilities),
        "app_supported":schema_cells(strategy.app_supported),
        "targets":targets,
        "heights":spec::heights::HeightSupport::for_spec(strategy).describe(),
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
        ValueKind::Orientations => ("Orientations", "compound"),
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

#[allow(clippy::too_many_arguments)]
pub(crate) fn snapshot(
    id: &str,
    rev: u64,
    draft: &Draft,
    part: Option<&Part>,
    planned: Option<&Planned>,
    // The plan is of an earlier revision and its settings may differ.
    stale: bool,
    reused_plan: bool,
    motion_summary: &MotionSummary,
    verification: Option<&Value>,
    working: bool,
    error: Option<&str>,
    row_store: Option<&RowStore>,
) -> Value {
    let empty = Value::Null;
    let profile = rows(&libraries()["machines"])
        .find(|item| item["id"] == draft.settings["machine"]["profileId"])
        .unwrap_or(&empty);
    let verification = verification.filter(|value| value["rev"] == rev && value["current"] == true);
    let empty_summary = MotionSummary::default();
    let motion_summary = if planned.is_some() {
        motion_summary
    } else {
        &empty_summary
    };
    let job_seconds: f64 = draft
        .engine
        .operations
        .iter()
        .filter_map(|op| motion_summary.operations.get(&op.id))
        .map(|motion| motion.seconds())
        .sum();
    let labels = DiagnosticLabels::new(Some(draft), planned);
    let context = RowContext { settings: &draft.settings, profile, labels: &labels };
    let row_store = row_store.filter(|store| store.is_enabled());
    let context_key = row_store.map(|_| context.key());
    let mut blockers = Vec::new();
    let mut notes = Vec::new();
    let mut n = 0;
    let job = &draft.engine;
    let setups = job
        .setups
        .iter()
        .map(|setup| {
            let native = planned
                .and_then(|plan| rows(&plan.plan["setups"]).find(|value| value["id"] == setup.id))
                .unwrap_or(&empty);
            let workholding_setting = native.get("workholding").filter(|_| !stale).cloned().unwrap_or_else(|| {
                let (value, source) = job.workholding_setting(Some(setup));
                json!({"value":value,"source":source})
            });
            let workholding = workholding_setting["value"].as_str().expect("workholding mode");
            let fixture = if workholding == "clamps" { "clamp" } else { workholding };
            let mut time = 0.;
            let mut tool_change_time = 0.;
            let ops: Vec<Value> = draft
                .ordered_operations(&setup.id)
                .into_iter()
                .map(|op| {
                    n += 1;
                    let motion = motion_summary.operations.get(op.id.as_str());
                    let seconds = motion.map_or(0., OperationMotionSummary::seconds);
                    time += seconds;
                    tool_change_time += motion.map_or(0., |motion| motion.tool_change);
                    let outcome = planned.and_then(|plan| {
                        plan.operation_outcomes
                            .iter()
                            .find(|outcome| outcome["id"] == op.id)
                    });
                    // A saved operation that did not load has no plan outcome.
                    let unloaded = (outcome.is_none() && op.status.as_deref() == Some("refused"))
                        .then(|| json!({"id":op.id, "status":"refused", "reason":op.reason}));
                    let geometry = rows(&native["operations"])
                        .find(|value| value["id"] == op.id)
                        .unwrap_or(&empty);
                    let input = RowInputs::new(
                        draft,
                        op,
                        native,
                        geometry,
                        outcome.map(|outcome| &**outcome).or(unloaded.as_ref()).unwrap_or(&empty),
                        working,
                    );
                    let (mut view, row_notes) = match row_store.zip(context_key.as_ref()) {
                        Some((store, key)) => store.row(&input, &context, key),
                        None => render_row(&input, &context),
                    };
                    notes.extend(row_notes);
                    view["n"] = json!(n);
                    view["time"] = json!(seconds);
                    let planning = outcome.and_then(|outcome| {
                        if reused_plan {
                            (outcome.planning.is_some() || outcome["status"] == "planned")
                                .then_some(chipwise_cam::OperationPlanning::REUSED)
                        } else {
                            outcome.planning
                        }
                    });
                    view["planning"] = json!(planning.filter(|_| !working));
                    if stale {
                        // The edit being planned may have picked other faces.
                        view.as_object_mut().expect("operation view").remove("planFaces");
                    }
                    if let Some(motion) = motion {
                        let share = if job_seconds > 0. { rounded(100. * seconds / job_seconds, 10.) } else { 0. };
                        view["timeBreakdown"] = motion.time_breakdown(profile["toolChangeSeconds"].as_f64());
                        let playback = motion.last_move_end - motion.first_move_start.unwrap_or_default();
                        view["playbackTime"] = json!(playback);
                        // Each collision's seconds from the toolpath's start on its clock.
                        for error in view["errors"].as_array_mut().into_iter().flatten() {
                            if let Some(t) = motion.collision_time(error) {
                                error["t"] = json!(t);
                            }
                        }
                        view["timeSharePct"] = json!(share);
                        view["dominatesTime"] = json!(share >= 35.);
                    }
                    if let Some(z) = motion.and_then(|motion| motion.z_min) {
                        view["zMin"] = json!(rounded(z, 100.));
                        if view["params"]["clearance"]["value"].is_null()
                            && let Some(z) = motion.and_then(|motion| motion.rapid_z)
                        {
                            view["params"]["clearance"] = parameter(json!(rounded(z, 100.)), "calc", "mm");
                        }
                        if view["params"]["retract"]["value"].is_null()
                            && let Some(z) = view["params"]["clearance"]["value"].as_f64()
                        {
                            view["params"]["retract"] = parameter(json!(z), "calc", "mm");
                        }
                    }
                    view
                })
                .collect();
            let face = setup.axes.face();
            let label = face.map_or_else(|| setup.id.clone(), title);
            let name = if workholding == "none" {
                label
            } else {
                format!("{label} ({workholding})")
            };
            let mut view = json!({"id":setup.id, "name":name, "side":face, "axes":setup.axes, "threeAxis":setup.three_axis, "chuck":setup.chuck,
                "rotaryReversed":setup.rotary_reversed,
                "wcs":setup.work_offset,
                "fixture":fixture, "time":time, "toolChangeTime":tool_change_time, "ops":ops,
                "playbackTime":motion_summary.setup_times.get(&setup.id).copied().unwrap_or_default(),
                "workholding":workholding_setting});
            if !stale && let Some(assessment) = native.get("workholding_adequacy") {
                let mut assessment = assessment.clone();
                if let Some(summary) = assessment["summary"].as_str() {
                    assessment["summary"] = json!(labels.text(summary));
                }
                if let Some(name) = assessment["heaviestOperation"]["id"]
                    .as_str()
                    .and_then(|id| labels.operation(id))
                {
                    assessment["heaviestOperation"]["name"] = json!(name);
                }
                view["workholdingAdequacy"] = assessment;
            }
            if let Some(context) = planned.and_then(|plan| SetupContext::find(plan, &setup.id)) {
                context.add_snapshot_fields(&mut view);
            }
            if let Some(boxes) = native["fixtures"].as_array() {
                let items: Vec<_> = boxes.iter().filter(|item| item["kind"] != "vise").filter_map(|item| {
                    let lo: [f64; 3] = serde_json::from_value(item["min"].clone()).ok()?;
                    let hi: [f64; 3] = serde_json::from_value(item["max"].clone()).ok()?;
                    Some(json!({"id":item["id"], "name":item["label"], "kind":item["kind"],
                        "center":[(lo[0]+hi[0])/2., (lo[1]+hi[1])/2.],
                        "size":[hi[0]-lo[0], hi[1]-lo[1]], "zMin":lo[2], "zMax":hi[2],
                        "appliesTo":item["appliesTo"]}))
                }).collect();
                view["fixtures"] = json!({"vise":native["vise"], "items":items});
            }
            if let Some(mm) = native["fixture_clearance_mm"].as_f64() {
                view["fixtureClearance"] = json!(mm);
            }
            if let Some(values) = draft.setup_settings.get(&setup.id) {
                view["setupSettings"] = values.clone();
            }
            // Every setup has a zero: the default (stock top, front left, its
            // work offset) until it is changed. `chosen` says it was changed:
            // the setup's settings hold a zero.
            let chosen = draft
                .setup_settings
                .get(&setup.id)
                .is_some_and(|values| !values["origin"].is_null());
            // The suggestion is the zero the planner already uses, so the usual
            // answer is one click.
            let origin = &view["origin"];
            let suggested = if origin.is_object() && origin["custom"].is_null() {
                json!({"x":origin["x"], "y":origin["y"], "z":origin["z"], "ref":origin["reference"]})
            } else if let Some(custom) = origin["custom"].as_array().filter(|point| point.len() == 3) {
                // A zero placed at a model point, such as on a bar's rotary
                // centreline, stays where it is.
                json!({"custom":custom, "ref":"stock"})
            } else {
                json!({"x":"min","y":"min","z":"stockTop","ref":"stock"})
            };
            view["zero"] = json!({"set":true, "chosen":chosen, "suggested":{"origin":suggested, "wcs":setup.work_offset}});
            // The line that turns on a table rotary, set or suggested.
            if let Some(part) = part {
                let effective = planned.map_or(job, |plan| &plan.job);
                let setting = draft
                    .setup_settings
                    .get(&setup.id)
                    .map_or(&Value::Null, |values| &values["rotaryAxis"]);
                if let Some(axis) = chipwise_cam::rotary_plan::axis_view(effective, part, setting) {
                    view["rotaryAxis"] = axis;
                }
            }
            let (settable, refused) = crate::draft::settable(setup);
            view["settable"] = json!(settable);
            if !refused.is_empty() {
                view["settableReasons"] = Value::Object(refused);
            }
            if let Some(limit) = native.get("vise_lowest_side_z") {
                view["viseLowestSideZ"] = limit.clone();
            }
            if let Some(parallels) = native["parallels"].as_bool() {
                view["parallels"] = json!(parallels);
            }
            view
        })
        .collect::<Vec<_>>();

    if let Some(error) = error {
        let kind = if planned.is_some() {
            "verification"
        } else {
            "plan"
        };
        blockers.push(issue(kind, &labels.text(error), json!({})));
    }

    // A setting the planner does not apply yet is worth a look; the program
    // is posted without it.
    for limitation in draft.limitations_details() {
        let mut target = json!({"field":limitation.field});
        let text = if let Some(op) = limitation.op {
            target["op"] = json!(op);
            labels.for_operation(&op, &limitation.text)
        } else {
            labels.text(&limitation.text)
        };
        let mut note = issue("limitation", &text, target);
        note["severity"] = json!("warning");
        notes.push(note);
    }

    if !working {
        if let Some(plan) = planned {
            // The planner's blockers, weighed by the release rule: what it
            // found in the way holds the program, the rest is a warning.
            for blocker in rows(&plan.readiness["blockers"]) {
                match blocker["kind"].as_str().unwrap_or_default() {
                    // The toolpath's own view lists a refusal.
                    "refused" => {}
                    // The verification report lists it, with its toolpath.
                    "unsupported_coolant" => {}
                    // A toolpath without a strategy has no view of its own.
                    "unavailable" => {
                        let Some(id) = blocker["target"]["op"].as_str() else {
                            continue;
                        };
                        if plan
                            .job
                            .operations
                            .iter()
                            .any(|op| op.id == id && op.enabled)
                            && !draft.is_deleted(id)
                        {
                            let reason = blocker["text"].as_str().unwrap_or_default();
                            notes.push(left_out(&labels, id, reason, json!({"op":id})));
                        }
                    }
                    kind if chipwise::release::plan_blocker_holds(kind) => {
                        let mut held = blocker.clone();
                        if let Some(text) = blocker["text"].as_str() {
                            held["text"] = json!(labels.text(text));
                        }
                        blockers.push(held);
                    }
                    _ => {
                        let mut note = blocker.clone();
                        note["severity"] = json!("warning");
                        notes.push(note);
                    }
                }
            }
            merge_left_out(&labels, &mut notes);
            for view in setups.iter().flat_map(|setup| rows(&setup["ops"])) {
                let (Some(name), Some(reason)) =
                    (view["name"].as_str(), view["switchedOff"].as_str())
                else {
                    continue;
                };
                let mut note = issue(
                    "switchedOff",
                    &format!("{name}: {reason}"),
                    json!({"op":view["id"], "name":name}),
                );
                note["severity"] = json!("warning");
                notes.push(note);
            }
            // One note per tool the spindle holds below the material's speed.
            let mut limited = HashSet::new();
            for view in setups.iter().flat_map(|setup| rows(&setup["ops"])) {
                let Some(limit) = view["speedLimit"].as_str() else {
                    continue;
                };
                if view["enabled"] == false || !limited.insert(view["toolId"].to_string()) {
                    continue;
                }
                let tool = match (
                    view["toolNumber"].as_u64(),
                    view["toolDescription"].as_str(),
                ) {
                    (Some(n), Some(description)) => format!("T{n} {description}"),
                    (None, Some(description)) => description.to_owned(),
                    _ => "This tool".to_owned(),
                };
                notes.push(issue(
                    "speed_limit",
                    &format!("{tool}: {limit}"),
                    json!({"op":view["id"]}),
                ));
            }
            // A cut the vise jaws hold above the bottom of the part leaves
            // the rest of that side standing, which the toolpath's own
            // height does not say. A note, not a warning: a one-setup vise
            // job leaving the part's bottom is the ordinary case (Fusion
            // does not warn of it either).
            for setup in &setups {
                let Some(bottom) = setup["partBounds"]["min"][2].as_f64() else {
                    continue;
                };
                for view in rows(&setup["ops"]) {
                    let (Some(name), Some(deepest)) =
                        (view["name"].as_str(), view["zMin"].as_f64())
                    else {
                        continue;
                    };
                    if view["enabled"] == false
                        || !view["readouts"]["fixtureNote"]
                            .as_str()
                            .is_some_and(|note| note.starts_with("depth limited by vise"))
                        || deepest - bottom <= 1e-6
                    {
                        continue;
                    }
                    let note = issue(
                        "vise",
                        &format!(
                            "{name}: stops at Z{deepest:.1}, above the vise jaws. The lowest {:.1} mm of the part is left for another setup.",
                            deepest - bottom
                        ),
                        json!({"op":view["id"], "name":name}),
                    );
                    notes.push(note);
                }
            }
            let mut skipped_warnings = HashSet::new();
            for skipped in rows(&plan.plan["skipped"]) {
                let (Some(feature), Some(reason)) =
                    (skipped["feature"].as_str(), skipped["reason"].as_str())
                else {
                    continue;
                };
                let kind = feature
                    .split_once(':')
                    .and_then(|(family, _)| geometry::feature_kind(family))
                    .unwrap_or("feature");
                skipped_warnings.insert(format!("{feature}: {reason}"));
                let name = skipped["name"].as_str();
                if let Some(name) = name {
                    skipped_warnings.insert(format!("{name} ({feature}): {reason}"));
                }
                notes.push(issue(
                    kind,
                    &labels.text(
                        &name.map_or_else(|| reason.to_owned(), |name| format!("{name}: {reason}")),
                    ),
                    json!({"feature":feature,"name":name}),
                ));
            }
            for warning in &plan.warnings {
                if skipped_warnings.contains(warning) {
                    continue;
                }
                if let Some((id, message)) = warning.split_once(": ")
                    && let Some(op) = plan.job.operations.iter().find(|op| op.id == id)
                {
                    // A toolpath that holds the post, or is left out of the
                    // program, already has its line.
                    if !draft.is_deleted(id)
                        && op.enabled
                        && !blockers.iter().any(|issue| issue["target"]["op"] == id)
                        && !notes
                            .iter()
                            .any(|note| note["kind"] == "leftOut" && note["target"]["op"] == id)
                    {
                        let kind = if message.starts_with("depth limited by vise") {
                            "vise"
                        } else {
                            "operation"
                        };
                        notes.push(issue(
                            kind,
                            &labels.for_operation(id, message),
                            json!({"op":id}),
                        ));
                    }
                } else {
                    notes.push(issue("plan", &labels.text(warning), json!({})));
                }
            }
            notes.extend(
                rows(&plan.readiness["notes"])
                    .filter(|note| listed_plan_note(note, verification.is_some()))
                    .cloned(),
            );
        }
        if let Some(verification) = verification {
            for problem in
                rows(&verification["problems"]).filter(|problem| problem["accepted"] != true)
            {
                let kind = problem["kind"].as_str().unwrap_or("verification");
                let message = ["message", "text", "what"]
                    .into_iter()
                    .find_map(|field| problem[field].as_str().filter(|value| !value.is_empty()))
                    .unwrap_or("Review verification finding");
                let mut target = Map::new();
                if let Some(op) = problem["op"].as_str().filter(|op| !op.is_empty()) {
                    target.insert("op".into(), json!(op));
                }
                if !problem["id"].is_null() {
                    target.insert("problem".into(), problem["id"].clone());
                }
                for field in ["fixture", "wallLeftover"] {
                    if let Some(value) = problem.get(field) {
                        target.insert(field.into(), value.clone());
                        target.insert("setup".into(), problem["setup"].clone());
                    }
                }
                if let Some(fix) = problem
                    .get("fix")
                    .filter(|fix| fix["patch"]["kind"].is_string())
                {
                    target.insert("fix".into(), fix.clone());
                }
                let mut finding = issue(kind, message, Value::Object(target));
                finding["severity"] = problem["severity"].clone();
                if crate::output::blocks_post(problem) {
                    blockers.push(finding);
                } else {
                    notes.push(finding);
                }
            }
        }
    }

    let program_empty = !working && planned.is_some_and(|plan| !plan.has_toolpaths());
    if program_empty {
        blockers.insert(0, issue("noToolpaths", NO_TOOLPATHS, json!({})));
    }

    for finding in blockers.iter_mut().chain(&mut notes).filter(|finding| {
        matches!(
            finding["kind"].as_str(),
            Some("workholding_adequacy_refused" | "workholding_adequacy_warning")
        )
    }) {
        if let Some(message) = finding["text"].as_str() {
            finding["text"] = json!(labels.text(message));
        }
    }

    let size = part.map(|part| {
        std::array::from_fn::<_, 3, _>(|i| rounded(part.bbox.max[i] - part.bbox.min[i], 100.))
    });
    let bounds = part
        .zip(planned)
        .and_then(|(part, plan)| geometry::display_bounds(part, plan).ok());
    let mut settings = draft.settings.clone();
    let current = planned.filter(|_| !stale);
    let workholding = current
        .and_then(|plan| plan.plan["job_settings"].get("workholding"))
        .cloned()
        .unwrap_or_else(|| {
            let (value, source) = job.workholding_setting(None);
            json!({"value":value,"source":source})
        });
    if settings["workholding"].is_null() {
        settings["workholding"] = workholding["value"].clone();
    }
    settings["workholdingStatus"] = workholding;
    let post_options = current.map_or(&job.post_options, |plan| &plan.effective_post_options);
    settings["postPathOptions"] = json!({
        "pathMode":post_options.path_mode,
        "blendTolerance":post_options.blend_tolerance,
        "naiveCamTolerance":post_options.naive_cam_tolerance,
    });
    let coolant = current
        .and_then(|plan| plan.plan["job_settings"].get("coolant").cloned())
        .or_else(|| {
            let requested = match settings.get("coolant").filter(|value| !value.is_null()) {
                Some(value) => Coolant::deserialize(value).ok()?,
                None => Coolant::Auto,
            };
            Job::workbench_coolant_status(
                settings["material"].as_str()?,
                settings["machine"]["profileId"].as_str()?,
                settings["post"].as_str()?,
                &requested,
                job.post_options.air_via_m7,
            )
            .ok()
        });
    if let Some(coolant) = coolant {
        settings["coolantStatus"] = coolant;
    }
    // The rotary's sign of rotation, and whether anyone has stated it.
    if let Some(sign) = planned
        .and_then(|plan| plan.plan["job_settings"].get("rotarySign"))
        .filter(|sign| !sign.is_null())
    {
        settings["rotarySignStatus"] = sign.clone();
    }
    if !working && let Some(plan) = planned {
        settings["stockResult"] = plan.plan["stock_result"].clone();
    }
    let leftover_count = verification.map_or_else(
        || {
            planned
                .filter(|_| !working)
                .and_then(|plan| plan.readiness.get("leftoverCount").cloned())
                .unwrap_or(Value::Null)
        },
        |report| {
            json!(chipwise_cam::verification::leftover_count(rows(
                &report["problems"]
            )))
        },
    );
    // Before a report, the plan's own stock-left notes, counted as the
    // report counts its rows.
    let planned_left = notes
        .iter()
        .filter(|note| chipwise_cam::verification::leaves_part_unfinished(note))
        .count() as u64;
    let notes = group_notes(notes);
    let (mut switched_off, mut vise_stopped, mut features_without_cut) = (0, 0, 0);
    let mut left_out_count = 0;
    for note in &notes {
        if matches!(note["status"].as_str(), Some("pass" | "fail" | "info")) {
            continue;
        }
        let count = note["count"].as_u64().expect("grouped note count");
        let kind = note["kind"].as_str().unwrap_or_default();
        match kind {
            "switchedOff" => switched_off += count,
            "leftOut" => left_out_count += count,
            "left" => {}
            "vise" => vise_stopped += count,
            _ => {
                if names_features_without_cut(note) {
                    features_without_cut += count;
                }
            }
        }
    }
    let material_left = leftover_count.as_u64().unwrap_or(planned_left);
    let phrase = |count, one, many| format!("{count} {}", if count == 1 { one } else { many });
    let off_summary = phrase(
        switched_off,
        "operation switched off",
        "operations switched off",
    );
    let left_summary = phrase(
        material_left,
        "place with material left",
        "places with material left",
    );
    let vise_summary = phrase(
        vise_stopped,
        "operation stopped above the vise",
        "operations stopped above the vise",
    );
    let left_out_summary = phrase(
        left_out_count,
        "toolpath not in the program",
        "toolpaths not in the program",
    );
    let unfinished: Vec<_> = [
        (left_out_count, &left_out_summary),
        (switched_off, &off_summary),
        (material_left, &left_summary),
    ]
    .into_iter()
    .filter_map(|(count, text)| (count > 0).then_some(text))
    .collect();
    // Coverage that is worth knowing but does not leave the job unfinished:
    // a note, which neither makes the job incomplete nor counts as a
    // warning. A vise holding a cut above the part's bottom is the ordinary
    // one-setup job. A feature no toolpath names is not said at all: whether
    // it is cut is read from the stock the program leaves on its faces
    // (`stockLeft`), which roughing may well have cleared.
    let coverage_notes: Vec<_> = [(vise_stopped, &vise_summary)]
        .into_iter()
        .filter_map(|(count, text)| (count > 0).then_some(text))
        .collect();
    // The faces the last program leaves with stock, once the replay has
    // judged them: what the workbench outlines on the part and counts as
    // not machined. Null until then.
    let stock_left = verification.map(|report| {
        let left: Vec<_> = rows(&report["problems"])
            .filter(|problem| problem["source"] == "stockLeft" && problem["accepted"] != true)
            .collect();
        let faces: Vec<_> = left
            .iter()
            .flat_map(|problem| rows(&problem["faces"]))
            .collect();
        let count: u64 = left
            .iter()
            .map(|problem| problem["count"].as_u64().unwrap_or(1))
            .sum();
        json!({"count":count, "faces":faces})
    });
    let blocked_coverage: Vec<_> = [
        (left_out_count > 0).then(|| format!("{left_out_summary}.")),
        (switched_off > 0).then(|| format!("{off_summary}.")),
        (material_left > 0 || !leftover_count.is_null()).then(|| format!("{left_summary}.")),
    ]
    .into_iter()
    .flatten()
    .collect();
    let state = if !blockers.is_empty() {
        "blocked"
    } else if working || planned.is_none() || verification.is_none() {
        "checking"
    } else if !unfinished.is_empty() {
        "incomplete"
    } else {
        "ready"
    };
    let mut view = json!({"jobId":id, "rev":rev, "programEmpty":program_empty,
        "programMessage":program_empty.then_some(NO_TOOLPATHS),
        "file":{"name":job.step.filename, "sha256":job.step.sha256, "size":size, "bounds":bounds,
            "modelBounds":part.map(|part| part.bbox),
            "featureCount":part.map(geometry::feature_count)},
        "settings":settings, "fixtures":draft.fixtures, "setups":setups,
        "toolLibrary":draft.tool_catalog().ok().map(|library| tool_views(&library["tools"])),
        "readiness":{"state":state, "blockers":blockers, "notes":notes,
            "leftoverCount":leftover_count, "unfinished":unfinished, "coverageNotes":coverage_notes, "blockedCoverage":blocked_coverage,
            "stockLeft":stock_left,
            "coverage":{"leftOut":left_out_count, "switchedOff":switched_off, "materialLeft":material_left,
                "viseStopped":vise_stopped, "featuresWithoutCut":features_without_cut}}});
    // A Tap is offered only on a machine that taps rigidly.
    view["rigidTap"] = json!(draft.engine.rigid_tapping());
    // Turning the part is offered only on a machine that can.
    if let Some(axes) = profile.get("rotaryAxes") {
        view["rotaryAxes"] = axes.clone();
    }
    // The warnings a post goes past: the Issues list's "Worth a look", so
    // the job never reads plainly ready while one stands.
    let report = verification.map(crate::output::verification_response);
    view["readiness"]["warnings"] = json!(
        crate::api::collect_issues(&view, report.as_ref())
            .iter()
            .filter(|issue| issue["severity"] == "warn" && issue["accepted"] != true)
            .count()
    );
    view
}

/// Whether a plan note only says that no toolpath names a feature. The
/// Issues list leaves these out: the stock the program leaves on a
/// feature's faces says whether it is cut.
pub(crate) fn names_features_without_cut(note: &Value) -> bool {
    let kind = note["kind"].as_str().unwrap_or_default();
    !matches!(kind, "switchedOff" | "leftOut" | "left" | "vise")
        && !spec::leaves_edges_for_hand_work(kind)
        && rows(&note["targets"]).any(|target| {
            let feature = &target["feature"];
            feature.is_number() || feature.as_str().is_some_and(|id| !id.is_empty())
        })
}

/// The plan's own readiness notes the Issues list shows. A rubbing note is a
/// calculator message, listed only when it is a real problem: advice such as
/// that plastic spring passes may rub is not.
fn listed_plan_note(note: &Value, verified: bool) -> bool {
    match note["kind"].as_str() {
        Some("coolant_fallback" | "workholding_adequacy_warning" | "chip_evacuation") => true,
        Some("rubbing") => note["text"]
            .as_str()
            .is_some_and(calculator_notes::is_problem),
        Some("left") => !verified,
        _ => false,
    }
}

fn group_notes(notes: Vec<Value>) -> Vec<Value> {
    let mut groups = BTreeMap::<_, Vec<Value>>::new();
    for note in notes {
        let kind = note["kind"].as_str().unwrap_or("plan").to_owned();
        let region = (kind == "left")
            .then(|| note["target"]["problem"].as_u64())
            .flatten();
        let fixture = note["target"]["fixture"].as_str().map(str::to_owned);
        let wall = note["target"]["wallLeftover"].as_str().map(|name| {
            (
                note["target"]["op"].as_str().unwrap_or_default().to_owned(),
                name.to_owned(),
            )
        });
        let scope = match kind.as_str() {
            "chip_evacuation" | "leftOut" => note["target"]["op"].as_str(),
            "workholding_adequacy_warning" => note["target"]["setup"].as_str(),
            _ => None,
        }
        .map(str::to_owned);
        groups
            .entry((kind, region, fixture, wall, scope))
            .or_default()
            .push(note);
    }
    groups
        .into_iter()
        .map(|((kind, _, fixture, _, _), entries)| {
            let count = entries.len();
            let first = &entries[0];
            let first_text = first["text"].as_str().unwrap_or_default();
            let same_reason = entries.iter().all(|entry| entry["text"] == first_text);
            let text = match (kind.as_str(), count, same_reason) {
                (kind, count, true)
                    if spec::leaves_edges_for_hand_work(kind)
                        && first_text.starts_with(&format!("{kind}: no operation")) =>
                {
                    format!("{count} {kind} {} left sharp for hand deburring", if count == 1 { "target" } else { "targets" })
                }
                ("switchedOff", 1, _) => format!("1 operation switched off: {first_text}"),
                ("switchedOff", count, _) => {
                    let names = entries
                        .iter()
                        .filter_map(|entry| entry["target"]["name"].as_str())
                        .collect::<Vec<_>>();
                    format!("{count} operations switched off: {}", names.join(", "))
                }
                (_, 1, _) => first_text.to_owned(),
                ("left", _, true) if fixture.is_some() => first_text.to_owned(),
                (_, count, _) => format!("{count} {} notes", kind.replace('_', " ")),
            };
            let targets = entries
                .iter()
                .map(|entry| {
                    let mut target = entry["target"].clone();
                    if !same_reason {
                        target["text"] = entry["text"].clone();
                    }
                    target
                })
                .collect::<Vec<_>>();
            let mut note = json!({"kind":kind, "text":text, "target":first["target"], "count":count, "targets":targets,
                "severity":first["severity"],
                "detail":(same_reason && text != first_text).then_some(first_text)});
            for key in ["diagnostic", "reason", "fix"] {
                if let Some(value) = first.get(key) {
                    note[key] = value.clone();
                }
            }
            note
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
/// A tool that would hit the chuck's jaws is moved clear by sticking the
/// bar further out of them: a setup edit that adds the overlap, the setup's
/// fixture clearance and a millimetre to the chuck's stick-out, at least
/// 5 mm. A later plan asks again if that is not enough.
/// A drill whose breakthrough would hit the vise base under the stock is
/// cleared by raising the stock on parallels: a setup edit that sets the
/// vise's clearance under the stock to the raise, rounded up to 0.5 mm.
fn vise_raise(draft: &Draft, op: &Operation, diagnostic: &Value) -> Option<Value> {
    if diagnostic["code"] != "breakthrough_fixture" {
        return None;
    }
    let raise = diagnostic["raiseMm"].as_f64().filter(|raise| *raise > 0.)?;
    let setup = draft
        .engine
        .setups
        .iter()
        .find(|candidate| candidate.id == op.setup)?;
    let mut vise = match &setup.vise {
        Some(vise) => serde_json::to_value(vise).ok()?,
        None => json!({}),
    };
    let gap = (raise * 2.).ceil() / 2. + vise["underStockClearance"].as_f64().unwrap_or(0.);
    vise["underStockClearance"] = json!(gap);
    Some(json!({
        "label": format!("Raise on parallels, {gap} mm under the stock"),
        "setup": {"id": op.setup, "patch": {"vise": vise}},
    }))
}

fn chuck_clear(draft: &Draft, op: &Operation, setup: &Value, diagnostic: &Value) -> Option<Value> {
    if diagnostic["code"] != "fixture_clearance"
        || !diagnostic["fixture"]
            .as_str()
            .is_some_and(|id| id == "chuck" || id.starts_with("chuck-jaw-"))
    {
        return None;
    }
    let chuck = draft
        .engine
        .setups
        .iter()
        .find(|candidate| candidate.id == op.setup)?
        .chuck
        .clone()?;
    let needed = diagnostic["penetrationMm"].as_f64().unwrap_or(0.)
        + setup["fixture_clearance_mm"].as_f64().unwrap_or(0.)
        + 1.;
    let more = needed.ceil().max(5.);
    let mut chuck = serde_json::to_value(&chuck).ok()?;
    chuck["stickOut"] = json!(chuck["stickOut"].as_f64()? + more);
    Some(json!({
        "label": format!("Stick the bar out {more:.0} mm more"),
        "setup": {"id": op.setup, "patch": {"chuck": chuck}},
    }))
}

#[cfg(test)]
fn operation_view(
    draft: &Draft,
    profile: &Value,
    op: &Operation,
    setup: &Value,
    geometry: &Value,
    outcome: &Value,
    n: usize,
    time: f64,
    working: bool,
    labels: &DiagnosticLabels,
    notes: &mut Vec<Value>,
) -> Value {
    let input = RowInputs::new(draft, op, setup, geometry, outcome, working);
    let context = RowContext { settings: &draft.settings, profile, labels };
    let (mut row, row_notes) = render_row(&input, &context);
    notes.extend(row_notes);
    row["n"] = json!(n);
    row["time"] = json!(time);
    row
}

// All runtime inputs to the reusable base row. Read current progress, toolpath
// sequence, timing and verification in snapshot() after the row is returned.
fn render_row(input: &RowInputs<'_>, context: &RowContext<'_>) -> (Value, Vec<Value>) {
    let (op, edit, geometry, outcome) = (input.op, input.edit, input.geometry, input.outcome);
    let (settings, profile, labels) = (context.settings, context.profile, context.labels);
    let working = input.working;
    let mut left_out_notes = Vec::new();
    let empty = Value::Null;
    let calculated = op.calculated.as_ref().unwrap_or(&empty);
    let calculated_kind = calculated["operation_kind"].as_str();
    let kind = edit
        .and_then(|edit| edit.kind.as_deref())
        .unwrap_or_else(|| display_kind(op, calculated));
    let client_display = spec::client_display(kind);
    let strategy = spec::native_spec(op.kind.as_str());
    let flat_finish_stock_limits =
        strategy.is_some_and(|strategy| strategy.display.flat_finish_stock_limits);
    let name = &input.name;
    let requested = edit
        .and_then(|edit| edit.targets.clone())
        .or_else(|| saved_targets(op));
    let targets_authored = requested.as_ref().is_some_and(has_targets);
    // Whole-part roughing lists what it covers, not picks: only pockets,
    // bores and floors aim it, so offering its coverage as picks would make
    // every edit of them fail validation.
    let whole_part_roughing =
        op.kind == spec::targets::ROUGHING && geometry["roughing_region"].is_null();
    let targets = requested.unwrap_or_else(|| {
        if whole_part_roughing {
            json!({})
        } else {
            geometry_targets(geometry)
        }
    });
    let resolved_targets = (!geometry.is_null()
        && (targets.get("filter").is_some() || geometry.get("resolved_chains").is_some()))
    .then(|| geometry_targets(geometry));
    let tool_id = edit
        .and_then(|edit| edit.tool_id.as_deref())
        .or_else(|| op.overrides.get("tool").and_then(Value::as_str))
        .or_else(|| calculated["tool"].as_str());
    let tool = tool_id
        .and_then(|id| input.tool(id))
        .unwrap_or(&empty);
    let description = tool_id.map(|_| {
        if tool.is_null() {
            "Unlisted cutter".into()
        } else {
            tool_description(tool)
        }
    });
    let tool_source = if edit.and_then(|edit| edit.tool_id.as_ref()).is_some()
        || op.overrides.contains_key("tool")
    {
        "override"
    } else {
        "auto"
    };

    let mut params = calculated_params(op, input.stock, geometry, calculated, tool);
    // Tool selection already has dedicated ID, source and description fields.
    // Keeping the native tool parameter here leaks the ID into report overrides.
    params.remove("tool");
    if let Some(coolant) = settings["coolant"]
        .as_str()
        .filter(|mode| *mode != "auto")
    {
        params
            .entry("coolant")
            .or_insert_with(|| parameter(json!(coolant), "job", ""));
    }
    let reason = outcome["reason"].as_str();
    for (key, value) in edit.into_iter().flat_map(|edit| &edit.params) {
        let key = client_param(key);
        let engine_key = native_param(op.kind.as_str(), key);
        let prior = params.get(key);
        let default = prior
            .and_then(|param| {
                let field = if param["source"] == "override" {
                    "calc"
                } else {
                    "value"
                };
                param.get(field)
            })
            .or_else(|| engine_key.and_then(|key| calculated.get(key)));
        let message = param_error(key, value, settings)
            .or_else(|| {
                flat_finish_stock_limits
                    .then(|| flat_finish_range_error(key, value, Some(tool)))
                    .flatten()
            })
            .or_else(|| {
                if key != "floorZ" {
                    return None;
                }
                let floor = value.as_f64()?;
                let low = input.stock["min"][2].as_f64()?;
                let high = input.stock["max"][2].as_f64()?;
                (!(low..high).contains(&floor)).then(|| {
                    "Enter a finish depth below the stock top and at or above the stock bottom."
                        .into()
                })
            })
            .or_else(|| {
                prior
                    .filter(|param| param["valid"] == false)
                    .and_then(|param| param["message"].as_str())
                    .map(str::to_owned)
            })
            .or_else(|| {
                if outcome["status"] != "refused" {
                    return None;
                }
                let engine_key = engine_key?;
                let reason = reason?;
                reason.contains(engine_key).then(|| reason.to_string())
            });
        let mut param = prior
            .cloned()
            .unwrap_or_else(|| parameter(Value::Null, "override", unit(key)));
        param["value"] = client_param_value(key, value);
        param["source"] = json!("override");
        if let Some(default) = default {
            param["calc"] = default.clone();
        }
        if let Some(message) = message {
            param["valid"] = json!(false);
            param["message"] = json!(labels.text(&message));
            if param["suggested"].is_null()
                && let Some(default) = default
            {
                param["suggested"] = default.clone();
            }
        }
        params.insert(key.to_owned(), param);
    }

    if flat_finish_stock_limits {
        let refused_field =
            if outcome["status"] == "refused" && outcome["diagnostic"]["code"] == "finish_stock" {
                match outcome["diagnostic"]["finishStockLimit"].as_str() {
                    Some("depth") => Some("stepdown"),
                    Some("width") => Some("stepover"),
                    _ => None,
                }
            } else {
                None
            };
        // A finish planned through more stock than its limits marks the
        // setting the stock passed with a warning, not as invalid.
        let warning = &op.readouts[chipwise_cam::engine::FINISH_STOCK_WARNING];
        let warned_field = match warning["limit"].as_str() {
            Some("depth") => Some("stepdown"),
            Some("width") => Some("stepover"),
            _ => None,
        };
        for key in ["stepdown", "stepover"] {
            let param = params
                .entry(key.to_owned())
                .or_insert_with(|| parameter(Value::Null, "calc", unit(key)));
            param["min"] = json!(0);
            if let Some(max) = flat_finish_param_max(key, Some(tool)) {
                param["max"] = json!(max);
            }
            if refused_field == Some(key)
                && param["source"] == "override"
                && param["valid"] != false
                && let Some(detail) = outcome["diagnostic"]["detail"].as_str()
            {
                param["valid"] = json!(false);
                param["message"] = json!(labels.text(detail));
            }
            if warned_field == Some(key)
                && outcome["status"] != "refused"
                && let Some(detail) = warning["detail"].as_str()
            {
                param["warning"] = json!(labels.text(detail));
            }
        }
    }

    let ra_control = if calculated["surface_finish"]["stepover_mm"].is_number() {
        calculated_kind.map_or(fields::STEPOVER.client, |kind| {
            spec::client_display(kind).finish_spacing
        })
    } else {
        "feed"
    };
    if calculated["surface_finish"].is_object()
        && params
            .get(ra_control)
            .is_some_and(|param| param["source"] == "override" && param["valid"] != false)
        && let Some(ra) = params.get_mut("ra").filter(|ra| ra["value"].is_number())
    {
        ra["overriddenBy"] = json!(ra_control);
    }
    // Native-only saved restrictions may have no entry in the operation's
    // editable catalog. Keep their original values visible and resettable.
    let selection_issues = outcome["diagnostic"]["settings"]
        .as_object()
        .map(|settings| {
            settings
                .iter()
                .filter_map(|(key, msg)| Some((key.as_str(), msg.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_else(|| crate::draft::selection_issues(op, edit, None));
    for (native, reason) in &selection_issues {
        let key = client_param(native);
        let Some(value) = crate::draft::saved_selection(op, edit, native) else {
            continue;
        };
        let param = params
            .entry(key.to_owned())
            .or_insert_with(|| parameter(value.clone(), "override", unit(key)));
        param["value"] = value.clone();
        param["source"] = json!("override");
        param["valid"] = json!(false);
        param["message"] = json!(reason);
    }
    let invalid = params.values().any(|value| value["valid"] == false);
    if op.enabled && !working && selection_issues.is_empty() {
        for (field, param) in params.iter().filter(|(_, param)| param["valid"] == false) {
            let message = param["message"]
                .as_str()
                .unwrap_or("Review the operation limit");
            let mut note = left_out(labels, &op.id, message, json!({"op":op.id,"field":field}));
            if !outcome["fix"].is_null() {
                note["fix"] = outcome["fix"].clone();
            } else if !param["suggested"].is_null() {
                note["fix"] = json!({
                    "label":format!("Use calculated {field}"),
                    "patch":{"op":op.id,"params":{field:{"source":"calc"}}}
                });
            }
            left_out_notes.push(note);
        }
    }
    let status = if !op.enabled {
        "disabled"
    } else if working {
        "planning"
    } else if outcome["status"] == "unavailable" {
        "unavailable"
    } else if outcome["diagnostic"]["code"] == "invalid_selection" {
        "refused"
    } else if invalid {
        "blocked"
    } else {
        match outcome["status"].as_str() {
            Some("generated" | "planned") => "generated",
            Some("skipped") => "skipped",
            Some("manual") => "manual",
            Some("uncertain") => "uncertain",
            Some("noTool") => "noTool",
            Some("refused") if reason.is_some_and(missing_tool) => "noTool",
            Some("refused") if outcome["issue"] == "limit" => "blocked",
            Some("refused") => "refused",
            _ => "blocked",
        }
    };
    let reason = reason
        .or_else(|| (status == "blocked").then_some("This operation has no current toolpath"));
    // A skip names the edges it could not cut when it found some to cut:
    // no toolpath was made and they stay sharp. Only a skip with nothing
    // left to cut is done.
    let left_uncut = status == "skipped" && rows(&outcome["chamfer_notes"]).next().is_some();
    // A switched-on toolpath with no toolpath is a warning, not a hold: the
    // program is posted without it, and the line says so (Gardner,
    // 2026-12-09).
    if op.enabled
        && (matches!(status, "noTool" | "refused" | "uncertain" | "blocked") || left_uncut)
        && (!invalid || !selection_issues.is_empty())
    {
        let mut note = left_out(
            labels,
            &op.id,
            reason.unwrap_or("No toolpath was made"),
            json!({"op":op.id}),
        );
        note["fix"] = if outcome["fix"].is_null() {
            json!({"label":"Switch it off","patch":{"op":op.id,"enabled":false}})
        } else {
            outcome["fix"].clone()
        };
        left_out_notes.push(note);
    }
    let chip_load_unit = calculated_kind
        .and_then(spec::calculated_chip_load_unit)
        .unwrap_or(client_display.chip_load_unit);
    let heights_readout = op.readouts.get(spec::heights::KEY).cloned();
    // A heights readout alone does not replace the calculated readouts.
    let only_heights = op
        .readouts
        .as_object()
        .is_some_and(|values| values.keys().all(|key| key == spec::heights::KEY));
    let mut readouts = if invalid || op.readouts.is_null() || only_heights {
        readouts(
            profile,
            settings,
            calculated,
            tool,
            &params,
            chip_load_unit,
        )
    } else {
        let mut values = op.readouts.clone();
        for (key, scale) in [
            ("chipLoad", 10_000.),
            ("surfaceSpeed", 100.),
            ("powerPct", 10.),
        ] {
            if let Some(value) = values.get_mut(key) {
                round_quantity(value, scale);
            }
        }
        // Workholding reads the modeled load; no view shows it (#92).
        if let Some(values) = values.as_object_mut() {
            for key in ["powerKw", "peakPowerKw", "cuttingLoad", "calculationNote"] {
                values.remove(key);
            }
        }
        values
    };
    if invalid && let Some(frame) = op.readouts.get("selectionFrame") {
        readouts["selectionFrame"] = frame.clone();
    }
    if let Some(heights) = heights_readout {
        readouts[spec::heights::KEY] = heights;
    }
    if client_display.feed_from_pitch
        && params
            .get("tapMode")
            .is_none_or(|tag| tag["value"] != "threadMill")
        && let Some(rpm) = params.get("rpm").and_then(|tag| tag["value"].as_f64())
        && let Some(pitch) = params.get("pitch").and_then(|tag| tag["value"].as_f64())
    {
        let feed = json!(rpm.round() * pitch);
        for key in ["feed", "plunge"] {
            if let Some(param) = params.get_mut(key) {
                param["value"] = feed.clone();
            }
        }
    }
    readouts["chipLoadUnit"] = json!(chip_load_unit.as_str());
    for (key, param) in &mut params {
        let scale = match unit(key) {
            "mm/min"
                if client_display.feed_from_pitch && matches!(key.as_str(), "feed" | "plunge") =>
            {
                10_000.
            }
            "rpm" | "mm/min" => 1.,
            "%" => 10.,
            "mm" | "°" | "µm" => 100.,
            _ if matches!(key.as_str(), "containment" | "tabPositions") => 100.,
            _ => continue,
        };
        for field in ["value", "calc", "suggested"] {
            if let Some(value) = param.get_mut(field) {
                round_quantity(value, scale);
            }
        }
    }
    let edited = !op.enabled
        || op.orientation.is_some()
        || !op.overrides.is_empty()
        || edit.is_some_and(|edit| {
            edit.name.is_some()
                || edit.kind.is_some()
                || edit.targets.is_some()
                || edit.tool_id.is_some()
                || edit.duplicate_of.is_some()
                || !edit.params.is_empty()
        });
    // The calculator's messages are warnings only when they are a real
    // problem; how a number was worked out and general advice are not
    // shown. An over-limit selection or a failed calculation is a warning.
    let limit_note = op.readouts["calculationNote"].as_str();
    let declined = calculator_notes::declined(calculated);
    let calculation_notes = (calculated["notes"].is_array() || limit_note.is_some()).then(|| {
        let mut notes = calculated["notes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|note| declined || is_speed_limit(note) || calculator_notes::is_problem(note))
            .map(|note| labels.text(note))
            .collect::<Vec<_>>();
        if let Some(note) = limit_note.map(|note| labels.text(note))
            && !notes
                .iter()
                .any(|known| note.contains(known.trim_end_matches('.')))
        {
            notes.push(note);
        }
        notes
    });
    // A spindle too slow for the material is the machine's, not this
    // toolpath's: the job notes say it once per tool.
    let (speed_limit, calculation_notes) = split_speed_limit(calculation_notes);
    let skipped_features = rows(&outcome["skippedFeatures"])
        .map(|skipped| {
            let mut feature = skipped.clone();
            if let Some(reason) = skipped["reason"].as_str() {
                feature["reason"] = json!(labels.text(reason));
            }
            feature
        })
        .collect::<Vec<_>>();
    let regions = op
        .regions
        .iter()
        .map(|region| {
            let tool = region
                .tool
                .as_deref()
                .and_then(|id| input.tool(id));
            let region_declined = region.feed_mm_min.is_none() && region.spindle_rpm.is_none();
            json!({"id":region.id,"name":region.name,"status":region.status,
            "reason":region.reason.as_deref().map(|reason| labels.text(reason)),
            "toolId":region.tool,"toolDescription":tool.map(tool_description),
            "toolNumber":tool.and_then(|tool| tool["number"].as_u64()),
            "rpm":region.spindle_rpm,"feed":region.feed_mm_min,"plunge":region.plunge_mm_min,
            "params":client_params(&region.params),
            "calculationNotes":region.calculation_notes.iter()
                .filter(|note| region_declined || calculator_notes::is_problem(note))
                .map(|note| labels.text(note))
                .filter(|note| !is_speed_limit(note)).collect::<Vec<_>>()})
        })
        .collect::<Vec<_>>();
    let operation_tools = op
        .tool_ids
        .iter()
        .map(|id| {
            let tool = input.tool(id);
            json!({"toolId":id,"toolDescription":tool.map(tool_description),
                "toolNumber":tool.and_then(|tool| tool["number"].as_u64())})
        })
        .collect::<Vec<_>>();
    let report = spec::operation_report(kind);
    let mut view = json!({"id":op.id, "n":Value::Null, "kind":kind, "name":name, "enabled":op.enabled, "edited":edited,
        "status":status, "reason":reason.map(|reason| labels.text(reason)), "toolId":tool_id,
        "toolDescription":description, "toolNumber":tool["number"], "toolSource":tool_source, "time":Value::Null,
        "targets":targets, "targetsAuthored":targets_authored, "resolvedTargets":resolved_targets, "params":params, "readouts":readouts, "calculationNotes":calculation_notes,
        "speedLimit":speed_limit,
        "tools":operation_tools, "regions":regions, "skippedFeatures":skipped_features,
        "edgeNotes":geometry::chamfer_edge_notes(geometry, op, outcome),
        "holeCycle":report.hole_cycle, "depthIsLength":report.depth_is_length,
        "profilesContour":report.profiles_contour});
    let rest = strategy.is_some_and(spec::StrategySpec::displays_rest_contact_faces);
    if (rest || chipwise_cam::finish_selection::supports_kind(op.kind.as_str()))
        && geometry.is_object()
        && geometry.get("refusal").is_none()
    {
        // Rest target_faces are already authored contact masks. Other finish
        // templates also use target_faces for automatic display geometry.
        let faces: Vec<_> = rows(&geometry["target_faces"])
            .filter(|_| rest || geometry["selected_floor_z"].is_number())
            .filter_map(Value::as_u64)
            .map(|id| format!("face-{id}"))
            .collect();
        view["planFaces"] = json!(faces);
    }
    if op.enabled
        && !working
        && matches!(outcome["status"].as_str(), Some("refused" | "unavailable"))
    {
        view["refusal"] = refusal::refusal(outcome, kind, labels);
        if let Some(action) = &input.fixture_action {
            if let Some(actions) = view["refusal"]["actions"].as_array_mut() {
                actions.insert(0, action.clone());
            }
        }
    }
    // Collisions on a path the planner still made: the path stays, each
    // collision is one plain line with where and when it happens.
    if op.enabled && !working {
        let errors: Vec<Value> = rows(&outcome["errors"])
            .map(|error| {
                let mut error = error.clone();
                if let Some(text) = error["text"].as_str() {
                    error["text"] = json!(crate::api::round_numbers(&labels.text(text)));
                }
                error
            })
            .collect();
        if !errors.is_empty() {
            view["errors"] = json!(errors);
        }
        // A toolpath that planned but leaves stock it cannot reach, or one
        // skipped for having nothing it can cut, warns in one plain line.
        let warning = &outcome["stockLeft"];
        if let Some(text) = warning["text"].as_str() {
            view["warning"] = json!({"text":labels.text(text), "xyzPart":warning["xyzPart"]});
        } else if outcome["status"] == "skipped"
            && let Some(reason) = reason
        {
            view["warning"] = json!({"text":labels.text(reason)});
        }
    }
    if !working
        && !op.enabled
        && !edit.is_some_and(|edit| edit.enabled_edited)
        && !input.deleted
        && let Some(reason) = reason
    {
        view["switchedOff"] = json!(switched_off_reason(&labels.text(reason), name));
    }
    if let Some(orientation) = &op.orientation {
        view["orientation"] = json!(orientation);
    }
    (view, left_out_notes)
}

pub(crate) fn missing_tool(reason: &str) -> bool {
    [
        "no tool",
        "no end mill",
        "no suitable",
        "no matching tool",
        "no drill",
        "no ball mill",
        "no finishing mill",
        "not in the tool library",
        "no chamfer mill",
        "no thread mill",
        "no cutter",
    ]
    .iter()
    .any(|needle| reason.contains(needle))
}

fn calculated_params(
    op: &Operation,
    stock: &Value,
    geometry: &Value,
    calculated: &Value,
    tool: &Value,
) -> Map<String, Value> {
    let mut params = Map::new();
    let mut add = |key: &str, raw: &Value, source| {
        if !raw.is_null() {
            params.insert(key.into(), parameter(raw.clone(), source, unit(key)));
        }
    };
    for (key, native) in [
        ("rpm", "spindle_rpm"),
        ("feed", "feed_mm_min"),
        ("plunge", "plunge_mm_min"),
        ("stepover", "stepover_mm"),
        ("stepdown", "stepdown_mm"),
        ("peck", "peck_mm"),
        ("leaveWalls", "radial_allowance_mm"),
        ("leaveFloors", "bottom_allowance_mm"),
        ("radialPasses", "radial_passes"),
        ("springPasses", "spring_passes"),
        ("clearance", "clearance_z_mm"),
        ("retract", "retract_z_mm"),
        ("ra", "ra_um"),
        ("radialEngagementPct", "radial_engagement_pct"),
        ("passAngle", "pass_angle_deg"),
        ("stickout", "stickout_mm"),
    ] {
        add(key, &calculated[native], "calc");
    }
    // Until a lead-in radius is set, its row shows the cutter-sized arc the
    // toolpath leads in on.
    if let Some(radius) = chipwise_cam::engine::leads::default_lead_radius(op, tool) {
        add("leadInRadius", &json!(radius), "calc");
    }
    // The Ramp row shows the feed the planned entry ramps run at. Before a
    // plan reports one, and for toolpaths that ramp at their plunge feed
    // until a ramp feed is set, it shows the plunge feed.
    if spec::native_spec(op.kind.as_str()).is_some_and(|strategy| {
        strategy
            .settings
            .iter()
            .any(|setting| setting.client == "ramp")
    }) {
        let planned = &op.readouts[chipwise_cam::engine::ramp_feed::RAMP_FEED_READOUT];
        if planned.is_number() {
            add("ramp", planned, "calc");
        } else {
            add("ramp", &calculated["plunge_mm_min"], "calc");
        }
    }
    if calculated["stickout_mm"].is_null() {
        add("stickout", &tool["stickout"], "auto");
    }
    match spec::native_spec(op.kind.as_str()).map_or(CalculatedParams::None, |strategy| {
        strategy.display.calculated_params
    }) {
        CalculatedParams::None => {}
        CalculatedParams::Facing => {
            let effective = &calculated["fixtureParams"]["floor_z_mm"];
            let floor = effective.get("value").unwrap_or(&geometry["floor_z"]);
            if let Some(total) = subtract(&stock["max"][2], floor) {
                add(
                    "totalDepth",
                    &json!(total),
                    effective["source"].as_str().unwrap_or("calc"),
                );
            }
            if calculated["pattern"].is_null() {
                add("pattern", &json!("parallel"), "auto");
            }
            if calculated["pass_angle_deg"].is_null() {
                add("passAngle", &json!(0), "auto");
            }
            if calculated["linking"].is_null() {
                add("linking", &json!("zigzag"), "auto");
            }
        }
        CalculatedParams::Chamfer => add("chamferWidth", &geometry["width"], "auto"),
        CalculatedParams::Depth { top, bottom } => {
            if let Some(depth) = subtract(&geometry[top], &geometry[bottom]) {
                add("depth", &json!(depth), "calc");
            }
        }
        CalculatedParams::Thread => {
            add(
                "thread",
                geometry.get("designation").unwrap_or(&geometry["spec"]),
                "auto",
            );
            add("pitch", &geometry["pitch"], "auto");
            add("depth", &geometry["thread_depth_mm"], "auto");
        }
    }
    if let Some(engine_params) = op.params.as_object() {
        params.extend(client_params(engine_params));
    }
    if chipwise_cam::finish_selection::supports_kind(op.kind.as_str()) && geometry.is_object() {
        use chipwise_cam::spec::settings::{CROSSOVER_SLOPE, SLOPE_OVERLAP};
        // Steep and shallow also splits its bands at a slope it chooses.
        let bands = if op.kind == chipwise_cam::spec::targets::STEEP_SHALLOW_FINISH {
            [&CROSSOVER_SLOPE, &SLOPE_OVERLAP]
                .map(|setting| {
                    let fallback = match setting.default {
                        Some(chipwise_cam::spec::DefaultValue::Number(value)) => value,
                        _ => 0.,
                    };
                    (setting.client, setting.native, fallback)
                })
                .to_vec()
        } else {
            Vec::new()
        };
        for (key, native, fallback) in [
            ("slopeMin", "slope_from_deg", 0.),
            ("slopeMax", "slope_to_deg", 90.),
        ]
        .into_iter()
        .chain(bands)
        {
            let limit = json!(geometry[native].as_f64().unwrap_or(fallback));
            let param = params
                .entry(key.to_owned())
                .or_insert_with(|| parameter(limit.clone(), "auto", unit(key)));
            if param["source"] == "override" {
                param["calc"] = limit;
            }
        }
    }
    for (key, field) in [
        ("clearance", "clearance_z_mm"),
        ("retract", "retract_z_mm"),
        ("floorZ", "floor_z_mm"),
    ] {
        let data = &calculated["fixtureParams"][field];
        if let Some(value) = data.get("value") {
            let source = data["source"].as_str().unwrap_or("calc");
            let mut entry = parameter(value.clone(), source, unit(key));
            if let Some(note) = data.get("note") {
                entry["message"] = note.clone();
            }
            params.insert(key.into(), entry);
        }
    }
    for (key, param) in &mut params {
        if matches!(key.as_str(), "clearance" | "retract" | "floorZ")
            && !calculated["fixtureParams"].is_null()
        {
            continue;
        }
        if param["source"] != "override"
            && let Some(raw) = native_param(op.kind.as_str(), key).and_then(|key| op.overrides.get(key))
        {
            param["calc"] = param["value"].clone();
            param["value"] = client_param_value(key, raw);
            param["source"] = json!("override");
        }
    }
    params
}

fn client_params(tags: &Map<String, Value>) -> Map<String, Value> {
    let mut params = Map::new();
    for (native, tag) in tags {
        if native == fields::TOOL.native {
            continue;
        }
        if native == fields::TABS.native {
            let tabs = &tag["value"];
            let source = tag["source"].as_str().unwrap_or("auto");
            params.insert(
                fields::TABS.client.into(),
                parameter(json!(tabs.is_object()), source, ""),
            );
            for setting in fields::HOLDING_TABS.iter().skip(1) {
                if let Some(value) = tabs.get(setting.native) {
                    params.insert(
                        setting.client.into(),
                        parameter(value.clone(), source, unit(setting.client)),
                    );
                }
            }
            if tabs.get(fields::TAB_COUNT.native).is_none()
                && let Some(positions) = tabs[fields::TAB_POSITIONS.native].as_array()
            {
                let key = fields::TAB_COUNT.client;
                params.insert(
                    key.into(),
                    parameter(json!(positions.len()), "calc", unit(key)),
                );
            }
            continue;
        }
        let key = client_param(native);
        let mut tag = tag.clone();
        for field in ["value", "calc", "suggested"] {
            if let Some(value) = tag.get_mut(field) {
                *value = client_param_value(key, value);
            }
        }
        if tag.get("unit").is_none() {
            tag["unit"] = json!(unit(key));
        }
        params.insert(key.into(), tag);
    }
    params
}

fn client_param_value(key: &str, value: &Value) -> Value {
    match (key, value.as_str()) {
        ("linking", Some("one-way")) => json!("oneWay"),
        ("strategy", Some("raster")) => json!("zigzag"),
        (_, _) => value.clone(),
    }
}

fn readouts(
    profile: &Value,
    settings: &Value,
    calc: &Value,
    tool: &Value,
    params: &Map<String, Value>,
    chip_load_unit: ChipLoadUnit,
) -> Value {
    let number = |key| {
        params.get(key).and_then(|p| {
            p["valid"]
                .as_bool()
                .filter(|valid| *valid)
                .and_then(|_| p["value"].as_f64())
        })
    };
    let overridden = ["rpm", "feed", "stepdown", "stepover"]
        .into_iter()
        .any(|key| {
            params
                .get(key)
                .is_some_and(|p| p["source"] == "override" && p["value"] != p["calc"])
        });
    let rpm = number("rpm").filter(|rpm| *rpm > 0.);
    let feed = number("feed");
    let diameter = tool["diameter"].as_f64();
    let flutes = tool["flutes"].as_f64().filter(|n| *n > 0.);
    let chip_load = if overridden {
        None
    } else {
        calc["chipload_mm"].as_f64()
    }
    .or_else(|| {
        let divisor = if chip_load_unit == ChipLoadUnit::PerRev {
            1.
        } else {
            flutes?
        };
        Some(feed? / (rpm? * divisor))
    });
    let surface_speed = if overridden {
        None
    } else {
        calc["surface_speed_m_min"].as_f64()
    }
    .or_else(|| Some(diameter? * std::f64::consts::PI * rpm? / 1000.));
    let power = if overridden {
        None
    } else {
        calc["power_kw"].as_f64()
    };
    let limit = settings["machine"]["powerKw"]
        .as_f64()
        .or(profile["powerKw"].as_f64())
        .filter(|power| *power > 0.);
    let percent = power
        .zip(limit)
        .map(|(power, limit)| rounded(power / limit * 100., 10.));
    json!({"chipLoad":chip_load.map(|value| rounded(value, 10_000.)),
        "surfaceSpeed":surface_speed.map(|value| rounded(value, 100.)),
        "powerPct":percent})
}

#[derive(Default)]
pub(crate) struct MotionSummary {
    setup_times: HashMap<String, f64>,
    operations: HashMap<String, OperationMotionSummary>,
}

impl MotionSummary {
    /// An operation's machine time, including its tool change, in seconds.
    pub(crate) fn seconds(&self, operation: &str) -> Option<f64> {
        self.operations
            .get(operation)
            .map(OperationMotionSummary::seconds)
    }
}

#[derive(Default)]
struct OperationMotionSummary {
    // Only the source moves named in collision outcomes need timing records.
    collision_moves: collision_clock::CollisionClock,
    first_move_start: Option<f64>,
    last_move_end: f64,
    cutting: f64,
    rapids: f64,
    ramps: f64,
    linking: f64,
    tool_change: f64,
    tool_changes: u64,
    dwell: f64,
    z_min: Option<f64>,
    rapid_z: Option<f64>,
}

impl OperationMotionSummary {
    fn seconds(&self) -> f64 {
        self.cutting + self.rapids + self.ramps + self.linking + self.tool_change + self.dwell
    }

    fn time_breakdown(&self, tool_change_seconds: Option<f64>) -> Value {
        json!({
            "cutting": rounded(self.cutting, 100.),
            "rapids": rounded(self.rapids, 100.),
            "ramps": rounded(self.ramps, 100.),
            "linking": rounded(self.linking, 100.),
            "toolChange": (self.tool_changes == 0 || tool_change_seconds.is_some())
                .then(|| rounded(self.tool_change, 100.)),
            "dwell": rounded(self.dwell, 100.),
        })
    }
}

/// `time` (machine seconds with its tool change) and `playbackTime` of one
/// toolpath made while its plan is still being made, lowered alone in its
/// setup on `base`. Links to its neighbours come with the published plan.
pub(crate) fn built_times(
    part: &Part,
    base: &Planned,
    setup: &str,
    path: &chipwise_toolpath::Toolpath,
) -> Option<Value> {
    let planned = base.with_toolpaths(BTreeMap::from([(setup.to_owned(), vec![path.clone()])]));
    let profile = libraries()["machines"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|item| item["id"] == planned.job.machine)
        .unwrap_or(&Value::Null);
    let summary = operation_motion_summary(part, &planned, profile, None);
    let motion = summary.operations.get(&path.op.0)?;
    Some(json!({
        "time": motion.seconds(),
        "playbackTime": motion.last_move_end - motion.first_move_start.unwrap_or_default(),
    }))
}

/// With `memo`, lowering takes the answers of earlier lowerings and keeps
/// its own; the summary is the same without it.
pub(crate) fn operation_motion_summary(
    part: &Part,
    planned: &Planned,
    profile: &Value,
    memo: Option<&chipwise::replay::ReplayMemo>,
) -> MotionSummary {
    let tool_change_seconds = profile["toolChangeSeconds"].as_f64().unwrap_or(0.);
    let mut summaries = MotionSummary::default();
    for setup in &planned.programs {
        if setup.toolpaths.is_empty() {
            continue;
        }
        let (Ok(lowered), Ok(frame)) = (
            match memo {
                Some(memo) => LoweredSetup::build_remembering(part, planned, setup, None, memo),
                None => LoweredSetup::build(part, planned, setup, None),
            },
            geometry::display_frame(planned, Some(&setup.setup)),
        ) else {
            continue;
        };
        let motion = lowered.lowering.lowered;
        summaries
            .setup_times
            .insert(setup.setup.clone(), motion.total_time_s);
        if crate::program::has_collision(planned, &setup.setup) {
            for outcome in planned
                .operation_outcomes
                .iter()
                .filter(|outcome| outcome["setup"] == setup.setup)
            {
                if let Some(id) = outcome["id"].as_str() {
                    for error in outcome.collision_errors() {
                        summaries
                            .operations
                            .entry(id.to_owned())
                            .or_default()
                            .collision_moves
                            .track(error);
                    }
                }
            }
            collision_clock::record(&mut summaries, &motion, &setup.toolpaths, frame);
        }
        let mut active = None;
        for movement in motion.moves() {
            let id = &motion.ops[movement.op].0;
            let summary = summaries.operations.entry(id.clone()).or_default();
            summary.first_move_start.get_or_insert(movement.start_s);
            summary.last_move_end = movement.start_s + movement.achievable_duration_s();
            if active != Some(movement.tool) {
                active = Some(movement.tool);
                summary.tool_changes += 1;
                summary.tool_change += tool_change_seconds;
            }
            let z = |joints: chipwise_kinematics::Joints| {
                frame.work([joints[0], joints[1], joints[2]])[2]
            };
            if movement.semantic.is_cutting() {
                let low = z(movement.from).min(z(movement.to));
                summary.z_min = Some(summary.z_min.map_or(low, |previous| previous.min(low)));
            }
            match movement.semantic {
                MoveKind::Cut => {
                    summary.cutting += movement.achievable_duration_s();
                }
                MoveKind::Ramp | MoveKind::Plunge => {
                    summary.ramps += movement.achievable_duration_s();
                }
                MoveKind::Rapid => {
                    summary.rapids += movement.achievable_duration_s();
                    let high = z(movement.from).max(z(movement.to));
                    summary.rapid_z =
                        Some(summary.rapid_z.map_or(high, |previous| previous.max(high)));
                }
                MoveKind::Lead | MoveKind::Retract | MoveKind::Link => {
                    summary.linking += movement.achievable_duration_s()
                }
            }
        }
        for path in &setup.toolpaths {
            summaries
                .operations
                .entry(path.op.0.clone())
                .or_default()
                .dwell += path
                .spans
                .iter()
                .filter_map(|span| match span {
                    Span::Event(MachineEvent::Dwell { seconds }) => Some(seconds),
                    _ => None,
                })
                .sum::<f64>();
        }
    }
    summaries
}

// Imported engine jobs can carry picks without a corresponding workbench edit.
fn saved_targets(op: &Operation) -> Option<Value> {
    let saved = op.overrides.get("__workbench_targets").and_then(|value| {
        serde_json::from_value(value.get("selection").unwrap_or(value).clone()).ok()
    });
    let targets: &chipwise_cam::OperationTargets = saved.as_ref().or(op.targets.as_ref())?;
    let mut value = geometry_targets(&json!({
        "faces":targets.faces, "edge_ids":targets.edges, "features":targets.features
    }));
    if let Some(source) = &targets.chain_source {
        value["chainSource"] = json!(source);
    }
    if !targets.chains.is_empty() {
        value["chains"] = json!(targets.chains);
    }
    if let Some(closure) = &targets.open_closure {
        value["openClosure"] = json!(closure);
    }
    if let Some(filter) = &targets.filter {
        value["filter"] = json!(filter);
    }
    has_targets(&value).then_some(value)
}

fn geometry_targets(geometry: &Value) -> Value {
    let mut features = Vec::new();
    let mut faces = rows(&geometry["target_faces"])
        .chain(rows(&geometry["faces"]))
        .filter_map(Value::as_u64)
        .map(|id| format!("face-{id}"))
        .collect::<Vec<_>>();
    for id in rows(&geometry["target_features"])
        .chain(rows(&geometry["features"]))
        .filter_map(Value::as_str)
    {
        if let Ok(face) = id.parse::<u64>() {
            faces.push(format!("face-{face}"));
        } else if id.starts_with("face-") {
            faces.push(id.to_owned());
        } else {
            features.push(id);
        }
    }
    let mut edges = rows(&geometry["edge_ids"])
        .filter_map(Value::as_str)
        .map(|id| format!("edge-{id}"))
        .collect::<Vec<_>>();
    for region in rows(&geometry["regions"]) {
        let targets = geometry_targets(region);
        edges.extend(
            rows(&targets["edges"])
                .filter_map(Value::as_str)
                .map(str::to_owned),
        );
        faces.extend(
            rows(&targets["faces"])
                .filter_map(Value::as_str)
                .map(str::to_owned),
        );
    }
    faces.sort_unstable();
    faces.dedup();
    edges.sort_unstable();
    edges.dedup();
    let mut targets = json!({});
    if let Some(chains) = geometry["resolved_chains"].as_array() {
        targets["chains"] = json!(chains);
    }
    if !features.is_empty() {
        targets["features"] = json!(features);
    }
    if !faces.is_empty() {
        targets["faces"] = json!(faces);
    }
    if !edges.is_empty() {
        targets["edges"] = json!(edges);
    }
    targets
}

fn display_kind<'a>(op: &'a Operation, calculated: &Value) -> &'a str {
    let cycles = spec::native_spec(op.kind.as_str()).and_then(|strategy| strategy.display.hole_cycles);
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

pub(crate) fn display_kind_id(kind: &str) -> &str {
    spec::spec_for_display(kind)
        .and_then(|strategy| strategy.client_kinds.first())
        .map_or(kind, |client| client.id)
}

fn is_speed_limit(note: &str) -> bool {
    note.starts_with("Spindle maximum ") && note.contains(" rpm limits cutting speed to ")
        || note.starts_with("No cut fits in the spindle-limited speed range")
}

/// The spindle-speed limit out of a toolpath's calculation notes, and the rest.
fn split_speed_limit(notes: Option<Vec<String>>) -> (Option<String>, Option<Vec<String>>) {
    let Some(notes) = notes else {
        return (None, None);
    };
    let (limits, rest): (Vec<_>, Vec<_>) = notes.into_iter().partition(|note| is_speed_limit(note));
    (
        limits.into_iter().next(),
        (!rest.is_empty()).then_some(rest),
    )
}

pub(crate) fn operation_display_name(
    draft: Option<&Draft>,
    op: &Operation,
    geometry: &Value,
) -> String {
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

pub(crate) fn operation_name(kind: &str, geometry: &Value) -> String {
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

/// The cause without the operation name and planning stages that precede it.
fn switched_off_reason(reason: &str, name: &str) -> String {
    if reason.starts_with("no strategy available yet for ") {
        return "No strategy available yet.".into();
    }
    let mut text = reason;
    while let Some((_, rest)) = text
        .strip_prefix(name)
        .and_then(|rest| rest.strip_prefix(" (")?.split_once(')'))
    {
        let Some(cause) = rest
            .strip_prefix(": ")
            .or_else(|| rest.strip_prefix(" — "))
            .or_else(|| {
                rest.strip_prefix(" at [")?
                    .split_once(" — ")
                    .map(|(_, cause)| cause)
            })
        else {
            break;
        };
        text = cause;
    }
    text.to_owned()
}

/// A switched-on toolpath that is not in the program, as a warning whose
/// line says so: "<name> is not in the program: <why>". `reason` keeps the
/// planner's words for the Issues list.
fn left_out(labels: &DiagnosticLabels, op: &str, reason: &str, target: Value) -> Value {
    let reason = labels.text(reason);
    let mut note = issue("leftOut", &left_out_line(labels, op, &reason), target);
    note["severity"] = json!("warning");
    note["reason"] = json!(reason);
    note
}

fn left_out_line(labels: &DiagnosticLabels, op: &str, reason: &str) -> String {
    let line = labels.for_operation(op, reason);
    match labels.operation(op) {
        Some(name) => {
            let why = line.strip_prefix(&format!("{name}: ")).unwrap_or(&line);
            format!("{name} is not in the program: {why}")
        }
        None => format!("Not in the program: {line}"),
    }
}

/// A toolpath left out of the program is one warning: its later notes are
/// removed and the reasons they add are joined to the first.
fn merge_left_out(labels: &DiagnosticLabels, notes: &mut Vec<Value>) {
    let mut index = 0;
    while index < notes.len() {
        let Some(op) = notes[index]["target"]["op"]
            .as_str()
            .filter(|_| notes[index]["kind"] == "leftOut")
            .map(str::to_owned)
        else {
            index += 1;
            continue;
        };
        let later: Vec<_> = notes
            .extract_if(index + 1.., |note| {
                note["kind"] == "leftOut" && note["target"]["op"] == op.as_str()
            })
            .collect();
        let first = &mut notes[index];
        let mut reason = first["reason"].as_str().unwrap_or_default().to_owned();
        for note in later {
            if let Some(more) = note["reason"].as_str()
                && !reason.contains(more)
            {
                reason = format!("{reason} {more}");
            }
            if first["fix"].is_null() {
                first["fix"] = note["fix"].clone();
            }
        }
        first["text"] = json!(left_out_line(labels, &op, &reason));
        first["reason"] = json!(reason);
        index += 1;
    }
}

fn issue(kind: &str, text: &str, target: Value) -> Value {
    json!({"kind":kind, "text":text, "target":target})
}

fn parameter(value: Value, source: &str, unit: &str) -> Value {
    json!({"value":value, "source":source, "valid":true, "unit":unit})
}

pub(crate) fn unit(key: &str) -> &'static str {
    fields::display_unit(key).as_str()
}

/// What the published operation will say of a toolpath made, or refused,
/// while the plan is still being made: `refused` and its `refusal`, and the
/// `errors` on a path the planner still made (for a refusal, its title).
pub(crate) fn built_result(draft: &Draft, kind: &str, outcome: &Value) -> Value {
    let labels = DiagnosticLabels::new(Some(draft), None);
    if outcome["status"] == "refused" {
        let refusal = refusal::refusal(outcome, kind, &labels);
        let text = refusal["title"]
            .as_str()
            .or(outcome["reason"].as_str())
            .map(|text| labels.text(text));
        return json!({"refused":true, "refusal":refusal, "errors":[{"text":text}]});
    }
    let errors: Vec<Value> = rows(&outcome["errors"])
        .map(|error| {
            let mut error = error.clone();
            if let Some(text) = error["text"].as_str() {
                error["text"] = json!(crate::api::round_numbers(&labels.text(text)));
            }
            error
        })
        .collect();
    if errors.is_empty() {
        json!({})
    } else {
        json!({"errors":errors})
    }
}

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

pub(crate) fn rounded(number: f64, scale: f64) -> f64 {
    if number.abs() >= 1e15 {
        return number;
    }
    (number * scale).round() / scale + 0.0
}

fn round_quantity(value: &mut Value, scale: f64) {
    match value {
        Value::Array(values) => values
            .iter_mut()
            .for_each(|value| round_quantity(value, scale)),
        Value::Object(values) => values
            .values_mut()
            .for_each(|value| round_quantity(value, scale)),
        Value::Number(_) => {
            let number = value.as_f64().expect("JSON number");
            let display = rounded(number, scale);
            if scale == 1. && number.abs() < 1e15 {
                *value = json!(display as i64);
            } else if display != number {
                *value = json!(display);
            }
        }
        _ => {}
    }
}

fn subtract(high: &Value, low: &Value) -> Option<f64> {
    Some(high.as_f64()? - low.as_f64()?)
}

fn title(value: &str) -> String {
    let mut chars = value.chars();
    chars
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .chain(chars)
        .collect()
}

pub fn changed(before: &Value, after: &Value) -> Value {
    fn time(snapshot: &Value) -> f64 {
        rows(&snapshot["setups"])
            .filter_map(|setup| setup["time"].as_f64())
            .sum()
    }
    let old: BTreeMap<&str, &Value> = rows(&before["setups"])
        .flat_map(|setup| rows(&setup["ops"]))
        .filter_map(|op| Some((op["id"].as_str()?, op)))
        .collect();
    let mut recalculated = 0;
    let mut no_tool = Vec::new();
    for op in rows(&after["setups"])
        .flat_map(|setup| rows(&setup["ops"]))
        .filter(|op| op["enabled"] != false)
    {
        let Some(id) = op["id"].as_str() else {
            continue;
        };
        if op["status"] == "noTool" {
            no_tool.push(id);
        }
        if old.get(id).is_none_or(|previous| {
            ["params", "readouts", "status", "time", "toolId", "zMin"]
                .iter()
                .any(|key| previous[*key] != op[*key])
        }) {
            recalculated += 1;
        }
    }
    json!({"opsRecalculated":recalculated, "opsNoTool":no_tool,
        "cycleTime":{"before":time(before), "after":time(after)}})
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_cam::spec::OpKind;

    #[test]
    fn switched_off_reasons_drop_the_operation_and_stages() {
        for (reason, expected) in [
            (
                "Face stock (Plan): Face stock (Clearance) at [1, 2, 3] mm — A chord hit.",
                "A chord hit.",
            ),
            (
                "Face stock (Pattern) — No pass reaches material.",
                "No pass reaches material.",
            ),
            (
                "no strategy available yet for test_unknown_operation",
                "No strategy available yet.",
            ),
            (
                "No rest cuts in the selected region.",
                "No rest cuts in the selected region.",
            ),
            ("Face stock (Plan) stopped", "Face stock (Plan) stopped"),
        ] {
            assert_eq!(switched_off_reason(reason, "Face stock"), expected);
        }
    }

    #[test]
    fn every_library_machine_and_picker_kind_has_a_label_once() {
        for machine in rows(&libraries()["machines"]) {
            assert_ne!(machine["name"], machine["id"], "{machine}");
        }
        let mut seen = BTreeSet::new();
        for kind in rows(&libraries()["operationKinds"]) {
            assert!(seen.insert(kind["id"].as_str().unwrap()), "{}", kind["id"]);
            assert_ne!(kind["name"], kind["id"], "{}", kind["id"]);
        }
    }

    #[test]
    fn a_spindle_speed_limit_leaves_the_toolpath_notes() {
        let limit = "Spindle maximum 10350 rpm limits cutting speed to 81.3 m/min, below the profile minimum of 400.1 m/min.";
        let reach = "Stickout 12 mm cannot reach the floor.";
        assert_eq!(
            split_speed_limit(Some(vec![limit.into(), reach.into()])),
            (Some(limit.into()), Some(vec![reach.into()]))
        );
        assert_eq!(
            split_speed_limit(Some(vec![limit.into()])),
            (Some(limit.into()), None)
        );
        assert_eq!(split_speed_limit(None), (None, None));
    }

    /// Advice and how a number was worked out are not warnings: of a
    /// calculation's messages a toolpath shows only the real problems on the
    /// allowlist, and every message of a calculation that gave no feeds.
    #[test]
    fn a_toolpath_shows_only_the_calculators_real_problems() {
        let advice = [
            "Aluminum chips can weld to the edge or be cut again. Use air blast to clear chips or mist for added lubrication.",
            "The bore feed accounts for its smallest tool-center orbit (5.000 mm diameter).",
            "Calculator limits: feed, power, torque",
            "Roughing feed models full-width engagement when the first pass opens material.",
            cutting_spring_pass_note(),
        ];
        let deflects = "The tool deflects about 0.040 mm, 2.0x its 0.020 mm limit. Leave at least that much stock for finishing, and reduce stepdown or engagement if the tool chatters.";
        let rubs = "Actual maximum chip thickness 0.0084 mm is below the chipload range minimum 0.0748 mm at this stepover; the cutter may rub. Enable radial chip thinning, increase stepover, or confirm CAM corrects the feed.";
        let limit = "Spindle maximum 10350 rpm limits cutting speed to 81.3 m/min, below the profile minimum of 400.1 m/min.";
        let notes: Vec<_> = advice
            .iter()
            .copied()
            .chain([deflects, rubs, limit])
            .collect();
        let region = |feed: Option<f64>| -> chipwise_cam::OperationRegion {
            serde_json::from_value(json!({"id":"r","name":"R","status":"planned",
                "feed_mm_min":feed, "calculation_notes":notes, "params":{}}))
            .unwrap()
        };
        let view = |calculated: Value, readouts: Value| {
            let draft = Draft::new("part.step", "");
            let op = Operation {
                calculated: Some(calculated),
                readouts,
                regions: vec![region(Some(900.)), region(None)],
                ..Operation::new(OpKind::Roughing)
            };
            operation_view(
                &draft,
                &Value::Null,
                &op,
                &Value::Null,
                &Value::Null,
                &json!({"status":"generated"}),
                1,
                0.,
                false,
                &DiagnosticLabels::new(Some(&draft), None),
                &mut Vec::new(),
            )
        };
        let shown = view(
            json!({"spindle_rpm":10350., "feed_mm_min":900., "notes":notes}),
            json!({"calculationNote":"The selected engagement or feed exceeds the modeled cutting limits."}),
        );
        assert_eq!(
            shown["calculationNotes"],
            json!([
                deflects,
                rubs,
                "The selected engagement or feed exceeds the modeled cutting limits."
            ])
        );
        assert_eq!(shown["speedLimit"], limit);
        assert_eq!(
            shown["regions"][0]["calculationNotes"],
            json!([deflects, rubs])
        );
        // A calculation that gave no feeds says why in its messages.
        assert_eq!(
            shown["regions"][1]["calculationNotes"],
            json!(notes[..notes.len() - 1])
        );
        let failed = view(
            json!({"notes":["Stickout 12 mm cannot reach the floor."]}),
            json!({}),
        );
        assert_eq!(
            failed["calculationNotes"],
            json!(["Stickout 12 mm cannot reach the floor."])
        );
    }

    fn cutting_spring_pass_note() -> &'static str {
        "Spring passes retrace the finished surface at 0.0000 mm nominal chip thickness and may rub or heat the plastic."
    }

    /// Of the plan's rubbing notes the Issues list keeps the cutter that rubs
    /// at the feed it was given, not the advice that spring passes may.
    #[test]
    fn issues_list_rubbing_only_when_the_cutter_rubs() {
        let note = |kind: &str, text: &str| json!({"kind":kind, "severity":"warning", "text":text});
        let rubs = "Actual maximum chip thickness 0.0084 mm is below the chipload range minimum 0.0748 mm at this stepover; the cutter may rub.";
        assert!(listed_plan_note(&note("rubbing", rubs), true));
        assert!(!listed_plan_note(
            &note("rubbing", cutting_spring_pass_note()),
            true
        ));
        assert!(listed_plan_note(&note("left", "Stock left"), false));
        assert!(!listed_plan_note(&note("left", "Stock left"), true));
        assert!(!listed_plan_note(&note("limit", "Stops short"), false));
    }

    #[test]
    fn rotary_machine_picker_exposes_joint_addresses() {
        let machine = |id| {
            rows(&libraries()["machines"])
                .find(|profile| profile["id"] == id)
                .unwrap()
        };
        assert_eq!(machine("xyza-table")["rotaryAxes"], json!(["A"]));
        assert_eq!(
            machine("xyzac-table-table")["rotaryAxes"],
            json!(["A", "C"])
        );
        assert!(machine("generic-mill").get("rotaryAxes").is_none());
        // A 4th axis without TCP still turns; its post uses pivot math.
        assert_eq!(machine("pm728vt")["rotaryAxes"], json!(["A"]));
        assert_eq!(machine("pm728vt")["tcp"], json!(false));
        assert_eq!(machine("xyza-table")["tcp"], json!(true));
    }

    #[test]
    fn saved_face_selection_survives_a_target_resolution_failure() {
        let draft = Draft::new("part.step", "");
        let op = Operation {
            targets: Some(chipwise_cam::OperationTargets {
                faces: vec![99],
                ..Default::default()
            }),
            ..Operation::new(OpKind::ParallelFinish)
        };
        let view = operation_view(
            &draft,
            &Value::Null,
            &op,
            &Value::Null,
            &json!({"refusal":"face 99 is outside this part"}),
            &json!({"status":"refused"}),
            1,
            0.,
            false,
            &DiagnosticLabels::new(Some(&draft), None),
            &mut Vec::new(),
        );
        assert_eq!(view["targetsAuthored"], true);
        assert_eq!(view["targets"], json!({"faces":["face-99"]}));
        assert!(view.get("planFaces").is_none());
    }

    /// The cube's first toolpath of a setup, timed alone on the outline,
    /// takes as long as it does in the published plan.
    #[test]
    fn a_built_toolpath_is_timed_as_in_the_published_plan() {
        let part = chipwise_cam::analyse_step(include_bytes!(
            "../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let planned = chipwise_cam::Planner::default()
            .plan_preview_with_registry(
                &part,
                chipwise_cam::Planner::default()
                    .with_suggested_setups(&part, chipwise_cam::Job::default())
                    .unwrap(),
                crate::sessions::application_registry(),
            )
            .unwrap();
        let program = planned
            .programs
            .iter()
            .find(|program| !program.toolpaths.is_empty())
            .unwrap();
        let first = &program.toolpaths[0];
        let profile = libraries()["machines"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|item| item["id"] == planned.job.machine)
            .unwrap_or(&Value::Null);
        let whole = operation_motion_summary(&part, &planned, profile, None);
        let expected = whole.operations.get(&first.op.0).unwrap();
        let built = built_times(&part, &planned, &program.setup, first).unwrap();
        assert!(
            (built["time"].as_f64().unwrap() - expected.seconds()).abs() < 1e-6,
            "{built}"
        );
        let playback = expected.last_move_end - expected.first_move_start.unwrap_or_default();
        assert!(
            (built["playbackTime"].as_f64().unwrap() - playback).abs() < 1e-6,
            "{built}"
        );
    }

    #[test]
    fn a_built_result_names_a_refusal_and_the_errors_on_a_made_path() {
        let draft = Draft::new("part.step", "");
        let refused = built_result(
            &draft,
            spec::targets::FLAT_FINISH.as_str(),
            &json!({"status":"refused","reason":"Rough: No pass reaches material.",
                "diagnostic":{"code":"no_material_remaining","stage":"Stock"}}),
        );
        assert_eq!(refused["refused"], true);
        assert!(refused["refusal"]["title"].is_string(), "{refused}");
        assert_eq!(refused["errors"][0]["text"], refused["refusal"]["title"]);
        let made = built_result(
            &draft,
            spec::targets::FLAT_FINISH.as_str(),
            &json!({"status":"planned","errors":[{"text":"Holder hits stock at 1.23456 mm"}]}),
        );
        assert!(made.get("refused").is_none());
        // Numbers are rounded as on the published operation.
        let text = made["errors"][0]["text"].as_str().unwrap();
        assert!(text.starts_with("Holder hits stock at 1.2"), "{text}");
        assert!(!text.contains("1.23456"), "{text}");
        assert_eq!(
            built_result(
                &draft,
                spec::targets::FLAT_FINISH.as_str(),
                &json!({"status":"planned"})
            ),
            json!({})
        );
    }

    /// A drill into the vise base is offered a setup edit that raises the
    /// stock on parallels by the raise, rounded up to 0.5 mm.
    #[test]
    fn a_drill_into_the_vise_base_offers_to_raise_the_stock() {
        let mut draft = Draft::new("part.step", "");
        draft.engine.setups.push(chipwise_cam::Setup {
            id: "a".into(),
            ..Default::default()
        });
        let op = Operation {
            id: "drill-1".into(),
            setup: "a".into(),
            ..Operation::new(OpKind::Holes)
        };
        let diagnostic = json!({"code":"breakthrough_fixture","raiseMm":2.7038});
        let action = vise_raise(&draft, &op, &diagnostic).unwrap();
        assert_eq!(action["label"], "Raise on parallels, 3 mm under the stock");
        assert_eq!(action["setup"]["patch"]["vise"]["underStockClearance"], 3.0);
        assert!(vise_raise(&draft, &op, &json!({"code":"breakthrough_fixture"})).is_none());
    }

    /// A tool that would hit the chuck's jaws is offered a setup edit that
    /// sticks the bar further out; another fixture's hit is not.
    #[test]
    fn a_chuck_hit_offers_to_stick_the_bar_out() {
        let mut draft = Draft::new("part.step", "");
        draft.engine.setups.push(chipwise_cam::Setup {
            id: "a".into(),
            chuck: Some(serde_json::from_value(json!({})).unwrap()),
            ..Default::default()
        });
        let op = Operation {
            id: "cut-1".into(),
            setup: "a".into(),
            ..Operation::new(OpKind::Roughing)
        };
        let diagnostic = |fixture: &str| json!({"code":"fixture_clearance","fixture":fixture,"penetrationMm":2.4});
        let setup = json!({"fixture_clearance_mm": 1.0});
        let action = chuck_clear(&draft, &op, &setup, &diagnostic("chuck-jaw-2")).unwrap();
        // 2.4 overlap + 1 clearance + 1, rounded up, and at least 5.
        assert_eq!(action["label"], "Stick the bar out 5 mm more");
        assert_eq!(action["setup"]["id"], "a");
        assert_eq!(action["setup"]["patch"]["chuck"]["stickOut"], 15.0);
        let deep = json!({"code":"fixture_clearance","fixture":"chuck","penetrationMm":7.2});
        let action = chuck_clear(&draft, &op, &setup, &deep).unwrap();
        assert_eq!(action["setup"]["patch"]["chuck"]["stickOut"], 20.0);
        assert!(chuck_clear(&draft, &op, &setup, &diagnostic("vise")).is_none());
        draft.engine.setups[0].chuck = None;
        assert!(chuck_clear(&draft, &op, &setup, &diagnostic("chuck")).is_none());
    }

    /// A suggestion the plan could not make is reported as switched off
    /// until the user disables it themselves.
    #[test]
    fn an_operation_the_user_disables_is_not_reported_as_switched_off() {
        let mut draft = Draft::new("part.step", "");
        draft.engine.operations.push(Operation {
            id: "floor".into(),
            setup: "top".into(),
            enabled: false,
            ..Operation::new(OpKind::FlatFinish)
        });
        let view = |draft: &Draft| {
            operation_view(
                draft,
                &Value::Null,
                &draft.engine.operations[0],
                &Value::Null,
                &json!({}),
                &json!({"status":"refused","reason":"Finish floor (Pattern) — No pass reaches material."}),
                1,
                0.,
                false,
                &DiagnosticLabels::new(Some(draft), None),
                &mut Vec::new(),
            )
        };
        let suggested = view(&draft);
        assert_eq!(suggested["enabled"], false);
        assert!(
            suggested["switchedOff"]
                .as_str()
                .is_some_and(|reason| reason.ends_with("No pass reaches material.")),
            "{suggested}"
        );
        let part = Part {
            chamfer_surface: None,
            sha256: String::new(),
            bbox: chipwise_cam::Bounds {
                min: [0.; 3],
                max: [1.; 3],
            },
            analysis: json!({}),
            mesh: json!({}),
        };
        draft
            .edit(
                "edit",
                Some("floor"),
                &json!({"enabled": false}),
                None,
                &part,
            )
            .unwrap();
        let disabled = view(&draft);
        assert_eq!(disabled["enabled"], false);
        assert!(disabled.get("switchedOff").is_none(), "{disabled}");
    }

    /// A finishing toolpath refused at its entry keeps the faces it was
    /// aimed at, shows no planned faces, and is one warning that it is not
    /// in the program: it does not block (Gardner, 2026-12-09).
    #[test]
    fn a_refused_finish_keeps_its_targets_and_is_one_warning() {
        let draft = Draft::new("part.step", "");
        let op = Operation {
            id: "steep".into(),
            enabled: true,
            ..Operation::new(OpKind::ParallelFinish)
        };
        let at = json!({"frame":"setup","xyz":[12.5,-3.25,-8.0]});
        let reason = "Finish steep walls: The cutter cannot reach a finishing pass with a clear approach or withdrawal. Check near setup X12.50, Y-3.25, Z-8.00 mm.";
        let mut blockers = Vec::new();
        let view = operation_view(
            &draft,
            &Value::Null,
            &op,
            &Value::Null,
            &json!({"target_faces":[26, 27], "slope_from_deg":45.0, "slope_to_deg":90.0}),
            &json!({"status":"refused","reason":reason,"diagnostic":{
                "code":"entry_blocked","stage":"Linking","detail":"","at":at}}),
            1,
            0.,
            false,
            &DiagnosticLabels::new(Some(&draft), None),
            &mut blockers,
        );
        assert_eq!(view["status"], "refused");
        assert_eq!(view["targetsAuthored"], false);
        assert_eq!(view["targets"]["faces"], json!(["face-26", "face-27"]));
        assert_eq!(view["planFaces"], json!([]));
        // The steep band the plan gave it shows as automatic limits.
        for (limit, degrees) in [("slopeMin", 45.), ("slopeMax", 90.)] {
            assert_eq!(view["params"][limit]["value"], degrees, "{limit}");
            assert_eq!(view["params"][limit]["source"], "auto", "{limit}");
        }
        assert_eq!(view["refusal"]["code"], "entry_blocked");
        assert_eq!(view["refusal"]["stage"], "Linking");
        assert_eq!(view["refusal"]["at"], at);
        assert!(
            view["reason"]
                .as_str()
                .unwrap()
                .contains("setup X12.50, Y-3.25, Z-8.00"),
            "{view}"
        );
        let mut notes = blockers;
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(notes[0]["kind"], "leftOut");
        assert_eq!(notes[0]["severity"], "warning");
        assert_eq!(notes[0]["target"], json!({"op":"steep"}));
        assert!(
            notes[0]["text"]
                .as_str()
                .unwrap()
                .starts_with("Not in the program: "),
            "{notes:?}"
        );

        // Another reason the same toolpath is left out joins that warning.
        let labels = DiagnosticLabels::new(Some(&draft), None);
        let said = notes[0]["reason"].as_str().unwrap().to_owned();
        notes.push(issue("vise", "Tool hits the vise.", json!({"op":"other"})));
        notes.push(left_out(&labels, "steep", &said, json!({"op":"steep"})));
        notes.push(left_out(
            &labels,
            "steep",
            "Rough an entry first.",
            json!({"op":"steep","field":"floorZ"}),
        ));
        merge_left_out(&labels, &mut notes);
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert_eq!(notes[0]["reason"], format!("{said} Rough an entry first."));
        assert!(
            notes[0]["text"]
                .as_str()
                .unwrap()
                .ends_with("Rough an entry first.")
        );
        assert_eq!(notes[1]["target"], json!({"op":"other"}));
    }

    /// A chamfer that found edges but could cut none of them made no
    /// toolpath: it is a warning that it is not in the program, and does
    /// not block. A skip with nothing left to cut says nothing.
    #[test]
    fn a_chamfer_that_cut_none_of_its_edges_is_a_warning() {
        let draft = Draft::new("part.step", "");
        let op = Operation {
            id: "op-4".into(),
            enabled: true,
            ..Operation::new(OpKind::EdgeChamfer)
        };
        let reason = "Cut clearance: Cutter could not be certified clear of Part on pass 1 (21 affected samples).";
        let uncut = json!({"status":"skipped", "reason":reason, "chamfer_notes":[
            {"edge":"edge-7", "location":[0.0, 0.0, 0.0], "reason":"clearance", "message":reason}]});
        let nothing = json!({"status":"skipped", "reason":"No eligible chamfer edges"});
        let cleared = json!({"status":"skipped", "reason":"No material remaining.",
            "diagnostic":{"code":"no_material_remaining"}});
        for (outcome, warns) in [(uncut, true), (nothing, false), (cleared, false)] {
            let mut blockers = Vec::new();
            let view = operation_view(
                &draft,
                &Value::Null,
                &op,
                &Value::Null,
                &Value::Null,
                &outcome,
                1,
                0.,
                false,
                &DiagnosticLabels::new(Some(&draft), None),
                &mut blockers,
            );
            assert_eq!(view["status"], "skipped", "{view}");
            if warns {
                assert_eq!(blockers.len(), 1, "{blockers:?}");
                assert_eq!(blockers[0]["kind"], "leftOut");
                assert_eq!(blockers[0]["severity"], "warning");
                assert_eq!(blockers[0]["target"], json!({"op":"op-4"}));
                let text = blockers[0]["text"].as_str().unwrap();
                assert!(
                    text.starts_with("Not in the program: ") && text.contains("Cut clearance"),
                    "{text}"
                );
                // Switching it off is one click.
                assert_eq!(blockers[0]["fix"]["patch"]["enabled"], false);
            } else {
                assert_eq!(blockers, Vec::<Value>::new(), "{outcome}");
            }
        }
    }

    /// Parallel finishing owns its pass angle: an edited angle on a picked
    /// face is kept, reaches the planner, and blocks nothing.
    #[test]
    fn an_edited_pass_angle_on_a_picked_face_is_kept_and_planned() {
        let mut draft = Draft::new("part.step", "");
        draft.engine.operations.push(Operation {
            id: "picked".into(),
            setup: "top".into(),
            enabled: false,
            ..Operation::new(OpKind::ParallelFinish)
        });
        let part = Part {
            chamfer_surface: None,
            sha256: String::new(),
            bbox: chipwise_cam::Bounds {
                min: [0.; 3],
                max: [1.; 3],
            },
            analysis: json!({}),
            mesh: json!({}),
        };
        draft
            .edit(
                "edit",
                Some("picked"),
                &json!({"enabled":true,"targets":{"faces":["face-26"]},"params":{"passAngle":45}}),
                None,
                &part,
            )
            .unwrap();
        let native = draft.prepare(&part).unwrap();
        assert!(native.operations[0].enabled);
        assert_eq!(native.operations[0].overrides["pass_angle_deg"], 45);
        let mut blockers = Vec::new();
        let view = operation_view(
            &draft,
            &Value::Null,
            &draft.engine.operations[0],
            &Value::Null,
            &json!({"target_faces":[26], "selected_floor_z":-3.0, "pass_angle_deg":45.0}),
            &json!({"status":"generated"}),
            1,
            0.,
            false,
            &DiagnosticLabels::new(Some(&draft), None),
            &mut blockers,
        );
        assert_eq!(view["status"], "generated", "{view}");
        assert_eq!(view["params"]["passAngle"]["value"], 45, "{view}");
        assert_eq!(view["params"]["passAngle"]["source"], "override");
        assert_eq!(view["params"]["passAngle"]["valid"], true);
        assert_eq!(view["targetsAuthored"], true);
        assert_eq!(view["planFaces"], json!(["face-26"]));
        assert_eq!(blockers, Vec::<Value>::new());
    }

    #[test]
    fn rest_limits_preview_uses_resolved_contact_faces() {
        let draft = Draft::new("part.step", "");
        for kind in ["rest_rough", "rest", "pencil"] {
            let view = operation_view(
                &draft,
                &Value::Null,
                &Operation::new(kind.parse().unwrap()),
                &Value::Null,
                &json!({"target_faces":[7]}),
                &Value::Null,
                1,
                0.,
                false,
                &DiagnosticLabels::new(Some(&draft), None),
                &mut Vec::new(),
            );
            assert_eq!(view["planFaces"], json!(["face-7"]), "{kind}");
        }
    }

    #[test]
    fn invalid_feeds_preserve_the_resolved_index_frame_for_selection() {
        let mut draft = Draft::new("part.step", "");
        let frame = json!({"originModel":[1,2,3],"rotation":[[1,0,0],[0,0,1],[0,-1,0]]});
        let op = Operation {
            id: "finish".into(),
            readouts: json!({"selectionFrame":frame}),
            ..Operation::new(OpKind::ScallopFinish)
        };
        draft
            .ops
            .entry(op.id.clone())
            .or_default()
            .params
            .insert("rpm".into(), json!(-1));
        let view = operation_view(
            &draft,
            &Value::Null,
            &op,
            &Value::Null,
            &json!({}),
            &json!({"status":"refused"}),
            1,
            0.,
            false,
            &DiagnosticLabels::new(Some(&draft), None),
            &mut Vec::new(),
        );
        assert_eq!(view["params"]["rpm"]["valid"], false);
        assert_eq!(view["readouts"]["selectionFrame"], frame);
        assert_eq!(view["planFaces"], json!([]));
    }

    #[test]
    fn operation_view_rounds_display_fields_without_changing_native_values() {
        let draft = Draft::new("part.step", "");
        let op = Operation {
            calculated: Some(json!({
                "spindle_rpm":8091.81, "feed_mm_min":2548.90, "stepdown_mm":4.12459,
                "radial_engagement_pct":27.34, "chipload_mm":0.00345,
            })),
            ..Operation::new(OpKind::Roughing)
        };
        let view = operation_view(
            &draft,
            &Value::Null,
            &op,
            &Value::Null,
            &json!({"target_features":["pockets:3.4","fillets:7"]}),
            &json!({"status":"generated"}),
            1,
            0.,
            false,
            &DiagnosticLabels::new(Some(&draft), None),
            &mut Vec::new(),
        );
        assert_eq!(view["params"]["rpm"]["value"], 8092);
        assert_eq!(view["params"]["feed"]["value"], 2549);
        assert_eq!(view["params"]["stepdown"]["value"], 4.12);
        assert_eq!(view["params"]["radialEngagementPct"]["value"], 27.3);
        assert_eq!(view["readouts"]["chipLoad"], 0.0035);
        assert_eq!(op.calculated.unwrap()["stepdown_mm"], 4.12459);
        // Whole-part roughing lists what it covers, not picks.
        assert_eq!(view["targets"], json!({}));
    }

    #[test]
    fn display_capture_includes_classification_of_the_final_client_choice() {
        let cases = [
            (
                "holes",
                json!({"operation_kind":"drilling","peck_mm":2}),
                None,
                ("peck", "peck", true, false),
            ),
            (
                "holes",
                json!({"operation_kind":"drilling","peck_mm":2}),
                Some("bore"),
                ("bore", "bore", true, false),
            ),
            (
                "holes",
                json!({"operation_kind":"spot"}),
                None,
                ("drill", "drill", true, false),
            ),
            (
                "tap",
                json!({}),
                Some("tapping"),
                ("tapping", "tap", false, false),
            ),
            (
                "outside_profile",
                json!({}),
                None,
                ("contour", "none", false, true),
            ),
            (
                "outside_profile",
                json!({}),
                Some("profile"),
                ("profile", "none", false, false),
            ),
            (
                "edge_chamfer",
                json!({}),
                None,
                ("chamfer", "none", false, false),
            ),
        ];
        for (native_kind, calculated, edit, (kind, cycle, depth_is_length, profiles_contour)) in
            cases
        {
            let op = Operation {
                id: "operation".into(),
                calculated: Some(calculated),
                ..Operation::new(native_kind.parse().unwrap())
            };
            let mut draft = Draft::new("part.step", "");
            if let Some(kind) = edit {
                draft.ops.entry(op.id.clone()).or_default().kind = Some(kind.into());
            }
            let view = operation_view(
                &draft,
                &Value::Null,
                &op,
                &Value::Null,
                &Value::Null,
                &Value::Null,
                1,
                0.,
                false,
                &DiagnosticLabels::new(Some(&draft), None),
                &mut Vec::new(),
            );
            assert_eq!(view["kind"], kind);
            assert_eq!(view["holeCycle"], cycle, "{kind}");
            assert_eq!(view["depthIsLength"], depth_is_length, "{kind}");
            assert_eq!(view["profilesContour"], profiles_contour, "{kind}");
        }
    }

    #[test]
    fn refusal_uses_authored_op_name_and_cutter_description_in_prose() {
        use crate::draft::OpEdit;

        let mut draft = Draft::new("part.step", "");
        let id = "099b0bb0-3a35-4d6d-be71-70440d9cd175";
        let operation = Operation {
            id: id.into(),
            ..Operation::new(OpKind::Holes)
        };
        draft.engine.operations.push(operation.clone());
        let mut edit = OpEdit::default();
        edit.name = Some("Finish floor Z-8".into());
        edit.tool_id = Some("em10".into());
        draft.ops.insert(id.into(), edit);
        let labels = DiagnosticLabels::new(Some(&draft), None);
        let outcome = json!({
            "status":"refused",
            "reason":format!("{id}: selected tool em10: the cutter does not fit."),
        });
        let mut blockers = Vec::new();
        let op = operation_view(
            &draft,
            &Value::Null,
            &operation,
            &Value::Null,
            &Value::Null,
            &outcome,
            3,
            0.,
            false,
            &labels,
            &mut blockers,
        );
        let reason =
            "Finish floor Z-8: selected tool 10 mm 3-flute flat end mill: the cutter does not fit.";
        assert_eq!(op["reason"], reason);
        assert_eq!(op["id"], id);
        assert_eq!(op["toolId"], "em10");
        assert_eq!(op["toolDescription"], "10 mm 3-flute flat end mill");
        // The warning names the toolpath and says it is not in the program.
        assert_eq!(
            blockers[0]["text"],
            "Finish floor Z-8 is not in the program: selected tool 10 mm 3-flute flat end mill: the cutter does not fit."
        );
        assert_eq!(blockers[0]["target"]["op"], id);
        assert_eq!(
            labels.text("em10, em100, pre-em10; drill4.2."),
            "10 mm 3-flute flat end mill, em100, pre-em10; 4.2 mm twist drill.",
        );
    }

    #[test]
    fn groups_chamfer_notes_and_keeps_stock_regions_separate() {
        let reason = "chamfer: no operation cuts it, so the edge stays sharp (chamfer it by hand)";
        let grouped = group_notes(vec![
            issue("chamfer", reason, json!({"feature":"chamfers:2"})),
            issue("chamfer", reason, json!({"feature":"chamfers:9"})),
            issue("left", "Stock near Pocket 1", json!({"problem":1})),
            issue("left", "Stock near Pocket 2", json!({"problem":2})),
        ]);
        assert_eq!(grouped.len(), 3);
        assert_eq!(
            grouped[0]["text"],
            "2 chamfer targets left sharp for hand deburring"
        );
        assert_eq!(grouped[0]["count"], 2);
        assert_eq!(grouped[0]["targets"][0]["feature"], "chamfers:2");
        assert_eq!(grouped[0]["targets"][1]["feature"], "chamfers:9");
        for (index, group) in grouped[1..].iter().enumerate() {
            let problem = index + 1;
            assert_eq!(group["text"], format!("Stock near Pocket {problem}"));
            assert_eq!(group["count"], 1);
            assert_eq!(group["targets"], json!([{"problem":problem}]));
        }
    }

    /// Pins how every client kind's coverage notes group and read, before
    /// the hand-work rule moves onto the strategy specs.
    #[test]
    fn readiness_note_grouping_capture() {
        let mut kinds = vec!["left", "switchedOff", "vise", "plan"];
        for strategy in chipwise_cam::spec::specs() {
            kinds.extend(strategy.client_kinds.iter().map(|client| client.id));
        }
        let mut captured = serde_json::Map::new();
        for kind in kinds {
            let sharp = format!("{kind}: no operation cuts it, so the edge stays sharp");
            let feature = |id: u32| json!({"feature": format!("features:{id}")});
            let cases = [
                vec![issue(kind, &sharp, feature(1))],
                vec![
                    issue(kind, &sharp, feature(1)),
                    issue(kind, &sharp, feature(2)),
                ],
                vec![
                    issue(kind, &sharp, feature(1)),
                    issue(kind, "A different reason", feature(2)),
                ],
                vec![
                    issue(kind, "Same reason", feature(1)),
                    issue(kind, "Same reason", feature(2)),
                ],
            ];
            let grouped = cases
                .into_iter()
                .map(|notes| {
                    group_notes(notes)
                        .into_iter()
                        .map(|note| json!([note["text"], note["detail"], note["count"]]))
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            captured.insert(kind.to_owned(), json!(grouped));
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/readiness_note_grouping.json");
        let actual = serde_json::to_string_pretty(&captured).unwrap() + "\n";
        if std::env::var("UPDATE_GOLDEN").as_deref() == Ok("1") {
            std::fs::write(&path, &actual).unwrap();
        }
        let expected = std::fs::read_to_string(&path).unwrap();
        assert!(
            actual == expected,
            "note grouping changed; diff against {}",
            path.display()
        );
    }

    #[test]
    fn readiness_keeps_each_named_wall_leftover() {
        let notes = [
            ("wall-a", "Wall band 1 corner 1", "X2.000"),
            ("wall-a", "Wall band 1 corner 2", "X4.000"),
            ("wall-b", "Wall band 1 corner 1", "X6.000"),
        ]
        .map(|(op, corner, location)| {
            issue(
                "left",
                &format!("{corner} at {location} leaves a 1.000 mm radius."),
                json!({"op":op,"wallLeftover":corner}),
            )
        });
        let groups = group_notes(notes.to_vec());
        assert_eq!(groups.len(), notes.len());
        for (group, note) in groups.iter().zip(notes) {
            assert_eq!(group["text"], note["text"]);
            assert_eq!(group["target"], note["target"]);
            assert_eq!(group["count"], 1);
        }
    }
}

#[cfg(test)]
#[path = "../tests/support/display_capture.rs"]
mod display_capture;
