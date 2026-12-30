use std::{error::Error, fs, io::Write, path::Path};

use chipwise_cam::{Part, Planned};
use chipwise_geom::glam::DVec3;
use chipwise_sim::motion::numbered_comment_operations;
use serde_json::json;

use crate::{
    WorkFrameMesh,
    geometry::{Frame, display_frame},
    output, plan_for_part,
    presentation::DiagnosticLabels,
    read_job_with_draft,
    setup_context::SetupContext,
    work_frame_mesh,
};

/// Write the part and replay metadata for each setup that has a LinuxCNC program.
pub fn write_aligned_parts(
    part: &Part,
    planned: &Planned,
    out: &Path,
) -> Result<(), Box<dyn Error>> {
    let labels = DiagnosticLabels::new(None, Some(planned));
    let target = chipwise_cam::bodies::machined(part, &planned.job.bodies)?;
    write_alignment(target.as_ref().unwrap_or(part), planned, &labels, out)
}

/// Plan an engine or saved workbench job and preserve its posted display labels.
pub fn write_aligned_job_parts(
    part: &Part,
    filename: &str,
    job_file: &[u8],
    out: &Path,
) -> Result<(), Box<dyn Error>> {
    let (job, draft, machined) = read_job_with_draft(part, job_file)?;
    let part = machined.as_ref().unwrap_or(part);
    let planned = plan_for_part(part, filename, job)?;
    let labels = DiagnosticLabels::new(draft.as_ref(), Some(&planned));
    write_alignment(part, &planned, &labels, out)
}

fn write_alignment(
    part: &Part,
    planned: &Planned,
    labels: &DiagnosticLabels,
    out: &Path,
) -> Result<(), Box<dyn Error>> {
    let setups = planned.plan["setups"]
        .as_array()
        .ok_or("Missing planned setups")?;
    let mut alignment = Vec::with_capacity(setups.len());
    fs::create_dir_all(out)?;
    let dialect = output::lookup("linuxcnc")?;
    let options = output::tcp_options(planned, None)?;
    let mut previous: Option<Frame> = None;
    for (index, setup) in setups.iter().enumerate() {
        let id = setup["id"].as_str().ok_or("Missing setup ID")?;
        if id.is_empty() || id.contains(['/', '\\']) || id.chars().any(char::is_control) {
            return Err(format!("Setup ID {id:?} cannot be used as an STL filename").into());
        }
        let Some(program) = planned
            .programs
            .iter()
            .find(|program| program.setup == id && !program.toolpaths.is_empty())
        else {
            alignment.push(json!({
                "id": id, "index": index, "skipped": true, "reason": "No toolpaths to post",
            }));
            continue;
        };
        let context = SetupContext::find(planned, id)
            .ok_or_else(|| format!("Could not resolve setup context for {id}"))?;
        let frame = display_frame(planned, Some(id))?;
        let model_to_work = frame.model_to_work()?;
        let to_previous = previous.map(|other| frame.transform_into(other));
        previous = Some(frame);
        let number = output::program_number(planned.effective_post_options.program_number, index)?;
        let (posted, lowered) = output::post_setup_with_lowering(
            part,
            planned,
            program,
            dialect.as_ref(),
            &options,
            output::PostHeader {
                number,
                comment: None,
                operation_names: &output::operation_names(labels, program),
            },
        )?;
        let mut operations = Vec::new();
        let mut last_number = 0;
        for (post_number, label, _) in numbered_comment_operations(&posted.text) {
            if post_number <= last_number || label.is_empty() {
                return Err(
                    format!("Ambiguous posted operation {post_number} in setup {id}").into(),
                );
            }
            last_number = post_number;
            let op_id = &lowered
                .lowering
                .lowered
                .ops
                .get(post_number - 1)
                .ok_or_else(|| format!("Unknown posted operation {post_number} in setup {id}"))?
                .0;
            let authorized_removal = program
                .authorized_removal
                .get(op_id)
                .map(|volumes| {
                    volumes.transformed(&model_to_work).ok_or_else(|| {
                        format!("Could not transform authorized removal for {op_id}")
                    })
                })
                .transpose()?
                .unwrap_or_default();
            operations.push(json!({
                "opId": op_id, "postNumber": post_number, "label": label,
                "authorizedRemoval": authorized_removal,
            }));
        }
        if operations.is_empty() {
            return Err(format!("No posted operation comments in setup {id}").into());
        }
        // Catalog definitions with their numbers and resolved holders inline,
        // which the standalone replay maps through the shared cutter model.
        let tools: Vec<_> = lowered
            .definitions
            .iter()
            .map(|(id, definition)| {
                let mut definition = definition.clone();
                definition.number = Some(lowered.assignments[id].number);
                if let Some(holder) = lowered.library.holder_for(&definition) {
                    definition.holder = Some(chipwise_tools::HolderRef::Inline(holder.clone()));
                }
                definition
            })
            .collect();
        let offset = output::post_work_offset(planned, program)?;
        let stock = context
            .stock()
            .ok_or_else(|| format!("Setup {id} has no incoming stock bounds"))?;
        let stock_size = context
            .stock_size()
            .ok_or_else(|| format!("Setup {id} has no incoming stock size"))?;
        // The setup's fixtures in its work frame, each with the toolpaths it
        // is in place for, and the clearance every tool keeps from them, so a
        // standalone replay checks what the product replay does (#154).
        let fixtures: Vec<_> = setup["fixtures"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| {
                json!({
                    "id": item["id"], "min": item["min"], "max": item["max"],
                    "operations": if item["appliesTo"] == "all" {
                        serde_json::Value::Null
                    } else {
                        item["appliesTo"].clone()
                    },
                })
            })
            .collect();
        // Each posted tool's catalog definition and holder, so the replay
        // can build the assembly that sweeps past the fixtures.
        let assemblies: Vec<_> = lowered
            .assignments
            .iter()
            .filter_map(|(tool_id, assignment)| {
                let definition = lowered.definitions.get(tool_id)?;
                Some(json!({
                    "number": assignment.number,
                    "tool": definition,
                    "holder": lowered.library.holder_for(definition),
                }))
            })
            .collect();
        let stl = format!("{id}.stl");
        let mesh = work_frame_mesh(part, planned, id)?;
        crate::write_atomic(&out.join(&stl), &ascii_stl(&mesh)?)?;
        alignment.push(json!({
            "id": id,
            "index": context.index(),
            "workOffset": offset.code(),
            "stockMin": stock.min,
            "stockMax": stock.max,
            "stockSize": stock_size,
            "stl": stl,
            "operations": operations,
            "tools": tools,
            "fixtures": fixtures,
            "fixtureClearanceMm": setup["fixture_clearance_mm"].as_f64().unwrap_or(0.0),
            "assemblies": assemblies,
            "toPrevious": to_previous,
        }));
    }
    crate::write_atomic(
        &out.join("alignment.json"),
        &serde_json::to_vec_pretty(&json!({
            "finishToleranceMm": planned.job.finish_tolerance_mm,
            "meshDeflectionMm": part.mesh["deflection_mm"].as_f64().unwrap_or_default(),
            "setups": alignment,
        }))?,
    )?;
    Ok(())
}

fn ascii_stl(mesh: &WorkFrameMesh) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut stl = b"solid part\n".to_vec();
    for &[a, b, c] in &mesh.triangles {
        let vertex = |index: u32| {
            mesh.vertices
                .get(index as usize)
                .copied()
                .ok_or("Invalid STEP mesh vertex index")
        };
        let points = [vertex(a)?, vertex(b)?, vertex(c)?];
        let [a, b, c] = points.map(DVec3::from_array);
        let [nx, ny, nz] = (b - a).cross(c - a).normalize_or_zero().to_array();
        writeln!(stl, "  facet normal {nx} {ny} {nz}\n    outer loop")?;
        for [x, y, z] in points {
            writeln!(stl, "      vertex {x} {y} {z}")?;
        }
        stl.extend_from_slice(b"    endloop\n  endfacet\n");
    }
    stl.extend_from_slice(b"endsolid part\n");
    Ok(stl)
}
