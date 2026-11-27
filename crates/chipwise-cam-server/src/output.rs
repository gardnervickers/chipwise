//! Translate planned CAM results into the workbench's verification and post views.

use camlib::motion::{Curve, Event, Plane as CamPlane};
use chipwise_cam::{Planned, SetupProgram};
use chipwise_gcode::contract::{
    ArcDirection, Limits, MachineConfig, Plane, PlannedKind, PlannedMotion, PlannedProgram,
    PlannedToolChange, Severity, Tolerances,
};
use chipwise_post::{PostCoolant, PostOptions, PostedProgram, ToolChangePolicy};
use serde_json::{Value, json};
use std::{collections::BTreeMap, f64::consts::TAU};

pub fn posts() -> Value {
    json!(chipwise_post::registry()
        .iter()
        .map(|post| {
            let mut schema = post.options_schema();
            // The program number and job settings have their own API fields.
            if let Some(properties) = schema["properties"].as_object_mut() {
                for name in ["program_number", "work_offset", "coolant", "retract_mm"] {
                    properties.remove(name);
                }
                if let Some(numbers) = properties.remove("line_numbers") {
                    properties.insert("lineNumbers".into(), numbers);
                }
                properties.insert("arcs".into(), json!({"type":"boolean", "default":true, "title":"Allow arcs"}));
                properties.insert("g28".into(), json!({
                    "type":"boolean", "default":false, "title":"Use G28",
                    "description":"Requires a commissioned controller home position and clearance route",
                }));
                // Air selection may set this in the job. A static library
                // default would overwrite the selected controller mapping.
                if let Some(air) = properties.get_mut("air_via_m7").and_then(Value::as_object_mut) {
                    air.remove("default");
                }
            }
            json!({
                "id":post.id(), "name":post.display_name(), "source":"built-in",
                "version":env!("CARGO_PKG_VERSION"), "ext":format!(".{}", post.file_extension()),
                "optionsSchema":schema,
            })
        })
        .collect::<Vec<_>>())
}

pub fn verification(planned: &Planned, rev: u64, deviation_mesh: &str) -> Value {
    let simulation = chipwise_cam::simulate(planned);
    let mut problems = Vec::new();
    for setup in simulation["setups"].as_array().into_iter().flatten() {
        let setup_id = setup["setup"].as_str().unwrap_or_default();
        for issue in setup["problems"].as_array().into_iter().flatten() {
            let raw_kind = issue["kind"].as_str().unwrap_or_default();
            let kind = match raw_kind {
                "gouge" => "gouge",
                "leftover" => "left",
                _ => "collision",
            };
            let move_index = issue["move_index"]
                .as_u64()
                .and_then(|id| crate::geometry::display_move_index(planned, setup_id, id));
            let xyz = serde_json::from_value(issue["xyz"].clone())
                .ok()
                .and_then(|xyz| crate::geometry::display_point(planned, setup_id, xyz));
            let text = issue["message"]
                .as_str()
                .unwrap_or("Setup verification found a problem");
            let fixture_name = text.split_once(": ").map(|(fixture, _)| fixture);
            problems.push(json!({
                "id":problems.len() + 1, "kind":kind,
                "severity":if kind == "left" {"note"} else {"error"},
                "setup":setup["setup"], "op":issue["op_id"], "line":null, "moveIndex":move_index,
                "xyz":xyz, "depth":issue["depth_mm"], "text":text,
                "what":if raw_kind == "holder" {"holder"} else {"tool"},
                "with":match raw_kind {
                    "holder" | "fixture" => fixture_name.unwrap_or("workholding"),
                    "gouge" => "part",
                    _ => "stock",
                },
                "accepted":false,
            }));
        }
        if setup["leftover"]["status"] == "partial" || setup["leftover"]["status"] == "unavailable"
        {
            problems.push(json!({
                "id":problems.len() + 1, "kind":"limit", "severity":"note", "setup":setup["setup"],
                "text":setup["leftover"]["reason"].as_str().unwrap_or("Stock comparison reached its work budget"),
                "accepted":false,
            }));
        }
    }
    for outcome in &planned.operation_outcomes {
        if !matches!(
            outcome["status"].as_str(),
            Some("refused" | "uncertain" | "pending")
        ) || problems.iter().any(|issue| issue["op"] == outcome["id"])
        {
            continue;
        }
        problems.push(json!({
            "id":problems.len() + 1, "kind":"limit", "severity":"error",
            "setup":outcome["setup"], "op":outcome["id"], "text":outcome["reason"],
            "accepted":false,
        }));
    }
    json!({
        "rev":rev, "current":true, "problems":problems, "deviationMesh":deviation_mesh,
    })
}

pub struct Posted {
    pub response: Value,
    pub files: Vec<(String, String)>,
    pub line_maps: BTreeMap<String, Vec<Option<u64>>>,
}

pub fn post(
    planned: &Planned,
    request: &Value,
    rev: u64,
    file_base: &str,
    verification: Option<&Value>,
) -> Result<Posted, String> {
    if !request.is_object() {
        return Err("Post options must be an object".into());
    }
    let post_id = request["post"]
        .as_str()
        .unwrap_or(&planned.job.postprocessor);
    let processor =
        chipwise_post::lookup(post_id).ok_or_else(|| format!("Unknown postprocessor {post_id}"))?;
    let stem = file_stem(
        request["fileName"]
            .as_str()
            .filter(|name| !name.is_empty())
            .unwrap_or(&planned.job.step.filename),
        processor.file_extension(),
    )?;
    let single = match request["split"].as_str().unwrap_or("perSetup") {
        "perSetup" => false,
        "single" => true,
        _ => return Err("split must be perSetup or single".into()),
    };
    let extension = processor.file_extension();
    let (options, arcs, g28) = selected_options(planned, request)?;
    let tools = effective_tools(planned);
    let mut options = options;
    options.tool_comments = tool_comments(&tools);
    let mut files = Vec::new();
    let mut file_infos = Vec::new();
    let mut sections = Vec::new();
    let mut checks = Vec::new();
    let mut line_maps = BTreeMap::new();
    let mut limitations = Vec::new();
    let mut blockers = planned.export.blocking_reasons.clone();

    if !verification.is_some_and(|report| report["current"] == true && report["rev"] == rev) {
        blockers.push("Run verification for the current job revision".into());
    }
    for problem in verification
        .into_iter()
        .flat_map(|report| report["problems"].as_array())
        .flatten()
        .filter(|problem| problem["severity"] == "error" && problem["accepted"] != true)
    {
        if let Some(text) = problem["text"].as_str() {
            if !blockers.iter().any(|reason| reason.contains(text)) {
                blockers.push(text.into());
            }
        }
    }
    if g28 {
        let reason = "G28 requires a commissioned controller home position and clearance route";
        blockers.push(reason.into());
        checks.push(json!({"id":"g28", "status":"fail", "text":reason}));
    }
    let mut joined: Vec<String> = Vec::new();
    let mut combined: Option<ProgramVerification> = None;
    let mut incomplete = false;
    for (index, setup) in planned.programs.iter().enumerate() {
        let name = if single || index == 0 {
            format!("{stem}.{extension}")
        } else {
            format!("{stem}_setup{}.{extension}", index + 1)
        };
        let program;
        let source = if arcs {
            &setup.program
        } else {
            program = {
                let mut program = setup.program.clone();
                program.machine.arcs = false;
                program
            };
            &program
        };
        let mut setup_options = options.clone();
        if let Some(number) = options.program_number {
            setup_options.program_number = Some(
                number
                    .checked_add(index as u32)
                    .ok_or("Program number is too high for multiple setups")?,
            );
        }
        let posted = match processor.post(source, &setup_options) {
            Ok(posted) => posted,
            Err(error) => {
                let text = format!("Setup {}: {error}", setup.setup);
                checks.push(json!({
                    "id":format!("{}-post", setup.setup), "status":"fail", "text":text,
                    "op":error.operation, "setup":setup.setup,
                }));
                blockers.push(text);
                incomplete = true;
                continue;
            }
        };
        let base = if single { joined.len() } else { 0 };
        collect_sections(setup, &posted, &name, base, &mut sections, &mut line_maps);
        let verification = prepare_check(
            setup,
            &posted,
            &setup_options,
            &tools,
            planned.job.tool_library.only_use_these,
        );
        checks.push(json!({
            "id":format!("{}-readback",setup.setup), "status":"pass", "setup":setup.setup, "file":name,
            "text":format!("Native post checked {} motion blocks", posted.checks.readback_blocks),
            "evidence":posted.checks,
        }));
        for warning in posted.warnings {
            if !limitations.contains(&warning) {
                limitations.push(warning);
            }
        }
        if single {
            if let Some(combined) = &mut combined {
                combined.append(verification, base);
            } else {
                combined = Some(verification);
            }
            joined.extend(posted.text.lines().map(str::to_owned));
            if index + 1 < planned.programs.len() {
                if let Some(end) = joined.last_mut() {
                    *end = if options.line_numbers {
                        let (sequence, _) =
                            end.split_once(' ').ok_or("Expected numbered program end")?;
                        format!("{sequence} M0")
                    } else {
                        "M0".into()
                    };
                }
            }
        } else {
            verification.collect(
                &posted.text,
                &name,
                &setup.setup,
                &mut checks,
                &mut blockers,
            );
            let lines = posted.text.lines().count();
            file_infos.push(file_info(
                &name,
                file_base,
                lines,
                &posted.text,
                &setup.setup,
                setup_options.program_number,
            ));
            files.push((name, posted.text));
        }
    }
    if single && !joined.is_empty() && !incomplete {
        if planned.programs.len() > 1 {
            limitations.push("At each M0, refixture the part and establish the next setup's work offset and starting pose.".into());
            if options.tool_change_policy == ToolChangePolicy::Preloaded {
                blockers.push(
                    "Single-file posting across setups requires controller-managed tool changes"
                        .into(),
                );
            }
        }
        if options.line_numbers {
            for (index, line) in joined.iter_mut().enumerate() {
                let (_, block) = line.split_once(' ').ok_or("Expected numbered post line")?;
                *line = format!("N{} {block}", index + 1);
            }
        }
        let name = format!("{stem}.{extension}");
        let program = joined.join("\n") + "\n";
        if let Some(combined) = combined {
            combined.collect(&program, &name, "combined", &mut checks, &mut blockers);
        }
        file_infos.push(file_info(
            &name,
            file_base,
            joined.len(),
            &program,
            "",
            options.program_number,
        ));
        files.push((name, program));
    } else if single && incomplete {
        sections.clear();
        line_maps.clear();
    }
    if files.is_empty() && blockers.is_empty() {
        blockers.push("No checked program contains motions".into());
    }
    blockers.sort();
    blockers.dedup();
    Ok(Posted {
        response: json!({
            "rev":rev, "files":file_infos, "sections":sections, "checks":checks,
            "export":{"eligible":blockers.is_empty() && !files.is_empty(), "blockedReasons":blockers, "limitations":limitations},
        }),
        files,
        line_maps,
    })
}

fn selected_options(
    planned: &Planned,
    request: &Value,
) -> Result<(PostOptions, bool, bool), String> {
    let mut block =
        serde_json::to_value(&planned.effective_post_options).map_err(|e| e.to_string())?;
    let mut arcs = true;
    let mut g28 = false;
    if let Some(options) = request.get("options") {
        for (key, value) in options.as_object().ok_or("options must be an object")? {
            match key.as_str() {
                "arcs" => arcs = value.as_bool().ok_or("arcs must be a boolean")?,
                "g28" => g28 = value.as_bool().ok_or("g28 must be a boolean")?,
                "lineNumbers" => block["line_numbers"] = value.clone(),
                "coolant" | "work_offset" | "retract_mm"
                    if block.get(key).unwrap_or(&Value::Null) != value =>
                {
                    return Err(format!("Change {key} in job settings before posting"));
                }
                _ => block[key] = value.clone(),
            }
        }
    }
    if let Some(value) = request.get("programNumber") {
        if value == "" {
            block["program_number"] = Value::Null;
        } else {
            let number = value
                .as_str()
                .and_then(|raw| {
                    raw.trim()
                        .trim_start_matches(['O', 'o'])
                        .parse::<u32>()
                        .ok()
                })
                .or_else(|| value.as_u64().and_then(|n| u32::try_from(n).ok()))
                .ok_or("programNumber must be a positive number, optionally introduced by O")?;
            block["program_number"] = json!(number);
        }
    }
    let result: PostOptions = serde_json::from_value(block).map_err(|e| e.to_string())?;
    result.validate()?;
    Ok((result, arcs, g28))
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
    Ok(name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '-'
            }
        })
        .collect())
}

fn file_info(
    name: &str,
    base: &str,
    lines: usize,
    contents: &str,
    setup: &str,
    program: Option<u32>,
) -> Value {
    json!({
        "name":name, "lines":lines, "bytes":contents.len(), "setup":setup,
        "program":program.map(|number| format!("O{number}")).unwrap_or_default(),
        "url":format!("{}/{name}", base.trim_end_matches('/')),
    })
}

fn collect_sections(
    setup: &SetupProgram,
    posted: &PostedProgram,
    file: &str,
    offset: usize,
    sections: &mut Vec<Value>,
    line_maps: &mut BTreeMap<String, Vec<Option<u64>>>,
) {
    for range in &setup.operations {
        if range.start == range.end {
            continue;
        }
        let Some(lines) = posted
            .motion_lines
            .get(range.start as usize..range.end as usize)
        else {
            continue;
        };
        let start = offset + lines[0].first;
        let end = offset + lines[lines.len() - 1].last;
        sections.push(json!({"op":range.id, "setup":setup.setup, "file":file, "startLine":start, "endLine":end}));
        line_maps.insert(
            range.id.clone(),
            lines
                .iter()
                .map(|range| Some((offset + range.first) as u64))
                .collect(),
        );
    }
}

fn effective_tools(planned: &Planned) -> BTreeMap<u32, Value> {
    let mut tools = BTreeMap::new();
    if !planned.job.tool_library.only_use_these {
        let defaults = chipwise_cam::cutting::default_library();
        for tool in defaults["tools"].as_array().into_iter().flatten() {
            if let Some(number) = tool_number(tool) {
                tools.insert(number, tool.clone());
            }
        }
    }
    for tool in &planned.job.tool_library.tools {
        if let Some(number) = tool_number(tool) {
            tools.insert(number, tool.clone());
        }
    }
    tools
}

fn tool_number(tool: &Value) -> Option<u32> {
    tool["number"]
        .as_u64()
        .and_then(|number| u32::try_from(number).ok())
}

fn tool_comments(tools: &BTreeMap<u32, Value>) -> BTreeMap<u32, String> {
    tools
        .iter()
        .filter_map(|(number, tool)| {
            let diameter = tool["diameter"].as_f64()?;
            let description = match tool["type"].as_str()? {
                "end_mill" => "flat end mill",
                "ball_mill" | "ball_end_mill" => "ball end mill",
                "chamfer_mill" => "chamfer mill",
                "spot_drill" => "spot drill",
                "drill" => "drill",
                _ => tool["name"].as_str().unwrap_or("cutter"),
            };
            let mut text = format!("T{number} D={diameter} mm {description}");
            if let Some(flutes) = tool["flutes"].as_u64() {
                text.push_str(&format!(" {flutes} flute"));
            }
            if let Some(angle) = tool["angle"]
                .as_f64()
                .or_else(|| tool["point_angle"].as_f64())
            {
                text.push_str(&format!(" {angle} deg"));
            }
            Some((*number, text))
        })
        .collect()
}

fn prepare_check(
    setup: &SetupProgram,
    posted: &PostedProgram,
    options: &PostOptions,
    tools: &BTreeMap<u32, Value>,
    restricted: bool,
) -> ProgramVerification {
    let mut machine = MachineConfig {
        initial_machine_xyz: setup.program.initial_position_mm,
        ..MachineConfig::default()
    };
    let mut intended = PlannedProgram {
        start_work: Some(setup.program.initial_position_mm),
        work_offset: options
            .work_offset
            .map_or_else(|| setup.work_offset.clone(), |offset| offset.code().into()),
        ..PlannedProgram::default()
    };
    let mut rpm = 0.;
    let mut tool = None;
    let mut motions = 0;
    let mut changes = posted.tool_changes.iter().peekable();
    for event in &setup.program.events {
        match event {
            Event::Motion { motion } => {
                let source_line = posted.motion_lines.get(motions);
                motions += 1;
                let (kind, center, plane, direction, turns) = match &motion.curve {
                    Curve::Line { start, end } => {
                        let distance = (start[0] - end[0])
                            .hypot(start[1] - end[1])
                            .hypot(start[2] - end[2]);
                        // Controller interpretation drops a block whose decoded endpoint
                        // exactly equals its start. The native readback has also checked
                        // the line's feed and the displacement against the plan.
                        if source_line.is_some_and(|line| line.stationary)
                            && distance <= setup.program.machine.tolerance_mm
                        {
                            continue;
                        }
                        let kind = if motion.feed_mm_min.is_none() {
                            PlannedKind::Rapid
                        } else {
                            PlannedKind::Feed
                        };
                        (kind, None, None, None, 1)
                    }
                    Curve::Arc {
                        center,
                        plane,
                        sweep_rad,
                        ..
                    }
                    | Curve::Helix {
                        center,
                        plane,
                        sweep_rad,
                        ..
                    } => {
                        let plane = match plane {
                            CamPlane::Xy => Plane::Xy,
                            CamPlane::Xz => Plane::Zx,
                            CamPlane::Yz => Plane::Yz,
                        };
                        let direction = if *sweep_rad > 0. {
                            ArcDirection::Ccw
                        } else {
                            ArcDirection::Cw
                        };
                        let turns = (sweep_rad.abs() / TAU - 1e-10).ceil().max(1.) as u32;
                        (
                            PlannedKind::Arc,
                            Some(*center),
                            Some(plane),
                            Some(direction),
                            turns,
                        )
                    }
                };
                intended.motions.push(PlannedMotion {
                    kind,
                    end: motion.curve.end(),
                    center,
                    plane,
                    direction,
                    turns,
                    feed_mm_min: motion.feed_mm_min,
                    rpm: Some(rpm),
                    tool,
                    op_id: Some(motion.operation.clone()),
                    work_offset: None,
                });
            }
            Event::ToolChange {
                number,
                position_after_mm,
                ..
            } => {
                tool = Some(*number);
                if options.tool_change_policy == ToolChangePolicy::Preloaded {
                    machine.initial_tool = tool;
                } else if changes.peek().is_some_and(|change| {
                    change.number == *number && change.before_motion == motions
                }) {
                    let change = changes.next().expect("checked posted tool change");
                    machine
                        .tool_change_xyz_by_line
                        .insert(change.line, *position_after_mm);
                    intended.tool_changes.push(PlannedToolChange {
                        before_motion: intended.motions.len(),
                        tool: *number,
                        position_after_work: Some(*position_after_mm),
                    });
                }
            }
            Event::Spindle { rpm: speed, .. } => rpm = *speed,
            _ => {}
        }
    }
    let limits = Limits {
        rpm_min: Some(setup.program.machine.min_spindle_rpm),
        rpm_max: Some(setup.program.machine.max_spindle_rpm),
        max_feed_mm_min: Some(setup.program.machine.max_feed_mm_min),
        allowed_tools: restricted.then(|| tools.keys().copied().collect()),
        require_coolant_while_cutting: matches!(
            options.coolant,
            Some(PostCoolant::Flood | PostCoolant::Mist)
        ) || (options.coolant == Some(PostCoolant::Air)
            && options.air_via_m7),
        safe_z_mm: options.safe_z_mm,
        ..Limits::default()
    };
    let tolerances = Tolerances {
        position_mm: setup.program.machine.tolerance_mm,
        chord_mm: setup.program.machine.tolerance_mm,
        ..Tolerances::default()
    };
    ProgramVerification {
        machine,
        limits,
        intended,
        tolerances,
    }
}

struct ProgramVerification {
    machine: MachineConfig,
    limits: Limits,
    intended: PlannedProgram,
    tolerances: Tolerances,
}

impl ProgramVerification {
    fn append(&mut self, mut next: Self, line_offset: usize) {
        let motion_offset = self.intended.motions.len();
        self.machine.tool_change_xyz_by_line.extend(
            next.machine
                .tool_change_xyz_by_line
                .into_iter()
                .map(|(line, position)| (line_offset + line, position)),
        );
        for motion in &mut next.intended.motions {
            motion
                .work_offset
                .get_or_insert_with(|| next.intended.work_offset.clone());
        }
        for change in &mut next.intended.tool_changes {
            change.before_motion += motion_offset;
        }
        self.intended.motions.extend(next.intended.motions);
        self.intended
            .tool_changes
            .extend(next.intended.tool_changes);
    }

    fn collect(
        &self,
        source: &str,
        name: &str,
        setup: &str,
        checks: &mut Vec<Value>,
        blockers: &mut Vec<String>,
    ) {
        let report = chipwise_gcode::verify(
            source,
            &self.machine,
            &self.limits,
            Some(&self.intended),
            &self.tolerances,
        );
        for (index, finding) in report.findings.into_iter().flatten().enumerate() {
            let failed = finding.severity == Severity::Error;
            if failed {
                blockers.push(format!("Setup {setup}: {}", finding.message));
            }
            checks.push(json!({
                "id":format!("{setup}-{}-{index}",finding.code),
                "status":if failed {"fail"} else {"note"}, "text":finding.message, "code":finding.code,
                "file":name, "line":finding.line, "xyz":finding.xyz,
                "setup":setup, "source":"chipwise-gcode",
            }));
        }
        if let Some(comparison) = report.comparison {
            let text = if let Some(divergence) = &comparison.first_divergence {
                blockers.push(format!("Setup {setup}: {}", divergence.message));
                divergence.message.clone()
            } else {
                "LinuxCNC readback matches the planned motion, feeds, spindle and tools".into()
            };
            checks.push(json!({
                "id":format!("{setup}-comparison"), "source":"chipwise-gcode",
                "status":if comparison.matches {"pass"} else {"fail"}, "text":text,
                "file":name, "line":comparison.first_divergence.as_ref().and_then(|d| d.line),
                "setup":setup, "evidence":comparison,
            }));
        }
    }
}

pub fn setup_sheet(
    mut job: Value,
    verification: Option<&Value>,
    post: Option<&Value>,
    libraries: &Value,
) -> Result<chipwise_report::SheetModel, serde_json::Error> {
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
    for setup in job["setups"].as_array_mut().into_iter().flatten() {
        omit_null(setup, "fixture");
        for op in setup["ops"].as_array_mut().into_iter().flatten() {
            omit_null(op, "reason");
        }
    }
    for fixture in job["fixtures"]["items"]
        .as_array_mut()
        .into_iter()
        .flatten()
    {
        omit_null(fixture, "name");
    }
    for note in job["readiness"]["notes"]
        .as_array_mut()
        .into_iter()
        .flatten()
    {
        let details = note["detail"]
            .as_str()
            .into_iter()
            .chain(
                note["targets"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|target| target["text"].as_str()),
            )
            .map(|text| text.trim().trim_end_matches('.'))
            .filter(|text| !text.is_empty())
            .collect::<std::collections::BTreeSet<_>>();
        if !details.is_empty() {
            let title = note["text"]
                .as_str()
                .unwrap_or_default()
                .trim_end_matches('.');
            note["text"] = json!(
                std::iter::once(title)
                    .chain(details)
                    .filter(|text| !text.is_empty())
                    .collect::<Vec<_>>()
                    .join(". ")
            );
        }
    }
    let tools: Vec<_> = libraries["tools"].as_array().into_iter().flatten().map(|tool| json!({
        "id":tool["id"], "number":tool["number"], "description":tool["name"], "kind":tool["kind"],
        "dia":tool["diameter"], "flutes":tool["flutes"], "fluteLen":tool["fluteLength"],
        "oal":tool["overall_length"], "stickout":tool["stickout"],
    })).collect();
    let input = json!({
        "job":job, "verify":verification, "post":post, "tools":tools,
        "machines":libraries["machines"], "materials":libraries["materials"],
    });
    let input = serde_json::from_value(input)?;
    Ok(chipwise_report::build_model(&input))
}

fn omit_null(value: &mut Value, key: &str) {
    if let Some(record) = value.as_object_mut()
        && record.get(key).is_some_and(Value::is_null)
    {
        record.shift_remove(key);
    }
}
