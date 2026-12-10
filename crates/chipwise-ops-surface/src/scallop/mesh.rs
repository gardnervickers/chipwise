//! Exposed edges that may be gaps in CAD tessellation.

use std::collections::BTreeSet;

use chipwise_geom::{FaceId, Point3, TriMesh, Vec3};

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
}
