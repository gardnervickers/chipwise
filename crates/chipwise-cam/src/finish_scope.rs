//! Face selection for 3D finishing. The full part stays in the drop-cutter
//! model, and the native containment check bounds the cutter's XY footprint.
use camlib::{
    planar::{ConstructionOptions, PlanarRegion},
    roughing::PreparedRoughingTarget,
    surface::SurfaceMesh,
};
use serde_json::{Value, json};
use std::sync::atomic::AtomicBool;

pub(crate) fn face_surface(template: &Value, faces: &[u64]) -> Result<Value, String> {
    let indices = template["indices"]
        .as_array()
        .ok_or("setup is missing its surface indices")?;
    let ranges = template["face_ranges"]
        .as_array()
        .ok_or("setup is missing its face ranges")?;
    let mut selected = Vec::new();
    for &face in faces {
        let range = ranges
            .get(usize::try_from(face).map_err(|_| "face ID is outside this part")?)
            .ok_or_else(|| format!("face {face} is outside this part"))?;
        let first = range[0].as_u64().ok_or("invalid surface face range")?;
        let count = range[1].as_u64().ok_or("invalid surface face range")?;
        let index = |triangle: u64| {
            triangle
                .checked_mul(3)
                .and_then(|index| usize::try_from(index).ok())
                .ok_or("surface face range exceeds index limits")
        };
        let start = index(first)?;
        let end = index(
            first
                .checked_add(count)
                .ok_or("invalid surface face range")?,
        )?;
        if start == end {
            return Err(format!("face {face} has no machinable surface"));
        }
        selected.extend_from_slice(
            indices
                .get(start..end)
                .ok_or("surface face range exceeds index limits")?,
        );
    }
    let mut scope = template.clone();
    scope["indices"] = json!(selected);
    crate::job::surface(&scope)
}

fn projected_faces(template: &Value, faces: &[u64]) -> Result<(PlanarRegion, f64), String> {
    let mut surface: SurfaceMesh = serde_json::from_value(face_surface(template, faces)?)
        .map_err(|err| format!("selected surface: {err}"))?;
    // Upward-facing projected triangles identify the 3-axis finishing side.
    // Vertical walls need a contour or a 3D contact pass with neighboring
    // surface area. Their zero-area shadows cannot admit a cutter footprint.
    let upward: Vec<_> = surface
        .triangles
        .iter()
        .copied()
        .filter(|[a, b, c]| (b[0] - a[0]) * (c[1] - a[1]) > (b[1] - a[1]) * (c[0] - a[0]))
        .collect();
    if upward.is_empty() {
        return Err("selected faces have no upward-facing 3D finishing area in this setup".into());
    }
    let min_z = upward
        .iter()
        .flatten()
        .map(|point| point[2])
        .fold(f64::INFINITY, f64::min);
    let floor = min_z - surface.surface_error_mm;
    let options = ConstructionOptions::default();
    // The shadow union supplies the exact mesh footprint plus a numerical
    // reserve. Keep the STEP-to-mesh error in the containment uncertainty.
    surface.triangles = upward.into();
    let cancel = AtomicBool::new(false);
    let projected = PreparedRoughingTarget::prepare(surface, options.tolerance_mm, &cancel)?
        .shadow(min_z, 0., &mut 0, &cancel)?
        .region;
    Ok((projected, floor))
}

pub(crate) fn selected_surface(template: &Value, faces: &[u64]) -> Result<Value, String> {
    let mut unique = faces.to_vec();
    unique.sort_unstable();
    unique.dedup();
    let (projected, floor) = projected_faces(template, &unique)?;
    let mut geometry = template.clone();
    geometry["faces"] = json!(unique);
    geometry["finish_containment"] = json!(projected);
    geometry["selected_floor_z"] = json!(floor);
    Ok(geometry)
}

pub(crate) fn cutter_fits(region: &PlanarRegion, radius: f64) -> Result<(), String> {
    let prepared = region.prepare(ConstructionOptions::default())?;
    if prepared
        .offset(radius + region.boundary_error_mm + 0.02)?
        .region
        .components
        .is_empty()
    {
        return Err("cutter footprint cannot fit inside the selected 3D finishing faces".into());
    }
    Ok(())
}
