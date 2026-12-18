//! A complete inside wall can certify the air inside its finite opening.
//! Keep this separate from proving that a guide follows a cylinder. An
//! island or a selected arc can satisfy the latter without the former.

use chipwise_geom::{
    Chart, Part, Point3, PointIn, RemovalCylinder, Rigid, TriMesh, Unit3, Vec3, VecIn,
    plane2d::{Contour2, Seg2},
};
use serde_json::Value;

const EPS_MM: f64 = 1e-8;

/// A nominal guide in the cutting frame, checked against each source face.
pub(super) struct CircularWall<'a> {
    ids: &'a [usize],
    center: chipwise_geom::Point2,
    radius: f64,
    frame: Rigid<Chart, Part>,
    closed: bool,
}

impl<'a> CircularWall<'a> {
    pub(super) fn resolve(
        guide: &Contour2,
        faces: &Value,
        ids: &'a [usize],
        frame: Rigid<Chart, Part>,
        source: Option<(&crate::PartModel, [f64; 2])>,
    ) -> Option<Self> {
        // Only numerical roundoff is admissible here, independent of job tolerance.
        let &Seg2::Arc {
            center, from, ccw, ..
        } = guide.segments().first()?
        else {
            return None;
        };
        let radius = from.distance(center);
        let mut turn = 0.;
        for &seg in guide.segments() {
            let Seg2::Arc {
                center: c,
                from,
                to,
                ccw: sense,
            } = seg
            else {
                return None;
            };
            if sense != ccw
                || c.distance(center) > EPS_MM
                || (from.distance(center) - radius).abs() > EPS_MM
                || (to.distance(center) - radius).abs() > EPS_MM
            {
                return None;
            }
            turn += seg.sweep().abs();
        }
        let remaining = std::f64::consts::TAU - turn;
        if ids.is_empty()
            || (guide.is_closed() && remaining.abs() > 1e-9)
            || (!guide.is_closed() && remaining <= 0.)
        {
            return None;
        }
        let local = frame.inverse();
        for &id in ids {
            let face = &faces[id];
            if face["id"].as_u64() != Some(id as u64) || face["kind"] != "cylinder" {
                return None;
            }
            let point = |key: &str| {
                serde_json::from_value::<[f64; 3]>(face[key].clone())
                    .ok()
                    .map(Point3::from_array)
            };
            let direction = Unit3::new(point("direction")?)?;
            let reference = point("origin")?;
            let axis = local.apply_vec(VecIn::new(direction.get())).into_inner();
            let origin = local.apply_point(PointIn::new(reference)).into_inner();
            let r = face["radius"].as_f64()?;
            let eccentricity = origin.truncate().distance(center);
            if chipwise_trig::hypot(axis.x, axis.y) > 1e-12
                || eccentricity > EPS_MM
                || (r - radius).abs() > EPS_MM
            {
                // An indexed frame can expose the rounding of the same
                // cylinder in the analysis JSON. Retry against its precise
                // source, with the same geometric tolerance over the band.
                let (model, ends) = source?;
                let (base, normal, nominal) = model.source_cylinder(id, face)?;
                if !matches_band(
                    local.apply_point(PointIn::new(base)).into_inner() - center.extend(0.),
                    local.apply_vec(VecIn::new(normal.get())).into_inner(),
                    nominal,
                    radius,
                    ends,
                ) {
                    return None;
                }
            }
        }
        Some(Self {
            ids,
            center,
            radius,
            frame,
            closed: guide.is_closed(),
        })
    }

    /// A picked arc may be exact without proving that the whole disk is air.
    pub(super) fn opening(
        &self,
        part: &crate::Part,
        mesh: &TriMesh,
        top: f64,
        bottom: f64,
    ) -> Option<RemovalCylinder> {
        if !self.closed {
            return None;
        }
        let model = part.model.as_ref()?;
        let feature = part.analysis["features"].as_array()?.iter().find_map(|f| {
            let key = f["id"].as_str()?;
            (f["family"] == "holes"
                && f["record"]["interrupted"] != true
                && self
                    .ids
                    .iter()
                    .all(|&id| model.hole_wall(key, id).is_some()))
            .then_some(key)
        })?;
        let mouth = self
            .frame
            .apply_point(PointIn::new(self.center.extend(top)))
            .into_inner();
        let axis = Unit3::new(self.frame.apply_vec(VecIn::new(Point3::Z)).into_inner())?;
        let requested = RemovalCylinder::new(mouth, axis, top - bottom, self.radius)?;
        model.checked_opening(mesh, feature, self.ids, requested)
    }
}

// At a fixed chart height a tilted cylinder cuts an ellipse. Its centre
// moves linearly, so the greatest displacement is at one end. Include
// the major-axis growth even when the band is very short.
fn matches_band(origin: Point3, axis: Vec3, radius: f64, guide: f64, ends: [f64; 2]) -> bool {
    if axis.z == 0. || !(radius > 0. && ends[0] < ends[1]) {
        return false;
    }
    let slope = axis.truncate() / axis.z;
    let growth = radius * slope.length_squared() / (chipwise_trig::hypot(1., slope.length()) + 1.);
    ends.into_iter().all(|z| {
        let offset = origin.truncate() + slope * (z - origin.z);
        offset.length() + growth + (radius - guide).abs() <= EPS_MM
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_contact::{ClearanceScene, ToolPose, gouge};
    use chipwise_cutter::{Cutter, CutterShape};
    use chipwise_geom::{glam::DQuat, removal::RemovalVolumes};
    use serde_json::json;

    #[test]
    fn a_rounded_face_needs_the_same_placed_source_and_an_aligned_guide() {
        let part = crate::analyse_step(include_bytes!(
            "../../../../cam/fixtures/coupons/angled-hole.step"
        ))
        .unwrap();
        let model = part.model.as_ref().unwrap();
        let faces = &part.analysis["faces"];
        let id = model.faces().find(|f| f.kind == "cylinder").unwrap().id;
        // Nominal 5 mm hole at 30 degrees. The STEP axis points down the
        // hole, opposite to chart Z. Its origin is rounded in the face list.
        let origin = Point3::new(0., -12., 11.42264973081);
        let rotation = DQuat::from_rotation_x(30f64.to_radians());
        let guide = Contour2::from_bulges(&[[2.5, 0., 1.], [-2.5, 0., 1.]], true, 1e-8).unwrap();
        let ids = [id];
        let resolve = |faces: &Value, origin, rotation, proof| {
            let frame = Rigid::from_rotation_translation(rotation, origin).unwrap();
            CircularWall::resolve(&guide, faces, &ids, frame, proof).is_some()
        };
        let source = Some((model, [-6., 0.]));
        assert!(!resolve(faces, origin, rotation, None));
        assert!(resolve(faces, origin, rotation, source));
        assert!(!resolve(faces, origin + Point3::X * 1e-6, rotation, source));
        assert!(!resolve(
            faces,
            origin,
            rotation * DQuat::from_rotation_y(1e-7),
            source
        ));
        let mut stale = faces.clone();
        stale[id]["radius"] = json!(2.501);
        assert!(!resolve(&stale, origin, rotation, source));
    }

    #[test]
    fn cylinder_error_is_bounded_on_the_whole_band_including_ellipse_growth() {
        let aligned = |axis: Vec3, height| {
            matches_band(Point3::ZERO, axis.normalize(), 10., 10., [0., height])
        };
        for sign in [1., -1.] {
            let axis = Vec3::new(1e-10, 0., sign);
            assert!(aligned(axis, 2.));
            assert!(!aligned(axis, 200.));
            assert!(!aligned(Vec3::new(1e-4, 0., sign), 1e-6));
        }
        assert!(!aligned(Vec3::X, 1.));
    }

    #[test]
    fn checked_openings_stop_at_the_shoulder_and_reject_larger_or_partial_picks() {
        for (step, radius, depth) in [
            (
                include_bytes!("../../../../cam/fixtures/coupons/holes.step").as_slice(),
                4.5,
                3.,
            ),
            (
                include_bytes!("../../../../cam/fixtures/coupons/bores.step").as_slice(),
                7.,
                4.,
            ),
        ] {
            let part = crate::analyse_step(step).unwrap();
            let model = part.model.as_ref().unwrap();
            let mesh = model.prepared_mesh(false).unwrap();
            let face = model
                .faces()
                .find(|f| {
                    f.kind == "cylinder" && f.radius.is_some_and(|r| (r - radius).abs() < EPS_MM)
                })
                .unwrap();
            let ids = [face.id];
            let origin = Point3::from_array(face.origin.unwrap());
            let center = origin.truncate();
            let mouth = center.extend(part.bbox.max[2]);
            for shift in [Point3::ZERO, Point3::new(-17., 3., 34.)] {
                let frame =
                    Rigid::from_rotation_translation(DQuat::from_rotation_z(0.71), shift).unwrap();
                let local = frame
                    .inverse()
                    .apply_point(PointIn::new(mouth))
                    .into_inner();
                let guide = |r, closed| {
                    Contour2::from_bulges(
                        &[
                            [local.x + r, local.y, 1.],
                            [local.x - r, local.y, if closed { 1. } else { 0. }],
                        ],
                        closed,
                        1e-8,
                    )
                    .unwrap()
                };
                let wall = |r, closed, source: &Value| {
                    CircularWall::resolve(&guide(r, closed), source, &ids, frame, None).unwrap()
                };
                let faces = &part.analysis["faces"];
                let ring = wall(radius, true, faces);
                let bore = ring
                    .opening(&part, &mesh, local.z + 10., local.z - 10.)
                    .unwrap();
                assert!(bore.mouth().distance(mouth) < EPS_MM);
                assert!((bore.depth_mm() - depth).abs() < EPS_MM);
                assert!((bore.radius_mm() - radius).abs() < EPS_MM);
                assert_eq!(bore.point_mm(), 0.);
                let limited = ring.opening(&part, &mesh, local.z, local.z - 1.25).unwrap();
                assert!((limited.depth_mm() - 1.25).abs() < EPS_MM);
                assert!(
                    wall(radius, false, faces)
                        .opening(&part, &mesh, local.z, local.z - 10.)
                        .is_none()
                );
                let mut stale = faces.clone();
                stale[face.id]["radius"] = json!(radius + 0.2);
                assert!(
                    wall(radius + 0.2, true, &stale)
                        .opening(&part, &mesh, local.z, local.z - 10.)
                        .is_none()
                );

                let mut scene = ClearanceScene::new();
                scene.add_part("target", &mesh, 0., 0.).unwrap();
                scene.set_authorized_removal(RemovalVolumes::from_cylinders(vec![bore]));
                let tool = Cutter::new(CutterShape::Flat { diameter: 2. }, 6.).unwrap();
                let cuts = |angle: f64, dr, dz| {
                    let (s, c) = chipwise_trig::sin_cos(angle);
                    let tip = mouth + Point3::new(c, s, 0.) * (radius - 1. + dr)
                        - Point3::Z * (depth + dz);
                    gouge(
                        &scene,
                        &tool,
                        ToolPose {
                            tip,
                            axis: Unit3::Z,
                        },
                        0.03,
                    )
                    .unwrap()
                    .gouging
                };
                for i in 0..36 {
                    assert!(!cuts(std::f64::consts::TAU * i as f64 / 36., 0., 0.));
                }
                assert!(cuts(0., 0.15, 0.));
                assert!(cuts(0., 0., 0.15));
            }
        }
    }
}
