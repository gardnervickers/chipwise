//! The standard planning, machine lowering and TCP posting chain.
//!
//! The app plans, links, lowers and posts through this crate, and the gate runs the
//! same chain before its independent replay checks.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use chipwise_camcore::{
    axis::MachineAdmissible,
    link::{ContactPoseClearance, LinkOptions, StandardLinker, lowering_clearance},
    pipeline::{
        self, CancellationToken, LazyStockDistance, MachineObstacles, OpInput, PlanEnv, PlanError,
        PlanErrorKind, PlanOptions, PoseObstacles, Stage as PlanStage,
    },
};
use chipwise_contact::{ClearanceScene, ContactBackend, ObstacleKind};
use chipwise_cutter::Assembly;
use chipwise_geom::{
    Bvh, Curve3, Point3, TriMesh, Unit3, removal::RemovalVolumes, tolerance::ToleranceBudget,
};
use chipwise_kinematics::{
    LowerOptions, Lowered, MachineGeometry, MachineModel, PoseClearance, Setup, TcpMotion,
    lower::Floor,
};
use chipwise_post::{WorkOffset, tcp};
use chipwise_stockview::StockView;
use chipwise_toolpath::{Span, Toolpath, ValidateOptions};

pub mod capabilities;
mod execution;
pub use execution::*;
mod finalize;
pub use finalize::{OperationStart, ValidatedToolpath, finalize_operation};
mod publication;
pub use publication::{BoundaryError, BoundaryInsertion, ValidatedPaths};

/// Ordered stages of the chain and of the checks that follow it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    /// Resolve inputs and prepare the planning scene.
    Configure,
    /// Generate and resolve cutting passes.
    Plan,
    /// Link resolved passes using the standard linker.
    Link,
    /// Validate the canonical toolpath.
    Validate,
    /// Lower through the selected machine, with reposition clearance.
    Lower,
    /// Emit checked TCP G-code.
    Post,
    /// Independently decode the posted text for simulation. Checks only.
    Parse,
    /// Replay decoded motion against the stock and fixtures.
    Simulate,
    /// Measure the stock and motion and evaluate the acceptance gates.
    Verify,
    /// Repeat the complete run and compare posted bytes. Checks only.
    Determinism,
}

/// A failed stage and its diagnostic.
#[derive(Debug)]
pub struct Failure {
    /// Stage that could not complete or did not meet its gates.
    pub stage: Stage,
    /// Underlying machine, framework or oracle diagnostic.
    pub detail: String,
    /// Original pipeline diagnostic, including its part-frame witness.
    pub plan_error: Option<Box<PlanError>>,
    /// Located planning, lowering or posting diagnostic, when execution failed.
    pub finding: Option<Box<chipwise_finding::Finding>>,
}

fn execution_failure(stage: Stage, error: ChainError) -> Failure {
    Failure {
        finding: Some(Box::new(error.finding())),
        ..failure(stage, error)
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.stage, self.detail)
    }
}

impl std::error::Error for Failure {}

/// Arc counts at the boundaries where intent can be lost.
#[derive(Debug, Clone, Copy, Default)]
pub struct ArcCounts {
    /// Constant-axis canonical arcs and helices.
    pub canonical: usize,
    /// Lowered TCP arc primitives.
    pub lowered: usize,
    /// Explicit G2/G3 words in the emitted program.
    pub posted: usize,
}

/// A failure at a stage, with no pipeline diagnostic.
pub fn failure(stage: Stage, detail: impl fmt::Display) -> Failure {
    Failure {
        stage,
        detail: detail.to_string(),
        plan_error: None,
        finding: None,
    }
}

/// A fixture mesh in the part frame.
#[derive(Clone, Copy)]
pub struct FixtureMesh<'a> {
    /// Name used in clearance diagnostics.
    pub name: &'a str,
    /// Fixture geometry.
    pub mesh: &'a TriMesh,
    /// Required clearance from the fixture in millimetres.
    pub clearance_mm: f64,
    /// Size automatic full withdrawals to pass above this fixture. All
    /// fixtures still participate in collision checks on every motion.
    pub retract_over: bool,
}

/// Part-frame environment and machine configuration for one operation.
pub struct PlanInput<'a, 'scene> {
    /// Finished part mesh.
    pub part: &'scene TriMesh,
    /// Fixed fixtures to add to the part's clearance scene.
    pub fixtures: &'a [FixtureMesh<'scene>],
    /// Cutting and non-cutting tool geometry.
    pub assembly: &'a Assembly,
    /// Machine profile used to project admissible axes.
    pub machine: &'a MachineModel,
    /// Mounting and physical references for the job.
    pub setup: &'a Setup,
    /// Planning and validation tolerance budget.
    pub tolerance: ToleranceBudget,
    /// Incoming stock snapshot shared by the pattern and linker.
    pub stock: &'a dyn StockView,
    /// Entry, traversal and retract options for the standard linker.
    pub link_options: LinkOptions,
    /// Stops planning at the next check. The default never cancels.
    pub cancellation: CancellationToken,
}

/// One operation as planned and linked, before it is finished. The path
/// passed the planner's own validation and may be edited or joined with
/// another draft of the same operation; it carries no startup, which
/// [`Draft::finish`] adds once, checking the result under the limits the
/// draft was planned to.
pub struct Draft<'scene> {
    /// Canonical toolpath in the part frame, without a startup.
    pub path: Toolpath,
    /// Setup fixture IDs where planned cutting motion was trimmed.
    pub fixture_leftovers: Vec<String>,
    /// Collision responses taken on each resolved pass, by pass ID.
    pub avoidance: Vec<pipeline::Avoidance>,
    /// Cuts the linker left out of `path`.
    pub omitted: Vec<pipeline::OmittedCut>,
    /// Part and fixtures with the operation's allowance applied to the part.
    pub scene: ClearanceScene<'scene>,
    limits: ValidateOptions,
}

/// A finished operation: its path started as asked and checked under the
/// limits it was planned to, with the scene used for linking. It is read
/// only; plan a [`Draft`] to change it.
pub struct Planned<'scene> {
    path: ValidatedToolpath,
    fixture_leftovers: Vec<String>,
    avoidance: Vec<pipeline::Avoidance>,
    omitted: Vec<pipeline::OmittedCut>,
    scene: ClearanceScene<'scene>,
}

impl<'scene> Draft<'scene> {
    /// The limits the draft was planned to and is finished under.
    pub fn limits(&self) -> &ValidateOptions {
        &self.limits
    }

    /// Insert `start` once and check the path under [`Draft::limits`]: a
    /// structural check, not a clearance one. Pass `None` when the host
    /// posts no startup of its own. A refusal is located at the first
    /// error, with span numbers that count the startup, at
    /// [`Stage::Validate`].
    pub fn finish(self, start: Option<OperationStart>) -> Result<Planned<'scene>, Failure> {
        let Self {
            path,
            fixture_leftovers,
            avoidance,
            omitted,
            scene,
            limits,
        } = self;
        let op = path.op.clone();
        let path = finalize_operation(path, start, &limits).map_err(|errors| {
            let first = errors.first();
            let error = PlanError::new(
                &op,
                PlanStage::Validation,
                first.and_then(|error| error.location),
                PlanErrorKind::Validation,
                first.map_or_else(
                    || "Canonical toolpath validation failed.".into(),
                    ToString::to_string,
                ),
            );
            Failure {
                stage: Stage::Validate,
                detail: error.to_string(),
                finding: Some(Box::new(error.finding())),
                plan_error: Some(Box::new(error)),
            }
        })?;
        Ok(Planned {
            path,
            fixture_leftovers,
            avoidance,
            omitted,
            scene,
        })
    }
}

impl<'scene> Planned<'scene> {
    /// The finished path, startup included, with the limits it passed.
    pub fn path(&self) -> &ValidatedToolpath {
        &self.path
    }

    /// Hand the checked path to a program without copying its spans.
    pub fn into_path(self) -> ValidatedToolpath {
        self.path
    }

    /// Setup fixture IDs where planned cutting motion was trimmed.
    pub fn fixture_leftovers(&self) -> &[String] {
        &self.fixture_leftovers
    }

    /// Collision responses taken on each resolved pass, by pass ID. The
    /// startup carries no pass, so these name the same passes as the draft.
    pub fn avoidance(&self) -> &[pipeline::Avoidance] {
        &self.avoidance
    }

    /// Cuts the linker left out of the path.
    pub fn omitted(&self) -> &[pipeline::OmittedCut] {
        &self.omitted
    }

    /// Part and fixtures with the operation's allowance applied to the part.
    pub fn scene(&self) -> &ClearanceScene<'scene> {
        &self.scene
    }
}

/// Plan, link and finish one operation with the startup its host already
/// knows, `None` for a host that posts none. See [`draft_and_link`] and
/// [`Draft::finish`].
///
/// Reuse the returned scene and the incoming stock snapshot for lowering clearance.
/// Failures identify configuration, planning, linking or canonical validation.
pub fn plan_and_link<'scene>(
    operation: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
    start: Option<OperationStart>,
) -> Result<Planned<'scene>, Failure> {
    plan_and_link_with_backend(operation, input, ContactBackend::default(), start)
}

/// [`plan_and_link`] using the caller's contact backend.
pub fn plan_and_link_with_backend<'scene>(
    operation: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
    backend: ContactBackend,
    start: Option<OperationStart>,
) -> Result<Planned<'scene>, Failure> {
    draft_and_link_with_backend(operation, input, backend)?.finish(start)
}

/// Generate passes, resolve contact and tool axes, and link and validate one
/// operation as a [`Draft`], for a host that edits or joins it, or whose
/// startup is not known yet.
pub fn draft_and_link<'scene>(
    operation: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
) -> Result<Draft<'scene>, Failure> {
    draft_and_link_with_backend(operation, input, ContactBackend::default())
}

/// [`draft_and_link`] using the caller's contact backend.
pub fn draft_and_link_with_backend<'scene>(
    operation: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
    backend: ContactBackend,
) -> Result<Draft<'scene>, Failure> {
    draft_and_link_observed(operation, input, backend, None)
}

/// Standard chain with an optional display observer for this submission.
/// Prepared motion and internal link trials do not get an observer.
pub fn draft_and_link_observed<'scene>(
    operation: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
    backend: ContactBackend,
    draft: Option<&chipwise_camcore::link::DraftObserver<'_>>,
) -> Result<Draft<'scene>, Failure> {
    let options = PlanOptions {
        trim_setup_fixtures: true,
        ..planning_options(&input.link_options)
    };
    // The limits the pipeline validates the path to.
    let limits = pipeline::operation_limits(input.tolerance, input.assembly);
    let ((linked, fixture_leftovers, avoidance), scene, _) = with_environment(
        operation,
        input,
        backend,
        Authorization::None,
        |job, env, linker| {
            if job.pattern.prepared_posted_step().is_some() {
                pipeline::plan_with_options(job, env, linker, &options)
                    .map(|linked| (linked, Vec::new(), Vec::new()))
            } else {
                let observed = draft.map(|report| linker.with_draft_geometry(report));
                let linker = observed.as_ref().unwrap_or(linker);
                pipeline::resolve_and_link(job, env, linker, &options).map(|(linked, resolved)| {
                    (linked, resolved.fixture_leftovers, resolved.avoidance)
                })
            }
        },
    )?;
    Ok(Draft {
        path: linked.path,
        fixture_leftovers,
        avoidance,
        omitted: linked.omitted,
        scene,
        limits,
    })
}

/// Pipeline options for a standard linker's stock model.
pub fn planning_options(links: &LinkOptions) -> PlanOptions {
    PlanOptions {
        local_stock_bounds: links.stock.local_clearance,
        ..PlanOptions::default()
    }
}

/// Use the standard planning environment and linker with an operation-specific
/// pipeline entry point.
pub fn with_planning_environment<'scene, T>(
    operation: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
    plan: impl FnOnce(&OpInput<'_>, &mut PlanEnv<'_>, &StandardLinker<'_>) -> Result<T, PlanError>,
) -> Result<(T, ClearanceScene<'scene>), Failure> {
    with_planning_environment_with_backend(operation, input, ContactBackend::default(), plan)
}

/// Use an operation-specific entry point with the selected contact backend.
pub fn with_planning_environment_with_backend<'scene, T>(
    operation: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
    backend: ContactBackend,
    plan: impl FnOnce(&OpInput<'_>, &mut PlanEnv<'_>, &StandardLinker<'_>) -> Result<T, PlanError>,
) -> Result<(T, ClearanceScene<'scene>), Failure> {
    with_environment(operation, input, backend, Authorization::None, plan)
        .map(|(value, scene, _)| (value, scene))
}

/// Supply the pattern's operation-local authorization to the standard scene.
pub fn with_authorized_removal<'scene, T>(
    operation: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
    plan: impl FnOnce(&OpInput<'_>, &mut PlanEnv<'_>, &StandardLinker<'_>) -> Result<T, PlanError>,
) -> Result<(T, RemovalVolumes), Failure> {
    with_authorized_removal_with_backend(operation, input, ContactBackend::default(), plan)
}

/// Plan with operation-local authorization and the selected contact backend.
pub fn with_authorized_removal_with_backend<'scene, T>(
    operation: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
    backend: ContactBackend,
    plan: impl FnOnce(&OpInput<'_>, &mut PlanEnv<'_>, &StandardLinker<'_>) -> Result<T, PlanError>,
) -> Result<(T, RemovalVolumes), Failure> {
    with_environment(operation, input, backend, Authorization::Pattern, plan)
        .map(|(value, _, removal)| (value, removal))
}

/// Apply already resolved operation-local removal volumes to the standard scene.
pub fn with_permitted_removal<'scene, T>(
    operation: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
    removal: &RemovalVolumes,
    plan: impl FnOnce(&OpInput<'_>, &mut PlanEnv<'_>, &StandardLinker<'_>) -> Result<T, PlanError>,
) -> Result<(T, ClearanceScene<'scene>), Failure> {
    with_permitted_removal_with_backend(operation, input, removal, ContactBackend::default(), plan)
}

/// Apply resolved removal volumes with the selected contact backend.
pub fn with_permitted_removal_with_backend<'scene, T>(
    operation: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
    removal: &RemovalVolumes,
    backend: ContactBackend,
    plan: impl FnOnce(&OpInput<'_>, &mut PlanEnv<'_>, &StandardLinker<'_>) -> Result<T, PlanError>,
) -> Result<(T, ClearanceScene<'scene>), Failure> {
    with_environment(
        operation,
        input,
        backend,
        Authorization::Resolved(removal),
        plan,
    )
    .map(|(value, scene, _)| (value, scene))
}

enum Authorization<'a> {
    None,
    Pattern,
    Resolved(&'a RemovalVolumes),
}

fn with_environment<'scene, T>(
    operation: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
    backend: ContactBackend,
    authorization: Authorization<'_>,
    plan: impl FnOnce(&OpInput<'_>, &mut PlanEnv<'_>, &StandardLinker<'_>) -> Result<T, PlanError>,
) -> Result<(T, ClearanceScene<'scene>, RemovalVolumes), Failure> {
    let mut scene = ClearanceScene::with_backend(backend);
    scene
        .add_part("target", input.part, 0.0, operation.allowance)
        .map_err(|e| failure(Stage::Configure, e))?;
    for fixture in input.fixtures {
        scene
            .add_mesh(
                fixture.name,
                ObstacleKind::Fixture,
                fixture.mesh,
                fixture.clearance_mm,
            )
            .map_err(|e| failure(Stage::Configure, e))?;
    }
    let admissible = MachineAdmissible {
        model: input.machine,
        setup: input.setup,
    };
    let fallback = std::cell::OnceCell::new();
    macro_rules! environment {
        ($machine:expr) => {
            PlanEnv {
                part: input.part,
                part_bvh: scene.part_bvh(input.part).unwrap_or_else(|| {
                    fallback.get_or_init(|| {
                        Bvh::new(input.part).with_simd_candidates(backend == ContactBackend::Simd)
                    })
                }),
                scene: &scene,
                pose_obstacles: $machine,
                assembly: input.assembly,
                admissible: &admissible,
                tolerance: input.tolerance,
                stock: Some(input.stock),
                cancellation: input.cancellation.clone(),
                progress: None,
            }
        };
    }
    let removal = match authorization {
        Authorization::None => RemovalVolumes::default(),
        Authorization::Pattern => pipeline::authorized_removal(operation, &environment!(None))
            .map_err(|error| failure(Stage::Plan, error))?,
        Authorization::Resolved(removal) => removal.clone(),
    };
    if !removal.is_empty() {
        scene.set_authorized_removal(removal.clone());
        scene.prepare_removal_clearance(input.assembly, input.tolerance.total());
    }
    let path = {
        // The profile's bodies and travel in the same scene and stock, so
        // recovery can react before lowering would refuse the motion.
        let stock = if input.machine.bodies().is_empty() {
            None
        } else {
            Some(LazyStockDistance::new(input.stock).ok_or_else(|| {
                failure(
                    Stage::Configure,
                    "Cannot verify the machine stock enclosure.",
                )
            })?)
        };
        let machine = MachineObstacles::new(
            input.machine,
            input.setup,
            &operation.tool.0,
            input.assembly,
            &scene,
            stock.as_ref(),
            input.setup.start_joints.unwrap_or_default(),
        );
        let mut env = environment!(
            machine
                .as_ref()
                .map(|machine| machine as &dyn PoseObstacles)
        );
        let linker = StandardLinker::new(input.link_options, Some(input.stock))
            .with_retract_support(
                input
                    .fixtures
                    .iter()
                    .filter(|f| f.retract_over)
                    .map(|f| f.mesh),
            );
        plan(operation, &mut env, &linker).map_err(|e| {
            let stage = match e.stage {
                PlanStage::Linking => Stage::Link,
                PlanStage::Validation => Stage::Validate,
                _ => Stage::Plan,
            };
            Failure {
                stage,
                detail: e.to_string(),
                finding: Some(Box::new(e.finding())),
                plan_error: Some(Box::new(e)),
            }
        })?
    };
    Ok((path, scene, removal))
}

/// A canonical tool's geometry and orientation-error lever.
pub struct LowerTool<'a> {
    /// Assembly used for linking and reposition clearance.
    pub assembly: &'a Assembly,
    /// Axis lever in millimetres. `None` uses the assembly's reach.
    pub axis_lever_mm: Option<f64>,
}

/// General lowering, including application-supplied stock views.
pub type LowerInput<'a> = LowerRequest<'a, dyn StockView + 'a>;

/// Ordered paths and their shared machine and clearance environment.
/// Keep the source type until the choice of clearance evidence is made.
pub struct LowerRequest<'a, S: ?Sized> {
    /// One or more canonical paths in job order.
    pub paths: &'a [Toolpath],
    /// Machine profile used for planning.
    pub machine: &'a MachineModel,
    /// Shared setup, including the physical starting state and gauge lengths when known.
    pub setup: &'a Setup,
    /// Shared tolerance budget used for the paths.
    pub tolerance: ToleranceBudget,
    /// Part and fixtures used for linking.
    pub scene: &'a ClearanceScene<'a>,
    /// Stock snapshot used for linking and reposition clearance.
    pub stock: &'a S,
    /// Assemblies and lever overrides keyed by canonical tool ID.
    pub tools: &'a BTreeMap<String, LowerTool<'a>>,
}

/// Machine-lowered job and the configuration required for posting and decoding.
#[derive(Debug, Clone)]
pub struct LowerOutput {
    /// Ordered TCP motion and events across all operations.
    pub lowered: Lowered,
    /// Canonical and lowered arc counts. The posted count is still zero.
    pub arcs: ArcCounts,
    /// Machine used to lower this motion.
    pub machine: MachineModel,
    setup: Setup,
    options: LowerOptions,
    collision_preview: bool,
    used_nominal_motion: bool,
}

/// Lower a complete job in one kinematics call so motion state carries across operations.
///
/// Kinematics takes one job-wide clearance provider. Each reposition must clear
/// every used assembly in the shared scene and stock, using the maximum material
/// radius for sweep bounds. This can reject a move that clears the active tool.
pub fn lower(input: LowerInput<'_>) -> Result<LowerOutput, Failure> {
    lower_program(
        input,
        &Default::default(),
        ClearancePolicy::AllTools,
        RunMode::Checked(None),
        None,
    )
    .map_err(|e| execution_failure(Stage::Lower, e))
}

impl LowerOutput {
    /// The preview retried with machine bodies and clearance checks removed.
    pub fn used_nominal_motion(&self) -> bool {
        self.used_nominal_motion
    }

    /// Options used for lowering and independent readback.
    pub fn options(&self) -> &LowerOptions {
        &self.options
    }

    /// The mounting the motion was lowered for, seated on the machine's
    /// table when the setup fits it.
    pub fn setup(&self) -> &Setup {
        &self.setup
    }

    /// Request the readback gate for a stock-aware operation: a posted
    /// rapid across the tool axis needs the linker's certificate below the
    /// operation's clearance. `requested` is the clearance level the
    /// operation asked for in its own chart, along its tool axis from the
    /// work origin: its index's axis on a rotary machine, the setup's Z
    /// otherwise. See [LowerOptions::rapid_floors].
    ///
    /// The gate does not depend on how the setup is entered. A setup whose
    /// stock and obstacles could not be bounded has nothing to hold the
    /// rapids clear of, and is refused instead of posted unchecked.
    pub fn require_rapid_clearance(
        &mut self,
        operation: &str,
        requested: Option<f64>,
    ) -> Result<(), ChainError> {
        if self.options.setup_envelope.is_none() {
            return Err(format!(
                "Operation {operation} holds its rapids to a clearance, but the setup's stock and obstacles have no bounds to clear"
            )
            .into());
        }
        let requested = requested
            .map(|level| self.chart_floor(operation, level))
            .transpose()?;
        self.options
            .rapid_clearance_by_op
            .insert(operation.into(), requested);
        Ok(())
    }

    /// The part-frame plane at `level` in an operation's chart, which stands
    /// at the work origin with its Z along the operation's tool axis.
    fn chart_floor(&self, operation: &str, level: f64) -> Result<Floor, ChainError> {
        let m = self.setup.work_from_part;
        let axis = match self.options.indexed_rotaries.get(operation) {
            Some(&index) => {
                let kinematics = self
                    .machine
                    .kinematics(&self.setup)
                    .map_err(|error| error.to_string())?;
                kinematics.forward(index).axis
            }
            None => [m[8], m[9], m[10]],
        };
        let normal = Unit3::new(Point3::from_array(axis))
            .ok_or_else(|| format!("Operation {operation} has no tool axis for its clearance"))?;
        // The work origin in the part frame.
        let origin = -Point3::new(
            m[0] * m[3] + m[4] * m[7] + m[8] * m[11],
            m[1] * m[3] + m[5] * m[7] + m[9] * m[11],
            m[2] * m[3] + m[6] * m[7] + m[10] * m[11],
        );
        Ok(Floor {
            normal,
            height: normal.get().dot(origin) + level,
        })
    }
    /// Split into the lowered motion and the machine, setup and options it was lowered with,
    /// for an independent decode of the posted program.
    pub fn into_parts(self) -> (Lowered, MachineModel, Setup, LowerOptions) {
        (self.lowered, self.machine, self.setup, self.options)
    }
}

/// TCP dialect and controller-facing metadata for a lowered job.
pub struct PostInput<'a> {
    /// Registered TCP dialect ID.
    pub dialect: &'a str,
    /// Controller tool numbers and length registers keyed by canonical tool ID.
    pub assignments: &'a BTreeMap<String, tcp::ToolAssignment>,
    /// Controller coordinate system to select in the program.
    pub work_offset: WorkOffset,
    /// Passive program header comments.
    pub header_comments: &'a [String],
}

/// Checked TCP program and arc counts for the full chain.
#[derive(Debug)]
pub struct PostOutput {
    /// Posted text, readback evidence and mapping to lowered motion.
    pub program: tcp::Posted,
    /// Canonical, lowered and posted arc counts across the job.
    pub arcs: ArcCounts,
}

/// Emit and independently read back TCP G-code with the lowering
/// configuration. A machine with one rotary and no TCP posts with the
/// chosen controller's pivot post instead (`tcp::pivot_for`).
pub fn post(lowering: &LowerOutput, input: PostInput<'_>) -> Result<PostOutput, Failure> {
    let chosen = lookup_dialect(input.dialect)?;
    let program = post_program(
        lowering,
        ControllerPost {
            dialect: chosen.as_ref(),
            options: &tcp::Options::default(),
            assignments: input.assignments,
            operation_names: &BTreeMap::new(),
            work_offset: input.work_offset,
            header_comments: input.header_comments,
        },
    )
    .map_err(|e| execution_failure(Stage::Post, e))?;
    let posted = program
        .text
        .lines()
        .flat_map(|line| {
            line.split(['(', ';'])
                .next()
                .unwrap_or("")
                .split_whitespace()
        })
        .filter(|word| matches!(*word, "G2" | "G02" | "G3" | "G03"))
        .count();
    Ok(PostOutput {
        program,
        arcs: ArcCounts {
            posted,
            ..lowering.arcs
        },
    })
}

/// Lower then post an ordered job and return both artifacts.
pub fn lower_and_post(
    lowering: LowerInput<'_>,
    posting: PostInput<'_>,
) -> Result<(LowerOutput, PostOutput), Failure> {
    let lowering = lower(lowering)?;
    let posted = post(&lowering, posting)?;
    Ok((lowering, posted))
}

/// Look up a registered TCP dialect, failing at configuration when it is unknown.
pub fn lookup_dialect(id: &str) -> Result<Box<dyn tcp::Dialect>, Failure> {
    tcp::lookup(id).ok_or_else(|| failure(Stage::Configure, format!("Unknown TCP dialect {id}")))
}

/// Count the constant-axis arcs and helices in a canonical path.
pub fn canonical_arcs(path: &Toolpath) -> usize {
    path.spans
        .iter()
        .map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves
                .iter()
                .filter(|m| matches!(m.curve, Curve3::Arc { .. } | Curve3::Helix { .. }))
                .count(),
            _ => 0,
        })
        .sum()
}

#[cfg(test)]
mod draft_tests {
    use chipwise_geom::tolerance::ToleranceStage;
    use chipwise_toolpath::{
        CoolantMode, Feed, MachineEvent, Move, MoveKind, MoveTag, OpId, SpindleDirection, ToolId,
        ValidationCode,
    };

    use super::*;

    /// A unit square after a comment, that used 0.01 mm of contact
    /// tolerance: it passes roughing limits and fails finishing ones.
    fn rough() -> Toolpath {
        let corners = [Point3::ZERO, Point3::X, Point3::X + Point3::Y, Point3::Y];
        let moves = corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .map(|(&from, &to)| Move {
                curve: Curve3::Line { from, to },
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(500.0),
                tag: MoveTag::default(),
            })
            .collect();
        let mut path = Toolpath {
            op: OpId("rough".into()),
            tool: ToolId("tool".into()),
            spans: vec![
                Span::Event(MachineEvent::Comment("rough".into())),
                Span::ConstantAxis {
                    axis: Unit3::Z,
                    moves,
                },
            ],
            tolerance: Default::default(),
        };
        path.tolerance
            .record(ToleranceStage::Contact, 0.01)
            .unwrap();
        path
    }

    fn roughing() -> ValidateOptions {
        ValidateOptions {
            budget: ToleranceBudget::roughing(),
            ..ValidateOptions::default()
        }
    }

    fn draft(path: Toolpath, limits: ValidateOptions) -> Draft<'static> {
        Draft {
            path,
            fixture_leftovers: vec!["clamp".into()],
            avoidance: Vec::new(),
            omitted: Vec::new(),
            scene: ClearanceScene::new(),
            limits,
        }
    }

    fn start(rpm: f64, coolant: Option<CoolantMode>) -> OperationStart {
        OperationStart {
            rpm,
            direction: SpindleDirection::Cw,
            coolant,
        }
    }

    fn spindles(path: &Toolpath) -> usize {
        path.spans
            .iter()
            .filter(|span| matches!(span, Span::Event(MachineEvent::Spindle { .. })))
            .count()
    }

    /// The same draft and start finish to the same path, each time with
    /// exactly one startup, under the draft's own limits; the wire form
    /// restores to it without a second startup.
    #[test]
    fn a_draft_finishes_with_one_startup_under_its_own_limits_and_restores_unchanged() {
        let limits = roughing();
        let flood = start(9_000.0, Some(CoolantMode::Flood));
        for start in [None, Some(start(9_000.0, None)), Some(flood)] {
            let first = draft(rough(), limits).finish(start).unwrap();
            let again = draft(rough(), limits).finish(start).unwrap();
            assert_eq!(**first.path(), **again.path(), "{start:?}");
            assert_eq!(first.path().options(), &limits);
            assert_eq!(first.fixture_leftovers(), ["clamp"]);
            let count = start.map_or(0, |start| 1 + usize::from(start.coolant.is_some()));
            assert_eq!(first.path().spans.len(), rough().spans.len() + count);
            assert_eq!(spindles(first.path()), usize::from(start.is_some()));
            // The same as finalizing the planned path directly.
            let direct = finalize_operation(rough(), start, &limits).unwrap();
            assert_eq!(**first.path(), *direct);
            // Restoring the wire form inserts nothing.
            let wire = (**first.path()).clone();
            let restored =
                ValidatedToolpath::restore(wire.clone(), first.path().options()).unwrap();
            assert_eq!(*restored, wire);
            assert_eq!(spindles(&restored), usize::from(start.is_some()));
        }
        // A different start is a different finished path from the same draft.
        let slow = draft(rough(), limits)
            .finish(Some(start(4_000.0, None)))
            .unwrap();
        let fast = draft(rough(), limits)
            .finish(Some(start(9_000.0, None)))
            .unwrap();
        assert_ne!(**slow.path(), **fast.path());
        assert_eq!(slow.path().spans[1..], fast.path().spans[1..]);
    }

    /// A draft is checked under the limits it was planned to, not looser or
    /// tighter ones, and an invalid edit or start is refused at Validate,
    /// located, with spans counted as published.
    #[test]
    fn an_invalid_draft_edit_or_start_is_refused_where_the_published_path_fails() {
        let finishing = ValidateOptions::default();
        let refused = draft(rough(), finishing)
            .finish(Some(start(9_000.0, None)))
            .err()
            .unwrap();
        assert_eq!(refused.stage, Stage::Validate);
        let error = refused.plan_error.unwrap();
        assert_eq!(
            (error.stage, error.kind.clone()),
            (PlanStage::Validation, PlanErrorKind::Validation)
        );
        assert!(refused.finding.is_some());

        // A zero feed on the second corner, edited into the draft.
        let mut edited = draft(rough(), roughing());
        let Span::ConstantAxis { moves, .. } = &mut edited.path.spans[1] else {
            unreachable!()
        };
        moves[1].feed = Feed::PerMinute(0.0);
        let errors = finalize_operation(
            edited.path.clone(),
            Some(start(9_000.0, Some(CoolantMode::Mist))),
            edited.limits(),
        )
        .unwrap_err();
        assert_eq!(
            errors
                .iter()
                .map(|error| (error.code, error.span))
                .collect::<Vec<_>>(),
            [(ValidationCode::InvalidFeed, Some(3))]
        );
        let refused = edited
            .finish(Some(start(9_000.0, Some(CoolantMode::Mist))))
            .err()
            .unwrap();
        let error = refused.plan_error.unwrap();
        assert_eq!(error.location, errors[0].location);
        assert_eq!(error.message, errors[0].to_string());

        // A start validation refuses is refused the same way.
        let refused = draft(rough(), roughing())
            .finish(Some(start(0.0, None)))
            .err()
            .unwrap();
        assert_eq!(refused.stage, Stage::Validate);
        // An emptied draft is refused even though the start gives it spans.
        let mut emptied = draft(rough(), roughing());
        emptied.path.spans.clear();
        assert!(emptied.finish(Some(start(9_000.0, None))).is_err());
    }
}
