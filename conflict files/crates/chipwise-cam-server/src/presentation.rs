//! The workbench snapshot and reference data for the section 8 API.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::OnceLock,
};

use camlib::motion::{Curve, Event, MoveKind};
use chipwise_cam::{ArcFeedSummary, Operation, Part, Planned, cutting};
use chipwise_post::ToolChangePolicy;
use serde_json::{Map, Value, json};

use crate::{
    draft::{Draft, client_param, engine_catalog, native_param, param_error},
    geometry, output,
    setup_context::SetupContext,
};

mod diagnostics;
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
                    _ => id,
                };
                let motion = cutting::machine(id).unwrap_or_default();
                json!({"id":id, "name":name, "description":machine["description"],
                "powerKw":machine["spindle_power_kw"], "rpmMin":machine["min_rpm"],
                "rpmMax":machine["max_rpm"], "maxFeed":machine["max_feed_mm_min"],
                "rapid":motion["rapid_mm_min"],
                "travelX":motion["travel_mm"][0], "travelY":motion["travel_mm"][1],
                "travelZ":motion["travel_mm"][2],
                "toolSlots":machine["tool_changer"]["capacity"],
                "toolChanger":machine["tool_changer"]["kind"],
                "toolChangeSeconds":machine["tool_changer"]["tool_change_time_s"],
                "coolant":machine["coolant"], "rigidTap":machine["rigid_tapping"]})
            })
            .collect::<Vec<_>>();
        let tools = tool_views(&catalog["tool_library"]["tools"]);
        let operation_kinds = operation_kinds();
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

fn operation_kinds() -> Vec<Value> {
    engine_catalog()
        .iter()
        .flat_map(|native| {
            let kind = native["id"].as_str().unwrap_or_default();
            let choices: Vec<(&str, &str)> = match kind {
                "holes" => vec![
                    ("drill", "Drill"),
                    ("peck", "Peck drill"),
                    ("bore", "Helical bore"),
                ],
                "roughing" => vec![
                    ("rough3d", "3D roughing"),
                    ("adaptive", "Adaptive pocket"),
                    ("pocket", "Pocket"),
                ],
                _ => vec![(
                    display_kind_id(kind),
                    native["display_name"].as_str().unwrap_or(kind),
                )],
            };
            let fields = rows(&native["editable_params"])
                .filter_map(Value::as_str)
                .flat_map(|key| match key {
                    "tool" => vec!["toolId"],
                    "tabs" => vec![
                        "holdingTabs",
                        "tabCount",
                        "tabWidth",
                        "tabHeight",
                        "tabPlacement",
                        "tabPositions",
                    ],
                    _ => vec![client_param(key)],
                })
                .collect::<Vec<_>>();
            choices.into_iter().map(move |(id, name)| {
                let mut choice =
                    json!({"id":id,"name":name,"nativeKind":kind,"editableParams":fields});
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
                choice
            })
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
    motion_summary: &HashMap<String, OperationMotionSummary>,
    verification: Option<&Value>,
    working: bool,
    error: Option<&str>,
) -> Value {
    let empty = Value::Null;
    let profile = rows(&libraries()["machines"])
        .find(|item| item["id"] == draft.settings["machine"]["profileId"])
        .unwrap_or(&empty);
    let verification = verification.filter(|value| value["rev"] == rev && value["current"] == true);
    let empty_summary = HashMap::new();
    let motion_summary = if planned.is_some() {
        motion_summary
    } else {
        &empty_summary
    };
    let job_seconds: f64 = draft
        .engine
        .operations
        .iter()
        .filter_map(|op| motion_summary.get(&op.id))
        .map(|motion| motion.seconds())
        .sum();
    let labels = DiagnosticLabels::new(Some(draft), planned);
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
            let workholding_setting = native.get("workholding").cloned().unwrap_or_else(|| {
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
                    let motion = motion_summary.get(op.id.as_str());
                    let seconds = motion.map_or(0., OperationMotionSummary::seconds);
                    time += seconds;
                    tool_change_time += motion.map_or(0., |motion| motion.tool_change);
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
                    let mut view = operation_view(
                        draft,
                        profile,
                        op,
                        native,
                        geometry,
                        outcome,
                        n,
                        seconds,
                        working,
                        &labels,
                        &mut blockers,
                    );
                    if let Some(motion) = motion {
                        let share = if job_seconds > 0. { rounded(100. * seconds / job_seconds, 10.) } else { 0. };
                        view["timeBreakdown"] = motion.time_breakdown(profile["toolChangeSeconds"].as_f64());
                        view["timeSharePct"] = json!(share);
                        view["dominatesTime"] = json!(share >= 35.);
                        if let Some(feed) = motion.arc_feed.view() {
                            view["readouts"]["arcFeed"] = feed;
                        }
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
                            // Camlib uses the clearance plane if no distinct retract is set.
                            view["params"]["retract"] = parameter(json!(z), "calc", "mm");
                        }
                    }
                    if op.kind == "outside_profile" && geometry["outer"].is_array() {
                        let loops = std::iter::once(&geometry["outer"])
                            .chain(rows(&geometry["islands"])).collect::<Vec<_>>();
                        view["tabContour"] = json!({"loops":loops,"z":geometry["top_z"]});
                    }
                    view
                })
                .collect();
            let name = if workholding == "none" {
                title(&setup.side)
            } else {
                format!("{} ({workholding})", title(&setup.side))
            };
            let mut view = json!({"id":setup.id, "name":name, "side":setup.side, "wcs":setup.work_offset,
                "wcsSource":setup.work_offset_source,
                "fixture":fixture, "time":time, "toolChangeTime":tool_change_time, "ops":ops,
                "workholding":workholding_setting,
                "workOffsetOverride":draft.setup_offsets.get(&setup.id).map(String::as_str)
                    .or_else(|| (setup.work_offset_source == Some(chipwise_cam::WorkOffsetSource::Override))
                        .then_some(setup.work_offset.as_str())),
                "underPartOverride":setup.under_part});
            if let Some(context) = planned.and_then(|plan| SetupContext::find(plan, &setup.id)) {
                context.add_snapshot_fields(&mut view);
            }
            view["workOffsetSource"] = view["wcsSource"].clone();
            let (support, source) = job.under_part_setting(Some(setup));
            view["underPart"] = native.get("under_part").cloned()
                .unwrap_or_else(|| json!({"value":support,"source":source}));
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
            if let Some(limit) = native.get("vise_lowest_side_z") {
                view["viseLowestSideZ"] = limit.clone();
            }
            view
        })
        .collect::<Vec<_>>();

    if let Some(error) = error {
        blockers.push(issue("plan", &labels.text(error), json!({})));
    }

    for limitation in draft.limitations_details() {
        let mut target = json!({"field":limitation.field});
        let text = if let Some(op) = limitation.op {
            target["op"] = json!(op);
            labels.for_operation(&op, &limitation.text)
        } else {
            labels.text(&limitation.text)
        };
        blockers.push(issue("limitation", &text, target));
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
                    blockers.push(issue("plan", &labels.text(reason), json!({})));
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
                    let verified_kind = if message.starts_with("The full-diameter pilot leaves ") {
                        Some("tap_clearance")
                    } else if message.starts_with("Outside profile stops at ") {
                        Some("workholding")
                    } else {
                        None
                    };
                    if verified_kind.is_some_and(|kind| verification.is_some_and(|verified| {
                        rows(&verified["problems"]).any(|problem| {
                            problem["kind"] == kind && problem["op"] == id
                        })
                    })) {
                        continue;
                    }
                    if !draft.is_deleted(id)
                        && op.enabled
                        && !blockers.iter().any(|issue| issue["target"]["op"] == id)
                    {
                        let kind = if let Some(kind) = verified_kind {
                            kind
                        } else if message.starts_with("depth limited by vise") {
                            "vise"
                        } else {
                            "operation"
                        };
                        let mut entry = issue(
                            kind,
                            &labels.for_operation(id, message),
                            json!({"op":id,"setup":op.setup}),
                        );
                        if verified_kind.is_some() {
                            entry["severity"] = json!("warning");
                        }
                        notes.push(entry);
                    }
                } else {
                    notes.push(issue("plan", &labels.text(warning), json!({})));
                }
            }
        }
        if let Some(verification) = verification {
            for problem in
                rows(&verification["problems"]).filter(|problem| problem["accepted"] != true)
            {
                // A planner refusal also appears in verification as a fallback
                // finding. Keep the existing field-level repair in Readiness.
                if problem["source"] == "planning"
                    && blockers
                        .iter()
                        .any(|issue| issue["target"]["op"] == problem["op"])
                {
                    continue;
                }
                let kind = problem["kind"].as_str().unwrap_or("verification");
                let message = ["message", "text", "what"]
                    .into_iter()
                    .find_map(|field| problem[field].as_str().filter(|value| !value.is_empty()))
                    .unwrap_or("Review verification finding");
                let mut target = Map::new();
                if let Some(op) = problem["op"].as_str().filter(|op| !op.is_empty()) {
                    target.insert("op".into(), json!(op));
                }
                for key in [
                    "setup",
                    "feature",
                    "nearestFeature",
                    "regionDescription",
                    "regionFingerprint",
                    "regionSize",
                    "xyz",
                    "what",
                    "with",
                    "contactBody",
                    "contactStatus",
                ] {
                    if let Some(value) = problem.get(key).filter(|value| !value.is_null()) {
                        target.insert(key.into(), value.clone());
                    }
                }
                if !problem["id"].is_null() {
                    target.insert("problem".into(), problem["id"].clone());
                }
                if let Some(fix) = problem
                    .get("fix")
                    .filter(|fix| fix["patch"]["kind"].is_string() || fix["toolId"].is_string())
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

    let unavailable_operations = blockers
        .iter()
        .filter(|blocker| blocker["target"]["problem"].is_null())
        .filter_map(|blocker| blocker["target"]["op"].as_str().map(str::to_owned))
        .collect::<HashSet<_>>();
    for blocker in &mut blockers {
        let kind = blocker["kind"].as_str().unwrap_or_default();
        let critical = matches!(
            kind,
            "collision" | "fixture" | "holder" | "rapid_into_stock" | "gouge" | "limit"
        );
        let problem_id = &blocker["target"]["problem"];
        let operation_refused = blocker["target"]["op"]
            .as_str()
            .is_some_and(|op| unavailable_operations.contains(op));
        let reviewable = !operation_refused
            && !problem_id.is_null()
            && verification.is_some_and(|report| {
                rows(&report["problems"]).any(|problem| {
                    problem["id"] == *problem_id && crate::output::post_override_allowed(problem)
                })
            });
        blocker["safetyCritical"] = json!(critical);
        blocker["postDisposition"] = json!(if reviewable { "confirm" } else { "resolve" });
    }

    let state = if working || (verification.is_none() && error.is_none()) {
        "working"
    } else if blockers.is_empty() {
        "ready"
    } else {
        "blocked"
    };
    let size = part.map(|part| {
        std::array::from_fn::<_, 3, _>(|i| rounded(part.bbox.max[i] - part.bbox.min[i], 100.))
    });
    let bounds = part
        .zip(planned)
        .and_then(|(part, plan)| geometry::display_bounds(part, plan).ok());
    let mut settings = draft.settings.clone();
    let workholding = planned
        .and_then(|plan| plan.plan["job_settings"].get("workholding"))
        .cloned()
        .unwrap_or_else(|| {
            let (value, source) = job.workholding_setting(None);
            json!({"value":value,"source":source})
        });
    if settings["workholding"].is_null() {
        settings["workholding"] = workholding["value"].clone();
    }
    settings["chooseWorkholding"] = json!(
        job.workholding.is_none()
            && draft.settings.get("workholding").is_none()
            && workholding["source"] == "auto"
    );
    settings["workholdingStatus"] = workholding;
    settings["underPartSupported"] = json!(true);
    let (support, support_source) = job.under_part_setting(None);
    settings["underPartStatus"] = json!({"value":support, "source":support_source});
    let post_options = planned.map_or(&job.post_options, |plan| &plan.effective_post_options);
    settings["postPathOptions"] = json!({
        "pathMode":post_options.path_mode,
        "blendTolerance":post_options.blend_tolerance,
        "naiveCamTolerance":post_options.naive_cam_tolerance,
    });
    if !working && let Some(plan) = planned {
        settings["coolantStatus"] = plan.plan["job_settings"]["coolant"].clone();
        settings["plasticFinishStatus"] = plan.plan["job_settings"]["plasticFinish"].clone();
        settings["underPartStatus"] = plan.plan["job_settings"]["under_part"].clone();
        settings["drillBreakthroughStatus"] = plan.plan["job_settings"]["drill_breakthrough_mm"].clone();
        settings["stockResult"] = plan.plan["stock_result"].clone();
    }
    json!({"jobId":id, "rev":rev,
        "file":{"name":job.step.filename, "sha256":job.step.sha256, "size":size, "bounds":bounds,
            "modelBounds":part.map(|part| part.bbox),
            "featureCount":part.map(geometry::feature_count)},
        "settings":settings, "fixtures":draft.fixtures, "setups":setups,
        "toolLibrary":draft.tool_catalog().ok().map(|library| tool_views(&library["tools"])),
        "readiness":{"state":state, "blockers":group_blockers(blockers), "notes":group_notes(notes),
            "leftoverCount":verification.map(|report| chipwise_cam::verification::leftover_count(rows(&report["problems"])))}})
}

fn group_blockers(blockers: Vec<Value>) -> Vec<Value> {
    let mut indices = HashMap::new();
    let mut groups: Vec<Value> = Vec::new();
    for mut issue in blockers {
        let target = &issue["target"];
        let reason = target.get("regionDescription").unwrap_or(&issue["text"]);
        let key = [
            &issue["kind"],
            reason,
            &issue["postDisposition"],
            &target["setup"],
            &target["op"],
            &target["field"],
            &target["feature"],
            &target["what"],
            &target["with"],
            &target["contactBody"],
            &target["contactStatus"],
        ]
        .map(|value| value.as_str().map(str::to_owned));
        // Readiness groups the cause. Simulate still uses the individual
        // region or motion witness for review and acceptance.
        let index = indices.entry(key).or_insert(groups.len());
        if let Some(group) = groups.get_mut(*index) {
            group["count"] = json!(group["count"].as_u64().unwrap_or(1) + 1);
            let mut target = target.clone();
            if issue["text"] != group["text"] {
                target["text"] = issue["text"].clone();
            }
            let targets = group["targets"].as_array_mut().expect("group targets");
            if !targets.contains(&target) {
                targets.push(target);
            }
        } else {
            issue["targets"] = json!([target]);
            issue["count"] = json!(1);
            groups.push(issue);
        }
    }
    groups
}

fn group_notes(notes: Vec<Value>) -> Vec<Value> {
    let mut groups = BTreeMap::<_, Vec<Value>>::new();
    for note in notes {
        let kind = note["kind"].as_str().unwrap_or("plan").to_owned();
        let target = &note["target"];
        let finding = (!target["problem"].is_null()).then(|| {
            if kind == "left" {
                target["problem"].to_string()
            } else {
                json!([target["setup"], target["op"], note["text"]]).to_string()
            }
        });
        groups.entry((kind, finding)).or_default().push(note);
    }
    groups
        .into_iter()
        .map(|((kind, _), entries)| {
            let count = entries.len();
            let first = &entries[0];
            let first_text = first["text"].as_str().unwrap_or_default();
            let same_reason = entries.iter().all(|entry| entry["text"] == first_text);
            let text = match (kind.as_str(), count, same_reason) {
                ("chamfer", count, true) if first_text.starts_with("chamfer: no operation") => {
                    format!("{count} chamfer {} left sharp for hand deburring", if count == 1 { "target" } else { "targets" })
                }
                (_, _, true) => first_text.to_owned(),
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
            json!({"kind":kind, "text":text, "target":first["target"], "count":count, "targets":targets,
                "severity":first["severity"],
                "detail":(same_reason && text != first_text).then_some(first_text)})
        })
        .collect()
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
    labels: &DiagnosticLabels,
    blockers: &mut Vec<Value>,
) -> Value {
    let edit = draft.ops.get(&op.id);
    let empty = Value::Null;
    let calculated = op.calculated.as_ref().unwrap_or(&empty);
    let kind = edit
        .and_then(|edit| edit.kind.as_deref())
        .unwrap_or_else(|| display_kind(op, calculated));
    let name = operation_display_name(Some(draft), op, geometry);
    let targets = edit
        .and_then(|edit| edit.targets.clone())
        .unwrap_or_else(|| geometry_targets(geometry));
    let resolved_targets = targets
        .get("filter")
        .filter(|_| !geometry.is_null())
        .map(|_| geometry_targets(geometry));
    let tool_id = edit
        .and_then(|edit| edit.tool_id.as_deref())
        .or_else(|| op.overrides.get("tool").and_then(Value::as_str))
        .or_else(|| calculated["tool"].as_str());
    let tool = tool_id
        .and_then(|id| tool_entry(&draft.engine, id))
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

    let mut params = calculated_params(op, setup, geometry, calculated, tool);
    if let Some(stickout) = params.get_mut("stickout") {
        let source = calculated["sources"]["stickout_mm"].as_str();
        explain_stickout(stickout, tool, source);
        if source == Some("override")
            && !op.overrides.contains_key("stickout_mm")
            && edit.is_none_or(|edit| !edit.params.contains_key("stickout"))
        {
            stickout["assemblyOverride"] = json!(true);
        }
    }
    // Tool selection already has dedicated ID, source and description fields.
    // Keeping the native tool parameter here leaks the ID into report overrides.
    params.remove("tool");
    if let Some(coolant) = draft.settings["coolant"]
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
        let engine_key = native_param(&op.kind, key);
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
        let message = param_error(key, value, &draft.settings)
            .or_else(|| {
                if key != "floorZ" {
                    return None;
                }
                let floor = value.as_f64()?;
                let low = setup["stock"]["min"][2].as_f64()?;
                let high = setup["stock"]["max"][2].as_f64()?;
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

    let ra_control = if calculated["surface_finish"]["stepover_mm"].is_number() {
        if calculated["operation_kind"] == "waterline" {
            "stepdown"
        } else {
            "stepover"
        }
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
    let invalid = params.values().any(|value| value["valid"] == false);
    if op.enabled && !working {
        for (field, param) in params.iter().filter(|(_, param)| param["valid"] == false) {
            let message = param["message"]
                .as_str()
                .unwrap_or("Review the operation limit");
            let mut blocker = issue(
                "limit",
                &labels.for_operation(&op.id, message),
                json!({"op":op.id,"field":field}),
            );
            if !outcome["fix"].is_null() {
                blocker["fix"] = outcome["fix"].clone();
            } else if !param["suggested"].is_null() {
                blocker["fix"] = json!({
                    "label":format!("Use calculated {field}"),
                    "patch":{"op":op.id,"params":{field:{"source":"calc"}}}
                });
            }
            blockers.push(blocker);
        }
    }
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
            Some("warning") => "warning",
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
    if op.enabled && matches!(status, "noTool" | "refused" | "uncertain" | "blocked") && !invalid {
        let mut blocker = issue(
            match status {
                "noTool" => "tool",
                "uncertain" => "verification",
                _ if outcome["issue"] == "limit" => "limit",
                _ => "operation",
            },
            &labels.for_operation(
                &op.id,
                reason.unwrap_or("Review the operation before posting"),
            ),
            json!({"op":op.id}),
        );
        if !outcome["fix"].is_null() {
            blocker["fix"] = outcome["fix"].clone();
        }
        blockers.push(blocker);
    }
    let chip_load_unit = match calculated["operation_kind"].as_str() {
        Some("thread_mill" | "bore") => "mm/tooth",
        Some("drilling" | "spot" | "tapping") => "mm/rev",
        _ if matches!(kind, "drill" | "peck" | "spot" | "tap") => "mm/rev",
        _ => "mm/tooth",
    };
    let mut readouts = if invalid || op.readouts.is_null() {
        readouts(
            profile,
            &draft.settings,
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
            ("mrr", 100.),
            ("powerKw", 100.),
            ("powerPct", 10.),
        ] {
            if let Some(value) = values.get_mut(key) {
                round_quantity(value, scale);
            }
        }
        values
    };
    if kind == "tap"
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
    readouts["chipLoadUnit"] = json!(chip_load_unit);
    for (key, param) in &mut params {
        let scale = match unit(key) {
            "mm/min" if kind == "tap" && matches!(key.as_str(), "feed" | "plunge") => 10_000.,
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
        || !op.overrides.is_empty()
        || edit.is_some_and(|edit| {
            edit.name.is_some()
                || edit.kind.is_some()
                || edit.targets.is_some()
                || edit.tool_id.is_some()
                || edit.duplicate_of.is_some()
                || !edit.params.is_empty()
        });
    let calculation_notes = calculated["notes"].as_array().map(|notes| {
        notes
            .iter()
            .filter_map(Value::as_str)
            .map(|note| labels.text(note))
            .collect::<Vec<_>>()
    });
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
                .and_then(|id| tool_entry(&draft.engine, id));
            let mut params = client_params(&region.params);
            if let Some(stickout) = params.get_mut("stickout")
                && let Some(tool) = tool
            {
                explain_stickout(stickout, tool, None);
            }
            json!({"id":region.id,"name":region.name,"status":region.status,
            "reason":region.reason.as_deref().map(|reason| labels.text(reason)),
            "toolId":region.tool,"toolDescription":tool.map(tool_description),
            "toolNumber":tool.and_then(|tool| tool["number"].as_u64()),
            "rpm":region.spindle_rpm,"feed":region.feed_mm_min,"plunge":region.plunge_mm_min,
            "params":params,
            "calculationNotes":region.calculation_notes.iter().map(|note| labels.text(note)).collect::<Vec<_>>()})
        })
        .collect::<Vec<_>>();
    let operation_tools = op
        .tool_ids
        .iter()
        .map(|id| {
            let tool = tool_entry(&draft.engine, id);
            json!({"toolId":id,"toolDescription":tool.map(tool_description),
                "toolNumber":tool.and_then(|tool| tool["number"].as_u64())})
        })
        .collect::<Vec<_>>();
    json!({"id":op.id, "n":n, "kind":kind, "name":name, "enabled":op.enabled, "edited":edited,
        "status":status, "reason":reason.map(|reason| labels.text(reason)), "toolId":tool_id,
        "toolDescription":description, "toolNumber":tool["number"], "toolSource":tool_source, "time":time,
        "targets":targets, "resolvedTargets":resolved_targets, "params":params, "readouts":readouts, "calculationNotes":calculation_notes,
        "tools":operation_tools, "regions":regions, "skippedFeatures":skipped_features,
        "tabPreview":outcome.get("tabPreview"),
        "strategyChange":calculated["holeStrategyNote"].as_str().map(|note| labels.text(note)),
        "breakthrough":calculated.get("breakthrough"),
        "edgeNotes":geometry::chamfer_edge_notes(geometry, op, outcome)})
}

fn explain_stickout(param: &mut Value, tool: &Value, engine_source: Option<&str>) {
    let source = engine_source.or_else(|| param["source"].as_str());
    if source == Some("calc")
        && let Some(configured) = tool["stickout"].as_f64()
        && let Some(effective) = param["value"].as_f64()
        && rounded(effective, 100.) < rounded(configured, 100.)
    {
        param["catalogValue"] = json!(rounded(configured, 100.));
    }
}

fn missing_tool(reason: &str) -> bool {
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
        let effective = &calculated["fixtureParams"]["floor_z_mm"];
        let floor = effective.get("value").unwrap_or(&geometry["floor_z"]);
        if let Some(total) = subtract(&setup["stock"]["max"][2], floor) {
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
    if matches!(op.kind.as_str(), "tap" | "thread") {
        add("thread", &geometry["spec"], "auto");
    }
    if let Some(engine_params) = op.params.as_object() {
        params.extend(client_params(engine_params));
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
            && let Some(raw) = native_param(&op.kind, key).and_then(|key| op.overrides.get(key))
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
        if native == "tool" {
            continue;
        }
        if native == "tabs" {
            let tabs = &tag["value"];
            let source = tag["source"].as_str().unwrap_or("auto");
            params.insert(
                "holdingTabs".into(),
                parameter(json!(tabs.is_object()), source, ""),
            );
            for (key, native) in [
                ("tabCount", "count"),
                ("tabWidth", "width"),
                ("tabHeight", "height"),
                ("tabPlacement", "placement"),
                ("tabPositions", "positions"),
            ] {
                if let Some(value) = tabs.get(native) {
                    params.insert(key.into(), parameter(value.clone(), source, unit(key)));
                }
            }
            if tabs.get("count").is_none()
                && let Some(positions) = tabs["positions"].as_array()
            {
                params.insert(
                    "tabCount".into(),
                    parameter(json!(positions.len()), "calc", unit("tabCount")),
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
    chip_load_unit: &str,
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
        let divisor = if chip_load_unit == "mm/rev" {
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
        .map(|(power, limit)| rounded(power / limit * 100., 10.));
    json!({"chipLoad":chip_load.map(|value| rounded(value, 10_000.)),
        "surfaceSpeed":surface_speed.map(|value| rounded(value, 100.)),
        "mrr":mrr.map(|value| rounded(value, 100.)),
        "powerKw":power.map(|value| rounded(value, 100.)), "powerPct":percent})
}

#[derive(Clone, Copy, Default)]
pub(crate) struct OperationMotionSummary {
    cutting: f64,
    rapids: f64,
    ramps: f64,
    linking: f64,
    tool_change: f64,
    tool_changes: u64,
    dwell: f64,
    z_min: Option<f64>,
    rapid_z: Option<f64>,
    arc_feed: ArcFeedSummary,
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

pub(crate) fn operation_motion_summary(
    planned: &Planned,
    profile: &Value,
) -> HashMap<String, OperationMotionSummary> {
    let rapid = profile["rapid"].as_f64();
    let tool_change_seconds = profile["toolChangeSeconds"].as_f64().unwrap_or(0.);
    let tool_changes =
        planned.effective_post_options.tool_change_policy == ToolChangePolicy::Machine;
    let mut summaries = HashMap::<_, OperationMotionSummary>::new();
    let mut cutter_diameters = HashMap::new();
    for setup in &planned.programs {
        let tolerance = setup.program.machine.tolerance_mm;
        let mut position = setup.program.initial_position_mm;
        let mut active_tool = None;
        let mut active_operation = None;
        let mut pending_changes = 0;
        for event in &setup.program.events {
            let motion = match event {
                Event::ToolChange {
                    tool,
                    number,
                    length_register,
                    position_after_mm,
                } if tool_changes => {
                    let assignment = (tool.as_str(), *number, *length_register);
                    let distance_squared = position
                        .iter()
                        .zip(position_after_mm)
                        .map(|(old, next)| (old - next).powi(2))
                        .sum::<f64>();
                    // The post skips a repeated assignment at the same tip position.
                    if active_tool != Some(assignment) || distance_squared > tolerance.powi(2) {
                        pending_changes += 1;
                        active_tool = Some(assignment);
                        position = *position_after_mm;
                    }
                    continue;
                }
                Event::Dwell { seconds } => {
                    if let Some(operation) = active_operation {
                        summaries.entry(operation).or_default().dwell += seconds;
                    }
                    continue;
                }
                Event::Motion { motion } => motion,
                _ => continue,
            };
            let operation = motion.operation.as_str();
            active_operation = Some(operation);
            position = motion.curve.end();
            let summary = summaries.entry(operation).or_default();
            summary.tool_changes += pending_changes;
            summary.tool_change += pending_changes as f64 * tool_change_seconds;
            pending_changes = 0;
            let Ok(curve) = motion.curve.prepare(tolerance) else {
                continue;
            };
            if !matches!(motion.curve, Curve::Line { .. }) {
                let diameter = cutter_diameters
                    .entry(motion.tool.as_str())
                    .or_insert_with(|| {
                        tool_entry(&planned.job, &motion.tool)
                            .and_then(|tool| tool["diameter"].as_f64())
                    });
                if let Some(diameter) = *diameter {
                    summary.arc_feed.record(motion, &curve, diameter, tolerance);
                }
            }
            if let Some(feed) = motion.feed_mm_min.or(rapid).filter(|f| *f > 0.) {
                let seconds = curve.length_mm() / feed * 60.;
                match motion.kind {
                    MoveKind::Cut | MoveKind::Tap | MoveKind::Thread => summary.cutting += seconds,
                    MoveKind::Plunge | MoveKind::EntryRamp => summary.ramps += seconds,
                    MoveKind::Lead if (position[2] - motion.curve.start()[2]).abs() > tolerance => {
                        summary.ramps += seconds;
                    }
                    MoveKind::Rapid | MoveKind::Shift if motion.feed_mm_min.is_none() => {
                        summary.rapids += seconds;
                    }
                    MoveKind::Rapid
                    | MoveKind::Shift
                    | MoveKind::Lead
                    | MoveKind::Link
                    | MoveKind::Retract => {
                        summary.linking += seconds;
                    }
                }
            }
            if matches!(
                motion.kind,
                MoveKind::Cut
                    | MoveKind::Lead
                    | MoveKind::Plunge
                    | MoveKind::EntryRamp
                    | MoveKind::Tap
                    | MoveKind::Thread
            ) {
                let z = curve.bounds().min[2];
                summary.z_min = Some(summary.z_min.map_or(z, |previous| previous.min(z)));
            }
            if motion.kind.is_rapid() {
                let z = motion.curve.end()[2];
                summary.rapid_z = Some(summary.rapid_z.map_or(z, |previous| previous.max(z)));
            }
        }
    }
    summaries
        .into_iter()
        .map(|(id, summary)| (id.to_owned(), summary))
        .collect()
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
    if op.kind == "holes" {
        return match calculated["operation_kind"].as_str() {
            Some("bore") => "bore",
            Some("tapping") => "tap",
            Some("drilling") if calculated["peck_mm"].as_f64().is_some_and(|peck| peck > 0.) => {
                "peck"
            }
            _ => "drill",
        };
    }
    display_kind_id(&op.kind)
}

fn display_kind_id(kind: &str) -> &str {
    match kind {
        "roughing" => "rough3d",
        "rest_pocket" => "rest",
        "rest_rough" => "restRough",
        "flat_finish" => "flatFinish",
        "parallel_finish" => "parallel",
        "waterline_finish" => "waterline",
        "scallop_finish" => "scallop",
        "thread" => "threadMill",
        "wall_finish" => "wallFinish",
        "outside_profile" => "contour",
        "edge_chamfer" => "chamfer",
        _ => kind,
    }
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
    match kind {
        "facing" => "Face stock".into(),
        "rough3d" => "3D roughing".into(),
        "parallel" => "Parallel finish".into(),
        "waterline" => "Waterline finish".into(),
        "scallop" => "Scallop finish".into(),
        "contour" => "Contour: outside".into(),
        "wallFinish" => "Finish walls".into(),
        "flatFinish" => "Flat finish".into(),
        "threadMill" => "Thread mill".into(),
        "chamfer" => "Chamfer / deburr".into(),
        "counterbore" | "bore" | "drill" | "peck" => {
            let name = match (kind, geometry["kind"].as_str()) {
                ("counterbore", _) | ("bore", Some("counterbore")) => "Counterbore",
                ("bore", _) => "Helical bore",
                _ => "Drill",
            };
            match geometry["diameter"].as_f64() {
                Some(dia) => format!("{name} Ø{} mm", rounded(dia, 100.)),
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
        "passAngle" | "angle" | "slopeMin" | "slopeMax" | "drillPointAngle" => "°",
        "stepoverPct" | "radialEngagementPct" => "%",
        "finishPasses" | "passes" | "springPasses" | "radialPasses" => "passes",
        "tabCount" => "tabs",
        "stickout" | "clearance" | "retract" | "lead" | "stepdown" | "stepover" | "peck"
        | "depth" | "totalDepth" | "breakthrough" | "retractR" | "leave" | "leaveWalls"
        | "leaveFloors" | "finishStepdown" | "scallopHeight" | "chamferWidth" | "tipOffset"
        | "tabWidth" | "tabHeight" | "floorZ" | "floor_z_mm" | "depthZ" | "pitch"
        | "leadInSize" | "leadOutSize" | "profileStart" | "holeEntryZ" | "boreEntryZ"
        | "modelBoreEndZ" | "modelBoreDepth" | "modelTipLimitZ" | "drillTipLength"
        | "drillTipZ" | "drillDepth" | "fullDiameterDepth" => "mm",
        _ => "",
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

    #[test]
    fn repeated_blockers_keep_their_witnesses_and_separate_other_operations() {
        let issues = (1..=5).map(|id| {
            let op = if id == 5 { "second" } else { "first" };
            issue(
                "holder",
                "Holder contacts clamp",
                json!({"op":op, "problem":id}),
            )
        });
        let groups = group_blockers(issues.collect());
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0]["count"], 4);
        assert_eq!(
            groups[0]["targets"],
            json!(
                (1..=4)
                    .map(|id| json!({"op":"first","problem":id}))
                    .collect::<Vec<_>>()
            )
        );
        assert_eq!(groups[1]["target"], json!({"op":"second","problem":5}));
    }

    #[test]
    fn operation_view_rounds_display_fields_without_changing_native_values() {
        let draft = Draft::new("part.step", "");
        let op = Operation {
            kind: "roughing".into(),
            calculated: Some(json!({
                "spindle_rpm":8091.81, "feed_mm_min":2548.90, "stepdown_mm":4.12459,
                "radial_engagement_pct":27.34, "chipload_mm":0.00345,
            })),
            ..Operation::default()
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
        assert_eq!(
            view["targets"]["features"],
            json!(["pockets:3.4", "fillets:7"])
        );
    }

    #[test]
    fn refusal_uses_authored_op_name_and_cutter_description_in_prose() {
        use crate::draft::OpEdit;

        let mut draft = Draft::new("part.step", "");
        let id = "099b0bb0-3a35-4d6d-be71-70440d9cd175";
        let operation = Operation {
            id: id.into(),
            kind: "holes".into(),
            ..Operation::default()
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
        assert_eq!(blockers[0]["text"], reason);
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
}
