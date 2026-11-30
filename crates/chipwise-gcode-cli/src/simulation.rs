use std::{collections::BTreeMap, fs, path::Path};

use chipwise_gcode::contract::{MachineConfig, RotaryAxis, Severity};
use chipwise_kinematics::{IDENTITY, for_machine};
use chipwise_sim::{
    motion::{comment_operations, decode},
    part::PartMesh,
    stock::{RegionKind, Settings, StockShape, simulate},
    tool::{Component, Tool},
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Input {
    #[serde(default)]
    kind: StockKind,
    min: [f64; 3],
    max: [f64; 3],
    radius: Option<f64>,
    spacing: Option<f64>,
    finish_tolerance: Option<f64>,
    #[serde(default)]
    tools: Vec<Tool>,
    initial: Option<[f64; 4]>,
    initial_tool: Option<u32>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum StockKind {
    #[default]
    Box,
    Cylinder,
}

impl Input {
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

pub(super) fn run(
    program: &Path,
    profile: &Path,
    stock: &Path,
    part: Option<&Path>,
) -> Result<(Value, bool), String> {
    let source =
        fs::read_to_string(program).map_err(|err| format!("{}: {err}", program.display()))?;
    let profile = if profile.is_file() {
        chipwise_tools::load_machine(profile).map_err(|err| err.to_string())?
    } else {
        let name = profile
            .to_str()
            .ok_or("Machine profile must be a file or bundled profile name")?;
        chipwise_tools::bundled_machines()
            .map_err(|err| err.to_string())?
            .into_iter()
            .find(|profile| profile.name == chipwise_tools::canonical_machine_id(name))
            .ok_or_else(|| format!("Unknown machine profile {name}"))?
    };
    let input = read_stock(stock)?;
    let stock_shape = input.shape()?;
    let stock_top = input.max[2];
    let [x, y, z, a] = input.initial.unwrap_or([0., 0., stock_top + 10., 0.]);
    let config = MachineConfig {
        initial_machine_xyz: [x, y, z],
        initial_tool: input.initial_tool,
        rapid_rate_mm_min: profile
            .max_rapid_mm_min
            .unwrap_or_else(|| MachineConfig::default().rapid_rate_mm_min),
        rotary_a: profile.rotary.as_ref().map(|axis| RotaryAxis {
            initial_deg: a,
            rapid_rate_deg_min: axis.max_velocity.map_or_else(
                || RotaryAxis::default().rapid_rate_deg_min,
                |speed| speed * 60.,
            ),
            ..RotaryAxis::default()
        }),
        ..MachineConfig::default()
    };
    let machine = for_machine(&profile, IDENTITY).map_err(|err| err.to_string())?;
    let op_comments = comment_operations(&source);
    let lines: Vec<_> = op_comments.iter().map(|(_, lines)| *lines).collect();
    let motion = decode(
        &source,
        &config,
        machine.as_ref(),
        &lines,
        profile
            .tool_changer
            .as_ref()
            .and_then(|changer| changer.tool_change_time_s),
    );
    let mut tools = BTreeMap::new();
    for tool in input.tools {
        let number = tool.number;
        if tools.insert(number, tool).is_some() {
            return Err(format!("Duplicate tool T{number}"));
        }
    }
    let default_library = chipwise_cam::effective_tool_library(&chipwise_cam::Job::default())?;
    let default_library = chipwise_tools::import_default(&default_library.to_string(), None)
        .map_err(|err| err.to_string())?
        .library;
    for number in motion.moves.iter().filter_map(|movement| movement.tool) {
        if let std::collections::btree_map::Entry::Vacant(entry) = tools.entry(number)
            && let Some(definition) = default_library
                .tools
                .iter()
                .find(|tool| tool.number == Some(number))
            && let Some(tool) =
                Tool::from_definition(number, definition, default_library.holder_for(definition))
        {
            entry.insert(tool);
        }
    }
    let part = part.map(read_part).transpose()?;
    let settings = Settings {
        finish_tolerance: input
            .finish_tolerance
            .unwrap_or(Settings::default().finish_tolerance),
        spacing: input.spacing,
        ..Settings::default()
    };
    let stock = simulate(
        machine.as_ref(),
        &motion.moves,
        stock_shape,
        &tools,
        part.as_ref(),
        settings,
    )?;
    let operation_id =
        |op: Option<usize>| op.and_then(|op| op_comments.get(op)).map(|(name, _)| name);
    let mut errors = false;
    let mut problems = Vec::new();
    for finding in &motion.findings {
        errors |= finding.severity == Severity::Error;
        problems.push(json!({
            "kind":"limit","severity":finding.severity,"text":finding.message,
            "code":finding.code,"line":finding.line,"t":finding.t,"xyz":finding.location,
            "op":operation_id(finding.op),
        }));
    }
    for collision in &stock.collisions {
        errors = true;
        let kind = if collision.component == Component::Cutter {
            "rapid_into_stock"
        } else {
            "collision"
        };
        problems.push(json!({
            "kind":kind,"severity":"error","text":if collision.rotary { "Tool assembly contacts stock during rotary motion" } else { "Tool assembly contacts stock" },
            "line":collision.line,"t":collision.t,"op":operation_id(collision.op),
            "xyz":collision.location,"volumeMm3":collision.volume_mm3,
            "component":collision.component,
        }));
    }
    for region in &stock.regions {
        let leftover = region.kind == RegionKind::Leftover;
        errors |= !leftover;
        problems.push(json!({
            "kind":if leftover { "left" } else { "gouge" },
            "severity":if leftover { "warning" } else { "error" },
            "text":if leftover { "Excess stock remains" } else { "Cutter removes material inside the part" },
            "line":(region.line != 0).then_some(region.line),
            "t":if leftover { motion.total } else { region.t },
            "op":operation_id(region.op),"xyz":region.location,"bounds":{"min":region.min,"max":region.max},
            "volumeMm3":region.volume_mm3,"depth":region.max_mm,"regionFingerprint":region.fingerprint,
        }));
    }
    let summary = stock.summary;
    Ok((
        json!({
            "source":"posted","total":motion.total,"timing":motion.timing,
            "summary":{"remainingMm3":summary.remaining_mm3, "leftoverMaxMm":summary.leftover_max_mm,
                "gougeMaxMm":summary.gouge_max_mm, "collisions":summary.collisions,
                "maxTipFeedRatio":motion.max_tip_feed_ratio,"windingTurns":motion.winding_turns},
            "problems":problems,
        }),
        errors,
    ))
}

fn read_stock(stock: &Path) -> Result<Input, String> {
    if stock.is_file() {
        return super::read_json(stock);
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
    serde_json::from_value(json!({"min":min,"max":max})).map_err(|err| err.to_string())
}

fn read_part(path: &Path) -> Result<PartMesh, String> {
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
        "stl" => read_stl(&bytes),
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

fn read_stl(bytes: &[u8]) -> Result<PartMesh, String> {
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
    PartMesh::new(vertices, triangles)
}
