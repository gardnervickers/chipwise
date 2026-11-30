//! Mirrors `chipwise_gate::chain`. Replace these calls with that chain once it lands.

use std::collections::{BTreeMap, BTreeSet};

use chipwise_camcore::{
    axis::{AdmissibleAxes, Projection},
    link::{
        ContactPoseClearance, LinkOptions, StandardLinker, StockViewAdapter, lowering_clearance,
    },
    pipeline::{self, OpInput, PlanEnv},
};
use chipwise_contact::{ClearanceScene, ObstacleKind};
use chipwise_cutter::Assembly;
use chipwise_geom::{Bvh, Point3, TriMesh, Unit3, tolerance::ToleranceBudget};
use chipwise_kinematics::{
    Admissible, LowerOptions, Lowered, MachineModel, PoseClearance, Setup,
    lower::{LowerControl, lower_with_control},
};
use chipwise_post::{WorkOffset, tcp};
use chipwise_stockview::StockView;
use chipwise_toolpath::Toolpath;

use crate::engine::NextPlanError;

pub struct FixtureMesh<'a> {
    pub name: &'a str,
    pub mesh: &'a TriMesh,
    pub clearance_mm: f64,
}

pub struct PlanInput<'a, 'scene> {
    pub part: &'scene TriMesh,
    pub fixtures: &'a [FixtureMesh<'scene>],
    pub assembly: &'a Assembly,
    pub machine: &'a MachineModel,
    pub setup: &'a Setup,
    pub tolerance: ToleranceBudget,
    pub stock: &'a dyn StockView,
    pub link_options: LinkOptions,
}

pub fn clearance_scene<'scene>(
    part: &'scene TriMesh,
    fixtures: &[FixtureMesh<'scene>],
    allowance: f64,
) -> Result<ClearanceScene<'scene>, chipwise_contact::ContactError> {
    let mut scene = ClearanceScene::new();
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

pub struct Planned<'scene> {
    pub path: Toolpath,
    pub scene: ClearanceScene<'scene>,
}

/// Generate passes, resolve contact and axes, then link and validate.
pub fn plan_and_link<'scene>(
    operation: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
) -> Result<Planned<'scene>, NextPlanError> {
    let configure = |message| NextPlanError::Input {
        operation: operation.op.0.clone(),
        message,
    };
    let mut stock_source =
        StockViewAdapter::new(input.stock).map_err(|e| configure(e.to_string()))?;
    let scene = clearance_scene(input.part, input.fixtures, operation.allowance)
        .map_err(|e| configure(e.to_string()))?;
    let mut env = PlanEnv {
        part: input.part,
        part_bvh: &Bvh::new(input.part),
        scene: &scene,
        assembly: input.assembly,
        admissible: &MachineAxes {
            machine: input.machine,
            setup: input.setup,
        },
        tolerance: input.tolerance,
        stock: Some(&mut stock_source),
        cancellation: Default::default(),
        progress: None,
    };
    let linker = StandardLinker::new(input.link_options, Some(input.stock));
    let path =
        pipeline::plan(operation, &mut env, &linker).map_err(|e| NextPlanError::Strategy {
            operation: e.op.0,
            stage: format!("{:?}", e.stage),
            location: e.location.map(|point| point.to_array()),
            message: e.message,
        })?;
    Ok(Planned { path, scene })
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

/// Carry state across operations. Each reposition must clear all used tools.
pub fn lower(input: LowerInput<'_>, control: &LowerControl<'_>) -> Result<LowerOutput, String> {
    let mut clearances = Vec::new();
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
        clearances.push(clearance);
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
        [only] => only,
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
    tcp::post(&request, input.dialect, input.options).map_err(|e| e.to_string())
}

struct MachineAxes<'a> {
    machine: &'a MachineModel,
    setup: &'a Setup,
}

impl AdmissibleAxes for MachineAxes<'_> {
    fn project(&self, desired: Unit3) -> Projection {
        let result = Admissible::project_for_machine(self.machine, self.setup, desired);
        Projection {
            axis: result.axis,
            error_rad: result.error_rad,
        }
    }
}

struct AssemblyClearance<'a>(&'a [ContactPoseClearance<'a>]);

impl PoseClearance for AssemblyClearance<'_> {
    fn pose_margin(&self, tip: Point3, axis: Unit3) -> f64 {
        self.0
            .iter()
            .map(|tool| tool.pose_margin(tip, axis))
            .fold(f64::INFINITY, f64::min)
    }

    fn path_clear(&self, poses: &[(Point3, Unit3)], bounds: &[f64]) -> Result<(), usize> {
        self.0
            .iter()
            .filter_map(|tool| tool.path_clear(poses, bounds).err())
            .min()
            .map_or(Ok(()), Err)
    }
}
