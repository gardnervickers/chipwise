//! Replay of a setup's posted program, and playback of its toolpaths.
//!
//! [Replay] is the validator. The setup is posted with the default export
//! options and its NC decoded as the controller reads it, in the zero-angle
//! setup work frame, then checked against stock, part, fixtures and machine.
//! A setup the post refuses replays its lowered motion and reports the
//! refusal.
//!
//! [Playback] is the view. It plays the toolpaths as they were emitted,
//! through the same stock sweep, without posting or checking anything, so
//! it is ready as soon as the toolpaths are. It makes no claim about the
//! program; the replay's findings are shown on it when they arrive.
//!
//! See `docs/continuous-replay.md` for the nominal motion model,
//! [Replay::continuous_stock] for assembly interference and [StockAt]
//! for inspections before a move, through a move or at program end.
//!
//! Work that does not depend on other work runs at once on the host's
//! thread pool: a setup's posting or lowering beside the setups before it,
//! and a program's clearance checks, stock sweep and controller timing
//! beside each other. Results are put together in a fixed order, so they
//! are the same at any thread count.

use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use chipwise_cam::{
    Bounds, NO_TOOLPATHS, Part, Planned, SetupProgram,
    chain::{self, ChainError},
    engine::environment::ProgramGeometry,
};
use chipwise_contact::clearance::{BodyAssembly, SweepOptions};
use chipwise_dexel::{
    stock::{Settings, StockShape, StockTransfer, SweepCause, SweepError, SweptStock},
    tool::Tool,
};
use chipwise_finding::{At, Class, Code, Finding, Severity, code};
use chipwise_kinematics::{
    Kinematics, LoweredItem, LoweringError, MachineBodyChecker, Pose, Setup,
};
use chipwise_post::tcp;
use chipwise_sim::{
    lowered,
    motion::{MotionProgram, MoveKind, MoveSource, Timing},
    playback,
    verdict::{RemovalAuthorization, Simulation, Unjudged, simulate_with_tiles, sweep_with_tiles},
};
use chipwise_verify::{
    Context, axis_findings,
    clearance::{self, GougeMemo},
    mark_consequences, motion_findings, stock_findings,
};

mod checks;
mod continuous;
pub use chipwise_verify::continuous::{StockAudit, StockIssue, StockOutcome, verify_stock_motion};
pub(crate) use continuous::Lineage;
pub use continuous::{DecodedCursor, PlannedCursor, StockAt};
pub use inspection::continuous::*;
mod decoded;
mod fixtures;
mod inspection;
mod sweeps;
mod tiles;

pub use inspection::{
    RegionUncertainty, SectionPlane, StockRegion, StockSection, SurfaceInspection, SurfaceStock,
};

use crate::{
    frame::{Frame, setup_frame},
    mesh::simulation_mesh,
    post::{self, Lowering},
    program::{LoweredSetup, PlaybackProgram, has_collision, plan_setup},
    threads,
};

/// Why a setup has no replay.
///
/// Every reason but cancellation is a finding, located where the layer
/// that failed knows the place, so a host reads why from typed fields.
#[derive(Clone, Debug)]
pub enum ReplayError {
    /// The host canceled the replay. Nothing of it stands.
    Canceled,
    /// The setup could not be replayed, and this says why.
    Failed(Box<Finding>),
    /// None of the setup's toolpaths could be lowered. Each has its own
    /// located finding.
    NothingToReplay { findings: Vec<Finding> },
}

impl ReplayError {
    /// An error made while `canceled` was set is the cancellation, whatever
    /// the layer that stopped said. Any other is given its setup.
    fn settled(self, setup: &str, canceled: &AtomicBool) -> Self {
        match self {
            _ if canceled.load(Ordering::Relaxed) => Self::Canceled,
            Self::Failed(mut finding) => {
                finding.setup.get_or_insert_with(|| setup.to_owned());
                Self::Failed(finding)
            }
            other => other,
        }
    }
}

/// A setup that could not be replayed for a reason no layer located.
pub fn unavailable(reason: impl Into<String>) -> Finding {
    Finding {
        detail: Some(reason.into()),
        ..Finding::new(code::UNAVAILABLE, Class::Inconclusive, Severity::Error)
    }
}

fn sweep_error(
    error: SweepError,
    setup: &str,
    ops: &[chipwise_toolpath::OpId],
    moves: &[chipwise_sim::motion::JointMove],
) -> ReplayError {
    let mut finding = match error.cause {
        SweepCause::Budget => Finding {
            limit: Some(chipwise_dexel::stock::MAX_SWEEPS as f64),
            ..Finding::new(code::SWEEP_BUDGET, Class::Inconclusive, Severity::Error)
        },
        SweepCause::Failed => unavailable(error.message),
    };
    finding.setup = Some(setup.to_owned());
    if let Some(movement) = error.motion.and_then(|i| moves.get(i)) {
        finding.op = movement.op.and_then(|i| ops.get(i)).map(|op| op.0.clone());
        finding.line = (movement.line > 0).then_some(movement.line);
        finding.source = movement.source.map(|source| chipwise_finding::Span {
            span: source.span,
            index: source.index,
        });
        finding.t = Some(movement.t0);
    }
    ReplayError::Failed(Box::new(finding))
}

impl From<String> for ReplayError {
    fn from(message: String) -> Self {
        Self::Failed(Box::new(unavailable(message)))
    }
}

impl From<&str> for ReplayError {
    fn from(message: &str) -> Self {
        Self::Failed(Box::new(unavailable(message)))
    }
}

/// What a stage says when it stops for cancellation. Its words are never
/// matched: an error made while canceled is [ReplayError::Canceled].
pub const SUPERSEDED: &str = "Simulation revision was superseded";

/// One setup's posted program, replayed against its stock.
///
/// The findings are in the order the replay makes them: [Replay::program_findings]
/// before the stock is swept, then [Replay::stock_findings], then
/// [Replay::blank_note].
pub struct Replay {
    /// Sampled stock as the program leaves it, in the setup work frame.
    /// For independent assembly clearance use [Self::continuous_stock].
    pub stock: Arc<Simulation>,
    pub tolerance: f64,
    /// Failures to lower or post, the decoder's errors, and contacts with
    /// the fixtures and the machine's own bodies.
    pub program_findings: Vec<Finding>,
    /// Sampled contacts, gouges, material left and continuous stock findings.
    pub stock_findings: Vec<Finding>,
    /// A later setup replayed from the blank, not from the stock the setup
    /// before it left.
    pub blank_note: Option<Finding>,
    /// [post::program_identity] of the replayed NC; `None` when the setup
    /// could not be posted and its planned motion was replayed instead.
    pub program: Option<String>,
    /// The replayed program's lowering, which an export with the same post
    /// options reuses.
    pub lowering: Option<Lowering>,
    pub transferred: bool,
    pub stock_coverage: StockCoverage,
    audit: StockAudit,
    /// Jerk-limited seconds confirmed with the posted program's blend
    /// options. Unavailable when the post or controller model is unavailable.
    pub machine_total: Option<f64>,
    pub machine_ops: BTreeMap<String, f64>,
    pub motion: Arc<MotionProgram>,
    pub machine: Box<dyn Kinematics>,
    pub tools: Vec<Tool>,
    /// The operation behind each replay index. A toolpath that could not be
    /// lowered is left out.
    pub ops: Vec<String>,
}

/// What a host supplies to one replay.
pub struct ReplayInput<'a> {
    pub setup: &'a str,
    pub part: &'a Part,
    pub planned: &'a Planned,
    /// The host's name for an operation, by id, for the program's comments.
    pub operation_names: &'a BTreeMap<String, String>,
    /// The stock the setup before this one left.
    pub previous: Previous<'a>,
    /// What earlier replays worked out, which the host keeps between them.
    /// The result is the same with or without it.
    pub memo: Option<&'a ReplayMemo>,
    pub canceled: &'a AtomicBool,
    /// Called as each stage finishes, with its name and when it started.
    pub timing: &'a (dyn Fn(&str, Instant) + Sync),
}

/// The preceding setup with toolpaths, in machining order.
#[doc(hidden)]
pub fn previous_program<'a>(planned: &'a Planned, setup: &str) -> Option<&'a SetupProgram> {
    let index = planned
        .programs
        .iter()
        .position(|entry| entry.setup == setup)?;
    planned.programs[..index]
        .iter()
        .rfind(|entry| !entry.toolpaths.is_empty())
}

/// The stock a preceding setup left, and the transform from this setup's
/// work frame into that setup's.
pub type StockHandover = (
    Arc<dyn AsRef<SweptStock> + Send + Sync>,
    chipwise_kinematics::Transform,
);

/// Whether stock includes every posted program through the setup that left it.
#[derive(Clone)]
pub struct StockCoverage {
    complete: bool,
    owner: std::sync::Weak<Simulation>,
    source: Arc<continuous::MotionSource>,
}

impl StockCoverage {
    pub fn is_complete(&self) -> bool {
        self.complete
    }
}

/// The preceding program's stock and its cumulative replay coverage.
#[derive(Clone)]
pub struct Handover {
    pub stock: StockHandover,
    pub coverage: StockCoverage,
}

/// Stock from the preceding replay. The source runs alongside the setup's
/// own posting and decoding. With no source or transfer, replay starts
/// from the blank.
pub type Previous<'a> = Option<&'a (dyn Fn() -> Option<Handover> + Sync)>;

/// The preceding planned playback and the transform from this work frame
/// into its work frame. Retain the playback while inspecting later setups.
pub type PlaybackHandover = (Arc<Playback>, chipwise_kinematics::Transform);

/// Stock and its original motion must come from the same playback.
pub type PreviousPlayback<'a> = Option<&'a (dyn Fn() -> Option<PlaybackHandover> + Sync)>;

/// Traces of successful stages shared across revisions. Keys identify their
/// immutable inputs. Each replay binds the decoded tool numbers to its own
/// tool table and judges the swept stock against its current part.
#[derive(Default)]
pub struct ReplayMemo {
    played: sweeps::Completed<Unjudged>,
    judged: sweeps::Completed<Simulation>,
    decoded: decoded::DecodedPrograms,
    tiles: tiles::Tiles,
    verdicts: tiles::Verdicts,
    findings: checks::Findings,
    audits: continuous::Audits,
    pub(crate) lowerings: crate::program::LoweringTraces,
    pub(crate) postings: crate::post::PostingTraces,
    /// Whether an operation's moves were swept clear for blending.
    pub blends: chipwise_cam::chain::BlendMemo,
    /// What the part sweep found along each chord.
    pub gouges: GougeMemo,
    /// Whether lowering's repositions were clear.
    pub clearances: chipwise_cam::chain::ClearanceMemo,
}

impl ReplayMemo {
    /// Whether this host is allowing reuse across runs.
    pub fn is_enabled(&self) -> bool {
        self.decoded.is_enabled()
    }

    /// Number of setup operations reused and lowered by the traced lowering stage.
    pub fn lowering_counts(&self) -> (usize, usize) {
        self.lowerings.counts()
    }

    /// NC blocks whose current formatting inputs matched an earlier operation.
    pub fn verified_post_blocks(&self) -> usize {
        self.postings.verified_blocks()
    }

    /// Lookup counts across all revisions served by this replay host.
    pub fn trace_stats(&self) -> BTreeMap<&'static str, chipwise_cam::traces::TraceStats> {
        BTreeMap::from([
            ("lowering", self.lowerings.stats()),
            ("posting", self.postings.stats()),
            ("posted_stretch", self.postings.stretch_stats()),
            ("decoded", self.decoded.stats()),
            ("decoded_stretch", self.decoded.stretch_stats()),
            ("clearance_findings", self.findings.stats()),
            ("continuous_stock", self.audits.stats()),
            ("playback_stock", self.played.stats()),
            ("replay_stock", self.judged.stats()),
            ("stock_tiles", self.tiles.stats()),
            ("stock_verdicts", self.verdicts.stats()),
        ])
    }
}

impl AsRef<SweptStock> for Replay {
    fn as_ref(&self) -> &SweptStock {
        self.stock.as_ref()
    }
}

impl Replay {
    /// The program, stock, and blank-stock findings, in replay order.
    pub fn findings(&self) -> impl Iterator<Item = &Finding> {
        self.program_findings
            .iter()
            .chain(&self.stock_findings)
            .chain(&self.blank_note)
    }

    /// Whether the posted setup ran to completion with no blocking findings.
    /// A local replay from the blank can still supply stock to the next setup.
    pub fn can_transfer_stock(&self) -> bool {
        program_completed(self.program.as_deref(), self.findings())
    }

    pub fn build(input: ReplayInput<'_>) -> Result<Self, ReplayError> {
        Self::build_in(input, None)
    }

    pub(crate) fn build_in(
        input: ReplayInput<'_>,
        lineage: Option<&mut Lineage<'_>>,
    ) -> Result<Self, ReplayError> {
        let ReplayInput {
            setup: setup_id,
            part,
            planned,
            operation_names,
            previous,
            memo,
            canceled,
            timing,
        } = input;
        let memo = memo.filter(|memo| memo.is_enabled());
        // The setup's own program does not read the stock it starts from:
        // it is posted and decoded while the setups before it replay.
        let (handover, program) = rayon::join(
            || previous.and_then(|previous| previous()),
            || {
                ReplayProgram::build(
                    setup_id,
                    part,
                    planned,
                    operation_names,
                    memo,
                    canceled,
                    timing,
                )
            },
        );
        let transfer = handover.as_ref().and_then(|handover| {
            let (stock, transform) = &handover.stock;
            StockTransfer::new(&**stock, *transform).map(|transfer| {
                let coverage = &handover.coverage;
                let consistent = continuous::same_owner((**stock).as_ref(), &coverage.owner);
                (transfer, coverage, *transform, consistent)
            })
        });
        program
            .and_then(|program| program.replay(transfer, memo, canceled, timing, lineage))
            .map_err(|error| error.settled(setup_id, canceled))
    }
}

fn program_completed<'a>(
    program: Option<&str>,
    mut findings: impl Iterator<Item = &'a Finding>,
) -> bool {
    program.is_some()
        && !findings
            .any(|finding| finding.blocks_post() || chipwise_verify::stops_decoding(finding))
}

/// A setup's program, posted and decoded, with the findings that read only
/// the program, before it is checked and swept through its stock.
struct ReplayProgram<'a> {
    setup_id: &'a str,
    part: &'a Part,
    planned: &'a Planned,
    program: &'a SetupProgram,
    stock_box: ([f64; 3], [f64; 3]),
    tolerance: f64,
    mesh_deflection: f64,
    simulation_mesh: chipwise_dexel::part::PartMesh,
    frame: Frame,
    lowered: Arc<LoweredSetup>,
    motion: MotionProgram,
    program_identity: Option<String>,
    posted_text: Option<[u8; 32]>,
    labels: Option<[u8; 32]>,
    lowering: Option<Lowering>,
    decoded_inputs: Option<[u8; 32]>,
    decoded_stretches: Vec<chipwise_sim::motion::MotionStretch>,
    ops: Vec<String>,
    left_out: Vec<(String, String)>,
    program_findings: Vec<Finding>,
    machine: Box<dyn Kinematics>,
}

impl<'a> ReplayProgram<'a> {
    fn build(
        setup_id: &'a str,
        part: &'a Part,
        planned: &'a Planned,
        operation_names: &BTreeMap<String, String>,
        memo: Option<&ReplayMemo>,
        canceled: &AtomicBool,
        timing: &(dyn Fn(&str, Instant) + Sync),
    ) -> Result<Self, ReplayError> {
        // The part mesh of this setup is already in its A=0 work frame.
        let setup = plan_setup(planned, Some(setup_id))?;
        let Bounds { min, max } = serde_json::from_value(setup["stock"].clone())
            .map_err(|err| format!("Stock bounds for {setup_id}: {err}"))?;
        let mesh_deflection = part.mesh["deflection_mm"].as_f64().unwrap_or(0.);
        if canceled.load(Ordering::Relaxed) {
            return Err(ReplayError::Canceled);
        }
        let tolerance = planned.job.finish_tolerance_mm;
        let program = planned
            .programs
            .iter()
            .find(|entry| entry.setup == setup_id && !entry.toolpaths.is_empty())
            .ok_or(NO_TOOLPATHS)?;
        let started = Instant::now();
        let mut program_findings = Vec::new();
        // Replay the program the post writes, decoded the way the controller
        // reads it. A setup that cannot be lowered or posted still replays
        // what planned motion can be lowered, so it stays viewable; each
        // failure is an error on its own toolpath and blocks export.
        let replay = match post::post_setup_for_replay_shared(
            part,
            planned,
            program,
            operation_names,
            canceled,
            memo,
        ) {
            Ok((posted, lowered)) => Ok((posted, lowered)),
            Err(_) if canceled.load(Ordering::Relaxed) => {
                return Err(ReplayError::Canceled);
            }
            Err(failure) => Err(failure),
        };
        timing("simulation posting", started);
        let simulation_mesh = simulation_mesh(part, planned, setup_id)?;
        // Lowered moves carry part-frame tips, while setup meshes and stock
        // volumes are in the setup work frame. Transform all geometry once.
        let frame = setup_frame(planned, Some(setup_id))?;
        let mut failures = Vec::new();
        let mut left_out = Vec::new();
        let mut planned_axes = Vec::new();
        let mut posted_text = None;
        let mut decoded_inputs = None;
        let mut decoded_stretches = Vec::new();
        let (lowered, motion, program_identity, lowering) = match replay {
            Ok(((posted, program_key), lowering)) => {
                use sha2::{Digest, Sha256};
                posted_text = Some(Sha256::digest(posted.text.as_bytes()).into());
                let lowered = Arc::clone(&lowering.setup);
                let decoded = decoded::DecodedProgram::for_replay(
                    &posted,
                    &lowering,
                    post::post_work_offset(planned, program)?,
                    memo.map(|memo| &memo.decoded).zip(program_key),
                )?;
                decoded_inputs = program_key;
                planned_axes = decoded.axes;
                decoded_stretches = decoded.stretches;
                (
                    lowered,
                    decoded.motion,
                    Some(decoded.identity),
                    Some(lowering),
                )
            }
            Err(failure) => {
                let viewable = if !matches!(planned.checked_selection(&program.setup), Ok(None)) {
                    let finding = post::failure_finding(&failure, program);
                    let setup = LoweredSetup::build(part, planned, program, Some(canceled))
                        .map_err(|error| {
                            ReplayError::Failed(Box::new(post::failure_finding(&error, program)))
                        })?;
                    Viewable {
                        playback: PlaybackProgram {
                            setup,
                            controller: None,
                        },
                        findings: vec![finding],
                        left_out: Vec::new(),
                    }
                } else {
                    lower_for_view(part, planned, program, Some(failure), canceled, memo)?
                };
                failures = viewable.findings;
                left_out = viewable.left_out;
                let motion = lowered_motion(&viewable.playback, &frame);
                let lowered = Arc::new(viewable.playback.setup);
                (lowered, motion, None, None)
            }
        };
        // The replay numbers operations as lowering received them, which
        // leaves out a toolpath that could not be lowered.
        let ops: Vec<_> = lowered
            .lowering
            .lowered
            .ops
            .iter()
            .map(|op| op.0.clone())
            .collect();
        let context = Context {
            setup: Some(setup_id),
            ops: &ops,
            tolerance,
            mesh_deflection,
            excess: false,
        };
        for mut failure in failures {
            failure.t = time_of(&motion, &ops, &failure);
            program_findings.push(failure);
        }
        if let Some(lowering) = &lowering {
            for mut finding in blend_findings(setup_id, &lowering.certified().unchecked_blends) {
                finding.t = time_of(&motion, &ops, &finding);
                program_findings.push(finding);
            }
        }
        // The findings carry what blocks the program and the few decoder
        // warnings a machinist can act on; its other warnings stay in the
        // replay's own report.
        program_findings.extend(
            motion_findings(&motion, &context)
                .into_iter()
                .filter(listed),
        );
        // The stock sweep sees stock and the part. Check the posted program
        // against the setup's fixtures and the machine's own bodies too.
        let machine = lowered
            .lowering
            .machine
            .kinematics(&Setup::default())
            .map_err(|error| error.to_string())?;
        // A tool held off its planned axis cuts where nothing planned it to.
        program_findings.extend(axis_findings(
            &motion,
            machine.as_ref(),
            &planned_axes,
            &context,
        ));
        Ok(Self {
            setup_id,
            part,
            planned,
            program,
            stock_box: (min, max),
            tolerance,
            mesh_deflection,
            simulation_mesh,
            frame,
            lowered,
            motion,
            program_identity,
            posted_text,
            labels: chipwise_cam::traces::input_key(operation_names),
            lowering,
            decoded_inputs,
            decoded_stretches,
            ops,
            left_out,
            program_findings,
            machine,
        })
    }

    /// Check the program against the fixtures, the part and the machine,
    /// sweep it through its stock and time it on the controller, the three
    /// at once, then judge the stock.
    fn replay(
        self,
        transfer: Option<(
            StockTransfer<'_>,
            &StockCoverage,
            chipwise_kinematics::Transform,
            bool,
        )>,
        memo: Option<&ReplayMemo>,
        canceled: &AtomicBool,
        timing: &(dyn Fn(&str, Instant) + Sync),
        lineage: Option<&mut Lineage<'_>>,
    ) -> Result<Replay, ReplayError> {
        let Self {
            setup_id,
            part,
            planned,
            program,
            stock_box,
            tolerance,
            mesh_deflection,
            simulation_mesh,
            frame,
            lowered,
            motion,
            program_identity,
            posted_text,
            labels,
            lowering,
            decoded_inputs,
            decoded_stretches,
            ops,
            left_out,
            mut program_findings,
            machine,
        } = self;
        let context = Context {
            setup: Some(setup_id),
            ops: &ops,
            tolerance,
            mesh_deflection,
            excess: false,
        };
        let previous = previous_program(planned, setup_id);
        let transferred = transfer.is_some();
        let (transfer, prior, incoming_complete) = match transfer {
            Some((transfer, coverage, map, consistent)) => (
                Some(transfer),
                consistent.then_some((&coverage.source, map)),
                consistent && coverage.complete,
            ),
            None => (None, None, previous.is_none()),
        };
        let program_complete =
            program_completed(program_identity.as_deref(), program_findings.iter());
        // The sweep binds the program's tools to its own table; the checks
        // read the program as decoded.
        let mut swept = motion.clone();
        let clearance = || -> Result<Vec<Finding>, ReplayError> {
            let started = Instant::now();
            let findings = if let Some(verified) = &lowering {
                checks::Query {
                    lowered: &lowered,
                    machine: machine.as_ref(),
                    motion: &motion,
                    frame: &frame,
                    context: &context,
                    removal: Some(&program.authorized_removal),
                    entry: program.entry_stock.as_ref(),
                    stretches: &decoded_stretches,
                }
                .run(&verified.evidence, decoded_inputs, memo, canceled)?
            } else {
                // A setup that could not be posted replays its lowered
                // motion. Posting is blocked anyway; a fixture in that
                // motion's way is still worth showing (#154). Machine bodies
                // need the posted program's joint motion, so they wait for
                // it.
                fixture_findings(
                    &lowered,
                    machine.as_ref(),
                    &motion,
                    &frame,
                    &context,
                    canceled,
                )?
            };
            if lowering.is_some() {
                timing("simulation fixture and machine clearance", started);
            }
            Ok(findings)
        };
        let sweep = || {
            let started = Instant::now();
            let swept = StockSweep {
                part,
                planned,
                program,
                lowered: &lowered,
                frame,
                machine: machine.as_ref(),
                stock_box,
                simulation_mesh: &simulation_mesh,
                tolerance,
                transfer,
                canceled,
            }
            .judge(&mut swept, decoded_inputs, memo);
            timing("simulation stock replay", started);
            swept
        };
        let controller = || {
            lowering.as_ref().and_then(|lowering| {
                let dialect = lowering.dialect().ok()?;
                chain::controller_times(
                    &lowering.setup.lowering,
                    dialect.as_ref(),
                    lowering.certified(),
                )
                .ok()
                .flatten()
            })
        };
        let (clearance, (sweep, controller)) =
            rayon::join(clearance, || rayon::join(sweep, controller));
        program_findings.extend(clearance?);
        // Expose each exception to the independent comparison. Only record
        // volumes for operations in the actual replayed motion.
        for op in &program.toolpaths {
            if program
                .authorized_removal
                .get(&op.op.0)
                .is_some_and(|volume| !volume.is_empty())
            {
                program_findings.push(Finding {
                    setup: Some(setup_id.to_owned()),
                    op: Some(op.op.0.clone()),
                    ..Finding::new(
                        code::AUTHORIZED_REMOVAL,
                        Class::AuthorizedRemoval,
                        Severity::Note,
                    )
                });
            }
        }
        let (tools, stock) = sweep?;
        let motion = Arc::new(swept);
        let started = Instant::now();
        let source = continuous::Stage {
            part,
            planned,
            program,
            frame,
            lowered: &lowered,
            motion: &motion,
            tools: &tools,
            published: lowering.as_ref().and_then(|l| l.evidence.published),
            posted: posted_text,
            labels,
            identity: program_identity.as_deref(),
            complete: program_complete && program.omitted.values().all(Vec::is_empty),
            prior,
        }
        .source(canceled, lineage)?;
        let (audit, pending) = source.check(memo.map(|memo| &memo.audits), canceled)?;
        let stock_coverage = StockCoverage {
            complete: incoming_complete
                && program_complete
                && (!transferred || source.transferred()),
            owner: Arc::downgrade(&stock),
            source,
        };
        let mut stock_findings = stock_findings(&stock, &context);
        audit.extend_findings(&motion.moves, &context, &mut stock_findings);
        timing("simulation continuous stock", started);
        // Threads are judged once: on the stock the job's last program
        // leaves, when every setup before it handed its stock on.
        let last = planned
            .programs
            .iter()
            .rev()
            .find(|entry| !entry.toolpaths.is_empty())
            .is_some_and(|entry| entry.setup == setup_id);
        if last && stock_coverage.is_complete() {
            let started = Instant::now();
            stock_findings.extend(threads::findings(
                part, planned, setup_id, &stock, &context,
            )?);
            timing("simulation threads", started);
        }
        // The stock a left-out toolpath would have removed is still standing
        // in this replay. What a later toolpath meets of it is true of the
        // motion shown and follows from the toolpath that is missing.
        let order: Vec<_> = program
            .toolpaths
            .iter()
            .map(|path| path.op.0.as_str())
            .collect();
        mark_consequences(&order, &left_out, &mut program_findings);
        mark_consequences(&order, &left_out, &mut stock_findings);
        let blank_note = (!transferred && previous.is_some()).then(|| Finding {
            setup: Some(setup_id.to_owned()),
            t: Some(0.),
            ..Finding::new(code::STOCK_FROM_BLANK, Class::Inconclusive, Severity::Note)
        });
        let mut machine_ops = BTreeMap::new();
        if let Some(times) = &controller {
            let lowered = &lowered.lowering.lowered;
            for (movement, seconds) in lowered.moves().zip(&times.moves) {
                *machine_ops
                    .entry(lowered.ops[movement.op].0.clone())
                    .or_default() += seconds;
            }
        }
        let machine_total = controller.map(|times| times.total_s);
        if canceled.load(Ordering::Relaxed) {
            return Err(ReplayError::Canceled);
        }
        if let Some(entry) = pending {
            entry.publish(&audit, canceled)?;
        }
        Ok(Replay {
            stock,
            tolerance,
            program_findings,
            stock_findings,
            blank_note,
            program: program_identity,
            lowering,
            transferred,
            stock_coverage,
            audit,
            machine_total,
            machine_ops,
            motion,
            machine,
            tools,
            ops,
        })
    }
}

/// One setup's toolpaths, played through its stock as they were emitted.
///
/// This is what a simulation view needs and no more: the lowered motion on
/// its own clock and the stock it leaves. Nothing is posted, nothing is
/// checked and the stock is not judged against the part, so it depends only
/// on the toolpaths, their tools, the machine's kinematics, the setup and
/// the stock the setup starts from. A toolpath that cannot be lowered is
/// left out, as in [Replay].
pub struct Playback {
    /// Sampled stock as the toolpaths leave it, in the setup work frame.
    /// For an ordered continuous prefix use [Self::stock_at].
    /// Its removal clock is the move index plus fraction along the move.
    /// Use motion.moves.len() as the volume extent, even after a feed edit.
    pub stock: Arc<Unjudged>,
    /// All inputs to the stock, excluding the clock the view plays it on.
    pub volume_key: Option<[u8; 32]>,
    pub motion: Arc<MotionProgram>,
    pub machine: Box<dyn Kinematics>,
    pub tools: Vec<Tool>,
    /// The operation behind each playback index.
    pub ops: Vec<String>,
    pub transferred: bool,
    source: Option<Arc<continuous::MotionSource>>,
    inspection: Option<inspection::Source>,
    inspection_deflection_mm: Option<f64>,
    inspection_complete: bool,
}

/// What a host supplies to one playback.
pub struct PlaybackInput<'a> {
    pub setup: &'a str,
    pub part: &'a Part,
    pub planned: &'a Planned,
    /// The stock the setup before this one left.
    pub previous: PreviousPlayback<'a>,
    /// What earlier lowerings worked out, which the host keeps between
    /// them. The result is the same with or without it.
    pub memo: Option<&'a ReplayMemo>,
    pub canceled: &'a AtomicBool,
    /// Called as each stage finishes, with its name and when it started.
    pub timing: &'a (dyn Fn(&str, Instant) + Sync),
}

impl Playback {
    /// Contact owner in the playback stock for a zero-based motion index.
    /// Use this with the stock clock (index + fraction) for pre-contact queries.
    /// Original source lines can be absent or shared by several moves.
    pub fn contact_line(index: usize) -> usize {
        index + 1
    }

    pub fn build(input: PlaybackInput<'_>) -> Result<Self, ReplayError> {
        let (setup, canceled) = (input.setup, input.canceled);
        Self::play(input).map_err(|error| error.settled(setup, canceled))
    }

    fn play(input: PlaybackInput<'_>) -> Result<Self, ReplayError> {
        let PlaybackInput {
            setup: setup_id,
            part,
            planned,
            previous,
            memo,
            canceled,
            timing,
        } = input;
        let memo = memo.filter(|memo| memo.is_enabled());
        let setup = plan_setup(planned, Some(setup_id))?;
        let Bounds { min, max } = serde_json::from_value(setup["stock"].clone())
            .map_err(|err| format!("Stock bounds for {setup_id}: {err}"))?;
        if canceled.load(Ordering::Relaxed) {
            return Err(ReplayError::Canceled);
        }
        let program = planned
            .programs
            .iter()
            .find(|entry| entry.setup == setup_id && !entry.toolpaths.is_empty())
            .ok_or(NO_TOOLPATHS)?;
        // The setup's toolpaths are lowered while the setups before it play.
        let (handover, lowered) = rayon::join(
            || previous.and_then(|previous| previous()),
            || {
                let started = Instant::now();
                // The replay reports what cannot be lowered; the view leaves
                // it out.
                let lowered = lower_for_view(part, planned, program, None, canceled, memo);
                timing("playback lowering", started);
                lowered
            },
        );
        let view = lowered?;
        let inspection_complete = view.left_out.is_empty();
        let playback = view.playback;
        let lowered = &playback.setup;
        let transfer = handover
            .as_ref()
            .and_then(|(prior, transform)| StockTransfer::new(&*prior.stock, *transform));
        let simulation_mesh = simulation_mesh(part, planned, setup_id)?;
        let frame = setup_frame(planned, Some(setup_id))?;
        let mut motion = lowered_motion(&playback, &frame);
        let ops = lowered
            .lowering
            .lowered
            .ops
            .iter()
            .map(|op| op.0.clone())
            .collect();
        let machine = lowered
            .lowering
            .machine
            .kinematics(&Setup::default())
            .map_err(|error| error.to_string())?;
        let transferred = transfer.is_some();
        let started = Instant::now();
        let sweeps::Played {
            tools,
            stock,
            volume_key,
            blank,
        } = StockSweep {
            part,
            planned,
            program,
            lowered,
            frame,
            machine: machine.as_ref(),
            stock_box: (min, max),
            simulation_mesh: &simulation_mesh,
            tolerance: planned.job.finish_tolerance_mm,
            transfer,
            canceled,
        }
        .play(&mut motion, memo)?;
        timing("playback stock sweep", started);
        let motion = Arc::new(motion);
        let prior = handover
            .as_ref()
            .filter(|_| transferred)
            .and_then(|(play, map)| Some((play.bound_source().ok()?, *map)));
        let source = continuous::Stage {
            part,
            planned,
            program,
            frame,
            lowered,
            motion: &motion,
            tools: &tools,
            published: None,
            posted: None,
            labels: None,
            identity: None,
            complete: inspection_complete && program.omitted.values().all(Vec::is_empty),
            prior,
        }
        .source(canceled, None)?;
        Ok(Self {
            source: Some(source),
            inspection_complete,
            inspection_deflection_mm: part.mesh["deflection_mm"]
                .as_f64()
                .filter(|&value| value > 0. && value.is_finite()),
            inspection: match handover {
                Some((prior, transform)) if transferred => {
                    inspection::Source::remount(&prior, transform)
                }
                Some(_) => None,
                None => blank.and_then(|shape| {
                    inspection::Source::blank(
                        shape,
                        frame,
                        previous_program(planned, setup_id).is_some(),
                    )
                }),
            },
            volume_key,
            stock,
            motion,
            machine,
            tools,
            ops,
            transferred,
        })
    }
}

/// What one sweep of a setup's motion through its stock needs.
struct StockSweep<'a> {
    part: &'a Part,
    planned: &'a Planned,
    program: &'a SetupProgram,
    lowered: &'a LoweredSetup,
    frame: Frame,
    machine: &'a dyn Kinematics,
    /// The setup's stock box in its work frame.
    stock_box: ([f64; 3], [f64; 3]),
    /// The part in the setup's work frame.
    simulation_mesh: &'a chipwise_dexel::part::PartMesh,
    tolerance: f64,
    /// The stock the setup before this one left, in this setup's frame.
    transfer: Option<StockTransfer<'a>>,
    canceled: &'a AtomicBool,
}

/// What the sweep of a setup's motion takes besides the motion: the tools
/// bound to it, the cuts into the part that the planner authorized, and the
/// blank.
type SweepInputs = (Vec<Tool>, Option<RemovalAuthorization>, StockShape);

impl StockSweep<'_> {
    fn inputs(&self, motion: &mut MotionProgram) -> Result<SweepInputs, ReplayError> {
        let &Self {
            part,
            planned,
            program,
            lowered,
            frame,
            stock_box: (min, max),
            ..
        } = self;
        let tools = playback::bind_tools(motion, simulation_tools(lowered)?)?;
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
            // The answers follow from the frame and each operation's volumes.
            let key = chipwise_cam::traces::input_key(&(frame.origin, frame.rows, &volumes));
            let removal = RemovalAuthorization::distance(move |op, point| {
                volumes
                    .get(op)
                    .and_then(Option::as_ref)
                    .map_or(f64::INFINITY, |volumes| {
                        volumes.deviation_distance(frame.model(point).into())
                    })
            });
            Some(match key {
                Some(key) => removal.keyed(key),
                None => removal,
            })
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
        Ok((tools, removal, stock_shape))
    }

    /// Presets inherit transferred grids. An explicit pitch also applies
    /// when the new setup rotates the grid off its original axes.
    fn settings(&self, shape: StockShape) -> Result<Settings, String> {
        use chipwise_cam::StockAccuracy;
        use chipwise_dexel::stock::{Grid, default_spacing};
        let spacing = match self.planned.job.stock_accuracy {
            StockAccuracy::Custom(mm) => {
                let (min, max) = match &self.transfer {
                    Some(transfer) => transfer.bounds(),
                    None => shape.bounds()?,
                };
                // Reject impractical requests before allocating rays or sweeping.
                Grid::new(min, max, mm)?;
                Some(mm)
            }
            StockAccuracy::Normal => None,
            _ if self.transfer.is_some() => None,
            accuracy => {
                let (min, max) = shape.bounds()?;
                let longest = (0..3).map(|i| max[i] - min[i]).fold(0.0, f64::max);
                Some(accuracy.spacing_mm(default_spacing(longest)))
            }
        };
        Ok(Settings {
            spacing,
            finish_tolerance: self.tolerance,
        })
    }

    /// Sweep the motion through the setup's stock, from the blank or from
    /// the stock handed over, and judge what is left against the part.
    fn judge(
        self,
        motion: &mut MotionProgram,
        decoded: Option<[u8; 32]>,
        memo: Option<&ReplayMemo>,
    ) -> Result<(Vec<Tool>, Arc<Simulation>), ReplayError> {
        let (tools, removal, stock_shape) = self.inputs(motion)?;
        let settings = self.settings(stock_shape)?;
        let located = |error| {
            sweep_error(
                error,
                &self.program.setup,
                &self.lowered.lowering.lowered.ops,
                &motion.moves,
            )
        };
        if self.transfer.is_none()
            && let chipwise_cam::Stock::Mesh { mesh, .. } = &self.planned.job.stock
        {
            let body = mesh.part_mesh(|point| self.frame.work(point))?;
            let stock = chipwise_sim::verdict::simulate_from_with_removal_until(
                self.machine,
                &motion.moves,
                chipwise_dexel::stock::StockSource::Mesh(&body),
                &tools,
                Some(self.simulation_mesh),
                settings,
                removal,
                self.canceled,
            )
            .map_err(located)?;
            return Ok((tools, Arc::new(stock)));
        }
        let key =
            decoded.and_then(|decoded| self.key(decoded, &tools, &removal, stock_shape, settings));
        let stock = sweeps::get_or_build(memo.map(|m| &m.judged), key, self.canceled, || {
            simulate_with_tiles(
                self.machine,
                &motion.moves,
                stock_shape,
                &tools,
                Some(self.simulation_mesh),
                settings,
                self.transfer,
                removal,
                self.canceled,
                memo.map(|memo| &memo.tiles as &dyn chipwise_dexel::stock::ReplayTileStore),
                memo.map(|memo| &memo.verdicts as &dyn chipwise_sim::verdict::VerdictStore),
            )
        })
        .map_err(located)?;
        Ok((tools, stock))
    }

    /// The same sweep for a view, with nothing judged.
    fn play(
        self,
        motion: &mut MotionProgram,
        memo: Option<&ReplayMemo>,
    ) -> Result<sweeps::Played, ReplayError> {
        let (tools, removal, stock_shape) = self.inputs(motion)?;
        let settings = self.settings(stock_shape)?;
        let located = |error| {
            sweep_error(
                error,
                &self.program.setup,
                &self.lowered.lowering.lowered.ops,
                &motion.moves,
            )
        };
        let ordered = sweeps::ordered(&motion.moves).collect::<Vec<_>>();
        let moves = |ordered: Vec<sweeps::Ordered>| {
            ordered
                .into_iter()
                .enumerate()
                .map(|(index, command)| command.at(index))
                .collect::<Vec<_>>()
        };
        if self.transfer.is_none()
            && let chipwise_cam::Stock::Mesh { mesh, .. } = &self.planned.job.stock
        {
            let body = mesh.part_mesh(|point| self.frame.work(point))?;
            let stock = chipwise_sim::verdict::sweep_from_with_removal_until(
                self.machine,
                &moves(ordered),
                chipwise_dexel::stock::StockSource::Mesh(&body),
                &tools,
                Some(self.simulation_mesh),
                settings,
                removal,
                self.canceled,
            )
            .map_err(located)?;
            return Ok(sweeps::Played {
                tools,
                stock: Arc::new(stock),
                volume_key: None,
                blank: None,
            });
        }
        let key = memo.and_then(|_| {
            self.key(
                chipwise_cam::traces::input_key(&ordered)?,
                &tools,
                &removal,
                stock_shape,
                settings,
            )
        });
        let blank = self.transfer.is_none().then_some(stock_shape);
        let stock = sweeps::get_or_build(memo.map(|m| &m.played), key, self.canceled, || {
            let moves = moves(ordered);
            sweep_with_tiles(
                self.machine,
                &moves,
                stock_shape,
                &tools,
                Some(self.simulation_mesh),
                settings,
                self.transfer,
                removal,
                self.canceled,
                memo.map(|memo| &memo.tiles as &dyn chipwise_dexel::stock::ReplayTileStore),
            )
        })
        .map_err(located)?;
        Ok(sweeps::Played {
            tools,
            stock,
            volume_key: key,
            blank,
        })
    }
}

/// The planned motion in the setup work frame, for a setup the post refused.
fn lowered_motion(playback: &PlaybackProgram, frame: &Frame) -> MotionProgram {
    let lowered = &playback.setup;
    MotionProgram {
        tools: lowered
            .lowering
            .lowered
            .tools
            .iter()
            .map(|tool| lowered.assignments[&tool.id.0].number)
            .collect(),
        total: playback.total_s(),
        timing: playback.timing(),
        ..work_motion(
            playback.lowered(),
            playback.moves(),
            &lowered.lowering.machine,
            frame,
        )
    }
}

/// Lowered moves on their playback clock in the setup work frame, with the
/// winding of each of `machine`'s rotaries over them.
fn work_motion<'a>(
    lowering: &chipwise_kinematics::Lowered,
    moves: impl Iterator<Item = (&'a chipwise_kinematics::TcpMove, f64, f64)>,
    machine: &chipwise_kinematics::MachineModel,
    frame: &Frame,
) -> MotionProgram {
    // Lowered rotaries are machine angles: the frame moves only XYZ.
    let rotaries = || machine.rotaries().iter().map(|axis| axis.name);
    let mut program = MotionProgram {
        moves: Vec::new(),
        tools: Vec::new(),
        findings: Vec::new(),
        total: 0.0,
        timing: Timing::Feed,
        max_tip_feed_ratio: 1.0,
        winding_turns_by_axis: chipwise_sim::motion::unwound(rotaries()),
    };
    let mut active_wear = false;
    program.moves = moves
        .flat_map(|(motion, start, duration)| {
            program.record_winding(rotaries(), &motion.from, &motion.to);
            let mut compensated = active_wear;
            if let Some(tag) = &motion.tag {
                compensated |= tag.compensation != chipwise_toolpath::CompensationSide::Off;
                if let Some(change) = tag.wear {
                    compensated = true;
                    active_wear = change != chipwise_toolpath::CompensationChange::Off;
                }
            }
            lowered::timed_source_moves(lowering, motion, start, duration).map(
                move |mut movement| {
                    movement.controller_compensated = compensated;
                    movement.chip_clearance =
                        motion.tag.as_ref().is_some_and(|tag| tag.chip_clearance);
                    movement
                },
            )
        })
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
        .collect::<Vec<_>>();
    program
}

/// Decoder warnings a host lists beside what blocks the program: the ones a
/// machinist can do something about. The rest describe the program text or
/// the replay's own estimates, and a command-line report keeps them.
const LISTED_WARNINGS: [&str; 1] = [
    // The tip moves faster over the part than the feed that was planned.
    "controller.tip_feed",
];

/// Whether a decoder finding belongs in a host's list (#153). An error
/// always does, and so does a doubt the replay could not settle: it no
/// longer blocks, so the list is the only place it shows. This is a choice
/// about noise: a warning never blocks.
fn listed(finding: &Finding) -> bool {
    finding.severity == Severity::Error
        || finding.class == Class::Inconclusive
        || LISTED_WARNINGS.contains(&finding.code.as_str())
}

/// The tip feed a lowered item was planned at, in mm/min, when it is one
/// fed move. A rapid has none; a cycle or reposition is several moves.
fn planned_feed(item: &LoweredItem) -> Option<f64> {
    let LoweredItem::Move(movement) = item else {
        return None;
    };
    movement.tip_feed_mm_min()
}

/// A setup lowered so that it can be viewed, and what that took.
struct Viewable {
    playback: PlaybackProgram,
    /// Why the setup cannot run as planned, one finding for each failure.
    findings: Vec<Finding>,
    /// The operations left out, each with the id of the finding that says
    /// why.
    left_out: Vec<(String, String)>,
}

/// Lower a setup so that it can be viewed, whatever in it cannot be run.
///
/// `failure` is why posting the setup failed, when that was tried first.
/// Each failure becomes a finding on its own toolpath. A move that hits a
/// machine body or cannot reposition keeps its nominal motion; a toolpath
/// that cannot be lowered at all is left out and the rest of the setup is
/// lowered without it.
fn lower_for_view(
    part: &Part,
    planned: &Planned,
    program: &SetupProgram,
    failure: Option<ChainError>,
    canceled: &AtomicBool,
    memo: Option<&ReplayMemo>,
) -> Result<Viewable, ReplayError> {
    let mut findings = Vec::<Finding>::new();
    let mut left_out = Vec::new();
    let mut program = std::borrow::Cow::Borrowed(program);
    let mut preview = false;
    let replay = failure.is_some();
    let mut posting = replay;
    let mut failure = failure;
    loop {
        if let Some(error) = failure.take() {
            if canceled.load(Ordering::Relaxed) {
                return Err(ReplayError::Canceled);
            }
            let failed = match &error {
                ChainError::Lowering(lowering) => lowering.operation(),
                _ => None,
            };
            // The planner already lists a retained collision where it is;
            // the post's refusal of that setup adds nothing.
            let planned_collision = posting
                && matches!(error, ChainError::Input(_))
                && has_collision(planned, &program.setup);
            let finding = post::failure_finding(&error, &program);
            let cause = finding.id();
            if !planned_collision && !findings.iter().any(|known| known.id() == cause) {
                findings.push(finding.clone());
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
                // Keep the refusal and show nominal motion only. Replay must
                // inspect the same obstruction, e.g. a rapid crossing stock
                // which an omitted predecessor would have cleared.
                (ChainError::Stock(error), _)
                    if !preview
                        && matches!(
                            error.link_refusal,
                            Some(chipwise_camcore::pipeline::LinkRefusal::StockMotion { .. })
                        ) =>
                {
                    preview = true
                }
                (ChainError::Lowering(_), Some(index)) if index < program.toolpaths.len() => {
                    let subset = program.to_mut();
                    let path = subset.toolpaths.remove(index);
                    // A recorded handoff downstream of an omission includes
                    // material removal no longer present in the program.
                    subset.incoming_stock.remove(&path.op.0);
                    for later in &subset.toolpaths[index..] {
                        subset.incoming_stock.remove(&later.op.0);
                    }
                    // Even if a previous refusal led to nominal playback,
                    // attempt the changed subset with checks enabled first.
                    preview = false;
                    left_out.push((path.op.0, cause));
                    if program.toolpaths.is_empty() {
                        return Err(ReplayError::NothingToReplay { findings });
                    }
                }
                // Nothing to leave out: the failure is the setup's.
                _ => return Err(ReplayError::Failed(Box::new(finding))),
            }
        }
        posting = false;
        let playback = if replay {
            // A failed post is checked on its fallback lowering, independently
            // of the controller estimate used for the viewer.
            let lowered = if preview {
                LoweredSetup::build_preview(part, planned, &program, Some(canceled), memo)
            } else if let Some(memo) = memo {
                LoweredSetup::build_remembering(part, planned, &program, Some(canceled), memo)
            } else {
                LoweredSetup::build(part, planned, &program, Some(canceled))
            };
            lowered.map(|setup| PlaybackProgram {
                setup,
                controller: None,
            })
        } else {
            PlaybackProgram::build(part, planned, &program, Some(canceled), memo, preview)
        };
        match playback {
            Ok(playback) => {
                return Ok(Viewable {
                    playback,
                    findings,
                    left_out,
                });
            }
            Err(error) => failure = Some(error),
        }
    }
}

/// Accuracy of the fixture sweep, in millimetres. A program is planned
/// millimetres clear of its fixtures, so this resolves any real contact.
const CLEARANCE_TOLERANCE_MM: f64 = 0.01;
/// Longest chord a curved or turning move is cut into for the fixture sweep.
const CLEARANCE_CHORD_MM: f64 = 2.0;

/// Check the program's motion against the setup's fixtures, with every tool
/// assembly. Each operation answers to the fixtures in place while it runs,
/// with the clearance the setup asks for.
pub fn fixture_findings(
    lowered: &LoweredSetup,
    machine: &dyn Kinematics,
    motion: &MotionProgram,
    frame: &Frame,
    context: &Context<'_>,
    canceled: &AtomicBool,
) -> Result<Vec<Finding>, String> {
    let to_part = |pose: Pose| Pose {
        tip: frame.model(pose.tip),
        axis: frame.model_direction(pose.axis),
    };
    let assemblies = tool_assemblies(lowered, motion);
    let mut findings = Vec::new();
    if !lowered.fixtures.is_empty() {
        // The setup's stated clearance from its fixtures is part of the
        // claim checked, not only touching.
        let options = SweepOptions {
            tolerance: CLEARANCE_TOLERANCE_MM,
            required_margin: lowered.fixture_clearance_mm,
            ..SweepOptions::default()
        };
        for (tool, assembly) in assemblies.iter().enumerate() {
            let Some(assembly) = assembly else {
                continue;
            };
            if canceled.load(Ordering::Relaxed) {
                return Err(SUPERSEDED.into());
            }
            let chords =
                clearance::chords(machine, &motion.moves, tool, CLEARANCE_CHORD_MM, &to_part)?;
            let contacts = fixtures::sweep(
                &lowered.fixtures,
                assembly,
                &chords,
                options,
                frame,
                context.ops,
                canceled,
            )?;
            findings.extend(clearance::fixture_findings(&chords, &contacts, context));
        }
    }
    Ok(findings)
}

/// Check every tool's motion against the finished part with the exact
/// contact sweep, which does not depend on the stock's ray spacing (#138).
/// Retry uncertain chords with the operation's authorized cuts in the scene.
/// A move the sweep still cannot certify is an inconclusive finding.
#[allow(clippy::too_many_arguments)]
fn part_findings(
    part: &chipwise_geom::TriMesh,
    authorized: Option<&BTreeMap<String, chipwise_geom::removal::RemovalVolumes>>,
    lowered: &LoweredSetup,
    machine: &dyn Kinematics,
    motion: &MotionProgram,
    frame: &Frame,
    context: &Context<'_>,
    memo: Option<&GougeMemo>,
    canceled: &AtomicBool,
) -> Result<Vec<Finding>, String> {
    let superseded = || "Simulation revision was superseded".to_owned();
    let to_part = |pose: Pose| Pose {
        tip: frame.model(pose.tip),
        axis: frame.model_direction(pose.axis),
    };
    let scene = clearance::PartScene::new(part).map_err(|error| error.to_string())?;
    let mut findings = Vec::new();
    for (tool, assembly) in tool_assemblies(lowered, motion).into_iter().enumerate() {
        let Some(assembly) = assembly else {
            continue;
        };
        if canceled.load(Ordering::Relaxed) {
            return Err(superseded());
        }
        let chords = clearance::chords(machine, &motion.moves, tool, CLEARANCE_CHORD_MM, &to_part)?;
        let mut gouges = scene
            .sweep(assembly, &chords, context.tolerance, memo)
            .map_err(|error| error.to_string())?;
        if let Some(authorized) = authorized {
            gouges = clearance::apply_authorized_removal(
                part, assembly, &chords, gouges, authorized, context,
            )
            .map_err(|error| error.to_string())?;
        }
        findings.extend(clearance::gouge_findings(&chords, &gouges, context));
    }
    Ok(findings)
}

/// The assembly behind each replay tool index.
fn tool_assemblies<'a>(
    lowered: &'a LoweredSetup,
    motion: &MotionProgram,
) -> Vec<Option<&'a chipwise_cutter::Assembly>> {
    motion
        .tools
        .iter()
        .map(|number| {
            lowered
                .assignments
                .iter()
                .find(|(_, assignment)| assignment.number == *number)
                .and_then(|(id, _)| lowered.assemblies.get(id))
        })
        .collect()
}

/// Check the decoded program against the bodies the stock sweep does not
/// model: the setup's fixtures, with every tool assembly, and the machine's
/// own bodies against the part, the fixtures and the blank. One machine
/// finding is reported per separate contact. `memo` spares the part sweep
/// the chords it has answered before.
#[allow(clippy::too_many_arguments)]
pub fn clearance_findings(
    part: &Part,
    planned: &Planned,
    lowered: &LoweredSetup,
    machine: &dyn Kinematics,
    motion: &MotionProgram,
    frame: &Frame,
    context: &Context<'_>,
    memo: Option<&GougeMemo>,
    canceled: &AtomicBool,
) -> Result<Vec<Finding>, String> {
    let findings = fixture_findings(lowered, machine, motion, frame, context, canceled)?;
    let geometry = ProgramGeometry::new(part, &planned.job)?;
    let program = planned
        .programs
        .iter()
        .find(|program| Some(program.setup.as_str()) == context.setup);
    checks::Query {
        lowered,
        machine,
        motion,
        frame,
        context,
        removal: program.map(|program| &program.authorized_removal),
        entry: program.and_then(|program| program.entry_stock.as_ref()),
        stretches: &[],
    }
    .finish(&geometry.part, &geometry.stock, memo, canceled, findings)
}

/// One finding per contact: a run of consecutive colliding moves in one
/// operation against one body is one contact, located where it starts. A
/// later, separate contact in the same operation is listed too (#154).
fn separate_contacts(per_move: Vec<(Option<usize>, Option<Finding>)>) -> Vec<Finding> {
    let mut contact = None;
    let mut findings = Vec::new();
    for (op, finding) in per_move {
        let Some(finding) = finding else {
            contact = None;
            continue;
        };
        let run = Some((op, finding.body.clone()));
        if run != contact {
            findings.push(finding);
        }
        contact = run;
    }
    findings
}

/// When the replay reaches the place a finding names in an operation's
/// canonical motion: that move's start, else the start of the operation.
/// Warnings where the post leaves corner rounding to the controller and it
/// could not be shown clear: each located operation on its own line, and one
/// line for a cause no operation locates.
fn blend_findings(setup: &str, unchecked: &[tcp::UncheckedBlend]) -> Vec<Finding> {
    let finding = |op: Option<&str>, at: Option<[f64; 3]>, reason: &str| Finding {
        setup: Some(setup.to_owned()),
        op: op.map(str::to_owned),
        at: at.map(|xyz| At {
            frame: chipwise_finding::Frame::Part,
            xyz,
        }),
        detail: Some(format!("Controller corner blending is unchecked: {reason}")),
        ..Finding::new(
            Code::scoped(code::POST, "blend_unchecked"),
            Class::Unsupported,
            Severity::Warning,
        )
    };
    let mut findings: Vec<_> = unchecked
        .iter()
        .filter(|blend| blend.at.is_some())
        .map(|blend| finding(Some(&blend.operation), blend.at, &blend.reason))
        .collect();
    let mut reasons: Vec<&str> = unchecked
        .iter()
        .filter(|blend| blend.at.is_none())
        .map(|blend| blend.reason.as_str())
        .collect();
    reasons.dedup();
    findings.extend(
        reasons
            .into_iter()
            .map(|reason| finding(None, None, reason)),
    );
    findings
}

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

pub fn simulation_tools(lowered: &LoweredSetup) -> Result<BTreeMap<u32, Tool>, String> {
    lowered
        .definitions
        .iter()
        .map(|(id, definition)| {
            let number = lowered.assignments[id].number;
            let tool =
                Tool::from_definition(number, definition, lowered.library.holder_for(definition))?;
            Ok((number, tool))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use chipwise_finding::{Body, Class, Code, Finding, Severity, code};
    use chipwise_post::tcp;
    use chipwise_verify::clearance::MACHINE_COLLISION;

    use super::{blend_findings, listed, program_completed, separate_contacts};

    #[test]
    fn sweep_budget_reports_the_current_lowered_operation_and_posted_line() {
        use chipwise_sim::motion::{JointMove, MoveKind, MoveSource};
        let mut movement = JointMove::new(MoveKind::Linear, [0.0; 6], [1.0; 6], 9.5, 10.0);
        movement.op = Some(1);
        movement.line = 853;
        movement.source = Some(MoveSource { span: 5, index: 7 });
        let ops = ["face", "rotary"].map(|id| chipwise_toolpath::OpId(id.into()));
        let error = super::SweepError {
            motion: Some(0),
            cause: super::SweepCause::Budget,
            message: "words nobody reads".into(),
        };
        let super::ReplayError::Failed(finding) =
            super::sweep_error(error, "setup", &ops, &[movement])
        else {
            panic!("missing sweep finding")
        };
        assert_eq!(finding.code, code::SWEEP_BUDGET);
        assert_eq!(finding.class, Class::Inconclusive);
        assert!(finding.blocks_post());
        assert_eq!(
            finding.limit,
            Some(chipwise_dexel::stock::MAX_SWEEPS as f64)
        );
        assert_eq!(finding.setup.as_deref(), Some("setup"));
        assert_eq!(finding.op.as_deref(), Some("rotary"));
        assert_eq!(finding.line, Some(853));
        assert_eq!(finding.source.unwrap().index, 7);
        assert_eq!(finding.t, Some(9.5));
        assert!(finding.detail.is_none());
    }

    /// A sweep that fails for another reason, or at no known move, is the
    /// setup's unavailable replay with the kernel's words as its detail and
    /// no invented place or time.
    #[test]
    fn a_sweep_failure_without_a_move_is_typed_and_unlocated() {
        let ops = [chipwise_toolpath::OpId("face".into())];
        for (motion, cause) in [
            (None, super::SweepCause::Budget),
            (Some(4), super::SweepCause::Failed),
        ] {
            let error = super::SweepError {
                motion,
                cause,
                message: "kernel words".into(),
            };
            let super::ReplayError::Failed(finding) = super::sweep_error(error, "top", &ops, &[])
            else {
                panic!("missing sweep finding")
            };
            let expected = match cause {
                super::SweepCause::Budget => code::SWEEP_BUDGET,
                super::SweepCause::Failed => code::UNAVAILABLE,
            };
            assert_eq!(finding.code, expected);
            assert_eq!(finding.setup.as_deref(), Some("top"));
            assert_eq!(
                (finding.op.as_ref(), finding.line, finding.t),
                (None, None, None)
            );
            assert!(finding.blocks_post());
        }
    }

    /// Whatever words a stage stopped with, an error made after the host
    /// canceled is the cancellation; otherwise it is a finding on the setup
    /// that keeps a setup a layer already named.
    #[test]
    fn an_error_is_settled_by_the_cancel_flag_and_not_by_its_words() {
        use std::sync::atomic::AtomicBool;

        use super::{ReplayError, SUPERSEDED};
        let settled =
            |error: ReplayError, canceled: bool| error.settled("top", &AtomicBool::new(canceled));
        assert!(matches!(
            settled("Stock simulation canceled".into(), true),
            ReplayError::Canceled
        ));
        assert!(matches!(
            settled(ReplayError::NothingToReplay { findings: vec![] }, true),
            ReplayError::Canceled
        ));
        // The sentence a stage says on cancellation is only words.
        let ReplayError::Failed(finding) = settled(SUPERSEDED.into(), false) else {
            panic!("an uncanceled error is a finding")
        };
        assert_eq!(finding.code, code::UNAVAILABLE);
        assert_eq!(finding.setup.as_deref(), Some("top"));
        assert_eq!(finding.detail.as_deref(), Some(SUPERSEDED));
        let named = ReplayError::Failed(Box::new(Finding {
            setup: Some("bottom".into()),
            ..super::unavailable("x")
        }));
        let ReplayError::Failed(finding) = settled(named, false) else {
            panic!("an uncanceled error is a finding")
        };
        assert_eq!(finding.setup.as_deref(), Some("bottom"));
    }

    #[test]
    fn unchecked_blends_are_one_line_per_located_operation_and_per_cause() {
        let unchecked = |operation: &str, at, reason: &str| tcp::UncheckedBlend {
            operation: operation.into(),
            at,
            reason: reason.into(),
        };
        let findings = blend_findings(
            "top",
            &[
                unchecked(
                    "op-a",
                    Some([1.0, 2.0, 3.0]),
                    "corners could reach the part",
                ),
                unchecked(
                    "op-b",
                    None,
                    "the controller blends without a path tolerance",
                ),
                unchecked(
                    "op-c",
                    None,
                    "the controller blends without a path tolerance",
                ),
            ],
        );
        assert_eq!(findings.len(), 2);
        assert_eq!(findings[0].op.as_deref(), Some("op-a"));
        assert_eq!(findings[0].at.unwrap().xyz, [1.0, 2.0, 3.0]);
        assert_eq!(findings[0].severity, Severity::Warning);
        assert_eq!(findings[0].code.as_str(), "post.blend_unchecked");
        assert_eq!((findings[1].op.as_deref(), findings[1].at), (None, None));
        assert!(
            findings[1]
                .detail
                .as_deref()
                .unwrap()
                .ends_with("without a path tolerance")
        );
    }

    /// From #153: a host lists every decoder error, and of its warnings
    /// only the ones a machinist can act on.
    #[test]
    fn only_decoder_warnings_a_machinist_can_act_on_are_listed() {
        let decoder = |name: &str, severity| {
            Finding::new(
                Code::scoped(code::CONTROLLER, name),
                Class::Unsupported,
                severity,
            )
        };
        assert!(listed(&decoder("tip_feed", Severity::Warning)));
        for name in [
            "tcp_singularity",
            "feed_per_rev_missing_spindle",
            "missing_percent_delimiter",
            "tapping_reversal_overtravel",
            "cut_before_tool_length_offset",
        ] {
            assert!(!listed(&decoder(name, Severity::Warning)), "{name}");
            assert!(listed(&decoder(name, Severity::Error)), "{name}");
        }
        // A blend the replay cannot bound is a warning now, and still listed.
        let doubt = Finding::new(
            Code::scoped(code::CONTROLLER, "unbounded_blend"),
            Class::Inconclusive,
            Severity::Warning,
        );
        assert!(listed(&doubt));
    }

    /// From #154: a run of colliding moves against one body is one contact,
    /// and a later separate contact in the same operation is listed too.
    #[test]
    fn each_separate_machine_contact_is_listed_once() {
        let hit = |line: usize, body: &str| {
            Some(Finding {
                line: Some(line),
                body: Some(Body::Machine(body.into())),
                ..Finding::new(MACHINE_COLLISION, Class::Collision, Severity::Error)
            })
        };
        let lines: Vec<_> = separate_contacts(vec![
            (Some(0), hit(1, "Head")),
            (Some(0), hit(2, "Head")),
            (Some(0), None),
            (Some(0), hit(4, "Head")),
            (Some(0), hit(5, "Table")),
            (Some(1), hit(6, "Table")),
        ])
        .iter()
        .map(|finding| finding.line.unwrap())
        .collect();
        assert_eq!(lines, [1, 4, 5, 6]);
    }

    /// From #516: a setup the post refused reports the machine winding of
    /// each lowered rotary, whatever it is named, as a decoded program does.
    /// The work frame moves only XYZ, so it leaves the angles alone.
    #[test]
    fn refused_setup_reports_the_machine_winding_of_its_lowered_rotaries() {
        use chipwise_geom::{Point3, Unit3, Vec3};
        use chipwise_kinematics::{JointName, LowerOptions, Setup, lower, profiles};
        use chipwise_toolpath::{
            Feed, InterpRule, MoveKind, OpId, PoseSample, Span, ToolId, Toolpath,
        };

        // A quarter turn about Z about a shifted origin.
        let frame = super::Frame {
            origin: [5., -3., 2.],
            rows: [[0., 1., 0.], [-1., 0., 0.], [0., 0., 1.]],
        };
        // Tilt `tilt` by 20 degrees and turn C through `degrees` from zero
        // while the tip creeps along X.
        let run = |name: &str, tilt: Option<JointName>, degrees: f64| {
            let machine = profiles::named(name).unwrap();
            let mut start = [0.; 6];
            if let Some(tilt) = tilt {
                start[tilt.index()] = 20.;
            }
            let setup = Setup {
                start_joints: Some(start),
                work_offset: Some([0.; 3]),
                gauge_lengths: [("ball".to_owned(), 0.)].into(),
                ..Setup::default()
            };
            let kinematics = machine.kinematics(&setup).unwrap();
            let steps = ((degrees.abs() / 5.).round() as usize).max(10);
            let samples = (0..=steps)
                .map(|i| {
                    let mut joints = start;
                    joints[JointName::C.index()] = degrees * i as f64 / steps as f64;
                    let axis = Vec3::from_array(kinematics.forward(joints).axis);
                    PoseSample {
                        tip: Point3::new(i as f64 / 5., 0., 0.),
                        axis: Unit3::new(axis).unwrap(),
                        kind: MoveKind::Cut,
                        feed: Feed::PerMinute(500.),
                        contact: None,
                        tag: Default::default(),
                    }
                })
                .collect();
            let path = Toolpath {
                op: OpId("wind".into()),
                tool: ToolId("ball".into()),
                spans: vec![Span::Simultaneous {
                    samples,
                    rule: InterpRule::TipLinearAxisSlerp,
                }],
                tolerance: Default::default(),
            };
            let lowered = lower(&[path], &machine, &setup, &LowerOptions::default(), None)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            let scheduled = lowered
                .moves()
                .map(|motion| (motion, motion.start_s, motion.achievable_duration_s()));
            let motion = super::work_motion(&lowered, scheduled, &machine, &frame);
            assert_eq!(motion.moves.len(), lowered.moves().count(), "{name}");
            assert!(!motion.moves.is_empty(), "{name}");
            for (work, planned) in motion.moves.iter().zip(lowered.moves()) {
                for (work, planned) in [(work.from, planned.from), (work.to, planned.to)] {
                    let [x, y, z, ..] = planned;
                    assert_eq!(work[..3], frame.work([x, y, z]), "{name}");
                    assert_eq!(work[3..], planned[3..], "{name}");
                }
            }
            // The lowering's own record of the largest angle, in degrees,
            // agrees: its start and end are move endpoints here.
            assert_eq!(
                lowered.max_winding_deg.len(),
                motion.winding_turns_by_axis.len(),
                "{name}"
            );
            for (axis, degrees) in &lowered.max_winding_deg {
                let turns = motion.winding_turns_by_axis[axis.to_ascii_lowercase().as_str()];
                assert!((turns - degrees / 360.).abs() < 1e-9, "{name} {axis}");
            }
            motion
        };

        for (name, tilt, degrees, expected) in [
            (
                "xyzac-table-table",
                Some(JointName::A),
                540.,
                &[("a", 20. / 360.), ("c", 1.5)][..],
            ),
            // A head B and a table C, wound the other way.
            (
                "xyzbc-head-table",
                Some(JointName::B),
                -900.,
                &[("b", 20. / 360.), ("c", 2.5)][..],
            ),
            ("xyz", None, 0., &[][..]),
        ] {
            let motion = run(name, tilt, degrees);
            let reported: Vec<_> = motion.winding_turns_by_axis.keys().copied().collect();
            let axes: Vec<_> = expected.iter().map(|(axis, _)| *axis).collect();
            assert_eq!(reported, axes, "{name}");
            for (axis, turns) in expected {
                let reported = motion.winding_turns_by_axis[axis];
                assert!((reported - turns).abs() < 1e-9, "{name} {axis}: {reported}");
            }
            let largest = expected.iter().map(|(_, turns)| *turns).fold(0., f64::max);
            assert!((motion.winding_turns() - largest).abs() < 1e-9, "{name}");
        }
    }

    #[test]
    fn stopped_posted_program_cannot_establish_complete_stock() {
        let stop = Finding::new(
            Code::scoped(code::CONTROLLER, "unbounded_blend"),
            Class::Inconclusive,
            Severity::Warning,
        );
        assert!(!stop.blocks_post());
        assert!(!program_completed(Some("posted"), [&stop].into_iter()));
        assert!(program_completed(Some("posted"), std::iter::empty()));
    }
}
