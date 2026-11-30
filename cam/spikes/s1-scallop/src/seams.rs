//! Compare exposed selected-region edges and conservatively stitch matched subedges.

use super::{MeshBuildOptions, TriMesh, Vec3, edge_key};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

type Edge = [u32; 2];
pub(super) const TOLERANCE_MM: f64 = 0.01;
const MIN_COVERAGE: f64 = 0.90;
const MIN_DIRECTION_DOT: f64 = 0.98;

struct Border {
    edge: Edge,
    points: [Vec3; 2],
    along: Vec3,
    length: f64,
    forward: bool,
    face: u32,
    normal: Vec3,
}

impl Border {
    fn parameter(&self, p: Vec3) -> f64 {
        (p - self.points[0]).dot(self.along) / self.length
    }

    fn distance_at(&self, p: Vec3, t: f64) -> f64 {
        p.distance(self.points[0].lerp(self.points[1], t))
    }

    fn overlaps(&self, other: &Self, tolerance: f64) -> Option<[f64; 2]> {
        let [a, b] = other.points.map(|p| self.parameter(p));
        let low = a.min(b).max(0.);
        let high = a.max(b).min(1.);
        if high - low < 1e-8 {
            return None;
        }
        for t in [low, high] {
            let p = self.points[0].lerp(self.points[1], t);
            if other.distance_at(p, other.parameter(p).clamp(0., 1.)) > tolerance {
                return None;
            }
        }
        Some([low, high])
    }
}

pub(super) struct Seams {
    tolerance: f64,
    borders: Vec<Border>,
    pairs: Vec<[usize; 2]>,
    suspect: Vec<bool>,
    coverage: Vec<f64>,
    pub(super) true_edges: Vec<Edge>,
}

impl Seams {
    pub(super) fn seam_edges(&self) -> Vec<Edge> {
        self.borders
            .iter()
            .zip(&self.suspect)
            .filter_map(|(b, &s)| s.then_some(b.edge))
            .collect()
    }

    pub(super) fn report(&self) -> Value {
        let suspicious_length: f64 = self
            .borders
            .iter()
            .zip(&self.suspect)
            .filter_map(|(b, &matched)| matched.then_some(b.length))
            .sum();
        let total_length: f64 = self.borders.iter().map(|b| b.length).sum();
        let same_face = self
            .pairs
            .iter()
            .filter(|[i, j]| self.borders[*i].face == self.borders[*j].face)
            .count();
        let mut per_face = BTreeMap::<u32, [usize; 2]>::new();
        for (border, &seam) in self.borders.iter().zip(&self.suspect) {
            per_face.entry(border.face).or_default()[usize::from(seam)] += 1;
        }
        json!({
            "pair_tolerance_mm": self.tolerance,
            "minimum_edge_coverage": MIN_COVERAGE,
            "maximum_pair_direction_angle_deg": MIN_DIRECTION_DOT.acos().to_degrees(),
            "true_limit_candidate_edges": self.true_edges.len(),
            "tessellation_seam_candidate_edges": self.suspect.iter().filter(|&&s| s).count(),
            "true_limit_candidate_length_mm":total_length-suspicious_length,
            "tessellation_seam_candidate_length_mm":suspicious_length,
            "partially_matched_edges_retained_as_limits": self.coverage.iter().filter(|&&x| x>0. && x<MIN_COVERAGE).count(),
            "candidate_pairs":self.pairs.len(),
            "candidate_pairs_same_face":same_face,
            "candidate_pairs_other_face":self.pairs.len()-same_face,
            "per_face_true_limit_then_candidate_seam_edge_counts":per_face
        })
    }
}

pub(super) fn classify(mesh: &TriMesh, tolerance: f64) -> Seams {
    let vertices = mesh.vertices();
    let borders: Vec<_> = mesh
        .edge_adjacency()
        .into_iter()
        .filter_map(|a| {
            let [usage] = a.uses.as_slice() else {
                return None;
            };
            let points = a.vertices.map(|v| vertices[v as usize]);
            let delta = points[1] - points[0];
            Some(Border {
                edge: a.vertices,
                points,
                along: delta.try_normalize()?,
                length: delta.length(),
                forward: usage.forward,
                face: mesh.face_of()[usage.triangle as usize].0,
                normal: mesh.triangle_normal(usage.triangle)?.get(),
            })
        })
        .collect();
    let mut intervals = vec![Vec::new(); borders.len()];
    let mut pairs = Vec::new();
    let min = |i: usize| borders[i].points[0].min(borders[i].points[1]);
    let max = |i: usize| borders[i].points[0].max(borders[i].points[1]);
    let mut order: Vec<_> = (0..borders.len()).collect();
    order.sort_unstable_by(|&a, &b| min(a).x.total_cmp(&min(b).x).then(a.cmp(&b)));
    for (row, &i) in order.iter().enumerate() {
        let upper = max(i) + Vec3::splat(tolerance);
        let lower = min(i) - Vec3::splat(tolerance);
        let a = &borders[i];
        for &j in &order[row + 1..] {
            let low = min(j);
            if low.x > upper.x {
                break;
            }
            let high = max(j);
            if low.y > upper.y || low.z > upper.z || high.y < lower.y || high.z < lower.z {
                continue;
            }
            let b = &borders[j];
            let orientation = if a.forward == b.forward { 1. } else { -1. };
            if a.along.dot(b.along) * orientation > -MIN_DIRECTION_DOT
                || a.normal.dot(b.normal) < 0.5
            {
                continue;
            }
            let (Some(a_overlap), Some(b_overlap)) =
                (a.overlaps(b, tolerance), b.overlaps(a, tolerance))
            else {
                continue;
            };
            if (a_overlap[1] - a_overlap[0]) * a.length < 0.35 * a.length.min(b.length)
                || (b_overlap[1] - b_overlap[0]) * b.length < 0.35 * a.length.min(b.length)
            {
                continue;
            }
            intervals[i].push(a_overlap);
            intervals[j].push(b_overlap);
            pairs.push([i.min(j), i.max(j)]);
        }
    }
    pairs.sort_unstable();
    let coverage: Vec<_> = intervals
        .iter_mut()
        .map(|parts| {
            parts.sort_unstable_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
            let mut end: f64 = 0.;
            let mut length: f64 = 0.;
            for [lo, hi] in parts {
                length += (*hi - end.max(*lo)).max(0.);
                end = end.max(*hi);
            }
            length
        })
        .collect();
    let suspect: Vec<_> = coverage.iter().map(|&x| x >= MIN_COVERAGE).collect();
    let true_edges = borders
        .iter()
        .zip(&suspect)
        .filter_map(|(b, &s)| (!s).then_some(b.edge))
        .collect();
    Seams {
        tolerance,
        borders,
        pairs,
        suspect,
        coverage,
        true_edges,
    }
}

#[derive(Default, Serialize)]
pub(super) struct Bridge {
    boundary_edges_before: usize,
    boundary_edges_after: usize,
    inserted_edge_vertices: usize,
    inserted_face_centres: usize,
    removed_vertex_duplicates: usize,
    snap_max_mm: f64,
    stitched_subedges: usize,
    rejected_snap_vertices: usize,
    new_nonmanifold_or_folded: bool,
}

pub(super) fn bridge(mesh: &TriMesh, seams: &Seams) -> Result<(TriMesh, Bridge), String> {
    let mut report = Bridge {
        boundary_edges_before: seams.borders.len(),
        ..Bridge::default()
    };
    let mut points = mesh.vertices().to_vec();
    let mut splits = vec![Vec::<f64>::new(); seams.borders.len()];
    let pairs: Vec<_> = seams
        .pairs
        .iter()
        .copied()
        .filter(|&[a, b]| seams.suspect[a] && seams.suspect[b])
        .collect();
    let min_segment = seams.tolerance * 0.10;
    for &[a, b] in &pairs {
        for (base, other) in [(a, b), (b, a)] {
            let at = &seams.borders[base];
            for p in seams.borders[other].points {
                let t = at.parameter(p);
                if t * at.length > min_segment
                    && (1. - t) * at.length > min_segment
                    && at.distance_at(p, t) <= seams.tolerance
                {
                    splits[base].push(t);
                }
            }
        }
    }
    let mut split_by_edge = BTreeMap::new();
    let chains: Vec<_> = seams
        .borders
        .iter()
        .zip(&mut splits)
        .map(|(border, parameters)| {
            parameters.sort_unstable_by(f64::total_cmp);
            let mut chain = vec![border.edge[0]];
            let mut previous = 0.;
            for &t in parameters.iter() {
                if (t - previous) * border.length < min_segment {
                    continue;
                }
                chain.push(points.len() as u32);
                points.push(border.points[0].lerp(border.points[1], t));
                previous = t;
                report.inserted_edge_vertices += 1;
            }
            chain.push(border.edge[1]);
            if chain.len() > 2 {
                split_by_edge.insert(border.edge, chain.clone());
            }
            chain
        })
        .collect();

    let mut snaps = Vec::new();
    let mut segment_pairs = Vec::new();
    let point = |v: u32| points[v as usize];
    for &[a, b] in &pairs {
        for u in chains[a].windows(2) {
            let mut chosen: Option<(f64, [u32; 2])> = None;
            for w in chains[b].windows(2) {
                for v in [[w[0], w[1]], [w[1], w[0]]] {
                    let lengths = [
                        point(u[0]).distance(point(u[1])),
                        point(v[0]).distance(point(v[1])),
                    ];
                    let da = point(u[0]).distance(point(v[0]));
                    let db = point(u[1]).distance(point(v[1]));
                    let limit = seams.tolerance.min(0.45 * lengths[0].max(lengths[1]));
                    let cost = da + db;
                    if da <= limit && db <= limit && chosen.is_none_or(|(old, _)| cost < old) {
                        chosen = Some((cost, v));
                    }
                }
            }
            if let Some((_, v)) = chosen {
                segment_pairs.push(([u[0], u[1]], v));
                for (a, b) in u.iter().copied().zip(v) {
                    if a != b {
                        snaps.push((point(a).distance(point(b)), edge_key(a, b)));
                    }
                }
            }
        }
    }
    snaps.sort_unstable_by(|(a, ae), (b, be)| a.total_cmp(b).then(ae.cmp(be)));
    snaps.dedup_by_key(|(_, edge)| *edge);

    let mut triangles = Vec::new();
    let mut faces = Vec::new();
    let mut reference_normal = Vec::new();
    for (i, &tri) in mesh.triangles().iter().enumerate() {
        let mut emit = |triangle| {
            triangles.push(triangle);
            faces.push(mesh.face_of()[i]);
            reference_normal.push(mesh.triangle_normal(i as u32).unwrap().get());
        };
        let sides = std::array::from_fn::<_, 3, _>(|j| {
            split_by_edge.get(&edge_key(tri[j], tri[(j + 1) % 3]))
        });
        if sides.iter().all(|x| x.is_none()) {
            emit(tri);
            continue;
        }
        let midpoint = points.len() as u32;
        points.push(tri.iter().map(|&v| points[v as usize]).sum::<Vec3>() / 3.);
        report.inserted_face_centres += 1;
        for j in 0..3 {
            let u = tri[j];
            let v = tri[(j + 1) % 3];
            if let Some(edge) = sides[j] {
                for w in edge.windows(2) {
                    if u <= v {
                        emit([w[0], w[1], midpoint]);
                    } else {
                        emit([w[1], w[0], midpoint]);
                    }
                }
            } else {
                emit([u, v, midpoint]);
            }
        }
    }

    let mut rejected = BTreeSet::new();
    let mut reps = Vec::new();
    for _ in 0..6 {
        reps = (0..points.len() as u32).collect();
        for &(_, [a, b]) in &snaps {
            if rejected.contains(&a) || rejected.contains(&b) {
                continue;
            }
            let a = root(&mut reps, a);
            let b = root(&mut reps, b);
            reps[a.max(b) as usize] = a.min(b);
        }
        for i in 0..reps.len() {
            reps[i] = root(&mut reps, i as u32);
        }
        let bad = invalid_groups(
            &points,
            &triangles,
            &reference_normal,
            &reps,
            seams.tolerance,
        );
        if bad.is_empty() {
            break;
        }
        for (i, &v) in reps.iter().enumerate() {
            if bad.contains(&v) {
                rejected.insert(i as u32);
            }
        }
    }
    if !invalid_groups(
        &points,
        &triangles,
        &reference_normal,
        &reps,
        seams.tolerance,
    )
    .is_empty()
    {
        // All untrusted joins are rejected. Return the input instead of a
        // partially corrupted selected surface.
        report.new_nonmanifold_or_folded = true;
        report.boundary_edges_after = report.boundary_edges_before;
        return Ok((mesh.clone(), report));
    }
    report.rejected_snap_vertices = rejected.len();
    for (i, &v) in reps.iter().enumerate() {
        if i != v as usize {
            report.removed_vertex_duplicates += 1;
            report.snap_max_mm = report
                .snap_max_mm
                .max(points[i].distance(points[v as usize]));
        }
    }
    report.stitched_subedges = segment_pairs
        .iter()
        .filter(|(a, b)| a.map(|i| reps[i as usize]) == b.map(|i| reps[i as usize]))
        .count();

    let mut compact = vec![u32::MAX; points.len()];
    let mut stitched_vertices = Vec::new();
    for tri in &mut triangles {
        *tri = tri.map(|v| {
            let old = reps[v as usize] as usize;
            if compact[old] == u32::MAX {
                compact[old] = stitched_vertices.len() as u32;
                stitched_vertices.push(points[old]);
            }
            compact[old]
        });
    }
    let mesh = TriMesh::new(
        stitched_vertices,
        triangles,
        faces,
        mesh.faces().to_vec(),
        MeshBuildOptions::default(),
    )
    .map_err(|e| e.to_string())?;
    report.boundary_edges_after = mesh.boundary_edges().len();
    Ok((mesh, report))
}

fn root(parent: &mut [u32], mut i: u32) -> u32 {
    while parent[i as usize] != i {
        let j = parent[parent[i as usize] as usize];
        parent[i as usize] = j;
        i = j;
    }
    i
}

fn invalid_groups(
    points: &[Vec3],
    triangles: &[[u32; 3]],
    normals: &[Vec3],
    reps: &[u32],
    tol: f64,
) -> BTreeSet<u32> {
    let mut bad = BTreeSet::new();
    for (i, &r) in reps.iter().enumerate() {
        if points[i].distance(points[r as usize]) > tol + 1e-8 {
            bad.insert(r);
        }
    }
    let mut uses = BTreeMap::<Edge, [usize; 2]>::new();
    for (&tri, n) in triangles.iter().zip(normals) {
        let snapped = tri.map(|i| reps[i as usize]);
        let [a, b, c] = snapped.map(|i| points[i as usize]);
        if (b - a).cross(c - a).dot(*n) <= 0. {
            bad.extend(snapped);
        }
        for (a, b) in [
            (snapped[0], snapped[1]),
            (snapped[1], snapped[2]),
            (snapped[2], snapped[0]),
        ] {
            let front = usize::from(a < b);
            let count = uses.entry(edge_key(a, b)).or_default();
            count[front] += 1;
            if count[front] > 1 || count[0] + count[1] > 2 {
                bad.extend([a, b]);
            }
        }
    }
    bad
}

#[cfg(test)]
mod tests {
    use super::super::subdivision_test_mesh;
    use super::*;

    #[test]
    fn classifies_and_stitches_a_mismatched_boundary_chain() {
        let mesh = subdivision_test_mesh(
            &[
                [0., 0., 0.],
                [1., 0., 0.],
                [1., 1., 0.],
                [0., 1., 0.],
                [1.004, 0., 0.],
                [2., 0., 0.],
                [2., 1., 0.],
                [1.004, 1., 0.],
                [1.004, 0.5, 0.],
            ],
            &[[0, 1, 2], [0, 2, 3], [4, 5, 8], [5, 6, 8], [8, 6, 7]],
        );
        let seams = classify(&mesh, 0.01);
        assert_eq!(seams.seam_edges().len(), 3);
        let (stitched, report) = bridge(&mesh, &seams).unwrap();
        assert_eq!(report.stitched_subedges, 2);
        assert_eq!(
            report.boundary_edges_before - report.boundary_edges_after,
            3
        );
        assert!(
            stitched
                .edge_adjacency()
                .iter()
                .all(|edge| edge.uses.len() <= 2)
        );
    }
}
