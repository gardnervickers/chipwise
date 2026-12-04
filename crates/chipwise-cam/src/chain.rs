//! The app's plan, lower and post chain.
//!
//! Planning and linking call `chipwise_gate::chain` so the app and the gate share one
//! pipeline. Lowering and posting mirror that chain with the cancellation control,
//! dialect options and operation labels the workbench needs; move them onto the gate's
//! `lower` and `post` once those accept the same inputs.

use std::collections::{BTreeMap, BTreeSet};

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
use chipwise_geom::{
    Aabb3, Point2, Point3, TriMesh, Unit3, Vec3,
    glam::DMat4,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use chipwise_kinematics::{
    Joints, LowerOptions, Lowered, LoweredItem, MachineGeometry, MachineModel, PoseClearance,
    Setup,
    lower::{LowerControl, lower_with_control},
};
use chipwise_post::{WorkOffset, tcp};
use chipwise_stockview::{DexelStock, StockView};
use chipwise_toolpath::{MoveKind, Span, Toolpath};

use crate::engine::{NextPlanError, OperationExecution, PlannedOperation};

pub use chipwise_gate::chain::{FixtureMesh, PlanInput, Planned};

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
    chipwise_gate::chain::plan_and_link_with_backend(operation, input, backend)
        .map_err(|failure| plan_error(operation, failure))
}

pub(crate) fn plan_roughing(
    operation: &OpInput<'_>,
    input: PlanInput<'_, '_>,
    backend: ContactBackend,
) -> Result<PlannedOperation, NextPlanError> {
    let enabled = input.link_options.chip_clearance;
    let work_from_part = DMat4::from_cols_array(&input.setup.work_from_part).transpose();
    let mut options = chipwise_gate::chain::planning_options(&input.link_options);
    options.trim_setup_fixtures = true;
    let (planned, _) = chipwise_gate::chain::with_planning_environment_with_backend(
        operation,
        input,
        backend,
        |op, env, linker| {
            let resolved = pipeline::resolve_with_options(op, env, &options)?;
            let path = pipeline::link_resolved(op, env, linker, &resolved)?;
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
) -> Result<(Toolpath, pipeline::ResolvedOperation), NextPlanError> {
    let prefix = input.link_options.entry_probe.is_some()
        && operation
            .chart
            .lift(Point2::ZERO, 0.0)
            .is_ok_and(|point| point.normal == Unit3::Z)
        && input.stock.entry_probe_bounds().is_some();
    let mut options = pipeline::PlanOptions {
        trim_setup_fixtures: true,
        ..chipwise_gate::chain::planning_options(&input.link_options)
    };
    options.local_stock_bounds |= prefix;
    chipwise_gate::chain::with_planning_environment_with_backend(
        operation,
        input,
        backend,
        |op, env, linker| {
            let resolved = pipeline::resolve_with_options(op, env, &options)?;
            let path = pipeline::link_resolved(op, env, linker, &resolved)?;
            Ok((path, resolved))
        },
    )
    .map(|(planned, _)| planned)
    .map_err(|failure| plan_error(operation, failure))
}

fn plan_error(operation: &OpInput<'_>, failure: chipwise_gate::Failure) -> NextPlanError {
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
}

pub struct LowerOutput {
    pub lowered: Lowered,
    pub machine: MachineModel,
    setup: Setup,
    options: LowerOptions,
}

impl LowerOutput {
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
pub fn lower(input: LowerInput<'_>, control: &LowerControl<'_>) -> Result<LowerOutput, String> {
    lower_program(input, control, None)
}

/// Lower a rotary setup using the operation's physical index, active
/// assembly, and material present at its boundary.
pub fn lower_indexed(
    input: LowerInput<'_>,
    control: &LowerControl<'_>,
    indexes: &BTreeMap<String, Joints>,
    stock: &BTreeMap<String, DexelStock>,
) -> Result<LowerOutput, String> {
    lower_program(input, control, Some((indexes, stock)))
}

fn lower_program(
    input: LowerInput<'_>,
    control: &LowerControl<'_>,
    indexed: Option<(&BTreeMap<String, Joints>, &BTreeMap<String, DexelStock>)>,
) -> Result<LowerOutput, String> {
    let mut clearances = Vec::new();
    let mut by_op = BTreeMap::new();
    let mut levers = BTreeMap::new();
    let mut radius = 0.0_f64;
    let tool_ids: BTreeSet<_> = input.paths.iter().map(|path| &path.tool.0).collect();
    for id in tool_ids {
        let tool = input
            .tools
            .get(id)
            .ok_or_else(|| format!("Missing assembly for tool {id}"))?;
        let clearance = lowering_clearance(input.scene, tool.assembly, Some(input.stock))
            .map_err(|e| e.to_string())?;
        radius = radius.max(clearance.clearance_radius_mm());
        clearances.push((id.as_str(), clearance));
        levers.insert(
            id.clone(),
            tool.axis_lever_mm.unwrap_or_else(|| tool.assembly.reach()),
        );
    }
    if let Some((_, stocks)) = indexed {
        for path in input.paths {
            let assembly = input.tools[&path.tool.0].assembly;
            let stock = stocks.get(&path.op.0).map_or(input.stock, |stock| stock);
            let clearance = lowering_clearance(input.scene, assembly, Some(stock))
                .map_err(|e| e.to_string())?;
            by_op.insert(path.op.0.clone(), clearance);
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
    if input.machine.rotaries().is_empty() && input.setup.start_joints.is_none() {
        let stock = input.stock.distance_source().map_err(|e| e.to_string())?;
        let stock = stock.bounds().ok_or("Missing stock clearance bounds")?;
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
        options.xyz_entry_clearance_z =
            Some(xyz_setup_top(input.setup, stock, obstacles) + options.rewind_distance_mm);
    }
    let all = AssemblyClearance {
        tools: &clearances,
        by_op,
    };
    let clearance: &dyn PoseClearance = match (indexed, clearances.as_slice()) {
        (None, [(_, only)]) => only,
        _ => &all,
    };
    let lowered = lower_with_control(
        input.paths,
        input.machine,
        input.setup,
        &options,
        Some(clearance),
        control,
    )
    .map_err(|e| e.to_string())?;
    Ok(LowerOutput {
        lowered,
        machine: input.machine.clone(),
        setup: input.setup.clone(),
        options,
    })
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
pub fn post(lowering: &LowerOutput, input: PostInput<'_>) -> Result<tcp::Posted, String> {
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
    // program. Post the same motion with the pivot arithmetic done here.
    let pivot;
    let dialect = if input.dialect.id() == "linuxcnc-tcp"
        && !lowering.machine.has_tcp()
        && !lowering.machine.rotaries().is_empty()
    {
        pivot = tcp::lookup("linuxcnc-pivot").ok_or("The LinuxCNC pivot post is not registered")?;
        pivot.as_ref()
    } else {
        input.dialect
    };
    tcp::post(&request, dialect, input.options).map_err(|e| e.to_string())
}

/// Bound per-operation blending against the setup's clearance scene.
/// The caller includes the original stock as a non-cutting assembly obstacle.
pub fn certify_blending<'scene>(
    lowering: &LowerOutput,
    paths: &[Toolpath],
    mut scene: ClearanceScene<'scene>,
    stock: &'scene dyn StockView,
    tools: &BTreeMap<String, LowerTool<'_>>,
    options: &mut tcp::Options,
) {
    let stock = stock.distance_source();
    if !lowering.machine.bodies().is_empty()
        || !stock.is_ok_and(|source| {
            scene
                .add_source("original blank", ObstacleKind::Stock, source, 0.0, 0.0)
                .is_ok()
        })
    {
        options.path_mode = Some(chipwise_post::PathMode::Exact);
        return;
    }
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
    for item in &lowering.lowered.items {
        if let LoweredItem::Move(motion) = item
            && tcp::blend_candidate(motion)
        {
            runs[motion.op].push(motion);
        }
    }
    for (path, moves) in paths.iter().zip(runs) {
        if options.exact_operations.contains(&path.op.0) || moves.is_empty() {
            continue;
        }
        let extra_stage_use: f64 = ToleranceStage::ALL
            .into_iter()
            .filter(|&stage| stage != ToleranceStage::Post)
            .map(|stage| (path.tolerance.used(stage) - budget.share(stage)).max(0.0))
            .sum();
        let cap = cap.min(rounding_mm - extra_stage_use);
        let blend_mm = tcp::blend_tolerance_mm(budget, cap);
        let margin = blend_mm + rounding_mm;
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
        let clear = blend_mm > 0.0
            && mesh_tolerance > margin
            && moves.chunks(256).all(|chunk| {
                let curves = chunk
                    .iter()
                    .map(|motion| LinearMove::new(pose(motion.from), pose(motion.to), assembly))
                    .collect::<Result<Vec<_>, _>>();
                curves.is_ok_and(|curves| {
                    swept_clearance_batch(
                        &scene,
                        assembly,
                        &curves,
                        SweepOptions {
                            tolerance: budget.share(ToleranceStage::Contact).min(0.003),
                            required_margin: margin,
                            ..SweepOptions::default()
                        },
                    )
                    .into_iter()
                    .all(|result| {
                        result.is_ok_and(|report| matches!(report.status, SweepStatus::Clear))
                    }) && swept_gouge_batch(
                        &target,
                        assembly,
                        &curves,
                        SweepOptions {
                            tolerance: mesh_tolerance,
                            required_margin: margin,
                            ..SweepOptions::default()
                        },
                    )
                    .into_iter()
                    .all(|result| {
                        result.is_ok_and(|report| matches!(report.status, SweepStatus::Clear))
                    })
                })
            });
        options
            .operation_blend_caps_mm
            .insert(path.op.0.clone(), if clear { blend_mm } else { 0.0 });
    }
}

struct AssemblyClearance<'a> {
    tools: &'a [(&'a str, ContactPoseClearance<'a>)],
    by_op: BTreeMap<String, ContactPoseClearance<'a>>,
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
