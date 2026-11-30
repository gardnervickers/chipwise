//! Posted-program simulation and revision-local playback artifacts.

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::{Arc, Mutex, OnceLock},
    time::Instant,
};

use axum::body::Bytes;
use chipwise_cam::{
    Bounds, Part, Planned, SetupProgram,
    verification::{ProgramVerification, restricted_tool_numbers},
};
use chipwise_gcode::contract::{RotaryAxis, Severity};
use chipwise_kinematics::{IDENTITY, JointName, Kinematics, for_machine};
use chipwise_post::PostedProgram;
use chipwise_sim::{
    motion::{JointMove, MotionProgram, MoveKind, OperationLines, from_interpreted},
    stock::{RegionKind, Settings, Simulation, StockShape, StockTransfer, simulate_with_transfer},
    tool::{Component, Tool},
};
use serde::Serialize;
use serde_json::{Value, json};

use crate::{draft::Draft, geometry, output, presentation::DiagnosticLabels, sessions::log_timing};

pub(crate) const DEFAULT_RESOLUTION: usize = 192;

type SetupResult = Result<Arc<SetupSimulation>, String>;
type SetupCell = Arc<OnceLock<SetupResult>>;

#[derive(Default)]
pub(crate) struct Simulations(Mutex<HashMap<String, SetupCell>>);

impl Simulations {
    pub(crate) fn get(
        &self,
        rev: u64,
        setup_id: &str,
        part: &Part,
        planned: &Planned,
        draft: &Draft,
        snapshot: &Value,
    ) -> SetupResult {
        let entry = self
            .0
            .lock()
            .map_err(|err| err.to_string())?
            .entry(setup_id.into())
            .or_default()
            .clone();
        entry
            .get_or_init(|| {
                let started = Instant::now();
                let previous_id = planned.plan["setups"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take_while(|setup| setup["id"] != setup_id)
                    .last()
                    .and_then(|setup| setup["id"].as_str());
                let previous = previous_id.and_then(|id| {
                    let result = self.get(rev, id, part, planned, draft, snapshot).ok()?;
                    let this = geometry::display_frame(planned, Some(setup_id)).ok()?;
                    let other = geometry::display_frame(planned, Some(id)).ok()?;
                    (!result
                        .issues
                        .iter()
                        .any(|issue| issue["kind"] == "limit" && issue["severity"] == "error"))
                    .then(|| (result, this.transform_into(other)))
                });
                let transfer = previous
                    .as_ref()
                    .and_then(|(result, transform)| StockTransfer::new(&result.stock, *transform));
                let result =
                    SetupSimulation::build(setup_id, part, planned, draft, snapshot, transfer);
                log_timing(rev, &format!("{setup_id} posted simulation"), started);
                result.map(Arc::new)
            })
            .clone()
    }
}

pub(crate) struct SetupSimulation {
    pub(crate) stock: Simulation,
    pub(crate) tolerance: f64,
    pub(crate) issues: Vec<Value>,
    motion: MotionProgram,
    machine: Box<dyn Kinematics>,
    tools: BTreeMap<u32, Tool>,
    ops: Vec<Operation>,
    volume: Mutex<VecDeque<(usize, Bytes)>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Operation {
    id: String,
    name: String,
    color_index: usize,
    t0: f64,
    t1: f64,
    tool: Option<String>,
}

impl SetupSimulation {
    pub(crate) fn time_at_line(&self, line: usize) -> f64 {
        self.motion.time_at_line(line)
    }

    pub(crate) fn has_axial_stock_model(&self) -> bool {
        self.motion.moves.iter().all(|movement| {
            !movement.has_rotary_motion()
                && self.machine.forward(movement.from).axis == [0., 0., 1.]
        })
    }

    pub(crate) fn stock_review_time(&self) -> f64 {
        self.motion.total
    }

    fn build(
        setup_id: &str,
        part: &Part,
        planned: &Planned,
        draft: &Draft,
        snapshot: &Value,
        transfer: Option<StockTransfer<'_>>,
    ) -> Result<Self, String> {
        // /mesh with this setup already expresses the part in its A=0 work frame.
        let setup = geometry::display_setup(planned, Some(setup_id))?;
        let Bounds { min, max } = serde_json::from_value(setup["stock"].clone())
            .map_err(|err| format!("Stock bounds for {setup_id}: {err}"))?;
        let mesh_deflection = part.mesh["deflection_mm"].as_f64().unwrap_or(0.);
        let part = geometry::simulation_mesh(part, planned, setup_id)?;
        let model = chipwise_tools::bundled_machines()
            .map_err(|err| err.to_string())?
            .into_iter()
            .find(|model| model.name == chipwise_tools::canonical_machine_id(&planned.job.machine))
            .ok_or_else(|| format!("Unknown machine profile {}", planned.job.machine))?;
        let machine = for_machine(&model, IDENTITY).map_err(|err| err.to_string())?;
        let tolerance = draft.settings["simulation"]["tolerance"]
            .as_f64()
            .filter(|value| value.is_finite() && *value > 0.)
            .unwrap_or(0.02);
        let program = planned
            .programs
            .iter()
            .find(|entry| entry.setup == setup_id);
        let (motion, physical_lines, mut issues) = if let Some(program) = program {
            let tool_change_seconds = model
                .tool_changer
                .as_ref()
                .and_then(|changer| changer.tool_change_time_s);
            read_post(
                planned,
                program,
                snapshot,
                &model,
                machine.as_ref(),
                tool_change_seconds,
            )?
        } else {
            let config = chipwise_gcode::contract::MachineConfig::default();
            (
                chipwise_sim::motion::decode("", &config, machine.as_ref(), &[], None),
                Vec::new(),
                Vec::new(),
            )
        };
        let tools = simulation_tools(planned, program, &motion)?;
        let ops = operations(program, &motion, draft, planned);
        let transferred = transfer.is_some();
        let stock = simulate_with_transfer(
            machine.as_ref(),
            &motion.moves,
            StockShape::Box { min, max },
            &tools,
            Some(&part),
            Settings {
                finish_tolerance: tolerance,
                ..Settings::default()
            },
            transfer,
        )?;
        for finding in &motion.findings {
            if issues.iter().any(|issue| {
                issue["code"] == finding.code
                    && issue["line"].as_u64() == finding.line.map(|line| line as u64)
            }) {
                continue;
            }
            let line = finding.line;
            issues.push(json!({
                "kind":"limit", "severity":finding.severity, "message":finding.message,
                "code":finding.code, "line":line, "t":finding.t,
                "xyz":finding.location, "op":operation_id(&ops, finding.op),
                "moveIndex":line.and_then(|line| motion_index(&physical_lines, line)),
            }));
        }
        for collision in &stock.collisions {
            let component = collision.component;
            let kind = if component == Component::Cutter {
                "rapid_into_stock"
            } else {
                "collision"
            };
            let message = match component {
                Component::Cutter if collision.rotary => {
                    "Cutter contacts stock during a rotary rapid"
                }
                Component::Cutter => "Cutter contacts stock during a rapid",
                Component::Shank => "Shank contacts remaining stock",
                Component::Holder => "Holder contacts remaining stock",
            };
            issues.push(json!({
                "kind":kind, "severity":"error", "message":message,
                "line":collision.line, "t":collision.t,
                "xyz":collision.location, "op":operation_id(&ops, collision.op),
                "moveIndex":motion_index(&physical_lines, collision.line),
                "contact_body":"stock", "tool_part":component, "volumeMm3":collision.volume_mm3,
            }));
        }
        for region in &stock.regions {
            let size: [f64; 3] = std::array::from_fn(|i| region.max[i] - region.min[i]);
            let leftover = region.kind == RegionKind::Leftover;
            let xyz = if leftover {
                std::array::from_fn(|i| (region.min[i] + region.max[i]) * 0.5)
            } else {
                region.location
            };
            let unresolved = !leftover && region.max_mm - tolerance <= mesh_deflection;
            let line = (region.line != 0).then_some(region.line);
            issues.push(json!({
                "kind":if leftover { "left" } else { "gouge" },
                "severity":if leftover || unresolved { "warning" } else { "error" },
                "message":if leftover { "Excess stock remains" }
                    else if unresolved { "Apparent gouge is within the STEP mesh deflection" }
                    else { "Cutter removes material inside the part" },
                "status":unresolved.then_some("unresolved"),
                "contact_body":if leftover { "stock" } else { "part" }, "tool_part":"cutter",
                "t":if leftover { motion.total } else { region.t }, "line":line,
                "op":operation_id(&ops, region.op),
                "moveIndex":line.and_then(|line| motion_index(&physical_lines, line)),
                "xyz":xyz, "depth":region.max_mm, "volumeMm3":region.volume_mm3,
                "bounds":{"min":region.min,"max":region.max},
                "regionSize":size, "regionFingerprint":region.fingerprint,
                "regionDescription":leftover.then_some("Unaddressed stock remains after the posted motions"),
                "blocksPost":leftover,
            }));
        }
        if !transferred
            && planned.plan["setups"]
                .get(0)
                .and_then(|first| first["id"].as_str())
                != Some(setup_id)
        {
            issues.push(json!({
                "kind":"limit", "severity":"note",
                "message":"This setup starts from its stock box because previous setup stock transfer is unavailable.",
                "t":0., "line":null,
            }));
        }
        Ok(Self {
            stock,
            tolerance,
            issues,
            motion,
            machine,
            tools,
            ops,
            volume: Mutex::default(),
        })
    }

    pub(crate) fn manifest(
        &self,
        rev: u64,
        setup: &str,
        url: String,
        resolution: usize,
        problems: &Value,
    ) -> Value {
        let volume = self.stock.volume_spec(resolution, self.motion.total);
        let spec = &self.stock.summary;
        let mut joints: Vec<_> = self
            .machine
            .joints()
            .iter()
            .map(|joint| joint.name)
            .collect();
        if joints.len() == 3 {
            joints.push(JointName::A);
        }
        json!({
            "rev":rev,"setup":setup,"source":"posted","joints":joints.iter().map(|joint| joint.as_str()).collect::<Vec<_>>(),
            "kinematics":{
                "kind":self.machine.kind(), "workFromPart":self.machine.work_from_part(),
                "rotary":self.machine.rotary().iter().map(|axis| json!({
                    "name":axis.name,"axis":axis.axis,"center":axis.center,"sign":axis.sign,
                    "wrapped":axis.wrapped,"min":axis.min,"max":axis.max,
                })).collect::<Vec<_>>(),
            },
            "tools":self.tools.values().collect::<Vec<_>>(), "ops":self.ops,
            "segments":self.segments(&joints), "total":self.motion.total, "timing":self.motion.timing,
            "volume":{"url":url,"dims":volume.dims,"min":volume.min,"max":volume.max,"timeScale":volume.time_scale},
            "summary":{
                "remainingMm3":spec.remaining_mm3, "leftoverMaxMm":spec.leftover_max_mm,
                "gougeMaxMm":spec.gouge_max_mm, "collisions":spec.collisions,
                "maxTipFeedRatio":self.motion.max_tip_feed_ratio, "windingTurns":self.motion.winding_turns,
            },
            "problems":problems,
        })
    }

    fn segments(&self, joints: &[JointName]) -> Segments {
        let tools: HashMap<_, _> = self
            .tools
            .keys()
            .enumerate()
            .map(|(i, &tool)| (tool, i as i64))
            .collect();
        let moves = &self.motion.moves;
        let mut out = Segments::new(moves.len(), joints.len());
        for (i, movement) in moves.iter().enumerate() {
            out.t0.push(movement.t0);
            out.t1.push(movement.t1);
            out.kind.push(match movement.kind {
                MoveKind::Rapid => 0,
                MoveKind::Linear => 1,
                MoveKind::Arc {
                    center,
                    normal,
                    sweep,
                } => {
                    out.arc.index.push(i);
                    out.arc.center.extend(center);
                    out.arc.normal.extend(normal);
                    out.arc.sweep.push(sweep);
                    if sweep < 0. { 2 } else { 3 }
                }
            });
            out.op.push(movement.op.map_or(-1, |op| op as i64));
            out.tool.push(
                movement
                    .tool
                    .and_then(|number| tools.get(&number).copied())
                    .unwrap_or(-1),
            );
            out.line.push(movement.line);
            out.from
                .extend(joints.iter().map(|joint| movement.from[joint.index()]));
            out.to
                .extend(joints.iter().map(|joint| movement.to[joint.index()]));
        }
        out
    }

    pub(crate) fn volume(&self, rev: u64, resolution: usize) -> Result<Bytes, String> {
        let mut cache = self.volume.lock().map_err(|err| err.to_string())?;
        if let Some(index) = cache.iter().position(|(known, _)| *known == resolution) {
            let entry = cache.remove(index).expect("known volume cache entry");
            let bytes = entry.1.clone();
            cache.push_front(entry);
            return Ok(bytes);
        }
        let started = Instant::now();
        let bytes = Bytes::from(self.stock.volume(resolution, self.motion.total).bytes);
        log_timing(rev, &format!("simulation volume {resolution}"), started);
        cache.push_front((resolution, bytes.clone()));
        // Keep the latest volume, plus small variants when their total fits.
        let mut retained = 0;
        let count = cache
            .iter()
            .enumerate()
            .take_while(|(index, (_, bytes))| {
                retained += bytes.len();
                *index == 0 || retained <= 32 * 1024 * 1024
            })
            .count();
        cache.truncate(count);
        Ok(bytes)
    }
}

#[derive(Serialize)]
struct Segments {
    count: usize,
    t0: Vec<f64>,
    t1: Vec<f64>,
    kind: Vec<u8>,
    op: Vec<i64>,
    tool: Vec<i64>,
    line: Vec<usize>,
    from: Vec<f64>,
    to: Vec<f64>,
    arc: Arcs,
}

impl Segments {
    fn new(count: usize, axes: usize) -> Self {
        Self {
            count,
            t0: Vec::with_capacity(count),
            t1: Vec::with_capacity(count),
            kind: Vec::with_capacity(count),
            op: Vec::with_capacity(count),
            tool: Vec::with_capacity(count),
            line: Vec::with_capacity(count),
            from: Vec::with_capacity(count * axes),
            to: Vec::with_capacity(count * axes),
            arc: Arcs::default(),
        }
    }
}

#[derive(Default, Serialize)]
struct Arcs {
    index: Vec<usize>,
    center: Vec<f64>,
    normal: Vec<f64>,
    sweep: Vec<f64>,
}

type ReadPost = (MotionProgram, Vec<(usize, usize, u64)>, Vec<Value>);

fn read_post(
    planned: &Planned,
    program: &SetupProgram,
    snapshot: &Value,
    model: &chipwise_tools::Machine,
    machine: &dyn Kinematics,
    tool_change_seconds: Option<f64>,
) -> Result<ReadPost, String> {
    let processor = chipwise_post::lookup(&planned.job.postprocessor)
        .ok_or_else(|| format!("Unknown postprocessor {}", planned.job.postprocessor))?;
    let mut options = planned.effective_post_options.clone();
    output::configure_setup_post(
        planned,
        program,
        Some(snapshot),
        &output::effective_tools(planned),
        &mut options,
    );
    let index = output::setup_index(planned, program);
    options.program_number = Some(output::program_number(options.program_number, index)?);
    let posted = processor
        .post(&program.program, &options)
        .map_err(|err| err.to_string())?;
    let mut verification =
        ProgramVerification::new(program, &posted, &options, restricted_tool_numbers(planned))?;
    if let Some(axis) = model.rotary.as_ref() {
        verification = verification.with_rotary_a(
            RotaryAxis {
                rapid_rate_deg_min: axis.max_velocity.map_or_else(
                    || RotaryAxis::default().rapid_rate_deg_min,
                    |speed| speed * 60.,
                ),
                ..RotaryAxis::default()
            },
            Some(axis.min),
            Some(axis.max),
        );
    }
    let report = verification.verify(&posted.text);
    let lines = operation_lines(program, &posted);
    let mut config = verification.machine_config().clone();
    if let Some(rapid) = model.max_rapid_mm_min {
        config.rapid_rate_mm_min = rapid;
    }
    let motion = from_interpreted(
        &report.program,
        &config,
        machine,
        &lines,
        tool_change_seconds,
    );
    let physical_lines: Vec<_> = posted
        .motion_lines
        .iter()
        .zip(&program.motions)
        .map(|(lines, movement)| (lines.first, lines.last, movement.id.saturating_sub(1)))
        .collect();
    let op = |line| {
        let index = lines.partition_point(|range| range.last < line);
        Some(
            program
                .operations
                .get(lines.get(index).filter(|range| range.first <= line)?.op)?
                .id
                .as_str(),
        )
    };
    let issue_at = |line: Option<usize>| {
        let movement = line.and_then(|line| motion_at(&motion.moves, line));
        (
            movement.map_or(motion.total, |movement| movement.t0),
            line.and_then(op),
            line.and_then(|line| motion_index(&physical_lines, line)),
        )
    };
    let mut issues: Vec<_> = report.findings.into_iter().flatten().map(|finding| {
        let (t, op, index) = issue_at(finding.line);
        json!({
            "kind":"limit", "severity":if finding.severity == Severity::Error { "error" } else { "note" },
            "message":finding.message, "code":finding.code, "line":finding.line, "t":t,
            "xyz":finding.xyz, "op":op, "moveIndex":index,
        })
    }).collect();
    if let Some(divergence) = report
        .comparison
        .and_then(|comparison| comparison.first_divergence)
    {
        let (t, op, index) = issue_at(divergence.line);
        issues.push(json!({
            "kind":"limit", "severity":"error", "message":divergence.message,
            "line":divergence.line, "t":t, "op":op, "moveIndex":index,
        }));
    }
    Ok((motion, physical_lines, issues))
}

fn operation_lines(program: &SetupProgram, posted: &PostedProgram) -> Vec<OperationLines> {
    let mut result: Vec<OperationLines> = Vec::new();
    for (op, operation) in program.operations.iter().enumerate() {
        for i in operation.start as usize..operation.end as usize {
            let Some(lines) = posted.motion_lines.get(i) else {
                break;
            };
            let planned_feed = program.motions[i].feed_mm_min;
            if let Some(previous) = result.last_mut()
                && previous.op == op
                && previous.first == lines.first
                && previous.last == lines.last
            {
                previous.planned_feed = previous.planned_feed.or(planned_feed);
                continue;
            }
            result.push(OperationLines {
                first: lines.first,
                last: lines.last,
                op,
                planned_feed,
            });
        }
    }
    result.sort_by_key(|range| (range.last, range.first));
    result
}

fn operation_id(ops: &[Operation], index: Option<usize>) -> Option<&str> {
    Some(ops.get(index?)?.id.as_str())
}

fn motion_index(lines: &[(usize, usize, u64)], line: usize) -> Option<u64> {
    let (first, _, i) = lines.get(lines.partition_point(|(_, last, _)| *last < line))?;
    (*first <= line).then_some(*i)
}

fn motion_at(moves: &[JointMove], line: usize) -> Option<&JointMove> {
    moves
        .get(moves.partition_point(|movement| movement.line < line))
        .or_else(|| moves.last())
}

fn operations(
    program: Option<&SetupProgram>,
    motion: &MotionProgram,
    draft: &Draft,
    planned: &Planned,
) -> Vec<Operation> {
    let labels = DiagnosticLabels::new(Some(draft), Some(planned));
    let mut spans = HashMap::<usize, (f64, f64, Option<u32>)>::new();
    for movement in &motion.moves {
        if let Some(op) = movement.op {
            spans
                .entry(op)
                .and_modify(|span| {
                    span.1 = movement.t1;
                    span.2 = span.2.or(movement.tool);
                })
                .or_insert((movement.t0, movement.t1, movement.tool));
        }
    }
    program
        .into_iter()
        .flat_map(|program| &program.operations)
        .enumerate()
        .map(|(color_index, operation)| {
            let (t0, t1, tool) = spans.get(&color_index).copied().unwrap_or_default();
            Operation {
                id: operation.id.clone(),
                name: labels
                    .operation(&operation.id)
                    .unwrap_or("Machining pass")
                    .to_owned(),
                color_index,
                t0,
                t1,
                tool: tool.map(|number| format!("T{number}")),
            }
        })
        .collect()
}

fn simulation_tools(
    planned: &Planned,
    program: Option<&SetupProgram>,
    motion: &MotionProgram,
) -> Result<BTreeMap<u32, Tool>, String> {
    let library = chipwise_cam::effective_tool_library(&planned.job)?;
    let library = chipwise_tools::import_default(&library.to_string(), None)
        .map_err(|err| err.to_string())?
        .library;
    let mut result = BTreeMap::new();
    for number in motion
        .moves
        .iter()
        .filter_map(|movement| movement.tool)
        .collect::<std::collections::BTreeSet<_>>()
    {
        let original = library
            .tools
            .iter()
            .find(|tool| tool.number == Some(number))
            .ok_or_else(|| format!("No cutter geometry for T{number}"))?;
        let mut definition = original.clone();
        if let Some(program) = program {
            definition.stickout = planned
                .job
                .operations
                .iter()
                .filter_map(|operation| {
                    let calculated = operation.calculated.as_ref()?;
                    (operation.setup == program.setup && calculated["tool"] == original.id)
                        .then(|| calculated["stickout_mm"].as_f64())
                        .flatten()
                })
                .reduce(f64::min)
                .or(definition.stickout);
        }
        let tool = Tool::from_definition(number, &definition, library.holder_for(original))
            .ok_or_else(|| format!("Incomplete simulation geometry for T{number}"))?;
        result.insert(number, tool);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_axis_posted_stock_agrees_with_heightfield() {
        let mut differences = Vec::new();
        for (name, input) in [
            (
                "bracket.step",
                &include_bytes!("../../../cam/samples/bracket.step")[..],
            ),
            (
                "manifold.step",
                &include_bytes!("../../../cam/samples/manifold.step")[..],
            ),
            (
                "mold.step",
                &include_bytes!("../../../cam/samples/mold.step")[..],
            ),
        ] {
            let part = chipwise_cam::analyse_step(input).unwrap();
            let mut draft = Draft::new(name, &part.sha256);
            let planned = chipwise_cam::plan(&part, draft.prepare(&part).unwrap()).unwrap();
            draft.reconcile(&planned);
            let setup = geometry::display_setup(&planned, None).unwrap()["id"]
                .as_str()
                .unwrap();
            let preview = chipwise_cam::simulation_preview(&planned);
            let reference = &preview["setups"]
                .as_array()
                .unwrap()
                .iter()
                .find(|report| report["setup"] == setup)
                .unwrap()["stock"];
            let bounds: Bounds = serde_json::from_value(reference.clone()).unwrap();
            let height: Vec<f64> = serde_json::from_value(reference["heights_mm"].clone()).unwrap();
            let average_reference = height
                .iter()
                .map(|height| height - bounds.min[2])
                .sum::<f64>()
                / height.len() as f64;
            let start = Instant::now();
            let sim = Simulations::default()
                .get(1, setup, &part, &planned, &draft, &Value::Null)
                .unwrap();
            let elapsed = start.elapsed();
            let span: [f64; 3] = std::array::from_fn(|i| bounds.max[i] - bounds.min[i]);
            let spacing = 0.2f64.max(span.into_iter().reduce(f64::max).unwrap() / 256.);
            let footprint = span[0] * span[1];
            let difference =
                (average_reference - sim.stock.summary.remaining_mm3 / footprint).abs();
            let start = Instant::now();
            let bytes = sim.volume(1, DEFAULT_RESOLUTION).unwrap().len();
            eprintln!(
                "{name} {setup}: sim {elapsed:.3?}, {bytes} volume bytes in {:.3?}, mean height difference {difference:.4} mm (spacing {spacing:.4} mm), max gouge {:.4} mm, {} collisions",
                start.elapsed(),
                sim.stock.summary.gouge_max_mm,
                sim.stock.summary.collisions
            );
            // Integrate over the footprint to avoid pairing incompatible XY sampling grids at walls.
            differences.push((name, difference, spacing));
        }
        assert!(
            differences
                .iter()
                .all(|&(_, difference, spacing)| difference <= 2. * spacing),
            "Mean stock height error exceeds two spacings: {differences:?}"
        );
    }
}
