//! Mesh-derived orientation reference for contact-dependent axis policies.

use chipwise_contact::{ContactFeature, LocateContact};
use chipwise_geom::{Point3, TriMesh, Unit3, Vec3};

/// One normal per triangle corner. Separate triangle fans at a sharp edge
/// can assign different normals to the same indexed vertex.
#[derive(Default)]
pub(super) struct PhongNormals {
    corners: Vec<[Option<Unit3>; 3]>,
    max_facet_deviation_rad: f64,
}

impl PhongNormals {
    pub(super) fn prepare(mesh: &TriMesh, crease_angle_rad: f64) -> Self {
        let triangles = mesh.triangles();
        let minimum_dot = crease_angle_rad.cos() + 8.0 * f64::EPSILON;
        let mut groups = CornerGroups((0..3 * triangles.len()).collect());
        for edge in mesh.edge_adjacency() {
            let [a, b] = edge.uses.as_slice() else {
                continue;
            };
            let (Some(na), Some(nb)) = (
                mesh.triangle_normal(a.triangle),
                mesh.triangle_normal(b.triangle),
            ) else {
                continue;
            };
            if a.triangle == b.triangle
                || a.forward == b.forward
                || na.get().dot(nb.get()) <= minimum_dot
            {
                continue;
            }
            let [a, b] = [a.triangle as usize, b.triangle as usize];
            for vertex in edge.vertices {
                if let (Some(u), Some(v)) =
                    (corner(triangles[a], vertex), corner(triangles[b], vertex))
                {
                    groups.join(3 * a + u, 3 * b + v);
                }
            }
        }

        let mut weighted = vec![Vec3::ZERO; groups.0.len()];
        for (index, vertices) in triangles.iter().enumerate() {
            let Some(normal) = mesh.triangle_normal(index as u32) else {
                continue;
            };
            let points = vertices.map(|vertex| mesh.vertices()[vertex as usize]);
            for i in 0..3 {
                let a = direction(points[(i + 1) % 3] - points[i]);
                let b = direction(points[(i + 2) % 3] - points[i]);
                if let (Some(a), Some(b)) = (a, b) {
                    weighted[groups.root(3 * index + i)] += a.angle_to(&b) * normal.get();
                }
            }
        }
        let groups_normals: Vec<_> = weighted.into_iter().map(Unit3::new).collect();
        let mut max_facet_deviation_rad: f64 = 0.0;
        let corners = triangles
            .iter()
            .enumerate()
            .map(|(index, _)| {
                let facet = mesh.triangle_normal(index as u32);
                std::array::from_fn(|i| {
                    let normal = groups_normals[groups.root(3 * index + i)].or(facet);
                    if let (Some(facet), Some(normal)) = (facet, normal) {
                        let angle = facet.angle_to(&normal);
                        // A cone of at most 90° contains every nonnegative
                        // combination of the corner normals. Beyond it use
                        // the universal bound.
                        let bound = if angle < std::f64::consts::FRAC_PI_2 {
                            angle + 32.0 * f64::EPSILON
                        } else {
                            std::f64::consts::PI
                        };
                        max_facet_deviation_rad = max_facet_deviation_rad.max(bound);
                    }
                    normal
                })
            })
            .collect();
        Self {
            corners,
            max_facet_deviation_rad,
        }
    }

    pub(super) fn max_facet_deviation_rad(&self) -> f64 {
        self.max_facet_deviation_rad
    }

    pub(super) fn at(&self, mesh: &TriMesh, contact: &LocateContact) -> Option<Unit3> {
        let triangle = contact.triangle?;
        let normals = self.corners.get(triangle as usize)?;
        let vertices = *mesh.triangles().get(triangle as usize)?;
        match contact.feature {
            ContactFeature::Facet => {
                let [a, b, c] = mesh.triangle(triangle)?;
                let [u, v, w] = barycentric(contact.cc_point, a, b, c)?;
                Unit3::new(normals[0]?.get() * u + normals[1]?.get() * v + normals[2]?.get() * w)
            }
            ContactFeature::Edge([start, end]) => {
                let start_point = *mesh.vertices().get(start as usize)?;
                let edge = *mesh.vertices().get(end as usize)? - start_point;
                let edge_direction = direction(edge)?.get();
                let along = ((contact.cc_point - start_point).dot(edge_direction)
                    / edge.dot(edge_direction))
                .clamp(0.0, 1.0);
                Unit3::new(
                    normals[corner(vertices, start)?]?
                        .get()
                        .lerp(normals[corner(vertices, end)?]?.get(), along),
                )
            }
            ContactFeature::Vertex(vertex) => normals[corner(vertices, vertex)?],
        }
    }
}

fn corner(vertices: [u32; 3], vertex: u32) -> Option<usize> {
    vertices.into_iter().position(|index| index == vertex)
}

fn direction(vector: Vec3) -> Option<Unit3> {
    Unit3::new(vector / vector.abs().max_element())
}

fn barycentric(point: Point3, a: Point3, b: Point3, c: Point3) -> Option<[f64; 3]> {
    let ab = b - a;
    let ac = c - a;
    let ap = point - a;
    let scale = ab.abs().max(ac.abs()).max_element();
    let (ab, ac, ap) = (ab / scale, ac / scale, ap / scale);
    let area = ab.cross(ac);
    let magnitude = area.abs();
    let axis = if magnitude.x >= magnitude.y && magnitude.x >= magnitude.z {
        0
    } else if magnitude.y >= magnitude.z {
        1
    } else {
        2
    };
    let v = ap.cross(ac)[axis] / area[axis];
    let w = ab.cross(ap)[axis] / area[axis];
    if !v.is_finite() || !w.is_finite() {
        return None;
    }
    // Guard against roundoff near an edge. The final normalization makes
    // the common scale of the three nonnegative weights irrelevant.
    Some([1.0 - v - w, v, w].map(|weight| weight.clamp(0.0, 1.0)))
}

struct CornerGroups(Vec<usize>);

impl CornerGroups {
    fn root(&mut self, mut index: usize) -> usize {
        while self.0[index] != index {
            let parent = self.0[index];
            self.0[index] = self.0[parent];
            index = parent;
        }
        index
    }

    fn join(&mut self, a: usize, b: usize) {
        let a = self.root(a);
        let b = self.root(b);
        self.0[a.max(b)] = a.min(b);
    }
}

#[cfg(test)]
mod tests {
    use chipwise_cutter::SegmentRole;
    use chipwise_geom::{FaceId, FaceInfo, MeshBuildOptions, SurfaceHint};

    use super::*;

    fn fold(angle: f64) -> TriMesh {
        let (sine, cosine) = angle.sin_cos();
        TriMesh::new(
            vec![
                Point3::ZERO,
                Point3::X,
                Point3::Y,
                Point3::new(0.0, -cosine, sine),
            ],
            vec![[0, 1, 2], [1, 0, 3]],
            vec![FaceId(0), FaceId(0)],
            vec![FaceInfo {
                id: FaceId(0),
                hint: SurfaceHint::Freeform,
            }],
            MeshBuildOptions::default(),
        )
        .unwrap()
    }

    fn witness(triangle: u32, feature: ContactFeature, point: Point3) -> LocateContact {
        LocateContact {
            t: 0.0,
            tip: point,
            touched: true,
            triangle: Some(triangle),
            feature,
            cc_point: point,
            cc_normal: None,
            tool_normal: None,
            band_index: None,
            role: SegmentRole::Cutting,
        }
    }

    #[test]
    fn phong_reuses_normals_across_smooth_facet_edge_and_vertex_witnesses() {
        let angle = 20.0_f64.to_radians();
        let part = fold(angle);
        let normals = PhongNormals::prepare(&part, 30.0_f64.to_radians());
        let (sine, cosine) = (angle / 2.0).sin_cos();
        let expected = Unit3::new(Vec3::new(0.0, sine, cosine)).unwrap();
        for (feature, point) in [
            (ContactFeature::Facet, Point3::X * 0.25),
            (ContactFeature::Edge([0, 1]), Point3::X * 0.25),
            (ContactFeature::Vertex(0), Point3::ZERO),
        ] {
            for triangle in 0..2 {
                let actual = normals
                    .at(&part, &witness(triangle, feature, point))
                    .unwrap();
                assert!(actual.angle_to(&expected) < 1.0e-12);
                let facet = part.triangle_normal(triangle).unwrap();
                assert!(actual.angle_to(&facet) <= normals.max_facet_deviation_rad());
            }
        }
        assert!((normals.max_facet_deviation_rad() - angle / 2.0).abs() < 1.0e-12);
    }

    #[test]
    fn phong_preserves_a_crease_at_the_threshold() {
        let angle = 30.0_f64.to_radians();
        let part = fold(angle);
        let normals = PhongNormals::prepare(&part, angle);
        for triangle in 0..2 {
            let edge = witness(triangle, ContactFeature::Edge([0, 1]), Point3::X * 0.5);
            let actual = normals.at(&part, &edge).unwrap();
            assert!(actual.angle_to(&part.triangle_normal(triangle).unwrap()) < 1.0e-12);
        }
    }
}
