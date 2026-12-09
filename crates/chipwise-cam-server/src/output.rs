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

use chipwise::post::post_setup_reusing;
pub(crate) use chipwise::post::{
    Lowering, PostHeader, clean_stem, lookup, post_setup_with_lowering, post_work_offset,
    program_file_name, program_identity, program_number, setup_index, tcp_options,
};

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

pub struct Posted {
    pub response: Value,
    pub files: Vec<(String, String)>,
}

pub const POST_CONFIRMATION: &str = "POST ANYWAY";

pub(crate) fn post_override_allowed(problem: &Value) -> bool {
    chipwise::release::post_override_allowed(&verification::release_problem(problem))
}

pub fn post(
    part: &Part,
    planned: &Planned,
    snapshot: &Value,
    request: &Value,
    rev: u64,
    file_base: &str,
    verification: Option<&Value>,
    confirmation_key: Option<&str>,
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
    let base_number = match request.get("programNumber") {
        None => planned.effective_post_options.program_number,
        Some(value) if value == "" => None,
        Some(value) => Some(parse_program_number(value)?),
    };
    let labels = DiagnosticLabels::from_snapshot(snapshot, planned);
    let mut blockers: BTreeSet<_> = planned
        .export
        .blocking_reasons
        .iter()
        .map(|reason| labels.text(reason))
        .collect();
    let verified =
        verification.is_some_and(|report| report["current"] == true && report["rev"] == rev);
    let mut review = BTreeMap::new();
    for blocker in snapshot["readiness"]["blockers"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let reason = blocker["text"]
            .as_str()
            .unwrap_or("Unresolved job blocker")
            .to_owned();
        if blocker["postDisposition"] == "confirm" {
            review.insert(reason, blocker["safetyCritical"] == true);
        } else {
            blockers.insert(reason);
        }
    }
    let critical_reasons: Vec<_> = review
        .iter()
        .filter_map(|(reason, critical)| critical.then_some(reason))
        .collect();
    let override_comments = confirmation_key.map_or_else(Vec::new, |key| {
        vec![
            format!(
                "Operator override: {POST_CONFIRMATION} - {} reviewed reasons, {} safety-critical",
                review.len(),
                critical_reasons.len()
            ),
            format!("Override review SHA-256: {key}"),
        ]
    });
    let tools = chipwise_cam::effective_tool_library(&planned.job)?;
    let mut files = Vec::new();
    let mut skipped_setups = skipped_setup_reasons(snapshot, true);
    let mut file_infos = Vec::new();
    let mut checks = Vec::new();
    let mut sections = Vec::new();
    let mut numbers = BTreeSet::new();
    let mut wear_registers = BTreeSet::new();
    let mut limitations = BTreeSet::new();
    // This request posts the whole job. Later setups may depend on the
    // colliding operation's stock. Generate no downloadable or cached NC.
    let collision = planned
        .operation_outcomes
        .iter()
        .any(|outcome| outcome.collision_errors().next().is_some());
    for setup in setups {
        if collision {
            skipped_setups.insert(
                setup.setup.clone(),
                "Resolve the toolpath collision before posting.".into(),
            );
            continue;
        }
        let index = setup_index(planned, setup);
        let number = program_number(base_number, index)?;
        let name = program_file_name(&stem, extension, (!single).then_some(index));
        let reuse = replayed(&setup.setup);
        match post_setup_reusing(
            part,
            planned,
            setup,
            processor.as_ref(),
            &options,
            PostHeader {
                number,
                operation_names: &operation_names(&labels, setup),
                override_comments: &override_comments,
            },
            reuse.as_ref(),
        ) {
            Ok(posted) => {
                let identity = program_identity(&posted.text);
                // Release only the program the replay checked.
                if verified
                    && verification.and_then(|report| report["programs"][&setup.setup].as_str())
                        != Some(identity.as_str())
                {
                    blockers.insert(format!(
                        "Setup {}: this program differs from the one verification replayed. Verify again.",
                        setup.setup
                    ));
                }
                let facts = extract_program_facts(&posted.text, &posted.readback);
                sections.extend(post_sections(setup, &posted, &tools, &name, &facts));
                skipped_setups.remove(&setup.setup);
                limitations.extend(posted.warnings);
                numbers.extend(facts.tool_numbers.iter().copied());
                wear_registers.extend(posted.wear_registers.iter().copied());
                file_infos.push(json!({
                    "name":name, "lines":posted.text.lines().count(), "bytes":posted.text.len(),
                    "setup":setup.setup, "program":format!("O{number}"),
                    "url":format!("{}/{name}", file_base.trim_end_matches('/')),
                    "cycleTimeJerkS":posted.cycle_time_jerk_s,
                    "approachZMm":facts.approach_z_mm, "toolNumbers":facts.tool_numbers,
                    "programIdentity":identity,
                }));
                checks.push(json!({
                    "id":format!("{}-readback", setup.setup), "status":"pass", "setup":setup.setup,
                    "file":name, "text":"TCP post readback matches lowered motion",
                    "source":"chipwise-post", "evidence":posted.checks,
                }));
                files.push((name, posted.text));
            }
            Err(error) => {
                let reason = labels.text(&error.line());
                skipped_setups.insert(setup.setup.clone(), reason.clone());
                let reason = format!("Setup {}: {reason}", setup.setup);
                checks.push(json!({
                    "id":format!("{}-post", setup.setup), "status":"fail", "setup":setup.setup,
                    "text":reason,
                }));
                blockers.insert(reason);
            }
        }
    }
    let state = if !blockers.is_empty() || !review.is_empty() {
        "blocked"
    } else if !verified {
        "checking"
    } else {
        snapshot["readiness"]["state"]
            .as_str()
            .expect("snapshot readiness state")
    };
    if !verified {
        blockers.insert("Run verification for the current job revision".into());
    }
    let blocked_reasons = blockers
        .iter()
        .chain(review.keys())
        .collect::<BTreeSet<_>>();
    let program_tools: Vec<_> = numbers
        .iter()
        .map(|number| {
            let description = tool_record(&tools, *number).map(presentation::tool_description);
            json!({"number":number, "description":description})
        })
        .collect();
    let mut response = json!({
        "rev":rev, "files":file_infos, "sections":sections, "checks":checks,
        "skippedSetups":skipped_setups,
        "toolNumbers":numbers, "programTools":program_tools,
        "export":{"state":state, "eligible":blocked_reasons.is_empty() && !files.is_empty(),
            "canPostAnyway":blockers.is_empty() && !review.is_empty() && !files.is_empty(),
            "blockedReasons":blocked_reasons, "mustResolveReasons": blockers,
            "criticalReviewReasons":critical_reasons, "limitations":limitations},
    });
    if !blocked_reasons.is_empty() {
        response["export"]["heldBy"] = json!(held_by(snapshot, verification));
    }
    if !wear_registers.is_empty() {
        response["cutterWear"] = json!({
            "registers":wear_registers,
            "maxDiameterMm":2.0 * MAX_WEAR_RADIUS_MM,
        });
    }
    Ok(Posted { response, files })
}

/// What holds a post, as the Issues list words it: each open issue that
/// blocks posting and follows from no other, first the toolpath or setup it
/// is about, then why, in one line. Each keeps the issue's target and place
/// so the workbench can go there.
fn held_by(snapshot: &Value, verification: Option<&Value>) -> Vec<Value> {
    let verification = verification.map(verification_response);
    crate::api::collect_issues(snapshot, verification.as_ref())
        .into_iter()
        .filter(|issue| {
            issue["severity"] == "blocks-post"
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
    override_comments: &[String],
) -> Result<tcp::Posted, String> {
    Ok(post_setup_reusing(
        part,
        planned,
        program,
        dialect,
        options,
        PostHeader {
            number,
            operation_names: &operation_names(labels, program),
            override_comments,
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

    #[test]
    fn a_failure_to_lower_or_post_cannot_be_confirmed_past() {
        let replayed = json!({"kind":"collision","code":"replay.tool_contact"});
        assert!(post_override_allowed(&replayed));
        for code in ["lower.machine_collision", "post.travel_exceeded"] {
            let failed = json!({"kind":"collision","code":code});
            assert!(!post_override_allowed(&failed), "{code}");
        }
    }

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
        let held = held_by(&snapshot, Some(&verification));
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
    fn setup_sheet_lists_fixture_leftover_once_after_verification() {
        let text = chipwise_cam::verification::fixture_leftover_message("K1");
        let mut job = json!({
            "rev":11, "file":{"name":"part.step"},
            "readiness":{"notes":[
                {"kind":"left", "severity":"note", "text":text,
                 "target":{"op":"face","setup":"top","fixture":"K1"}}
            ]},
            "setups":[{"id":"top", "ops":[{"id":"face", "name":"Face stock"}]}],
        });
        let sheet = setup_sheet(job.clone(), None, None, "", &json!({})).unwrap();
        assert!(sheet.checks.iter().any(|note| note.text == text));

        job["readiness"]["notes"][0]["target"]["problem"] = json!(1);
        let verify = json!({"rev":11,"current":true,"problems":[
            {"id":1,"kind":"left","severity":"note","text":text,
             "op":"face","setup":"top","fixture":"K1"}
        ]});
        let sheet = setup_sheet(job, Some(&verify), None, "", &json!({})).unwrap();
        let checks: Vec<_> = sheet
            .checks
            .iter()
            .filter(|note| note.text.contains(text.trim_end_matches('.')))
            .collect();
        assert_eq!(checks.len(), 1, "{checks:#?}");
        assert!(checks[0].text.contains("setup 1, op 1"));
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
