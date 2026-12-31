//! The workbench snapshot and reference data for the section 8 API.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chipwise_cam::{
    Coolant, Job, JobPreferences, NO_TOOLPATHS, Operation, Part, Planned, feature_groups,
    spec::{self, ChipLoadUnit, settings as fields},
};
use chipwise_geom::FaceId;
use chipwise_sim::motion::Timing;
use chipwise_toolpath::{MachineEvent, MoveKind, Span};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{
    draft::{
        Draft, client_param, flat_finish_param_max, flat_finish_range_error, has_targets,
        native_param, param_error,
    },
    geometry,
    program::PlaybackProgram,
    setup_context::SetupContext,
};

mod calculator_notes;
mod collision_clock;
pub(crate) mod cut_outcome;
mod diagnostics;
mod machining_target;
mod plan_warnings;
mod refusal;
pub(crate) use refusal::{ENTRY_ADVICE, entry_detail, pattern_entry_advice};
mod row_trace;
pub(crate) use chipwise::config::catalog::{
    display_kind, libraries, operation_display_name, rounded, rows, title, tool_description,
    tool_entry, tool_views, unit,
};
pub(crate) use diagnostics::{DiagnosticLabels, motion_message};
pub(crate) use machining_target::machining_target;
pub(crate) use row_trace::RowStore;
use row_trace::{RowContext, RowInputs};

/// Read the cylinder the planner placed in this work frame. A suggested
/// rotary line alone does not establish where the work offset really is.
fn chuck_centreline(setup: &Value, profile: &Value) -> Option<String> {
    let axis = profile["rotaryAxes"][0].as_str()?;
    let (normal, zero) = match axis {
        "A" => ([1, 2], "Y0 Z0"),
        "B" => ([0, 2], "X0 Z0"),
        "C" => ([0, 1], "X0 Y0"),
        _ => return None,
    };
    let chuck = rows(&setup["fixtures"]).find(|item| item["id"] == "chuck")?;
    for end in ["start", "end"] {
        for i in normal {
            if chuck["cylinder"][end][i].as_f64()?.abs() > 1e-6 {
                return None;
            }
        }
    }
    Some(format!("{zero} on the {axis} centreline"))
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
    let verification =
        verification.filter(|value| !stale && value["rev"] == rev && value["current"] == true);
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
    let preferences = draft.operation_preferences().ok();
    let context = RowContext {
        settings: &draft.settings,
        preferences: preferences.as_ref(),
        profile,
        labels: &labels,
    };
    let row_store = row_store.filter(|store| store.is_enabled());
    let context_key = row_store.map(|_| context.key());
    let mut blockers = Vec::new();
    let mut notes = Vec::new();
    let mut n = 0;
    let job = &draft.engine;
    let surface_faces = part
        .filter(|_| {
            job.operations.iter().any(|op| {
                feature_groups::surface_roles(op.kind).contains(&feature_groups::SurfaceRole::Avoid)
            })
        })
        .and_then(|part| feature_groups::surface_faces(part).ok());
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
                            .find(|outcome| outcome["id"] == op.id && outcome["setup"] == setup.id)
                    });
                    // A saved operation that did not load has no plan outcome.
                    let unloaded = (outcome.is_none() && op.status.as_deref() == Some("refused"))
                        .then(|| json!({"id":op.id, "status":"refused", "reason":op.reason}));
                    // Old times can stay visible during replanning. Old resolved
                    // faces and loops cannot become editable picks on the new
                    // revision (in particular just after clearing a face set).
                    let geometry = rows(&native["operations"])
                        .filter(|_| !stale)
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
                    // Surface eligibility belongs to the imported model even if
                    // planning is refused or disabled. Read the current part
                    // outside the reusable row, whose key has no import identity.
                    if !working
                        && let Some(available) = &surface_faces
                        && feature_groups::surface_roles(op.kind).contains(&feature_groups::SurfaceRole::Avoid)
                    {
                        let machine_over_openings = view["params"][fields::MACHINE_OVER_OPENINGS.client]["value"]
                            .as_bool()
                            .unwrap_or(fields::MACHINE_OVER_OPENINGS_DEFAULT);
                        view["geometryGroups"] =
                            json!(surface_geometry_groups(op, geometry, available, machine_over_openings));
                    }
                    // Attach evidence after rendering so cached wording cannot carry
                    // a previous revision's witness into the current operation.
                    // A row can be reused even when the stock that determines a
                    // bore's exit has changed. Get its target from this plan only.
                    // Verification errors do not invalidate the planned operation.
                    if !stale && !working && op.enabled
                        && let Some(result) = planned.and_then(|plan| plan.outcome(&setup.id, &op.id))
                    {
                        if let Some(readout) = result.intent.and_then(machining_target) {
                            view["readouts"]["machiningTarget"] = readout;
                        }
                        if view["status"] == "generated" {
                            show_scallop_height(&mut view, &op.readouts["scallopHeight"]);
                            if op.kind == spec::OpKind::GuidedFinish {
                                show_guided(&mut view, &op.readouts["guided"]);
                            }
                        }
                        if let Some(cuts) = result.omitted.filter(|cuts| !cuts.is_empty())
                            && let gaps = &mut view["readouts"]["cutOmissions"]
                            && let Some(summary) = cut_outcome::omitted_text(gaps)
                        {
                            gaps["summary"] = json!(summary);
                            gaps["intervals"] = json!(cut_outcome::intervals(cuts));
                        }
                    }
                    if stale && let Some(fields) = view["readouts"].as_object_mut() {
                        fields.remove("cutOmissions");
                    }
                    if !stale && view["switchedOff"].is_string() && outcome.and_then(|row| row.planning_finding.as_ref()).is_some_and(|finding| finding.code.as_str() == "plan.no_strategy") {
                        view["switchedOff"] = json!("No strategy available yet.");
                    }
                    if !stale && view["refusal"].is_object()
                        && let Some(finding) = outcome.and_then(|row| row.planning_finding.as_ref())
                    {
                        view["refusal"]["finding"] = json!(finding.id());
                        view["refusal"]["findingCode"] = json!(finding.code);
                        view["refusal"]["class"] = json!(finding.class);
                    }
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
                        view["timing"] = json!(motion.timing);
                        // Each trimmed stretch's seconds from the toolpath's start on its clock.
                        for error in view["errors"].as_array_mut().into_iter().flatten() {
                            if let Some(t) = motion.trim_time(error) {
                                error["t"] = json!(t);
                            }
                        }
                        view["timeSharePct"] = json!(share);
                        view["dominatesTime"] = json!(share >= 35.);
                    }
                    // Each contact the path keeps is listed from its own record
                    // after rendering, so a cached row cannot carry another
                    // revision's contact, and timed on the same playback clock.
                    let contacts = outcome
                        .filter(|_| op.enabled && !working)
                        .map_or(&[][..], |row| row.retained_contacts());
                    if !contacts.is_empty() {
                        let path = planned.and_then(|plan| {
                            plan.programs
                                .iter()
                                .find(|program| program.setup == setup.id)?
                                .toolpaths
                                .iter()
                                .find(|path| path.op.0 == op.id)
                        });
                        let frame = geometry::Frame::from_setup(native).ok();
                        let mut errors = view["errors"].as_array().cloned().unwrap_or_default();
                        for contact in contacts {
                            let mut error = contact_error(contact, path, frame, &labels);
                            if !stale {
                                let evidence = chipwise_finding::FindingEvidence::from(contact);
                                error["finding"] = json!(evidence.id);
                                error["findingEvidence"] = json!(evidence);
                            }
                            if let Some(t) = motion.and_then(|motion| motion.contact_time(contact)) {
                                error["t"] = json!(t);
                            }
                            errors.push(error);
                        }
                        view["errors"] = json!(errors);
                    }
                    if let Some(outcome) = outcome.filter(|o| o.holds_collision())
                        && let Some(errors) = view["errors"].as_array()
                        && errors.len() > 1
                    {
                        view["errorSummary"] = json!(outcome.clearance_summary());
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
            let setup_motion = motion_summary.setups.get(&setup.id);
            let mut view = json!({"id":setup.id, "name":name, "side":face, "axes":setup.axes, "threeAxis":setup.three_axis, "chuck":setup.chuck,
                "rotaryReversed":setup.rotary_reversed,
                "wcs":setup.work_offset,

                "fixture":fixture, "time":time, "toolChangeTime":tool_change_time, "ops":ops,
                "playbackTime":setup_motion.map_or(0., |motion| motion.seconds),
                "timing":setup_motion.map(|motion| motion.timing),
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
                if !stale && setup.chuck.is_some()
                    && let Some(line) = chuck_centreline(native, profile)
                {
                    view["chuckCentreline"] = json!(line);
                }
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
            view["zero"] = json!({"set":true, "chosen":chosen});
            // Show the rotary line resolved for this setup.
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
        let error = motion_message(error).unwrap_or(error);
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
                note["reason"] = json!(reason);
                notes.push(note);
            }
            notes.extend(speed_limit_notes(
                setups.iter().flat_map(|setup| rows(&setup["ops"])),
            ));
            if !stale && !working {
                for setup in &setups {
                    notes.extend(rows(&setup["ops"]).filter_map(|view| vise_note(setup, view)));
                }
            }
            plan_warnings::append(
                &mut notes,
                &blockers,
                draft,
                &labels,
                &plan.job.operations,
                &plan.warnings,
            );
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
                } else if let Some(setup) = problem["setup"].as_str() {
                    target.insert("setup".into(), json!(setup));
                }
                // A snapshot can be rendered without the verification payload.
                if let Some(code) = problem["findingEvidence"]["code"]
                    .as_str()
                    .or_else(|| problem["code"].as_str())
                {
                    target.insert("findingCode".into(), json!(code));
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
    // Attach producer evidence after the row cache and omission merge.
    // A previous plan must never locate a current refusal.
    if !stale
        && !working
        && let Some(plan) = planned
    {
        attach_planning_evidence(&mut notes, &plan.operation_outcomes);
    }
    let notes = group_notes(notes);
    let (mut switched_off, mut vise_stopped) = (0, 0);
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
            "vise" => vise_stopped += count,
            _ => {}
        }
    }
    let coverage =
        json!({"leftOut":left_out_count, "switchedOff":switched_off, "viseStopped":vise_stopped});
    let lines = |causes: &[&str]| -> Vec<String> {
        causes
            .iter()
            .filter_map(|cause| {
                let count = coverage[*cause].as_u64().filter(|count| *count > 0)?;
                Some(coverage_line(cause, count))
            })
            .collect()
    };
    let unfinished = lines(&UNFINISHED);
    let coverage_notes = lines(&COVERAGE_NOTES);
    let blocked_coverage: Vec<_> = unfinished.iter().map(|line| format!("{line}.")).collect();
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
            "meshLimitMm":job.step.mesh_limit_mm,
            "meshDeflectionMm":part.and_then(|part| part.mesh["deflection_mm"].as_f64()),
            "featureCount":part.map(geometry::feature_count)},
        "settings":settings, "fixtures":draft.fixtures, "setups":setups, "surfaceFaces":surface_faces,
        "toolLibrary":draft.tool_catalog().ok().map(|library| {
            let mut tools = tool_views(&library["tools"]);
            for tool in &mut tools {
                if let Some(source) = tool.get("shop_tool_id").cloned() {
                    tool["shopToolId"] = source;
                }
                if let Some(id) = tool["id"].as_str() {
                    tool["inShopToolPool"] = json!(draft.in_shop_tool_pool(id));
                }
            }
            tools
        }),
        "readiness":{"state":state, "blockers":blockers, "notes":notes,
            "unfinished":unfinished, "coverageNotes":coverage_notes, "blockedCoverage":blocked_coverage,
            "coverage":coverage}});
    if let (Some(part), chipwise_cam::Stock::Round { axis, .. }) = (part, &job.stock) {
        view["file"]["stockBaseDiameter"] = json!({
            "axis":axis,
            "diameter":chipwise_cam::Stock::minimum_bar_diameter(part, *axis)
        });
    }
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

/// The coverage counts that keep a job from reading ready: a toolpath that
/// is switched off or not in the program. Material left does not, and is
/// not reported (Gardner, 2026-12-10): the stock view shows it.
pub(crate) const UNFINISHED: [&str; 2] = ["leftOut", "switchedOff"];

/// Coverage that is worth knowing but does not leave the job unfinished: a
/// note, which neither makes the job incomplete nor counts as a warning. A
/// vise holding a cut above the part's bottom is the ordinary one-setup job.
/// A feature no toolpath names is not said at all: roughing may well have
/// cleared it, and stock left shows in the stock view.
pub(crate) const COVERAGE_NOTES: [&str; 1] = ["viseStopped"];

/// How one of the readiness coverage counts reads.
pub(crate) fn coverage_line(cause: &str, count: u64) -> String {
    let (one, many) = match cause {
        "leftOut" => (
            "toolpath not in the program",
            "toolpaths not in the program",
        ),
        "switchedOff" => ("operation switched off", "operations switched off"),
        "viseStopped" => (
            "operation stopped above the vise",
            "operations stopped above the vise",
        ),
        _ => return format!("{count} {cause}"),
    };
    format!("{count} {}", if count == 1 { one } else { many })
}

/// Feature planning context that belongs in the snapshot. The Issues
/// list reports operation findings and uses stock evidence for actual cuts.
pub(crate) fn unlisted_feature_note(note: &Value) -> bool {
    let kind = note["kind"].as_str().unwrap_or_default();
    kind == "roughing_limit"
        || !matches!(kind, "switchedOff" | "leftOut" | "left" | "vise")
            && !spec::leaves_edges_for_hand_work(kind)
            && rows(&note["targets"]).any(|target| {
                let feature = &target["feature"];
                (feature.is_number() || feature.as_str().is_some_and(|id| !id.is_empty()))
                    && target.get("warningCode").is_none_or(|code| {
                        *code == json!(chipwise_cam::PlanWarningCode::FeatureSkipped)
                    })
            })
}

/// The plan's own readiness notes the Issues list shows. A rubbing note is a
/// calculator cause, listed only when its code is a real problem: advice such
/// as that plastic spring passes may rub carries none.
fn listed_plan_note(note: &Value, verified: bool) -> bool {
    match note["kind"].as_str() {
        Some(
            "coolant_fallback"
            | "workholding_adequacy_warning"
            | "vise_grip"
            | "chip_evacuation"
            | "finish_engagement"
            | "finish_coverage"
            | "detached_keep_out",
        ) => true,
        Some("rubbing") => serde_json::from_value::<chipwise_feeds::Cause>(note["cause"].clone())
            .is_ok_and(|cause| calculator_notes::is_problem(cause.code)),
        Some("left") => !verified,
        _ => false,
    }
}

/// The typed facts a plan note carries beside its words.
const NOTE_EVIDENCE: [&str; 7] = [
    "diagnostic",
    "reason",
    "fix",
    "workholdingFindings",
    "overhangMm",
    "coolantCause",
    "cause",
];

/// One note per tool and typed cause the spindle holds below the speed it
/// would cut at, at the first switched-on toolpath that says it.
fn speed_limit_notes<'a>(views: impl Iterator<Item = &'a Value>) -> Vec<Value> {
    let mut limited: Vec<(&Value, chipwise_feeds::Cause)> = Vec::new();
    let mut notes = Vec::new();
    for view in views.filter(|view| view["enabled"] != false) {
        for limit in rows(&view["speedLimit"]) {
            let tool = &limit["tool"];
            let Ok(cause) = serde_json::from_value::<chipwise_feeds::Cause>(limit["cause"].clone())
            else {
                continue;
            };
            let id = if tool["id"].is_null() {
                tool
            } else {
                &tool["id"]
            };
            if limited
                .iter()
                .any(|(old, measurement)| *old == id && measurement.same_measurement(&cause))
            {
                continue;
            }
            limited.push((id, cause));
            let name = match (tool["number"].as_u64(), tool["description"].as_str()) {
                (Some(n), Some(description)) => format!("T{n} {description}"),
                (None, Some(description)) => description.to_owned(),
                _ => "This tool".to_owned(),
            };
            let text = limit["cause"]["text"].as_str().unwrap_or_default();
            let mut note = issue(
                "speed_limit",
                &format!("{name}: {text}"),
                json!({"op":view["id"], "tool":tool}),
            );
            note["cause"] = limit["cause"].clone();
            notes.push(note);
        }
    }
    notes
}

fn attach_planning_evidence(notes: &mut [Value], outcomes: &[chipwise_cam::OperationOutcome]) {
    for note in notes {
        if !matches!(note["kind"].as_str(), Some("switchedOff" | "leftOut")) {
            continue;
        }
        let Some(op) = note["target"]["op"].as_str() else {
            continue;
        };
        if let Some(finding) = outcomes
            .iter()
            .find(|o| o["id"] == op)
            .and_then(|o| o.planning_finding.as_ref())
        {
            note["target"]["planningFinding"] =
                json!(chipwise_finding::FindingEvidence::from(finding));
        }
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
        // A cutter that rubs is its toolpath's, with that toolpath's fix.
        let scope = match kind.as_str() {
            "chip_evacuation" | "leftOut" | "rubbing" | "finish_engagement" | "finish_coverage"
            | "incomplete_chamfer" => note["target"]["op"].as_str(),
            "workholding_adequacy_warning" | "vise_grip" | "machine_fit" | "detached_keep_out" => {
                note["target"]["setup"].as_str()
            }
            _ => None,
        }
        .map(str::to_owned);
        // A feature family can share a display kind with a diagnostic.
        // Keep hidden coverage separate from visible warnings in that group.
        let coverage =
            note["target"]["warningCode"] == json!(chipwise_cam::PlanWarningCode::FeatureSkipped);
        groups
            .entry((kind, region, fixture, wall, scope, coverage))
            .or_default()
            .push(note);
    }
    groups
        .into_iter()
        .map(|((kind, _, fixture, _, _, _), entries)| {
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
            // Each target keeps its own evidence, whatever its words.
            let targets = entries
                .iter()
                .map(|entry| {
                    let mut target = entry["target"].clone();
                    if !same_reason {
                        target["text"] = entry["text"].clone();
                    }
                    for key in NOTE_EVIDENCE {
                        if let Some(value) = entry.get(key)
                            && target.get(key).is_none()
                        {
                            target[key] = value.clone();
                        }
                    }
                    target
                })
                .collect::<Vec<_>>();
            let mut note = json!({"kind":kind, "text":text, "target":first["target"], "count":count, "targets":targets,
                "severity":first["severity"],
                "detail":(same_reason && text != first_text).then_some(first_text)});
            for key in NOTE_EVIDENCE {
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
    let current = draft
        .setup_settings
        .get(&setup.id)
        .and_then(|values| values["vise"]["underStockClearance"].as_f64())
        .or_else(|| setup.vise.as_ref().map(|vise| vise.under_stock_clearance))
        .unwrap_or(0.);
    let gap = (raise * 2.).ceil() / 2. + current;
    // Setup edits merge vise fields. Leave jaw size, axis and grip alone.
    let vise = json!({"underStockClearance":gap, "parallels":true});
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
    if chuck.grip_on == chipwise_cam::fixtures::GripOn::ExistingBar {
        return None;
    }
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
    let preferences = draft.operation_preferences().ok();
    let context = RowContext {
        settings: &draft.settings,
        preferences: preferences.as_ref(),
        profile,
        labels,
    };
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
    let requested = saved_targets(op);
    let targets_authored = requested.is_some();
    let targets = requested.unwrap_or_else(|| json!({}));
    let resolved_targets = (!geometry.is_null()).then(|| {
        let mut resolved = geometry_targets(geometry);
        // A query's current result must never become its next set of seeds.
        for key in ["axialSites", "axialOmissions"] {
            if geometry[key].is_array() {
                resolved[key] = geometry[key].clone();
            }
        }
        if let Some(scope) = op.kind.spec().targets.feature_scope()
            && targets["filter"] == scope.as_str()
            && !working
            && op.enabled
            && geometry.get("refusal").is_none()
        {
            describe_feature_scope(&mut resolved, scope, geometry);
        }
        resolved
    });
    let tool_id = edit
        .and_then(|edit| edit.tool_id.as_deref())
        .or_else(|| op.overrides.get("tool").and_then(Value::as_str))
        .or_else(|| calculated["tool"].as_str());
    let tool = tool_id.and_then(|id| input.tool(id)).unwrap_or(&empty);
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
        "unset"
    };

    // Values derived from other settings read them as planned, with this
    // view's edits, so an edit that changes the default it implies, as wear
    // compensation does the lead's, shows that default.
    let edited = edit.filter(|edit| !edit.params.is_empty()).map(|edit| {
        let mut edited = op.clone();
        for (key, value) in &edit.params {
            if let Some(native) = native_param(op.kind.as_str(), client_param(key)) {
                edited.overrides.insert(native.into(), value.clone());
            }
        }
        edited
    });
    let display_op = edited.as_ref().unwrap_or(op);
    let contour = op.kind == spec::targets::OUTSIDE_PROFILE;
    let wall_contour = contour && chipwise_cam::engine::contour_is_wall_bounded(geometry);
    let tolerance = settings["simulation"]["tolerance"]
        .as_f64()
        .unwrap_or(chipwise_cam::DEFAULT_FINISH_TOLERANCE_MM);
    let side = display_op
        .overrides
        .get(fields::SIDE.native)
        .unwrap_or(&Value::Null);
    let exterior_roughing = contour
        && !wall_contour
        && chipwise_cam::engine::contour_supports_radial_roughing(geometry, side, tolerance);
    let native_tabs = display_op
        .overrides
        .get(fields::TABS.native)
        .filter(|tabs| tabs.is_object());
    let tab_edit = |field: &spec::Setting| edit.and_then(|edit| edit.params.get(field.client));
    let tabs_enabled = tab_edit(&fields::TABS)
        .and_then(Value::as_bool)
        .unwrap_or(native_tabs.is_some());
    let tab_placement = tab_edit(&fields::TAB_PLACEMENT)
        .or_else(|| native_tabs.and_then(|tabs| tabs.get(fields::TAB_PLACEMENT.native)))
        .and_then(Value::as_str)
        .unwrap_or_else(|| {
            if native_tabs.is_some_and(|tabs| tabs.get(fields::TAB_SPACING.native).is_some()) {
                "spacing"
            } else {
                "auto"
            }
        });
    let inactive = |key: &str| {
        if fields::HOLDING_TABS[1..]
            .iter()
            .any(|known| known.client == key)
        {
            return !tabs_enabled
                || match key {
                    key if key == fields::TAB_COUNT.client => {
                        !matches!(tab_placement, "auto" | "evenly" | "auto evenly")
                    }
                    key if key == fields::TAB_SPACING.client => tab_placement != "spacing",
                    key if key == fields::TAB_POSITIONS.client => {
                        !matches!(tab_placement, "positions" | "pick" | "typed")
                    }
                    _ => false,
                };
        }
        let Some(field) = fields::by_client(key) else {
            return false;
        };
        chipwise_cam::authoring::inactive_finish_parameter(display_op, field)
            || chipwise_cam::authoring::inactive_pass_parameter(
                display_op,
                field,
                geometry["wall_stock_preparation"] == true,
                exterior_roughing,
            )
    };
    let mut params = calculated_params(
        display_op,
        input.stock,
        geometry,
        calculated,
        tool,
        context.preferences,
    );
    // Disabled drafts have no computed cut yet. Show the actual copied
    // recipe immediately, without resolving a tool or inferring a target.
    if let Some(recipe) = op.recipe {
        for (field, value) in [
            (&fields::SPINDLE_RPM, recipe.rpm),
            (&fields::FEED, recipe.feed),
            (&fields::PLUNGE, recipe.plunge),
            (
                &fields::STEPDOWN,
                recipe.pass_depth(flat_finish_stock_limits),
            ),
            (&fields::STEPOVER, recipe.stepover),
        ] {
            if native_param(op.kind.as_str(), field.client).is_some()
                && !(client_display.feed_from_pitch && matches!(field.client, "feed" | "plunge"))
            {
                params
                    .entry(field.client)
                    .or_insert_with(|| parameter(json!(value), "recipe", unit(field.client)));
            }
        }
    }
    // Tool selection already has dedicated ID, source and description fields.
    // Keeping the native tool parameter here leaks the ID into report overrides.
    params.remove("tool");
    if let Some(max) = crate::draft::operation_stickout_max(
        settings,
        input.stickout_cap,
        (!tool.is_null()).then_some(tool),
    ) && let Some(stickout) = params.get_mut(fields::STICKOUT.client)
    {
        stickout["max"] = json!(max);
    }
    if let Some(coolant) = settings["coolant"].as_str().filter(|mode| *mode != "auto") {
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

    let contact_band = show_height_pins(&mut params, display_op);

    if flat_finish_stock_limits {
        let refused_field =
            if outcome["status"] == "refused" && outcome["diagnostic"]["code"] == "finish_stock" {
                match outcome["diagnostic"]["finishStockLimit"].as_str() {
                    Some("depth") => Some("stepdown"),
                    Some("width" | "equivalentWidth") => Some("stepover"),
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
            Some("width" | "equivalentWidth") => Some("stepover"),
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
    let invalid_fields = || {
        params
            .iter()
            .filter(|(field, param)| param["valid"] == false && !inactive(field))
    };
    let invalid = invalid_fields().next().is_some();
    if op.enabled && !working && selection_issues.is_empty() {
        for (field, param) in invalid_fields() {
            let message = param["message"]
                .as_str()
                .unwrap_or("Review the operation limit");
            let mut note = left_out(labels, &op.id, message, json!({"op":op.id,"field":field}));
            if !outcome["fix"].is_null() {
                note["fix"] = outcome["fix"].clone();
            } else if !param["suggested"].is_null() {
                note["fix"] = json!({
                    "label":format!("Reset {field} to default"),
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
            Some("refused") if outcome["diagnostic"]["code"] == "no_tool" => "noTool",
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
    let mut heights_readout = op.readouts[spec::heights::KEY].clone();
    if working || heights_readout.is_null() || !op.enabled {
        heights_readout = Value::Null;
        edited
            .as_ref()
            .unwrap_or(op)
            .describe_height_defaults(&Value::Null, &mut heights_readout);
    }
    if let Some(contact) = contact_band {
        heights_readout["contactBand"] = contact;
    }
    // A heights readout alone does not replace the calculated readouts.
    let only_heights = op
        .readouts
        .as_object()
        .is_some_and(|values| values.keys().all(|key| key == spec::heights::KEY));
    let mut readouts = if invalid || op.readouts.is_null() || only_heights {
        readouts(profile, settings, calculated, tool, &params, chip_load_unit)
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
    if invalid {
        for key in ["selectionFrame", "toolFits"] {
            if let Some(value) = op.readouts.get(key) {
                readouts[key] = value.clone();
            }
        }
    }
    // A bore's model works at the contour. Show the programmed tool-center
    // feeds separately, before rounding the editable fields for display.
    if status == "generated"
        && calculated_kind == Some("bore")
        && let Some(rpm) = params.get("rpm").and_then(|p| p["value"].as_f64())
        && let Some(feed) = params.get("feed").and_then(|p| p["value"].as_f64())
    {
        readouts["programmedSpindleRpm"] = json!(rpm.round());
        readouts["borePasses"] = json!({"boring":{"feedMmMin": feed}});
        if let Some(ramp) = params.get("plunge").and_then(|p| p["value"].as_f64())
            && ramp != feed
        {
            readouts["borePasses"]["ramp"] = json!({"feedMmMin": ramp});
        }
    }
    if !heights_readout.is_null() {
        let mut heights = heights_readout;
        // The indexed roughing plane is the programmed limit, normally
        // the axis. The deepest cut can sit higher by the floor allowance.
        if op.kind == spec::targets::ROUGHING
            && geometry["roughing_region"].is_null()
            && op.readouts["rotaryIndex"]["A"].is_number()
            && heights["levels"].is_object()
            && let Some(floor) = op.params[fields::FLOOR_Z.native]["value"].as_f64()
        {
            heights["levels"]["bottomLimit"] = json!(floor);
        }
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
    let geometry_groups = if !working && op.enabled {
        operation_geometry_groups(op, geometry, &params)
    } else {
        Vec::new()
    };
    for (key, param) in &mut params {
        if fields::by_client(key).is_some_and(|field| field.exact_number) {
            continue;
        }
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
        || op.targets.is_some()
        || !op.group_overrides.is_empty()
        || edit.is_some_and(|edit| {
            edit.name.is_some()
                || edit.kind.is_some()
                || edit.tool_id.is_some()
                || edit.duplicate_of.is_some()
                || !edit.params.is_empty()
        });
    // The calculator's typed causes are warnings only when they are a real
    // problem; how a number was worked out and general advice are not
    // shown. An over-limit selection or a failed calculation is a warning.
    let limit_note = op.readouts["calculationNote"].as_str();
    let causes = calculator_notes::causes(calculated);
    let notes = calculated["notes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    let mut calculation_notes =
        calculator_notes::warnings(notes, &causes, calculator_notes::declined(calculated))
            .into_iter()
            .map(|note| labels.text(note))
            .collect::<Vec<_>>();
    if let Some(note) = limit_note.map(|note| labels.text(note))
        && !calculation_notes
            .iter()
            .any(|known| note.contains(known.trim_end_matches('.')))
    {
        calculation_notes.push(note);
    }
    let calculation_notes = (!calculation_notes.is_empty()).then_some(calculation_notes);
    // A spindle too slow for the material is the machine's, not this
    // toolpath's: the job notes say it once per tool and cause, each with
    // the tool whose calculation it is.
    let tool_identity = |id: Option<&str>| {
        let tool = id.and_then(|id| input.tool(id));
        json!({"id":id, "number":tool.and_then(|tool| tool["number"].as_u64()),
            "description":tool.map(tool_description)})
    };
    let calculated_tool = calculated["tool"].as_str().or(tool_id);
    let mut speed_limit = Vec::new();
    let all_causes =
        causes
            .iter()
            .map(|cause| (calculated_tool, cause))
            .chain(op.regions.iter().flat_map(|region| {
                let tool = region.tool.as_deref();
                region
                    .calculation_causes
                    .iter()
                    .map(move |cause| (tool, cause))
            }));
    for (tool, cause) in all_causes.filter(|(_, cause)| calculator_notes::spindle(cause.code)) {
        let entry = json!({"tool":tool_identity(tool), "cause":cause});
        if !speed_limit.contains(&entry) {
            speed_limit.push(entry);
        }
    }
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
            let tool = region.tool.as_deref().and_then(|id| input.tool(id));
            let region_declined = region.feed_mm_min.is_none() && region.spindle_rpm.is_none();
            json!({"id":region.id,"name":region.name,"status":region.status,
            "reason":region.reason.as_deref().map(|reason| labels.text(reason)),
            "toolId":region.tool,"toolDescription":tool.map(tool_description),
            "toolNumber":tool.and_then(|tool| tool["number"].as_u64()),
            "rpm":region.spindle_rpm,"feed":region.feed_mm_min,"plunge":region.plunge_mm_min,
            "params":client_params(&region.params),
            "calculationNotes":calculator_notes::warnings(
                    region.calculation_notes.iter().map(String::as_str),
                    &region.calculation_causes,
                    region_declined,
                )
                .into_iter()
                .map(|note| labels.text(note))
                .collect::<Vec<_>>()})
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
    // Saved/calculated readouts cannot supply the current plan's objective.
    if let Some(fields) = readouts.as_object_mut() {
        fields.remove("machiningTarget");
        fields.remove("cutOmissions");
        fields.remove("chamferNotes");
        fields.remove("scallopHeight");
        fields.remove("guided");
    }
    let report = spec::operation_report(kind);
    let mut view = json!({"id":op.id, "n":Value::Null, "kind":kind, "name":name, "enabled":op.enabled, "edited":edited,
        "status":status, "reason":reason.map(|reason| labels.text(reason)), "toolId":tool_id,
        "toolDescription":description, "toolNumber":tool["number"], "toolSource":tool_source, "toolTypes":op.selectable_tool_types(), "recipe":op.recipe, "time":Value::Null,
        "targets":targets, "targetsAuthored":targets_authored, "resolvedTargets":resolved_targets, "params":params, "readouts":readouts, "calculationNotes":calculation_notes,
        "geometryGroups":geometry_groups, "groupOverrides":op.group_overrides,
        "speedLimit":speed_limit,
        "tools":operation_tools, "regions":regions, "skippedFeatures":skipped_features,
        "edgeNotes":if working { Vec::new() } else { geometry::chamfer_edge_notes(geometry, op, outcome) },
        "holeCycle":report.hole_cycle, "depthIsLength":report.depth_is_length,
        "profilesContour":report.profiles_contour});
    if contour && geometry.is_object() {
        let mode = if wall_contour { "wall" } else { "profile" };
        // An independent guide needs the operation side only if neither
        // the chain nor a picked wall already supplies one. Send the
        // dependency, so a pending side edit can satisfy it immediately.
        let needs_side = geometry["regions"]
            .as_array()
            .map_or(std::slice::from_ref(geometry), Vec::as_slice)
            .iter()
            .any(|region| {
                region.get("guide_profile").is_some()
                    && region["chain_side"].is_null()
                    && !matches!(region["guide_side"].as_str(), Some("inside" | "outside"))
            });
        view["inspectorContext"] = json!({
            "contourMode":mode, "needsContourSide":needs_side,
            "contourRoughing":wall_contour || exterior_roughing,
        });
    }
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
        && (matches!(outcome["status"].as_str(), Some("refused" | "unavailable"))
            || outcome["diagnostic"]["code"] == "breakthrough_fixture")
    {
        view["refusal"] = refusal::refusal(outcome, kind, labels);
        let scallop_height = &fields::SCALLOP_HEIGHT;
        if outcome["diagnostic"]["code"] == "invalid_option"
            && native_param(op.kind.as_str(), scallop_height.client).is_none()
            && (op.overrides.contains_key(scallop_height.native)
                || op.overrides.contains_key(scallop_height.client))
            && let Some(actions) = view["refusal"]["actions"].as_array_mut()
        {
            actions.push(json!({
                "label":"Clear saved Scallop height",
                "patch":{"reset":[scallop_height.client]},
            }));
        }
        if let Some(action) = &input.fixture_action {
            if let Some(actions) = view["refusal"]["actions"].as_array_mut() {
                actions.insert(0, action.clone());
            }
        }
    }
    // Collisions on a path the planner still made: the path stays, each
    // collision is one plain line with where and when it happens.
    if op.enabled && !working {
        // Only the current planner can identify rejected pieces. A refusal
        // may still locate a gap even though there is no path to replay.
        if matches!(status, "generated" | "refused" | "skipped")
            && outcome["cutOmissions"].is_object()
        {
            view["readouts"]["cutOmissions"] = outcome["cutOmissions"].clone();
        }
        if let Some(notes) = outcome["chamfer_notes"]
            .as_array()
            .filter(|v| !v.is_empty())
        {
            view["readouts"]["chamferNotes"] = json!(notes);
        }
        // Keep the complete span record beside a bounded inspector summary.
        // These are changes to requested cuts, never a residual stock alert.
        if let Some(spans) = outcome["avoidance"].as_array().filter(|v| !v.is_empty()) {
            let readouts = &mut view["readouts"];
            let mut notes = readouts["operationNotes"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            notes.extend(
                spans
                    .iter()
                    .take(3)
                    .filter_map(|span| span["text"].as_str())
                    .map(|text| json!(labels.text(text))),
            );
            if spans.len() > 3 {
                notes.push(json!(format!(
                    "{} more stretches changed to avoid contact.",
                    spans.len() - 3
                )));
            }
            readouts["operationNotes"] = json!(notes);
            readouts["avoidance"] = json!(spans);
        }
        if let Some(omission) = outcome["stockOmission"].as_str() {
            let notes = &mut view["readouts"]["operationNotes"];
            if !notes.is_array() {
                *notes = json!([]);
            }
            notes.as_array_mut().unwrap().push(json!(omission));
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
        if !errors.is_empty() {
            view["errors"] = json!(errors);
        }
        // A toolpath that planned but leaves stock it cannot reach, or one
        // skipped for having nothing it can cut, warns in one plain line.
        let warning = &outcome["stockLeft"];
        // A path on one edge can coexist with skipped portions on others.
        // Keep the path and surface the gaps on both the row and the post.
        if status == "generated"
            && let Some(first) = rows(&outcome["chamfer_notes"]).next()
        {
            let edges: BTreeSet<_> = rows(&outcome["chamfer_notes"])
                .filter_map(|note| note["edge"].as_str().filter(|s| !s.is_empty()))
                .map(|id| format!("edge-{id}"))
                .collect();
            let title = match edges.len() {
                0 => "Incomplete chamfer".to_owned(),
                1 => "Incomplete chamfer on 1 edge".to_owned(),
                n => format!("Incomplete chamfer on {n} edges"),
            };
            view["warning"] = json!({"text":title,"xyzPart":first["location"]});
            let text = first["message"]
                .as_str()
                .map_or_else(|| title.clone(), |why| format!("{title}. {why}"));
            left_out_notes.push(json!({
                "kind":"incomplete_chamfer", "severity":"warning", "text":text,
                "diagnostic":{"code":first["reason"],"at":input.first_chamfer_gap.map(|xyz|
                    json!({"frame":"setup","xyz":xyz}))},
                "target":{"op":op.id, "setup":op.setup, "edges":edges},
            }));
        } else if outcome["status"] == "planned"
            && let Some(text) = op.readouts["rotaryStop"].as_str()
        {
            // A workholding limit changes the requested band. It needs its
            // own visible warning even when the limit notes are collapsed.
            view["warning"] = json!({"text":text});
            left_out_notes.push(json!({
                "kind":"rotary_stop", "severity":"warning", "text":text,
                "target":{"op":op.id, "setup":op.setup},
            }));
        } else if let Some(text) = warning["text"].as_str() {
            view["warning"] = json!({"kind":"adaptive_coverage", "text":labels.text(text),
                "xyzPart":warning["xyzPart"], "reason":warning["reason"],
                "regions":warning["regions"], "additionalRegions":warning["additionalRegions"]});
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

fn operation_geometry_groups(
    op: &Operation,
    geometry: &Value,
    params: &Map<String, Value>,
) -> Vec<Value> {
    use feature_groups::{ADDITIONAL_AXIAL_STOCK, CUT_OVER_HOLES, SurfaceRole};
    let Ok(groups) = feature_groups::inspect_assignments(op.kind, geometry, &op.group_overrides)
    else {
        return Vec::new();
    };
    let read = |key: &str| {
        params
            .get(key)
            .and_then(|param| param.get("value"))
            .or_else(|| op.overrides.get(native_param(op.kind.as_str(), key)?))
    };
    let base_axial_stock = read("leaveFloors").and_then(Value::as_f64).unwrap_or(0.0);
    let inherited_opening_width = match read("openingMode").and_then(Value::as_str) {
        Some("over" | "overAndInto") => read(CUT_OVER_HOLES).and_then(Value::as_f64),
        Some("keep") => Some(0.0),
        _ => None,
    };
    groups
        .into_iter()
        .map(|mut group| {
            let saved = op.group_overrides.iter().rposition(|entry| {
                let mut faces = entry.selector.faces.clone();
                faces.sort_unstable();
                faces == group.selector.faces
            });
            let overrides =
                saved.map_or_else(Map::new, |row| op.group_overrides[row].params.clone());
            // Footprint reach has no equivalent numeric width. Only expose
            // the width editor for an active filter or an authored override.
            if inherited_opening_width.is_none() && !overrides.contains_key(CUT_OVER_HOLES) {
                group.keys.retain(|&key| key != CUT_OVER_HOLES);
            }
            let inherited: Map<_, _> = group
                .keys
                .iter()
                .filter_map(|&key| {
                    let value = match key {
                        ADDITIONAL_AXIAL_STOCK => base_axial_stock,
                        CUT_OVER_HOLES => inherited_opening_width?,
                        _ => read(key)
                            .and_then(Value::as_f64)
                            .or_else(|| feature_groups::default_value(op.kind, key))?,
                    };
                    Some((key.into(), json!(value)))
                })
                .collect();
            let mut effective = inherited.clone();
            effective.extend(overrides.clone());
            if let Some(additional) = overrides
                .get(ADDITIONAL_AXIAL_STOCK)
                .and_then(Value::as_f64)
            {
                effective.insert(
                    ADDITIONAL_AXIAL_STOCK.into(),
                    json!(base_axial_stock + additional),
                );
            }
            let shadowed = saved.filter(|_| op.kind == spec::targets::FLAT_FINISH).map_or(0, |row| {
                group
                    .selector
                    .faces
                    .iter()
                    .filter(|face| {
                        op.group_overrides[row + 1..]
                            .iter()
                            .any(|entry| entry.selector.faces.contains(face))
                    })
                    .count()
            });
            let labels: Map<_, _> = group
                .keys
                .iter()
                .filter_map(|&key| match key {
                    ADDITIONAL_AXIAL_STOCK => Some((key.into(), json!("Additional axial stock"))),
                    CUT_OVER_HOLES => Some((key.into(), json!("Maximum opening width"))),
                    _ => None,
                })
                .collect();
            json!({"selector":group.selector, "role":SurfaceRole::Machine, "label":group.label, "editableKeys":group.keys,
                "params":effective, "inherited":inherited, "overrides":overrides, "labels":labels,
                "order":saved, "shadowedFaces":shadowed})
        })
        .collect()
}

fn surface_geometry_groups(
    op: &Operation,
    geometry: &Value,
    available: &BTreeSet<FaceId>,
    machine_over_openings: bool,
) -> Vec<Value> {
    use feature_groups::{ADDITIONAL_CLEARANCE, GroupSelector, MACHINE_OVER_OPENINGS, SurfaceRole};
    use spec::params::STOCK_TO_LEAVE;

    let base = STOCK_TO_LEAVE
        .decode(op.overrides.get(STOCK_TO_LEAVE.key()))
        .or_else(|| STOCK_TO_LEAVE.decode(STOCK_TO_LEAVE.get(geometry)))
        .unwrap_or(0.0);
    let rows: Vec<_> = op
        .group_overrides
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            let mut faces = entry.selector.faces.clone();
            faces.sort_unstable();
            if faces.is_empty()
                || faces.windows(2).any(|pair| pair[0] == pair[1])
                || faces.iter().any(|face| !available.contains(face))
            {
                return None;
            }
            Some((index, entry, faces))
        })
        .collect();
    let winner_by_face: BTreeMap<_, _> = rows
        .iter()
        .flat_map(|(index, _, faces)| faces.iter().map(|face| (*face, *index)))
        .collect();
    rows.into_iter()
        .map(|(index, entry, faces)| {
            let (mut inherited, mut params, mut labels) = (Map::new(), Map::new(), Map::new());
            let mut keys = Vec::new();
            if entry.role == SurfaceRole::Avoid {
                let adjustment = entry
                    .params
                    .get(ADDITIONAL_CLEARANCE)
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                keys.push(ADDITIONAL_CLEARANCE);
                inherited.insert(ADDITIONAL_CLEARANCE.into(), json!(base));
                params.insert(ADDITIONAL_CLEARANCE.into(), json!(base + adjustment));
                labels.insert(ADDITIONAL_CLEARANCE.into(), json!("Additional clearance"));
            } else {
                let effective = entry.params.get(MACHINE_OVER_OPENINGS)
                    .and_then(Value::as_bool)
                    .unwrap_or(machine_over_openings);
                keys.push(MACHINE_OVER_OPENINGS);
                inherited.insert(MACHINE_OVER_OPENINGS.into(), json!(machine_over_openings));
                params.insert(MACHINE_OVER_OPENINGS.into(), json!(effective));
                labels.insert(
                    MACHINE_OVER_OPENINGS.into(),
                    json!(fields::MACHINE_OVER_OPENINGS.label),
                );
            }
            let shadowed = faces
                .iter()
                .filter(|face| winner_by_face[*face] != index)
                .count();
            json!({"selector":GroupSelector{faces}, "role":entry.role, "label":"Selected surfaces",
                "editableKeys":keys, "params":params, "inherited":inherited, "overrides":entry.params,
                "labels":labels, "order":index, "shadowedFaces":shadowed})
        })
        .collect()
}

fn show_guided(view: &mut Value, evidence: &Value) {
    let (Some(rows), Some(count), Some(spacing), Some(remaining)) = (
        evidence["rows"].as_u64(),
        evidence["samples"].as_u64(),
        evidence["maxSpacingMm"].as_f64(),
        evidence["maxResidualMm"].as_f64(),
    ) else {
        return;
    };
    let field = &mut view["params"][fields::STEPOVER.client];
    if !field.is_object() || field["valid"] == false {
        return;
    }
    field["resultLine"] = json!(format!(
        "{rows} rows. At {count} mesh samples the widest step was {spacing:.4} mm and the largest residual above the allowance was {remaining:.5} mm before posting."
    ));
    view["readouts"]["guided"] = evidence.clone();
}

/// Show sampled plan evidence beside the matching authored target.
fn show_scallop_height(view: &mut Value, evidence: &Value) {
    let Some(target) = evidence["targetMm"].as_f64() else {
        return;
    };
    let field = &mut view["params"][fields::SCALLOP_HEIGHT.client];
    let requested = &field["value"];
    let value = requested
        .as_f64()
        .or_else(|| requested.as_str()?.trim().parse().ok());
    if value != Some(target) || field["valid"] == false {
        return;
    }
    let sample = &evidence["sampled"];
    let mut line = if let Some(max) = sample["maxMm"].as_f64() {
        format!(
            "Sampled interior maximum {max:.6} mm on the planned drive mesh.{}",
            if max > target {
                " The interior sample exceeds the target."
            } else {
                ""
            }
        )
    } else {
        "No interior crest maximum could be estimated on the planned drive mesh.".into()
    };
    if let (Some(count), Some(stations)) = (sample["crests"].as_u64(), sample["stations"].as_u64())
    {
        line.push_str(&format!(
            " {count} of {stations} attempted transects bracketed interior crests."
        ));
    }
    if let (Some(max), Some(count)) = (sample["edgeMaxMm"].as_f64(), sample["edgeSamples"].as_u64())
    {
        line.push_str(&format!(
            " Ambiguous edge readings: {count} transects, largest raw probe difference {max:.6} mm."
        ));
    }
    if let Some(count) = sample["unbracketed"].as_u64().filter(|count| *count > 0) {
        line.push_str(&format!(" Unbracketed transects: {count}."));
    }
    if let Some(runs) = sample["unsampledRuns"].as_u64().filter(|runs| *runs > 0) {
        let count = if runs == 1 {
            "1 cutting run had".to_owned()
        } else {
            format!("{runs} cutting runs had")
        };
        line.push_str(&format!(" {count} no probe stations."));
    }
    if let Some(deflection) = evidence["nominalMeshDeflectionMm"]
        .as_f64()
        .filter(|d| *d > target)
    {
        line.push_str(&format!(
            " Nominal STEP mesh deflection ({deflection:.6} mm) exceeds the target. Compare a finer import in Model → Mesh precision."
        ));
    }
    field["resultLine"] = json!(line);
    view["readouts"]["scallopHeight"] = evidence.clone();
}

/// Absolute pins from a native document share the same editor as their
/// relative replacements. The calculated floor and travel levels are results.
fn show_height_pins(params: &mut Map<String, Value>, op: &Operation) -> Option<Value> {
    use spec::heights::{Band, HeightSupport};
    let support = HeightSupport::for_spec(op.kind.spec());
    let mut project = |slot: &str, level: f64| {
        let heights = params
            .entry(fields::HEIGHTS.client.to_owned())
            .or_insert_with(|| parameter(json!({}), "override", ""));
        if heights["value"][slot]["from"].is_null() {
            if !heights["value"].is_object() {
                heights["value"] = json!({});
            }
            heights["value"][slot] = json!({"from":"origin", "offset":level});
            heights["source"] = json!("override");
        }
    };
    for (slot, alias, supported) in [
        (
            "bottom",
            &fields::FLOOR_Z,
            support.bottom && support.band != Some(Band::Flat),
        ),
        (
            "clearance",
            &fields::CLEARANCE,
            support.clearance && !op.kind.spec().turns_during_cut,
        ),
    ] {
        let Some(level) = op
            .overrides
            .get(alias.native)
            .and_then(Value::as_f64)
            .filter(|_| supported)
        else {
            continue;
        };
        project(slot, level);
    }
    let band = support.band?;
    let value = op
        .overrides
        .get(fields::HEIGHT.native)
        .filter(|v| !v.is_null())?;
    let limits = match chipwise_cam::finish_selection::HeightSpec::parse(op.kind.as_str(), value) {
        Ok(limits) => limits,
        Err(error) => return Some(json!({"error":error, "resetKey":fields::HEIGHT.client})),
    };
    for (slot, level) in band.pins(&limits) {
        project(slot.as_str(), level);
    }
    // Contact range and cutting depth constrain different parts of a
    // surface or rest operation. A floor does not replace a contact limit.
    limits
        .bottom
        .filter(|_| band == Band::Contact)
        .map(|z| json!({"from":"origin","bottom":z,"resetKey":"height.bottom"}))
}

fn calculated_params(
    op: &Operation,
    stock: &Value,
    geometry: &Value,
    calculated: &Value,
    tool: &Value,
    preferences: Option<&JobPreferences>,
) -> Map<String, Value> {
    let mut params = Map::new();
    let mut add = |key: &str, raw: &Value, source: &str| {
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
        add(
            key,
            &calculated[native],
            chipwise_cam::cutting::CutRecipe::parameter_source(calculated, native),
        );
    }
    chipwise_cam::authoring::derived_parameters(
        op,
        stock,
        geometry,
        tool,
        |field, value, source| add(field.client, value, source),
    );
    // Keep the inherited link values available for the automatic number
    // inputs and for resetting an override carried by the engine tags.
    if op.kind == spec::OpKind::Roughing {
        for field in [&fields::STAY_DOWN, &fields::NO_ENGAGEMENT_FEED] {
            if let Some(param) = params.get_mut(field.client) {
                param["calc"] = param["value"].clone();
            }
        }
    }
    if let Some(engine_params) = op.params.as_object() {
        for (key, mut tag) in client_params(engine_params) {
            if let Some(calc) = params.get(&key).and_then(|param| param.get("calc")) {
                tag["calc"] = calc.clone();
            }
            params.insert(key, tag);
        }
    }
    let openings = &fields::MACHINE_OVER_OPENINGS;
    if native_param(op.kind.as_str(), openings.client).is_some() {
        let default = json!(fields::MACHINE_OVER_OPENINGS_DEFAULT);
        let entry = if let Some(value) = op
            .overrides
            .get(openings.native)
            .or_else(|| op.overrides.get(openings.client))
            .filter(|value| !value.is_null())
        {
            let mut entry = parameter(value.clone(), "override", "");
            entry["calc"] = default;
            entry
        } else {
            parameter(default, "auto", "")
        };
        params.insert(openings.client.into(), entry);
    }
    if let Some(preferences) = preferences {
        chipwise_cam::authoring::starting_parameters(
            op,
            preferences,
            tool,
            |field, value, source| {
                let key = field.client;
                if native_param(op.kind.as_str(), key).is_none() {
                    return;
                }
                let param = params
                    .entry(key.to_owned())
                    .or_insert_with(|| parameter(json!(value), source, unit(key)));
                // A disabled operation can already have an override tag, but
                // the planner has not attached the value it replaces yet.
                if param["source"] == "override" && param["calc"].is_null() {
                    param["calc"] = json!(value);
                }
            },
        );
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
            && let Some(raw) =
                native_param(op.kind.as_str(), key).and_then(|key| op.overrides.get(key))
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
                        parameter(
                            client_param_value(setting.client, value),
                            source,
                            unit(setting.client),
                        ),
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
        (key, Some("pick" | "typed")) if key == fields::TAB_PLACEMENT.client => json!("positions"),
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
    setups: HashMap<String, SetupMotionSummary>,
    operations: HashMap<String, OperationMotionSummary>,
}

struct SetupMotionSummary {
    seconds: f64,
    timing: Timing,
}

#[derive(Default)]
struct OperationMotionSummary {
    timing: Option<Timing>,
    // Only the source moves named in collision outcomes need timing records.
    collision_moves: collision_clock::CollisionClock,
    first_move_start: Option<f64>,
    last_move_end: f64,
    cutting: f64,
    rapids: f64,
    ramps: f64,
    plunges: f64,
    linking: f64,
    // Portion of linking due only to the generated setup shutdown lift.
    setup_withdrawal: f64,
    tool_change: f64,
    tool_changes: u64,
    dwell: f64,
    z_min: Option<f64>,
    rapid_z: Option<f64>,
}

impl OperationMotionSummary {
    fn seconds(&self) -> f64 {
        self.cutting
            + self.rapids
            + self.ramps
            + self.plunges
            + self.linking
            + self.tool_change
            + self.dwell
    }

    fn time_breakdown(&self, tool_change_seconds: Option<f64>) -> Value {
        json!({
            "cutting": rounded(self.cutting, 100.),
            "rapids": rounded(self.rapids, 100.),
            "ramps": rounded(self.ramps, 100.),
            "plunges": rounded(self.plunges, 100.),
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
/// With `memo`, a path made again as it was is not lowered again.
pub(crate) fn built_times(
    part: &Part,
    base: &Planned,
    setup: &str,
    path: &chipwise_cam::ValidatedToolpath,
    memo: Option<&chipwise::replay::ReplayMemo>,
) -> Option<Value> {
    let planned = base.with_toolpaths(BTreeMap::from([(
        setup.to_owned(),
        [path.clone()].into_iter().collect(),
    )]));
    let profile = libraries()["machines"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|item| item["id"] == planned.job.machine)
        .unwrap_or(&Value::Null);
    let summary = operation_motion_summary(part, &planned, profile, memo);
    let motion = summary.operations.get(&path.op.0)?;
    // Lowering a path in isolation always ends the setup. Charge that
    // extra withdrawal only to the last enabled path on the outline.
    // The published summary always uses the complete playback unchanged.
    let last = base
        .job
        .operations
        .iter()
        .rfind(|op| op.setup == setup && op.enabled);
    let extra = if last.is_some_and(|op| op.id == path.op.0) {
        0.
    } else {
        motion.setup_withdrawal
    };
    Some(json!({
        "time": motion.seconds() - extra,
        "playbackTime": motion.last_move_end - motion.first_move_start.unwrap_or_default() - extra,
        "timing": motion.timing,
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
        let (Ok(playback), Ok(frame)) = (
            PlaybackProgram::build(part, planned, setup, None, memo, false),
            geometry::display_frame(planned, Some(&setup.setup)),
        ) else {
            continue;
        };
        let motion = playback.lowered();
        let timing = playback.timing();
        summaries.setups.insert(
            setup.setup.clone(),
            SetupMotionSummary {
                seconds: playback.total_s(),
                timing,
            },
        );
        if crate::program::has_collision(planned, &setup.setup) {
            for outcome in planned
                .operation_outcomes
                .iter()
                .filter(|outcome| outcome["setup"] == setup.setup)
            {
                if let Some(id) = outcome["id"].as_str() {
                    for contact in outcome.retained_contacts() {
                        summaries
                            .operations
                            .entry(id.to_owned())
                            .or_default()
                            .collision_moves
                            .track(contact);
                    }
                }
            }
            collision_clock::record(&mut summaries, motion, playback.moves(), &setup.toolpaths);
        }
        let mut active = None;
        for (movement, start, duration) in playback.moves() {
            let id = &motion.ops[movement.op].0;
            let summary = summaries.operations.entry(id.clone()).or_default();
            summary.first_move_start.get_or_insert(start);
            summary.last_move_end = start + duration;
            if movement.flags.setup_withdrawal {
                summary.setup_withdrawal += duration;
            }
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
                    summary.cutting += duration;
                }
                MoveKind::Ramp => summary.ramps += duration,
                MoveKind::Plunge => summary.plunges += duration,
                MoveKind::Rapid => {
                    summary.rapids += duration;
                    let high = z(movement.from).max(z(movement.to));
                    summary.rapid_z =
                        Some(summary.rapid_z.map_or(high, |previous| previous.max(high)));
                }
                MoveKind::Lead | MoveKind::Retract | MoveKind::Link => summary.linking += duration,
            }
        }
        for path in &setup.toolpaths {
            let summary = summaries.operations.entry(path.op.0.clone()).or_default();
            summary.timing = Some(timing);
            summary.dwell += path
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
    let targets = op.targets.as_ref()?;
    let mut value = json!(targets);
    value["faces"] = json!(
        targets
            .faces
            .iter()
            .map(|id| format!("face-{id}"))
            .collect::<Vec<_>>()
    );
    value["edges"] = json!(
        targets
            .edges
            .iter()
            .map(|id| format!("edge-{id}"))
            .collect::<Vec<_>>()
    );
    value
        .as_object_mut()?
        .retain(|_, field| !field.is_null() && !field.as_array().is_some_and(Vec::is_empty));
    has_targets(&value).then_some(value)
}

// A slot template may absorb several recognition records. A counterbore
// may have several stages on one feature. Count the actual resolved cuts,
// and read seat diameters from the selected stages, never the pilot.
fn describe_feature_scope(
    resolved: &mut Value,
    scope: spec::targets::TargetPreset,
    geometry: &Value,
) {
    use spec::targets::TargetPreset::*;
    let noun = match scope {
        AllSlots => "slot",
        AllHoles => "hole",
        AllCounterbores => "counterbore",
        AllThreads => "thread",
        _ => return,
    };
    let mut count = 0;
    let mut sizes = BTreeMap::new();
    let mut features = Vec::new();
    for stage in geometry["regions"]
        .as_array()
        .map_or(std::slice::from_ref(geometry), Vec::as_slice)
    {
        let n = if scope == AllSlots {
            usize::from(stage["a"].is_array() && stage["b"].is_array())
        } else {
            rows(&stage["centers"]).count()
        };
        count += n;
        if n > 0
            && let Some(d) = stage[if scope == AllThreads {
                "major"
            } else {
                "diameter"
            }]
            .as_f64()
        {
            *sizes
                .entry(format!("Ø{} mm", rounded(d, 10000.)))
                .or_insert(0) += n;
        }
        features.extend(rows(&stage["features"]).filter_map(Value::as_str));
    }
    if count == 0 {
        return;
    }
    features.sort_unstable();
    features.dedup();
    let mut summary = if count == 1 {
        format!("1 {noun}")
    } else {
        format!("All {count} {noun}s")
    };
    for (size, n) in sizes {
        if n == count {
            summary.push_str(&format!(" · {size}"));
        } else {
            summary.push_str(&format!(" · {n} × {size}"));
        }
    }
    resolved["scopeSummary"] = json!(summary);
    resolved["features"] = json!(features);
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
        if let (Some(lower), Some(upper)) = (
            geometry["lower_guide"].as_array(),
            geometry["upper_guide"].as_array(),
        ) {
            targets["swarfRails"] = json!([lower, upper]);
        }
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

/// The cause without the operation name and planning stages that precede it.
fn switched_off_reason(reason: &str, name: &str) -> String {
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

fn vise_note(setup: &Value, view: &Value) -> Option<Value> {
    if view["enabled"] == false || view["status"] != "generated" {
        return None;
    }
    let name = view["name"].as_str()?;
    let target = &view["readouts"]["machiningTarget"];
    if target["kind"] == spec::OpKind::Roughing.as_str() {
        // An interior pocket can reach deeper than the exterior. Only
        // the resolved exterior objective can identify its restriction.
        let side = &target["exterior"];
        if side["viseLimited"] != true {
            return None;
        }
        return Some(issue(
            "vise",
            &format!("{name}: {}", side["text"].as_str()?),
            json!({"op":view["id"], "setup":target["setup"], "name":name}),
        ));
    }
    // A profile has its own vise constraint and planned depth in setup Z.
    let bottom = setup["partBounds"]["min"][2].as_f64()?;
    let deepest = view["zMin"].as_f64()?;
    if view["readouts"]["viseLimited"] != true || deepest - bottom <= 1e-6 {
        return None;
    }
    Some(issue(
        "vise",
        &format!("{name}: stops at Z{deepest:.1}, above the vise jaws."),
        json!({"op":view["id"], "name":name}),
    ))
}

fn issue(kind: &str, text: &str, target: Value) -> Value {
    json!({"kind":kind, "text":text, "target":target})
}

fn parameter(value: Value, source: &str, unit: &str) -> Value {
    json!({"value":value, "source":source, "valid":true, "unit":unit})
}

/// A kept contact as the row its toolpath lists: one plain line, where it
/// is in the setup, and the published move it is on. Every field is read
/// from the contact's own record. `path` is the published toolpath and
/// `frame` its setup's, where known.
fn contact_error(
    contact: &chipwise_finding::Finding,
    path: Option<&chipwise_toolpath::Toolpath>,
    frame: Option<geometry::Frame>,
    labels: &DiagnosticLabels,
) -> Value {
    use chipwise_finding::Frame;
    let mut row = json!({
        "code": "collision",
        "text": crate::api::round_numbers(&labels.text(&contact.text())),
    });
    let shown = contact.at.and_then(|at| match at.frame {
        Frame::Part => Some(frame?.work(at.xyz)),
        Frame::Setup => Some(at.xyz),
    });
    if let Some(xyz) = shown {
        row["at"] = json!({"frame":"setup", "xyz":xyz.map(|value| rounded(value, 1e4))});
    }
    if let Some(source) = contact.source {
        row["span"] = json!(source.span);
        row["item"] = json!(source.index);
        let kind = path.and_then(|path| match path.spans.get(source.span as usize)? {
            Span::ConstantAxis { moves, .. } => Some(moves.get(source.index as usize)?.kind),
            _ => None,
        });
        if let Some(kind) = kind {
            row["motionKind"] = json!(kind);
        }
    }
    if let Some(fraction) = contact.move_fraction {
        row["moveFraction"] = json!(fraction);
    }
    row
}

/// What the published operation will say of a toolpath made, or refused,
/// while the plan is still being made: `refused` and its `refusal`, and the
/// `errors` on a path the planner still made (for a refusal, its title),
/// each contact the path keeps among them.
pub(crate) fn built_result(
    draft: &Draft,
    kind: &str,
    outcome: &Value,
    contacts: &[chipwise_finding::Finding],
    path: Option<&chipwise_toolpath::Toolpath>,
    frame: geometry::Frame,
) -> Value {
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
        .chain(
            contacts
                .iter()
                .map(|contact| contact_error(contact, path, Some(frame), &labels)),
        )
        .collect();
    if errors.is_empty() {
        json!({})
    } else {
        json!({"errors":errors})
    }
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
            [
                "params",
                "groupOverrides",
                "readouts",
                "status",
                "time",
                "toolId",
                "zMin",
            ]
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
    use std::collections::BTreeSet;

    #[test]
    fn a_profile_depth_cannot_substitute_for_an_exterior_objective() {
        let setup = json!({"partBounds":{"min":[0,0,-10]}});
        let mut view = json!({
            "enabled":true, "status":"generated", "name":"Cut", "id":"op", "zMin":-7,
            "readouts":{"viseLimited":true}
        });
        assert!(vise_note(&setup, &view).is_some());
        view["zMin"] = json!(-10);
        assert!(vise_note(&setup, &view).is_none());
        view["zMin"] = json!(-7);
        let target = &mut view["readouts"]["machiningTarget"];
        target["kind"] = json!(OpKind::Roughing.as_str());
        assert!(vise_note(&setup, &view).is_none(), "selected work");
        view["readouts"]["machiningTarget"]["exterior"] =
            json!({"viseLimited":false,"text":"Intentional leave"});
        assert!(vise_note(&setup, &view).is_none(), "an unrestricted floor");
        view["readouts"]["machiningTarget"]["exterior"] =
            json!({"viseLimited":true,"text":"Outside limited to Z-3"});
        let note = vise_note(&setup, &view).unwrap();
        assert_eq!(note["text"], "Cut: Outside limited to Z-3");
        view["enabled"] = json!(false);
        assert!(vise_note(&setup, &view).is_none());
    }

    #[test]
    fn inherited_draft_parameters_follow_the_selected_recipe_and_operation() {
        let mut draft = Draft::new("pocket.step", "");
        let defaults = draft.operation_preferences().unwrap();
        let tool = |id, diameter, width| {
            let mut tool = json!({"id":id, "diameter":diameter, "type":"end_mill"});
            let mut recipe = chipwise_cam::cutting::CutRecipe::for_tool(&tool).unwrap();
            recipe.stepover = width;
            tool["recipe"] = json!(recipe);
            tool
        };
        draft.engine.tool_library.tools = vec![tool("narrow", 6.0, 0.9), tool("wide", 8.0, 2.0)];
        let show = |op: &Operation| {
            let labels = DiagnosticLabels::new(Some(&draft), None);
            operation_view(
                &draft,
                &Value::Null,
                op,
                &Value::Null,
                &Value::Null,
                &Value::Null,
                1,
                0.0,
                false,
                &labels,
                &mut Vec::new(),
            )["params"]
                .clone()
        };
        for (tool, engagement) in draft.engine.tool_library.tools.iter().zip([15.0, 25.0]) {
            let mut op = Operation::new(OpKind::Roughing);
            op.recipe = Some(chipwise_cam::cutting::CutRecipe::for_tool(tool).unwrap());
            op.overrides
                .insert(fields::TOOL.native.into(), tool["id"].clone());
            let params = show(&op);
            let percent = params["radialEngagementPct"]["value"].as_f64().unwrap();
            assert!((percent - engagement).abs() < 1e-10, "{params:?}");
            assert_eq!(params["radialEngagementPct"]["source"], "auto");
            assert_eq!(
                params["leaveWalls"]["value"],
                json!(defaults.finish_allowance)["walls"]
            );
            assert_eq!(
                params["leaveFloors"]["value"],
                json!(defaults.finish_allowance)["floors"]
            );
            assert_eq!(op.overrides.len(), 1);
        }

        let flat = show(&Operation::new(OpKind::FlatFinish));
        assert_eq!(flat["leaveWalls"]["value"], 0.0);
        assert_eq!(flat["leaveFloors"]["value"], 0.0);
        assert!(flat.get("radialEngagementPct").is_none());
        let wrapped = show(&Operation::new(OpKind::WrappedPocket));
        assert_eq!(
            wrapped["leaveWalls"]["value"],
            json!(defaults.finish_allowance)["walls"]
        );
        assert_eq!(wrapped["leaveWalls"]["source"], "job");
        assert_eq!(wrapped["leaveFloors"]["value"], 0.0);
        assert_eq!(wrapped["leaveFloors"]["source"], "auto");
        let contour = show(&Operation::new(OpKind::OutsideProfile));
        assert_eq!(contour["leaveWalls"]["value"], 0.0);
        assert_eq!(contour["leaveFloors"]["value"], 0.0);
        let trace = show(&Operation::new(OpKind::Trace));
        assert!(trace.get("leaveWalls").is_none());
    }

    #[test]
    fn scallop_height_display_preserves_exact_authored_values() {
        let draft = Draft::new("part.step", "");
        for value in [0.0054, 0.0004] {
            let mut op = Operation::new(OpKind::ParallelFinish);
            op.overrides
                .insert(fields::SCALLOP_HEIGHT.native.into(), json!(value));
            op.params = json!({
                (fields::SCALLOP_HEIGHT.native):{"value":value, "source":"override", "unit":"mm"},
                (fields::STEPOVER.native):{"value":1.2345, "source":"override", "unit":"mm"},
            });
            let row = operation_view(
                &draft,
                &Value::Null,
                &op,
                &Value::Null,
                &Value::Null,
                &json!({"status":"planned"}),
                0,
                0.,
                false,
                &DiagnosticLabels::new(Some(&draft), None),
                &mut Vec::new(),
            );
            assert_eq!(row["params"]["scallopHeight"]["value"], value);
            assert_eq!(row["params"]["stepover"]["value"], 1.23);
        }
    }

    #[test]
    fn scallop_height_reports_interior_and_adverse_edge_samples_separately() {
        let mut view = json!({"params":{"scallopHeight":{"value":0.010,"source":"override"}}});
        let mut evidence = json!({
            "targetMm":0.010, "nominalMeshDeflectionMm":0.025,
            "sampled":{
                "maxMm":0.008, "edgeMaxMm":0.132, "edgeSamples":7,
                "crests":28, "stations":52, "unbracketed":17, "unsampledRuns":2
            }
        });
        show_scallop_height(&mut view, &evidence);
        let line = view["params"]["scallopHeight"]["resultLine"]
            .as_str()
            .unwrap();
        assert!(line.contains("interior maximum 0.008000 mm"));
        assert!(line.contains("Ambiguous edge readings: 7 transects"));
        assert!(line.contains("Model → Mesh precision"));
        assert!(line.contains("0.132000 mm"));
        assert!(line.contains("Unbracketed transects: 17"));
        assert!(line.contains("2 cutting runs had no probe stations"));
        assert!(!line.contains("interior sample exceeds"));

        evidence["sampled"]["maxMm"] = Value::Null;
        show_scallop_height(&mut view, &evidence);
        let line = view["params"]["scallopHeight"]["resultLine"]
            .as_str()
            .unwrap();
        assert!(line.contains("No interior crest maximum"));
        assert!(line.contains("0.132000 mm"));
    }

    #[test]
    fn scallop_height_can_be_cleared_on_an_incompatible_restored_operation() {
        let mut op = Operation::new(OpKind::SwarfFinish);
        op.overrides
            .insert(fields::SCALLOP_HEIGHT.native.into(), json!(0.005));
        let problem = chipwise_cam::authoring::option_problem(&op).unwrap();
        let outcome = json!({
            "status":"refused",
            "reason":problem,
            "diagnostic":{"code":"invalid_option", "detail":problem}
        });
        let draft = Draft::new("part.step", "");
        let row = operation_view(
            &draft,
            &Value::Null,
            &op,
            &Value::Null,
            &Value::Null,
            &outcome,
            0,
            0.,
            false,
            &DiagnosticLabels::new(Some(&draft), None),
            &mut Vec::new(),
        );
        assert!(row["readouts"]["scallopHeight"].is_null());
        assert!(
            row["refusal"]["actions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|action| {
                    action["label"] == "Clear saved Scallop height"
                        && action["patch"]["reset"] == json!(["scallopHeight"])
                })
        );
    }

    #[test]
    fn numeric_contour_bottom_is_served_as_an_origin_height() {
        let mut op = Operation::new(OpKind::OutsideProfile);
        op.overrides
            .insert(fields::FLOOR_Z.native.into(), json!(-12.5));
        let mut params = Map::from_iter([(
            fields::HEIGHTS.client.to_owned(),
            parameter(
                json!({"feed":{"from":"contour", "offset":5.0}}),
                "override",
                "",
            ),
        )]);
        assert!(show_height_pins(&mut params, &op).is_none());
        assert_eq!(
            params["heights"]["value"],
            json!({
                "bottom":{"from":"origin", "offset":-12.5},
                "feed":{"from":"contour", "offset":5.0},
            })
        );
        params.get_mut("heights").unwrap()["value"]["bottom"] = json!({"from":"contour"});
        assert!(show_height_pins(&mut params, &op).is_none());
        assert_eq!(
            params["heights"]["value"]["bottom"],
            json!({"from":"contour"})
        );
    }

    #[test]
    fn heights_project_only_authored_selection_axes_and_expose_independent_contact() {
        let mut op = Operation::new(OpKind::ParallelFinish);
        op.params = json!({"height":{"value":{"top":1.,"bottom":-20.},"source":"calc"}});
        let mut params = Map::new();
        assert!(show_height_pins(&mut params, &op).is_none());
        assert!(params.is_empty());

        op.overrides
            .insert(fields::HEIGHT.native.into(), json!({"bottom":-9.}));
        let contact = show_height_pins(&mut params, &op).unwrap();
        assert_eq!(
            contact,
            json!({"bottom":-9.,"from":"origin","resetKey":"height.bottom"})
        );
        assert!(params.is_empty());
        op.overrides
            .insert(fields::FLOOR_Z.native.into(), json!(-11.));
        op.overrides
            .insert(fields::HEIGHT.native.into(), json!({"top":0.,"bottom":-9.}));
        assert_eq!(show_height_pins(&mut params, &op), Some(contact));
        assert_eq!(
            params["heights"]["value"],
            json!({
                "top":{"from":"origin","offset":0.},"bottom":{"from":"origin","offset":-11.}
            })
        );

        let mut flat = Operation::new(OpKind::FlatFinish);
        flat.overrides
            .insert(fields::HEIGHT.native.into(), json!([-4., -4.]));
        let mut params = Map::new();
        assert!(show_height_pins(&mut params, &flat).is_none());
        assert_eq!(
            params["heights"]["value"],
            json!({
                "top":{"from":"origin","offset":-4.},"bottom":{"from":"origin","offset":-4.}
            })
        );
        flat.overrides
            .insert(fields::HEIGHT.native.into(), json!([-1., -4.]));
        let mut params = Map::new();
        let invalid = show_height_pins(&mut params, &flat).unwrap();
        assert_eq!(invalid["resetKey"], "height");
        assert!(invalid["error"].is_string());
        assert!(params.is_empty());
    }

    #[test]
    fn geometry_group_projection_keeps_wall_clearance_per_band() {
        let mut op = Operation::new(OpKind::OutsideProfile);
        let geometry = json!({"wall_bands":[
            {"faces":[10, 12],"side":"inside","floor_z":-5.0,"top_z":-1.0},
            {"faces":[15],"side":"outside","floor_z":-7.0,"top_z":-4.0},
        ]});
        op.group_overrides = serde_json::from_value(json!([
            {"selector":{"faces":[12, 10]},"params":{"leaveFloors":0.0}}
        ]))
        .unwrap();
        feature_groups::validate(op.kind, &geometry, &op.group_overrides).unwrap();
        let defaults = operation_geometry_groups(&op, &geometry, &Map::new());
        assert_eq!(defaults.len(), 2);
        assert_eq!(defaults[0]["inherited"]["leaveFloors"], 0.0);
        assert_eq!(defaults[0]["params"]["leaveFloors"], 0.0);
        assert_eq!(defaults[1]["params"]["leaveFloors"], 0.0);
        let parent = Map::from_iter([("leaveFloors".into(), json!({"value":0.375}))]);
        let inherited = operation_geometry_groups(&op, &geometry, &parent);
        assert_eq!(inherited[0]["selector"]["faces"], json!([10, 12]));
        assert_eq!(inherited[0]["inherited"]["leaveFloors"], 0.375);
        assert_eq!(inherited[0]["overrides"]["leaveFloors"], 0.0);
        assert_eq!(inherited[0]["params"]["leaveFloors"], 0.0);
        assert_eq!(inherited[1]["selector"]["faces"], json!([15]));
        assert_eq!(inherited[1]["overrides"], json!({}));
        assert_eq!(inherited[1]["params"]["leaveFloors"], 0.375);

        // A retargeted row may share a face with an active group without
        // overriding or shadowing any part of its complete band.
        op.group_overrides.extend(
            serde_json::from_value::<Vec<feature_groups::GroupOverride>>(json!([
                {"selector":{"faces":[10, 31]},"params":{"leaveFloors":0.25}}
            ]))
            .unwrap(),
        );
        assert_eq!(
            operation_geometry_groups(&op, &geometry, &parent),
            inherited
        );
    }

    #[test]
    fn surface_geometry_group_projection_uses_current_membership_and_authored_order() {
        let mut op = Operation::new(OpKind::ParallelFinish);
        op.group_overrides = serde_json::from_value(json!([
            {"selector":{"faces":[9, 2]},"role":"avoid","params":{"additionalClearance":-0.125}},
            {"selector":{"faces":[2, 7]},"params":{}},
            {"selector":{"faces":[2, 9]},"params":{}}
        ]))
        .unwrap();
        let available = BTreeSet::from([FaceId(2), FaceId(9)]);
        let geometry = json!({"stock_to_leave_mm":0.25, "target_faces":[2]});
        let rows = surface_geometry_groups(&op, &geometry, &available, true);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["order"], 0);
        assert_eq!(rows[0]["selector"]["faces"], json!([2, 9]));
        assert_eq!(rows[0]["role"], "avoid");
        assert_eq!(rows[0]["shadowedFaces"], 2);
        assert_eq!(rows[0]["inherited"]["additionalClearance"], 0.25);
        assert_eq!(rows[0]["params"]["additionalClearance"], 0.125);
        assert_eq!(rows[0]["overrides"]["additionalClearance"], -0.125);
        assert_eq!(rows[1]["order"], 2);
        assert_eq!(rows[1]["role"], "machine");
        assert_eq!(rows[1]["editableKeys"], json!(["machineOverOpenings"]));
        assert_eq!(rows[1]["inherited"]["machineOverOpenings"], true);
        assert_eq!(rows[1]["params"]["machineOverOpenings"], true);
        assert_eq!(rows[1]["overrides"], json!({}));
        assert_eq!(rows[1]["shadowedFaces"], 0);

        op.group_overrides[2]
            .params
            .insert("machineOverOpenings".into(), json!(false));
        let explicit = surface_geometry_groups(&op, &geometry, &available, true);
        assert_eq!(explicit[1]["inherited"]["machineOverOpenings"], true);
        assert_eq!(explicit[1]["params"]["machineOverOpenings"], false);
        assert_eq!(explicit[1]["overrides"]["machineOverOpenings"], false);
        assert_eq!(
            explicit[1]["labels"]["machineOverOpenings"],
            "Machine over holes and pockets"
        );
        assert!(explicit[0]["params"]["machineOverOpenings"].is_null());

        op.group_overrides[2].params.clear();
        let inherited_off = surface_geometry_groups(&op, &geometry, &available, false);
        assert_eq!(inherited_off[1]["params"]["machineOverOpenings"], false);

        op.overrides.insert("stock_to_leave_mm".into(), json!(0.5));
        op.group_overrides.pop();
        let repaired = surface_geometry_groups(&op, &geometry, &available, false);
        assert_eq!(repaired.len(), 1);
        assert_eq!(repaired[0]["shadowedFaces"], 0);
        assert_eq!(repaired[0]["params"]["additionalClearance"], 0.375);
        assert_eq!(
            op.group_overrides[1].selector.faces,
            vec![FaceId(2), FaceId(7)]
        );
    }

    #[test]
    fn surface_opening_setting_is_read_back_without_a_plan() {
        let read = |op: &Operation| {
            calculated_params(
                op,
                &Value::Null,
                &Value::Null,
                &Value::Null,
                &Value::Null,
                None,
            )
        };
        for kind in [
            OpKind::ParallelFinish,
            OpKind::WaterlineFinish,
            OpKind::ScallopFinish,
            OpKind::SteepShallowFinish,
        ] {
            let mut op = Operation::new(kind);
            let params = read(&op);
            assert_eq!(params["machineOverOpenings"]["value"], true);
            assert_eq!(params["machineOverOpenings"]["source"], "auto");
            op.overrides
                .insert("machine_over_openings".into(), json!(false));
            let params = read(&op);
            assert_eq!(params["machineOverOpenings"]["value"], false);
            assert_eq!(params["machineOverOpenings"]["source"], "override");
            assert_eq!(params["machineOverOpenings"]["calc"], true);
        }
        assert!(!read(&Operation::new(OpKind::FlatFinish)).contains_key("machineOverOpenings"));
    }

    #[test]
    fn adaptive_return_feed_keeps_the_inherited_value_when_pinned() {
        let field = &fields::NO_ENGAGEMENT_FEED;
        let mut op = Operation {
            calculated: Some(json!({"feed_mm_min":600.})),
            ..Operation::new(OpKind::Roughing)
        };
        let read = |op: &Operation| {
            calculated_params(
                op,
                &Value::Null,
                &Value::Null,
                op.calculated.as_ref().unwrap(),
                &Value::Null,
                None,
            )
            .remove(field.client)
            .unwrap()
        };
        assert_eq!(read(&op)["value"], 600.);
        assert_eq!(read(&op)["source"], "calc");
        op.overrides.insert(field.native.into(), json!(1400.));
        op.params = json!({(field.native):{"value":1400., "source":"override","valid":true}});
        op.calculated.as_mut().unwrap()["feed_mm_min"] = json!(720.);
        let pinned = read(&op);
        assert_eq!(pinned["value"], 1400.);
        assert_eq!(pinned["source"], "override");
        assert_eq!(pinned["calc"], 720.);
        op.overrides.remove(field.native);
        op.params = Value::Null;
        let inherited = read(&op);
        assert_eq!(inherited["value"], 720.);
        assert_eq!(inherited["source"], "calc");
        assert_eq!(inherited["unit"], "mm/min");
    }

    #[test]
    fn scoped_features_count_cuts_and_report_seat_dimensions() {
        use spec::targets::TargetPreset::*;
        let mut result = json!({});
        describe_feature_scope(
            &mut result,
            AllSlots,
            &json!({"regions":[
            {"a":[0,0],"b":[10,0],"features":["abc","def"]},
            {"a":[0,1],"b":[10,1],"features":["ghi"]},
            {"a":[0,2],"b":[10,2],"features":["xyz"]}]}),
        );
        assert_eq!(result["scopeSummary"], "All 3 slots");
        assert_eq!(result["features"], json!(["abc", "def", "ghi", "xyz"]));
        describe_feature_scope(
            &mut result,
            AllCounterbores,
            &json!({
            "centers":[[1,2],[2,3]],"diameter":12.5, "features":["left","right"]}),
        );
        assert_eq!(result["scopeSummary"], "All 2 counterbores · Ø12.5 mm");
        describe_feature_scope(
            &mut result,
            AllHoles,
            &json!({"regions":[
            {"centers":[[1,2],[2,3]], "diameter":8.},
            {"centers":[[3,4]], "diameter":5.}]}),
        );
        assert_eq!(
            result["scopeSummary"],
            "All 3 holes · 1 × Ø5 mm · 2 × Ø8 mm"
        );
    }

    #[test]
    fn replay_targets_keep_their_codes_in_a_snapshot() {
        let draft = Draft::new("part.step", "");
        let verification = json!({"rev":1,"current":true,"problems":[
            {"id":1,"kind":"left","severity":"note","text":"Same","code":"replay.thread_not_cut"},
            {"id":2,"kind":"left","severity":"note","text":"Same","findingEvidence":{"code":"replay.excess"}}
        ]});
        let snapshot_at = |rev| {
            snapshot(
                "job",
                rev,
                &draft,
                None,
                None,
                false,
                false,
                &MotionSummary::default(),
                Some(&verification),
                false,
                None,
                None,
            )
        };
        let older = snapshot_at(2);
        assert!(rows(&older["readiness"]["notes"]).all(|n| n["kind"] != "left"));
        let view = snapshot_at(1);
        let targets = rows(&view["readiness"]["notes"])
            .flat_map(|note| rows(&note["targets"]))
            .collect::<Vec<_>>();
        for (id, code) in [(1, "replay.thread_not_cut"), (2, "replay.excess")] {
            assert!(
                targets
                    .iter()
                    .any(|t| t["problem"] == id && t["findingCode"] == code),
                "{targets:?}"
            );
        }
    }

    #[test]
    fn switched_off_evidence_follows_each_target_across_grouping() {
        let mut notes = Vec::new();
        let mut outcomes = Vec::new();
        for (op, cause) in [("a", "no_strategy"), ("b", "invalid_input")] {
            let mut finding = chipwise_finding::Finding::new(
                chipwise_finding::Code::scoped("plan", cause),
                chipwise_finding::Class::Unsupported,
                chipwise_finding::Severity::Warning,
            );
            finding.op = Some(op.into());
            finding.setup = Some("rear".into());
            outcomes
                .push(serde_json::from_value(json!({"id":op,"planning_finding":finding})).unwrap());
            notes.push(issue("switchedOff", "Same reason", json!({"op":op})));
        }
        notes.push(issue("leftOut", "Same reason", json!({"op":"b"})));
        attach_planning_evidence(&mut notes, &outcomes);
        let grouped = group_notes(notes);
        assert_eq!(grouped.len(), 2);
        for group in grouped {
            for target in rows(&group["targets"]) {
                let evidence = &target["planningFinding"];
                assert_eq!(evidence["op"], target["op"]);
                assert_eq!(evidence["setup"], "rear");
                assert_eq!(
                    evidence["code"],
                    if target["op"] == "a" {
                        "plan.no_strategy"
                    } else {
                        "plan.invalid_input"
                    }
                );
                assert!(evidence["id"].is_string());
            }
        }
    }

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
                "no strategy available yet for test_unknown_operation",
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

    const DEFLECTS: &str = "The tool deflects about 0.040 mm, 2.0x its 0.020 mm limit. Leave at least that much stock for finishing, and reduce stepdown or engagement if the tool chatters.";
    const RUBS: &str = "Actual maximum chip thickness 0.0084 mm is below the chipload range minimum 0.0748 mm at this stepover; the cutter may rub. Enable radial chip thinning, increase stepover, or confirm CAM corrects the feed.";
    const TOP_SPEED: &str = "Spindle maximum 10350 rpm limits cutting speed to 81.3 m/min, below the profile minimum of 400.1 m/min.";

    /// A calculator cause as the CAM carries it.
    fn cause(code: &str, observed: f64, limit: f64, text: &str) -> Value {
        let spindle = code.starts_with("feeds.spindle");
        let mut cause = json!({"code":code, "observed":observed, "limit":limit,
            "unit":if spindle { "m/min" } else { "mm" }, "text":text});
        if spindle {
            cause["spindle_max_rpm"] = json!(10350.);
        }
        cause
    }

    /// Advice and how a number was worked out are not warnings, even in a
    /// problem's words: a toolpath shows the typed causes that are real
    /// problems, whatever their words, and every message of a calculation
    /// that gave no feeds. The spindle's causes leave the toolpath for the
    /// job, each with the tool whose calculation it is.
    #[test]
    fn a_toolpath_shows_only_the_calculators_real_causes() {
        let advice = [
            "Aluminum chips can weld to the edge or be cut again. Use air blast to clear chips or mist for added lubrication.",
            "The bore feed accounts for its smallest tool-center orbit (5.000 mm diameter).",
            "Calculator limits: feed, power, torque",
            cutting_spring_pass_note(),
            // A problem's words without its cause.
            DEFLECTS,
            RUBS,
            TOP_SPEED,
        ];
        let bends = cause("feeds.deflection", 0.04, 0.02, "Bends.");
        let thin = cause("feeds.thin_chip", 0.0084, 0.0748, "Thin.");
        let top = cause("feeds.spindle_top_speed", 81.3, 400.1, TOP_SPEED);
        // The slowest the spindle-limited search went, not the material's.
        let slowed = cause("feeds.spindle_slowed", 40.0, 81.3, "Slowed.");
        let causes = json!([bends, thin, top]);
        let region = |tool: &str, feed: Option<f64>, causes: &Value| {
            serde_json::from_value::<chipwise_cam::OperationRegion>(json!({"id":"r","name":"R",
                "status":"planned","tool":tool,"feed_mm_min":feed,"calculation_notes":advice,
                "calculation_causes":causes,"params":{}}))
            .unwrap()
        };
        let view = |calculated: Value, readouts: Value| {
            let draft = Draft::new("part.step", "");
            let op = Operation {
                calculated: Some(calculated),
                readouts,
                regions: vec![
                    region("em6", Some(900.), &causes),
                    region("em3", None, &json!([thin, slowed])),
                ],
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
            json!({"spindle_rpm":10350., "feed_mm_min":900., "tool":"em6", "notes":advice,
                "causes":causes}),
            json!({"calculationNote":"The selected engagement or feed exceeds the modeled cutting limits."}),
        );
        assert_eq!(
            shown["calculationNotes"],
            json!([
                "Bends.",
                "Thin.",
                "The selected engagement or feed exceeds the modeled cutting limits."
            ])
        );
        assert_eq!(
            shown["regions"][0]["calculationNotes"],
            json!(["Bends.", "Thin."])
        );
        // A calculation that gave no feeds says why in its messages.
        let mut declined = json!(advice);
        declined.as_array_mut().unwrap().push(json!("Thin."));
        assert_eq!(shown["regions"][1]["calculationNotes"], declined);
        // The operation's and its first region's top speed are one, with
        // its numbers; the declined region's slowed speed is its own tool's.
        let limits: Vec<_> = rows(&shown["speedLimit"])
            .map(|limit| (limit["tool"]["id"].clone(), limit["cause"].clone()))
            .collect();
        assert_eq!(
            limits,
            [(json!("em6"), top.clone()), (json!("em3"), slowed.clone())]
        );

        let failed = view(
            json!({"notes":["Stickout 12 mm cannot reach the floor."]}),
            json!({}),
        );
        assert_eq!(
            failed["calculationNotes"],
            json!(["Stickout 12 mm cannot reach the floor."])
        );
        let advised = view(
            json!({"spindle_rpm":10350., "feed_mm_min":900., "notes":advice}),
            json!({}),
        );
        assert!(advised["calculationNotes"].is_null(), "{advised}");
    }

    /// Each tool and typed cause is its own job note, kept through grouping
    /// with its own measurements and tool, even in identical words; the same
    /// cause for the same tool in two toolpaths is said once.
    #[test]
    fn speed_limits_keep_each_tool_and_cause_through_grouping() {
        let tool =
            |id: &str, number: u64| json!({"id":id, "number":number, "description":"6 mm flat"});
        let limit = |tool: Value, cause: Value| json!({"tool":tool, "cause":cause});
        let same = "The spindle is slow.";
        let views = [
            json!({"id":"a", "speedLimit":[
                limit(tool("em6", 1), cause("feeds.spindle_top_speed", 195.1, 400.1, same))]}),
            json!({"id":"b", "speedLimit":[
                limit(tool("em6", 1), cause("feeds.spindle_top_speed", 195.1, 400.1, "Different wording.")),
                limit(tool("em6", 1), cause("feeds.spindle_slowed", 120.0, 195.1, same))]}),
            json!({"id":"c", "speedLimit":[
                limit(tool("em6b", 2), cause("feeds.spindle_top_speed", 195.1, 400.1, same))]}),
            json!({"id":"d", "enabled":false, "speedLimit":[
                limit(tool("em9", 3), cause("feeds.spindle_top_speed", 90.0, 400.1, same))]}),
        ];
        let notes = speed_limit_notes(views.iter());
        assert_eq!(notes.len(), 3, "{notes:#?}");
        let grouped = group_notes(notes);
        let [group] = grouped.as_slice() else {
            panic!("{grouped:#?}");
        };
        let targets: Vec<_> = rows(&group["targets"])
            .map(|target| {
                (
                    target["op"].as_str().unwrap(),
                    target["tool"]["number"].as_u64().unwrap(),
                    target["cause"]["code"].as_str().unwrap(),
                    target["cause"]["observed"].as_f64().unwrap(),
                    target["cause"]["limit"].as_f64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            targets,
            [
                ("a", 1, "feeds.spindle_top_speed", 195.1, 400.1),
                ("b", 1, "feeds.spindle_slowed", 120.0, 195.1),
                ("c", 2, "feeds.spindle_top_speed", 195.1, 400.1),
            ]
        );
    }

    fn cutting_spring_pass_note() -> &'static str {
        "Spring passes retrace the finished surface at 0.0000 mm nominal chip thickness and may rub or heat the plastic."
    }

    /// Of the plan's rubbing notes the Issues list keeps the cutter that rubs
    /// by its typed cause, not advice that reads like it, and each toolpath's
    /// stays its own with each cause's numbers.
    #[test]
    fn issues_list_rubbing_only_when_the_cutter_rubs() {
        let note = |kind: &str, text: &str| json!({"kind":kind, "severity":"warning", "text":text});
        let rubbing = |op: &str, observed: f64| {
            let mut note = note("rubbing", "Rubs.");
            note["target"] = json!({"op":op, "setup":"top"});
            note["cause"] = cause("feeds.thin_chip", observed, 0.01, "Rubs.");
            note
        };
        assert!(listed_plan_note(&rubbing("a", 0.004), true));
        assert!(!listed_plan_note(&note("rubbing", RUBS), true));
        let mut spindle = note("rubbing", RUBS);
        spindle["cause"] = cause("feeds.spindle_top_speed", 81.3, 400.1, RUBS);
        assert!(!listed_plan_note(&spindle, true));
        let grouped = group_notes(vec![
            rubbing("a", 0.004),
            rubbing("a", 0.006),
            rubbing("b", 0.004),
        ]);
        let observed: Vec<Vec<_>> = grouped
            .iter()
            .map(|group| {
                rows(&group["targets"])
                    .map(|target| (target["op"].clone(), target["cause"]["observed"].clone()))
                    .collect()
            })
            .collect();
        assert_eq!(
            observed,
            [
                vec![(json!("a"), json!(0.004)), (json!("a"), json!(0.006))],
                vec![(json!("b"), json!(0.004))],
            ]
        );
        assert!(!listed_plan_note(
            &note("rubbing", cutting_spring_pass_note()),
            true
        ));
        assert!(listed_plan_note(&note("left", "Stock left"), false));
        assert!(!listed_plan_note(&note("left", "Stock left"), true));
        assert!(!listed_plan_note(&note("limit", "Stops short"), false));
    }

    #[test]
    fn finish_coverage_keeps_each_witness_after_verification() {
        let note = |id: &str| {
            json!({
                "kind":"finish_coverage", "severity":"warning","text":"Check the ball size.",
                "target":{"op":id,"setup":"side"},
                "diagnostic":{"at":{"frame":"setup","xyz":[3.,5.,-9.]},
                    "findingEvidence":{"code":chipwise_finding::code::BALL_OBSTRUCTION,
                        "at":{"frame":"part","xyz":[3.,5.,1.]}, "id":format!("site-{id}")}}
            })
        };
        let notes = [note("a"), note("b")];
        for verified in [false, true] {
            let retained = group_notes(
                notes
                    .iter()
                    .filter(|n| listed_plan_note(n, verified))
                    .cloned()
                    .collect(),
            );
            let snapshot = json!({"setups":[{"id":"side","ops":[{"id":"a"},{"id":"b"}]}],
                "readiness":{"notes":retained}});
            let verification = json!({"problems":[]});
            let issues = crate::api::collect_issues(&snapshot, verified.then_some(&verification));
            assert_eq!(issues.len(), 2);
            for (issue, original) in issues.iter().zip(&notes) {
                assert_eq!(issue["severity"], "warn");
                assert_eq!(issue["op"]["id"], original["target"]["op"]);
                assert_eq!(issue["at"]["xyz"], json!([3., 5., -9.]));
                assert_eq!(
                    issue["findingEvidence"],
                    original["diagnostic"]["findingEvidence"]
                );
            }
        }
    }

    #[test]
    fn finish_engagement_follows_each_cut_through_verification() {
        let note = |id: &str, code: &str, frame: &str| {
            json!({
                "kind":"finish_engagement", "severity":"warning","text":"Check the preceding cut.",
                "target":{"op":id,"setup":"side"},
                "diagnostic":{"finishStockLimit":"width","code":code,
                    "at":{"frame":frame,"xyz":[3.,5.,-9.]},
                    "findingEvidence":{"code":"plan.finish_stock","id":format!("cause-{id}")}}
            })
        };
        let notes = [
            note("a", "finish_stock", "setup"),
            note("b", "finish_stock_unresolved", "part"),
        ];
        for verified in [false, true] {
            let retained = group_notes(
                notes
                    .iter()
                    .filter(|n| listed_plan_note(n, verified))
                    .cloned()
                    .collect(),
            );
            let snapshot = json!({"setups":[{"id":"side","ops":[{"id":"a"},{"id":"b"}]}],
                "readiness":{"notes":retained}});
            let verification = json!({"problems":[]});
            let issues = crate::api::collect_issues(&snapshot, verified.then_some(&verification));
            assert_eq!(issues.len(), 2);
            for (row, original) in issues.iter().zip(&notes) {
                assert_eq!(row["severity"], "warn");
                assert_eq!(row["op"]["id"], original["target"]["op"]);
                assert_eq!(row["diagnostic"], original["diagnostic"]);
                assert_eq!(
                    row["code"],
                    original["diagnostic"]["findingEvidence"]["code"]
                );
            }
            assert_eq!(issues[0]["at"]["setup"], "side");
            assert_eq!(issues[0]["at"]["xyz"], json!([3., 5., -9.]));
            assert!(issues[1]["at"].is_null());
            assert_ne!(issues[0]["title"], issues[1]["title"]);
        }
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
        // The generic 4th axis is a plain trivkins table; TCP is its own entry.
        assert_eq!(machine("xyza-table")["tcp"], json!(false));
        assert_eq!(machine("xyza-table-tcp")["tcp"], json!(true));
    }

    #[test]
    fn native_stock_contours_and_named_picks_stay_authored_when_opened() {
        let part = chipwise_cam::analyse_step(include_bytes!(
            "../../../cam/fixtures/coupons/tall-block.step"
        ))
        .unwrap();
        for targets in [
            json!({"stockChains":part.face_chains(0).unwrap()}),
            json!({"face_references":[part.face_reference(0).unwrap()]}),
            json!({"edge_references":[part.edge_reference(0).unwrap()]}),
        ] {
            let op = Operation {
                targets: Some(serde_json::from_value(targets.clone()).unwrap()),
                ..Operation::new(OpKind::Roughing)
            };
            assert_eq!(saved_targets(&op), Some(targets));
        }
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
        // The path as the planner hands it over: validated, with its limits.
        let first = chipwise_cam::ValidatedToolpath::restore(
            program.toolpaths[0].clone(),
            &program.toolpaths.options()[0],
        )
        .unwrap();
        let first = &first;
        let profile = libraries()["machines"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|item| item["id"] == planned.job.machine)
            .unwrap_or(&Value::Null);
        let whole = operation_motion_summary(&part, &planned, profile, None);
        let expected = whole.operations.get(&first.op.0).unwrap();
        let memo = chipwise::replay::ReplayMemo::default();
        let built = built_times(&part, &planned, &program.setup, first, Some(&memo)).unwrap();
        let playback = expected.last_move_end - expected.first_move_start.unwrap_or_default();
        for built in [
            &built,
            &built_times(&part, &planned, &program.setup, first, None).unwrap(),
        ] {
            assert!(
                (built["time"].as_f64().unwrap() - expected.seconds()).abs() < 1e-6,
                "{built}"
            );
            assert!(
                (built["playbackTime"].as_f64().unwrap() - playback).abs() < 1e-6,
                "{built}"
            );
        }
        // Made again as it was, in the next revision's plan, the path takes
        // the times of its first lowering instead of being lowered again.
        if memo.is_enabled() {
            let (reused, lowered) = memo.lowering_counts();
            assert!(lowered > 0);
            let again = built_times(&part, &planned, &program.setup, first, Some(&memo)).unwrap();
            assert_eq!(again, built);
            let (now_reused, now_lowered) = memo.lowering_counts();
            assert_eq!(now_lowered, lowered, "nothing was lowered again");
            assert!(now_reused > reused);
        }

        // The same path alone really does end the setup. Its published
        // and provisional times must both include the shutdown withdrawal.
        let mut single = planned.with_toolpaths(BTreeMap::from([(
            program.setup.clone(),
            [first.clone()].into_iter().collect(),
        )]));
        single.job.operations.retain(|op| op.id == first.op.0);
        // The preview carries the path with the limits it was validated
        // under, and no path for the setups that have none yet.
        for preview in &single.programs {
            let expected: &[_] = if preview.setup == program.setup {
                std::slice::from_ref(first.options())
            } else {
                &[]
            };
            assert_eq!(preview.toolpaths.options(), expected, "{}", preview.setup);
        }
        let summary = operation_motion_summary(&part, &single, profile, None);
        let last = &summary.operations[&first.op.0];
        assert!(last.setup_withdrawal > 0.);
        // What the memo keeps is the lowering, not the time: the last path
        // of its setup still keeps the withdrawal.
        let solo = built_times(&part, &single, &program.setup, first, Some(&memo)).unwrap();
        assert!((solo["time"].as_f64().unwrap() - last.seconds()).abs() < 1e-6);
        let span = last.last_move_end - last.first_move_start.unwrap();
        assert!((solo["playbackTime"].as_f64().unwrap() - span).abs() < 1e-6);
    }

    #[test]
    fn a_built_result_names_a_refusal_and_the_errors_on_a_made_path() {
        use chipwise_finding::{At, Class, Code, Finding, Frame, MoveFraction, Severity};
        let draft = Draft::new("part.step", "");
        // A setup whose zero is at model (10, 0, 0), square to the model.
        let frame = geometry::Frame {
            origin: [10., 0., 0.],
            rows: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        };
        let built = |outcome: Value, contacts: &[Finding]| {
            let kind = spec::targets::FLAT_FINISH.as_str();
            built_result(&draft, kind, &outcome, contacts, None, frame)
        };
        let refused = built(
            json!({"status":"refused","reason":"Rough: No pass reaches material.",
                "diagnostic":{"code":"no_material_remaining","stage":"Stock"}}),
            &[],
        );
        assert_eq!(refused["refused"], true);
        assert!(refused["refusal"]["title"].is_string(), "{refused}");
        assert_eq!(refused["errors"][0]["text"], refused["refusal"]["title"]);
        let trimmed =
            json!({"status":"planned","errors":[{"text":"Holder hits stock at 1.23456 mm"}]});
        let made = built(trimmed.clone(), &[]);
        assert!(made.get("refused").is_none());
        // Numbers are rounded as on the published operation.
        let text = made["errors"][0]["text"].as_str().unwrap();
        assert!(text.starts_with("Holder hits stock at 1.2"), "{text}");
        assert!(!text.contains("1.23456"), "{text}");
        assert_eq!(built(json!({"status":"planned"}), &[]), json!({}));

        // A contact the path keeps is listed after what was cut out of it,
        // where it is in the setup and on the move it names.
        let contact = Finding {
            at: Some(At {
                frame: Frame::Part,
                xyz: [12.5, 3., -1.],
            }),
            source: Some(chipwise_finding::Span { span: 4, index: 2 }),
            move_fraction: MoveFraction::new(0.25),
            detail: Some("Holder collides with remaining stock.".into()),
            ..Finding::new(
                Code::scoped("plan", "stock_contact"),
                Class::Collision,
                Severity::Error,
            )
        };
        let kept = built(trimmed, std::slice::from_ref(&contact));
        let errors = kept["errors"].as_array().unwrap();
        assert_eq!(errors.len(), 2, "{kept}");
        assert_eq!(errors[0], made["errors"][0]);
        assert_eq!(
            errors[1],
            json!({"code":"collision", "text":"Holder collides with remaining stock.",
                "at":{"frame":"setup", "xyz":[2.5, 3.0, -1.0]},
                "span":4, "item":2, "moveFraction":0.25})
        );

        // Shown in a setup turned over about X with another zero, the same
        // contact is at another place in the setup and is still itself.
        let turned_over = geometry::Frame {
            origin: [0., 0., -5.],
            rows: [[1., 0., 0.], [0., -1., 0.], [0., 0., -1.]],
        };
        let labels = DiagnosticLabels::new(Some(&draft), None);
        let shown = contact_error(&contact, None, Some(turned_over), &labels);
        assert_eq!(
            shown["at"],
            json!({"frame":"setup", "xyz":[12.5, -3.0, -4.0]})
        );
        assert_eq!(shown["span"], errors[1]["span"]);
        assert_eq!(shown["moveFraction"], errors[1]["moveFraction"]);
        // With no setup frame to show it in, it is listed without a place.
        assert!(
            contact_error(&contact, None, None, &labels)
                .get("at")
                .is_none()
        );
    }

    #[test]
    fn chuck_zero_requires_both_ends_on_the_machine_axis() {
        let profile = json!({"rotaryAxes":["A"]});
        let mut setup = json!({"fixtures":[{"id":"chuck",
            "cylinder":{"start":[-55,0,0],"end":[15,0,0]}}]});
        assert_eq!(
            chuck_centreline(&setup, &profile).as_deref(),
            Some("Y0 Z0 on the A centreline")
        );
        setup["fixtures"][0]["cylinder"]["end"][1] = json!(1.);
        assert!(chuck_centreline(&setup, &profile).is_none());
        setup["fixtures"][0]["cylinder"]["start"][1] = json!(1.);
        assert!(chuck_centreline(&setup, &profile).is_none());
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
        assert_eq!(action["setup"]["patch"]["vise"]["parallels"], true);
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
        assert_eq!(action["setup"]["patch"]["chuck"]["stickOut"], 30.0);
        let deep = json!({"code":"fixture_clearance","fixture":"chuck","penetrationMm":7.2});
        let action = chuck_clear(&draft, &op, &setup, &deep).unwrap();
        assert_eq!(action["setup"]["patch"]["chuck"]["stickOut"], 35.0);
        assert!(chuck_clear(&draft, &op, &setup, &diagnostic("vise")).is_none());
        draft.engine.setups[0].chuck.as_mut().unwrap().grip_on =
            chipwise_cam::fixtures::GripOn::ExistingBar;
        assert!(chuck_clear(&draft, &op, &setup, &diagnostic("chuck-jaw-band")).is_none());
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
            model: None,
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
    fn missing_tool_status_depends_on_selection_not_prose() {
        let draft = Draft::new("part.step", "");
        let op = Operation {
            id: "finish".into(),
            enabled: true,
            ..Operation::new(OpKind::ParallelFinish)
        };
        for (code, reason, status) in [
            (
                "no_tool",
                "The catalog contains no compatible candidate.",
                "noTool",
            ),
            (
                "cutting_data",
                "no tool assembly for cutting calculation",
                "refused",
            ),
            ("invalid_input", "no toolpath of its own", "refused"),
        ] {
            let view = operation_view(
                &draft,
                &Value::Null,
                &op,
                &Value::Null,
                &Value::Null,
                &json!({"status":"refused","reason":reason,"diagnostic":{
                    "code":code,"stage":"Selection","detail":reason}}),
                1,
                0.,
                false,
                &DiagnosticLabels::new(Some(&draft), None),
                &mut Vec::new(),
            );
            assert_eq!(view["status"], status, "{view}");
            assert_eq!(view["refusal"]["code"], code, "{view}");
        }
    }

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
                "code":"entry_blocked","stage":"Linking","detail":"Incoming stock stands 99 mm above the entry.",
                "entryBlock":"holder","stockAboveTipMm":4.25,"at":at}}),
            1,
            0.,
            false,
            &DiagnosticLabels::new(Some(&draft), None),
            &mut blockers,
        );
        assert_eq!(view["status"], "refused");
        assert_eq!(view["targetsAuthored"], false);
        assert_eq!(view["targets"], json!({}));
        assert_eq!(
            view["resolvedTargets"]["faces"],
            json!(["face-26", "face-27"])
        );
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

        let snapshot = json!({"setups":[{"id":"top","ops":[view]}],"readiness":{"notes":notes}});
        let issues = crate::api::collect_issues(&snapshot, None);
        let entry = issues
            .iter()
            .find(|issue| issue["op"]["id"] == "steep")
            .expect("entry issue");
        assert_eq!(
            entry["title"],
            "Entry clearance is unverified, so it is not in the program"
        );
        let detail = entry["detail"].as_str().unwrap();
        assert!(
            detail.contains("shank or holder") && detail.contains("4.25 mm"),
            "{entry}"
        );
        assert!(!detail.contains("99 mm"), "{entry}");
        assert_eq!(entry["severity"], "warn");
        assert_eq!(entry["at"]["xyz"], at["xyz"]);
        assert!(
            entry["fixes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|fix| fix["field"] == "floorZ"),
            "{entry}"
        );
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

    #[test]
    fn partial_chamfer_warns_once_per_operation_and_only_for_current_edges() {
        let draft = Draft::new("part.step", "");
        let setup = json!({"origin_model":[1., 0., 2.],
            "rotation":[[0.,1.,0.],[0.,0.,1.],[1.,0.,0.]]});
        let render = |id: &str, enabled, working, outcome: &Value| {
            let op = Operation {
                id: id.into(),
                setup: "side".into(),
                enabled,
                readouts: json!({"chamferNotes":[{"edge":"99", "message":"old result"}]}),
                ..Operation::new(OpKind::EdgeChamfer)
            };
            let mut notes = Vec::new();
            let row = operation_view(
                &draft,
                &Value::Null,
                &op,
                &setup,
                &Value::Null,
                outcome,
                1,
                0.,
                working,
                &DiagnosticLabels::new(Some(&draft), None),
                &mut notes,
            );
            (row, notes)
        };
        let gaps = json!({"status":"planned", "chamfer_notes":[
            {"edge":"7","location":[0.,2.,1.],"reason":"clearance","message":"Check clearance."},
            {"edge":"7","location":[0.,3.,1.],"reason":"clearance","message":"Check clearance."},
            {"edge":"9","location":[3.,6.,1.],"reason":"too_short","message":"Too short."}
        ]});
        let (row, mut notes) = render("outside", true, false, &gaps);
        assert_eq!(row["status"], "generated");
        assert_eq!(row["warning"]["text"], "Incomplete chamfer on 2 edges");
        assert_eq!(row["readouts"]["chamferNotes"], gaps["chamfer_notes"]);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0]["severity"], "warning");
        assert_eq!(notes[0]["target"]["op"], "outside");
        assert_eq!(notes[0]["target"]["edges"], json!(["edge-7", "edge-9"]));
        let snapshot = json!({"setups":[{"id":"side","ops":[row]}],
            "readiness":{"notes":group_notes(notes.clone())}});
        let issues = crate::api::collect_issues(&snapshot, None);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0]["at"]["setup"], "side");
        assert_eq!(issues[0]["at"]["xyz"], json!([2., -1., -1.]));
        assert_eq!(issues[0]["detail"], "Check clearance.");
        notes.extend(render("rims", true, false, &gaps).1);
        assert_eq!(group_notes(notes).len(), 2);
        for (row, notes) in [
            render("off", false, false, &gaps),
            render("busy", true, true, &gaps),
            render("clean", true, false, &json!({"status":"planned"})),
        ] {
            assert!(row["warning"].is_null() && notes.is_empty());
            assert!(row["readouts"]["chamferNotes"].is_null());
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
            model: None,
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
    fn reset_removes_previous_plan_override_tags_from_the_planning_view() {
        let mut draft = Draft::new("part.step", "");
        let mut op = Operation {
            id: "finish".into(),
            setup: "top".into(),
            enabled: true,
            ..Operation::new(OpKind::ParallelFinish)
        };
        op.overrides
            .insert("finish_end".into(), json!([4., 5., 6.]));
        op.overrides.insert("pass_angle_deg".into(), json!(35.));
        op.params = json!({
            "finish_start":{"source":"override", "value":[1.,2.,3.]},
            "finish_end":{"source":"override", "value":[4.,5.,6.]},
            "passAngle":{"source":"override", "value":35., "calc":0.},
        });
        draft.engine.operations.push(op);
        draft
            .ops
            .entry("finish".into())
            .or_default()
            .params
            .insert("finishStart".into(), json!([1., 2., 3.]));
        let part = Part {
            model: None,
            sha256: String::new(),
            bbox: chipwise_cam::Bounds {
                min: [0.; 3],
                max: [10.; 3],
            },
            analysis: json!({}),
            mesh: json!({}),
        };
        let render = |draft: &Draft| {
            operation_view(
                draft,
                &Value::Null,
                &draft.engine.operations[0],
                &Value::Null,
                &Value::Null,
                &json!({"status":"generated"}),
                1,
                0.,
                true,
                &DiagnosticLabels::new(Some(draft), None),
                &mut Vec::new(),
            )
        };
        let before = render(&draft);
        assert_eq!(
            before["params"]["finishStart"]["value"],
            json!([1., 2., 3.])
        );
        assert_eq!(before["params"]["passAngle"]["value"], 35.);
        draft
            .edit(
                "edit",
                Some("finish"),
                &json!({"reset":["finishStart","pass_angle_deg"]}),
                None,
                &part,
            )
            .unwrap();
        let after = render(&draft);
        assert_eq!(after["status"], "planning", "{after}");
        assert!(after["params"]["finishStart"]["value"].is_null(), "{after}");
        assert_ne!(after["params"]["passAngle"]["value"], 35., "{after}");
        assert_ne!(
            after["params"]["passAngle"]["source"], "override",
            "{after}"
        );
        assert_eq!(
            after["params"]["finishEnd"], before["params"]["finishEnd"],
            "{after}"
        );
    }

    #[test]
    fn rejected_cuts_belong_only_to_the_current_outcome() {
        let draft = Draft::new("part.step", "");
        let gaps = json!({"count":1, "tracesPart":[{"code":"plan.final_retract","tips":[[1,2,3],[4,5,6]]}]});
        let render = |enabled, working, outcome: Value| {
            let op = Operation {
                readouts: json!({"cutOmissions":{"count":99}}),
                enabled,
                ..Operation::new(OpKind::ScallopFinish)
            };
            let mut notes = Vec::new();
            let view = operation_view(
                &draft,
                &Value::Null,
                &op,
                &Value::Null,
                &json!({}),
                &outcome,
                1,
                0.,
                working,
                &DiagnosticLabels::new(Some(&draft), None),
                &mut notes,
            );
            view["readouts"]["cutOmissions"].clone()
        };
        for status in ["planned", "refused", "skipped"] {
            let outcome = json!({"status":status,"cutOmissions":gaps});
            assert_eq!(render(true, false, outcome.clone()), gaps);
            assert!(render(true, true, outcome.clone()).is_null());
            assert!(render(false, false, outcome).is_null());
            assert!(render(true, false, json!({"status":status})).is_null());
        }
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
    fn rotary_stop_is_visible_while_the_cut_is_still_planned() {
        let draft = Draft::new("shaft.step", "");
        let stop = "Stops 2.4 mm short of the tailstock";
        let op = Operation {
            id: "journal".into(),
            setup: "bar".into(),
            readouts: json!({"rotaryStop":stop, "limitNotes":[stop]}),
            ..Operation::new(OpKind::RotaryFinish)
        };
        let mut notes = Vec::new();
        let view = operation_view(
            &draft,
            &Value::Null,
            &op,
            &Value::Null,
            &json!({}),
            &json!({"status":"planned"}),
            1,
            0.,
            false,
            &DiagnosticLabels::new(Some(&draft), None),
            &mut notes,
        );
        assert_eq!(view["warning"]["text"], stop);
        assert!(notes.iter().any(|note| note["kind"] == "rotary_stop"
            && note["target"]["op"] == "journal"
            && note["text"] == stop));
    }

    #[test]
    fn contour_inspector_context_comes_from_resolved_wall_bands() {
        let draft = Draft::new("part.step", "");
        let op = Operation::new(OpKind::OutsideProfile);
        let render = |geometry: &Value| {
            operation_view(
                &draft,
                &Value::Null,
                &op,
                &Value::Null,
                geometry,
                &json!({"status":"refused"}),
                1,
                0.,
                false,
                &DiagnosticLabels::new(Some(&draft), None),
                &mut Vec::new(),
            )
        };
        let wall = json!({"wall_bands":[{
            "faces":[3, 4], "side":"outside", "floor_z":-2.
        }]});
        let edge = json!({"guide_profile":[[0., 0., 0.]], "closed":true});
        assert_eq!(render(&wall)["inspectorContext"]["contourMode"], "wall");
        assert_eq!(render(&edge)["inspectorContext"]["contourMode"], "profile");
        let needs_side =
            |geometry: &Value| render(geometry)["inspectorContext"]["needsContourSide"].clone();
        assert_eq!(needs_side(&wall), false);
        assert_eq!(needs_side(&edge), true);
        let mut picked = edge.clone();
        picked["chain_side"] = json!("on");
        let mut inherited = edge.clone();
        inherited["guide_side"] = json!("inside");
        assert_eq!(needs_side(&json!({"regions":[picked, inherited]})), false);
        assert_eq!(needs_side(&json!({"regions":[inherited, edge]})), true);
        assert!(render(&Value::Null).get("inspectorContext").is_none());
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
    fn bore_feed_is_shown_at_the_tool_center_before_rounding() {
        let draft = Draft::new("part.step", "");
        let op = Operation {
            calculated: Some(json!({
                "operation_kind":"bore", "spindle_rpm":10349.9,
                "feed_mm_min":69.8625, "plunge_mm_min":54.45, "chipload_mm":0.023625,
            })),
            ..Operation::new(OpKind::Holes)
        };
        let view = operation_view(
            &draft,
            &Value::Null,
            &op,
            &Value::Null,
            &json!({}),
            &json!({"status":"generated"}),
            1,
            0.,
            false,
            &DiagnosticLabels::new(Some(&draft), None),
            &mut Vec::new(),
        );
        let readouts = &view["readouts"];
        assert_eq!(readouts["programmedSpindleRpm"], 10350.);
        assert_eq!(readouts["borePasses"]["boring"]["feedMmMin"], 69.8625);
        assert_eq!(readouts["borePasses"]["ramp"]["feedMmMin"], 54.45);
        assert_eq!(readouts["chipLoad"], 0.0236);
    }

    #[test]
    fn cutter_types_follow_authored_hole_methods_and_leave_automatic_groups_open() {
        let draft = Draft::new("part.step", "");
        let mut op = Operation::new(OpKind::Holes);
        op.calculated = Some(json!({"operation_kind":"drilling","peck_mm":2}));
        let types = |op: &Operation| {
            operation_view(
                &draft,
                &Value::Null,
                op,
                &Value::Null,
                &Value::Null,
                &Value::Null,
                1,
                0.,
                false,
                &DiagnosticLabels::new(Some(&draft), None),
                &mut Vec::new(),
            )["toolTypes"]
                .clone()
        };
        assert_eq!(types(&op), json!(["drill", "end_mill"]));
        op.overrides.insert("hole_method".into(), json!("bore"));
        assert_eq!(types(&op), json!(["end_mill"]));
        op.overrides.clear();
        op.method = Some("peck".into());
        assert_eq!(types(&op), json!(["drill"]));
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
