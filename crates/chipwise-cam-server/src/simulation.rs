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
pub(crate) use chipwise::replay::simulation_tools;
use chipwise::replay::{Replay, ReplayError, ReplayInput};
use chipwise_cam::{NO_TOOLPATHS, Part, Planned, SetupProgram};
use chipwise_dexel::{stock::StockTransfer, tool::Tool};
use chipwise_finding::{Body, Class, Finding, Frame, code};
use chipwise_kinematics::Kinematics;
use chipwise_sim::{motion::MotionProgram, playback, verdict::Simulation};
use serde_json::{Value, json};

use crate::{geometry, output, presentation::DiagnosticLabels, sessions::log_timing};

mod finished_faces;

pub(crate) const DEFAULT_RESOLUTION: usize = 192;

type SetupResult = Result<Arc<SetupSimulation>, SimulationError>;
type SetupCell = Arc<OnceLock<SetupResult>>;

#[derive(Clone, Debug)]
pub(crate) enum SimulationError {
    Unavailable(String),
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

impl From<ReplayError> for SimulationError {
    fn from(error: ReplayError) -> Self {
        match error {
            ReplayError::Unavailable(message) => Self::Unavailable(message),
            ReplayError::NothingToReplay { findings } => Self::NothingToReplay {
                issues: findings.iter().map(issue).collect(),
            },
        }
    }
}

impl std::fmt::Display for SimulationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(message) => formatter.write_str(message),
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
                    let result = self.get(rev, id, part, planned).ok()?;
                    let this = geometry::display_frame(planned, Some(setup_id)).ok()?;
                    let other = geometry::display_frame(planned, Some(id)).ok()?;
                    (!result
                        .issues
                        .iter()
                        .any(|issue| issue["severity"] == "error" && issue["kind"] == "limit"))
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
    /// [output::program_identity] of the replayed NC; `None` when the setup
    /// could not be posted and its planned motion was replayed instead.
    pub(crate) program: Option<String>,
    /// The replayed program's lowering, which an export with the same post
    /// options reuses.
    pub(crate) lowering: Option<output::Lowering>,
    pub(crate) transferred: bool,
    /// Jerk-limited seconds as the post's controller blends the program,
    /// beside the playback clock's exact-stop timing: the total and each
    /// operation's motion. Only a posted replay has the certified blends.
    machine_total: Option<f64>,
    machine_ops: BTreeMap<String, f64>,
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
        let setup = geometry::display_setup(planned, Some(setup_id))?;
        let program = planned
            .programs
            .iter()
            .find(|entry| entry.setup == setup_id && !entry.toolpaths.is_empty())
            .ok_or(NO_TOOLPATHS)?;
        let labels = DiagnosticLabels::new(None, Some(planned));
        let Replay {
            stock,
            tolerance,
            program_findings,
            stock_findings,
            blank_note,
            program: program_identity,
            lowering,
            transferred,
            machine_total,
            machine_ops,
            motion,
            machine,
            tools,
            ops: op_ids,
        } = Replay::build(ReplayInput {
            setup: setup_id,
            part,
            planned,
            operation_names: &output::operation_names(&labels, program),
            transfer,
            canceled,
            timing: &|stage, started| log_timing(rev, stage, started),
        })?;
        // Rows keep the order the replay finds them in: the program's own
        // findings, the finished-face review, then the stock's.
        let mut issues: Vec<_> = program_findings.iter().map(issue).collect();
        let ops = operations(program, &op_ids, &motion);
        finished_faces::review(&stock, setup_id, planned, canceled, &mut issues)?;
        issues.extend(stock_findings.iter().map(issue));
        issues.extend(blank_note.as_ref().map(issue));
        Ok(Self {
            stock,
            tolerance,
            issues,
            program: program_identity,
            lowering,
            machine_total,
            machine_ops,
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
                    "machineTime":self.machine_ops.get(&op.id),
                })
            })
            .collect();
        json!({
            "rev":rev,"setup":setup,"source":if self.program.is_some() { "posted" } else { "lowered" },"joints":joints.iter().map(|joint| joint.as_str()).collect::<Vec<_>>(),
            "kinematics":playback::kinematics(self.machine.as_ref()),
            "tools":self.tools, "ops":ops,
            "segments":playback::segments(&self.motion.moves, &joints), "total":self.motion.total, "machineTotal":self.machine_total, "timing":self.motion.timing,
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
        if let Body::Fixture(name) | Body::Machine(name) = body {
            issue["with"] = json!(name);
        }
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
    if let Some(depth) = finding.observed {
        issue["depth"] = json!(depth);
    }
    if let Some(bounds) = finding.bounds {
        let size: [f64; 3] = std::array::from_fn(|i| bounds.max[i] - bounds.min[i]);
        issue["bounds"] = json!(bounds);
        issue["regionSize"] = json!(size);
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

#[cfg(test)]
mod tests {
    use chipwise::replay::clearance_findings;
    use chipwise_finding::{At, Body, Bounds, Frame, Severity, ToolPart};
    use chipwise_sim::motion::{MoveKind, Timing};
    use chipwise_verify::{Context, clearance};

    use super::*;

    /// From #116: the product replay checks the posted program against the
    /// setup's fixtures. The Bracket's own program stays clear of its vise,
    /// and a move driven into the vise is found, located and attributed.
    #[test]
    fn the_replay_checks_the_decoded_program_against_the_fixtures() {
        use chipwise_cam::{Planner, analyse_step};
        use chipwise_sim::motion::JointMove;

        use crate::draft::Draft;

        let bracket = include_bytes!("../../../cam/samples/bracket.step");
        let part = analyse_step(bracket).unwrap();
        let draft = Draft::new("bracket.step", "");
        let planned = Planner::default()
            .plan_preview(&part, draft.prepare(&part).unwrap())
            .unwrap();
        let program = &planned.programs[0];
        let setup = program.setup.as_str();
        let simulation = Simulations::default()
            .get(1, setup, &part, &planned)
            .unwrap();
        let clearance: Vec<_> = simulation
            .issues
            .iter()
            .filter(|issue| {
                issue["code"].as_str().is_some_and(|code| {
                    code.starts_with("replay.fixture") || code.starts_with("replay.machine")
                })
            })
            .collect();
        assert!(clearance.is_empty(), "{clearance:#?}");

        let lowered = &simulation.lowering.as_ref().expect("posted").setup;
        let fixture = lowered
            .fixtures
            .first()
            .expect("the Bracket sits in a vise");
        let frame = geometry::display_frame(&planned, Some(setup)).unwrap();
        let bounds = fixture.mesh.bounds();
        let inside = frame.work(((bounds.min + bounds.max) * 0.5).to_array());
        let above = [inside[0], inside[1], inside[2] + 200.];
        let joints = |[x, y, z]: [f64; 3]| [x, y, z, 0., 0., 0.];
        // Plunge the first toolpath's tool into the middle of the fixture.
        let mut plunge = JointMove::new(MoveKind::Linear, joints(above), joints(inside), 5., 9.);
        plunge.tool = Some(0);
        plunge.op = Some(0);
        plunge.line = 17;
        let first = &program.toolpaths[0];
        let motion = MotionProgram {
            moves: vec![plunge],
            tools: vec![lowered.assignments[&first.tool.0].number],
            findings: Vec::new(),
            total: 9.,
            timing: Timing::Feed,
            max_tip_feed_ratio: 1.,
            winding_turns: 0.,
            winding_turns_by_axis: BTreeMap::new(),
        };
        let ops = vec![first.op.0.clone()];
        let context = Context {
            setup: Some(setup),
            ops: &ops,
            tolerance: simulation.tolerance,
            mesh_deflection: 0.,
            excess: false,
        };
        let findings = clearance_findings(
            &part,
            &planned,
            lowered,
            simulation.machine.as_ref(),
            &motion,
            &frame,
            &context,
            &AtomicBool::new(false),
        )
        .unwrap();
        let hit = findings
            .iter()
            .find(|finding| finding.code == clearance::FIXTURE_CONTACT)
            .unwrap_or_else(|| panic!("the plunge meets the fixture: {findings:#?}"));
        assert_eq!(hit.body, Some(Body::Fixture(fixture.name.clone())));
        assert_eq!(hit.op.as_deref(), Some(first.op.0.as_str()));
        assert_eq!(hit.line, Some(17));
        assert!(hit.t.is_some_and(|t| (5.0..=9.0).contains(&t)), "{hit:#?}");
        // The witness is on the fixture, in the part's frame.
        let at = hit.at.unwrap();
        assert_eq!(at.frame, Frame::Part);
        let slack = 1e-6;
        assert!(
            (0..3).all(|i| at.xyz[i] >= bounds.min.to_array()[i] - slack
                && at.xyz[i] <= bounds.max.to_array()[i] + slack),
            "{at:?} outside {bounds:?}"
        );
        let row = issue(hit);
        assert_eq!(row["kind"], "collision");
        assert_eq!(row["contact_body"], "fixture");
        assert_eq!(row["with"], fixture.name.as_str());
        assert!(row["xyzPart"].is_array());
    }

    /// From #154: each toolpath answers only to the fixtures in place while
    /// it runs, and a setup's stated clearance from its fixtures is part of
    /// the check, not only touching.
    #[test]
    fn a_fixture_answers_to_its_own_toolpaths_and_the_setup_clearance() {
        use chipwise_cam::{Planner, analyse_step};
        use chipwise_sim::motion::JointMove;

        use crate::{draft::Draft, program::LoweredSetup};

        let bracket = include_bytes!("../../../cam/samples/bracket.step");
        let part = analyse_step(bracket).unwrap();
        let draft = Draft::new("bracket.step", "");
        let planned = Planner::default()
            .plan_preview(&part, draft.prepare(&part).unwrap())
            .unwrap();
        let program = &planned.programs[0];
        let setup = program.setup.as_str();
        let simulation = Simulations::default()
            .get(1, setup, &part, &planned)
            .unwrap();
        let frame = geometry::display_frame(&planned, Some(setup)).unwrap();
        let first = &program.toolpaths[0];
        let ops = vec![first.op.0.clone()];
        let context = Context {
            setup: Some(setup),
            ops: &ops,
            tolerance: simulation.tolerance,
            mesh_deflection: 0.,
            excess: false,
        };
        let joints = |[x, y, z]: [f64; 3]| [x, y, z, 0., 0., 0.];
        let fixture_hits = |lowered: &LoweredSetup, to: [f64; 3]| {
            let above = [to[0], to[1], to[2] + 200.];
            let mut plunge = JointMove::new(MoveKind::Linear, joints(above), joints(to), 5., 9.);
            plunge.tool = Some(0);
            plunge.op = Some(0);
            let motion = MotionProgram {
                moves: vec![plunge],
                tools: vec![lowered.assignments[&first.tool.0].number],
                findings: Vec::new(),
                total: 9.,
                timing: Timing::Feed,
                max_tip_feed_ratio: 1.,
                winding_turns: 0.,
                winding_turns_by_axis: BTreeMap::new(),
            };
            clearance_findings(
                &part,
                &planned,
                lowered,
                simulation.machine.as_ref(),
                &motion,
                &frame,
                &context,
                &AtomicBool::new(false),
            )
            .unwrap()
            .into_iter()
            .filter(|finding| finding.code == clearance::FIXTURE_CONTACT)
            .count()
        };
        let mut lowered = LoweredSetup::build(&part, &planned, program, None).unwrap();
        let bounds = lowered.fixtures[0].mesh.bounds();
        let middle = (bounds.min + bounds.max) * 0.5;
        let inside = frame.work(middle.to_array());
        assert!(
            fixture_hits(&lowered, inside) > 0,
            "the plunge meets the fixture"
        );
        // A fixture in place only for another toolpath is not in this one's way.
        lowered.fixtures[0].operations = Some(vec!["another-toolpath".into()]);
        lowered.fixtures.truncate(1);
        assert_eq!(fixture_hits(&lowered, inside), 0);
        lowered.fixtures[0].operations = None;
        // A tip 1 mm above the fixture touches nothing, but breaks a 2 mm
        // clearance the setup asks for.
        let over = frame.work([
            middle.to_array()[0],
            middle.to_array()[1],
            bounds.max.to_array()[2] + 1.,
        ]);
        assert_eq!(fixture_hits(&lowered, over), 0);
        lowered.fixture_clearance_mm = 2.0;
        assert!(
            fixture_hits(&lowered, over) > 0,
            "the plunge breaks the clearance"
        );
    }

    /// From #138: the replay checks the posted motion against the finished
    /// part with the exact contact sweep, so a gouge does not depend on the
    /// stock's ray spacing. The Bracket's own program has none; a plunge
    /// 0.5 mm into its top face is one.
    #[test]
    fn the_replay_finds_a_gouge_without_the_stock_grid() {
        use chipwise_cam::{Planner, analyse_step};
        use chipwise_sim::motion::JointMove;

        use crate::{draft::Draft, program::LoweredSetup};

        let bracket = include_bytes!("../../../cam/samples/bracket.step");
        let part = analyse_step(bracket).unwrap();
        let draft = Draft::new("bracket.step", "");
        let planned = Planner::default()
            .plan_preview(&part, draft.prepare(&part).unwrap())
            .unwrap();
        let program = &planned.programs[0];
        let setup = program.setup.as_str();
        let simulation = Simulations::default()
            .get(1, setup, &part, &planned)
            .unwrap();
        let gouges: Vec<_> = simulation
            .issues
            .iter()
            .filter(|issue| {
                issue["code"] == "replay.gouge" || issue["code"] == "replay.gouge_unresolved"
            })
            .collect();
        assert!(gouges.is_empty(), "{gouges:#?}");

        let frame = geometry::display_frame(&planned, Some(setup)).unwrap();
        let lowered = LoweredSetup::build(&part, &planned, program, None).unwrap();
        let first = &program.toolpaths[0];
        let ops = vec![first.op.0.clone()];
        let context = Context {
            setup: Some(setup),
            ops: &ops,
            tolerance: simulation.tolerance,
            mesh_deflection: 0.,
            excess: false,
        };
        let (min, max) = (part.bbox.min, part.bbox.max);
        let top = frame.work([(min[0] + max[0]) / 2., (min[1] + max[1]) / 2., max[2]]);
        let into = [top[0], top[1], top[2] - 0.5];
        let joints = |[x, y, z]: [f64; 3]| [x, y, z, 0., 0., 0.];
        let mut plunge = JointMove::new(
            MoveKind::Linear,
            joints([into[0], into[1], into[2] + 50.]),
            joints(into),
            5.,
            9.,
        );
        plunge.tool = Some(0);
        plunge.op = Some(0);
        let motion = MotionProgram {
            moves: vec![plunge],
            tools: vec![lowered.assignments[&first.tool.0].number],
            findings: Vec::new(),
            total: 9.,
            timing: Timing::Feed,
            max_tip_feed_ratio: 1.,
            winding_turns: 0.,
            winding_turns_by_axis: BTreeMap::new(),
        };
        let findings = clearance_findings(
            &part,
            &planned,
            &lowered,
            simulation.machine.as_ref(),
            &motion,
            &frame,
            &context,
            &AtomicBool::new(false),
        )
        .unwrap();
        let gouge = findings
            .iter()
            .find(|finding| finding.code == chipwise_finding::code::GOUGE)
            .unwrap_or_else(|| panic!("the plunge gouges the top face: {findings:#?}"));
        assert!(
            gouge.observed.is_some_and(|depth| depth > 0.4),
            "{gouge:#?}"
        );
        assert_eq!(gouge.op.as_deref(), Some(first.op.0.as_str()));
    }

    /// From #146: a drill's rapid retract runs up the hole it has just
    /// drilled, with the cutter and the wall on the same cylinder. That is
    /// not contact, and the four-hole plate's default job must not be
    /// blocked by it.
    #[test]
    fn a_drill_retracting_up_its_own_hole_is_not_contact() {
        use chipwise_cam::{Planner, analyse_step};

        use crate::draft::Draft;

        let plate = include_bytes!("../../../cam/fixtures/coupons/holes.step");
        let part = analyse_step(plate).unwrap();
        let draft = Draft::new("holes.step", "");
        let planned = Planner::default()
            .plan_preview(&part, draft.prepare(&part).unwrap())
            .unwrap();
        let mut replayed = 0;
        for program in planned.programs.iter().filter(|p| !p.toolpaths.is_empty()) {
            let simulation = Simulations::default()
                .get(1, &program.setup, &part, &planned)
                .unwrap();
            assert!(simulation.program.is_some(), "{} posts", program.setup);
            let contacts: Vec<_> = simulation
                .stock
                .collisions
                .iter()
                .map(|collision| json!(collision))
                .collect();
            assert!(contacts.is_empty(), "{}: {contacts:#?}", program.setup);
            let blocking: Vec<_> = simulation
                .issues
                .iter()
                .filter(|issue| issue["class"] == "collision")
                .collect();
            assert!(blocking.is_empty(), "{}: {blocking:#?}", program.setup);
            replayed += 1;
        }
        assert!(replayed > 0);
    }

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
