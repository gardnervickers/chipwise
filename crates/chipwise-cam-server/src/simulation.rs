//! Posted-program simulation and revision-local playback artifacts.

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use axum::body::Bytes;
use chipwise_cam::{
    Bounds, Part, Planned, SetupProgram,
    verification::{ProgramVerification, restricted_tool_numbers},
};
use chipwise_gcode::contract::{RotaryAxis, Severity};
use chipwise_kinematics::{IDENTITY, Kinematics, for_machine};
use chipwise_post::PostedProgram;
use chipwise_sim::{
    motion::{
        MotionProgram, OperationLines, from_interpreted_with_tools_until, interpret_with_kinematics,
    },
    playback,
    stock::{
        RegionKind, Settings, Simulation, StockShape, StockTransfer, simulate_with_transfer_until,
    },
    tool::{Component, Tool},
};
use serde::Serialize;
use serde_json::{Value, json};

use crate::{draft::Draft, geometry, output, presentation::DiagnosticLabels, sessions::log_timing};

pub(crate) const DEFAULT_RESOLUTION: usize = 192;

type SetupResult = Result<Arc<SetupSimulation>, String>;
type SetupCell = Arc<OnceLock<SetupResult>>;

#[derive(Default)]
pub(crate) struct Simulations {
    setups: Mutex<HashMap<String, SetupCell>>,
    canceled: Arc<AtomicBool>,
}

impl Simulations {
    pub(crate) fn new(canceled: Arc<AtomicBool>) -> Self {
        Self {
            setups: Mutex::default(),
            canceled,
        }
    }

    pub(crate) fn canceled(&self) -> &AtomicBool {
        &self.canceled
    }

    pub(crate) fn is_current(&self) -> bool {
        !self.canceled.load(Ordering::Relaxed)
    }

    pub(crate) fn get(
        &self,
        rev: u64,
        setup_id: &str,
        part: &Part,
        planned: &Planned,
        draft: &Draft,
        snapshot: &Value,
    ) -> SetupResult {
        if !self.is_current() {
            return Err("Simulation revision was superseded".into());
        }
        let entry = self
            .setups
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
                if !self.is_current() {
                    return Err("Simulation revision was superseded".into());
                }
                let result = SetupSimulation::build(
                    setup_id,
                    part,
                    planned,
                    draft,
                    snapshot,
                    transfer,
                    self.canceled(),
                );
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
    tools: Vec<Tool>,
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
                && movement.pose(self.machine.as_ref(), 0.).axis == [0., 0., 1.]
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
        canceled: &AtomicBool,
    ) -> Result<Self, String> {
        // /mesh with this setup already expresses the part in its A=0 work frame.
        let setup = geometry::display_setup(planned, Some(setup_id))?;
        let Bounds { min, max } = serde_json::from_value(setup["stock"].clone())
            .map_err(|err| format!("Stock bounds for {setup_id}: {err}"))?;
        let mesh_deflection = part.mesh["deflection_mm"].as_f64().unwrap_or(0.);
        let part = geometry::simulation_mesh(part, planned, setup_id)?;
        if canceled.load(Ordering::Relaxed) {
            return Err("Simulation revision was superseded".into());
        }
        let model = chipwise_tools::bundled_machines()
            .map_err(|err| err.to_string())?
            .into_iter()
            .find(|model| model.name == chipwise_tools::canonical_machine_id(&planned.job.machine))
            .ok_or_else(|| format!("Unknown machine profile {}", planned.job.machine))?;
        let machine = for_machine(&model, IDENTITY).map_err(|err| err.to_string())?;
        let tolerance = planned.job.finish_tolerance_mm;
        let program = planned
            .programs
            .iter()
            .find(|entry| entry.setup == setup_id);
        let (mut motion, physical_lines, mut issues, tools) = if let Some(program) = program {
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
                canceled,
            )?
        } else {
            let config = chipwise_gcode::contract::MachineConfig::default();
            (
                chipwise_sim::motion::decode("", &config, machine.as_ref(), &[], None),
                Vec::new(),
                Vec::new(),
                BTreeMap::new(),
            )
        };
        let tools = playback::bind_tools(&mut motion, tools)?;
        let ops = operations(program, &motion, draft, planned);
        let transferred = transfer.is_some();
        let stock = simulate_with_transfer_until(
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
            canceled,
        )?;
        for finding in &motion.findings {
            if issues.iter().any(|issue| {
                issue["code"] == finding.code
                    && issue["line"].as_u64() == finding.line.map(|line| line as u64)
            }) {
                continue;
            }
            let line = finding.line;
            let mut issue = json!({
                "kind":"limit", "severity":finding.severity, "message":finding.message,
                "code":finding.code, "line":line, "t":finding.t,
                "xyz":finding.location, "op":operation_id(&ops, finding.op),
                "moveIndex":line.and_then(|line| motion_index(&physical_lines, line)),
            });
            if let Some(source) = finding.source {
                issue["source"] = json!(source);
            }
            issues.push(issue);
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
            let mut issue = json!({
                "kind":kind, "severity":"error", "message":message,
                "line":collision.line, "t":collision.t,
                "xyz":collision.location, "op":operation_id(&ops, collision.op),
                "moveIndex":motion_index(&physical_lines, collision.line),
                "contact_body":"stock", "tool_part":component, "volumeMm3":collision.volume_mm3,
            });
            if let Some(source) = collision.source {
                issue["source"] = json!(source);
            }
            issues.push(issue);
        }
        for region in &stock.regions {
            if region.kind != RegionKind::Gouge {
                continue;
            }
            let size: [f64; 3] = std::array::from_fn(|i| region.max[i] - region.min[i]);
            let unresolved = region.max_mm - tolerance <= mesh_deflection;
            let line = (region.line != 0).then_some(region.line);
            let mut issue = json!({
                "kind":"gouge",
                "severity":if unresolved { "warning" } else { "error" },
                "message":if unresolved { "Apparent gouge is within the STEP mesh deflection" }
                    else { "Cutter removes material inside the part" },
                "status":unresolved.then_some("unresolved"),
                "contact_body":"part", "tool_part":"cutter",
                "t":region.t, "line":line,
                "op":operation_id(&ops, region.op),
                "moveIndex":line.and_then(|line| motion_index(&physical_lines, line)),
                "xyz":region.location, "depth":region.max_mm, "volumeMm3":region.volume_mm3,
                "bounds":{"min":region.min,"max":region.max},
                "regionSize":size, "regionFingerprint":region.fingerprint,
            });
            if let Some(source) = region.source {
                issue["source"] = json!(source);
            }
            issues.push(issue);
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
        problems: &[Value],
        leftover_in_scope: Option<f64>,
    ) -> Value {
        let volume = self.stock.volume_spec(resolution, self.motion.total);
        let spec = &self.stock.summary;
        let joints = playback::joint_names(self.machine.as_ref());
        json!({
            "rev":rev,"setup":setup,"source":"posted","joints":joints.iter().map(|joint| joint.as_str()).collect::<Vec<_>>(),
            "kinematics":playback::kinematics(self.machine.as_ref()),
            "tools":self.tools, "ops":self.ops,
            "segments":playback::segments(&self.motion.moves, &joints), "total":self.motion.total, "timing":self.motion.timing,
            "volume":{"url":url,"dims":volume.dims,"min":volume.min,"max":volume.max,"timeScale":volume.time_scale},
            "summary":{
                "remainingMm3":spec.remaining_mm3, "leftoverMaxMm":spec.leftover_max_mm,
                "leftoverInScopeMaxMm":leftover_in_scope,
                "gougeMaxMm":spec.gouge_max_mm, "collisions":spec.collisions,
                "maxTipFeedRatio":self.motion.max_tip_feed_ratio, "windingTurns":self.motion.winding_turns,
                "windingTurnsByAxis":self.motion.winding_turns_by_axis,
            },
            "problems":problems,
        })
    }

    pub(crate) fn volume(
        &self,
        rev: u64,
        resolution: usize,
        canceled: &AtomicBool,
    ) -> Result<Bytes, String> {
        let mut cache = self.volume.lock().map_err(|err| err.to_string())?;
        if let Some(index) = cache.iter().position(|(known, _)| *known == resolution) {
            let entry = cache.remove(index).expect("known volume cache entry");
            let bytes = entry.1.clone();
            cache.push_front(entry);
            return Ok(bytes);
        }
        let started = Instant::now();
        let volume = self
            .stock
            .volume_until(resolution, self.motion.total, canceled)
            .ok_or("Simulation revision was superseded")?;
        let bytes = Bytes::from(volume.bytes);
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

type ReadPost = (
    MotionProgram,
    Vec<(usize, usize, u64)>,
    Vec<Value>,
    BTreeMap<u32, Tool>,
);

fn read_post(
    planned: &Planned,
    program: &SetupProgram,
    snapshot: &Value,
    model: &chipwise_tools::Machine,
    machine: &dyn Kinematics,
    tool_change_seconds: Option<f64>,
    canceled: &AtomicBool,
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
    let tools = simulation_tools(
        planned,
        program,
        posted.tool_assignments.iter().map(|tool| tool.number),
    )?;
    let gauge_lengths = tools
        .iter()
        .map(|(&number, tool)| (number, tool.effective_gauge_length()))
        .collect();
    let mut config = verification.machine_config().clone();
    playback::configure_controller(&mut config, model, [0.; 6])?;
    let report = verification.verify_with_interpreter(&posted.text, |source, _| {
        interpret_with_kinematics(source, &config, machine, &gauge_lengths)
    });
    let lines = operation_lines(program, &posted);
    let motion = from_interpreted_with_tools_until(
        &report.program,
        &config,
        machine,
        &lines,
        tool_change_seconds,
        &gauge_lengths,
        canceled,
    )
    .ok_or("Simulation revision was superseded")?;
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
        let movement = line.and_then(|line| motion.move_at_line(line));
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
    Ok((motion, physical_lines, issues, tools))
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

fn operations(
    program: Option<&SetupProgram>,
    motion: &MotionProgram,
    draft: &Draft,
    planned: &Planned,
) -> Vec<Operation> {
    let labels = DiagnosticLabels::new(Some(draft), Some(planned));
    let mut spans = HashMap::<usize, (f64, f64, Option<usize>)>::new();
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
                tool: tool.map(|index| format!("T{}", motion.tools[index])),
            }
        })
        .collect()
}

fn simulation_tools(
    planned: &Planned,
    program: &SetupProgram,
    numbers: impl IntoIterator<Item = u32>,
) -> Result<BTreeMap<u32, Tool>, String> {
    let library = chipwise_cam::effective_tool_library(&planned.job)?;
    let library = chipwise_tools::import_default(&library.to_string(), None)
        .map_err(|err| err.to_string())?
        .library;
    let mut result = BTreeMap::new();
    for number in numbers
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>()
    {
        let original = library
            .tools
            .iter()
            .find(|tool| tool.number == Some(number))
            .ok_or_else(|| format!("No cutter geometry for T{number}"))?;
        let mut definition = original.clone();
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
        let tool = Tool::from_definition(number, &definition, library.holder_for(original))
            .ok_or_else(|| format!("Incomplete simulation geometry for T{number}"))?;
        result.insert(number, tool);
    }
    Ok(result)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tolerance_tests {
    use super::*;

    #[test]
    fn omitted_and_explicit_tolerances_match_native_comparison() {
        let part = chipwise_cam::analyse_step(include_bytes!(
            "../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let mut draft = Draft::new("cube-mm.step", &part.sha256);
        for (settings, expected) in [
            (Value::Null, chipwise_cam::DEFAULT_FINISH_TOLERANCE_MM),
            (json!({"tolerance":0.16}), 0.16),
        ] {
            draft.settings["simulation"] = settings;
            let planned = chipwise_cam::plan(&part, draft.prepare(&part).unwrap()).unwrap();
            let setup = geometry::display_setup(&planned, None).unwrap()["id"]
                .as_str()
                .unwrap();
            let native = chipwise_cam::simulate(&planned);
            let report = native["setups"]
                .as_array()
                .unwrap()
                .iter()
                .find(|report| report["setup"] == setup)
                .unwrap();
            assert_eq!(report["leftover"]["tolerance_mm"].as_f64(), Some(expected));
            let revision = Simulations::default();
            let replay = revision
                .get(1, setup, &part, &planned, &draft, &Value::Null)
                .unwrap();
            assert_eq!(replay.tolerance, expected);
        }
    }
}
