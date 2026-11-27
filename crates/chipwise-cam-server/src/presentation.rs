//! The workbench snapshot and reference data for the section 8 API.

use std::{
    collections::{BTreeMap, HashMap},
    sync::OnceLock,
};

use chipwise_cam::{Operation, Part, Planned, cutting};
use serde_json::{Map, Value, json};

use crate::{
    draft::{Draft, native_param, param_error},
    geometry, output,
};

pub fn libraries() -> &'static Value {
    static LIBRARIES: OnceLock<Value> = OnceLock::new();
    LIBRARIES.get_or_init(|| {
        let catalog = cutting::catalog();
        let materials = rows(&catalog["materials"])
            .map(|material| {
                let id = material["name"].as_str().unwrap_or_default();
                let (name, group, coolant) = match id {
                    "aluminum" => ("Aluminum (6061)", "Aluminum", "flood"),
                    "aluminum_cast_high_silicon" => {
                        ("High-silicon cast aluminum", "Aluminum", "flood")
                    }
                    "a36_hot_rolled" => ("A36 hot rolled steel", "Steel", "flood"),
                    "steel_1018" => ("1018 mild steel", "Steel", "flood"),
                    "steel_4140" => ("4140 alloy steel", "Steel", "flood"),
                    "stainless_steel" => ("Austenitic stainless steel", "Stainless", "flood"),
                    "titanium" => ("Ti-6Al-4V (titanium)", "Titanium", "flood"),
                    "acetal" => ("Acetal / Delrin (POM)", "Plastics", "air"),
                    "brass" => ("Free-machining brass", "Copper alloys", "off"),
                    "cast_iron" => ("Gray cast iron", "Cast iron", "off"),
                    "machinable_wax" => ("Machinable wax", "Wax", "off"),
                    _ => (id, "Other", "off"),
                };
                json!({"id":id, "name":name, "group":group, "recommendedCoolant":coolant,
                "description":material["description"]})
            })
            .collect::<Vec<_>>();
        let machines = rows(&catalog["machines"])
            .map(|machine| {
                let id = machine["name"].as_str().unwrap_or_default();
                let name = match id {
                    "generic-vmc-linuxcnc" => "Generic LinuxCNC mill",
                    "pm728vt" => "Precision Matthews PM-728VT",
                    "tormach_770" | "tormach-770" => "Tormach 770",
                    _ => id,
                };
                let motion = cutting::machine(id).unwrap_or_default();
                json!({"id":id, "name":name, "description":machine["description"],
                "powerKw":machine["spindle_power_kw"], "rpmMin":machine["min_rpm"],
                "rpmMax":machine["max_rpm"], "maxFeed":machine["max_feed_mm_min"],
                "rapid":motion["rapid_mm_min"],
                "travelX":motion["travel_mm"][0], "travelY":motion["travel_mm"][1],
                "travelZ":motion["travel_mm"][2], "rigidTap":false})
            })
            .collect::<Vec<_>>();
        let tools = rows(&catalog["tool_library"]["tools"])
            .map(|tool| {
                let kind = match tool["type"].as_str() {
                    Some("end_mill") => "flat",
                    Some("face_mill") => "face",
                    Some("bull_mill") => "bullnose",
                    Some("ball_mill") => "ball",
                    Some("chamfer_mill") => "chamfer",
                    Some("spot_drill") => "spot",
                    Some("thread_mill") => "threadMill",
                    Some(kind) => kind,
                    None => "unknown",
                };
                let mut item = tool.clone();
                item["kind"] = json!(kind);
                item["fluteLength"] = tool["flute_length"].clone();
                item
            })
            .collect::<Vec<_>>();
        json!({"materials":materials, "machines":machines, "tools":tools, "posts":output::posts()})
    })
}

pub fn snapshot(
    id: &str,
    rev: u64,
    draft: &Draft,
    part: Option<&Part>,
    planned: Option<&Planned>,
    verification: Option<&Value>,
    working: bool,
    error: Option<&str>,
) -> Value {
    let empty = Value::Null;
    let profile = rows(&libraries()["machines"])
        .find(|item| item["id"] == draft.settings["machine"]["profileId"])
        .unwrap_or(&empty);
    let verification = verification.filter(|value| value["rev"] == rev && value["current"] == true);
    let timing = if working {
        HashMap::new()
    } else {
        operation_times(planned, profile["rapid"].as_f64())
    };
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
            let fixture = draft.setup_fixtures.get(&setup.id).map(String::as_str);
            let mut operations = job
                .operations
                .iter()
                .filter(|op| op.setup == setup.id && !draft.is_deleted(&op.id))
                .collect::<Vec<_>>();
            operations.sort_by_key(|op| (op.order.unwrap_or(u32::MAX), &op.id));
            let mut time = 0.;
            let ops: Vec<Value> = operations
                .into_iter()
                .map(|op| {
                    n += 1;
                    let seconds = timing.get(op.id.as_str()).copied().unwrap_or(0.);
                    time += seconds;
                    let outcome = planned
                        .and_then(|plan| {
                            plan.operation_outcomes
                                .iter()
                                .find(|value| value["id"] == op.id)
                        })
                        .unwrap_or(&empty);
                    let geometry = rows(&native["operations"])
                        .find(|value| value["id"] == op.id)
                        .unwrap_or(&empty);
                    operation_view(
                        draft,
                        profile,
                        op,
                        native,
                        geometry,
                        outcome,
                        n,
                        seconds,
                        working,
                        &mut blockers,
                    )
                })
                .collect();
            let name = match fixture.filter(|fixture| *fixture != "none") {
                Some(fixture) => format!("{} ({fixture})", title(&setup.side)),
                None => title(&setup.side),
            };
            json!({"id":setup.id, "name":name, "side":setup.side, "wcs":setup.work_offset,
            "fixture":fixture, "time":time.round(), "ops":ops})
        })
        .collect::<Vec<_>>();

    if let Some(error) = error {
        blockers.push(issue("plan", error, json!({})));
    }

    for limitation in draft.limitations_details() {
        let mut target = json!({"field":limitation.field});
        if let Some(op) = limitation.op {
            target["op"] = json!(op);
        }
        blockers.push(issue("limitation", &limitation.text, target));
    }

    if !working {
        if let Some(plan) = planned {
            for reason in &plan.export.blocking_reasons {
                let op = reason.split_once(": ").and_then(|(id, _)| {
                    plan.job
                        .operations
                        .iter()
                        .find(|op| op.id == id)
                        .map(|op| &op.id)
                });
                if op.is_none()
                    && !blockers
                        .iter()
                        .any(|blocker| blocker["text"] == reason.as_str())
                {
                    blockers.push(issue("plan", reason, json!({})));
                }
            }
            for warning in &plan.warnings {
                if let Some((id, message)) = warning.split_once(": ")
                    && let Some(op) = plan.job.operations.iter().find(|op| op.id == id)
                {
                    if !draft.is_deleted(id)
                        && op.enabled
                        && !blockers.iter().any(|issue| issue["target"]["op"] == id)
                    {
                        notes.push(issue("operation", message, json!({"op":id})));
                    }
                } else {
                    notes.push(issue("plan", warning, json!({})));
                }
            }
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
                let finding = issue(kind, message, Value::Object(target));
                if problem["severity"] == "error" {
                    blockers.push(finding);
                } else {
                    notes.push(finding);
                }
            }
        }
    }

    let state = if working || (verification.is_none() && error.is_none()) {
        "working"
    } else if blockers.is_empty() {
        "ready"
    } else {
        "blocked"
    };
    let size = part
        .map(|part| std::array::from_fn::<_, 3, _>(|i| shown(part.bbox.max[i] - part.bbox.min[i])));
    let bounds = part
        .zip(planned)
        .and_then(|(part, plan)| geometry::display_bounds(part, plan).ok());
    json!({"jobId":id, "rev":rev,
        "file":{"name":job.step.filename, "sha256":job.step.sha256, "size":size, "bounds":bounds},
        "settings":draft.settings, "fixtures":draft.fixtures, "setups":setups,
        "readiness":{"state":state, "blockers":blockers, "notes":notes}})
}

#[allow(clippy::too_many_arguments)]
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
    blockers: &mut Vec<Value>,
) -> Value {
    let edit = draft.ops.get(&op.id);
    let empty = Value::Null;
    let calculated = op.calculated.as_ref().unwrap_or(&empty);
    let kind = edit
        .and_then(|edit| edit.kind.as_deref())
        .unwrap_or_else(|| display_kind(op, calculated));
    let name = edit
        .and_then(|edit| edit.name.clone())
        .unwrap_or_else(|| operation_name(kind, geometry));
    let targets = edit
        .and_then(|edit| edit.targets.clone())
        .unwrap_or_else(|| geometry_targets(geometry));
    let tool_id = edit
        .and_then(|edit| edit.tool_id.as_deref())
        .or_else(|| op.overrides.get("tool").and_then(Value::as_str))
        .or_else(|| calculated["tool"].as_str());
    let tool = tool_id
        .and_then(|id| rows(&libraries()["tools"]).find(|tool| tool["id"] == id))
        .unwrap_or(&empty);
    let tool_source = if edit.and_then(|edit| edit.tool_id.as_ref()).is_some()
        || op.overrides.contains_key("tool")
    {
        "override"
    } else {
        "auto"
    };

    let mut params = calculated_params(op, setup, geometry, calculated, tool);
    if let Some(coolant) = draft.settings["coolant"].as_str() {
        params.insert("coolant".into(), parameter(json!(coolant), "job", ""));
    }
    let reason = outcome["reason"].as_str();
    for (key, value) in edit.into_iter().flat_map(|edit| &edit.params) {
        let engine_key = native_param(&op.kind, key);
        let default = params
            .get(key)
            .map(|param| &param["value"])
            .or_else(|| engine_key.and_then(|key| calculated.get(key)));
        let message = param_error(key, value, &draft.settings).or_else(|| {
            if outcome["status"] != "refused" {
                return None;
            }
            let engine_key = engine_key?;
            let reason = reason?;
            reason.contains(engine_key).then(|| reason.to_string())
        });
        let mut param = parameter(value.clone(), "override", unit(key));
        if let Some(default) = default {
            param["calc"] = default.clone();
        }
        if let Some(message) = message {
            param["valid"] = json!(false);
            param["message"] = json!(message);
            if let Some(default) = default {
                param["suggested"] = default.clone();
            }
            if op.enabled {
                blockers.push(issue("limit", &message, json!({"op":op.id,"field":key})));
            }
        }
        params.insert(key.clone(), param);
    }

    let invalid = params.values().any(|value| value["valid"] == false);
    let status = if !op.enabled {
        // The independent enabled field carries the user's decision.
        "generated"
    } else if working {
        "planning"
    } else if invalid {
        "blocked"
    } else {
        match outcome["status"].as_str() {
            Some("generated") => "generated",
            Some("uncertain") => "uncertain",
            Some("refused") if reason.is_some_and(missing_tool) => "noTool",
            Some("refused") => "refused",
            _ => "blocked",
        }
    };
    let reason = reason
        .or_else(|| (status == "blocked").then_some("This operation has no current toolpath"));
    if op.enabled && matches!(status, "noTool" | "refused" | "uncertain" | "blocked") && !invalid {
        blockers.push(issue(
            match status {
                "noTool" => "tool",
                "uncertain" => "verification",
                _ => "operation",
            },
            reason.unwrap_or("Review the operation before posting"),
            json!({"op":op.id}),
        ));
    }
    let readouts = readouts(profile, &draft.settings, calculated, tool, &params);
    let edited = !op.enabled
        || !op.overrides.is_empty()
        || edit.is_some_and(|edit| {
            edit.name.is_some()
                || edit.kind.is_some()
                || edit.targets.is_some()
                || edit.tool_id.is_some()
                || edit.duplicate_of.is_some()
                || !edit.params.is_empty()
        });
    json!({"id":op.id, "n":n, "kind":kind, "name":name, "enabled":op.enabled, "edited":edited,
        "status":status, "reason":reason, "toolId":tool_id, "toolSource":tool_source, "time":time.round(),
        "targets":targets, "params":params, "readouts":readouts, "calculationNotes":calculated["notes"]})
}

fn missing_tool(reason: &str) -> bool {
    [
        "no tool",
        "no end mill",
        "no suitable",
        "no matching tool",
        "no drill",
        "no ball mill",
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
    setup: &Value,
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
    if calculated["stickout_mm"].is_null() {
        add("stickout", &tool["stickout"], "auto");
    }
    if op.kind == "facing" {
        if let Some(total) = subtract(&setup["stock"]["max"][2], &geometry["floor_z"]) {
            add("totalDepth", &json!(total), "calc");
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
    if op.kind == "roughing" {
        let strategy = match calculated["effective_strategy"].as_str() {
            Some("raster") | None => "zigzag",
            Some(strategy) => strategy,
        };
        add("strategy", &json!(strategy), "auto");
    }
    if op.kind == "edge_chamfer" {
        add("chamferWidth", &geometry["width"], "auto");
    }
    if op.kind == "holes" {
        if let Some(depth) = subtract(&geometry["bore_top_z"], &geometry["bottom_z"]) {
            add("depth", &json!(depth), "calc");
        }
    }
    if op.kind == "counterbore" {
        if let Some(depth) = subtract(&geometry["top_z"], &geometry["floor_z"]) {
            add("depth", &json!(depth), "calc");
        }
    }
    for (key, param) in &mut params {
        if let Some(raw) = native_param(&op.kind, key).and_then(|key| op.overrides.get(key)) {
            param["calc"] = param["value"].clone();
            param["value"] = raw.clone();
            param["source"] = json!("override");
        }
    }
    params
}

fn readouts(
    profile: &Value,
    settings: &Value,
    calc: &Value,
    tool: &Value,
    params: &Map<String, Value>,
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
    .or_else(|| Some(feed? / (rpm? * flutes?)));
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
    let mrr = if overridden {
        None
    } else {
        calc["mrr_cm3_min"].as_f64()
    };
    let limit = settings["machine"]["powerKw"]
        .as_f64()
        .or(profile["powerKw"].as_f64())
        .filter(|power| *power > 0.);
    let percent = power
        .zip(limit)
        .map(|(power, limit)| (power / limit * 100.).round());
    json!({"chipLoad":chip_load.map(shown), "surfaceSpeed":surface_speed.map(shown),
        "mrr":mrr.map(shown), "powerKw":power.map(shown), "powerPct":percent})
}

fn operation_times(planned: Option<&Planned>, rapid: Option<f64>) -> HashMap<&str, f64> {
    let mut times = HashMap::new();
    for setup in planned.into_iter().flat_map(|plan| &plan.programs) {
        for motion in &setup.motions {
            let Some(feed) = motion.feed_mm_min.or(rapid).filter(|f| *f > 0.) else {
                continue;
            };
            if let Ok(curve) = motion.curve.prepare(setup.program.machine.tolerance_mm) {
                *times.entry(motion.operation.as_str()).or_insert(0.) +=
                    curve.length_mm() / feed * 60.;
            }
        }
    }
    times
}

fn geometry_targets(geometry: &Value) -> Value {
    let (mut features, mut faces) = (Vec::new(), Vec::new());
    for id in rows(&geometry["features"]).filter_map(Value::as_str) {
        if let Ok(face) = id.parse::<u64>() {
            faces.push(format!("face-{face}"));
        } else {
            features.push(id);
        }
    }
    let mut targets = json!({});
    if !features.is_empty() {
        targets["features"] = json!(features);
    }
    if !faces.is_empty() {
        targets["faces"] = json!(faces);
    }
    targets
}

fn display_kind<'a>(op: &'a Operation, calculated: &Value) -> &'a str {
    match op.kind.as_str() {
        "facing" => "facing",
        "roughing" => "rough3d",
        "parallel_finish" => "parallel",
        "holes" => match calculated["operation_kind"].as_str() {
            Some("bore") => "bore",
            Some("tapping") => "tap",
            Some("drilling") if calculated["peck_mm"].as_f64().is_some_and(|peck| peck > 0.) => {
                "peck"
            }
            _ => "drill",
        },
        "thread" => "threadMill",
        "counterbore" => "bore",
        "slot" => "slot",
        "wall_finish" => "contour",
        "edge_chamfer" => "chamfer",
        _ => &op.kind,
    }
}

fn operation_name(kind: &str, geometry: &Value) -> String {
    match kind {
        "facing" => "Face stock".into(),
        "rough3d" => "3D roughing".into(),
        "parallel" => "Parallel finish".into(),
        "contour" => "Contour: outside".into(),
        "flatFinish" => "Flat finish".into(),
        "threadMill" => "Thread mill".into(),
        "chamfer" => "Chamfer / deburr".into(),
        "bore" | "drill" | "peck" => {
            let name = match (kind, geometry["kind"].as_str()) {
                ("bore", Some("counterbore")) => "Counterbore",
                ("bore", _) => "Helical bore",
                _ => "Drill",
            };
            match geometry["diameter"].as_f64() {
                Some(dia) => format!("{name} Ø{} mm", shown(dia)),
                None => name.into(),
            }
        }
        _ => title(kind),
    }
}

fn issue(kind: &str, text: &str, target: Value) -> Value {
    json!({"kind":kind, "text":text, "target":target})
}

fn parameter(value: Value, source: &str, unit: &str) -> Value {
    json!({"value":value, "source":source, "valid":true, "unit":unit})
}

fn unit(key: &str) -> &'static str {
    match key {
        "feed" | "plunge" => "mm/min",
        "rpm" => "rpm",
        "dwell" => "s",
        "ra" => "µm",
        "passAngle" | "angle" | "slopeMin" | "slopeMax" => "°",
        "stepoverPct" | "radialEngagementPct" => "%",
        "finishPasses" | "passes" | "springPasses" | "radialPasses" => "passes",
        "tabCount" => "tabs",
        "stickout" | "clearance" | "retract" | "lead" | "stepdown" | "stepover" | "peck"
        | "depth" | "totalDepth" | "breakthrough" | "retractR" | "leave" | "leaveWalls"
        | "leaveFloors" | "finishStepdown" | "scallopHeight" | "chamferWidth" | "tipOffset"
        | "tabWidth" | "tabHeight" => "mm",
        _ => "",
    }
}

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn shown(number: f64) -> f64 {
    (number * 10_000.).round() / 10_000.
}

fn subtract(high: &Value, low: &Value) -> Option<f64> {
    Some(shown(high.as_f64()? - low.as_f64()?))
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
            ["params", "readouts", "status", "time", "toolId"]
                .iter()
                .any(|key| previous[*key] != op[*key])
        }) {
            recalculated += 1;
        }
    }
    json!({"opsRecalculated":recalculated, "opsNoTool":no_tool,
        "cycleTime":{"before":time(before), "after":time(after)}})
}
