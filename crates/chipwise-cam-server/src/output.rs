//! Checked TCP posting and setup sheet views.
//!
//! The workbench posts one independently checked TCP program per setup.
//! Multi-setup single-file output and mapping display chords to physical NC
//! lines are deferred until production strategies can exercise them.

use chipwise_cam::{NO_TOOLPATHS, Part, Planned, SetupProgram};
use chipwise_post::tcp;
use chipwise_report::program_facts::{ProgramFacts, extract_program_facts};
use chipwise_toolpath::MAX_WEAR_RADIUS_MM;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

use crate::presentation::{self, DiagnosticLabels};
use chipwise::release::{self, Candidate, HeldBy, Hold, ReplayEvidence};
use chipwise_finding::FindingEvidence;

pub(crate) use chipwise::post::{
    Lowering, PostHeader, clean_stem, lookup, post_setup_with_lowering, post_work_offset,
    program_file_name, program_number, setup_index, tcp_options,
};
use chipwise::post::{failure_finding, post_setup_reusing};

/// The workbench's name for each of a setup's operations.
pub(crate) fn operation_names(
    labels: &DiagnosticLabels,
    program: &SetupProgram,
) -> BTreeMap<String, String> {
    program
        .toolpaths
        .iter()
        .filter_map(|path| Some((path.op.0.clone(), labels.operation(&path.op.0)?.to_owned())))
        .collect()
}

#[path = "output/verification.rs"]
mod verification;
pub(crate) use verification::{
    blocks_post, can_accept, empty_verification, format_verification, region_review_key,
    simulation_evidence, stock_review, verification_response,
};

#[path = "output/holds.rs"]
mod holds;

pub struct Posted {
    pub response: Value,
    pub files: Vec<(String, String)>,
    /// Each setup's decision, as the response lists it.
    pub decisions: Vec<release::SetupDecision>,
    /// Each program held back, with what holds it.
    pub held: Vec<HeldFile>,
}

/// A program that was not handed over: its file name and its setup's holds.
pub struct HeldFile {
    pub name: String,
    pub setup: chipwise::HeldSetup,
}

pub(crate) fn replay_keys(part: &Part, planned: &Planned) -> release::ReplayKeys {
    release::ReplayKeys::new(part, planned, env!("CHIPWISE_CAM_BUILD_FINGERPRINT"))
}

pub fn post(
    part: &Part,
    planned: &Planned,
    snapshot: &Value,
    request: &Value,
    rev: u64,
    file_base: &str,
    verification: Option<&Value>,
    replayed: &dyn Fn(&str) -> Option<Lowering>,
) -> Result<Posted, String> {
    if !planned.has_toolpaths() {
        return Err(NO_TOOLPATHS.into());
    }
    if !request.is_object() {
        return Err("Post options must be an object".into());
    }
    let post_id = request["post"]
        .as_str()
        .unwrap_or(&planned.job.postprocessor);
    let processor = lookup(post_id)?;
    let extension = processor.file_extension();
    let stem = file_stem(
        request["fileName"]
            .as_str()
            .filter(|name| !name.is_empty())
            .unwrap_or(&planned.job.step.filename),
        extension,
    )?;
    let setups: Vec<_> = planned
        .programs
        .iter()
        .filter(|setup| !setup.toolpaths.is_empty())
        .collect();
    let single = match request["split"].as_str().unwrap_or("perSetup") {
        "perSetup" => false,
        "single" if setups.len() == 1 => true,
        "single" => return Err("TCP posting requires one file per setup".into()),
        _ => return Err("split must be perSetup or single".into()),
    };
    let options = tcp_options(planned, request.get("options"))?;
    // A line for each program's header, such as a part number.
    let comment = match &request["comment"] {
        Value::Null => None,
        Value::String(text) => Some(text.as_str()),
        _ => return Err("comment must be text".into()),
    };
    let base_number = match request.get("programNumber") {
        None => planned.effective_post_options.program_number,
        Some(value) if value == "" => None,
        Some(value) => Some(parse_program_number(value)?),
    };
    let labels = DiagnosticLabels::from_snapshot(snapshot, planned);
    // A request may override the post. Even identical text does not prove
    // the same controller semantics. Compare resolved dialects (including aliases).
    let current = verification.filter(|report| {
        report["current"] == true
            && report["rev"] == rev
            && lookup(&planned.job.postprocessor)
                .is_ok_and(|dialect| dialect.id() == processor.id())
    });
    let mut verified = current.is_some();
    let mut replays: BTreeMap<String, ReplayEvidence> =
        match current.and_then(|report| report.get("replays")) {
            Some(replays) => {
                serde_json::from_value(replays.clone()).map_err(|error| error.to_string())?
            }
            None => BTreeMap::new(),
        };
    if let Some(report) = current {
        let keys = replay_keys(part, planned);
        let mut prior = None;
        for setup in planned.programs.iter().filter(|p| !p.toolpaths.is_empty()) {
            let id = &setup.setup;
            prior = replays
                .get(id)
                .and_then(|replay| keys.identity(id, replay, prior.as_deref()))
                .filter(|key| report["evidence"][id].as_str() == Some(key.as_str()));
            if prior.is_none() {
                verified = false;
                replays.remove(id);
            }
        }
    }
    let mut decisions = Vec::new();
    let accepted: BTreeSet<_> = current
        .into_iter()
        .flat_map(|report| report["problems"].as_array().into_iter().flatten())
        .filter(|problem| problem["accepted"] == true)
        .filter_map(|problem| problem["finding"].as_str().map(str::to_owned))
        .collect();
    // Keep server-only holds (including a verification that could not run).
    // The kernel weighs the planner and replay facts in their original form.
    let replay_errors: BTreeSet<_> = replays
        .values()
        .flat_map(|r| &r.findings)
        .filter(|finding| finding.blocks_post())
        .map(|finding| finding.id())
        .collect();
    let host_holds: Vec<Hold> = snapshot["readiness"]["blockers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|blocker| {
            if blocker["kind"]
                .as_str()
                .is_some_and(release::plan_blocker_holds)
                && blocker["target"]["problem"].is_null()
                && planned.readiness["blockers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|original| {
                        original["kind"] == blocker["kind"]
                            && original["target"] == blocker["target"]
                    })
            {
                return false;
            }
            let id = &blocker["target"]["problem"];
            !current
                .into_iter()
                .flat_map(|report| report["problems"].as_array().into_iter().flatten())
                .any(|problem| {
                    !id.is_null()
                        && problem["id"] == *id
                        && problem["finding"]
                            .as_str()
                            .is_some_and(|key| replay_errors.contains(key))
                })
        })
        .map(|blocker| {
            Hold::new(
                blocker_setup(snapshot, &blocker["target"]),
                blocker["kind"].as_str().unwrap_or_default(),
                blocker["text"].as_str().unwrap_or("Unresolved job blocker"),
            )
            .with_target((&blocker["target"]).into())
        })
        .collect();
    let tools = chipwise_cam::effective_tool_library(&planned.job)?;
    let mut files = Vec::new();
    let mut skipped_setups = skipped_setup_reasons(snapshot, true);
    let mut file_infos = Vec::new();
    let mut checks = Vec::new();
    let mut sections = Vec::new();
    let mut numbers = BTreeSet::new();
    let mut wear_registers = BTreeSet::new();
    let mut limitations = BTreeSet::new();
    let mut cut_warnings = Vec::new();
    let mut held_files = Vec::new();
    let mut held = Vec::new();
    for setup in &planned.programs {
        let assess = |candidate| {
            release::decide(
                planned,
                setup,
                replays.get(&setup.setup),
                candidate,
                &accepted,
                &host_holds,
            )
        };
        if setup.toolpaths.is_empty() {
            decisions.push(assess(Candidate::NoMotion));
            continue;
        }
        let index = setup_index(planned, setup);
        let number = program_number(base_number, index)?;
        let name = program_file_name(&stem, extension, (!single).then_some(index));
        // Each held file is named with its own setup's holds once all are known.
        let held_entry = || json!({"name":name, "setup":setup.setup});
        let mut hold_file = |decision: &release::SetupDecision| {
            held.extend(chipwise::HeldSetup::of(decision).map(|setup| HeldFile {
                name: name.clone(),
                setup,
            }));
        };
        if chipwise::program::has_collision(planned, &setup.setup) {
            let decision = assess(Candidate::NoMotion);
            hold_file(&decision);
            decisions.push(decision);
            let reason = "Resolve the toolpath collision before posting.";
            skipped_setups.insert(setup.setup.clone(), reason.into());
            held_files.push(held_entry());
            continue;
        }
        let reuse = replayed(&setup.setup);
        match post_setup_reusing(
            part,
            planned,
            setup,
            processor.as_ref(),
            &options,
            PostHeader {
                number,
                comment,
                operation_names: &operation_names(&labels, setup),
            },
            reuse.as_ref(),
        ) {
            Ok(posted) => {
                let decision = assess(Candidate::Posted(&posted));
                let facts = extract_program_facts(&posted.text, &posted.readback);
                limitations.extend(posted.warnings.iter().cloned());

                // What the post wrote, held or not: its sections and facts.
                let first_section = sections.len();
                sections.extend(post_sections(setup, &posted, &tools, &name, &facts));
                let mut info = json!({
                    "name":name, "lines":posted.text.lines().count(), "bytes":posted.text.len(),
                    "setup":setup.setup, "program":format!("O{number}"),
                    "cycleTimeJerkS":posted.cycle_time_jerk_s,
                    "approachZMm":facts.approach_z_mm, "toolNumbers":facts.tool_numbers,
                    "programIdentity":decision.program_identity,
                });
                if !decision.eligible {
                    let hold = decision.holds.first().map(HeldBy::located);
                    let hold = hold.as_deref().unwrap_or("No verified program");
                    // A held program is not handed over: it is listed with
                    // what holds it, never as a file.
                    skipped_setups.insert(setup.setup.clone(), labels.text(hold));
                    held_files.push(info);
                    hold_file(&decision);
                } else {
                    skipped_setups.remove(&setup.setup);
                    numbers.extend(facts.tool_numbers.iter().copied());
                    wear_registers.extend(posted.wear_registers.iter().copied());
                    info["url"] = json!(format!("{}/{name}", file_base.trim_end_matches('/')));
                    file_infos.push(info);
                    cut_warnings.extend(posted_cut_warnings(
                        planned,
                        &decision,
                        &labels,
                        &sections[first_section..],
                        &name,
                    ));
                    files.push((name.clone(), posted.text));
                }
                // The replay holds such a program with its own finding; the
                // sheet must not call its readback a pass either.
                let (status, text) = match posted.checks.axis_departure {
                    Some(departure) if !posted.checks.holds_planned_axis() => (
                        "fail",
                        format!(
                            "The posted tool axis is {:.1}° from the planned axis (line {})",
                            departure.degrees, departure.line
                        ),
                    ),
                    _ => ("pass", "Program readback matches lowered motion".to_owned()),
                };
                let mut check = json!({
                    "id":format!("{}-readback", setup.setup), "status":status, "setup":setup.setup,
                    "file":name, "text":text,
                    "source":"chipwise-post", "evidence":posted.checks,
                });
                if let Some(departure) = posted.checks.axis_departure
                    && !posted.checks.holds_planned_axis()
                    && let Some(witness) = holds::axis_witness(&decision, departure.line)
                {
                    check["finding"] = json!(witness);
                }
                checks.push(check);
                decisions.push(decision);
            }
            Err(error) => {
                let finding = failure_finding(&error, setup);
                let decision = assess(Candidate::Failed(&finding));
                hold_file(&decision);
                decisions.push(decision);
                let reason = labels.text(&finding.text());
                skipped_setups.insert(setup.setup.clone(), reason.clone());
                let reason = format!("Setup {}: {reason}", setup.setup);
                checks.push(json!({
                    "id":format!("{}-post", setup.setup), "status":"fail", "setup":setup.setup,
                    "text":reason, "finding":FindingEvidence::from(&finding),
                }));
                held_files.push(held_entry());
            }
        }
    }
    // One line and one entry for each hold of each setup, by its own cause
    // and place; with several setups each line names its setup.
    let issues = holds::Issues::new(snapshot, current);
    let shown = holds::show(&decisions, &labels, &issues);
    for file in &mut held_files {
        holds::attribute(file, &shown);
    }
    let blockers: Vec<_> = shown.iter().map(|shown| shown.line.clone()).collect();
    let held_by: Vec<_> = shown.into_iter().map(|shown| shown.entry).collect();
    let state = holds::state(&decisions, verified).unwrap_or_else(|| {
        snapshot["readiness"]["state"]
            .as_str()
            .expect("snapshot readiness state")
    });
    let program_tools: Vec<_> = numbers
        .iter()
        .map(|number| {
            let description = tool_record(&tools, *number).map(presentation::tool_description);
            json!({"number":number, "description":description})
        })
        .collect();
    let mut warnings = listed(&issues, "warn");
    warnings.extend(cut_warnings);
    let mut response = json!({
        "rev":rev, "files":file_infos, "sections":sections, "checks":checks,
        "skippedSetups":skipped_setups,
        "toolNumbers":numbers, "programTools":program_tools,
        "export":{"state":state, "eligible":!files.is_empty(), "decisions":decisions,
            "blockedReasons":blockers, "limitations":limitations,
            "warnings":warnings},
    });
    if !blockers.is_empty() {
        response["export"]["heldBy"] = json!(held_by);
    }
    if !held_files.is_empty() {
        response["export"]["held"] = json!(held_files);
    }
    if !wear_registers.is_empty() {
        response["cutterWear"] = json!({
            "registers":wear_registers,
            "maxDiameterMm":2.0 * MAX_WEAR_RADIUS_MM,
        });
    }
    Ok(Posted {
        response,
        files,
        decisions,
        held,
    })
}

/// Only emitted operations of a released file. An omission or changed
/// objective remains advisory and cannot affect the release decision.
fn posted_cut_warnings(
    planned: &Planned,
    decision: &release::SetupDecision,
    labels: &DiagnosticLabels,
    sections: &[Value],
    file: &str,
) -> Vec<Value> {
    use presentation::cut_outcome::{exterior_text, intervals, omitted_text};
    let mut warnings = Vec::new();
    for outcome in &planned.operation_outcomes {
        let Some(operation) = outcome["id"].as_str().filter(|id| {
            outcome["setup"] == decision.setup
                && decision
                    .operations
                    .iter()
                    .any(|op| op.id == *id && op.emitted)
        }) else {
            continue;
        };
        let Some(result) = planned.outcome(&decision.setup, operation) else {
            continue;
        };
        let name = labels.operation(operation).unwrap_or(operation);
        let mut warn = |title: &str| {
            warnings.push(json!({
                "text": format!("{file} / {name}: {title}"), "title": title,
                "target": {"op": operation, "setup": decision.setup},
            }));
        };
        if let Some(chipwise_cam::intent::Target::Roughing(goal)) = result.intent.map(|i| &i.target)
            && let Some(stop) = goal.exterior_stop().filter(|stop| stop.vise_limited())
        {
            let mut text = exterior_text(stop);
            if let Some(z) = sections
                .iter()
                .find(|row| row["op"] == operation)
                .and_then(|row| row["bottomZMm"].as_f64())
            {
                text.push_str(&format!(
                    " Decoded minimum for the whole operation in setup coordinates Z{z:.4} mm."
                ));
            }
            warn(&text);
        }
        if let Some(cuts) = result.omitted.filter(|cuts| !cuts.is_empty())
            && let Some(summary) = omitted_text(&outcome["cutOmissions"])
        {
            warn(&summary);
            for gap in intervals(cuts) {
                if let Some(text) = gap["text"].as_str() {
                    warn(text);
                }
            }
        }
        // Keep the planner's significance threshold for routine corner residue.
        if let Some(text) = outcome["stockLeft"]["text"].as_str() {
            let location: Option<[f64; 3]> =
                serde_json::from_value(outcome["stockLeft"]["xyzPart"].clone()).ok();
            match location {
                Some([x, y, z]) => warn(&format!("{text} near part X{x:.2}, Y{y:.2}, Z{z:.2} mm")),
                None => warn(text),
            }
        }
    }
    warnings
}

/// The open issues of one severity as the Issues list words them: what
/// holds a post (`blocks-post`), or the warnings it was posted past
/// (`warn`). Each is one line, first the toolpath or setup it is about,
/// then why, and keeps the issue's target and place so the workbench can go
/// there. An issue that follows from another is not named.
fn listed(issues: &holds::Issues, severity: &str) -> Vec<Value> {
    issues
        .listed
        .iter()
        .filter(|issue| {
            issue["severity"] == severity
                && issue["accepted"] != true
                && issue["causedBy"].is_null()
        })
        .map(|issue| {
            let title = issue["title"].as_str().unwrap_or_default();
            let line = match issue["op"]["name"]
                .as_str()
                .or_else(|| issue["setup"]["name"].as_str())
            {
                Some(name) if !title.starts_with(name) => format!("{name}: {title}"),
                _ => title.to_owned(),
            };
            json!({"text":line, "title":issue["title"], "target":issue["target"],
                "op":issue["op"], "setup":issue["setup"], "at":issue["at"]})
        })
        .collect()
}

/// The setup a readiness blocker is about: its own, or its toolpath's.
/// `None` for one about the whole job.
fn blocker_setup(snapshot: &Value, target: &Value) -> Option<String> {
    if let Some(setup) = target["setup"].as_str() {
        return Some(setup.to_owned());
    }
    let op = target["op"].as_str()?;
    snapshot["setups"].as_array()?.iter().find(|setup| {
        setup["ops"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|candidate| candidate["id"] == op)
    })?["id"]
        .as_str()
        .map(str::to_owned)
}

fn tool_record(tools: &Value, number: u32) -> Option<&Value> {
    tools["tools"]
        .as_array()?
        .iter()
        .find(|tool| tool["number"].as_u64() == Some(u64::from(number)))
}

fn post_sections(
    setup: &SetupProgram,
    posted: &tcp::Posted,
    tools: &Value,
    name: &str,
    facts: &ProgramFacts,
) -> Vec<Value> {
    setup
        .toolpaths
        .iter()
        .enumerate()
        .filter_map(|(index, path)| {
            let mut lines = posted
                .move_lines
                .iter()
                .filter(|movement| movement.operation == index)
                .filter_map(|movement| movement.lines);
            let first = lines.next()?;
            let last = lines.last().unwrap_or(first);
            let mut heights = json!(posted.operation_heights[index]);
            if let Some(z) = facts.highest_rapid_z_mm(first.first, last.last) {
                heights["highest_rapid_z_mm"] = json!(z);
            }
            let tool_number = tools["tools"]
                .as_array()?
                .iter()
                .find(|tool| tool["id"] == path.tool.0)?["number"]
                .as_u64()?;
            Some(json!({
                "op":path.op.0, "setup":setup.setup, "file":name,
                "startLine":first.first, "endLine":last.last, "toolNumbers":[tool_number],
                "spindleSpeedsRpm":posted.spindle_speeds_rpm[index],
                "cutFeeds":posted.cut_feeds[index],
                "heights":heights,
                "bottomZMm":facts.bottom_z_mm(first.first, last.last),
                "pathControl":posted.path_control[index],
            }))
        })
        .collect()
}

#[cfg(test)]
pub(crate) fn post_setup(
    part: &Part,
    planned: &Planned,
    program: &SetupProgram,
    dialect: &dyn tcp::Dialect,
    options: &tcp::Options,
    number: u32,
    labels: &DiagnosticLabels,
) -> Result<tcp::Posted, String> {
    Ok(post_setup_reusing(
        part,
        planned,
        program,
        dialect,
        options,
        PostHeader {
            number,
            comment: None,
            operation_names: &operation_names(labels, program),
        },
        None,
    )?)
}

fn parse_program_number(value: &Value) -> Result<u32, String> {
    value
        .as_str()
        .and_then(|text| text.trim().trim_start_matches(['O', 'o']).parse().ok())
        .or_else(|| u32::try_from(value.as_u64()?).ok())
        .filter(|number| *number > 0)
        .ok_or_else(|| "programNumber must be a positive number, optionally introduced by O".into())
}

fn file_stem(value: &str, extension: &str) -> Result<String, String> {
    let mut name = value.trim();
    for suffix in [extension, "step", "stp"] {
        if let Some((stem, actual)) = name.rsplit_once('.') {
            if actual.eq_ignore_ascii_case(suffix) {
                name = stem;
                break;
            }
        }
    }
    if name.is_empty()
        || name.len() > 160
        || name.contains(['/', '\\'])
        || name == "."
        || name == ".."
    {
        return Err("Use a file name without a path (up to 160 characters)".into());
    }
    Ok(clean_stem(name))
}

pub fn setup_sheet(
    mut job: Value,
    verification: Option<&Value>,
    post: Option<&Posted>,
    generated_at: &str,
    libraries: &Value,
) -> Result<chipwise_report::SheetModel, serde_json::Error> {
    let skipped_setups = if post.is_none() {
        skipped_setup_reasons(&job, false)
    } else {
        BTreeMap::new()
    };
    // The editor stores the authored choice. The report describes what ran.
    if let Some(coolant) = job
        .pointer("/settings/coolantStatus/value")
        .and_then(Value::as_str)
    {
        job["settings"]["coolant"] = json!(coolant);
    }
    // The snapshot can clear optional controls with null. The report uses
    // defaults when those fields are absent.
    if let Some(origin) = job.pointer_mut("/settings/origin") {
        for key in ["x", "y", "z"] {
            omit_null(origin, key);
        }
    }
    if let Some(stock) = job.pointer_mut("/settings/stock") {
        for key in ["mode", "perSide"] {
            omit_null(stock, key);
        }
        if let Some(offsets) = stock.get_mut("perSide").and_then(Value::as_object_mut) {
            for (api, report) in [
                ("minX", "left"),
                ("maxX", "right"),
                ("minY", "front"),
                ("maxY", "back"),
            ] {
                if let Some(value) = offsets.shift_remove(api) {
                    offsets.insert(report.into(), value);
                }
            }
        }
    }
    for setup in job
        .get_mut("setups")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        omit_null(setup, "fixture");
        if let Some(vise) = setup.pointer_mut("/fixtures/vise") {
            omit_null(vise, "axis");
        }
        for op in setup
            .get_mut("ops")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            omit_null(op, "reason");
            // Only the current operation projection can supply these. The
            // sheet already reads its posted depth from the checked section.
            let Some(readouts) = op.get_mut("readouts").filter(|v| v.is_object()) else {
                continue;
            };
            let gaps = &readouts["cutOmissions"];
            let notes: Vec<_> = [
                &readouts["machiningTarget"]["exterior"]["text"],
                &gaps["summary"],
            ]
            .into_iter()
            .chain(presentation::rows(&gaps["intervals"]).map(|gap| &gap["text"]))
            .filter(|value| value.is_string())
            .cloned()
            .collect();
            if !notes.is_empty() {
                let mut current = readouts["notes"].take();
                if let Some(items) = current.as_array_mut() {
                    items.extend(notes);
                    readouts["notes"] = current;
                } else {
                    readouts["notes"] = Value::Array(notes);
                }
            }
        }
    }
    for fixture in job
        .pointer_mut("/fixtures/items")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        omit_null(fixture, "name");
    }
    let tools: Vec<_> = job["toolLibrary"].as_array().or_else(|| libraries["tools"].as_array()).into_iter().flatten().map(|tool| json!({
        "id":tool["id"], "number":tool["number"], "description":presentation::tool_description(tool), "kind":tool["kind"],
        "dia":tool["diameter"], "flutes":tool["flutes"], "fluteLen":tool["fluteLength"],
        "oal":tool["overall_length"], "stickout":tool["stickout"],
    })).collect();
    let input = json!({
        "job":job, "verify":verification, "post":post.map(|post| &post.response), "tools":tools,
        "machines":libraries["machines"], "materials":libraries["materials"],
        "generatedAt":generated_at, "skippedSetups":skipped_setups,
    });
    let input: chipwise_report::ReportInput = serde_json::from_value(input)?;
    Ok(chipwise_report::build_model(&input))
}

fn skipped_setup_reasons(snapshot: &Value, post_attempted: bool) -> BTreeMap<String, String> {
    let blockers = || {
        snapshot["readiness"]["blockers"]
            .as_array()
            .into_iter()
            .flatten()
    };
    let global = blockers().find_map(|issue| {
        (issue["kind"] != "noToolpaths"
            && issue["target"]["setup"].is_null()
            && issue["target"]["op"].is_null())
        .then(|| issue["text"].as_str().or_else(|| issue.as_str()))
        .flatten()
        .filter(|text| !text.trim().is_empty())
    });
    snapshot["setups"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|setup| {
            let id = setup["id"].as_str()?;
            let blocker = blockers().find_map(|issue| {
                let target = &issue["target"];
                let scoped = target["setup"].as_str().map_or_else(
                    || {
                        target["op"].is_string()
                            && setup["ops"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .any(|op| op["id"] == target["op"])
                    },
                    |target_setup| target_setup == id,
                );
                let text = issue["text"].as_str()?;
                (scoped && !text.trim().is_empty()).then_some(text)
            });
            let reason = blocker.or(global).unwrap_or_else(|| {
                if post_attempted || snapshot["programEmpty"] == true {
                    "No toolpaths are available for this setup"
                } else if snapshot["readiness"]["state"] == "checking" {
                    "Planning or verification is still pending"
                } else {
                    "No program has been posted for this revision"
                }
            });
            Some((id.to_owned(), reason.to_owned()))
        })
        .collect()
}

fn omit_null(value: &mut Value, key: &str) {
    if let Some(record) = value.as_object_mut()
        && record.get(key).is_some_and(Value::is_null)
    {
        record.shift_remove(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A held post names each toolpath or setup that holds it and why, with
    /// the target the Issues list gives it. What only follows from another
    /// is not named.
    #[test]
    fn a_held_post_names_what_holds_it() {
        let snapshot = json!({
            "readiness": {"blockers": [
                {"kind":"operation","text":"Chamfer: The edge could not be cut","target":{"op":"op-4"}},
                {"kind":"limit","text":"The toolpath cannot run","target":{"problem":1,"setup":"top","op":"op-1"}},
            ]},
            "setups": [{"id":"top","name":"Top","ops":[{"id":"op-1","name":"Face"},{"id":"op-4","name":"Chamfer"}]}],
        });
        let verification = json!({"problems": [
            {"id":1,"severity":"error","kind":"limit","code":"lower.invalid_toolpath",
             "text":"The toolpath cannot run","setup":"top","op":"op-1","finding":"why-1"},
            {"id":2,"severity":"error","kind":"rapid_into_stock","code":"replay.rapid_into_stock",
             "text":"Cutter contacts stock during a rapid","setup":"top","op":"op-4",
             "xyz":[1.0,2.0,3.0],"finding":"rapid-4","causedByFinding":"why-1"},
        ]});
        let held = listed(
            &holds::Issues::new(&snapshot, Some(&verification)),
            "blocks-post",
        );
        let lines: Vec<_> = held
            .iter()
            .map(|entry| entry["text"].as_str().unwrap())
            .collect();
        assert_eq!(
            lines,
            [
                "Face: The toolpath cannot run",
                "Chamfer: The edge could not be cut"
            ],
            "{held:#?}"
        );
        assert_eq!(held[1]["target"]["op"], "op-4");
        assert_eq!(held[1]["op"]["id"], "op-4");
        assert_eq!(held[0]["setup"]["id"], "top");
    }

    #[test]
    fn setup_sheet_keeps_targets_across_grouped_and_stale_warnings() {
        let job = json!({
            "rev":11, "file":{"name":"part.step"},
            "setups":[{"id":"top","ops":[{"id":"face","name":"Face"},{"id":"wall","name":"Wall"}]}],
            "readiness":{"state":"ready","notes":[
                {"kind":"vise","severity":"warning","text":"Check the jaw height",
                 "count":2, "target":{"op":"face","setup":"top"},
                 "targets":[{"op":"face","setup":"top"},{"op":"wall","setup":"top"}]},
                {"kind":"left","severity":"warning","text":"Clamp obstructs the path",
                 "target":{"op":"face","setup":"top","fixture":"near","problem":1}},
                {"kind":"left","severity":"warning","text":"Clamp obstructs the path",
                 "target":{"op":"face","setup":"top","fixture":"far","problem":2}}
            ]}
        });
        let warnings = listed(&holds::Issues::new(&job, None), "warn");
        assert!(!warnings.is_empty());
        let post = Posted {
            response: json!({"rev":11,"export":{"eligible":true,"state":"ready","warnings":warnings}}),
            files: Vec::new(),
            decisions: Vec::new(),
            held: Vec::new(),
        };
        // Local problem numbers can recur on an unrelated revision.
        let stale = json!({"rev":10,"current":true,"problems":[
            {"id":1,"kind":"left","severity":"note","text":"Old stock","setup":"top","op":"face"}
        ]});
        for (report, posted) in [(None, None), (None, Some(&post)), (Some(&stale), None)] {
            let sheet = setup_sheet(job.clone(), report, posted, "", &json!({})).unwrap();
            let sheet = serde_json::to_value(sheet).unwrap();
            let warnings = sheet["warnings"].as_array().expect("located warnings");
            let mut targets: Vec<_> = warnings
                .iter()
                .map(|w| {
                    (
                        w["setup"].as_str().unwrap(),
                        w["op"].as_str().unwrap(),
                        w["fixture"].as_str().unwrap_or_default(),
                    )
                })
                .collect();
            targets.sort_unstable();
            assert_eq!(
                targets,
                [
                    ("top", "face", ""),
                    ("top", "face", "far"),
                    ("top", "face", "near"),
                    ("top", "wall", "")
                ],
                "{warnings:?}"
            );
        }
    }

    #[test]
    fn setup_sheet_keeps_each_tool_and_measured_limit() {
        let target = |tool: &str, observed: f64, text: &str| {
            json!({
                "op":"face", "tool":{"id":tool},
                "cause":{"code":"feeds.spindle_top_speed","observed":observed,
                         "limit":400.1,"unit":"m/min","spindle_max_rpm":10350.,"text":text}
            })
        };
        let job = json!({
            "rev":3, "file":{"name":"part.step"},
            "setups":[{"id":"top","ops":[{"id":"face","name":"Face"}]}],
            "readiness":{"notes":[{"kind":"speed_limit","text":"Spindle limited",
                "targets":[target("t1", 195.1, "Limited"), target("t1", 195.1, "Reworded"),
                           target("t1", 200.0, "Limited"), target("t2", 195.1, "Limited")]}]}
        });
        let sheet = setup_sheet(job, None, None, "", &json!({})).unwrap();
        let sheet = serde_json::to_value(sheet).unwrap();
        let warnings = sheet["warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), 3, "{warnings:?}");
        for (tool, observed) in [("t1", 195.1), ("t1", 200.0), ("t2", 195.1)] {
            assert!(
                warnings.iter().any(|w| {
                    w["op"] == "face"
                        && w["tool"]["id"] == tool
                        && w["cause"]["observed"] == observed
                        && w["cause"]["limit"] == 400.1
                        && w["cause"]["code"] == "feeds.spindle_top_speed"
                }),
                "{warnings:?}"
            );
        }
    }

    #[test]
    fn setup_sheet_separates_fixture_warnings_from_stock_notes() {
        // The target and wording cannot distinguish a stock observation
        // from the planner's warning that a fixture obstructs a cut.
        let text = chipwise_cam::verification::fixture_leftover_message("K1");
        for (severity, expected) in [("note", 0), ("warning", 1)] {
            let mut job = json!({
                "rev":11, "file":{"name":"part.step"},
                "readiness":{"notes":[
                    {"kind":"left", "severity":severity, "text":text,
                     "target":{"op":"face","setup":"top","fixture":"K1"}}
                ]},
                "setups":[{"id":"top", "ops":[{"id":"face", "name":"Face stock"}]}],
            });
            let verify = json!({"rev":11,"current":true,"problems":[
                {"id":1,"kind":"left","severity":severity,"text":text,
                 "op":"face","setup":"top","fixture":"K1"}
            ]});
            for report in [None, Some(&verify)] {
                if report.is_some() {
                    job["readiness"]["notes"][0]["target"]["problem"] = json!(1);
                }
                let sheet = setup_sheet(job.clone(), report, None, "", &json!({})).unwrap();
                let count = sheet
                    .checks
                    .iter()
                    .filter(|note| note.text.contains(text.trim_end_matches('.')))
                    .count();
                assert_eq!(count, expected, "{severity} {report:?} {:?}", sheet.checks);
            }
        }
    }

    #[test]
    fn setup_sheet_uses_posted_z_and_preserves_structured_targets() {
        let job = json!({
            "rev":11, "file":{"name":"part.step"},
            "readiness":{"notes":[
                {"kind":"vise", "text":"Hold-down limits side cutting", "count":1,
                 "targets":[{"op":"rough", "text":"Finish the lower wall in setup 2"}]},
                {"kind":"operation", "text":"1 operation note", "count":1,
                 "targets":[{"op":"rough", "text":"Rough: Check the cutter reach"}]}
            ]},
            "setups":[{"id":"top", "ops":[{"id":"rough", "name":"Rough"}]}],
        });
        let post = Posted {
            response: json!({"rev":11, "files":[{"name":"part-setup1.ngc", "setup":"top",
                    "approachZMm":12.0, "toolNumbers":[7]}],
                "cutterWear":{"registers":[7], "maxDiameterMm":0.2},
                "sections":[{"op":"rough", "file":"part-setup1.ngc", "startLine":3, "endLine":5,
                    "bottomZMm":-3.0,
                    "heights":{"clearance_z_mm":8.0, "retract_z_mm":8.0, "highest_rapid_z_mm":12.0}}]}),
            files: Vec::new(),
            decisions: Vec::new(),
            held: Vec::new(),
        };
        let sheet = setup_sheet(job, None, Some(&post), "2026-11-27 14:02", &json!({})).unwrap();
        assert_eq!(sheet.generated_at, "2026-11-27 14:02");
        assert_eq!(sheet.tools[0].tool, "T7");
        assert!(sheet.tools[0].note.contains("For D7 wear"));
        assert!(sheet.tools[0].note.contains("within ±0.2 mm"));
        let setup = &sheet.setups[0];
        assert_eq!(setup.approach_z_mm, Some(12.0));
        assert_eq!(setup.ops[0].z.text, "−3.0");
        assert_eq!(setup.ops[0].heights.clearance_z_mm, Some(8.0));
        assert_eq!(setup.ops[0].heights.retract_z_mm, Some(8.0));
        assert_eq!(setup.ops[0].heights.highest_rapid_z_mm, Some(12.0));
        assert!(
            setup.ops[0]
                .notes
                .iter()
                .any(|note| note.text == "Check the cutter reach.")
        );
        assert!(
            sheet
                .checks
                .iter()
                .any(|note| note.text == "Hold-down limits side cutting.")
        );
    }

    #[test]
    fn skipped_setup_reasons_use_the_setup_or_operation_blocker() {
        let snapshot = json!({
            "setups":[{"id":"top"}, {"id":"side","ops":[{"id":"side-holes"}]}, {"id":"bottom"}],
            "readiness":{"state":"blocked", "blockers":[
                {"target":{"op":"side-holes"}, "text":"The side clamp blocks the drill"},
                {"target":{"setup":"bottom"}, "text":"Bottom setup needs predecessor stock"}
            ]}
        });
        let reasons = skipped_setup_reasons(&snapshot, true);
        assert_eq!(reasons["top"], "No toolpaths are available for this setup");
        assert_eq!(reasons["side"], "The side clamp blocks the drill");
        assert_eq!(reasons["bottom"], "Bottom setup needs predecessor stock");
        let sheet = setup_sheet(snapshot, None, None, "", &json!({})).unwrap();
        assert!(sheet.setups[1].hold.iter().any(|fact| {
            fact.label == "Program" && fact.value == "Not posted: The side clamp blocks the drill."
        }));
    }
}
