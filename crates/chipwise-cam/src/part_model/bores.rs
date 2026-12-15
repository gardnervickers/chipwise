//! A cylindrical inside wall can surround an island. Qualify it before any
//! CAM consumer treats the entire disk as a hole, including removal permits.

use std::collections::HashSet;

use chipwise_geom::{Aabb3, Point3, Vec3};
use serde_json::Value;
use specify_core::features::Face;

use super::PartMesh;
use crate::projection::{WALL_EPS as EPS, bore_intrudes};

impl super::PartModel {
    /// The checked import, including its empty-stage test, owns membership
    /// and dimensions. A picked guide or job-supplied record cannot grant it.
    pub(crate) fn hole_wall(&self, feature: &str, id: usize) -> Option<&Face> {
        let recognized =
            &self.recognition.features[*self.recognition.feature_slots.get(feature)?];
        let face = self.recognition.faces.get(id)?;
        (recognized.family == "holes"
            && self
                .feature_faces(feature)?
                .contains(&u32::try_from(id).ok()?)
            && self.machinable_face(id)
            && face.kind == "cylinder")
            .then_some(face)
    }
}

pub(super) fn qualify(
    analysis: &mut Value,
    mesh: &PartMesh,
    faces: &[Face],
    deflection: f64,
) -> Result<(), String> {
    let features = analysis["features"]
        .as_array_mut()
        .ok_or("Missing STEP features")?;
    let mut bounds = None;
    let mut rejected = HashSet::new();
    for hole in features.iter().filter(|f| f["family"] == "holes") {
        let bounds = bounds.get_or_insert_with(|| {
            mesh.ranges
                .iter()
                .map(|range| {
                    Aabb3::from_points(
                        mesh.triangles[range.clone()]
                            .iter()
                            .flatten()
                            .map(|&i| mesh.vertices[i as usize]),
                    )
                })
                .collect::<Vec<_>>()
        });
        let members: Vec<_> = hole["faces"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|member| {
                member
                    .as_u64()
                    .and_then(|i| faces.get(i as usize))
                    .ok_or("Invalid STEP hole face")
            })
            .collect::<Result<_, _>>()?;
        for wall in &members {
            if wall.kind == "cylinder" && !empty_stage(wall, &members, mesh, bounds, deflection) {
                rejected.insert(
                    hole["id"]
                        .as_str()
                        .ok_or("Missing STEP hole ID")?
                        .to_owned(),
                );
                break;
            }
        }
    }
    if !rejected.is_empty() {
        let removed = |id: &Value| id.as_str().is_some_and(|s| rejected.contains(s));
        features.retain(|f| {
            !removed(&f["id"])
                && !(f["family"] == "hole_patterns"
                    && f["members"]
                        .as_array()
                        .is_some_and(|members| members.iter().any(removed)))
        });
        if let Some(threads) = analysis["recognized_threads"].as_object_mut() {
            threads.retain(|id, _| !rejected.contains(id));
        }
    }
    Ok(())
}

// Use the trimmed wall for both axial limits. The recognition record
// rounds step depths, and interrupted bores can have several walls.
fn empty_stage(
    wall: &Face,
    members: &[&Face],
    mesh: &PartMesh,
    bounds: &[Aabb3],
    deflection: f64,
) -> bool {
    let (Some(origin), Some(axis), Some(radius)) = (
        wall.origin.map(Point3::from_array),
        wall.direction
            .and_then(|d| Vec3::from_array(d).try_normalize()),
        wall.radius,
    ) else {
        return false;
    };
    let along = |p: Point3| axis.dot(p - origin);
    let (lo, hi) = mesh.triangles[mesh.ranges[wall.id].clone()]
        .iter()
        .flatten()
        .map(|&i| along(mesh.vertices[i as usize]))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), z| {
            (lo.min(z), hi.max(z))
        });
    if !(hi - lo > 2. * EPS && radius > EPS) {
        return false;
    }
    let extent = Aabb3::from_points([origin + axis * lo, origin + axis * hi]).expanded(radius);
    let x = axis.any_orthonormal_vector();
    let y = axis.cross(x);
    let local = |i: u32| {
        let v = mesh.vertices[i as usize] - origin;
        Vec3::new(x.dot(v), y.dot(v), axis.dot(v))
    };
    // A trim curve shared with a chamfer can be slightly off its analytic
    // cylinder. Include every patch of the same wall. The stitched mesh
    // repeats identical coordinates across faces, even at split seams.
    let key = |i: u32| mesh.vertices[i as usize].to_array().map(f64::to_bits);
    let wall_points: HashSet<_> = members
        .iter()
        .filter(|f| {
            f.kind == "cylinder"
                && f.radius.is_some_and(|r| (r - radius).abs() <= EPS)
                && f.direction
                    .is_some_and(|d| Vec3::from_array(d).cross(axis).length() <= EPS)
                && f.origin
                    .is_some_and(|o| (Vec3::from_array(o) - origin).cross(axis).length() <= EPS)
        })
        .flat_map(|f| mesh.triangles[mesh.ranges[f.id].clone()].iter().flatten())
        .map(|&i| key(i))
        .collect();
    !bounds.iter().enumerate().any(|(id, aabb)| {
        id != wall.id
            && extent.intersects(aabb)
            && mesh.triangles[mesh.ranges[id].clone()].iter().any(|t| {
                bore_intrudes(t.map(local), lo + EPS, hi - EPS, radius, deflection, |k| {
                    wall_points.contains(&key(t[k]))
                })
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Operation, OperationTargets, Part, analyse_step,
        operation_targets::{SurfaceTargets, geometry},
        plan,
        spec::OpKind,
    };
    use serde_json::json;

    #[test]
    fn crossing_faces_are_clipped_to_the_open_stage_before_projection() {
        let crosses = |triangle: [[f64; 3]; 3]| {
            bore_intrudes(triangle.map(Vec3::from_array), 0., 4., 2., 0.04, |_| false)
        };
        // A web spans the cylinder, with no vertex inside its radius.
        assert!(crosses([[-5., 1., -1.], [5., 1., 5.], [5., 1., -1.]]));
        // The same projection passes under the floor.
        assert!(!crosses([[-5., 1., -1.], [5., 1., 0.1], [5., 1., -1.]]));
        assert!(!crosses([[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]]));
        // Breakout along a tessellated rim. A real lip inside the wall is
        // still detected even when smaller than the nominal mesh deviation.
        assert!(!crosses([[2., 0., 1.], [1.96, 0.4, 1.], [3., 1., 2.]]));
        assert!(crosses([[2., 0., 1.], [1.99, 0., 1.], [3., 1., 2.]]));
    }

    #[test]
    fn tilted_and_curved_breakouts_keep_their_bores() {
        for (step, diameter) in [
            (
                include_bytes!("../../../../cam/fixtures/coupons/angled-hole.step").as_slice(),
                5.,
            ),
            (
                include_bytes!("../../../../cam/fixtures/coupons/bar-cross-bore.step"),
                4.,
            ),
            (
                include_bytes!("../../../../cam/samples/bearing-block.step"),
                22.,
            ),
        ] {
            let part = analyse_step(step).unwrap();
            let holes: Vec<_> = part.analysis["features"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|f| f["family"] == "holes")
                .collect();
            assert_eq!(holes.len(), 1);
            assert_eq!(holes[0]["record"]["diameter"], diameter);
        }
    }

    #[test]
    fn a_raised_floor_invalidates_the_feature_and_wall_but_keeps_the_other_seat() {
        const STEP: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/bores.step");
        let mut part = analyse_step(STEP).unwrap();
        let setup = json!({
            "id": "top",
            "rotation": [[1,0,0],[0,1,0],[0,0,1]],
            "origin_model": [0,0,0],
            "stock": part.bbox,
        });
        let resolve = |part: &Part, targets: OperationTargets| {
            let op = Operation {
                targets: Some(targets),
                ..Operation::new(OpKind::Holes)
            };
            let templates = plan::holes_along_axis(part, &setup).unwrap();
            geometry(&op, &templates, &SurfaceTargets::new(part, &setup))
        };
        let feature = part.analysis["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["family"] == "holes" && f["record"]["diameter"] == 16.)
            .unwrap();
        let id = feature["id"].as_str().unwrap().to_owned();
        let wall = feature["faces"][0].as_u64().unwrap();
        let by_id = OperationTargets {
            features: vec![id.clone()],
            ..Default::default()
        };
        let by_face = OperationTargets {
            faces: vec![wall],
            ..Default::default()
        };
        let original = resolve(&part, by_id.clone()).unwrap();
        assert!(!original["resolved_chains"].as_array().unwrap().is_empty());
        assert_eq!(resolve(&part, by_face.clone()).unwrap()["diameter"], 16.);
        let mut mixed = by_id.clone();
        let other = part.analysis["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["record"]["cbore"].is_object())
            .unwrap();
        mixed.features.push(other["id"].as_str().unwrap().into());
        assert_eq!(
            resolve(&part, mixed.clone()).unwrap()["regions"]
                .as_array()
                .unwrap()
                .len(),
            2
        );

        // Challenge cached recognition with a raised triangular pyramid on
        // the flat floor. Split one triangle into three so the mesh remains
        // closed and the original wall, rim and feature record stay intact.
        let mesh = &mut part.mesh;
        let floor = part.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .position(|face| {
                face["kind"] == "plane" && face["centroid"][2] == 6. && face["direction"][2] == 1.
            })
            .unwrap();
        let start = mesh["faces"][floor][0].as_u64().unwrap() as usize;
        let at = start * 3;
        let indices = mesh["indices"].as_array().unwrap();
        let [a, b, c] = std::array::from_fn(|k| indices[at + k].as_u64().unwrap() as usize);
        let positions = mesh["positions"].as_array_mut().unwrap();
        let apex = positions.len() / 3;
        for i in 0..3 {
            let coordinate = [a, b, c]
                .iter()
                .map(|v| positions[3 * v + i].as_f64().unwrap())
                .sum::<f64>()
                / 3.;
            positions.push(json!(if i == 2 { 9. } else { coordinate }));
        }
        mesh["indices"].as_array_mut().unwrap().splice(
            at..at + 3,
            [a, b, apex, b, c, apex, c, a, apex].map(Value::from),
        );
        for (slot, range) in mesh["faces"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
            .skip(floor)
        {
            let field = usize::from(slot == floor);
            range[field] = json!(range[field].as_u64().unwrap() + 2);
        }
        let restored = Part::from_cached_import(
            STEP.to_vec().into(),
            part.sha256,
            part.bbox,
            part.analysis,
            part.mesh,
        )
        .unwrap();
        let model = restored.model.as_ref().unwrap();
        assert!(model.prepared_mesh(false).unwrap().is_closed());
        assert!(model.feature_faces(&id).is_none());
        for pick in [by_id, by_face, mixed] {
            let geometry = resolve(&restored, pick).unwrap();
            assert!(geometry["refusal"].is_string(), "{geometry}");
            assert_eq!(geometry["axialOmissions"][0]["reason"], "missingSeed");
            assert!(
                !geometry["features"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(id))
            );
        }
        let auto = resolve(
            &restored,
            OperationTargets {
                filter: Some(crate::TargetFilter::One("allHoles".into())),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(auto["diameter"], 6.);
        assert_eq!(auto["centers"], json!([[11., 0.]]));
        let templates = plan::holes_along_axis(&restored, &setup).unwrap();
        assert!(
            templates
                .iter()
                .any(|t| t["kind"] == "counterbore" && t["diameter"] == 14.)
        );
    }
}
