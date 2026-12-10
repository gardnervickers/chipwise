//! Exposed edges that may be gaps in CAD tessellation, and stitching them.

use std::collections::{BTreeSet, HashMap};

use chipwise_geom::{FaceId, MeshBuildOptions, Point3, TriMesh, Vec3};

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct SeamDiagnostics {
    pub edges: usize,
    pub faces: BTreeSet<FaceId>,
}

struct Border {
    points: [Point3; 2],
    lower: Point3,
    upper: Point3,
    direction: Vec3,
    length: f64,
    face: FaceId,
}

impl Border {
    fn parameter_mm(&self, point: Point3) -> f64 {
        (point - self.points[0]).dot(self.direction)
    }

    fn overlaps(&self, other: &Self, tolerance_mm: f64) -> bool {
        let [a, b] = other.points.map(|point| self.parameter_mm(point));
        let lo = a.min(b).max(0.0);
        let hi = a.max(b).min(self.length);

        // Only report edges with substantial overlap. A corner where edges
        // meet end-to-end is a normal boundary, even on coarse CAD meshes.
        if hi - lo < 0.35 * self.length.min(other.length) {
            return false;
        }
        [lo, hi].into_iter().all(|t| {
            let point = self.points[0] + self.direction * t;
            let s = other.parameter_mm(point).clamp(0.0, other.length);
            point.distance(other.points[0] + other.direction * s) <= tolerance_mm
        })
    }
}

/// Detects full and partial seam candidates before subdivision. The source
/// face IDs identify the affected CAD faces. Without correspondence to a
/// shared CAD edge, proximity cannot establish a stitch.
pub(super) fn unresolved_seams(mesh: &TriMesh, tolerance_mm: f64) -> SeamDiagnostics {
    let mut borders: Vec<_> = mesh
        .edge_adjacency()
        .into_iter()
        .filter_map(|edge| {
            let [usage] = edge.uses.as_slice() else {
                return None;
            };
            let mut points = edge.vertices.map(|index| mesh.vertices()[index as usize]);
            if !usage.forward {
                points.swap(0, 1);
            }
            let delta = points[1] - points[0];
            Some(Border {
                points,
                lower: points[0].min(points[1]),
                upper: points[0].max(points[1]),
                direction: delta.try_normalize()?,
                length: delta.length(),
                face: mesh.face_of()[usage.triangle as usize],
            })
        })
        .collect();
    let extents = mesh.bounds().extent();
    let axis = (0..3)
        .max_by(|&a, &b| extents[a].total_cmp(&extents[b]))
        .unwrap();
    borders.sort_by(|a, b| a.lower[axis].total_cmp(&b.lower[axis]));

    let mut candidates = vec![false; borders.len()];
    for (i, a) in borders.iter().enumerate() {
        let lower = a.lower - Vec3::splat(tolerance_mm);
        let upper = a.upper + Vec3::splat(tolerance_mm);
        for (j, b) in borders.iter().enumerate().skip(i + 1) {
            if b.lower[axis] > upper[axis] {
                break;
            }
            if !b.lower.cmple(upper).all() || !b.upper.cmpge(lower).all() {
                continue;
            }
            if a.direction.dot(b.direction) <= -0.98
                && a.overlaps(b, tolerance_mm)
                && b.overlaps(a, tolerance_mm)
            {
                candidates[i] = true;
                candidates[j] = true;
            }
        }
    }
    SeamDiagnostics {
        edges: candidates.iter().filter(|&&candidate| candidate).count(),
        faces: borders
            .iter()
            .zip(candidates)
            .filter_map(|(border, candidate)| candidate.then_some(border.face))
            .collect(),
    }
}

/// Joins faces that the CAD tessellation met without shared vertices, so
/// that a front crosses from one face to the next instead of starting again
/// at the seam. Faces are meshed one at a time, so both sides of a shared
/// curve carry their own vertices on it. A border vertex of one face that
/// lies within `tolerance_mm` of a border edge of another face splits that
/// edge, and border vertices of different faces within `tolerance_mm` merge.
/// Both sides then run through the same vertices and share their edges.
/// Only borders of different faces are joined: a slit inside one face stays
/// open. Positions do not move; a split leaves the new vertex off the old
/// chord by at most the tolerance.
pub(super) fn stitch_seams(mesh: &TriMesh, tolerance_mm: f64) -> Result<TriMesh, String> {
    let face_of = mesh.face_of();
    let borders = |triangles: &[[u32; 3]]| {
        let mut uses: HashMap<[u32; 2], Vec<(u32, usize)>> = HashMap::new();
        for (t, triangle) in triangles.iter().enumerate() {
            for side in 0..3 {
                let (a, b) = (triangle[side], triangle[(side + 1) % 3]);
                uses.entry([a.min(b), a.max(b)])
                    .or_default()
                    .push((t as u32, side));
            }
        }
        let mut sides: Vec<_> = uses
            .into_values()
            .filter_map(|uses| match uses.as_slice() {
                [only] => Some(*only),
                _ => None,
            })
            .collect();
        sides.sort_unstable();
        sides
    };
    let vertices = mesh.vertices();
    let cell = (4.0 * tolerance_mm).max(1.0);
    let key = |p: Point3| p.to_array().map(|x| (x / cell).floor() as i64);

    // Merge border vertices of different faces that stand on one point.
    let mut triangles = mesh.triangles().to_vec();
    let mut owner: Vec<Option<FaceId>> = vec![None; vertices.len()];
    for (t, side) in borders(&triangles) {
        let triangle = triangles[t as usize];
        for v in [triangle[side], triangle[(side + 1) % 3]] {
            owner[v as usize].get_or_insert(face_of[t as usize]);
        }
    }
    let mut grid: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
    let mut remap: Vec<u32> = (0..vertices.len() as u32).collect();
    for (v, face) in owner.iter().enumerate() {
        let Some(face) = face else { continue };
        let point = vertices[v];
        let [x, y, z] = key(point);
        let near = (x - 1..=x + 1)
            .flat_map(|x| {
                (y - 1..=y + 1).flat_map(move |y| (z - 1..=z + 1).map(move |z| [x, y, z]))
            })
            .filter_map(|cell| grid.get(&cell))
            .flatten()
            .copied()
            .filter(|&u| {
                owner[u as usize] != Some(*face)
                    && vertices[u as usize].distance(point) <= tolerance_mm
            })
            .min();
        match near {
            Some(u) => remap[v] = u,
            None => grid.entry(key(point)).or_default().push(v as u32),
        }
    }
    for index in triangles.iter_mut().flatten() {
        *index = remap[*index as usize];
    }

    // Split each border edge at the other faces' border vertices on it.
    let sides = borders(&triangles);
    let mut on_border: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
    let mut border_face: HashMap<u32, FaceId> = HashMap::new();
    for &(t, side) in &sides {
        let triangle = triangles[t as usize];
        for v in [triangle[side], triangle[(side + 1) % 3]] {
            if border_face.insert(v, face_of[t as usize]).is_none() {
                on_border
                    .entry(key(vertices[v as usize]))
                    .or_default()
                    .push(v);
            }
        }
    }
    let mut splits: HashMap<u32, (usize, Vec<u32>)> = HashMap::new();
    for &(t, side) in &sides {
        let triangle = triangles[t as usize];
        let (a, b) = (triangle[side], triangle[(side + 1) % 3]);
        let (pa, pb) = (vertices[a as usize], vertices[b as usize]);
        let length = pa.distance(pb);
        if length <= tolerance_mm {
            continue;
        }
        let direction = (pb - pa) / length;
        let [lo, hi] = [pa.min(pb), pa.max(pb)].map(key);
        let face = face_of[t as usize];
        let mut found: Vec<(f64, u32)> = Vec::new();
        for x in lo[0] - 1..=hi[0] + 1 {
            for y in lo[1] - 1..=hi[1] + 1 {
                for z in lo[2] - 1..=hi[2] + 1 {
                    for &v in on_border.get(&[x, y, z]).into_iter().flatten() {
                        if v == a || v == b || border_face.get(&v) == Some(&face) {
                            continue;
                        }
                        let p = vertices[v as usize];
                        let along = (p - pa).dot(direction);
                        if along > tolerance_mm
                            && along < length - tolerance_mm
                            && (pa + direction * along).distance(p) <= tolerance_mm
                        {
                            found.push((along, v));
                        }
                    }
                }
            }
        }
        if found.is_empty() {
            continue;
        }
        found.sort_by(|x, y| x.0.total_cmp(&y.0));
        let points = found.into_iter().map(|(_, v)| v).collect();
        // A triangle with two split border sides is a sliver at a corner;
        // its first side is enough to join the seam there.
        splits.entry(t).or_insert((side, points));
    }
    if splits.is_empty() && remap.iter().enumerate().all(|(v, &u)| v as u32 == u) {
        return Ok(mesh.clone());
    }
    let mut stitched = Vec::with_capacity(triangles.len() + splits.len() * 2);
    let mut stitched_faces = Vec::with_capacity(stitched.capacity());
    for (t, triangle) in triangles.iter().enumerate() {
        match splits.get(&(t as u32)) {
            Some((side, points)) => {
                let (a, b, c) = (
                    triangle[*side],
                    triangle[(side + 1) % 3],
                    triangle[(side + 2) % 3],
                );
                let chain: Vec<u32> = std::iter::once(a)
                    .chain(points.iter().copied())
                    .chain(std::iter::once(b))
                    .collect();
                for pair in chain.windows(2) {
                    stitched.push([pair[0], pair[1], c]);
                    stitched_faces.push(face_of[t]);
                }
            }
            None => {
                stitched.push(*triangle);
                stitched_faces.push(face_of[t]);
            }
        }
    }
    // Drop the vertices merged away, so that every vertex has a triangle.
    let mut index = vec![u32::MAX; vertices.len()];
    let mut kept = Vec::new();
    for v in stitched.iter_mut().flatten() {
        if index[*v as usize] == u32::MAX {
            index[*v as usize] = kept.len() as u32;
            kept.push(vertices[*v as usize]);
        }
        *v = index[*v as usize];
    }
    TriMesh::new(
        kept,
        stitched,
        stitched_faces,
        mesh.faces().to_vec(),
        MeshBuildOptions {
            drop_degenerate: true,
            weld_tolerance_mm: None,
        },
    )
    .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::{FaceInfo, MeshBuildOptions, SurfaceHint};

    fn pair(offset: f64, reverse: bool, weld: bool) -> TriMesh {
        let right = if reverse { [3, 5, 4] } else { [3, 4, 5] };
        TriMesh::new(
            [
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
                [1.0 + offset, 0.0, 0.0],
                [2.0 + offset, 0.0, 0.0],
                [1.0 + offset, 1.0, 0.0],
            ]
            .map(Point3::from_array)
            .to_vec(),
            vec![[0, 1, 2], right],
            vec![FaceId(10), FaceId(11)],
            [10, 11]
                .map(|id| FaceInfo {
                    id: FaceId(id),
                    hint: SurfaceHint::Freeform,
                })
                .to_vec(),
            MeshBuildOptions {
                weld_tolerance_mm: weld.then_some(0.0),
                ..MeshBuildOptions::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn reports_exposed_opposite_edges_and_their_source_faces() {
        let mesh = pair(0.001, false, false);
        let before = mesh.boundary_edges();
        assert_eq!(
            unresolved_seams(&mesh, 0.005),
            SeamDiagnostics {
                edges: 2,
                faces: [FaceId(10), FaceId(11)].into(),
            }
        );
        assert_eq!(mesh.boundary_edges(), before);
    }

    #[test]
    fn excludes_shared_edges_and_distinct_limits() {
        for mesh in [
            pair(0.0, false, true),
            pair(0.001, true, false),
            pair(0.1, false, false),
        ] {
            assert_eq!(unresolved_seams(&mesh, 0.005), SeamDiagnostics::default());
        }
    }

    fn faces(vertices: &[[f64; 3]], triangles: Vec<[u32; 3]>, face_of: &[u32]) -> TriMesh {
        let ids: BTreeSet<_> = face_of.iter().copied().collect();
        TriMesh::new(
            vertices.iter().copied().map(Point3::from_array).collect(),
            triangles,
            face_of.iter().map(|&id| FaceId(id)).collect(),
            ids.into_iter()
                .map(|id| FaceInfo {
                    id: FaceId(id),
                    hint: SurfaceHint::Freeform,
                })
                .collect(),
            MeshBuildOptions::default(),
        )
        .unwrap()
    }

    /// Two faces meshed apart: the left meets the seam x = 1 in one edge,
    /// the right in two, with its middle vertex a little off the left's
    /// chord. Stitched, only the outline stays a border.
    #[test]
    fn stitches_a_seam_whose_sides_have_different_vertices() {
        let mesh = faces(
            &[
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 2.0, 0.0],
                [0.0, 2.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.002, 1.0, 0.0],
                [1.0, 2.0, 0.0],
                [2.0, 0.0, 0.0],
                [2.0, 2.0, 0.0],
            ],
            vec![[0, 1, 2], [0, 2, 3], [4, 7, 5], [5, 7, 8], [5, 8, 6]],
            &[10, 10, 11, 11, 11],
        );
        assert_eq!(mesh.boundary_edges().len(), 9);
        let stitched = stitch_seams(&mesh, 0.005).unwrap();
        assert_eq!(stitched.boundary_edges().len(), 6);
        assert_eq!(stitched.vertices().len(), 7);
        assert_eq!(
            unresolved_seams(&stitched, 0.005),
            SeamDiagnostics::default()
        );
        let area = |mesh: &TriMesh| {
            (0..mesh.triangles().len() as u32)
                .map(|t| mesh.triangle_area(t).unwrap())
                .sum::<f64>()
        };
        // The left face gains the sliver up to the right's vertex.
        assert!((area(&stitched) - area(&mesh) - 0.002).abs() < 1e-9);
    }

    /// A slit inside one face, and faces further apart than the tolerance,
    /// stay open.
    #[test]
    fn leaves_slits_and_real_gaps_open() {
        let slit = faces(
            &[
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
                [1.001, 0.0, 0.0],
                [2.0, 0.0, 0.0],
                [1.001, 1.0, 0.0],
            ],
            vec![[0, 1, 2], [3, 4, 5]],
            &[10, 10],
        );
        let gap = pair(0.1, false, false);
        for mesh in [slit, gap] {
            let stitched = stitch_seams(&mesh, 0.005).unwrap();
            assert_eq!(stitched.boundary_edges().len(), mesh.boundary_edges().len());
        }
        let near = stitch_seams(&pair(0.001, false, false), 0.005).unwrap();
        assert_eq!(near.boundary_edges().len(), 4);
    }
}
