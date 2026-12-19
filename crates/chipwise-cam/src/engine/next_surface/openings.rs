//! Bridge closed openings on the requested drive faces. A group describes
//! a surface to continue, never an assumption about material left behind.

use std::collections::BTreeSet;

mod extension;

#[cfg(test)]
mod tests;

use chipwise_geom::{FaceId, Point2, mesh::opening::OpeningRim, plane2d::triangulate_polygon};

use super::{NextPlanError, NextPlanInput, input_error};
use crate::intent::SurfacePatch;
use crate::spec::{params::MACHINE_OVER_OPENINGS, settings::MACHINE_OVER_OPENINGS_DEFAULT};

pub(super) fn resolve(
    input: &NextPlanInput<'_>,
    groups: Vec<(Option<bool>, Vec<FaceId>)>,
) -> Result<Vec<SurfacePatch>, NextPlanError> {
    let error = |message: String| input_error(input.operation, message);
    let enabled = MACHINE_OVER_OPENINGS
        .get(input.operation.overrides())
        .map(|v| {
            v.as_bool()
                .ok_or_else(|| error("Machine over holes and pockets must be on or off.".into()))
        })
        .transpose()?
        .unwrap_or(MACHINE_OVER_OPENINGS_DEFAULT);
    let mut patches = Vec::new();
    for (_, faces) in groups
        .into_iter()
        .filter(|(setting, _)| setting.unwrap_or(enabled))
    {
        let mesh = input.part_mesh().map_err(error)?;
        for rim in mesh.opening_rims(&faces) {
            if input.cancellation().is_cancelled() {
                return Err(error(crate::PLAN_CANCELED.into()));
            }
            let owner = rim.owners[0].0;
            let patch = bridge(rim, input.part, input.job().finish_tolerance_mm(), &|| input.cancellation().is_cancelled()).map_err(|reason| {
                if input.cancellation().is_cancelled() {
                    error(crate::PLAN_CANCELED.into())
                } else {
                    error(format!(
                        "Can't extend the surface over an opening on face {owner}. {reason} Select its surrounding faces or turn off Machine over holes and pockets for this group."
                    ))
                }
            })?;
            patches.push(patch);
        }
    }
    Ok(patches)
}

fn bridge(
    rim: OpeningRim,
    part: &crate::Part,
    tolerance: f64,
    stopped: &dyn Fn() -> bool,
) -> Result<SurfacePatch, String> {
    let normal = rim.normal.get();
    let x = normal.any_orthonormal_vector();
    let y = normal.cross(x);
    let origin = rim.vertices[0];
    let chart: Vec<_> = rim
        .vertices
        .iter()
        .map(|&p| {
            let v = p - origin;
            Point2::new(v.dot(x), v.dot(y))
        })
        .collect();
    let faces: Vec<_> = rim
        .owners
        .iter()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if !rim.planar {
        return extension::extend(part, rim, faces, chart, tolerance, stopped);
    }
    let triangles = triangulate_polygon(&chart).map_err(|e| e.to_string())?;
    let face_of = triangles
        .iter()
        .map(|t| {
            if faces.len() == 1 {
                return faces[0];
            }
            let [a, b, c] = t.map(|i| chart[i as usize]);
            nearest(&chart, &rim.owners, (a + b + c) / 3.)
        })
        .collect();
    Ok(SurfacePatch {
        faces,
        vertices: rim.vertices,
        triangles,
        face_of,
    })
}

fn nearest(points: &[Point2], owners: &[FaceId], p: Point2) -> FaceId {
    let mut best = (f64::INFINITY, owners[0]);
    for (i, &a) in points.iter().enumerate() {
        let edge = points[(i + 1) % points.len()] - a;
        let foot = a + edge * ((p - a).dot(edge) / edge.length_squared()).clamp(0., 1.);
        let d = foot.distance_squared(p);
        if d < best.0 {
            best = (d, owners[i]);
        }
    }
    best.1
}
