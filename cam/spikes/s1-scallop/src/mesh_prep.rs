//! Weld and inspect the planning mesh without smoothing it or repairing holes.

use chipwise_geom::region::{restrict_faces, restrict_slope};
use chipwise_geom::{EdgeAdjacency, FaceId, MeshBuildOptions, MeshSubset, TriMesh, Unit3, Vec3};
use serde::Serialize;
use std::collections::{BTreeSet, VecDeque};

pub const WELD_SWEEP_MM: [f64; 4] = [0.0, 0.001, 0.005, 0.01];

#[derive(Serialize)]
pub struct Topology {
    vertices: usize,
    triangles: usize,
    boundary_edges: usize,
    nonmanifold_edges: usize,
    inconsistent_winding_edges: usize,
    crease_edges_above_30_deg: usize,
    edge_connected_components: usize,
    component_triangle_counts: Vec<usize>,
    closed_boundary_chains: usize,
    open_boundary_chains: usize,
    boundary_junction_vertices: usize,
}

#[derive(Serialize)]
pub struct Quality {
    min_angle_bins_deg: [f64; 6],
    min_angle_histogram: [usize; 7],
    below_1_degree: usize,
    below_5_degrees: usize,
    aspect_bins: [f64; 6],
    aspect_histogram: [usize; 7],
    obtuse_fraction: f64,
    mean_edge_mm: f64,
    max_edge_mm: f64,
}

pub struct Inspection {
    pub edges: Vec<[u32; 2]>,
    pub chains: Vec<Vec<u32>>,
    pub topology: Topology,
    pub quality: Quality,
}

pub fn weld(raw: &TriMesh, tolerance: f64) -> Result<TriMesh, String> {
    TriMesh::new(
        raw.vertices().to_vec(),
        raw.triangles().to_vec(),
        raw.face_of().to_vec(),
        raw.faces().to_vec(),
        MeshBuildOptions {
            drop_degenerate: true,
            weld_tolerance_mm: Some(tolerance),
        },
    )
    .map_err(|error| error.to_string())
}

/// Restrict whole triangles and compact any unused or welded-away vertices.
pub fn restrict(
    mesh: &TriMesh,
    faces: &[FaceId],
    slope_deg: Option<f64>,
) -> Result<TriMesh, String> {
    let mut selected = if faces.is_empty() {
        MeshSubset {
            triangles: (0..mesh.triangles().len() as u32).collect(),
        }
    } else {
        restrict_faces(mesh, faces)
    };
    if let Some(slope) = slope_deg {
        let shallow = restrict_slope(mesh, Unit3::new(Vec3::Z).unwrap(), 0.0, slope.to_radians())
            .map_err(|error| error.to_string())?;
        selected
            .triangles
            .retain(|i| shallow.triangles.binary_search(i).is_ok());
    }
    selected
        .materialize(mesh)
        .map_err(|error| error.to_string())
}

pub fn inspect(mesh: &TriMesh) -> Inspection {
    let adjacency = mesh.edge_adjacency();
    let edges: Vec<_> = adjacency
        .iter()
        .filter(|edge| edge.uses.len() == 1)
        .map(|edge| edge.vertices)
        .collect();
    let (chains, junctions) = boundary_chains(mesh.vertices().len(), &edges);
    let closed = chains
        .iter()
        .filter(|chain| chain.first() == chain.last())
        .count();
    let components = components(mesh.triangles().len(), &adjacency);
    let topology = Topology {
        vertices: mesh.vertices().len(),
        triangles: mesh.triangles().len(),
        boundary_edges: edges.len(),
        nonmanifold_edges: adjacency.iter().filter(|edge| edge.uses.len() > 2).count(),
        inconsistent_winding_edges: adjacency
            .iter()
            .filter(|edge| edge.uses.len() == 2 && edge.uses[0].forward == edge.uses[1].forward)
            .count(),
        crease_edges_above_30_deg: adjacency
            .iter()
            .filter(|edge| {
                if edge.uses.len() != 2 {
                    return false;
                }
                let a = mesh.triangle_normal(edge.uses[0].triangle);
                let b = mesh.triangle_normal(edge.uses[1].triangle);
                a.zip(b)
                    .is_some_and(|(a, b)| a.angle_to(&b) > 30.0_f64.to_radians())
            })
            .count(),
        edge_connected_components: components.len(),
        component_triangle_counts: components,
        closed_boundary_chains: closed,
        open_boundary_chains: chains.len() - closed,
        boundary_junction_vertices: junctions,
    };
    Inspection {
        edges,
        chains,
        topology,
        quality: quality(mesh, &adjacency),
    }
}

fn quality(mesh: &TriMesh, adjacency: &[EdgeAdjacency]) -> Quality {
    let min_angle_bins_deg = [1.0, 5.0, 10.0, 20.0, 30.0, 45.0];
    let aspect_bins = [2.0, 5.0, 10.0, 30.0, 100.0, 1000.0];
    let mut min_angle_histogram = [0; 7];
    let mut aspect_histogram = [0; 7];
    let mut obtuse = 0;
    for triangle in mesh.triangles() {
        let [a, b, c] = triangle.map(|i| mesh.vertices()[i as usize]);
        let ab = b - a;
        let ac = c - a;
        let bc = c - b;
        let double_area = ab.cross(ac).length();
        let dots = [ab.dot(ac), -ab.dot(bc), ac.dot(bc)];
        let angle = double_area
            .atan2(dots.into_iter().fold(f64::NEG_INFINITY, f64::max))
            .to_degrees();
        let aspect = ab
            .length_squared()
            .max(ac.length_squared())
            .max(bc.length_squared())
            / double_area;
        min_angle_histogram[min_angle_bins_deg.partition_point(|&limit| angle >= limit)] += 1;
        aspect_histogram[aspect_bins.partition_point(|&limit| aspect >= limit)] += 1;
        obtuse += usize::from(dots.into_iter().any(|dot| dot < -1e-12));
    }
    let mut total_edge = 0.0;
    let mut max_edge: f64 = 0.0;
    for edge in adjacency {
        let [a, b] = edge.vertices.map(|i| mesh.vertices()[i as usize]);
        let length = a.distance(b);
        total_edge += length;
        max_edge = max_edge.max(length);
    }
    Quality {
        min_angle_bins_deg,
        min_angle_histogram,
        below_1_degree: min_angle_histogram[0],
        below_5_degrees: min_angle_histogram[0] + min_angle_histogram[1],
        aspect_bins,
        aspect_histogram,
        obtuse_fraction: obtuse as f64 / mesh.triangles().len().max(1) as f64,
        mean_edge_mm: total_edge / adjacency.len().max(1) as f64,
        max_edge_mm: max_edge,
    }
}

fn components(triangles: usize, adjacency: &[EdgeAdjacency]) -> Vec<usize> {
    let mut neighbors = vec![Vec::new(); triangles];
    for edge in adjacency {
        let Some((first, rest)) = edge.uses.split_first() else {
            continue;
        };
        for other in rest {
            neighbors[first.triangle as usize].push(other.triangle);
            neighbors[other.triangle as usize].push(first.triangle);
        }
    }
    let mut seen = vec![false; triangles];
    let mut queue = VecDeque::new();
    let mut sizes = Vec::new();
    for start in 0..triangles {
        if seen[start] {
            continue;
        }
        seen[start] = true;
        queue.push_back(start);
        let mut size = 0;
        while let Some(triangle) = queue.pop_front() {
            size += 1;
            for &other in &neighbors[triangle] {
                let other = other as usize;
                if !seen[other] {
                    seen[other] = true;
                    queue.push_back(other);
                }
            }
        }
        sizes.push(size);
    }
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    sizes
}

fn boundary_chains(vertices: usize, edges: &[[u32; 2]]) -> (Vec<Vec<u32>>, usize) {
    let mut neighbors = vec![Vec::new(); vertices];
    let mut remaining: BTreeSet<_> = edges.iter().copied().collect();
    for &[a, b] in edges {
        neighbors[a as usize].push(b);
        neighbors[b as usize].push(a);
    }
    let mut chains = Vec::new();
    let mut junctions = 0;
    for (start, adjacent) in neighbors.iter().enumerate() {
        if adjacent.is_empty() || adjacent.len() == 2 {
            continue;
        }
        junctions += usize::from(adjacent.len() > 2);
        for &next in adjacent {
            if remaining.contains(&edge_key(start as u32, next)) {
                chains.push(walk(start as u32, next, &neighbors, &mut remaining));
            }
        }
    }
    while let Some([start, next]) = remaining.first().copied() {
        chains.push(walk(start, next, &neighbors, &mut remaining));
    }
    (chains, junctions)
}

fn edge_key(a: u32, b: u32) -> [u32; 2] {
    [a.min(b), a.max(b)]
}

fn walk(
    start: u32,
    mut next: u32,
    neighbors: &[Vec<u32>],
    remaining: &mut BTreeSet<[u32; 2]>,
) -> Vec<u32> {
    let mut previous = start;
    let mut chain = vec![start];
    while remaining.remove(&edge_key(previous, next)) {
        chain.push(next);
        let adjacent = &neighbors[next as usize];
        if next == start || adjacent.len() != 2 {
            break;
        }
        let other = if adjacent[0] == previous {
            adjacent[1]
        } else {
            adjacent[0]
        };
        previous = next;
        next = other;
    }
    chain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chains_cover_disconnected_boundaries_and_detect_junctions() {
        let edges = [[0, 1], [0, 2], [0, 3], [1, 2], [4, 5]];
        let (chains, junctions) = boundary_chains(6, &edges);
        assert_eq!(junctions, 1);
        assert_eq!(chains, vec![vec![0, 1, 2, 0], vec![0, 3], vec![4, 5]]);
    }
}

#[path = "refine.rs"]
mod refine;
#[path = "seams.rs"]
mod seams;

use crate::Seeds;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default)]
pub struct WorkingOptions {
    pub max_edge_mm: Option<f64>,
    pub true_boundary_only: bool,
    pub bridge_seams: bool,
    pub retain_oracle: bool,
}

pub struct Working {
    pub mesh: TriMesh,
    pub source_edges: Option<Vec<[u32; 2]>>,
    pub oracle: Option<(TriMesh, Vec<[u32; 2]>)>,
    pub diagnostics: Value,
}

pub fn working(mut mesh: TriMesh, options: WorkingOptions) -> Result<Working, String> {
    let before = [mesh.vertices().len(), mesh.triangles().len()];
    let initial = (options.retain_oracle || options.bridge_seams || options.true_boundary_only)
        .then(|| seams::classify(&mesh, seams::TOLERANCE_MM));
    // All replay modes use one original selected surface and the same
    // candidate true boundary, including the legacy all-edge seed mode.
    let oracle = if options.retain_oracle {
        initial
            .as_ref()
            .map(|mask| (mesh.clone(), mask.true_edges.clone()))
    } else {
        None
    };
    let original_seam_mask = initial.as_ref().map(seams::Seams::report);
    let mut bridge = Value::Null;
    let mut classified = initial;
    if options.bridge_seams
        && let Some(mask) = &classified
    {
        let (stitched, report) = seams::bridge(&mesh, mask)?;
        mesh = stitched;
        bridge = json!(report);
        classified = Some(seams::classify(&mesh, seams::TOLERANCE_MM));
    }
    let seam_mask = classified.as_ref().map(seams::Seams::report);
    let mut source_edges = if options.true_boundary_only {
        classified.map(|mask| mask.true_edges)
    } else {
        None
    };
    let pre_subdivision = [mesh.vertices().len(), mesh.triangles().len()];
    let mut rounds = 0;
    if let Some(max_edge) = options.max_edge_mm {
        let (refined, refined_sources, passes) = refine::subdivide(
            &mesh,
            max_edge,
            source_edges.map(|edges| edges.into_iter().collect()),
        )?;
        mesh = refined;
        source_edges = refined_sources;
        rounds = passes;
    }
    Ok(Working {
        diagnostics: json!({
            "original_counts": before,
            "pre_subdivision_counts": pre_subdivision,
            "working_counts": [mesh.vertices().len(), mesh.triangles().len()],
            "subdivision_rounds": rounds,
            "max_edge_target_mm": options.max_edge_mm,
            "original_seam_mask": original_seam_mask,
            "seam_mask": seam_mask,
            "bridge": bridge,
        }),
        mesh,
        source_edges,
        oracle,
    })
}

pub fn seam_boundary_map(mesh: &TriMesh) -> Value {
    let mask = seams::classify(mesh, seams::TOLERANCE_MM);
    let coordinates = |edge: &[u32; 2]| edge.map(|id| mesh.vertices()[id as usize].to_array());
    let face_of_edge: BTreeMap<_, _> = mesh
        .edge_adjacency()
        .into_iter()
        .filter_map(|edge| {
            let [usage] = edge.uses.as_slice() else {
                return None;
            };
            Some((edge.vertices, mesh.face_of()[usage.triangle as usize].0))
        })
        .collect();
    let seam_edges = mask.seam_edges();
    let face_of = |edges: &[[u32; 2]]| {
        edges
            .iter()
            .map(|edge| face_of_edge[edge])
            .collect::<Vec<_>>()
    };
    json!({
        "classification":mask.report(),
        "true_limit_candidate_segments":mask.true_edges.iter().map(coordinates).collect::<Vec<_>>(),
        "tessellation_seam_candidate_segments":seam_edges.iter().map(coordinates).collect::<Vec<_>>(),
        "true_limit_candidate_face_ids":face_of(&mask.true_edges),
        "tessellation_seam_candidate_face_ids":face_of(&seam_edges),
        "true_limit_candidate_vertex_ids":mask.true_edges,
        "tessellation_seam_candidate_vertex_ids":seam_edges,
    })
}

#[derive(Default, Serialize)]
struct Resolution {
    triangles: usize,
    area_mm2: f64,
    source_only_triangles: usize,
    source_only_area_mm2: f64,
    edge_over_spacing_area_mm2: f64,
    edge_over_1_mm_area_mm2: f64,
}

pub fn source_resolution(mesh: &TriMesh, seeds: &Seeds, spacing: f64) -> Value {
    let mut source = vec![false; mesh.vertices().len()];
    for &vertex in seeds.vertices.iter().chain(seeds.edges.iter().flatten()) {
        source[vertex as usize] = true;
    }
    let mut total = Resolution::default();
    let mut per_face: BTreeMap<u32, Resolution> = BTreeMap::new();
    for (i, triangle) in mesh.triangles().iter().enumerate() {
        let [a, b, c] = triangle.map(|v| mesh.vertices()[v as usize]);
        let area = mesh.triangle_area(i as u32).unwrap_or_default();
        let edge = a.distance(b).max(b.distance(c)).max(c.distance(a));
        let source_only = triangle.iter().all(|&v| source[v as usize]);
        for stat in [&mut total, per_face.entry(mesh.face_of()[i].0).or_default()] {
            stat.triangles += 1;
            stat.area_mm2 += area;
            stat.source_only_triangles += usize::from(source_only);
            stat.source_only_area_mm2 += if source_only { area } else { 0. };
            stat.edge_over_spacing_area_mm2 += if edge > spacing { area } else { 0. };
            stat.edge_over_1_mm_area_mm2 += if edge > 1. { area } else { 0. };
        }
    }
    json!({"spacing_mm":spacing,"total":total,"per_face":per_face})
}

#[cfg(test)]
fn subdivision_test_mesh(points: &[[f64; 3]], triangles: &[[u32; 3]]) -> TriMesh {
    use chipwise_geom::{FaceInfo, SurfaceHint};
    TriMesh::new(
        points.iter().copied().map(Vec3::from_array).collect(),
        triangles.to_vec(),
        vec![FaceId(0); triangles.len()],
        vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap()
}
