//! Checked TCP posting and setup sheet views.
//!
//! The workbench posts one independently checked TCP program per setup.
//! Multi-setup single-file output and mapping display chords to physical NC
//! lines are deferred until production strategies can exercise them.

use chipwise_cam::{
    NO_TOOLPATHS, Part, Planned, SetupProgram,
    chain::{self, ChainError},
};
use chipwise_post::{WorkOffset, tcp};
use chipwise_report::program_facts::{ProgramFacts, extract_program_facts};
use chipwise_toolpath::MAX_WEAR_RADIUS_MM;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::{
    presentation::{self, DiagnosticLabels},
    program::LoweredSetup,
    setup_context::SetupContext,
};

pub fn posts() -> Value {
    json!(tcp::registry()
        .iter()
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

pub(crate) fn lookup(id: &str) -> Result<Box<dyn tcp::Dialect>, String> {
    tcp::lookup(id).ok_or_else(|| format!("Unknown postprocessor {id}"))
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
    // A toolpath that could not be lowered or posted has no program to
    // release, whatever the operator confirms.
    let no_program = problem["code"]
        .as_str()
        .is_some_and(|code| code.starts_with("lower.") || code.starts_with("post."));
    !no_program
        && matches!(
            problem["kind"].as_str(),
            Some("left" | "gouge" | "collision" | "rapid_into_stock")
        )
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
                labels: &labels,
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
    if !wear_registers.is_empty() {
        response["cutterWear"] = json!({
            "registers":wear_registers,
            "maxDiameterMm":2.0 * MAX_WEAR_RADIUS_MM,
        });
    }
    Ok(Posted { response, files })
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

pub(crate) fn tcp_options(
    planned: &Planned,
    options: Option<&Value>,
) -> Result<tcp::Options, String> {
    let saved = &planned.effective_post_options;
    if saved.units != "mm" {
        return Err("TCP posting requires millimetres".into());
    }
    if saved.tool_change_policy == chipwise_post::ToolChangePolicy::Preloaded {
        return Err("TCP posting requires controller-managed tool changes".into());
    }
    let mut options: tcp::Options = match options {
        Some(options) => {
            serde_json::from_value(options.clone()).map_err(|error| error.to_string())?
        }
        None => tcp::Options::default(),
    };
    options.air_via_m7 = saved.air_via_m7;
    options.path_mode.get_or_insert(saved.path_mode);
    options
        .blend_tolerance_mm
        .get_or_insert(saved.blend_tolerance);
    Ok(options)
}

/// Options as `dialect` applies them: only LinuxCNC TCP blends.
pub(crate) fn for_dialect(dialect: &dyn tcp::Dialect, options: &tcp::Options) -> tcp::Options {
    let mut options = options.clone();
    if dialect.id() != "linuxcnc-tcp" && options.path_mode == Some(chipwise_post::PathMode::Blend) {
        options.path_mode = Some(chipwise_post::PathMode::Off);
    }
    options
}

pub(crate) fn post_work_offset(
    planned: &Planned,
    program: &SetupProgram,
) -> Result<WorkOffset, String> {
    planned
        .effective_post_options
        .work_offset
        .or_else(|| serde_json::from_value::<WorkOffset>(json!(program.work_offset)).ok())
        .ok_or_else(|| format!("Unknown work offset {}", program.work_offset))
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
            labels,
            override_comments,
        },
        None,
    )?)
}

/// [post_setup] that reuses the replay's lowering when its options match.
fn post_setup_reusing(
    part: &Part,
    planned: &Planned,
    program: &SetupProgram,
    dialect: &dyn tcp::Dialect,
    options: &tcp::Options,
    header: PostHeader<'_>,
    replayed: Option<&Lowering>,
) -> Result<tcp::Posted, ChainError> {
    post_lowered_setup(
        part, planned, program, dialect, options, header, None, replayed,
    )
    .map(|(posted, _)| posted)
}

/// A setup lowered and certified for one post and its requested options.
/// Lowering certifies blends against the stock, the slowest part of posting,
/// so an export with the replay's options reuses the replay's lowering.
#[derive(Clone)]
pub(crate) struct Lowering {
    pub(crate) setup: Arc<LoweredSetup>,
    dialect: &'static str,
    requested: Value,
    certified: tcp::Options,
}

impl Lowering {
    /// Post options with the per-operation blend caps this lowering certified.
    pub(crate) fn certified(&self) -> &tcp::Options {
        &self.certified
    }

    /// The post this lowering was certified for.
    pub(crate) fn dialect(&self) -> Result<Box<dyn tcp::Dialect>, String> {
        lookup(self.dialect)
    }
}

pub(crate) struct PostHeader<'a> {
    pub(crate) number: u32,
    pub(crate) labels: &'a DiagnosticLabels,
    pub(crate) override_comments: &'a [String],
}

pub(crate) fn post_setup_with_lowering(
    part: &Part,
    planned: &Planned,
    program: &SetupProgram,
    dialect: &dyn tcp::Dialect,
    options: &tcp::Options,
    header: PostHeader<'_>,
) -> Result<(tcp::Posted, Arc<LoweredSetup>), ChainError> {
    post_lowered_setup(part, planned, program, dialect, options, header, None, None)
        .map(|(posted, lowering)| (posted, lowering.setup))
}

/// Post a setup program for replay with the default export options. Preview
/// strategies post here too: replay shows them, only their export is blocked.
pub(crate) fn post_setup_for_replay(
    part: &Part,
    planned: &Planned,
    program: &SetupProgram,
    canceled: &std::sync::atomic::AtomicBool,
) -> Result<(tcp::Posted, Lowering), ChainError> {
    let dialect = lookup(&planned.job.postprocessor)?;
    let options = tcp_options(planned, None)?;
    let number = program_number(
        planned.effective_post_options.program_number,
        setup_index(planned, program),
    )?;
    let labels = DiagnosticLabels::new(None, Some(planned));
    post_lowered_setup(
        part,
        planned,
        program,
        dialect.as_ref(),
        &options,
        PostHeader {
            number,
            labels: &labels,
            override_comments: &[],
        },
        Some(canceled),
        None,
    )
}

/// Identity of a posted program's machine instructions: its NC text without
/// comments, which carry only names, notes and review records.
pub(crate) fn program_identity(text: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for line in text.lines() {
        let mut code = String::with_capacity(line.len());
        let mut depth = 0usize;
        for character in line.chars() {
            match character {
                ';' if depth == 0 => break,
                '(' => depth += 1,
                ')' if depth > 0 => depth -= 1,
                _ if depth == 0 => code.push(character),
                _ => {}
            }
        }
        let code = code.trim();
        if !code.is_empty() {
            hash.update(code.as_bytes());
            hash.update(b"\n");
        }
    }
    format!("{:x}", hash.finalize())
}

fn post_lowered_setup(
    part: &Part,
    planned: &Planned,
    program: &SetupProgram,
    dialect: &dyn tcp::Dialect,
    options: &tcp::Options,
    PostHeader {
        number,
        labels,
        override_comments,
    }: PostHeader<'_>,
    canceled: Option<&std::sync::atomic::AtomicBool>,
    replayed: Option<&Lowering>,
) -> Result<(tcp::Posted, Lowering), ChainError> {
    if crate::program::has_collision(planned, &program.setup) {
        return Err("Resolve the toolpath collision before posting.".into());
    }
    let mut options = for_dialect(dialect, options);
    let requested = serde_json::to_value(&options).map_err(|error| error.to_string())?;
    let lowering = match replayed
        .filter(|lowering| lowering.dialect == dialect.id() && lowering.requested == requested)
    {
        Some(lowering) => {
            if std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() {
                eprintln!(
                    "chipwise-cam server timing: {} reuses its replay lowering",
                    program.setup
                );
            }
            lowering.clone()
        }
        None => {
            let setup = match canceled {
                Some(canceled) => LoweredSetup::build_for_post_until(
                    part,
                    planned,
                    program,
                    &mut options,
                    canceled,
                )?,
                None => LoweredSetup::build_for_post(part, planned, program, &mut options)?,
            };
            Lowering {
                setup: Arc::new(setup),
                dialect: dialect.id(),
                requested,
                certified: options,
            }
        }
    };
    let options = lowering.certified.clone();
    let lowered = &*lowering.setup;
    let work_offset = post_work_offset(planned, program)?;
    let names = program
        .toolpaths
        .iter()
        .map(|path| {
            let id = &path.op.0;
            (id.clone(), labels.operation(id).unwrap_or(id).to_owned())
        })
        .collect();
    let mut comments = vec![
        format!("Program O{number}"),
        format!("Work offset = {}", work_offset.code()),
    ];
    if let Some(context) = SetupContext::find(planned, &program.setup) {
        comments.extend(context.operator_note(work_offset.code()));
        comments.push(context.touch_off());
        if let Some([x, y, z]) = context.stock_size() {
            comments.push(format!("Stock = {x:.2} x {y:.2} x {z:.2} mm"));
        }
        if let Some(z) = context.entry_jaw_top() {
            let direction = if z > 0.0 { "below" } else { "above" };
            comments.push(format!("Z0 is {:.1} mm {direction} the jaw tops", z.abs()));
        }
    }
    comments.extend(override_comments.iter().cloned());
    let posted = chain::post(
        &lowered.lowering,
        chain::PostInput {
            dialect,
            options: &options,
            assignments: &lowered.assignments,
            operation_names: &names,
            work_offset,
            header_comments: &comments,
        },
    )?;
    Ok((posted, lowering))
}

fn parse_program_number(value: &Value) -> Result<u32, String> {
    value
        .as_str()
        .and_then(|text| text.trim().trim_start_matches(['O', 'o']).parse().ok())
        .or_else(|| u32::try_from(value.as_u64()?).ok())
        .filter(|number| *number > 0)
        .ok_or_else(|| "programNumber must be a positive number, optionally introduced by O".into())
}

pub(crate) fn setup_index(planned: &Planned, setup: &SetupProgram) -> usize {
    planned
        .job
        .setups
        .iter()
        .position(|item| item.id == setup.setup)
        .expect("planned setup")
}

pub(crate) fn program_number(base: Option<u32>, setup_index: usize) -> Result<u32, String> {
    u32::try_from(setup_index)
        .ok()
        .and_then(|index| base.unwrap_or(DEFAULT_PROGRAM_NUMBER).checked_add(index))
        .ok_or_else(|| "Program number is too high for multiple setups".into())
}

const DEFAULT_PROGRAM_NUMBER: u32 = 1001;

pub(crate) fn program_file_name(stem: &str, extension: &str, setup_index: Option<usize>) -> String {
    match setup_index {
        Some(index) => format!("{stem}-setup{}.{extension}", index + 1),
        None => format!("{stem}.{extension}"),
    }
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

pub(crate) fn clean_stem(name: &str) -> String {
    name.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '-'
            }
        })
        .collect()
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
    if let Some(vise) = job.pointer_mut("/fixtures/vise") {
        omit_null(vise, "axis");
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
