use std::{error::Error, fs, io::Write, path::Path};

use chipwise_cam::{Part, Planned};
use chipwise_geom::glam::DVec3;
use serde_json::json;

use crate::{
    WorkFrameMesh, output::post_work_offset, setup_context::SetupContext, work_frame_mesh,
};

/// Write one work-frame STL per setup and its matching post header metadata.
pub fn write_aligned_parts(
    part: &Part,
    planned: &Planned,
    out: &Path,
) -> Result<(), Box<dyn Error>> {
    let setups = planned.plan["setups"]
        .as_array()
        .ok_or("Missing planned setups")?;
    let mut alignment = Vec::with_capacity(setups.len());
    fs::create_dir_all(out)?;
    for setup in setups {
        let id = setup["id"].as_str().ok_or("Missing setup ID")?;
        if id.is_empty() || id.contains(['/', '\\']) || id.chars().any(char::is_control) {
            return Err(format!("Setup ID {id:?} cannot be used as an STL filename").into());
        }
        let context = SetupContext::find(planned, id)
            .ok_or_else(|| format!("Could not resolve setup context for {id}"))?;
        let program = planned
            .programs
            .iter()
            .find(|program| program.setup == id)
            .ok_or_else(|| format!("Could not resolve setup program for {id}"))?;
        let offset = post_work_offset(planned, program)?;
        let stock = context.stock();
        let stl = format!("{id}.stl");
        let mesh = work_frame_mesh(part, planned, id)?;
        crate::write_atomic(&out.join(&stl), &ascii_stl(&mesh)?)?;
        alignment.push(json!({
            "id": id,
            "index": context.index(),
            "workOffset": offset.code(),
            "stockMin": stock.min,
            "stockMax": stock.max,
            "stockSize": context.stock_size,
            "stl": stl,
        }));
    }
    crate::write_atomic(
        &out.join("alignment.json"),
        &serde_json::to_vec_pretty(&json!({"setups": alignment}))?,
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
