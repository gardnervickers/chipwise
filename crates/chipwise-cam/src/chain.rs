//! The app's plan, lower and post chain.
//!
//! Planning and linking call `chipwise_chain` so the app and the gate share one
//! pipeline. Lowering and posting mirror that chain with the cancellation control,
//! dialect options and operation labels the workbench needs; move them onto
//! `chipwise_chain::lower` and `post` once those accept the same inputs.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use chipwise_camcore::{
    link::{ContactPoseClearance, lowering_clearance},
    pipeline::{self, OpInput},
};
use chipwise_contact::{ClearanceScene, ContactBackend, DistanceSource, ObstacleKind};
use chipwise_contact::{
    ToolPose,
    clearance::{LinearMove, SweepOptions, SweepStatus, swept_clearance_batch, swept_gouge_batch},
};
use chipwise_cutter::Assembly;
use chipwise_finding::{Class, Finding, Severity, code};
use chipwise_geom::{
    Aabb3, Point2, Point3, TriMesh, Unit3, Vec3,
    glam::DMat4,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use chipwise_kinematics::{
    Joints, LowerOptions, Lowered, LoweringError, MachineGeometry, MachineModel, PoseClearance,
    Setup, TcpMotion, TcpMove,
    lower::{LowerControl, OperationStore, lower_reusing, lower_with_control},
};
use chipwise_post::{WorkOffset, tcp};
use chipwise_stockview::{AnalyticStock, StockBlank, StockSnapshot, StockView};
use chipwise_toolpath::{MoveKind, Span, Toolpath};
use sha2::{Digest as _, Sha256};

use crate::engine::{NextPlanError, OperationExecution, PlannedOperation};

pub use chipwise_chain::{FixtureMesh, PlanInput, Planned};

pub fn clearance_scene<'scene>(
    part: &'scene TriMesh,
    fixtures: &[FixtureMesh<'scene>],
    allowance: f64,
) -> Result<ClearanceScene<'scene>, chipwise_contact::ContactError> {
    clearance_scene_with_backend(part, fixtures, allowance, ContactBackend::default())
}

pub(crate) fn clearance_scene_with_backend<'scene>(
    part: &'scene TriMesh,
    fixtures: &[FixtureMesh<'scene>],
    allowance: f64,
    backend: ContactBackend,
) -> Result<ClearanceScene<'scene>, chipwise_contact::ContactError> {
    let mut scene = ClearanceScene::with_backend(backend);
    scene.add_part("target", part, 0.0, allowance)?;
    for fixture in fixtures {
        scene.add_mesh(
            fixture.name,
            ObstacleKind::Fixture,
            fixture.mesh,
            fixture.clearance_mm,
        )?;
    }
    Ok(scene)
}

/// What the machine's own bodies must stay clear of in a setup: the part,
/// the fixtures and the stock, all at zero clearance. The stock is what the
/// setup starts from when earlier setups have cut it (#186), else the
/// original blank; either encloses all the stock the setup leaves. Each is
/// grown by its own error so it still encloses the true material: a round
/// blank's tessellation (#154), a carried stock's sampling.
pub fn machine_scene<'scene>(
    part: &'scene TriMesh,
    fixtures: &[FixtureMesh<'scene>],
    blank: &'scene AnalyticStock,
    entry: Option<&'scene dyn StockSnapshot>,
) -> Result<ClearanceScene<'scene>, String> {
    let mut scene = clearance_scene(part, fixtures, 0.0).map_err(|error| error.to_string())?;
    let carried = entry.and_then(|stock| {
        let source = stock.distance_source().ok()?;
        Some((source, stock.sampling_error()))
    });
    match carried {
        Some((source, margin)) => {
            scene.add_source("entry stock", ObstacleKind::Stock, source, margin, 0.0)
        }
        // Without the carried stock, the blank encloses it.
        None => {
            let source = blank.distance_source().map_err(|error| error.to_string())?;
            let margin = match blank.blank() {
                StockBlank::Box(_) => 0.0,
                StockBlank::Cylinder { .. } => blank.tolerance(),
            };
            scene.add_source("original blank", ObstacleKind::Stock, source, margin, 0.0)
        }
    }
    .map_err(|error| error.to_string())?;
    Ok(scene)
}

/// Generate passes, resolve contact and axes, then link and validate with the gate's chain.
pub fn plan_and_link<'scene>(
    operation: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
) -> Result<Planned<'scene>, NextPlanError> {
    plan_and_link_with_backend(operation, input, ContactBackend::default())
}

pub(crate) fn plan_and_link_with_backend<'scene>(
    operation: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
    backend: ContactBackend,
) -> Result<Planned<'scene>, NextPlanError> {
    chipwise_chain::plan_and_link_with_backend(operation, input, backend)
        .map_err(|failure| plan_error(operation, failure))
}

/// Preview the entire supplied stream, including the motion at each confirmed contact.
pub(crate) fn preview_prepared(
    operation: &OpInput<'_>,
    input: PlanInput<'_, '_>,
    backend: ContactBackend,
) -> Result<PlannedOperation, NextPlanError> {
    let (preview, _) = chipwise_chain::with_planning_environment_with_backend(
        operation,
        input,
        backend,
        |op, env, _| pipeline::preview_prepared(op, env),
    )
    .map_err(|failure| plan_error(operation, failure))?;
    Ok(PlannedOperation {
        collisions: preview.collisions,
        collision_refusal: preview.first_refusal,
        ..PlannedOperation::with_path(preview.path, operation.allowance)
    })
}

/// A pass-based preview still requires a complete route through the incoming stock.
pub(crate) fn preview_linked_cuts(
    operation: &OpInput<'_>,
    input: PlanInput<'_, '_>,
    backend: ContactBackend,
) -> Result<PlannedOperation, NextPlanError> {
    let options = pipeline::PlanOptions {
        trim_setup_fixtures: false,
        ..chipwise_chain::planning_options(&input.link_options)
    };
    let ((path, collisions), _) = chipwise_chain::with_planning_environment_with_backend(
        operation,
        input,
        backend,
        |op, env, linker| pipeline::preview_linked_cuts(op, env, linker, &options),
    )
    .map_err(|failure| plan_error(operation, failure))?;
    Ok(PlannedOperation {
        collisions,
        ..PlannedOperation::with_path(path, operation.allowance)
    })
}

pub(crate) fn plan_roughing(
    operation: &OpInput<'_>,
    input: PlanInput<'_, '_>,
    backend: ContactBackend,
) -> Result<PlannedOperation, NextPlanError> {
    let enabled = input.link_options.chip_clearance;
    let work_from_part = DMat4::from_cols_array(&input.setup.work_from_part).transpose();
    let mut options = chipwise_chain::planning_options(&input.link_options);
    options.trim_setup_fixtures = true;
    let (planned, _) = chipwise_chain::with_planning_environment_with_backend(
        operation,
        input,
        backend,
        |op, env, linker| {
            let (path, resolved) = pipeline::resolve_and_link(op, env, linker, &options)?;
            let mut planned = PlannedOperation::with_path(path, op.allowance);
            planned.fixture_leftovers = resolved.fixture_leftovers;
            planned.avoidance = resolved.avoidance;
            let deepest = resolved
                .passes
                .iter()
                .filter_map(|pass| {
                    let depth = pass.info.closed_cavity_depth_mm?;
                    Some((depth, pass.samples.last()?.tip))
                })
                .max_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((depth, station)) = deepest {
                let diameter = 2.0 * env.assembly.cutter().profile().max_radius();
                let retracts = planned
                    .path
                    .iter()
                    .flat_map(|path| &path.spans)
                    .filter_map(|span| match span {
                        Span::ConstantAxis { moves, .. } => Some(moves),
                        _ => None,
                    })
                    .flatten()
                    .filter(|motion| motion.kind == MoveKind::Retract && motion.tag.chip_clearance)
                    .count();
                planned.execution = Some(OperationExecution {
                    readouts: serde_json::json!({
                        "chipEvacuation": {
                            "depthMm": depth,
                            "depthToDiameter": depth / diameter,
                            "location": work_from_part.transform_point3(station).to_array().map(crate::plan::r),
                            "retracts": retracts,
                            "enabled": enabled,
                        }
                    }),
                    notes: Vec::new(),
                });
            }
            Ok(planned)
        },
    )
    .map_err(|failure| plan_error(operation, failure))?;
    Ok(planned)
}

/// Resolve and link once, preserving selection and fixture reports for the workbench.
pub(crate) fn plan_finishing(
    operation: &OpInput<'_>,
    input: PlanInput<'_, '_>,
    backend: ContactBackend,
    trim_setup_fixtures: bool,
) -> Result<(Toolpath, pipeline::ResolvedOperation), NextPlanError> {
    let prefix = input.link_options.entry_probe.is_some()
        && operation
            .chart
            .lift(Point2::ZERO, 0.0)
            .is_ok_and(|point| point.normal == Unit3::Z)
        && input.stock.boundary_within_bounds();
    let mut options = pipeline::PlanOptions {
        trim_setup_fixtures,
        ..chipwise_chain::planning_options(&input.link_options)
    };
    options.local_stock_bounds |= prefix;
    chipwise_chain::with_planning_environment_with_backend(
        operation,
        input,
        backend,
        |op, env, linker| pipeline::resolve_and_link(op, env, linker, &options),
    )
    .map(|(planned, _)| planned)
    .map_err(|failure| plan_error(operation, failure))
}

/// Plan and link as the standard chain does, letting the tool cut into the
/// part inside the pattern's own authorized removal, such as an engraved
/// groove. Returns the path, fixture leftovers and the removal granted.
pub(crate) fn plan_with_authorized_removal(
    operation: &OpInput<'_>,
    input: PlanInput<'_, '_>,
    backend: ContactBackend,
) -> Result<
    (
        Toolpath,
        Vec<String>,
        chipwise_geom::removal::RemovalVolumes,
    ),
    NextPlanError,
> {
    let options = pipeline::PlanOptions {
        trim_setup_fixtures: true,
        ..chipwise_chain::planning_options(&input.link_options)
    };
    chipwise_chain::with_authorized_removal_with_backend(
        operation,
        input,
        backend,
        |job, env, linker| pipeline::plan_with_fixture_leftovers(job, env, linker, &options),
    )
    .map(|((path, leftovers), removal)| (path, leftovers, removal))
    .map_err(|failure| plan_error(operation, failure))
}

/// Resolve and link once with the standard environment, keeping the
/// resolved record of fixture trims and collision avoidance.
pub(crate) fn plan_resolved(
    operation: &OpInput<'_>,
    input: PlanInput<'_, '_>,
    backend: ContactBackend,
) -> Result<(Toolpath, pipeline::ResolvedOperation), NextPlanError> {
    let options = pipeline::PlanOptions {
        trim_setup_fixtures: true,
        ..chipwise_chain::planning_options(&input.link_options)
    };
    chipwise_chain::with_planning_environment_with_backend(
        operation,
        input,
        backend,
        |op, env, linker| pipeline::resolve_and_link(op, env, linker, &options),
    )
    .map(|(planned, _)| planned)
    .map_err(|failure| plan_error(operation, failure))
}

fn plan_error(operation: &OpInput<'_>, failure: chipwise_chain::Failure) -> NextPlanError {
    if let Some(source) = failure.plan_error {
        NextPlanError::Pipeline {
            linear_lead_proven: false,
            source,
            stage: format!("{:?}", failure.stage),
            message: failure.detail,
        }
    } else {
        NextPlanError::Strategy {
            operation: operation.op.0.clone(),
            stage: format!("{:?}", failure.stage),
            location: None,
            message: failure.detail,
        }
    }
}

/// Why a setup's toolpaths could not be lowered or posted.
#[derive(Debug)]
pub enum ChainError {
    /// Lowering refused the motion.
    Lowering(LoweringError),
    /// The post refused the motion, or its readback differed.
    Post(tcp::Error),
    /// The inputs to lowering or posting could not be prepared.
    Input(String),
}

impl ChainError {
    /// This failure as an error finding, located when the layer that failed
    /// knows the operation and the place. The setup is the caller's to fill in.
    pub fn finding(&self) -> Finding {
        match self {
            Self::Lowering(error) => error.finding(),
            Self::Post(error) => error.finding(),
            Self::Input(reason) => Finding {
                detail: Some(reason.clone()),
                ..Finding::new(code::NOT_POSTED, Class::Unsupported, Severity::Error)
            },
        }
    }
}

impl ChainError {
    /// One plain line that says why, without the layer's provenance dump.
    pub fn line(&self) -> String {
        match self {
            Self::Input(reason) => reason.clone(),
            located => located.finding().text(),
        }
    }
}

impl std::fmt::Display for ChainError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Lowering(error) => error.fmt(formatter),
            Self::Post(error) => error.fmt(formatter),
            Self::Input(reason) => formatter.write_str(reason),
        }
    }
}

impl std::error::Error for ChainError {}

impl From<LoweringError> for ChainError {
    fn from(error: LoweringError) -> Self {
        Self::Lowering(error)
    }
}

impl From<tcp::Error> for ChainError {
    fn from(error: tcp::Error) -> Self {
        Self::Post(error)
    }
}

impl From<String> for ChainError {
    fn from(reason: String) -> Self {
        Self::Input(reason)
    }
}

impl From<&str> for ChainError {
    fn from(reason: &str) -> Self {
        Self::Input(reason.into())
    }
}

impl From<ChainError> for String {
    fn from(error: ChainError) -> Self {
        error.to_string()
    }
}

pub struct LowerTool<'a> {
    pub assembly: &'a Assembly,
    pub axis_lever_mm: Option<f64>,
}

pub struct LowerInput<'a> {
    pub paths: &'a [Toolpath],
    pub machine: &'a MachineModel,
    pub setup: &'a Setup,
    pub tolerance: ToleranceBudget,
    pub scene: &'a ClearanceScene<'a>,
    pub stock: &'a dyn StockView,
    pub tools: &'a BTreeMap<String, LowerTool<'a>>,
    /// Earlier clearance answers, with what `scene` and `stock` were built
    /// from. With it, a reposition asked about before is not checked again;
    /// the lowering comes out the same either way.
    pub remember: Option<(&'a ClearanceMemo, &'a BlendScene<'a>)>,
}

#[derive(Clone)]
pub struct LowerOutput {
    pub lowered: Lowered,
    pub machine: MachineModel,
    setup: Setup,
    options: LowerOptions,
    collision_preview: bool,
}

impl LowerOutput {
    /// The mounting the motion was lowered for, seated on the machine's
    /// table when the setup fits it.
    pub fn setup(&self) -> &Setup {
        &self.setup
    }

    /// Request the XYZ readback gate for a stock-aware operation.
    pub fn require_xyz_rapid_clearance(&mut self, operation: &str, requested: Option<f64>) {
        if let Some(setup_clearance) = self.options.xyz_entry_clearance_z {
            self.options.xyz_rapid_clearance_by_op.insert(
                operation.into(),
                requested.map_or(setup_clearance, |z| z.max(setup_clearance)),
            );
        }
    }
}

/// Carry state across operations. Each reposition must clear all used tools.
pub fn lower(input: LowerInput<'_>, control: &LowerControl<'_>) -> Result<LowerOutput, ChainError> {
    lower_program(input, control, None, false, None)
}

/// Lower a rotary setup using the operation's physical index, active
/// assembly, and material present at its boundary.
pub fn lower_indexed(
    input: LowerInput<'_>,
    control: &LowerControl<'_>,
    indexes: &BTreeMap<String, Joints>,
    stock: &BTreeMap<String, Arc<dyn StockSnapshot>>,
) -> Result<LowerOutput, ChainError> {
    lower_program(input, control, Some((indexes, stock)), false, None)
}

/// Lower a path with diagnosed contacts for playback on its canonical clock.
pub fn lower_collision_preview(
    input: LowerInput<'_>,
    control: &LowerControl<'_>,
    indexes: &BTreeMap<String, Joints>,
    stock: &BTreeMap<String, Arc<dyn StockSnapshot>>,
) -> Result<LowerOutput, ChainError> {
    let indexed = (!indexes.is_empty()).then_some((indexes, stock));
    lower_program(input, control, indexed, true, None)
}

/// [lower] or [lower_indexed], taking each operation's lowering from
/// `store` when it holds one for the same inputs. Collision preview can
/// retry the entire program without machine bodies and uses
/// [lower_collision_preview].
pub fn lower_operations(
    input: LowerInput<'_>,
    control: &LowerControl<'_>,
    indexes: &BTreeMap<String, Joints>,
    stock: &BTreeMap<String, Arc<dyn StockSnapshot>>,
    store: &dyn OperationStore,
) -> Result<LowerOutput, ChainError> {
    lower_program(
        input,
        control,
        (!indexes.is_empty()).then_some((indexes, stock)),
        false,
        Some(store),
    )
}

fn lower_program(
    input: LowerInput<'_>,
    control: &LowerControl<'_>,
    indexed: Option<(
        &BTreeMap<String, Joints>,
        &BTreeMap<String, Arc<dyn StockSnapshot>>,
    )>,
    collision_preview: bool,
    store: Option<&dyn OperationStore>,
) -> Result<LowerOutput, ChainError> {
    let mut clearances = Vec::new();
    let mut by_op = BTreeMap::new();
    let mut levers = BTreeMap::new();
    let mut radius = 0.0_f64;
    let scene = input
        .remember
        .and_then(|(memo, scene)| Some((memo, scene.identity()?)));
    // An answer depends on the scene, the authored blank or the operation's
    // incoming material, and the assembly.
    let remembered = |clearance, assembly: &Assembly, stock: Option<Option<[u8; 32]>>| {
        let memo = scene.and_then(|(memo, scene)| {
            let mut hash = Sha256::new();
            hash.update(scene);
            hash.update(serde_json::to_vec(assembly).ok()?);
            match stock {
                None => hash.update(b"blank"),
                Some(material) => {
                    hash.update(b"stock");
                    hash.update(material?);
                }
            }
            Some((memo, digest(hash)))
        });
        Remembered { clearance, memo }
    };
    let tool_ids: BTreeSet<_> = input.paths.iter().map(|path| &path.tool.0).collect();
    for id in tool_ids {
        let tool = input
            .tools
            .get(id)
            .ok_or_else(|| format!("Missing assembly for tool {id}"))?;
        let clearance = lowering_clearance(input.scene, tool.assembly, Some(input.stock))
            .map_err(|e| e.to_string())?;
        radius = radius.max(clearance.clearance_radius_mm());
        clearances.push((id.as_str(), remembered(clearance, tool.assembly, None)));
        levers.insert(
            id.clone(),
            tool.axis_lever_mm.unwrap_or_else(|| tool.assembly.reach()),
        );
    }
    if let Some((_, stocks)) = indexed {
        for path in input.paths {
            let assembly = input.tools[&path.tool.0].assembly;
            let incoming = stocks.get(&path.op.0);
            let stock = incoming.map_or(input.stock, |stock| stock.as_ref() as &dyn StockView);
            let clearance = lowering_clearance(input.scene, assembly, Some(stock))
                .map_err(|e| e.to_string())?;
            let material = incoming.map(|stock| stock.material_fingerprint());
            by_op.insert(path.op.0.clone(), remembered(clearance, assembly, material));
        }
    }
    let mut options = LowerOptions {
        tolerance: input.tolerance,
        tool_axis_levers: levers,
        clearance_radius_mm: radius,
        indexed_rotaries: indexed
            .map(|(indexes, _)| indexes.clone())
            .unwrap_or_default(),
        ..LowerOptions::default()
    };
    let axes = input.machine.rotaries();
    if input.setup.start_joints.is_none()
        && axes
            .iter()
            .all(|axis| axis.side == chipwise_tools::RotarySide::Table)
    {
        // The distance source's box is the material box when its boundary
        // stays inside it, so only a boundary that may reach past it is built.
        let stock = if input.stock.boundary_within_bounds() {
            input.stock.material_bounds()
        } else {
            let source = input.stock.distance_source().map_err(|e| e.to_string())?;
            source.bounds()
        }
        .ok_or("Missing stock clearance bounds")?;
        let obstacles = input
            .scene
            .obstacles()
            .map(|obstacle| {
                let bounds = obstacle
                    .source
                    .bounds()
                    .ok_or_else(|| format!("Missing clearance bounds for {}", obstacle.name))?;
                Ok((
                    bounds,
                    obstacle.required_clearance + obstacle.allowance.max(0.0),
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        if axes.is_empty() {
            options.xyz_entry_clearance_z =
                Some(xyz_setup_top(input.setup, stock, obstacles) + options.rewind_distance_mm);
        } else {
            options.table_clearance_z = Some(
                table_sweep_top(input.machine, input.setup, stock, obstacles)
                    + options.rewind_distance_mm,
            );
        }
    }
    let all = AssemblyClearance {
        tools: &clearances,
        by_op,
    };
    let clearance: &dyn PoseClearance = match (indexed, clearances.as_slice()) {
        (None, [(_, only)]) => only,
        _ => &all,
    };
    let lowered = lower_reusing(
        input.paths,
        input.machine,
        input.setup,
        &options,
        Some(clearance),
        control,
        store,
    );
    // A retained path can also hit a machine body or block a transfer during
    // lowering. In that case replay its nominal motion with physical kinematics.
    let lowered = match lowered {
        Err(LoweringError::MachineCollision { .. } | LoweringError::RepositionBlocked { .. })
            if collision_preview =>
        {
            options.xyz_entry_clearance_z = None;
            options.table_clearance_z = None;
            lower_with_control(
                input.paths,
                &input.machine.without_bodies(),
                input.setup,
                &options,
                None,
                control,
            )
        }
        result => result,
    }?;
    Ok(LowerOutput {
        lowered,
        machine: input.machine.clone(),
        setup: input.setup.clone(),
        options,
        collision_preview,
    })
}

/// Upper bound on the machine-aligned work Z of the mounted material
/// through every table turn. A single axis sweeps circles. For a trunnion,
/// bound the inner sweep by a sphere and move its centre about the outer
/// pivot. Maxima of this convex bound occur at corners of the source box.
fn table_sweep_top(
    machine: &MachineModel,
    setup: &Setup,
    stock: Aabb3,
    obstacles: impl IntoIterator<Item = (Aabb3, f64)>,
) -> f64 {
    let axes = machine.rotaries();
    let inner = &axes[0];
    let pivot = Vec3::from_array(inner.pivot);
    let m = setup.work_from_part;
    let height = |point: Vec3| {
        let work = Vec3::from_array(std::array::from_fn(|i| {
            let row = &m[4 * i..];
            Vec3::new(row[0], row[1], row[2]).dot(point) + row[3]
        }));
        let delta = work - pivot;
        let direction = inner.direction.get();
        let centre = pivot + direction * direction.dot(delta);
        let radius = delta.cross(direction).length();
        if let Some(outer) = axes.get(1) {
            let base = Vec3::from_array(outer.pivot);
            base.z + centre.distance(base) + radius
        } else {
            centre.z + radius * direction.cross(Vec3::Z).length()
        }
    };
    std::iter::once((stock, 0.))
        .chain(obstacles)
        .flat_map(|(bounds, margin)| {
            (0..8).map(move |corner| {
                let point = std::array::from_fn(|i| {
                    if corner & (1 << i) == 0 {
                        bounds.min[i]
                    } else {
                        bounds.max[i]
                    }
                });
                height(Vec3::from_array(point)) + margin
            })
        })
        .fold(f64::NEG_INFINITY, f64::max)
}

pub(crate) fn xyz_setup_top(
    setup: &Setup,
    stock: Aabb3,
    obstacles: impl IntoIterator<Item = (Aabb3, f64)>,
) -> f64 {
    let [x, y, z, offset] = setup.work_from_part[8..12].try_into().unwrap();
    let normal = Vec3::new(x, y, z);
    let support = |bounds: Aabb3| {
        normal.dot(Vec3::new(
            if x < 0.0 { bounds.min.x } else { bounds.max.x },
            if y < 0.0 { bounds.min.y } else { bounds.max.y },
            if z < 0.0 { bounds.min.z } else { bounds.max.z },
        ))
    };
    obstacles
        .into_iter()
        .fold(support(stock), |top, (bounds, margin)| {
            top.max(support(bounds) + margin)
        })
        + offset
}

pub struct PostInput<'a> {
    pub dialect: &'a dyn tcp::Dialect,
    pub options: &'a tcp::Options,
    pub assignments: &'a BTreeMap<String, tcp::ToolAssignment>,
    pub operation_names: &'a BTreeMap<String, String>,
    pub work_offset: WorkOffset,
    pub header_comments: &'a [String],
}

/// Emit and independently read back TCP G-code using the lowering configuration.
pub fn post(lowering: &LowerOutput, input: PostInput<'_>) -> Result<tcp::Posted, ChainError> {
    post_with_blocks(lowering, input, None, None)
}

/// Post with optional verified formatter candidates and posted operations,
/// using the same readback checks. The result is the same without them.
pub fn post_with_blocks(
    lowering: &LowerOutput,
    input: PostInput<'_>,
    store: Option<&dyn tcp::BlockStore>,
    stretches: Option<&dyn tcp::StretchStore>,
) -> Result<tcp::Posted, ChainError> {
    if lowering.collision_preview {
        return Err("Resolve the toolpath collision before posting.".into());
    }
    let request = tcp::Request {
        lowered: &lowering.lowered,
        machine: &lowering.machine,
        setup: &lowering.setup,
        tools: input.assignments,
        operation_names: input.operation_names,
        work_offset: input.work_offset,
        header_comments: input.header_comments,
        lowering_options: Some(&lowering.options),
    };
    // A rotary machine whose controller has no TCP cannot run a TCP
    // program. Post the same motion with that controller's pivot post.
    let pivot = tcp::pivot_for(input.dialect, &lowering.machine);
    let dialect = pivot.as_deref().unwrap_or(input.dialect);
    let options = pivot.as_ref().map(|_| tcp::pivot_options(input.options));
    Ok(tcp::post_with_stretches(
        &request,
        dialect,
        options.as_ref().unwrap_or(input.options),
        store,
        stretches,
    )?)
}

/// Jerk-limited seconds for each lowered move as the controller would run
/// the post: G64 P from the certified per-operation caps on cut runs and
/// exact path elsewhere. `None` when the profile has no jerk limit.
pub fn controller_times(
    lowering: &LowerOutput,
    dialect: &dyn tcp::Dialect,
    options: &tcp::Options,
) -> Result<Option<chipwise_kinematics::jerk_time::MoveTimes>, String> {
    let request = tcp::Request {
        lowered: &lowering.lowered,
        machine: &lowering.machine,
        setup: &lowering.setup,
        tools: &BTreeMap::new(),
        operation_names: &BTreeMap::new(),
        work_offset: WorkOffset::G54,
        header_comments: &[],
        lowering_options: Some(&lowering.options),
    };
    let blends = tcp::controller_blend_mm(&request, dialect, options);
    chipwise_kinematics::jerk_time::move_times(
        &lowering.lowered,
        &lowering.machine,
        |i| blends.get(i).copied().unwrap_or(0.0),
        |_| false,
    )
    .map_err(|error| error.to_string())
}

/// Whether the post leaves corner blending to the controller's own mode.
pub fn controller_blends(options: &tcp::Options) -> bool {
    !matches!(
        options.path_mode,
        Some(chipwise_post::PathMode::Exact | chipwise_post::PathMode::Blend)
    )
}

/// Record that no operation's controller blending could be checked.
pub fn leave_blending_unchecked(paths: &[Toolpath], options: &mut tcp::Options, reason: &str) {
    options
        .unchecked_blends
        .extend(paths.iter().map(|path| tcp::UncheckedBlend {
            operation: path.op.0.clone(),
            at: None,
            reason: reason.into(),
        }));
}

/// What a setup's blending is certified against, as the values it is made
/// from: the part with the setup's allowance, the fixtures, and the authored
/// blank. [certify_blending_in] builds its scene from these and from nothing
/// else, so a hash of them names the scene.
pub struct BlendScene<'a> {
    pub part: &'a TriMesh,
    pub fixtures: &'a [FixtureMesh<'a>],
    /// Largest allowance left on the part by the setup's operations.
    pub allowance: f64,
    pub blank: StockBlank,
    /// Tolerance the blank's boundary is built to.
    pub blank_tolerance: f64,
}

type Digest = [u8; 16];

fn digest(hash: Sha256) -> Digest {
    let mut out = Digest::default();
    out.copy_from_slice(&hash.finalize()[..16]);
    out
}

fn hash_mesh(hash: &mut Sha256, mesh: &TriMesh) {
    hash.update((mesh.vertices().len() as u64).to_le_bytes());
    for vertex in mesh.vertices() {
        for value in [vertex.x, vertex.y, vertex.z] {
            hash.update(value.to_bits().to_le_bytes());
        }
    }
    hash.update((mesh.triangles().len() as u64).to_le_bytes());
    for triangle in mesh.triangles() {
        for index in triangle {
            hash.update(index.to_le_bytes());
        }
    }
}

impl BlendScene<'_> {
    /// Names everything [certify_blending_in] builds its scene from. `None`
    /// when the blank cannot be written down, and then nothing is
    /// remembered.
    fn identity(&self) -> Option<Digest> {
        let mut hash = Sha256::new();
        hash_mesh(&mut hash, self.part);
        hash.update(self.allowance.to_bits().to_le_bytes());
        hash.update((self.fixtures.len() as u64).to_le_bytes());
        for fixture in self.fixtures {
            hash.update((fixture.name.len() as u64).to_le_bytes());
            hash.update(fixture.name.as_bytes());
            hash_mesh(&mut hash, fixture.mesh);
            hash.update(fixture.clearance_mm.to_bits().to_le_bytes());
        }
        hash.update(serde_json::to_vec(&self.blank).ok()?);
        hash.update(self.blank_tolerance.to_bits().to_le_bytes());
        Some(digest(hash))
    }
}

/// Whether an operation's moves were swept clear for blending, kept by what
/// was asked.
///
/// That answer depends only on the scene, the tool assembly, the tool axis,
/// the operation's blend-candidate moves and the three numbers the sweeps
/// are run with. The key is a hash of exactly those, so an answer taken
/// from the memo is the answer certifying again would give. It holds no
/// reference to a job or a plan and can be shared by every setup posted in
/// a process.
#[derive(Default)]
pub struct BlendMemo {
    answers: std::sync::Mutex<std::collections::HashMap<Digest, Option<usize>>>,
    reused: std::sync::atomic::AtomicUsize,
    certified: std::sync::atomic::AtomicUsize,
}

impl BlendMemo {
    /// Past this many answers the memo starts again from empty.
    const LIMIT: usize = 1 << 16;

    /// Operations answered from the memo, and operations swept, since it
    /// was made.
    pub fn counts(&self) -> (usize, usize) {
        use std::sync::atomic::Ordering;
        (
            self.reused.load(Ordering::Relaxed),
            self.certified.load(Ordering::Relaxed),
        )
    }

    /// The first move swept blocked, or `None` when all are clear.
    fn answer(&self, key: Digest, sweep: impl FnOnce() -> Option<usize>) -> Option<usize> {
        use std::sync::atomic::Ordering;
        if let Some(&known) = self.answers.lock().expect("blend memo").get(&key) {
            self.reused.fetch_add(1, Ordering::Relaxed);
            return known;
        }
        let clear = sweep();
        self.certified.fetch_add(1, Ordering::Relaxed);
        let mut answers = self.answers.lock().expect("blend memo");
        if answers.len() >= Self::LIMIT {
            answers.clear();
        }
        answers.insert(key, clear);
        clear
    }
}

/// [certify_blending] against a scene built here from `scene`'s values.
/// With a `memo`, an operation whose moves, tool and scene it has already
/// answered for is not swept again; the caps come out the same either way.
pub fn certify_blending_in(
    lowering: &LowerOutput,
    paths: &[Toolpath],
    scene: &BlendScene<'_>,
    tools: &BTreeMap<String, LowerTool<'_>>,
    options: &mut tcp::Options,
    memo: Option<&BlendMemo>,
) {
    // The blank outlives the scene that borrows it.
    let blank = AnalyticStock::new(scene.blank, scene.blank_tolerance);
    let clearance = clearance_scene(scene.part, scene.fixtures, scene.allowance);
    let (Ok(blank), Ok(clearance)) = (&blank, clearance) else {
        if controller_blends(options) {
            leave_blending_unchecked(paths, options, "the setup's scene cannot be built");
        } else {
            options.path_mode = Some(chipwise_post::PathMode::Exact);
        }
        return;
    };
    let memo = memo.and_then(|memo| Some((memo, scene.identity()?)));
    certify(lowering, paths, clearance, blank, tools, options, memo);
}

/// Bound per-operation blending against the setup's clearance scene.
/// The caller includes the original stock as a non-cutting assembly obstacle.
///
/// With [PathMode::Blend](chipwise_post::PathMode::Blend), each operation's
/// G64 P cap is certified on its cut runs, or zero. When the post sets no
/// path mode, the machine profile's controller blend rounds every corner
/// between an operation's lines and rapids: the chord across each corner
/// is swept, and an operation with a corner that cannot be shown clear is
/// recorded in [tcp::Options::unchecked_blends].
pub fn certify_blending<'scene>(
    lowering: &LowerOutput,
    paths: &[Toolpath],
    scene: ClearanceScene<'scene>,
    stock: &'scene dyn StockView,
    tools: &BTreeMap<String, LowerTool<'_>>,
    options: &mut tcp::Options,
) {
    certify(lowering, paths, scene, stock, tools, options, None);
}

fn certify<'scene>(
    lowering: &LowerOutput,
    paths: &[Toolpath],
    mut scene: ClearanceScene<'scene>,
    stock: &'scene dyn StockView,
    tools: &BTreeMap<String, LowerTool<'_>>,
    options: &mut tcp::Options,
    memo: Option<(&BlendMemo, Digest)>,
) {
    let controller = controller_blends(options);
    let stock = stock.distance_source();
    if !lowering.machine.bodies().is_empty()
        || !stock.is_ok_and(|source| {
            scene
                .add_source("original blank", ObstacleKind::Stock, source, 0.0, 0.0)
                .is_ok()
        })
    {
        if controller {
            leave_blending_unchecked(
                paths,
                options,
                "the machine bodies or the stock cannot be swept",
            );
        } else {
            options.path_mode = Some(chipwise_post::PathMode::Exact);
        }
        return;
    }
    // A controller rounds a corner only as wide as holding the feed needs,
    // v² / a with its acceleration, and a bare G64 no further than half of
    // either block.
    let machine = lowering.machine.machine();
    let acceleration = lowering
        .machine
        .linear()
        .iter()
        .filter_map(|joint| joint.max_acceleration)
        .fold(f64::INFINITY, f64::min);
    let speed_radius = |motion: &TcpMove| {
        let mm_min = match motion.feed {
            chipwise_toolpath::Feed::Rapid => machine.max_rapid_mm_min.unwrap_or(f64::INFINITY),
            chipwise_toolpath::Feed::PerMinute(feed) => feed.min(machine.max_feed_mm_min),
            chipwise_toolpath::Feed::PerRevolution(feed) => {
                (feed * motion.spindle_rpm.unwrap_or(0.)).min(machine.max_feed_mm_min)
            }
        };
        (mm_min / 60.).powi(2) / acceleration
    };
    let controller_mm = lowering
        .machine
        .machine()
        .controller_blend_mm()
        .unwrap_or(f64::INFINITY);
    let mut target = ClearanceScene::with_backend(scene.backend());
    for part in scene
        .obstacles()
        .filter(|body| body.kind == ObstacleKind::Part)
    {
        target
            .add_source(part.name, part.kind, part.source, 0.0, 0.0)
            .expect("zero clearance and allowance are valid for the target");
    }
    let budget = lowering.options.tolerance;
    let rounding_mm = budget.share(ToleranceStage::Post) * 0.5;
    let cap = options.blend_tolerance_mm.unwrap_or(0.01);
    let mut runs = vec![Vec::new(); lowering.lowered.ops.len()];
    for motion in lowering.lowered.moves() {
        let line = if controller {
            matches!(motion.motion, TcpMotion::Linear | TcpMotion::Rapid)
                && motion.from[..3] != motion.to[..3]
        } else {
            tcp::blend_candidate(motion)
        };
        if line {
            runs[motion.op].push(motion);
        }
    }
    for (path, moves) in paths.iter().zip(runs) {
        // The controller rounds an operation that needs exact path too, since
        // the post no longer sets G61 for it.
        if (!controller && options.exact_operations.contains(&path.op.0)) || moves.is_empty() {
            continue;
        }
        let blend_mm = if controller {
            controller_mm
        } else {
            let extra_stage_use: f64 = ToleranceStage::ALL
                .into_iter()
                .filter(|&stage| stage != ToleranceStage::Post)
                .map(|stage| (path.tolerance.used(stage) - budget.share(stage)).max(0.0))
                .sum();
            tcp::blend_tolerance_mm(budget, cap.min(rounding_mm - extra_stage_use))
        };
        // A G64 P cap is swept along whole cut moves with the rounding as
        // margin. The controller's rounding is swept where it happens: the
        // chord across each corner, its deepest cut-in. The chord starts and
        // ends on the programmed path, which may touch a finished face, so it
        // needs no margin; the replay checks the posted coordinates.
        let (swept, corners): (Vec<[Joints; 2]>, Vec<usize>) = if controller {
            moves
                .windows(2)
                .enumerate()
                .filter_map(|(index, pair)| {
                    Some((
                        corner_chord(pair[0], pair[1], blend_mm, speed_radius)?,
                        index,
                    ))
                })
                .unzip()
        } else {
            (
                moves
                    .iter()
                    .map(|motion| [motion.from, motion.to])
                    .collect(),
                Vec::new(),
            )
        };
        let margin = if controller {
            0.0
        } else {
            blend_mm + rounding_mm
        };
        let mesh_share = budget
            .share(ToleranceStage::Tessellation)
            .max(path.tolerance.used(ToleranceStage::Tessellation));
        let mesh_tolerance = budget.total() - mesh_share;
        let assembly = tools[&path.tool.0].assembly;
        let pose = |joints: Joints| ToolPose {
            tip: Point3::new(joints[0], joints[1], joints[2]),
            axis: Unit3::new(Vec3::new(
                lowering.setup.work_from_part[8],
                lowering.setup.work_from_part[9],
                lowering.setup.work_from_part[10],
            ))
            .expect("validated rigid setup"),
        };
        let contact_tolerance = budget.share(ToleranceStage::Contact).min(0.003);
        let axis = [8, 9, 10].map(|index| lowering.setup.work_from_part[index]);
        // Everything the sweeps below read, and nothing else.
        let key = memo.and_then(|(_, scene)| {
            let assembly = serde_json::to_vec(assembly).ok()?;
            let mut hash = Sha256::new();
            hash.update(scene);
            hash.update((assembly.len() as u64).to_le_bytes());
            hash.update(&assembly);
            for value in axis
                .into_iter()
                .chain([contact_tolerance, margin, mesh_tolerance])
            {
                hash.update(value.to_bits().to_le_bytes());
            }
            hash.update((swept.len() as u64).to_le_bytes());
            for [from, to] in &swept {
                for value in from[..3].iter().chain(&to[..3]) {
                    hash.update(value.to_bits().to_le_bytes());
                }
            }
            // Equal chords can span different programmed legs. Their
            // clearance decides whether a blocked chord is due to rounding.
            hash.update((corners.len() as u64).to_le_bytes());
            for &first in &corners {
                for point in [moves[first].from, moves[first].to, moves[first + 1].to] {
                    for value in &point[..3] {
                        hash.update(value.to_bits().to_le_bytes());
                    }
                }
            }
            Some(digest(hash))
        });
        let sweep = |segments: &[[Joints; 2]]| -> Option<Vec<bool>> {
            let curves = segments
                .iter()
                .map(|[from, to]| LinearMove::new(pose(*from), pose(*to), assembly))
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            let clearance = swept_clearance_batch(
                &scene,
                assembly,
                &curves,
                SweepOptions {
                    tolerance: contact_tolerance,
                    required_margin: margin,
                    ..SweepOptions::default()
                },
            );
            let gouge = swept_gouge_batch(
                &target,
                assembly,
                &curves,
                SweepOptions {
                    tolerance: mesh_tolerance,
                    required_margin: margin,
                    ..SweepOptions::default()
                },
            );
            Some(
                clearance
                    .into_iter()
                    .zip(gouge)
                    .map(|(clearance, gouge)| {
                        clearance.is_ok_and(|report| matches!(report.status, SweepStatus::Clear))
                            && gouge.is_ok_and(|report| matches!(report.status, SweepStatus::Clear))
                    })
                    .collect(),
            )
        };
        // A corner's chord is blocked only where both of its programmed legs
        // sweep clear: otherwise the doubt is the path's own, which the
        // replay checks, and not the rounding's.
        let rounding_blocks = |index: usize| {
            let Some(&first) = corners.get(index) else {
                return true;
            };
            let legs = [moves[first], moves[first + 1]].map(|motion| [motion.from, motion.to]);
            sweep(&legs).is_some_and(|clear| clear.iter().all(|&clear| clear))
        };
        // The first swept segment that could reach the part or stock.
        let first_blocked = || {
            swept
                .chunks(256)
                .enumerate()
                .find_map(|(chunk_index, chunk)| {
                    let Some(clear) = sweep(chunk) else {
                        return Some(chunk_index * 256);
                    };
                    clear
                        .iter()
                        .enumerate()
                        .map(|(index, &clear)| (chunk_index * 256 + index, clear))
                        .find(|&(index, clear)| !clear && (!controller || rounding_blocks(index)))
                        .map(|(index, _)| index)
                })
        };
        let checked = blend_mm > 0.0 && mesh_tolerance > margin;
        let blocked = if checked {
            match memo.zip(key) {
                Some(((memo, _), key)) => memo.answer(key, first_blocked),
                None => first_blocked(),
            }
        } else {
            Some(0)
        };
        if controller {
            if let Some(index) = blocked {
                // The corner, midway along its chord.
                let at = swept
                    .get(index)
                    .filter(|_| checked)
                    .map(|[from, to]| std::array::from_fn(|axis| from[axis].midpoint(to[axis])));
                let reason = if blend_mm.is_finite() {
                    format!(
                        "rounding a corner by up to {blend_mm} mm could reach the part or stock"
                    )
                } else {
                    "rounding a corner without a path tolerance could reach the part or stock"
                        .to_owned()
                };
                options.unchecked_blends.push(tcp::UncheckedBlend {
                    operation: path.op.0.clone(),
                    at,
                    reason,
                });
            }
        } else {
            options.operation_blend_caps_mm.insert(
                path.op.0.clone(),
                if blocked.is_none() { blend_mm } else { 0.0 },
            );
        }
    }
}

/// The chord a controller cuts across the corner where `before` meets
/// `after`, rounding it by at most `deviation_mm` and by no more than half of
/// either block, like the cycle-time model. `None` where the blocks do not
/// meet, run straight on or reverse, since those corners are not rounded.
/// `speed_radius` bounds the fillet as the controller's speed does: it rounds
/// no tighter than the slower block's feed needs at its acceleration, and no
/// wider either.
fn corner_chord(
    before: &TcpMove,
    after: &TcpMove,
    deviation_mm: f64,
    speed_radius: impl Fn(&TcpMove) -> f64,
) -> Option<[Joints; 2]> {
    if before.to != after.from {
        return None;
    }
    let point = |joints: Joints| Vec3::new(joints[0], joints[1], joints[2]);
    let corner = point(before.to);
    let incoming = corner - point(before.from);
    let outgoing = point(after.to) - corner;
    let (before_mm, after_mm) = (incoming.length(), outgoing.length());
    let cosine = incoming
        .normalize_or_zero()
        .dot(outgoing.normalize_or_zero());
    if !(-1.0 + 1e-9..1.0 - 1e-9).contains(&cosine) {
        return None;
    }
    let sin_half = ((1.0 - cosine) / 2.0).sqrt();
    let cos_half = ((1.0 + cosine) / 2.0).sqrt();
    // A tangent fillet of radius r misses the corner by r (sec(turn / 2) - 1)
    // and leaves each block r tan(turn / 2) from it.
    let radius = (deviation_mm * cos_half * (1.0 + cos_half) / sin_half.powi(2))
        .min(speed_radius(before).min(speed_radius(after)));
    let setback = (radius * sin_half / cos_half).min(0.5 * before_mm.min(after_mm));
    let at = |position: Vec3| {
        let mut joints = before.to;
        joints[..3].copy_from_slice(&position.to_array());
        joints
    };
    Some([
        at(corner - incoming / before_mm * setback),
        at(corner + outgoing / after_mm * setback),
    ])
}

struct AssemblyClearance<'a> {
    tools: &'a [(&'a str, Remembered<'a>)],
    by_op: BTreeMap<String, Remembered<'a>>,
}

/// Answers to lowering's reposition clearance questions, kept by what was
/// asked.
///
/// An answer depends only on the clearance scene, the stock it was checked
/// against, the tool assembly and the poses and travel bounds of the
/// question. The key is a hash of exactly those, so an answer taken from the
/// memo is the one checking again would give. Like [BlendMemo] it holds no
/// reference to a job and can serve every lowering in a process: the motion
/// summary, the posting for the simulation and later revisions.
#[derive(Default)]
pub struct ClearanceMemo {
    answers: std::sync::Mutex<std::collections::HashMap<Digest, Result<(), usize>>>,
    reused: std::sync::atomic::AtomicUsize,
    checked: std::sync::atomic::AtomicUsize,
}

impl ClearanceMemo {
    /// Past this many answers the memo starts again from empty.
    const LIMIT: usize = 1 << 18;

    /// Questions answered from the memo, and questions checked, since it
    /// was made.
    pub fn counts(&self) -> (usize, usize) {
        use std::sync::atomic::Ordering;
        (
            self.reused.load(Ordering::Relaxed),
            self.checked.load(Ordering::Relaxed),
        )
    }

    fn answer(&self, key: Digest, check: impl FnOnce() -> Result<(), usize>) -> Result<(), usize> {
        use std::sync::atomic::Ordering;
        if let Some(&known) = self.answers.lock().expect("clearance memo").get(&key) {
            self.reused.fetch_add(1, Ordering::Relaxed);
            return known;
        }
        let answer = check();
        self.checked.fetch_add(1, Ordering::Relaxed);
        let mut answers = self.answers.lock().expect("clearance memo");
        if answers.len() >= Self::LIMIT {
            answers.clear();
        }
        answers.insert(key, answer);
        answer
    }
}

/// A tool's reposition clearance whose path answers go through a memo
/// under the key that names its scene, stock and assembly.
struct Remembered<'a> {
    clearance: ContactPoseClearance<'a>,
    memo: Option<(&'a ClearanceMemo, Digest)>,
}

impl PoseClearance for Remembered<'_> {
    fn machine_geometry(&self, id: &str) -> Option<MachineGeometry<'_>> {
        self.clearance.machine_geometry(id)
    }

    fn pose_margin(&self, tip: Point3, axis: Unit3) -> f64 {
        self.clearance.pose_margin(tip, axis)
    }

    fn translation_is_clear(&self, from: Point3, to: Point3, axis: Unit3) -> bool {
        self.clearance.translation_is_clear(from, to, axis)
    }

    fn rotation_is_clear(
        &self,
        center: Point3,
        direction: Unit3,
        tip: Point3,
        axis: Unit3,
        travel: f64,
    ) -> bool {
        self.clearance
            .rotation_is_clear(center, direction, tip, axis, travel)
    }

    fn path_clear(&self, poses: &[(Point3, Unit3)], bounds: &[f64]) -> Result<(), usize> {
        let Some((memo, key)) = self.memo else {
            return self.clearance.path_clear(poses, bounds);
        };
        let mut hash = Sha256::new();
        hash.update(key);
        hash.update((poses.len() as u64).to_le_bytes());
        for (tip, axis) in poses {
            for value in tip.to_array().into_iter().chain(axis.get().to_array()) {
                hash.update(value.to_bits().to_le_bytes());
            }
        }
        for bound in bounds {
            hash.update(bound.to_bits().to_le_bytes());
        }
        memo.answer(digest(hash), || self.clearance.path_clear(poses, bounds))
    }
}

impl PoseClearance for AssemblyClearance<'_> {
    fn machine_geometry(&self, id: &str) -> Option<MachineGeometry<'_>> {
        self.tools
            .iter()
            .find(|(tool, _)| *tool == id)?
            .1
            .machine_geometry(id)
    }

    fn pose_margin(&self, tip: Point3, axis: Unit3) -> f64 {
        self.tools
            .iter()
            .map(|(_, tool)| tool.pose_margin(tip, axis))
            .fold(f64::INFINITY, f64::min)
    }

    fn translation_is_clear(&self, from: Point3, to: Point3, axis: Unit3) -> bool {
        self.tools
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
        self.tools
            .iter()
            .all(|(_, tool)| tool.rotation_is_clear(center, direction, tip, axis, travel))
    }

    fn path_clear(&self, poses: &[(Point3, Unit3)], bounds: &[f64]) -> Result<(), usize> {
        self.tools
            .iter()
            .filter_map(|(_, tool)| tool.path_clear(poses, bounds).err())
            .min()
            .map_or(Ok(()), Err)
    }

    fn for_operation(&self, operation: &str) -> Option<&dyn PoseClearance> {
        self.by_op
            .get(operation)
            .map(|tool| tool as &dyn PoseClearance)
    }
}

/// Plan rotary roughing, merging runs of samples that lie on a line within
/// the fitting budget before linking. Contact sampling resolves each ring
/// at micron steps where a flat cutter's rim rides the part; the merged
/// chords stay within the fitting share of the tolerance, which is the
/// stage for arc fitting and smoothing, so linking, stock commits and the
/// posted program handle a fraction of the moves.
pub(crate) fn plan_rotary_rough(
    operation: &OpInput<'_>,
    input: PlanInput<'_, '_>,
    backend: ContactBackend,
) -> Result<PlannedOperation, NextPlanError> {
    let options = chipwise_chain::planning_options(&input.link_options);
    let (planned, _) = chipwise_chain::with_planning_environment_with_backend(
        operation,
        input,
        backend,
        |op, env, linker| {
            let mut resolved = pipeline::resolve_with_options(op, env, &options)?;
            let fitting = env.tolerance.share(ToleranceStage::Fitting)
                - resolved.tolerance.used(ToleranceStage::Fitting);
            let gauge = env.assembly.reach().max(1.0);
            if fitting > 0.0 {
                for pass in &mut resolved.passes {
                    merge_collinear(pass, fitting, gauge);
                }
                resolved
                    .tolerance
                    .record(
                        ToleranceStage::Fitting,
                        env.tolerance.share(ToleranceStage::Fitting),
                    )
                    .map_err(|error| {
                        chipwise_camcore::pipeline::PlanError::new(
                            &op.op,
                            chipwise_camcore::pipeline::Stage::Linking,
                            None,
                            chipwise_camcore::pipeline::PlanErrorKind::ToleranceNotAchievable,
                            error.to_string(),
                        )
                    })?;
            }
            let path = pipeline::link_resolved(op, env, linker, &resolved)?;
            let mut planned = PlannedOperation::with_path(path, op.allowance);
            planned.fixture_leftovers = resolved.fixture_leftovers;
            planned.avoidance = resolved.avoidance;
            Ok(planned)
        },
    )
    .map_err(|failure| plan_error(operation, failure))?;
    Ok(planned)
}

/// Largest run of samples merged into one chord, which bounds the work.
const MERGE_WINDOW: usize = 256;

/// Drop the interior samples of runs that a single chord follows within
/// `tolerance` mm at the tip and, for the axis, at `gauge` mm up the tool.
/// A run shares one move kind, feed and tag and stays on contact; a pass
/// with explicit curves is left as it is.
fn merge_collinear(pass: &mut pipeline::ResolvedPass, tolerance: f64, gauge: f64) {
    let samples = &pass.samples;
    let n = samples.len();
    let parallel = |len: usize| len == 0 || len == n;
    if n < 3
        || !pass.curves.is_empty()
        || !parallel(pass.axis_decisions.len())
        || !parallel(pass.off_contact.len())
        || pass.guide_parameters.as_ref().is_some_and(|g| g.len() != n)
    {
        return;
    }
    let lifted = |i: usize| pass.off_contact.get(i).is_some_and(Option::is_some);
    let same = |a: usize, b: usize| {
        samples[a].kind == samples[b].kind
            && samples[a].feed == samples[b].feed
            && samples[a].tag == samples[b].tag
    };
    let fits = |a: usize, j: usize| {
        let (from, to) = (&samples[a], &samples[j]);
        let chord = to.tip - from.tip;
        let length = chord.length();
        let angle = from.axis.get().angle_between(to.axis.get());
        if length <= 0.0 || angle > std::f64::consts::FRAC_PI_2 {
            return false;
        }
        (a + 1..j).all(|k| {
            let at = samples[k].tip;
            let t = ((at - from.tip).dot(chord) / (length * length)).clamp(0.0, 1.0);
            let off = at.distance(from.tip + chord * t);
            let axis = from.axis.get().lerp(to.axis.get(), t).normalize_or_zero();
            let tilt = axis.angle_between(samples[k].axis.get());
            off <= tolerance && tilt * gauge <= tolerance
        })
    };
    let mut keep = vec![0];
    let mut anchor = 0;
    let mut end = 1;
    while end < n {
        let next = end + 1;
        let extend = next < n
            && next - anchor <= MERGE_WINDOW
            && same(end, next)
            && !lifted(end)
            && !lifted(next)
            && fits(anchor, next);
        if extend {
            end = next;
        } else {
            keep.push(end);
            anchor = end;
            end += 1;
        }
    }
    if keep.len() == n {
        return;
    }
    pick(&mut pass.samples, &keep, n);
    pick(&mut pass.axis_decisions, &keep, n);
    pick(&mut pass.off_contact, &keep, n);
    if let Some(parameters) = pass.guide_parameters.as_mut() {
        pick(parameters, &keep, n);
    }
}

/// Keep the listed indices of a per-sample vector of `n` entries.
fn pick<T>(items: &mut Vec<T>, keep: &[usize], n: usize) {
    if items.len() == n {
        let mut index = 0;
        items.retain(|_| {
            let kept = keep.binary_search(&index).is_ok();
            index += 1;
            kept
        });
    }
}

#[cfg(test)]
mod machine_scene_tests {
    use chipwise_geom::{Aabb3, Point3};
    use chipwise_stockview::{AnalyticStock, StockBlank};

    use super::machine_scene;

    #[test]
    fn table_clearance_covers_stock_and_fixtures_through_a_full_turn() {
        let mut machine = chipwise_kinematics::profiles::named("xyza-table").unwrap();
        machine.zero_on_a_axis();
        let stock = Aabb3 {
            min: Point3::new(-100., -3., -4.),
            max: Point3::new(100., 3., 4.),
        };
        let jaw = Aabb3 {
            min: Point3::new(0., -12., -5.),
            max: Point3::new(5., 0., 0.),
        };
        let top = super::table_sweep_top(&machine, &Default::default(), stock, [(jaw, 2.)]);
        assert_eq!(top, 15.);
    }

    /// From #154: the machine bodies clear the original blank. A round
    /// blank's tessellated boundary sits inside the true cylinder, so it is
    /// held at its tessellation error; a box is exact.
    #[test]
    fn a_round_blank_is_grown_by_its_tessellation_error() {
        let part =
            crate::engine::environment::box_mesh(Point3::new(0., 0., 0.), Point3::new(1., 1., 1.))
                .unwrap();
        let clearance = |blank: StockBlank| {
            let stock = AnalyticStock::new(blank, 0.05).unwrap();
            let scene = machine_scene(&part, &[], &stock, None).unwrap();
            scene
                .obstacles()
                .find(|obstacle| obstacle.name == "original blank")
                .unwrap()
                .required_clearance
        };
        let boxed = clearance(StockBlank::Box(Aabb3 {
            min: Point3::new(-1., -1., -1.),
            max: Point3::new(2., 2., 2.),
        }));
        let round = clearance(StockBlank::Cylinder {
            start: Point3::new(-1., 0.5, 0.5),
            end: Point3::new(2., 0.5, 0.5),
            radius: 2.,
        });
        assert_eq!(boxed, 0.0);
        assert!((round - 0.05).abs() < 1e-12, "{round}");
    }

    /// From #186: once earlier setups have cut the stock, the machine bodies
    /// clear the stock the setup starts from instead of the blank, held at
    /// its sampling error.
    #[test]
    fn a_later_setup_clears_its_entry_stock() {
        use chipwise_stockview::{DexelSettings, DexelStock, StockView};

        let part =
            crate::engine::environment::box_mesh(Point3::new(0., 0., 0.), Point3::new(1., 1., 1.))
                .unwrap();
        let bounds = Aabb3 {
            min: Point3::new(-1., -1., -1.),
            max: Point3::new(2., 2., 2.),
        };
        let blank = AnalyticStock::new(StockBlank::Box(bounds), 0.05).unwrap();
        let entry = DexelStock::new(StockBlank::Box(bounds), DexelSettings::default()).unwrap();
        let scene = machine_scene(&part, &[], &blank, Some(&entry)).unwrap();
        let names: Vec<_> = scene.obstacles().map(|obstacle| obstacle.name).collect();
        assert!(!names.contains(&"original blank"), "{names:?}");
        let stock = scene
            .obstacles()
            .find(|obstacle| obstacle.name == "entry stock")
            .unwrap();
        assert!((stock.required_clearance - entry.sampling_error()).abs() < 1e-12);
        assert!(stock.required_clearance > 0.0);
    }
}
