//! Shared mounting, tool assignments and lowering for job playback and output.
//!
use std::{collections::BTreeMap, sync::atomic::AtomicBool};

use chipwise_cam::{
    NO_TOOLPATHS, Part, Planned, SetupProgram,
    chain::{self, ChainError},
    effective_tool_library,
    engine::{
        environment::{
            ProgramGeometry, ResolvedFixture, assembly_for_machine, fixture_meshes, import_library,
            setup_mount, table_fit, tool_definition,
        },
        spec::{settings::CLEARANCE, targets::ROUGHING},
    },
};
use chipwise_cutter::Assembly;
use chipwise_kinematics::lower::LowerControl;
use chipwise_post::{
    PathMode,
    tcp::{self, ToolAssignment},
};
use chipwise_toolpath::{MachineEvent, Span};

use serde_json::Value;

use crate::replay::ReplayMemo;

pub struct LoweredSetup {
    pub lowering: chain::LowerOutput,
    pub definitions: BTreeMap<String, chipwise_tools::Tool>,
    pub assignments: BTreeMap<String, ToolAssignment>,
    pub library: chipwise_tools::Library,
    /// Tool assemblies by tool id, as lowering checked them.
    pub assemblies: BTreeMap<String, Assembly>,
    /// The setup's fixtures for these operations, in the part frame.
    pub fixtures: Vec<ResolvedFixture>,
    /// How far every tool must stay from those fixtures, in mm.
    pub fixture_clearance_mm: f64,
}

/// The plan's record of a setup, or of the first setup when none is named.
pub fn plan_setup<'a>(planned: &'a Planned, setup: Option<&str>) -> Result<&'a Value, String> {
    let setups = planned.plan["setups"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    if let Some(id) = setup {
        return setups
            .iter()
            .find(|setup| setup["id"] == id)
            .ok_or_else(|| format!("unknown setup {id:?}"));
    }
    setups
        .first()
        .ok_or_else(|| "plan has no display setup".into())
}

/// An enabled operation in this setup has a path retained for collision review.
pub fn has_collision(planned: &Planned, setup_id: &str) -> bool {
    planned
        .operation_outcomes
        .iter()
        .any(|outcome| outcome["setup"] == setup_id && outcome.collision_errors().next().is_some())
}

impl LoweredSetup {
    pub fn build(
        part: &Part,
        planned: &Planned,
        program: &SetupProgram,
        canceled: Option<&AtomicBool>,
    ) -> Result<Self, ChainError> {
        let preview = has_collision(planned, &program.setup);
        Self::build_inner(part, planned, program, canceled, None, None, preview)
    }

    /// [Self::build] that takes the answers of earlier lowerings from
    /// `memo` and keeps its own there. The result is the same without it.
    pub fn build_remembering(
        part: &Part,
        planned: &Planned,
        program: &SetupProgram,
        canceled: Option<&AtomicBool>,
        memo: &ReplayMemo,
    ) -> Result<Self, ChainError> {
        let preview = has_collision(planned, &program.setup);
        Self::build_inner(part, planned, program, canceled, None, Some(memo), preview)
    }

    /// Lower for viewing only: a move that hits a machine body or cannot
    /// reposition keeps its nominal motion. The result cannot be posted.
    /// With `memo`, as [Self::build_remembering].
    pub fn build_preview(
        part: &Part,
        planned: &Planned,
        program: &SetupProgram,
        canceled: Option<&AtomicBool>,
        memo: Option<&ReplayMemo>,
    ) -> Result<Self, ChainError> {
        Self::build_inner(part, planned, program, canceled, None, memo, true)
    }

    pub fn build_for_post(
        part: &Part,
        planned: &Planned,
        program: &SetupProgram,
        post: &mut tcp::Options,
    ) -> Result<Self, ChainError> {
        Self::build_inner(part, planned, program, None, Some(post), None, false)
    }

    /// [Self::build_for_post] that stops once `canceled` is set. With
    /// `memo`, an operation whose blending was certified before, for the
    /// same moves, tool and scene, is not certified again, and a reposition
    /// checked before is not checked again.
    pub fn build_for_post_until(
        part: &Part,
        planned: &Planned,
        program: &SetupProgram,
        post: &mut tcp::Options,
        canceled: &AtomicBool,
        memo: Option<&ReplayMemo>,
    ) -> Result<Self, ChainError> {
        Self::build_inner(
            part,
            planned,
            program,
            Some(canceled),
            Some(post),
            memo,
            false,
        )
    }

    fn build_inner(
        part: &Part,
        planned: &Planned,
        program: &SetupProgram,
        canceled: Option<&AtomicBool>,
        mut post: Option<&mut tcp::Options>,
        memo: Option<&ReplayMemo>,
        preview: bool,
    ) -> Result<Self, ChainError> {
        if program.toolpaths.is_empty() {
            return Err(NO_TOOLPATHS.into());
        }
        let env = ProgramGeometry::new(part, &planned.job)?;
        let library = import_library(&effective_tool_library(&planned.job)?)?;
        let resolved_setup = plan_setup(planned, Some(&program.setup))?;
        let mut setup = setup_mount(resolved_setup)?;
        // Seat the work on the machine's table bodies. Planning reports a setup
        // that does not fit, so its replay checks only the part and fixtures.
        let unseated = match table_fit(&env.machine, resolved_setup)? {
            Some(Ok(seat)) => {
                setup.table_from_work = Some(seat.table_from_work);
                None
            }
            Some(Err(_)) => Some(env.machine.without_bodies()),
            None => None,
        };
        let machine = unseated.as_ref().unwrap_or(&env.machine);
        let mut assemblies = BTreeMap::new();
        let mut definitions = BTreeMap::new();
        let mut assignments = BTreeMap::<String, ToolAssignment>::new();
        let mut explicit_registers = BTreeMap::new();
        let mut roughing_clearances = Vec::new();
        for path in &program.toolpaths {
            let id = &path.tool.0;
            let operation = planned
                .job
                .operations
                .iter()
                .find(|operation| operation.id == planned.operation_of(&path.op.0))
                .ok_or_else(|| format!("Unknown canonical operation {}", path.op.0))?;
            if post.is_some() && operation.kind == ROUGHING {
                let requested = operation.params[CLEARANCE.native]["value"]
                    .as_f64()
                    .or_else(|| operation.overrides.get(CLEARANCE.native)?.as_f64());
                roughing_clearances.push((&operation.id, requested));
            }
            if let Some(post) = post.as_deref_mut()
                && matches!(
                    operation.kind.as_str(),
                    "thread"
                        | "thread_mill"
                        | "tap"
                        | "tapping"
                        | "probe"
                        | "probing"
                        | "holes"
                        | "drilling"
                        | "spot"
                        | "counterbore"
                        | "bore"
                )
            {
                post.exact_operations.insert(operation.id.clone());
            }
            let definition = tool_definition(&library, operation, id)?;
            let assembly = assembly_for_machine(&library, &definition, &env.machine)?;
            if let Some(previous) = assemblies.get(id)
                && previous != &assembly
            {
                return Err(format!(
                    "Tool {id} has conflicting assemblies in setup {}",
                    program.setup
                )
                .into());
            }
            assemblies.insert(id.clone(), assembly);
            if let Some(gauge) = definition.assembly_gauge_length(library.holder_for(&definition)) {
                setup.gauge_lengths.insert(id.clone(), gauge);
            }
            let number = definition
                .number
                .ok_or_else(|| format!("Tool {id} has no tool number"))?;
            let assignment = assignments
                .entry(id.clone())
                .or_insert_with(|| ToolAssignment {
                    number,
                    length_register: number,
                    comment: Some(definition.post_comment(&definition.name)),
                });
            for span in &path.spans {
                if let Span::Event(MachineEvent::ToolChange {
                    number: requested,
                    length_register,
                    ..
                }) = span
                {
                    if *requested != number {
                        return Err(format!(
                            "Tool {id} requests T{requested}; catalog assigns T{number}"
                        )
                        .into());
                    }
                    if explicit_registers
                        .insert(id, *length_register)
                        .is_some_and(|previous| previous != *length_register)
                    {
                        return Err(format!("Tool {id} has conflicting length registers").into());
                    }
                    assignment.length_register = *length_register;
                }
            }
            definitions.insert(id.clone(), definition);
        }
        let operations: Vec<_> = program
            .toolpaths
            .iter()
            .map(|path| path.op.0.as_str())
            .collect();
        let fixtures = fixture_meshes(resolved_setup, &operations)?;
        // The scene and the tool table borrow what the result keeps, so
        // they live only as long as lowering needs them.
        let lowering = {
            let meshes: Vec<_> = fixtures.iter().map(|fixture| fixture.as_mesh()).collect();
            // Lowering queries one shared scene across operation boundaries.
            // Use the largest allowance and the union of applicable fixtures.
            let allowance = program.allowances.values().copied().fold(0.0, f64::max);
            let scene = chain::clearance_scene(&env.part, &meshes, allowance)
                .map_err(|error| error.to_string())?;
            // What the scene and the blank were built from, for the memo.
            let built_from = chain::BlendScene {
                part: &env.part,
                fixtures: &meshes,
                allowance,
                blank: env.blank,
                blank_tolerance: env.tolerance.total(),
            };
            let tools = assemblies
                .iter()
                .map(|(id, assembly)| {
                    (
                        id.clone(),
                        chain::LowerTool {
                            assembly,
                            axis_lever_mm: None,
                        },
                    )
                })
                .collect();
            let input = chain::LowerInput {
                paths: &program.toolpaths,
                machine,
                setup: &setup,
                tolerance: env.tolerance,
                scene: &scene,
                stock: &env.stock,
                tools: &tools,
                remember: memo.map(|memo| (&memo.clearances, &built_from)),
            };
            let control = LowerControl {
                cancel: canceled,
                progress: None,
            };
            let mut lowering = if preview {
                chain::lower_collision_preview(
                    input,
                    &control,
                    &program.rotary_indexes,
                    &program.incoming_stock,
                )
            } else if program.rotary_indexes.is_empty() {
                chain::lower(input, &control)
            } else {
                chain::lower_indexed(
                    input,
                    &control,
                    &program.rotary_indexes,
                    &program.incoming_stock,
                )
            }?;
            for (operation, requested) in roughing_clearances {
                lowering.require_xyz_rapid_clearance(operation, requested);
            }
            if let Some(post) = post
                && post.path_mode == Some(PathMode::Blend)
                && env.machine.rotaries().is_empty()
            {
                // Certified against what was lowered against: the same
                // part, fixtures and allowance, and the authored blank.
                chain::certify_blending_in(
                    &lowering,
                    &program.toolpaths,
                    &built_from,
                    &tools,
                    post,
                    memo.map(|memo| &memo.blends),
                );
            }
            lowering
        };
        Ok(Self {
            lowering,
            definitions,
            assignments,
            library,
            assemblies,
            fixtures,
            fixture_clearance_mm: resolved_setup["fixture_clearance_mm"]
                .as_f64()
                .unwrap_or(0.0),
        })
    }
}
