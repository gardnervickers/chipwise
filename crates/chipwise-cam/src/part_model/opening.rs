//! The finite opening inside a qualified STEP hole, independent of the
//! cutting strategy. All coordinates and cylinders are in the part frame.
use crate::projection::{WALL_EPS, bore_intrudes};
use chipwise_geom::{FaceId, Point3, RemovalCylinder, TriMesh, Unit3};

const EPS_MM: f64 = 1e-8;

impl super::PartModel {
    /// Intersect the requested cylinder with the empty stage common to all
    /// selected patches. A pilot or drill point is a separate shape. Motion
    /// past a through exit gains no authorization outside the actual wall.
    pub(crate) fn checked_opening(
        &self,
        mesh: &TriMesh,
        feature: &str,
        ids: &[usize],
        requested: RemovalCylinder,
    ) -> Option<RemovalCylinder> {
        if ids.is_empty() || requested.point_mm() != 0. {
            return None;
        }
        let mut radius = requested.radius_mm();
        let axis = requested.axis_out().get();
        let mut top = 0.0_f64;
        let mut bottom = -requested.depth_mm();
        let mut mouth_z = f64::INFINITY;
        for &id in ids {
            let face = self.hole_wall(feature, id)?;
            let origin = Point3::from_array(face.origin?) - requested.mouth();
            let direction = Unit3::new(Point3::from_array(face.direction?))?.get();
            if axis.cross(direction).length() > 1e-12
                || (face.radius? - requested.radius_mm()).abs() > EPS_MM
            {
                return None;
            }
            let (lo, hi) = mesh
                .face_triangle_ranges(FaceId(id.try_into().ok()?))
                .iter()
                .cloned()
                .flatten()
                .filter_map(|i| mesh.triangle(i))
                .flatten()
                .map(|p| (p - requested.mouth()).dot(axis))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), z| {
                    (lo.min(z), hi.max(z))
                });
            top = top.min(hi);
            mouth_z = mouth_z.min(hi);
            bottom = bottom.max(lo);
            if top <= bottom {
                return None;
            }
            // Bound any centre displacement at both ends of the slab.
            for z in [top, bottom] {
                let off_axis = (axis * z - origin).cross(direction).length();
                if off_axis > EPS_MM {
                    return None;
                }
                radius = radius.min(face.radius? - off_axis);
            }
        }
        let bore = RemovalCylinder::new(
            requested.mouth() + axis * top,
            requested.axis_out(),
            top - bottom,
            radius,
        )?;
        if (top - mouth_z).abs() < EPS_MM
            && let Some(opening) = self.clear_mouth(mesh, ids, bore)
        {
            return Some(opening);
        }
        Some(bore)
    }

    /// A widening countersink continues the empty disk above the wall.
    /// Its tessellated lower rim otherwise reaches inside that disk. Check
    /// every other face for a lip, bridge or overhang in the added span.
    fn clear_mouth(
        &self,
        mesh: &TriMesh,
        ids: &[usize],
        bore: RemovalCylinder,
    ) -> Option<RemovalCylinder> {
        let radius = bore.radius_mm();
        let axis = bore.axis_out().get();
        let x = axis.any_orthonormal_vector();
        let y = axis.cross(x);
        let relative = |p: Point3| {
            let v = p - bore.mouth();
            Point3::new(v.dot(x), v.dot(y), v.dot(axis))
        };
        let triangles = |id: usize| {
            mesh.face_triangle_ranges(FaceId(id as u32))
                .iter()
                .cloned()
                .flatten()
                .filter_map(|i| mesh.triangle(i))
                .map(|t| t.map(relative))
        };
        let mut cones = Vec::new();
        let mut height = f64::INFINITY;
        for face in self.faces().filter(|f| f.kind == "cone") {
            let (Some(axis), Some(origin)) = (
                face.direction
                    .and_then(|d| Unit3::new(Point3::from_array(d))),
                face.origin,
            ) else {
                continue;
            };
            let skew = axis.get().cross(bore.axis_out().get()).length();
            if skew > 1e-12 || relative(Point3::from_array(origin)).truncate().length() > EPS_MM {
                continue;
            }
            let points = || triangles(face.id).flatten();
            let low = points().min_by(|a, b| a.z.total_cmp(&b.z))?;
            let high = points().max_by(|a, b| a.z.total_cmp(&b.z))?;
            if low.z.abs() > EPS_MM
                || high.z <= EPS_MM
                || (low.truncate().length() - radius).abs() > EPS_MM
                || high.truncate().length() <= radius
            {
                continue;
            }
            // A coaxial cone's radius is linear in height. A stitched
            // intersection with another face can be off the cone but must
            // still stay outside the disk. That other face is checked below.
            if points().all(|p| p.truncate().length() >= radius - EPS_MM) {
                cones.push(face.id);
                height = height.min(high.z);
            }
        }
        // Include the join itself so a roof exactly level with the mouth
        // still blocks the opening. Give unrelated faces no rim tolerance.
        if cones.is_empty()
            || self
                .faces()
                .filter(|f| !ids.contains(&f.id) && !cones.contains(&f.id))
                .any(|f| {
                    triangles(f.id).any(|t| {
                        bore_intrudes(t, -EPS_MM, height, radius + WALL_EPS, 0., |_| false)
                    })
                })
        {
            return None;
        }
        RemovalCylinder::new(
            bore.mouth() + axis * height,
            bore.axis_out(),
            bore.depth_mm() + height,
            radius,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opening_chamfer_must_widen_and_the_whole_added_disk_must_be_empty() {
        // Use the cone and plane identities from a checked STEP. Construct
        // just the candidate facets for the mouth test in that cone's frame.
        let part = crate::analyse_step(include_bytes!(
            "../../../../cam/fixtures/coupons/step-holes.step"
        ))
        .unwrap();
        let model = part.model.as_ref().unwrap();
        let cone = model.faces().find(|face| face.kind == "cone").unwrap();
        let plane = model.faces().find(|face| face.kind == "plane").unwrap();
        let origin = Point3::from_array(cone.origin.unwrap());
        let bore = RemovalCylinder::new(origin, Unit3::Z, 1., 2.).unwrap();
        let check = |rim, y, h| {
            let mesh = TriMesh::new(
                vec![
                    origin + Point3::new(2., 0., 0.),
                    origin + Point3::new(0., 2., 0.),
                    origin + Point3::new(rim, 0., 1.),
                    origin + Point3::new(-4., y, h),
                    origin + Point3::new(4., y, h),
                    origin + Point3::new(0., 4., h),
                ],
                vec![[0, 1, 2], [3, 4, 5]],
                vec![FaceId(cone.id as u32), FaceId(plane.id as u32)],
                model.prepared_mesh(false).unwrap().faces().to_vec(),
                Default::default(),
            )
            .unwrap();
            model.clear_mouth(&mesh, &[], bore).map(|b| b.mouth().z)
        };
        assert_eq!(check(3., 2.1, 0.4), Some(origin.z + 1.));
        assert_eq!(check(1.9, 2.1, 0.4), None);
        assert_eq!(check(3., 1.999, 0.4), None);
        assert_eq!(check(3., 0., 0.), None);
    }
}
