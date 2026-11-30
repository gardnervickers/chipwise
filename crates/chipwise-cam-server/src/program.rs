//! Shared mounting, tool assignments and lowering for job playback and output.
//!
//! The workbench uses the generic XYZ profile until job-specific kinematic
//! profiles, measured work offsets and a fixture clearance query are wired in.

use std::{collections::BTreeMap, sync::atomic::AtomicBool};

use chipwise_cam::{NO_TOOLPATHS, Planned, SetupProgram, effective_tool_library};
use chipwise_kinematics::{
    LowerOptions, Lowered, MachineModel, Setup,
    lower::{LowerControl, lower_with_control},
};
use chipwise_post::tcp::ToolAssignment;
use chipwise_toolpath::{MachineEvent, Span};

use crate::geometry;

pub(crate) struct LoweredSetup {
    pub machine: MachineModel,
    pub setup: Setup,
    pub options: LowerOptions,
    pub motion: Lowered,
    pub assignments: BTreeMap<String, ToolAssignment>,
    pub library: chipwise_tools::Library,
}

impl LoweredSetup {
    pub(crate) fn build(
        planned: &Planned,
        program: &SetupProgram,
        canceled: Option<&AtomicBool>,
    ) -> Result<Self, String> {
        if program.toolpaths.is_empty() {
            return Err(NO_TOOLPATHS.into());
        }
        let machine = chipwise_kinematics::profiles::named("xyz").map_err(|err| err.to_string())?;
        let library = effective_tool_library(&planned.job)?;
        let library = chipwise_tools::import_default(&library.to_string(), None)
            .map_err(|err| err.to_string())?
            .library;
        let mut setup = Setup {
            work_from_part: geometry::display_frame(planned, Some(&program.setup))?
                .work_from_model(),
            ..Setup::default()
        };
        let mut assignments = BTreeMap::<String, ToolAssignment>::new();
        let mut explicit_registers = BTreeMap::new();
        for path in &program.toolpaths {
            let id = &path.tool.0;
            let definition = library
                .tools
                .iter()
                .find(|tool| tool.id == *id)
                .ok_or_else(|| format!("Unknown canonical tool {id}"))?;
            if let Some(gauge) = definition.assembly_gauge_length(library.holder_for(definition)) {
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
                    comment: Some(definition.name.clone()),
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
                        ));
                    }
                    if explicit_registers
                        .insert(id, *length_register)
                        .is_some_and(|previous| previous != *length_register)
                    {
                        return Err(format!("Tool {id} has conflicting length registers"));
                    }
                    assignment.length_register = *length_register;
                }
            }
        }
        let mut options = LowerOptions::default();
        options.tolerance = options
            .tolerance
            .scaled_to(planned.job.finish_tolerance_mm)
            .map_err(|error| error.to_string())?;
        let motion = lower_with_control(
            &program.toolpaths,
            &machine,
            &setup,
            &options,
            None,
            &LowerControl {
                cancel: canceled,
                progress: None,
            },
        )
        .map_err(|error| error.to_string())?;
        Ok(Self {
            machine,
            setup,
            options,
            motion,
            assignments,
            library,
        })
    }
}
