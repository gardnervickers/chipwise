use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    sync::atomic::AtomicBool,
};

use chipwise_finding::{Body, Class, Finding};
use chipwise_gcode::contract::MachineConfig;
use chipwise_kinematics::{IDENTITY, for_machine};
use chipwise_tools::Machine;

use crate::alignment::{Operation, match_operations};
use chipwise_dexel::{
    part::PartMesh,
    stock::{
        Settings, StockShape, StockTransfer,
        proof::{Prefix, Reason},
        seed,
    },
    tool::Tool,
};
use chipwise_sim::{
    motion::{decode_with_tools, numbered_comment_operations},
    playback,
    verdict::{RemovalAuthorization, Simulation, simulate_with_transfer_and_removal_until},
};
use chipwise_verify::{
    Context,
    continuous::{StockAudit, verify_and_advance},
    motion_findings, stock_findings, stops_decoding,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Input {
    #[serde(default)]
    kind: StockKind,
    min: [f64; 3],
    max: [f64; 3],
    radius: Option<f64>,
    spacing: Option<f64>,
    finish_tolerance: Option<f64>,
    /// Catalog definitions, each with its number and any inline holder.
    #[serde(default)]
    tools: Vec<chipwise_tools::Tool>,
    initial: Option<Vec<f64>>,
    initial_tool: Option<u32>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum StockKind {
    #[default]
    Box,
    Cylinder,
}

impl Input {
    pub(crate) fn stock_box(min: [f64; 3], max: [f64; 3]) -> Self {
        Self {
            kind: StockKind::Box,
            min,
            max,
            radius: None,
            spacing: None,
            finish_tolerance: None,
            tools: Vec::new(),
            initial: None,
            initial_tool: None,
        }
    }

    pub(crate) fn for_setup(&self, min: [f64; 3], max: [f64; 3]) -> Self {
        Self {
            min,
            max,
            kind: StockKind::Box,
            ..self.clone()
        }
    }

    fn shape(&self) -> Result<StockShape, String> {
        let (min, max) = (self.min, self.max);
        Ok(match self.kind {
            StockKind::Box => StockShape::Box { min, max },
            StockKind::Cylinder => {
                let radius = self.radius.ok_or("Cylinder stock needs a radius")?;
                let y = (min[1] + max[1]) / 2.;
                let z = (min[2] + max[2]) / 2.;
                StockShape::Cylinder {
                    start: [min[0], y, z],
                    end: [max[0], y, z],
                    radius,
                }
            }
        })
    }
}

/// Replay a posted program and return the JSON report and whether it has errors.
pub fn simulate_program(
    program: &Path,
    profile: &Path,
    stock: &Path,
    part: Option<&Path>,
    operations: Option<&[Operation]>,
) -> Result<(Value, bool), String> {
    let source = read_program(program)?;
    let profile = read_profile(profile)?;
    let input = read_stock(stock)?;
    let (report, errors, _) = replay(
        &source,
        &profile,
        input,
        part,
        ReplayOptions {
            operations,
            ..ReplayOptions::default()
        },
    )?;
    Ok((report, errors))
}

pub(crate) struct ReplayOptions<'a> {
    pub(crate) operations: Option<&'a [Operation]>,
    pub(crate) transfer: Option<StockTransfer<'a>>,
    /// Inherited continuous history in this setup, independent of the rays.
    pub(crate) incoming: Option<Prefix>,
    pub(crate) finish_tolerance: f64,
    pub(crate) mesh_deflection: f64,
    pub(crate) timeline: bool,
    pub(crate) face_ids: Option<&'a [usize]>,
    /// Catalog definitions, each with its number and any inline holder.
    pub(crate) setup_tools: Option<&'a [chipwise_tools::Tool]>,
    /// The setup's fixtures, checked against every tool (#154).
    pub(crate) fixtures: Option<crate::fixtures::FixtureCheck<'a>>,
}

impl Default for ReplayOptions<'_> {
    fn default() -> Self {
        Self {
            operations: None,
            transfer: None,
            incoming: None,
            finish_tolerance: chipwise_cam::DEFAULT_FINISH_TOLERANCE_MM,
            mesh_deflection: 0.0,
            timeline: true,
            face_ids: None,
            setup_tools: None,
            fixtures: None,
        }
    }
}

pub(crate) struct Replayed {
    pub stock: Simulation,
    pub prefix: Option<Prefix>,
}

pub(crate) fn replay(
    source: &str,
    profile: &Machine,
    input: Input,
    part: Option<&Path>,
    options: ReplayOptions<'_>,
) -> Result<(Value, bool, Replayed), String> {
    let op_comments = numbered_comment_operations(source);
    let removal = options
        .operations
        .map(|operations| {
            match_operations(&op_comments, operations)?;
            let volumes: Vec<_> = operations
                .iter()
                .map(|op| op.authorized_removal.clone())
                .collect();
            Ok::<_, String>(RemovalAuthorization::distance(move |op, point| {
                volumes.get(op).map_or(f64::INFINITY, |volume| {
                    volume.deviation_distance(point.into())
                })
            }))
        })
        .transpose()?;
    let stock_shape = input.shape()?;
    let machine = for_machine(profile, IDENTITY).map_err(|err| err.to_string())?;
    let joints = playback::joint_names(machine.as_ref());
    let mut initial = [0., 0., input.max[2] + 10., 0., 0., 0.];
    if let Some(values) = input.initial.as_deref() {
        match values.len() {
            6 => initial.copy_from_slice(values),
            3 => initial[..3].copy_from_slice(values),
            length if length == joints.len() => {
                for (&joint, &value) in joints.iter().zip(values) {
                    initial[joint.index()] = value;
                }
            }
            _ => return Err("initial must contain XYZ, the configured joints, or XYZABC".into()),
        }
    }
    let [x, y, z, ..] = initial;
    let mut config = MachineConfig {
        initial_machine_xyz: [x, y, z],
        initial_tool: input.initial_tool,
        ..MachineConfig::default()
    };
    playback::configure_controller(&mut config, profile, initial)?;
    let lines: Vec<_> = op_comments.iter().map(|(_, _, lines)| *lines).collect();
    let mut tools = BTreeMap::new();
    let numbered = |definition: &chipwise_tools::Tool| {
        let number = definition
            .number
            .ok_or_else(|| format!("Tool {} has no number", definition.id))?;
        Ok::<_, String>((number, Tool::from_definition(number, definition, None)?))
    };
    for definition in &input.tools {
        let (number, tool) = numbered(definition)?;
        if tools.insert(number, tool).is_some() {
            return Err(format!("Duplicate tool T{number}"));
        }
    }
    let explicit: BTreeSet<_> = tools.keys().copied().collect();
    if let Some(setup_tools) = options.setup_tools {
        for definition in setup_tools {
            let (number, tool) = numbered(definition)?;
            tools.entry(number).or_insert(tool);
        }
    } else {
        let default_library = chipwise_cam::effective_tool_library(&chipwise_cam::Job::default())?;
        let default_library = chipwise_tools::import_default(&default_library.to_string(), None)
            .map_err(|err| err.to_string())?
            .library;
        for definition in &default_library.tools {
            if let Some(number) = definition.number
                && let std::collections::btree_map::Entry::Vacant(entry) = tools.entry(number)
                && let Some(tool) = Tool::from_definition(
                    number,
                    definition,
                    default_library.holder_for(definition),
                )
                .ok()
            {
                entry.insert(tool);
            }
        }
    }
    let gauge_lengths = tools
        .iter()
        .map(|(&number, tool)| (number, tool.gauge_length))
        .collect();
    let mut motion = decode_with_tools(
        source,
        &config,
        machine.as_ref(),
        &lines,
        profile
            .tool_changer
            .as_ref()
            .and_then(|changer| changer.tool_change_time_s),
        &gauge_lengths,
    );
    let used: BTreeSet<_> = motion.tools.iter().copied().collect();
    tools.retain(|number, _| explicit.contains(number) || used.contains(number));
    let tools = playback::bind_tools(&mut motion, tools)?;
    let part = part
        .map(|path| read_part(path, options.face_ids))
        .transpose()?;
    let settings = Settings {
        finish_tolerance: input.finish_tolerance.unwrap_or(options.finish_tolerance),
        spacing: input.spacing,
    };
    let incoming = if options.transfer.is_some() {
        options.incoming
    } else {
        seed::shape(stock_shape)
    };
    let stock = simulate_with_transfer_and_removal_until(
        machine.as_ref(),
        &motion.moves,
        stock_shape,
        &tools,
        part.as_ref(),
        settings,
        options.transfer,
        removal,
        &AtomicBool::new(false),
    )?;
    let op_names: Vec<String> = op_comments
        .iter()
        .map(|(_, name, _)| (*name).to_owned())
        .collect();
    let context = Context {
        setup: None,
        ops: &op_names,
        tolerance: settings.finish_tolerance,
        mesh_deflection: options.mesh_deflection,
        excess: true,
    };
    let mut findings = motion_findings(&motion, &context);
    let complete = !findings
        .iter()
        .any(|f| f.blocks_post() || stops_decoding(f));
    findings.extend(stock_findings(&stock, &context));
    let (audit, prefix) = match incoming {
        Some(seed) => verify_and_advance(
            seed,
            machine.as_ref(),
            &motion.moves,
            &tools,
            &AtomicBool::new(false),
        )
        .map_err(|e| e.to_string())?,
        None => (
            StockAudit::unavailable(motion.moves.len(), Reason::History),
            None,
        ),
    };
    audit.extend_findings(&motion.moves, &context, &mut findings);
    let prefix = prefix.filter(|_| complete);
    let contacts = findings
        .iter()
        .filter(|f| f.class == Class::Collision && f.body == Some(Body::Stock))
        .count();
    if let Some(check) = &options.fixtures {
        let ids: Option<Vec<&str>> = options
            .operations
            .map(|operations| operations.iter().map(|op| op.op_id.as_str()).collect());
        findings.extend(crate::fixtures::findings(
            check,
            machine.as_ref(),
            &motion,
            &context,
            ids.as_deref(),
        )?);
    }
    let errors = findings.iter().any(Finding::blocks_post);
    let problems: Vec<_> = findings
        .iter()
        .map(|finding| problem(finding, motion.total))
        .collect();
    let summary = stock.summary;
    let mut report = json!({
        "source":"posted","total":motion.total,"timing":motion.timing,
        "continuousStock":{
            "model":"nominalCommanded", "checked":audit.checked,
            "contacts":audit.contacts,"unresolved":audit.unresolved, "retraces":audit.retraces,
            "landings":audit.landings, "levelFeeds":audit.level_feeds, "withdrawals":audit.withdrawals,
            "clear":complete && audit.is_clear(),
        },
        "summary":{"remainingMm3":summary.remaining_mm3, "leftoverMaxMm":summary.leftover_max_mm,
            "leftoverInScopeMaxMm":summary.leftover_max_mm, "gougeMaxMm":summary.gouge_max_mm,
            "authorizedGougeMaxMm":summary.authorized_gouge_max_mm, "collisions":contacts, "sampledCollisions":summary.collisions,
            "maxTipFeedRatio":motion.max_tip_feed_ratio,"windingTurns":motion.winding_turns(),
            "windingTurnsByAxis":motion.winding_turns_by_axis},
        "problems":problems,
    });
    let stock = Replayed { stock, prefix };
    if !options.timeline {
        return Ok((report, errors, stock));
    }
    let ops: Vec<_> = op_comments
        .iter()
        .enumerate()
        .map(|(i, (_, name, _))| {
            let mut moves = motion
                .moves
                .iter()
                .filter(|movement| movement.op == Some(i));
            let first = moves.next();
            let last = moves.next_back().or(first);
            let id = options
                .operations
                .map_or(*name, |operations| &operations[i].op_id);
            json!({"id":id,"name":name,"colorIndex":i,
            "t0":first.map_or(0., |m| m.t0), "t1":last.map_or(0., |m| m.t1),
            "tool":first.and_then(|m| m.tool).map(|index| format!("T{}", motion.tools[index]))})
        })
        .collect();
    report["kinematics"] = json!(playback::kinematics(machine.as_ref()));
    report["joints"] = json!(
        joints
            .iter()
            .map(|joint| joint.as_str())
            .collect::<Vec<_>>()
    );
    report["segments"] = json!(playback::segments(&motion.moves, &joints));
    report["tools"] = json!(tools);
    report["ops"] = json!(ops);
    Ok((report, errors, stock))
}

/// A replay finding as a row of the report's problem list. Stock left is a
/// fact about the end of the program, so it sits at the program's end.
fn problem(finding: &Finding, total: f64) -> Value {
    let mut problem = chipwise_verify::problem_fields(finding);
    problem["text"] = json!(finding.text());
    problem["t"] = json!(finding.t.unwrap_or(total));
    problem["xyz"] = json!(finding.at.map(|at| at.xyz));
    for (key, value) in [
        ("component", json!(finding.tool_part)),
        ("bounds", json!(finding.bounds)),
        ("limit", json!(finding.limit)),
        ("resolution", json!(finding.resolution)),
        ("regionFingerprint", json!(finding.fingerprint)),
    ] {
        if !value.is_null() {
            problem[key] = value;
        }
    }
    problem
}

pub(crate) fn read_program(program: &Path) -> Result<String, String> {
    fs::read_to_string(program).map_err(|error| format!("{}: {error}", program.display()))
}

pub(crate) fn read_profile(profile: &Path) -> Result<Machine, String> {
    if profile.is_file() {
        return chipwise_tools::load_machine(profile).map_err(|err| err.to_string());
    }
    let name = profile
        .to_str()
        .ok_or("Machine profile must be a file or bundled profile name")?;
    chipwise_tools::bundled_machines()
        .map_err(|err| err.to_string())?
        .into_iter()
        .find(|profile| profile.name == chipwise_tools::canonical_machine_id(name))
        .ok_or_else(|| format!("Unknown machine profile {name}"))
}

pub(crate) fn read_stock(stock: &Path) -> Result<Input, String> {
    if stock.is_file() {
        let input = fs::read(stock).map_err(|err| format!("{}: {err}", stock.display()))?;
        return serde_json::from_slice(&input).map_err(|err| format!("{}: {err}", stock.display()));
    }
    let text = stock
        .to_str()
        .ok_or("Stock must be JSON or an ASCII box specification")?;
    if text.starts_with('{') {
        return serde_json::from_str(text).map_err(|err| err.to_string());
    }
    let coordinates = |point: &str| -> Result<[f64; 3], String> {
        point
            .split(',')
            .map(|coord| coord.trim().parse::<f64>().map_err(|err| err.to_string()))
            .collect::<Result<Vec<_>, _>>()?
            .try_into()
            .map_err(|_| "Each box corner needs three coordinates".into())
    };
    let (min, max) = if let Some((min, max)) = text.split_once(':') {
        (coordinates(min)?, coordinates(max)?)
    } else {
        ([0.; 3], coordinates(text)?)
    };
    Ok(Input::stock_box(min, max))
}

fn read_part(path: &Path, face_ids: Option<&[usize]>) -> Result<PartMesh, String> {
    let bytes = fs::read(path).map_err(|err| format!("{}: {err}", path.display()))?;
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "step" | "stp" => {
            let part = chipwise_cam::analyse_step(&bytes)?;
            let vertices: Vec<f64> = serde_json::from_value(part.mesh["positions"].clone())
                .map_err(|err| err.to_string())?;
            let indices: Vec<u32> = serde_json::from_value(part.mesh["indices"].clone())
                .map_err(|err| err.to_string())?;
            let vertices = triples(&vertices)?;
            let triangles = triples(&indices)?;
            PartMesh::new(vertices, triangles)
        }
        "stl" => read_stl(&bytes, face_ids),
        _ => Err("Part must be an STL or STEP file".into()),
    }
}

fn triples<T: Copy>(values: &[T]) -> Result<Vec<[T; 3]>, String> {
    if !values.len().is_multiple_of(3) {
        return Err("Triangle data is incomplete".into());
    }
    Ok(values
        .chunks_exact(3)
        .map(|chunk| [chunk[0], chunk[1], chunk[2]])
        .collect())
}

fn read_stl(bytes: &[u8], face_ids: Option<&[usize]>) -> Result<PartMesh, String> {
    let count = bytes
        .get(80..84)
        .map(|bytes| u32::from_le_bytes(bytes.try_into().expect("four bytes")) as usize);
    let vertices: Vec<[f64; 3]> =
        if let Some(count) = count.filter(|count| bytes.len() == 84 + 50 * count) {
            let mut vertices = Vec::with_capacity(count * 3);
            for record in bytes[84..].chunks_exact(50) {
                for vertex in record[12..48].chunks_exact(12) {
                    vertices.push(std::array::from_fn(|axis| {
                        let offset = axis * 4;
                        f64::from(f32::from_le_bytes(
                            vertex[offset..offset + 4].try_into().expect("four bytes"),
                        ))
                    }));
                }
            }
            vertices
        } else {
            let input = std::str::from_utf8(bytes).map_err(|_| "Invalid binary STL length")?;
            let mut vertices = Vec::new();
            for line in input.lines() {
                let mut words = line.split_whitespace();
                if words.next() != Some("vertex") {
                    continue;
                }
                let xyz = words
                    .map(|word| word.parse::<f64>().map_err(|err| err.to_string()))
                    .collect::<Result<Vec<_>, _>>()?;
                vertices.push(
                    xyz.try_into()
                        .map_err(|_| "STL vertex needs three coordinates")?,
                );
            }
            vertices
        };
    if vertices.len() > u32::MAX as usize || vertices.len() < 3 || !vertices.len().is_multiple_of(3)
    {
        return Err("Invalid STL triangle count".into());
    }
    let triangles = (0..vertices.len() as u32)
        .step_by(3)
        .map(|i| [i, i + 1, i + 2])
        .collect();
    match face_ids {
        Some(ids) => PartMesh::with_face_ids(vertices, triangles, ids.to_vec()),
        None => PartMesh::new(vertices, triangles),
    }
}

#[cfg(test)]
mod continuous_tests {
    use super::*;

    #[test]
    fn independent_program_reports_nominal_contact_and_a_real_clear_control() {
        let input: Input = serde_json::from_value(json!({
            "min": [-1.,-1.,-0.1], "max":[1.,1.,0.],
            "initial":[-2., 0., 2.], "spacing":0.1,
            "tools":[{
                "id":"m", "number":1, "name":"End mill", "kind":"flat_endmill",
                "material":"carbide","units":"mm",
                "geometry":{"diameter":1.0,"flute_length":3.0,"shank_diameter":1.0},
                "stickout":5.0,"source":{"format":"chipwise"}
            }]
        }))
        .unwrap();
        let machine = read_profile(Path::new("pm728vt")).unwrap();
        let run = |z| {
            let source = format!("G21 G90 G54 G17 G61.1\nT1 M6\nG0 Z{z}\nG0 X2\nM30\n");
            replay(
                &source,
                &machine,
                input.clone(),
                None,
                ReplayOptions::default(),
            )
            .unwrap()
        };
        let (report, failed, _) = run(0.1);
        assert!(!failed, "{report}");
        assert_eq!(report["continuousStock"]["clear"], true, "{report}");
        let (report, failed, _) = run(-0.0005);
        assert!(failed, "{report}");
        assert_eq!(report["continuousStock"]["contacts"], 1, "{report}");
        assert_eq!(report["summary"]["sampledCollisions"], 0, "{report}");
        assert_eq!(report["summary"]["collisions"], 1, "{report}");
        assert!(
            report["problems"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"] == "replay.rapid_into_stock" && f["line"] == 4)
        );
    }
}
