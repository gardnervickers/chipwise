//! Playback of each setup's toolpaths, and replay of its posted program.
//!
//! [SetupPlayback] is what the simulation view plays: the toolpaths as they
//! were emitted, through their stock. It needs no posting and no checks, so
//! it is served as soon as the toolpaths exist.
//!
//! [SetupSimulation] is the verification replay. Each setup is posted with
//! the default export options and its NC decoded as the controller reads
//! it, in the zero-angle setup work frame. Export releases only a program
//! whose identity matches the replayed one. A setup the post refuses
//! replays its lowered motion and reports the refusal. Its findings are
//! shown on the playback once they exist.

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use axum::body::Bytes;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chipwise::replay::{
    Handover, Playback, PlaybackHandover, PlaybackInput, Previous, PreviousPlayback, Replay,
    ReplayError, ReplayInput, ReplayMemo, previous_program,
};
use chipwise_cam::{NO_TOOLPATHS, Part, Planned, SetupProgram};
use chipwise_dexel::stock::SweptStock;
use chipwise_finding::{Body, Class, Finding, Frame, code};
use chipwise_sim::{motion::MotionProgram, playback};
use serde_json::{Value, json};

use crate::{geometry, output, presentation::DiagnosticLabels, sessions::log_timing};

pub(crate) mod loads;
mod threads;

type SetupResult = Result<Arc<SetupSimulation>, SimulationError>;
type SetupCell = Arc<OnceLock<SetupResult>>;
type PlaybackResult = Result<Arc<SetupPlayback>, SimulationError>;
type PlaybackCell = Arc<OnceLock<PlaybackResult>>;

/// Why a setup has no replay or playback: [ReplayError] with the rows of a
/// setup none of whose toolpaths could be lowered.
#[derive(Clone, Debug)]
pub(crate) enum SimulationError {
    /// The revision was superseded. Nothing of it is shown.
    Canceled,
    Failed(Box<Finding>),
    /// None of the setup's toolpaths could be lowered. Each has its own
    /// located problem row.
    NothingToReplay {
        issues: Vec<Value>,
    },
}

impl From<String> for SimulationError {
    fn from(message: String) -> Self {
        Self::Failed(Box::new(chipwise::replay::unavailable(message)))
    }
}

impl From<&str> for SimulationError {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

impl From<ReplayError> for SimulationError {
    fn from(error: ReplayError) -> Self {
        match error {
            ReplayError::Canceled => Self::Canceled,
            ReplayError::Failed(finding) => Self::Failed(finding),
            ReplayError::NothingToReplay { findings } => Self::NothingToReplay {
                issues: findings.iter().map(issue).collect(),
            },
        }
    }
}

impl std::fmt::Display for SimulationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Canceled => formatter.write_str(chipwise::replay::SUPERSEDED),
            Self::Failed(finding) => formatter.write_str(&finding.text()),
            Self::NothingToReplay { .. } => {
                formatter.write_str("none of this setup's toolpaths can run on the machine")
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Simulations {
    setups: Mutex<HashMap<String, SetupCell>>,
    keys: OnceLock<chipwise::release::ReplayKeys>,
    playbacks: Mutex<HashMap<String, PlaybackCell>>,
    canceled: Arc<AtomicBool>,
    /// What replays have worked out before, in any job or revision.
    memo: Arc<ReplayMemo>,
}

impl Simulations {
    pub(crate) fn new(canceled: Arc<AtomicBool>, memo: Arc<ReplayMemo>) -> Self {
        Self {
            setups: Mutex::default(),
            keys: OnceLock::new(),
            playbacks: Mutex::default(),
            canceled,
            memo,
        }
    }

    pub(crate) fn canceled(&self) -> &AtomicBool {
        &self.canceled
    }

    pub(crate) fn belongs_to(&self, canceled: &Arc<AtomicBool>) -> bool {
        Arc::ptr_eq(&self.canceled, canceled)
    }

    pub(crate) fn is_current(&self) -> bool {
        !self.canceled.load(Ordering::Relaxed)
    }

    /// Copy completed setup results to a new revision with the same plan.
    /// Stop at the first missing result or error so a later result built with
    /// fallback stock cannot outlive an earlier setup that needs to retry.
    pub(crate) fn reuse_completed(&mut self, previous: &Self, planned: &Planned) {
        let replays = previous.setups.lock().expect("previous simulations");
        let setups = self.setups.get_mut().expect("new simulations");
        for setup in planned.plan["setups"].as_array().into_iter().flatten() {
            let Some(id) = setup["id"].as_str() else {
                break;
            };
            let Some(cell) = replays
                .get(id)
                .filter(|cell| matches!(cell.get(), Some(Ok(_))))
            else {
                break;
            };
            setups.insert(id.into(), Arc::clone(cell));
        }
        // Playbacks chain the same way and are reused on their own: one may
        // be ready long before the replay of its setup.
        let previous = previous.playbacks.lock().expect("previous playbacks");
        let playbacks = self.playbacks.get_mut().expect("new playbacks");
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
            playbacks.insert(id.into(), Arc::clone(cell));
        }
    }

    /// The playback of a setup's toolpaths: made once, from the blank or
    /// from the stock the playback of the setup before it left.
    pub(crate) fn playback(
        &self,
        rev: u64,
        setup_id: &str,
        part: &Part,
        planned: &Planned,
    ) -> PlaybackResult {
        if !self.is_current() {
            return Err(SimulationError::Canceled);
        }
        let entry = self
            .playbacks
            .lock()
            .map_err(|err| err.to_string())?
            .entry(setup_id.into())
            .or_default()
            .clone();
        entry
            .get_or_init(|| {
                let started = Instant::now();
                let previous_id =
                    previous_program(planned, setup_id).map(|program| program.setup.as_str());
                // Played beside this setup's own lowering.
                let previous = || -> Option<PlaybackHandover> {
                    let id = previous_id?;
                    // Stock removed during a collision preview cannot establish
                    // the incoming material for a subsequent setup.
                    if crate::program::has_collision(planned, id) {
                        return None;
                    }
                    let result = self.playback(rev, id, part, planned).ok()?;
                    let this = geometry::display_frame(planned, Some(setup_id)).ok()?;
                    let other = geometry::display_frame(planned, Some(id)).ok()?;
                    Some((Arc::clone(&result.native), this.transform_into(other)))
                };
                let result = SetupPlayback::build(
                    setup_id,
                    part,
                    planned,
                    Some(&previous),
                    rev,
                    self.canceled(),
                    &self.memo,
                );
                log_timing(rev, &format!("{setup_id} playback"), started);
                Ok(Arc::new(result?))
            })
            .clone()
    }

    pub(crate) fn completed_playback(&self, setup_id: &str) -> Option<Arc<SetupPlayback>> {
        let playbacks = self.playbacks.lock().ok()?;
        playbacks.get(setup_id)?.get()?.as_ref().ok().cloned()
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
            return Err(SimulationError::Canceled);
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
                let previous_id =
                    previous_program(planned, setup_id).map(|program| program.setup.as_str());
                // Replayed beside this setup's own posting and decoding.
                let previous = || -> Option<Handover> {
                    let id = previous_id?;
                    // Stock removed during a collision preview cannot establish
                    // the incoming material for a subsequent setup.
                    if crate::program::has_collision(planned, id) {
                        return None;
                    }
                    let result = self.get(rev, id, part, planned).ok()?;
                    let this = geometry::display_frame(planned, Some(setup_id)).ok()?;
                    let other = geometry::display_frame(planned, Some(id)).ok()?;
                    result.can_transfer_stock().then(|| Handover {
                        coverage: result.stock_coverage.clone(),
                        stock: (result as _, this.transform_into(other)),
                    })
                };
                let before = (self.memo.blends.counts(), self.memo.gouges.counts());
                let result = SetupSimulation::build(
                    setup_id,
                    part,
                    planned,
                    Some(&previous),
                    rev,
                    &self.memo,
                    self.canceled(),
                );
                if std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() {
                    let (blends, gouges) = (self.memo.blends.counts(), self.memo.gouges.counts());
                    let taken = |now: (usize, usize), then: (usize, usize)| {
                        let reused = now.0 - then.0;
                        (reused, reused + now.1 - then.1)
                    };
                    let (blends, operations) = taken(blends, before.0);
                    let (gouges, chords) = taken(gouges, before.1);
                    eprintln!(
                        "chipwise-cam server timing: revision {rev} {setup_id} took from earlier replays the blending of {blends} of {operations} operations and the part sweep of {gouges} of {chords} chords"
                    );
                }
                log_timing(rev, &format!("{setup_id} canonical simulation"), started);
                let mut simulation = result?;
                // Bind the key to the same immutable plan as the completed replay.
                // Reformatting or carrying this result forward must never re-key it.
                let keys = self.keys.get_or_init(|| output::replay_keys(part, planned));
                let prior = previous_id.and_then(|id| self.completed(id));
                simulation.key = keys.identity(
                    setup_id,
                    &simulation.evidence,
                    prior.as_ref().and_then(|s| s.key.as_deref()),
                );
                Ok(Arc::new(simulation))
            })
            .clone()
    }
}

pub(crate) struct SetupSimulation {
    pub(crate) native: Replay,
    pub(crate) issues: Vec<Value>,
    pub(crate) evidence: chipwise::release::ReplayEvidence,
    pub(crate) key: Option<String>,
    /// When each toolpath runs on the replay's own clock.
    ops: Vec<Operation>,
}

impl std::ops::Deref for SetupSimulation {
    type Target = Replay;

    fn deref(&self) -> &Replay {
        &self.native
    }
}

#[derive(Clone)]
pub(crate) struct Operation {
    pub(crate) id: String,
    color_index: usize,
    pub(crate) t0: f64,
    pub(crate) t1: f64,
    tool: Option<String>,
    sources: HashMap<chipwise_finding::Span, (f64, f64)>,
}

/// What the verification replay adds to a playback once it has finished:
/// this setup's problems, timed on the playback's clock, and the machine's
/// own estimate of how long each toolpath takes.
pub(crate) struct Checked<'a> {
    pub(crate) problems: &'a [Value],
    pub(crate) replay: Option<&'a SetupSimulation>,
}

/// One setup's toolpaths as the simulation view plays them.
pub(crate) struct SetupPlayback {
    // Keep the complete input to inspection together, including the
    // original blank and the clock and tools bound to these moves.
    pub(crate) native: Arc<Playback>,
    ops: Vec<Operation>,
    timing_partial: bool,
    cut_volumes: OnceLock<BTreeMap<usize, f64>>,
    volume: Mutex<VecDeque<(usize, Bytes)>>,
}

impl AsRef<SweptStock> for SetupSimulation {
    fn as_ref(&self) -> &SweptStock {
        self.stock.as_ref()
    }
}

impl AsRef<SweptStock> for SetupPlayback {
    fn as_ref(&self) -> &SweptStock {
        self.native.stock.as_ref()
    }
}

impl SetupSimulation {
    fn build(
        setup_id: &str,
        part: &Part,
        planned: &Planned,
        previous: Previous<'_>,
        rev: u64,
        memo: &ReplayMemo,
        canceled: &AtomicBool,
    ) -> Result<Self, SimulationError> {
        let program = planned
            .programs
            .iter()
            .find(|entry| entry.setup == setup_id && !entry.toolpaths.is_empty())
            .ok_or(NO_TOOLPATHS)?;
        let labels = DiagnosticLabels::new(None, Some(planned));
        let replay = Replay::build(ReplayInput {
            setup: setup_id,
            part,
            planned,
            operation_names: &output::operation_names(&labels, program),
            previous,
            memo: Some(memo),
            canceled,
            timing: &|stage, started| log_timing(rev, stage, started),
        })?;
        let evidence = chipwise::release::ReplayEvidence::from_replay(&replay);
        // Rows keep the order the replay finds them in: the program's own
        // findings, the faces left with stock, then the stock's other findings.
        // Removal grants describe scope in the release evidence. They
        // require no corrective action or review in the Issues list.
        let mut issues: Vec<_> = replay
            .program_findings
            .iter()
            .filter(|f| f.code != code::AUTHORIZED_REMOVAL)
            .map(issue)
            .collect();
        let mut ops = operations(program, &replay.ops, &replay.motion);
        // Stock left on the part's faces is not reported (Gardner,
        // 2026-12-10): the stock view shows it, and it may be meant. A
        // thread that was not cut cannot be seen there, so it is one note.
        let (threads, others): (Vec<_>, Vec<_>) = replay
            .stock_findings
            .iter()
            .partition(|finding| finding.code == code::THREAD_NOT_CUT);
        issues.extend(threads::rows(part, &threads));
        issues.extend(others.into_iter().map(issue));
        issues.extend(replay.blank_note.as_ref().map(issue));
        source_times(&mut ops, &replay.ops, &replay.motion.moves, &issues);
        Ok(Self {
            native: replay,
            issues,
            evidence,
            key: None,
            ops,
        })
    }

    /// When each toolpath runs on the replay's own clock, in program order.
    pub(crate) fn operations(&self) -> &[Operation] {
        &self.ops
    }
}

fn problem_source(problem: &Value) -> Option<chipwise_finding::Span> {
    serde_json::from_value(problem.get("source")?.clone()).ok()
}

/// Record only the canonical moves that have findings. The post may split
/// one source into several commands, so use the whole source's interval.
fn source_times(
    operations: &mut [Operation],
    ids: &[String],
    moves: &[chipwise_sim::motion::JointMove],
    problems: &[Value],
) {
    let mut selected = HashMap::<_, HashMap<_, _>>::new();
    for problem in problems {
        if let (Some(id), Some(source)) = (problem["op"].as_str(), problem_source(problem)) {
            selected
                .entry(id)
                .or_default()
                .insert(source, (f64::INFINITY, 0_f64));
        }
    }
    if selected.is_empty() {
        return;
    }
    for movement in moves {
        if let Some(id) = movement.op.and_then(|index| ids.get(index))
            && let Some(source) = movement.source
            && let Some(windows) = selected.get_mut(id.as_str())
            && let Some((first, last)) = windows.get_mut(&chipwise_finding::Span {
                span: source.span,
                index: source.index,
            })
        {
            *first = first.min(movement.t0);
            *last = last.max(movement.t1);
        }
    }
    for op in operations {
        if let Some(sources) = selected.remove(op.id.as_str()) {
            op.sources = sources;
        }
    }
}

/// Controller timing changes move durations by different amounts. Keep a
/// finding on its source move when both clocks name one, otherwise keep its
/// fraction of the operation. An omitted toolpath has no playback time.
fn retime(problems: &mut [Value], replayed: &[Operation], played: &[Operation]) {
    for problem in problems {
        let Some(t) = problem["t"].as_f64() else {
            continue;
        };
        let spans = problem["op"].as_str().and_then(|id| {
            let replay = replayed.iter().find(|op| op.id == id && op.t1 > op.t0)?;
            let play = played.iter().find(|op| op.id == id && op.t1 > op.t0)?;
            if let Some(source) = problem_source(problem)
                && let Some(&(r0, r1)) = replay.sources.get(&source)
                && let Some(&(p0, p1)) = play.sources.get(&source)
                && r0 <= t
                && t <= r1
                && r0 < r1
                && p0 < p1
            {
                return Some(((r0, r1), (p0, p1)));
            }
            Some(((replay.t0, replay.t1), (play.t0, play.t1)))
        });
        problem["t"] = match spans {
            Some(((r0, r1), (p0, p1))) => {
                let fraction = ((t - r0) / (r1 - r0)).clamp(0., 1.);
                json!(p0 + fraction * (p1 - p0))
            }
            None if t == 0. => json!(0.),
            None => Value::Null,
        };
    }
}

impl SetupPlayback {
    fn build(
        setup_id: &str,
        part: &Part,
        planned: &Planned,
        previous: PreviousPlayback<'_>,
        rev: u64,
        canceled: &AtomicBool,
        memo: &ReplayMemo,
    ) -> Result<Self, SimulationError> {
        let program = planned
            .programs
            .iter()
            .find(|entry| entry.setup == setup_id && !entry.toolpaths.is_empty())
            .ok_or(NO_TOOLPATHS)?;
        let native = Playback::build(PlaybackInput {
            setup: setup_id,
            part,
            planned,
            previous,
            memo: Some(memo),
            canceled,
            timing: &|stage, started| log_timing(rev, stage, started),
        })?;
        let ops = operations(program, &native.ops, &native.motion);
        let timing_partial = program
            .toolpaths
            .iter()
            .any(|path| !native.ops.contains(&path.op.0));
        Ok(Self {
            native: Arc::new(native),
            ops,
            timing_partial,
            cut_volumes: OnceLock::new(),
            volume: Mutex::default(),
        })
    }

    /// A whole-operation estimate on the job grid. Only inspection requests
    /// pay for this scan. The playhead and the fine section never change it.
    pub(crate) fn cut_volume(&self, op: usize) -> Option<f64> {
        self.cut_volumes
            .get_or_init(|| self.as_ref().removed_volume_by_operation())
            .get(&op)
            .copied()
    }

    /// Playback can precede verification. Look up the named moves only
    /// once a verified manifest actually asks for problem times.
    pub(crate) fn retime(&self, problems: &mut [Value], replay: Option<&SetupSimulation>) {
        if problems.is_empty() {
            return;
        }
        let replayed = replay.map_or(&[][..], |replay| replay.operations());
        let mut played = self.ops.clone();
        source_times(
            &mut played,
            &self.native.ops,
            &self.native.motion.moves,
            problems,
        );
        retime(problems, replayed, &played);
    }

    /// What the view loads to play this setup. `checked` is what the
    /// verification replay has to add, once it has finished; until then the
    /// manifest says it is unverified and lists no problems.
    pub(crate) fn manifest(
        &self,
        rev: u64,
        setup: &str,
        url: String,
        resolution: usize,
        checked: Option<&Checked<'_>>,
        labels: &DiagnosticLabels,
    ) -> Value {
        let replay = checked.and_then(|checked| checked.replay);
        let problems = checked.map_or(&[][..], |checked| checked.problems);
        let volume = self
            .native
            .stock
            .volume_spec(resolution, self.native.motion.moves.len() as f64);
        // How much is left is the stock on screen. Whether it should be
        // there, and whether the part was cut into or hit, is the
        // verification replay's to say, and only its.
        let verdict = replay.map(|replay| &replay.stock.summary);
        let joints = playback::joint_names(self.native.machine.as_ref());
        let ops: Vec<_> = self
            .ops
            .iter()
            .map(|op| {
                json!({
                    "id":op.id, "name":labels.operation(&op.id).unwrap_or("Machining pass"),
                    "colorIndex":op.color_index, "t0":op.t0, "t1":op.t1, "tool":op.tool,
                    "machineTime":replay.and_then(|replay| replay.machine_ops.get(&op.id)),
                })
            })
            .collect();
        json!({
            "rev":rev,"setup":setup,"source":"planned","verified":checked.is_some(),"joints":joints.iter().map(|joint| joint.as_str()).collect::<Vec<_>>(),
            "kinematics":playback::kinematics(self.native.machine.as_ref()),
            "tools":self.native.tools, "ops":ops,
            "segments":playback::segments(&self.native.motion.moves, &joints), "total":self.native.motion.total, "machineTotal":replay.and_then(|replay| replay.machine_total), "timing":self.native.motion.timing,
            "timingPartial":self.timing_partial,
            "stockPitchMm":self.as_ref().grid().pitch,
            "stockInspection":self.native.can_inspect_stock(),
            "decodedStockProgram":replay.and_then(|replay| replay.program.as_deref()),
            "volume":{"url":url,"clock":"move","key":self.native.volume_key.map(|key| format!("v2:{resolution}:{}", URL_SAFE_NO_PAD.encode(key))),"dims":volume.dims,"min":volume.min,"max":volume.max,"timeScale":volume.time_scale},
            "summary":{
                "remainingMm3":self.native.stock.remaining_mm3(),
                "leftoverMaxMm":verdict.map(|stock| stock.leftover_max_mm),
                "gougeMaxMm":verdict.map(|stock| stock.gouge_max_mm),
                "collisions":verdict.map(|stock| stock.collisions),
                "stockTransferred":self.native.transferred,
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
            .native
            .stock
            .volume_until(resolution, self.native.motion.moves.len() as f64, canceled)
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
    let mut issue = chipwise_verify::problem_fields(finding);
    issue["message"] = json!(finding.text());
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
    // The `finding` of the row this one follows from.
    if let Some(cause) = &finding.caused_by {
        issue["causedByFinding"] = json!(cause);
    }
    if let Some(bounds) = finding.bounds {
        let size: [f64; 3] = std::array::from_fn(|i| bounds.max[i] - bounds.min[i]);
        issue["bounds"] = json!(bounds);
        issue["regionSize"] = json!(size);
        issue["regionFingerprint"] = json!(finding.fingerprint);
    }
    if finding.class == Class::Inconclusive
        && [code::GOUGE_WITHIN_MESH, code::STOCK_UNCERTAIN].contains(&finding.code)
    {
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
                sources: HashMap::new(),
                color_index,
                t0,
                t1,
                tool: tool.map(|index| format!("T{}", motion.tools[index])),
            }
        })
        .fold(Vec::new(), |mut operations: Vec<Operation>, operation| {
            match operations.last_mut() {
                Some(visits) if visits.id == operation.id => visits.t1 = operation.t1,
                _ => operations.push(operation),
            }
            operations
        })
}

#[cfg(test)]
mod tests {
    use chipwise::replay::clearance_findings;
    use chipwise_finding::{At, Body, Bounds, Frame, Severity, ToolPart};
    use chipwise_sim::motion::{MoveKind, Timing};
    use chipwise_verify::{Context, clearance};

    use super::*;

    /// From #209: the view plays the planned motion while the replay times
    /// the posted program, so a finding moves to the same way through its
    /// toolpath on the view's clock.
    #[test]
    fn a_finding_keeps_its_place_in_its_toolpath_on_the_playback_clock() {
        let operation = |id: &str, t0, t1| Operation {
            id: id.into(),
            color_index: 0,
            sources: HashMap::new(),
            t0,
            t1,
            tool: None,
        };
        // The replay runs the first toolpath slower and so starts the
        // second later. It left the third out; the playback has no fourth.
        let mut replayed = [
            operation("op-1", 0., 20.),
            operation("op-2", 20., 30.),
            operation("op-3", 30., 30.),
            operation("op-4", 30., 40.),
        ];
        let mut played = [
            operation("op-1", 0., 10.),
            operation("op-2", 10., 20.),
            operation("op-3", 20., 25.),
        ];
        let mut problems = vec![
            json!({"op":"op-1", "t":5., "line":42, "source":{"span":1,"index":2},
                   "code":code::NONCUTTING_FEED_INTO_STOCK, "findingEvidence":{"t":5., "line":42}}),
            json!({"op":"op-1", "t":5., "line":43, "code":code::NONCUTTING_FEED_INTO_STOCK}),
            json!({"op":"op-2", "t":27.5}),
            // On the clock, with a toolpath only one of them timed.
            json!({"op":"op-3", "t":30.}),
            json!({"op":"op-4", "t":35.}),
            // About the whole setup, at its start.
            json!({"t":0.}),
            // Not on the clock at all.
            json!({"op":"op-1"}),
        ];
        let movement = |t0, t1| {
            let mut movement = chipwise_sim::motion::JointMove::new_tcp(
                MoveKind::Linear,
                [0.; 6],
                [1.; 6],
                t0,
                t1,
            );
            movement.op = Some(0);
            movement.source = Some(chipwise_sim::motion::MoveSource { span: 1, index: 2 });
            movement
        };
        let ids = ["op-1".to_owned()];
        source_times(
            &mut replayed,
            &ids,
            &[movement(2., 3.), movement(3., 8.)],
            &problems,
        );
        source_times(&mut played, &ids, &[movement(6., 8.)], &problems);
        retime(&mut problems, &replayed, &played);
        assert_eq!(problems[0]["findingEvidence"], json!({"t":5., "line":42}));
        assert_eq!(problems[0]["line"], 42);
        assert_eq!(problems[1]["line"], 43);
        let times: Vec<_> = problems
            .iter()
            .map(|problem| problem["t"].clone())
            .collect();
        assert_eq!(
            times,
            [
                json!(7.), // same source halfway, despite the faster operation
                json!(2.5),
                json!(17.5),
                Value::Null,
                Value::Null,
                json!(0.),
                Value::Null
            ]
        );
    }

    /// From #116: the product replay checks the posted program against the
    /// setup's fixtures. The drilled plate's own program stays clear of its
    /// vise, and a move driven into the vise is found, located and attributed.
    #[test]
    fn the_replay_checks_the_decoded_program_against_the_fixtures() {
        use chipwise_cam::{Planner, analyse_step};
        use chipwise_sim::motion::JointMove;

        let plate = include_bytes!("../../../cam/fixtures/coupons/drilled-plate.step");
        let part = analyse_step(plate).unwrap();
        let draft = crate::authored::draft("drilled-plate.step", &part, false);
        let planned = Planner::default()
            .plan_preview(&part, draft.prepare_for_plan(&part).unwrap())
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

        let lowered = &simulation.lowering.as_ref().expect("posted").setup();
        let fixture = lowered.fixtures.first().expect("the plate sits in a vise");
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
            None,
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

        use crate::program::LoweredSetup;

        let plate = include_bytes!("../../../cam/fixtures/coupons/drilled-plate.step");
        let part = analyse_step(plate).unwrap();
        let draft = crate::authored::draft("drilled-plate.step", &part, false);
        let planned = Planner::default()
            .plan_preview(&part, draft.prepare_for_plan(&part).unwrap())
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
                None,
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
    /// stock's ray spacing. The cube's own program has none; a plunge 0.5 mm
    /// into its top face is one.
    #[test]
    fn the_replay_finds_a_gouge_without_the_stock_grid() {
        use chipwise_cam::{Planner, analyse_step};
        use chipwise_sim::motion::JointMove;

        use crate::program::LoweredSetup;

        let cube = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
        let part = analyse_step(cube).unwrap();
        let draft = crate::authored::draft("cube.step", &part, false);
        let planned = Planner::default()
            .plan_preview(&part, draft.prepare_for_plan(&part).unwrap())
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
            None,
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

        let plate = include_bytes!("../../../cam/fixtures/coupons/holes.step");
        let part = analyse_step(plate).unwrap();
        let draft = crate::authored::draft("holes.step", &part, false);
        let planned = Planner::default()
            .plan_preview(&part, draft.prepare_for_plan(&part).unwrap())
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
            source: Some(chipwise_finding::Span { span: 2, index: 7 }),
            t: Some(7.5),
            observed: Some(0.2),
            limit: Some(0.05),
            resolution: Some(0.1),
            tool_part: Some(ToolPart::Cutter),
            body: Some(Body::Part),
            fingerprint: Some("cells".into()),
            ..Finding::new(code::GOUGE, Class::Gouge, Severity::Error)
        };
        let mut row = issue(&gouge);
        let evidence: chipwise_finding::FindingEvidence = serde_json::from_value(
            row.as_object_mut()
                .unwrap()
                .remove("findingEvidence")
                .unwrap(),
        )
        .unwrap();
        assert_eq!(evidence.id, gouge.id());
        assert_eq!(evidence.finding, gouge);
        assert_eq!(
            row,
            json!({
                "kind":"gouge", "severity":"error", "code":"replay.gouge", "class":"gouge",
                "message":"Cutter removes material inside the part",
                "line":40, "source":{"span":2,"index":7}, "t":7.5, "xyz":[1., 2., 3.], "op":"op-3",
                "contact_body":"part", "tool_part":"cutter",
                "bounds":{"min":[0., 1., 2.], "max":[2., 4., 3.]},
                "regionSize":[2., 3., 1.], "depth":0.2, "regionFingerprint":"cells",
                "finding":gouge.id(),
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

        let uncertain = Finding {
            setup: Some("top".into()),
            op: Some("op-3".into()),
            line: Some(40),
            source: Some(chipwise_finding::Span { span: 2, index: 7 }),
            t: Some(7.5),
            detail: Some("Continuous stock clearance unresolved on move 12 (work limit)".into()),
            tool_part: Some(ToolPart::Shank),
            body: Some(Body::Stock),
            ..Finding::new(code::STOCK_UNCERTAIN, Class::Inconclusive, Severity::Note)
        };
        let row = issue(&uncertain);
        assert_eq!(row["code"], "replay.stock_uncertain");
        assert_eq!(row["status"], "unresolved");
        assert_eq!(row["severity"], "note");
        assert_eq!(row["tool_part"], "shank");
        assert_eq!(row["source"], json!({"span":2,"index":7}));
        assert_eq!(row["t"], 7.5);
        assert_eq!(row["line"], 40);
        assert_eq!(row["reason"], uncertain.text());
        assert!(row.get("xyz").is_none());
    }

    /// A setup is posted beside the replay of the setup before it, and a
    /// program's stretches are checked, and its stock swept, at once. What
    /// comes out is the same at one thread and at four, with and without
    /// what earlier replays kept.
    #[test]
    fn two_setups_replay_and_play_the_same_at_one_and_four_threads() {
        use crate::release;
        let flip = include_bytes!("../../../cam/fixtures/coupons/flip.step");
        let part = chipwise_cam::analyse_step(flip).unwrap();
        let draft = crate::authored::draft("flip.step", &part, true);
        let planned = chipwise_cam::Planner::default()
            .plan_preview(&part, draft.prepare(&part).unwrap())
            .unwrap();
        let setups: Vec<_> = planned
            .programs
            .iter()
            .filter(|program| !program.toolpaths.is_empty())
            .map(|program| program.setup.clone())
            .collect();
        assert_eq!(
            setups.len(),
            2,
            "the flip coupon is machined from both sides"
        );
        let labels = DiagnosticLabels::new(Some(&draft), Some(&planned));
        let memo = Arc::new(ReplayMemo::default());
        let run = |threads: usize, memo: Arc<ReplayMemo>| {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            pool.install(|| {
                let simulations = Simulations::new(Arc::default(), memo);
                let rev = release::ONE_SHOT_REV;
                let report =
                    release::verify(&part, &planned, &draft, &simulations, rev, "", |_| {})
                        .unwrap();
                let mut evidence = vec![report];
                let mut volumes = Vec::new();
                // The last setup first, as the view of an edit to it asks.
                for setup in setups.iter().rev() {
                    let playback = simulations.playback(rev, setup, &part, &planned).unwrap();
                    evidence.push(playback.manifest(rev, setup, String::new(), 64, None, &labels));
                    volumes.push(playback.volume(rev, 64, &AtomicBool::new(false)).unwrap());
                    let replay = simulations.completed(setup).expect("replayed");
                    evidence.push(json!([replay.issues, replay.program, replay.stock.summary]));
                }
                ((evidence, volumes), simulations)
            })
        };
        let one = run(1, Arc::default()).0;
        assert!(
            one == run(4, Arc::default()).0,
            "four threads differ from one"
        );
        // Fill what is kept on four threads, then take from it on one.
        let (kept, prior) = run(4, memo.clone());
        assert!(one == kept, "a run that keeps differs");
        let (again, current) = run(1, memo.clone());
        assert!(one == again, "a run that takes what was kept differs");
        if memo.is_enabled() {
            let stats = memo.trace_stats();
            assert_eq!(stats["playback_stock"].hits, 2, "{stats:?}");
            assert_eq!(stats["replay_stock"].hits, 2, "{stats:?}");
            // An edit to the second program must not invalidate the first.
            let top = &setups[0];
            let original = current.playback(1, top, &part, &planned).unwrap();
            let mut edited = planned;
            let paths = &mut edited.programs.last_mut().unwrap().toolpaths;
            paths.remove(paths.len() - 1);
            let next = Simulations::new(Arc::default(), memo);
            let replay = next.get(2, top, &part, &edited).unwrap();
            assert!(Arc::ptr_eq(
                &replay.stock,
                &prior.completed(top).unwrap().stock
            ));
            let playback = next.playback(2, top, &part, &edited).unwrap();
            assert!(Arc::ptr_eq(&playback.native.stock, &original.native.stock));
        }
    }
}
