//! The part mesh in a setup's work frame.

use chipwise_cam::{Part, Planned};
use serde_json::Value;

use crate::frame::{Vec3, read, setup_frame};

pub fn part_positions(part: &Part) -> Result<Vec<Vec3>, String> {
    let flat = part.mesh["positions"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if !flat.len().is_multiple_of(3) {
        return Err("invalid STEP mesh positions".into());
    }
    flat.chunks_exact(3).map(position).collect()
}

pub fn position(coordinates: &[Value]) -> Result<Vec3, String> {
    let number = |i: usize| coordinates[i].as_f64().ok_or("invalid mesh position");
    Ok([number(0)?, number(1)?, number(2)?])
}

pub fn part_indices(part: &Part) -> Result<Vec<u32>, String> {
    read(&part.mesh["indices"], "STEP mesh indices")
}

pub fn face_triangles(part: &Part) -> Result<Vec<[usize; 2]>, String> {
    read(&part.mesh["faces"], "STEP mesh face ranges")
}

pub struct WorkFrameMesh {
    pub vertices: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

/// Return the STEP mesh in the same setup coordinates as /mesh and simulation.
pub fn work_frame_mesh(
    part: &Part,
    planned: &Planned,
    setup: &str,
) -> Result<WorkFrameMesh, String> {
    let frame = setup_frame(planned, Some(setup))?;
    let vertices = part_positions(part)?
        .into_iter()
        .map(|point| frame.work(point))
        .collect();
    let indices = part_indices(part)?;
    let (triangles, remainder) = indices.as_chunks::<3>();
    if !remainder.is_empty() {
        return Err("invalid STEP mesh indices".into());
    }
    Ok(WorkFrameMesh {
        vertices,
        triangles: triangles.to_vec(),
    })
}

/// Build the signed-distance mesh in the same setup coordinates as /mesh.
pub fn simulation_mesh(
    part: &Part,
    planned: &Planned,
    setup: &str,
) -> Result<chipwise_dexel::part::PartMesh, String> {
    let WorkFrameMesh {
        vertices,
        triangles,
    } = work_frame_mesh(part, planned, setup)?;
    let face_ids = simulation_face_ids(part, triangles.len())?;
    chipwise_dexel::part::PartMesh::with_face_ids(vertices, triangles, face_ids)
}

pub fn simulation_face_ids(part: &Part, triangle_count: usize) -> Result<Vec<usize>, String> {
    let mut face_ids = vec![usize::MAX; triangle_count];
    for (id, [start, count]) in face_triangles(part)?.into_iter().enumerate() {
        face_ids
            .get_mut(start..start + count)
            .ok_or("face range outside STEP mesh")?
            .fill(id);
    }
    Ok(face_ids)
}
