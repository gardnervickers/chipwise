//! Authored keep-outs as retained geometry for roughing levels.

use std::collections::BTreeMap;

use chipwise_camcore::pipeline::PlanErrorKind;
use chipwise_geom::{
    Chart, FaceId, FaceInfo, MeshBuildOptions, Part as PartFrame, Point3, PointIn, Rigid,
    SurfaceHint, TriMesh, Unit3, Vec3,
};
use chipwise_ops_prismatic::adaptive::PlanarFloor;
use serde::Deserialize;
use serde_json::Value;

use crate::engine::{NextPlanError, environment::keep_out_meshes};

/// Clearance in mm that roughing keeps between the cutter and an authored
/// keep-out. It is less than the relief the shared pipeline keeps when a
/// fixture clips a finishing pass, so finishing beside the keep-out meets
/// roughed stock.
const CLEARANCE_MM: f64 = 0.1;

/// The part with each authored keep-out that applies to the operation added
/// as a closed box over its bounds. The level kernel offsets retained
/// geometry by the radial allowance, which a keep-out does not need, so the
/// box is sized to leave the cutter at the keep-out clearance instead.
/// `None` when the setup has none, so the common case shares the part mesh.
///
/// A level's retained shadow is the projection of this geometry above the
/// level. A keep-out therefore protects everything beneath it, which is what
/// a block over a datum pad means: the tool cannot pass down through it.
/// Part faces keep their identifiers. Keep-out faces follow them.
pub(super) fn retained_geometry(
    part: &TriMesh,
    setup: &Value,
    operation: &str,
    axis: Unit3,
    radial_allowance: f64,
) -> Result<Option<TriMesh>, String> {
    let keep_outs = keep_out_meshes(setup, operation)?;
    if keep_outs.is_empty() {
        return Ok(None);
    }
    let mut vertices = part.vertices().to_vec();
    let mut triangles = part.triangles().to_vec();
    let mut face_of = part.face_of().to_vec();
    let mut faces = part.faces().to_vec();
    let mut next_face = faces.iter().map(|face| face.id.0 + 1).max().unwrap_or(0);
    for keep_out in &keep_outs {
        let bounds = keep_out.mesh.bounds();
        // Grow or shrink across a principal tool axis only. A box too small
        // to shrink keeps its footprint.
        let along = axis.get().abs();
        let lateral = if along.max_element() > 1.0 - 1e-9 {
            Vec3::ONE - along.round()
        } else {
            // An oblique axis has no box side to spare.
            Vec3::ONE
        };
        let mut grow = lateral * (CLEARANCE_MM - radial_allowance);
        if (bounds.max - bounds.min + 2.0 * grow).min_element() <= 0.0 {
            grow = Vec3::ZERO;
        }
        let (min, max) = (bounds.min - grow, bounds.max + grow);
        let base = u32::try_from(vertices.len()).map_err(|_| "Too many retained vertices")?;
        vertices.extend((0..8).map(|corner| {
            Point3::new(
                if corner & 1 == 0 { min.x } else { max.x },
                if corner & 2 == 0 { min.y } else { max.y },
                if corner & 4 == 0 { min.z } else { max.z },
            )
        }));
        // Outward-facing quads of the box, split along one diagonal.
        const QUADS: [[u32; 4]; 6] = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [1, 3, 7, 5],
            [3, 2, 6, 7],
            [2, 0, 4, 6],
        ];
        let id = FaceId(next_face);
        next_face += 1;
        faces.push(FaceInfo {
            id,
            hint: SurfaceHint::Freeform,
        });
        for [a, b, c, d] in QUADS {
            triangles.push([base + a, base + b, base + c]);
            triangles.push([base + a, base + c, base + d]);
            face_of.extend([id; 2]);
        }
    }
    TriMesh::new(
        vertices,
        triangles,
        face_of,
        faces,
        MeshBuildOptions::default(),
    )
    .map(Some)
    .map_err(|error| format!("Adding keep-outs to the roughing geometry: {error}"))
}

/// The part's highest upward-facing horizontal faces as a roughing floor,
/// in the chart given by `to_chart`. A face counts only when every one of its
/// triangles lies on the top plane.
pub(super) fn top_floor(part: &TriMesh, to_chart: Rigid<PartFrame, Chart>) -> Option<PlanarFloor> {
    const FLAT: f64 = 1e-6;
    let local: Vec<_> = part
        .vertices()
        .iter()
        .map(|&point| to_chart.apply_point(PointIn::new(point)).into_inner())
        .collect();
    let top = local
        .iter()
        .map(|point| point.z)
        .fold(f64::NEG_INFINITY, f64::max);
    if !top.is_finite() {
        return None;
    }
    let mut on_top = BTreeMap::<FaceId, bool>::new();
    for (triangle, &face) in part.triangles().iter().zip(part.face_of()) {
        let [a, b, c] = triangle.map(|index| local[index as usize]);
        let flat = [a, b, c].iter().all(|point| (point.z - top).abs() <= FLAT)
            && (b - a).cross(c - a).z > 0.0;
        *on_top.entry(face).or_insert(true) &= flat;
    }
    let faces: Vec<_> = on_top
        .into_iter()
        .filter_map(|(face, flat)| flat.then_some(face))
        .collect();
    (!faces.is_empty()).then_some(PlanarFloor { z: top, faces })
}

/// Material that keep-outs shadow is not "no material remaining". When
/// roughing finds nothing to cut and an authored keep-out overlaps the stock
/// footprint, refuse and name the keep-outs instead.
pub(super) fn blocked(
    error: NextPlanError,
    setup: &Value,
    operation_setup: &Value,
    operation: &str,
) -> NextPlanError {
    let NextPlanError::Pipeline { source, .. } = &error else {
        return error;
    };
    if !matches!(
        source.kind,
        PlanErrorKind::NoMaterialRemaining | PlanErrorKind::RegionEmpty
    ) {
        return error;
    }
    let (Ok(keep_outs), Ok(stock)) = (
        keep_out_meshes(setup, operation),
        crate::Bounds::deserialize(&operation_setup["stock"]),
    ) else {
        return error;
    };
    let names: Vec<_> = keep_outs
        .iter()
        .filter(|keep_out| {
            let bounds = keep_out.mesh.bounds();
            (0..2).all(|i| bounds.min[i] < stock.max[i] && bounds.max[i] > stock.min[i])
        })
        .map(|keep_out| keep_out.name.as_str())
        .collect();
    if names.is_empty() {
        return error;
    }
    NextPlanError::Input {
        operation: operation.into(),
        message: format!(
            "Keep-outs {} cover the material this operation would remove.",
            names.join(", ")
        ),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn cube() -> TriMesh {
        crate::engine::environment::part_mesh(
            &crate::analyse_step(include_bytes!(
                "../../../../../cam/fixtures/step-units/cube-mm.step"
            ))
            .unwrap(),
        )
        .unwrap()
    }

    fn setup(fixtures: Value) -> Value {
        json!({"origin_model":[0.,0.,0.],"rotation":[[1,0,0],[0,1,0],[0,0,1]],"fixtures":fixtures})
    }

    #[test]
    fn authored_keep_outs_join_the_part_and_automatic_workholding_does_not() {
        let part = cube();
        let item = |id: &str, source: &str, scope: Value| {
            json!({"id":id,"kind":"box","source":source,"appliesTo":scope,
                "min":[1.,2.,30.],"max":[5.,8.,40.]})
        };
        let none = setup(json!([item("auto-parallel-0", "auto", json!("all"))]));
        let retained = |setup: &Value, allowance| {
            retained_geometry(&part, setup, "op", Unit3::Z, allowance).unwrap()
        };
        assert!(retained(&none, 0.3).is_none());
        let other = setup(json!([item("pad", "job", json!(["another"]))]));
        assert!(retained(&other, 0.3).is_none());

        let guarded = setup(json!([item("pad", "job", json!("all"))]));
        let mesh = retained(&guarded, 0.3).unwrap();
        assert!(mesh.is_closed());
        assert_eq!(&mesh.faces()[..part.faces().len()], part.faces());
        assert_eq!(&mesh.face_of()[..part.face_of().len()], part.face_of());
        assert_eq!(mesh.triangles().len(), part.triangles().len() + 12);
        let bounds = mesh.bounds();
        assert_eq!(bounds.max.z, 40.0);
        // The box faces outward: its volume adds to the part's.
        let volume = |mesh: &TriMesh| -> f64 {
            mesh.triangles()
                .iter()
                .map(|t| {
                    let [a, b, c] = t.map(|i| mesh.vertices()[i as usize]);
                    a.dot(b.cross(c)) / 6.0
                })
                .sum()
        };
        let added = volume(&mesh) - volume(&part);
        // The kernel adds the 0.3 mm allowance back, leaving the clearance.
        let side = 2.0 * (CLEARANCE_MM - 0.3);
        let expected = (4.0 + side) * (6.0 + side) * 10.0;
        assert!((added - expected).abs() < 1e-6, "{added} {expected}");
        let wide = retained(&guarded, 0.0).unwrap();
        let side = 2.0 * CLEARANCE_MM;
        let expected = (4.0 + side) * (6.0 + side) * 10.0;
        assert!((volume(&wide) - volume(&part) - expected).abs() < 1e-6);
    }

    #[test]
    fn the_top_floor_is_the_highest_upward_face() {
        let part = cube();
        let top = part.bounds().max.z;
        let to_chart =
            Rigid::from_rotation_translation(chipwise_geom::glam::DQuat::IDENTITY, Vec3::ZERO)
                .unwrap();
        let floor = top_floor(&part, to_chart).unwrap();
        assert_eq!(floor.z, top);
        let [face] = floor.faces.as_slice() else {
            panic!("one top face, got {:?}", floor.faces);
        };
        for (triangle, _) in part
            .triangles()
            .iter()
            .zip(part.face_of())
            .filter(|(_, id)| *id == face)
        {
            assert!(
                triangle
                    .iter()
                    .all(|&index| part.vertices()[index as usize].z == top)
            );
        }
    }
}
