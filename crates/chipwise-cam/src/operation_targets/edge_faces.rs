//! Associate display edge IDs with their incident tessellated STEP faces.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::Deserialize;

use crate::Part;

type Vec3 = [f64; 3];

impl Part {
    /// Incident face IDs in the same order as the workbench's display edges.
    pub fn edge_faces(&self) -> Result<Vec<Vec<usize>>, String> {
        if let Some(model) = &self.model {
            return Ok(model.edge_faces().to_vec());
        }
        // Older meshes recorded incidence only for chamfer candidates.
        if self.mesh.get("edge_vertices").is_some() {
            return Vec::deserialize(&self.mesh["edge_face_ids"])
                .map_err(|error| format!("STEP edge faces: {error}"));
        }
        let vertices = Vec::<f64>::deserialize(&self.mesh["positions"])
            .map_err(|error| format!("STEP mesh positions: {error}"))?;
        let indices = Vec::<u32>::deserialize(&self.mesh["indices"])
            .map_err(|error| format!("STEP mesh indices: {error}"))?;
        let ranges = Vec::<[usize; 2]>::deserialize(&self.mesh["faces"])
            .map_err(|error| format!("STEP mesh face ranges: {error}"))?;
        let edges = Vec::<Vec<f64>>::deserialize(&self.mesh["edges"])
            .map_err(|error| format!("STEP mesh edges: {error}"))?;
        let (vertices, _) = vertices.as_chunks::<3>();
        let incidence = boundary_incidence(vertices, &indices, &ranges)?;
        Ok(edges
            .iter()
            .map(|edge| {
                let (points, _) = edge.as_chunks::<3>();
                incident_faces(&incidence, points)
            })
            .collect())
    }
}

// Specify exposes display edge polylines and per-face triangles separately. Use
// shared boundary samples to associate them for the geometry picker.
type Incidence = HashMap<[i64; 3], Vec<usize>>;

fn boundary_incidence(
    vertices: &[Vec3],
    indices: &[u32],
    ranges: &[[usize; 2]],
) -> Result<Incidence, String> {
    let mut incidence = Incidence::new();
    for (face, &[start, count]) in ranges.iter().enumerate() {
        let mut edges: HashMap<[u32; 2], u32> = HashMap::new();
        let range = || Some(start.checked_mul(3)?..start.checked_add(count)?.checked_mul(3)?);
        for tri in range()
            .and_then(|range| indices.get(range))
            .ok_or("face range outside STEP mesh")?
            .chunks_exact(3)
        {
            for (a, b) in [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])] {
                *edges.entry([a.min(b), a.max(b)]).or_default() += 1;
            }
        }
        for (edge, uses) in edges {
            if uses == 1 {
                for vertex in edge {
                    let point = vertices
                        .get(vertex as usize)
                        .ok_or("invalid vertex index")?;
                    let faces = incidence.entry(point_key(*point)).or_default();
                    if faces.last() != Some(&face) {
                        faces.push(face);
                    }
                }
            }
        }
    }
    Ok(incidence)
}

fn point_key(point: Vec3) -> [i64; 3] {
    point.map(|coordinate| (coordinate * 1e5).round() as i64)
}

fn incident_faces(incidence: &Incidence, polyline: &[Vec3]) -> Vec<usize> {
    let mut counts = BTreeMap::<usize, usize>::new();
    let points = polyline
        .iter()
        .map(|point| point_key(*point))
        .collect::<BTreeSet<_>>();
    for point in points {
        for face in incidence.get(&point).into_iter().flatten() {
            *counts.entry(*face).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .filter_map(|(face, count)| (count >= 2).then_some(face))
        .collect()
}
