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
        PlanOptions, PoseObstacles, Stage as PlanStage,
    },
};
use chipwise_contact::{ClearanceScene, ContactBackend, ObstacleKind};
use chipwise_cutter::Assembly;
use chipwise_geom::{
    Bvh, Curve3, Point3, TriMesh, Unit3, removal::RemovalVolumes, tolerance::ToleranceBudget,
};
use chipwise_kinematics::{
    LowerOptions, Lowered, MachineGeometry, MachineModel, PoseClearance, Setup, TcpMotion,
};
use chipwise_post::{WorkOffset, tcp};
use chipwise_stockview::StockView;
use chipwise_toolpath::{Span, Toolpath};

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

/// Validated planning result and the scene used for linking.
pub struct Planned<'scene> {
    /// Canonical toolpath in the part frame.
    pub path: Toolpath,
    /// Setup fixture IDs where planned cutting motion was trimmed.
    pub fixture_leftovers: Vec<String>,
    /// Collision responses taken on each resolved pass.
    pub avoidance: Vec<pipeline::Avoidance>,
    /// Part and fixtures with the operation's allowance applied to the part.
    pub scene: ClearanceScene<'scene>,
}

/// Generate passes, resolve contact and tool axes, and link and validate one operation.
///
/// Reuse the returned scene and the incoming stock snapshot for lowering clearance.
/// Failures identify configuration, planning, linking or canonical validation.
pub fn plan_and_link<'scene>(
    operation: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
) -> Result<Planned<'scene>, Failure> {
    plan_and_link_with_backend(operation, input, ContactBackend::default())
}

/// Plan and link using the caller's contact backend.
pub fn plan_and_link_with_backend<'scene>(
    operation: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
    backend: ContactBackend,
) -> Result<Planned<'scene>, Failure> {
    let options = PlanOptions {
        trim_setup_fixtures: true,
        ..planning_options(&input.link_options)
    };
    let ((path, fixture_leftovers, avoidance), scene, _) = with_environment(
        operation,
        input,
        backend,
        Authorization::None,
        |job, env, linker| {
            if job.pattern.prepared_posted_step().is_some() {
                pipeline::plan_with_options(job, env, linker, &options)
                    .map(|path| (path, Vec::new(), Vec::new()))
            } else {
                pipeline::resolve_and_link(job, env, linker, &options)
                    .map(|(path, resolved)| (path, resolved.fixture_leftovers, resolved.avoidance))
            }
        },
    )?;
    Ok(Planned {
        path,
        fixture_leftovers,
        avoidance,
        scene,
    })
}

/// Pipeline options for a standard linker's stock model.
pub fn planning_options(links: &LinkOptions) -> PlanOptions {
    PlanOptions {
        local_stock_bounds: links.local_stock_clearance,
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
        let stock = LazyStockDistance::new(input.stock);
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
        let linker = StandardLinker::new(input.link_options, Some(input.stock));
        plan(operation, &mut env, &linker).map_err(|e| {
            let stage = match e.stage {
                PlanStage::Linking => Stage::Link,
                PlanStage::Validation => Stage::Validate,
                _ => Stage::Plan,
            };
            Failure {
                stage,
                detail: e.to_string(),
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

/// Ordered paths and their shared machine and clearance environment.
pub struct LowerInput<'a> {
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
    pub stock: &'a dyn StockView,
    /// Assemblies and lever overrides keyed by canonical tool ID.
    pub tools: &'a BTreeMap<String, LowerTool<'a>>,
}

/// Machine-lowered job and the configuration required for posting and decoding.
#[derive(Debug)]
pub struct LowerOutput {
    /// Ordered TCP motion and events across all operations.
    pub lowered: Lowered,
    /// Canonical and lowered arc counts. The posted count is still zero.
    pub arcs: ArcCounts,
    machine: MachineModel,
    setup: Setup,
    options: LowerOptions,
}

/// Lower a complete job in one kinematics call so motion state carries across operations.
///
/// Kinematics takes one job-wide clearance provider. Each reposition must clear
/// every used assembly in the shared scene and stock, using the maximum material
/// radius for sweep bounds. This can reject a move that clears the active tool.
pub fn lower(input: LowerInput<'_>) -> Result<LowerOutput, Failure> {
    if input.paths.is_empty() {
        return Err(failure(Stage::Lower, "At least one toolpath is required"));
    }
    let mut clearances = Vec::new();
    let mut levers = BTreeMap::new();
    let mut radius = 0.0_f64;
    let tool_ids: BTreeSet<_> = input.paths.iter().map(|path| &path.tool.0).collect();
    for id in tool_ids {
        let tool = input
            .tools
            .get(id)
            .ok_or_else(|| failure(Stage::Lower, format!("Missing assembly for tool {id}")))?;
        let clearance = lowering_clearance(input.scene, tool.assembly, Some(input.stock))
            .map_err(|e| failure(Stage::Lower, e))?;
        radius = radius.max(clearance.clearance_radius_mm());
        clearances.push((id.as_str(), clearance));
        levers.insert(
            id.clone(),
            tool.axis_lever_mm.unwrap_or_else(|| tool.assembly.reach()),
        );
    }
    let options = LowerOptions {
        tolerance: input.tolerance,
        tool_axis_levers: levers,
        clearance_radius_mm: radius,
        ..LowerOptions::default()
    };
    let all = AssemblyClearance(&clearances);
    let clearance: &dyn PoseClearance = match clearances.as_slice() {
        [(_, only)] => only,
        _ => &all,
    };
    let lowered = chipwise_kinematics::lower(
        input.paths,
        input.machine,
        input.setup,
        &options,
        Some(clearance),
    )
    .map_err(|e| failure(Stage::Lower, e))?;
    let arcs = ArcCounts {
        canonical: input.paths.iter().map(canonical_arcs).sum(),
        lowered: lowered
            .moves()
            .filter(|m| matches!(m.motion, TcpMotion::Arc { .. }))
            .count(),
        posted: 0,
    };
    Ok(LowerOutput {
        lowered,
        arcs,
        machine: input.machine.clone(),
        setup: input.setup.clone(),
        options,
    })
}

impl LowerOutput {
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
    let dialect = tcp::pivot_for(chosen.as_ref(), &lowering.machine).unwrap_or(chosen);
    let request = tcp::Request {
        lowered: &lowering.lowered,
        machine: &lowering.machine,
        setup: &lowering.setup,
        tools: input.assignments,
        operation_names: &BTreeMap::new(),
        work_offset: input.work_offset,
        header_comments: input.header_comments,
        lowering_options: Some(&lowering.options),
    };
    let program = tcp::post(&request, dialect.as_ref(), &tcp::Options::default())
        .map_err(|e| failure(Stage::Post, e))?;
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

struct AssemblyClearance<'a>(&'a [(&'a str, ContactPoseClearance<'a>)]);

impl PoseClearance for AssemblyClearance<'_> {
    fn machine_geometry(&self, id: &str) -> Option<MachineGeometry<'_>> {
        self.0
            .iter()
            .find(|(tool, _)| *tool == id)?
            .1
            .machine_geometry(id)
    }

    fn pose_margin(&self, tip: Point3, axis: Unit3) -> f64 {
        self.0
            .iter()
            .map(|(_, tool)| tool.pose_margin(tip, axis))
            .fold(f64::INFINITY, f64::min)
    }

    fn translation_is_clear(&self, from: Point3, to: Point3, axis: Unit3) -> bool {
        self.0
            .iter()
            .all(|(_, tool)| tool.translation_is_clear(from, to, axis))
    }

    fn rotation_is_clear(
        &self,
        center: Point3,
        direction: Unit3,
        tip: Point3,
        axis: Unit3,
        travel: f64,
    ) -> bool {
        self.0
            .iter()
            .all(|(_, tool)| tool.rotation_is_clear(center, direction, tip, axis, travel))
    }

    fn path_clear(&self, poses: &[(Point3, Unit3)], bounds: &[f64]) -> Result<(), usize> {
        self.0
            .iter()
            .filter_map(|(_, tool)| tool.path_clear(poses, bounds).err())
            .min()
            .map_or(Ok(()), Err)
    }
}
