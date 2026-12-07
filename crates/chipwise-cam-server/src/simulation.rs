//! Replay of the posted setup programs and their playback artifacts.
//!
//! Each setup is posted with the default export options and its NC decoded
//! as the controller reads it, in the zero-angle setup work frame. Export
//! releases only a program whose identity matches the replayed one. A setup
//! the post refuses replays its lowered motion and reports the refusal.

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use axum::body::Bytes;
use chipwise_cam::{Bounds, NO_TOOLPATHS, Part, Planned, SetupProgram, chain::ChainError};
use chipwise_finding::{Class, Finding, Frame, Severity, code};
use chipwise_kinematics::{Kinematics, LoweringError, Setup};
use chipwise_sim::{
    lowered,
    motion::{MotionProgram, MoveKind, MoveSource, OperationLines, Timing, decode_with_tools},
    playback,
    stock::{
        RemovalAuthorization, Settings, Simulation, StockShape, StockTransfer,
        simulate_with_transfer_and_removal_until,
    },
    tool::Tool,
};
use chipwise_verify::{Context, motion_findings, stock_findings};
use serde_json::{Value, json};

use crate::{
    geometry, output, presentation::DiagnosticLabels, program::LoweredSetup, sessions::log_timing,
};

mod finished_faces;
pub(crate) mod flip_stock;

pub(crate) const DEFAULT_RESOLUTION: usize = 192;

type SetupResult = Result<Arc<SetupSimulation>, SimulationError>;
type SetupCell = Arc<OnceLock<SetupResult>>;

#[derive(Clone, Debug)]
pub(crate) enum SimulationError {
    Unavailable(String),
    MissingPredecessorStock {
        predecessor: String,
    },
    /// None of the setup's toolpaths could be lowered. Each has its own
    /// located problem row.
    NothingToReplay {
        issues: Vec<Value>,
    },
}

impl From<String> for SimulationError {
    fn from(message: String) -> Self {
        Self::Unavailable(message)
    }
}

impl From<&str> for SimulationError {
    fn from(message: &str) -> Self {
        Self::Unavailable(message.into())
    }
}

impl std::fmt::Display for SimulationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(message) => formatter.write_str(message),
            Self::MissingPredecessorStock { predecessor } => write!(
                formatter,
                "The flip requires checked stock from setup {predecessor}. Resolve that setup and verify again."
            ),
            Self::NothingToReplay { .. } => {
                formatter.write_str("none of this setup's toolpaths can run on the machine")
            }
        }
    }
}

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

    /// Copy completed setup results to a new revision with the same plan.
    /// Stop at the first missing result or error so a later result built with
    /// fallback stock cannot outlive an earlier setup that needs to retry.
    pub(crate) fn reuse_completed(&mut self, previous: &Self, planned: &Planned) {
        let previous = previous.setups.lock().expect("previous simulations");
        let setups = self.setups.get_mut().expect("new simulations");
        for setup in planned.plan["setups"].as_array().into_iter().flatten() {
            let Some(id) = setup["id"].as_str() else {
                break;
            };
            let Some(cell) = previous
                .get(id)
                .filter(|cell| matches!(cell.get(), Some(Ok(_))))
            else {
                break;
            };
            setups.insert(id.into(), Arc::clone(cell));
        }
    }

    /// The replay of a setup, if it has finished without error.
    pub(crate) fn completed(&self, setup_id: &str) -> Option<Arc<SetupSimulation>> {
        let setups = self.setups.lock().ok()?;
        match setups.get(setup_id)?.get()? {
            Ok(simulation) => Some(Arc::clone(simulation)),
            Err(_) => None,
        }
    }

    pub(crate) fn get(
        &self,
        rev: u64,
        setup_id: &str,
        part: &Part,
        planned: &Planned,
    ) -> SetupResult {
        if !self.is_current() {
            return Err(SimulationError::Unavailable(
                "Simulation revision was superseded".into(),
            ));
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
                let setup = geometry::display_setup(planned, Some(setup_id))?;
                let required_predecessor = setup["automatic_flip"]["predecessor"].as_str();
                let previous_id = planned.plan["setups"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take_while(|setup| setup["id"] != setup_id)
                    .last()
                    .and_then(|setup| setup["id"].as_str());
                let previous = previous_id.and_then(|id| {
                    // Stock removed during a collision preview cannot establish
                    // the incoming material for a subsequent setup.
                    if crate::program::has_collision(planned, id) {
                        return None;
                    }
                    if let Some(required) = required_predecessor {
                        if id != required
                            || planned.operation_outcomes.iter().any(|outcome| {
                                outcome["setup"] == id
                                    && matches!(
                                        outcome["status"].as_str(),
                                        Some(
                                            "refused"
                                                | "unavailable"
                                                | "uncertain"
                                                | "pending"
                                                | "noTool"
                                        )
                                    )
                            })
                        {
                            return None;
                        }
                    }
                    let result = self.get(rev, id, part, planned).ok()?;
                    let this = geometry::display_frame(planned, Some(setup_id)).ok()?;
                    let other = geometry::display_frame(planned, Some(id)).ok()?;
                    (!result.issues.iter().any(|issue| {
                        issue["severity"] == "error"
                            && (required_predecessor.is_some() || issue["kind"] == "limit")
                    }))
                    .then(|| (result, this.transform_into(other)))
                });
                let transfer = previous
                    .as_ref()
                    .and_then(|(result, transform)| StockTransfer::new(&result.stock, *transform));
                if !self.is_current() {
                    return Err(SimulationError::Unavailable(
                        "Simulation revision was superseded".into(),
                    ));
                }
                if let Some(predecessor) = required_predecessor
                    && transfer.is_none()
                {
                    return Err(SimulationError::MissingPredecessorStock {
                        predecessor: predecessor.to_owned(),
                    });
                }
                let result =
                    SetupSimulation::build(setup_id, part, planned, transfer, rev, self.canceled());
                log_timing(rev, &format!("{setup_id} canonical simulation"), started);
                Ok(Arc::new(result?))
            })
            .clone()
    }
}

pub(crate) struct SetupSimulation {
    pub(crate) stock: Simulation,
    pub(crate) tolerance: f64,
    pub(crate) issues: Vec<Value>,
    pub(crate) flip_stock: Option<flip_stock::Coverage>,
    /// [output::program_identity] of the replayed NC; `None` when the setup
    /// could not be posted and its planned motion was replayed instead.
    pub(crate) program: Option<String>,
    /// The replayed program's lowering, which an export with the same post
    /// options reuses.
    pub(crate) lowering: Option<output::Lowering>,
    pub(crate) transferred: bool,
    motion: MotionProgram,
    machine: Box<dyn Kinematics>,
    tools: Vec<Tool>,
    ops: Vec<Operation>,
    volume: Mutex<VecDeque<(usize, Bytes)>>,
}

struct Operation {
    id: String,
    color_index: usize,
    t0: f64,
    t1: f64,
    tool: Option<String>,
}

impl SetupSimulation {
    fn build(
        setup_id: &str,
        part: &Part,
        planned: &Planned,
        transfer: Option<StockTransfer<'_>>,
        rev: u64,
        canceled: &AtomicBool,
    ) -> Result<Self, SimulationError> {
        // /mesh with this setup already expresses the part in its A=0 work frame.
        let setup = geometry::display_setup(planned, Some(setup_id))?;
        let Bounds { min, max } = serde_json::from_value(setup["stock"].clone())
            .map_err(|err| format!("Stock bounds for {setup_id}: {err}"))?;
        let mesh_deflection = part.mesh["deflection_mm"].as_f64().unwrap_or(0.);
        if canceled.load(Ordering::Relaxed) {
            return Err("Simulation revision was superseded".into());
        }
        let tolerance = planned.job.finish_tolerance_mm;
        let program = planned
            .programs
            .iter()
            .find(|entry| entry.setup == setup_id && !entry.toolpaths.is_empty())
            .ok_or(NO_TOOLPATHS)?;
        let started = Instant::now();
        let mut issues = Vec::new();
        // Replay the program the post writes, decoded the way the controller
        // reads it. A setup that cannot be lowered or posted still replays
        // what planned motion can be lowered, so it stays viewable; each
        // failure is an error on its own toolpath and blocks export.
        let replay = match output::post_setup_for_replay(part, planned, program, canceled) {
            Ok((posted, lowered)) => Ok((posted, lowered)),
            Err(_) if canceled.load(Ordering::Relaxed) => {
                return Err("Simulation revision was superseded".into());
            }
            Err(failure) => Err(failure),
        };
        log_timing(rev, "simulation posting", started);
        let simulation_mesh = geometry::simulation_mesh(part, planned, setup_id)?;
        // Lowered moves carry part-frame tips, while setup meshes and stock
        // volumes are in the setup work frame. Transform all geometry once.
        let frame = geometry::display_frame(planned, Some(setup_id))?;
        let mut failures = Vec::new();
        let (lowered, mut motion, program_identity, lowering) = match replay {
            Ok((posted, lowering)) => {
                let lowered = Arc::clone(&lowering.setup);
                let machine = lowered
                    .lowering
                    .machine
                    .kinematics(&Setup::default())
                    .map_err(|error| error.to_string())?;
                let lines: Vec<_> = posted
                    .move_lines
                    .iter()
                    .filter_map(|entry| {
                        let lines = entry.lines?;
                        Some(OperationLines {
                            first: lines.first,
                            last: lines.last,
                            op: entry.operation,
                            planned_feed: None,
                        })
                    })
                    .collect();
                let motion = decode_with_tools(
                    &posted.text,
                    &posted.machine_config,
                    machine.as_ref(),
                    &lines,
                    None,
                    &posted.gauge_lengths,
                );
                (
                    lowered,
                    motion,
                    Some(output::program_identity(&posted.text)),
                    Some(lowering),
                )
            }
            Err(failure) => {
                let (lowered, findings) =
                    lower_for_view(part, planned, program, failure, canceled)?;
                failures = findings;
                let lowered = Arc::new(lowered);
                let motion = lowered_motion(&lowered, &frame);
                (lowered, motion, None, None)
            }
        };
        // The replay numbers operations as lowering received them, which
        // leaves out a toolpath that could not be lowered.
        let op_ids: Vec<_> = lowered
            .lowering
            .lowered
            .ops
            .iter()
            .map(|op| op.0.clone())
            .collect();
        let context = Context {
            setup: Some(setup_id),
            ops: &op_ids,
            tolerance,
            mesh_deflection,
            excess: false,
        };
        for mut failure in failures {
            failure.t = time_of(&motion, &op_ids, &failure);
            issues.push(issue(&failure));
        }
        // The problem list carries what blocks the program; the decoder's
        // warnings stay in the replay's own report.
        issues.extend(
            motion_findings(&motion, &context)
                .iter()
                .filter(|finding| finding.severity == Severity::Error)
                .map(issue),
        );
        let machine = lowered
            .lowering
            .machine
            .kinematics(&Setup::default())
            .map_err(|error| error.to_string())?;
        let tools = playback::bind_tools(&mut motion, simulation_tools(&lowered)?)?;
        let ops = operations(program, &op_ids, &motion);
        let transferred = transfer.is_some();
        let removal: Option<RemovalAuthorization> = if program.authorized_removal.is_empty() {
            None
        } else {
            let volumes: Vec<_> = lowered
                .lowering
                .lowered
                .ops
                .iter()
                .map(|op| program.authorized_removal.get(&op.0).cloned())
                .collect();
            Some(RemovalAuthorization::distance(move |op, point| {
                volumes
                    .get(op)
                    .and_then(Option::as_ref)
                    .map_or(f64::INFINITY, |volumes| {
                        volumes.deviation_distance(frame.model(point).into())
                    })
            }))
        };
        // A bar is round in the part frame, so express its axis in the work
        // frame rather than taking the work-frame box around it.
        let stock_shape = match planned.job.stock.bar(part.bbox)? {
            Some(bar) => StockShape::Cylinder {
                start: frame.work(bar.start),
                end: frame.work(bar.end),
                radius: bar.radius,
            },
            None => StockShape::Box { min, max },
        };
        let started = Instant::now();
        let stock = simulate_with_transfer_and_removal_until(
            machine.as_ref(),
            &motion.moves,
            stock_shape,
            &tools,
            Some(&simulation_mesh),
            Settings {
                finish_tolerance: tolerance,
                ..Settings::default()
            },
            transfer,
            removal,
            canceled,
        )?;
        log_timing(rev, "simulation stock replay", started);
        let flip_stock = if setup["automatic_flip"].is_object() {
            Some(flip_stock::review(
                &stock,
                setup,
                part,
                planned,
                canceled,
                &mut issues,
            )?)
        } else {
            None
        };
        finished_faces::review(&stock, setup_id, planned, canceled, &mut issues)?;
        issues.extend(stock_findings(&stock, &context).iter().map(issue));
        if !transferred
            && planned.plan["setups"]
                .get(0)
                .and_then(|first| first["id"].as_str())
                != Some(setup_id)
        {
            issues.push(issue(&Finding {
                setup: Some(setup_id.to_owned()),
                t: Some(0.),
                ..Finding::new(code::STOCK_FROM_BLANK, Class::Inconclusive, Severity::Note)
            }));
        }
        Ok(Self {
            stock,
            tolerance,
            issues,
            flip_stock,
            program: program_identity,
            lowering,
            transferred,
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
        labels: &DiagnosticLabels,
    ) -> Value {
        let volume = self.stock.volume_spec(resolution, self.motion.total);
        let spec = &self.stock.summary;
        let joints = playback::joint_names(self.machine.as_ref());
        let ops: Vec<_> = self
            .ops
            .iter()
            .map(|op| {
                json!({
                    "id":op.id, "name":labels.operation(&op.id).unwrap_or("Machining pass"),
                    "colorIndex":op.color_index, "t0":op.t0, "t1":op.t1, "tool":op.tool,
                })
            })
            .collect();
        json!({
            "rev":rev,"setup":setup,"source":if self.program.is_some() { "posted" } else { "lowered" },"joints":joints.iter().map(|joint| joint.as_str()).collect::<Vec<_>>(),
            "kinematics":playback::kinematics(self.machine.as_ref()),
            "tools":self.tools, "ops":ops,
            "segments":playback::segments(&self.motion.moves, &joints), "total":self.motion.total, "timing":self.motion.timing,
            "volume":{"url":url,"dims":volume.dims,"min":volume.min,"max":volume.max,"timeScale":volume.time_scale},
            "summary":{
                "remainingMm3":spec.remaining_mm3, "leftoverMaxMm":spec.leftover_max_mm,
                "gougeMaxMm":spec.gouge_max_mm, "collisions":spec.collisions,
                "stockTransferred":self.transferred,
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

/// The planned motion in the setup work frame, for a setup the post refused.
fn lowered_motion(lowered: &LoweredSetup, frame: &geometry::Frame) -> MotionProgram {
    let moves = lowered::joint_moves(&lowered.lowering.lowered)
        .into_iter()
        .map(|mut movement| {
            let work = |joints: &mut chipwise_kinematics::Joints| {
                let [x, y, z, ..] = *joints;
                joints[..3].copy_from_slice(&frame.work([x, y, z]));
            };
            work(&mut movement.from);
            work(&mut movement.to);
            movement.kind = match movement.kind {
                MoveKind::Arc {
                    center,
                    normal,
                    sweep,
                } => MoveKind::Arc {
                    center: frame.work(center),
                    normal: frame.direction(normal),
                    sweep,
                },
                MoveKind::Spline(mut curve) => {
                    curve.controls_work = curve.controls_work.map(|point| frame.work(point));
                    MoveKind::Spline(curve)
                }
                kind => kind,
            };
            movement
        })
        .collect();
    MotionProgram {
        moves,
        tools: lowered
            .lowering
            .lowered
            .tools
            .iter()
            .map(|tool| lowered.assignments[&tool.id.0].number)
            .collect(),
        findings: Vec::new(),
        total: lowered.lowering.lowered.total_time_s,
        timing: Timing::Feed,
        max_tip_feed_ratio: 1.0,
        winding_turns: 0.0,
        winding_turns_by_axis: BTreeMap::new(),
    }
}

/// Lower a setup the post refused, so that it can still be viewed.
///
/// `failure` is why posting it failed. Each failure becomes a finding on its
/// own toolpath. A move that hits a machine body or cannot reposition keeps
/// its nominal motion; a toolpath that cannot be lowered at all is left out
/// and the rest of the setup is lowered without it.
fn lower_for_view(
    part: &Part,
    planned: &Planned,
    program: &SetupProgram,
    failure: ChainError,
    canceled: &AtomicBool,
) -> Result<(LoweredSetup, Vec<Finding>), SimulationError> {
    let mut findings = Vec::<Finding>::new();
    let mut program = std::borrow::Cow::Borrowed(program);
    let mut preview = false;
    let mut posting = true;
    let mut failure = Some(failure);
    loop {
        if let Some(error) = failure.take() {
            if canceled.load(Ordering::Relaxed) {
                return Err("Simulation revision was superseded".into());
            }
            let failed = match &error {
                ChainError::Lowering(lowering) => lowering.operation(),
                _ => None,
            };
            // The planner already lists a retained collision where it is;
            // the post's refusal of that setup adds nothing.
            let planned_collision = posting
                && matches!(error, ChainError::Input(_))
                && crate::program::has_collision(planned, &program.setup);
            let mut finding = error.finding();
            finding.setup = Some(program.setup.clone());
            if finding.op.is_none() {
                finding.op = failed
                    .and_then(|index| program.toolpaths.get(index))
                    .map(|path| path.op.0.clone());
            }
            if !planned_collision && !findings.iter().any(|known| known.id() == finding.id()) {
                findings.push(finding);
            }
            match (&error, failed) {
                // Posting failed; lowering on its own may still succeed.
                (ChainError::Post(_) | ChainError::Input(_), _) if posting => {}
                (
                    ChainError::Lowering(
                        LoweringError::MachineCollision { .. }
                        | LoweringError::RepositionBlocked { .. },
                    ),
                    _,
                ) if !preview => preview = true,
                (ChainError::Lowering(_), Some(index)) if index < program.toolpaths.len() => {
                    program.to_mut().toolpaths.remove(index);
                    if program.toolpaths.is_empty() {
                        return Err(SimulationError::NothingToReplay {
                            issues: findings.iter().map(issue).collect(),
                        });
                    }
                }
                _ => return Err(SimulationError::Unavailable(error.to_string())),
            }
        }
        posting = false;
        let lowered = if preview {
            LoweredSetup::build_preview(part, planned, &program, Some(canceled))
        } else {
            LoweredSetup::build(part, planned, &program, Some(canceled))
        };
        match lowered {
            Ok(lowered) => return Ok((lowered, findings)),
            Err(error) => failure = Some(error),
        }
    }
}

/// When the replay reaches the place a finding names in an operation's
/// canonical motion: that move's start, else the start of the operation.
fn time_of(motion: &MotionProgram, replayed: &[String], finding: &Finding) -> Option<f64> {
    let op = replayed
        .iter()
        .position(|id| Some(id) == finding.op.as_ref())?;
    let source = finding.source.map(|span| MoveSource {
        span: span.span,
        index: span.index,
    });
    let mut moves = motion
        .moves
        .iter()
        .filter(|movement| movement.op == Some(op));
    let witness = source.and_then(|source| {
        moves
            .clone()
            .find(|movement| movement.source == Some(source))
    });
    witness.or_else(|| moves.next()).map(|movement| movement.t0)
}

/// A finding as a row of the setup's problem list. Its text and its place
/// in the list derive from the finding's typed fields.
pub(crate) fn issue(finding: &Finding) -> Value {
    let mut issue = json!({
        "kind":chipwise_verify::kind(finding), "severity":finding.severity,
        "code":finding.code, "class":finding.class, "message":finding.text(),
        "line":finding.line, "t":finding.t, "op":finding.op,
    });
    // A place in the part's own frame is shown through the model frame.
    if let Some(at) = finding.at {
        let key = match at.frame {
            Frame::Setup => "xyz",
            Frame::Part => "xyzPart",
        };
        issue[key] = json!(at.xyz);
    }
    if let Some(part) = &finding.machine_part {
        issue["machinePart"] = json!(part);
    }
    // The reporting layer's own words, apart from the line built around them.
    if let Some(reason) = &finding.detail {
        issue["reason"] = json!(reason);
    }
    if let Some(body) = &finding.body {
        issue["contact_body"] = json!(body.kind());
    }
    if let Some(part) = finding.tool_part {
        issue["tool_part"] = json!(part);
    }
    if let Some(volume) = finding.volume_mm3 {
        issue["volumeMm3"] = json!(volume);
    }
    if let Some(source) = finding.source {
        issue["source"] = json!(source);
    }
    if let Some(bounds) = finding.bounds {
        let size: [f64; 3] = std::array::from_fn(|i| bounds.max[i] - bounds.min[i]);
        issue["bounds"] = json!(bounds);
        issue["regionSize"] = json!(size);
        issue["depth"] = json!(finding.observed);
        issue["regionFingerprint"] = json!(finding.fingerprint);
    }
    if finding.class == Class::Inconclusive && finding.code == code::GOUGE_WITHIN_MESH {
        issue["status"] = json!("unresolved");
    }
    issue
}

/// The setup's toolpaths with the time each spans in the replay. `replayed`
/// names the operation behind each replay index; a toolpath the replay left
/// out spans no time.
fn operations(
    program: &SetupProgram,
    replayed: &[String],
    motion: &MotionProgram,
) -> Vec<Operation> {
    let mut spans = HashMap::<&str, (f64, f64, Option<usize>)>::new();
    for movement in &motion.moves {
        if let Some(op) = movement.op.and_then(|op| replayed.get(op)) {
            spans
                .entry(op.as_str())
                .and_modify(|span| {
                    span.1 = movement.t1;
                    span.2 = span.2.or(movement.tool);
                })
                .or_insert((movement.t0, movement.t1, movement.tool));
        }
    }
    program
        .toolpaths
        .iter()
        .enumerate()
        .map(|(color_index, operation)| {
            let (t0, t1, tool) = spans
                .get(operation.op.0.as_str())
                .copied()
                .unwrap_or_default();
            Operation {
                id: operation.op.0.clone(),
                color_index,
                t0,
                t1,
                tool: tool.map(|index| format!("T{}", motion.tools[index])),
            }
        })
        .collect()
}

pub(crate) fn simulation_tools(lowered: &LoweredSetup) -> Result<BTreeMap<u32, Tool>, String> {
    lowered
        .definitions
        .iter()
        .map(|(id, definition)| {
            let number = lowered.assignments[id].number;
            let tool =
                Tool::from_definition(number, definition, lowered.library.holder_for(definition))
                    .ok_or_else(|| format!("Incomplete simulation geometry for T{number}"))?;
            Ok((number, tool))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use chipwise_finding::{At, Body, Bounds, Frame, ToolPart};

    use super::*;

    #[test]
    fn a_finding_becomes_a_problem_row_from_its_typed_fields() {
        let gouge = Finding {
            setup: Some("top".into()),
            op: Some("op-3".into()),
            at: Some(At {
                frame: Frame::Setup,
                xyz: [1., 2., 3.],
            }),
            bounds: Some(Bounds {
                min: [0., 1., 2.],
                max: [2., 4., 3.],
            }),
            line: Some(40),
            t: Some(7.5),
            observed: Some(0.2),
            limit: Some(0.05),
            tool_part: Some(ToolPart::Cutter),
            body: Some(Body::Part),
            fingerprint: Some("cells".into()),
            ..Finding::new(code::GOUGE, Class::Gouge, Severity::Error)
        };
        let row = issue(&gouge);
        assert_eq!(
            row,
            json!({
                "kind":"gouge", "severity":"error", "code":"replay.gouge", "class":"gouge",
                "message":"Cutter removes material inside the part",
                "line":40, "t":7.5, "xyz":[1., 2., 3.], "op":"op-3",
                "contact_body":"part", "tool_part":"cutter",
                "bounds":{"min":[0., 1., 2.], "max":[2., 4., 3.]},
                "regionSize":[2., 3., 1.], "depth":0.2, "regionFingerprint":"cells",
            })
        );

        let within_mesh = Finding {
            severity: Severity::Warning,
            class: Class::Inconclusive,
            code: code::GOUGE_WITHIN_MESH,
            ..gouge
        };
        let row = issue(&within_mesh);
        assert_eq!(row["kind"], "gouge");
        assert_eq!(row["severity"], "warning");
        assert_eq!(row["status"], "unresolved");

        let holder = Finding {
            tool_part: Some(ToolPart::Holder),
            body: Some(Body::Stock),
            ..Finding::new(code::TOOL_CONTACT, Class::Collision, Severity::Error)
        };
        let row = issue(&holder);
        assert_eq!(row["kind"], "collision");
        assert_eq!(row["message"], "Holder contacts remaining stock");
        assert_eq!(row["contact_body"], "stock");
        assert!(row.get("bounds").is_none());
    }
}
