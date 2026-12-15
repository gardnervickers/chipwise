//! A complete inside wall can certify the air inside its finite opening.
//! Keep this separate from proving that a guide follows a cylinder. An
//! island or a selected arc can satisfy the latter without the former.

use chipwise_geom::{
    Chart, Part, Point3, PointIn, RemovalCylinder, Rigid, TriMesh, Unit3, VecIn,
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
            let axis = Unit3::new(point("direction")?)?;
            let axis = local.apply_vec(VecIn::new(axis.get())).into_inner();
            let origin = local
                .apply_point(PointIn::new(point("origin")?))
                .into_inner();
            let r = face["radius"].as_f64()?;
            let eccentricity = origin.truncate().distance(center);
            if chipwise_trig::hypot(axis.x, axis.y) > 1e-12
                || eccentricity > EPS_MM
                || (r - radius).abs() > EPS_MM
            {
                return None;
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

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_contact::{ClearanceScene, ToolPose, gouge};
    use chipwise_cutter::{Cutter, CutterShape};
    use chipwise_geom::{glam::DQuat, removal::RemovalVolumes};
    use serde_json::json;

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
                    CircularWall::resolve(&guide(r, closed), source, &ids, frame).unwrap()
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
