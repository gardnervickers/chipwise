//! Lowered canonical replay and revision-local playback artifacts.
//!
//! Replay uses the generic XYZ profile and setup work frame. Physical NC line
//! attribution and fixture sweeps are deferred. The TCP post separately checks
//! its output with the independent controller decoder.

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use axum::body::Bytes;
use chipwise_cam::{Bounds, NO_TOOLPATHS, Part, Planned, SetupProgram};
use chipwise_geom::{Point3, RemovalCylinder, Unit3};
use chipwise_kinematics::{Kinematics, Setup};
use chipwise_sim::{
    lowered,
    motion::{MotionProgram, MoveKind, Timing},
    playback,
    stock::{
        RegionKind, Settings, Simulation, StockShape, StockTransfer, simulate_with_transfer_until,
    },
    tool::{Component, Tool},
};
use serde::Serialize;
use serde_json::{Value, json};

use crate::{
    draft::Draft, geometry, presentation::DiagnosticLabels, program::LoweredSetup,
    sessions::log_timing,
};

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
                    let result = self.get(rev, id, part, planned, draft).ok()?;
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
                    transfer,
                    rev,
                    self.canceled(),
                );
                log_timing(rev, &format!("{setup_id} canonical simulation"), started);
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
    fn build(
        setup_id: &str,
        part: &Part,
        planned: &Planned,
        draft: &Draft,
        transfer: Option<StockTransfer<'_>>,
        rev: u64,
        canceled: &AtomicBool,
    ) -> Result<Self, String> {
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
        let lowered = LoweredSetup::build(part, planned, program, Some(canceled))?;
        log_timing(rev, "simulation lowering", started);
        let part = geometry::simulation_mesh(part, planned, setup_id)?;
        // Lowered moves carry part-frame tips, while setup meshes and stock
        // volumes are in the setup work frame. Transform all geometry once.
        let frame = geometry::display_frame(planned, Some(setup_id))?;
        let part = part.with_permitted_removal(
            program
                .toolpaths
                .iter()
                .enumerate()
                .filter_map(|(index, path)| {
                    let cylinders = program.permitted_removal.get(&path.op.0)?;
                    Some(
                        cylinders
                            .iter()
                            .map(|cylinder| {
                                let axis = Unit3::new(Point3::from_array(
                                    frame.direction(cylinder.axis_out().get().to_array()),
                                ))?;
                                RemovalCylinder::new(
                                    Point3::from_array(frame.work(cylinder.mouth().to_array())),
                                    axis,
                                    cylinder.depth_mm(),
                                    cylinder.radius_mm(),
                                )
                            })
                            .collect::<Option<Vec<_>>>()
                            .map(|cylinders| (index, cylinders)),
                    )
                })
                .collect::<Option<BTreeMap<_, _>>>()
                .ok_or("Invalid removal cylinder in the setup frame")?,
        );
        let machine = lowered
            .lowering
            .machine
            .kinematics(&Setup::default())
            .map_err(|error| error.to_string())?;
        let moves = lowered::joint_moves(&lowered.lowering.lowered)
            .into_iter()
            .map(|mut movement| {
                let work = |joints: &mut chipwise_kinematics::Joints| {
                    let [x, y, z, ..] = *joints;
                    joints[..3].copy_from_slice(&frame.work([x, y, z]));
                };
                work(&mut movement.from);
                work(&mut movement.to);
                if let MoveKind::Arc {
                    center,
                    normal,
                    sweep,
                } = movement.kind
                {
                    movement.kind = MoveKind::Arc {
                        center: frame.work(center),
                        normal: frame.direction(normal),
                        sweep,
                    };
                }
                movement
            })
            .collect();
        let mut motion = MotionProgram {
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
        };
        let tools = playback::bind_tools(&mut motion, simulation_tools(&lowered)?)?;
        let ops = operations(program, &motion, draft, planned);
        let mut issues = Vec::new();
        let transferred = transfer.is_some();
        let started = Instant::now();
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
        log_timing(rev, "simulation stock replay", started);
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
                "line":null, "t":collision.t,
                "xyz":collision.location, "op":operation_id(&ops, collision.op),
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
            let mut issue = json!({
                "kind":"gouge",
                "severity":if unresolved { "warning" } else { "error" },
                "message":if unresolved { "Apparent gouge is within the STEP mesh deflection" }
                    else { "Cutter removes material inside the part" },
                "status":unresolved.then_some("unresolved"),
                "contact_body":"part", "tool_part":"cutter",
                "t":region.t, "line":null,
                "op":operation_id(&ops, region.op),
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
    ) -> Value {
        let volume = self.stock.volume_spec(resolution, self.motion.total);
        let spec = &self.stock.summary;
        let joints = playback::joint_names(self.machine.as_ref());
        json!({
            "rev":rev,"setup":setup,"source":"lowered","joints":joints.iter().map(|joint| joint.as_str()).collect::<Vec<_>>(),
            "kinematics":playback::kinematics(self.machine.as_ref()),
            "tools":self.tools, "ops":self.ops,
            "segments":playback::segments(&self.motion.moves, &joints), "total":self.motion.total, "timing":self.motion.timing,
            "volume":{"url":url,"dims":volume.dims,"min":volume.min,"max":volume.max,"timeScale":volume.time_scale},
            "summary":{
                "remainingMm3":spec.remaining_mm3, "leftoverMaxMm":spec.leftover_max_mm,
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

fn operation_id(ops: &[Operation], index: Option<usize>) -> Option<&str> {
    Some(ops.get(index?)?.id.as_str())
}

fn operations(
    program: &SetupProgram,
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
        .toolpaths
        .iter()
        .enumerate()
        .map(|(color_index, operation)| {
            let (t0, t1, tool) = spans.get(&color_index).copied().unwrap_or_default();
            Operation {
                id: operation.op.0.clone(),
                name: labels
                    .operation(&operation.op.0)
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

fn simulation_tools(lowered: &LoweredSetup) -> Result<BTreeMap<u32, Tool>, String> {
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
