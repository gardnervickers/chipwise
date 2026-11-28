//! Face selection for 3D finishing. The full part stays in the drop-cutter
//! model, and the native containment check bounds the cutter's XY footprint.
use camlib::{
    planar::{Boundary, Component, ConstructionOptions, PlanarRegion},
    roughing::PreparedRoughingTarget,
    surface::SurfaceMesh,
};
use serde_json::{Value, json};
use std::{collections::HashSet, sync::atomic::AtomicBool};

/// The compact patches where two concave floor fillets meet need a cutter
/// small enough to follow the blend in both horizontal directions.
pub(crate) fn concave_transitions(
    features: &[Value],
    faces: &[Value],
    ranges: &[Value],
    triangles: &[[[f64; 3]; 3]],
) -> Vec<Value> {
    let face = |id: u64| {
        let range = ranges.get(id as usize)?;
        let start = range[0].as_u64()? as usize;
        let count = range[1].as_u64()? as usize;
        triangles
            .get(start..start + count)
            .filter(|group| !group.is_empty())
    };
    let vertices = |tris: &[[[f64; 3]; 3]]| {
        tris.iter()
            .flatten()
            .map(|point| point.map(|n| (n * 1000.).round() as i64))
            .collect::<HashSet<_>>()
    };
    let fillets: Vec<_> = features
        .iter()
        .filter_map(|feature| {
            let record = &feature["record"];
            if feature["family"] != "fillets" || record["side"] != "concave" {
                return None;
            }
            let radius = record["radius"]
                .as_f64()
                .filter(|r| (1. ..=3.).contains(r))?;
            let id = feature["faces"][0].as_u64()?;
            Some((id, radius, vertices(face(id)?)))
        })
        .collect();
    if fillets.len() < 2 {
        return Vec::new();
    }
    faces.iter().filter_map(|description| {
        if description["kind"] != "other" { return None; }
        let id = description["id"].as_u64()?;
        if fillets.iter().any(|(face, _, _)| *face == id) { return None; }
        let tris = face(id)?;
        let points = vertices(tris);
        let adjacent: Vec<_> = fillets.iter().filter(|(_, _, side)| points.intersection(side).take(2).count() == 2).collect();
        if adjacent.len() < 2 { return None; }
        let radius = adjacent.iter().map(|(_, radius, _)| *radius).reduce(f64::min)?;
        let bounds = tris.iter().flatten().fold(([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]), |(lo, hi), p| {
            (std::array::from_fn(|axis| lo[axis].min(p[axis])), std::array::from_fn(|axis| hi[axis].max(p[axis])))
        });
        if (0..3).any(|axis| bounds.1[axis] - bounds.0[axis] > 2. * radius) { return None; }
        let mut targets = vec![id];
        targets.extend(adjacent.iter().map(|(id, _, _)| *id));
        targets.extend(faces.iter().filter_map(|floor| {
            let id = floor["id"].as_u64()?;
            let tris = face(id)?;
            (floor["kind"] == "plane"
                && tris.iter().flatten().all(|p| (p[2] - bounds.0[2]).abs() < 0.005)
                && vertices(tris).intersection(&points).next().is_some()).then_some(id)
        }));
        Some(json!({"face":id,"radius":radius,"floor":bounds.0[2],"triangles":tris,"targets":targets}))
    }).collect()
}

pub(crate) fn selected_surface(template: &Value, faces: &[u64]) -> Result<Value, String> {
    let indices = template["indices"]
        .as_array()
        .ok_or("setup is missing its surface indices")?;
    let ranges = template["face_ranges"]
        .as_array()
        .ok_or("setup is missing its face ranges")?;
    let mut selected = Vec::new();
    let mut unique = faces.to_vec();
    unique.sort_unstable();
    unique.dedup();
    for &face in &unique {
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
    let mut surface: SurfaceMesh = serde_json::from_value(crate::job::surface(&scope)?)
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
    let flat = upward
        .iter()
        .flatten()
        .all(|point| (point[2] - min_z).abs() <= 1e-6);
    let options = ConstructionOptions::default();
    // The shadow union supplies the exact mesh footprint plus a numerical
    // reserve. Keep the STEP-to-mesh error in the containment uncertainty.
    surface.triangles = upward.into();
    let cancel = AtomicBool::new(false);
    let projected = PreparedRoughingTarget::prepare(surface, options.tolerance_mm, &cancel)?
        .shadow(min_z, 0., &mut 0, &cancel)?
        .region;
    let mut geometry = template.clone();
    geometry["faces"] = json!(unique);
    geometry["finish_containment"] = json!(projected);
    geometry["selected_floor_z"] = json!(floor);
    geometry["selected_finish_flat"] = json!(flat);
    Ok(geometry)
}

pub(crate) fn cutter_containment(
    region: PlanarRegion,
    radius: f64,
) -> Result<PlanarRegion, String> {
    let prepared = region.prepare(ConstructionOptions::default())?;
    if !prepared
        .offset(radius + region.boundary_error_mm + 0.02)?
        .region
        .components
        .is_empty()
    {
        return Ok(region);
    }
    // The selected patch bounds contact, but a ball may need to approach
    // from the neighboring surface. Full-part clearance still applies.
    Ok(prepared
        .offset(-(2. * radius + 2. * region.boundary_error_mm + 0.1))?
        .region)
}

/// Group adjacent form faces in envelopes with room for side contact with the
/// ball. A projected STEP seam can touch itself in XY, so the automatic path
/// uses bounds for each group and leaves drop height to the full part mesh.
pub(crate) fn automatic_boundary(op: &Value, radius: f64) -> Result<Option<PlanarRegion>, String> {
    let Some(faces) = op["target_faces"]
        .as_array()
        .filter(|faces| !faces.is_empty())
    else {
        return Ok(None);
    };
    let positions = op["positions"]
        .as_array()
        .ok_or("missing finish positions")?;
    let indices = op["indices"].as_array().ok_or("missing finish indices")?;
    let margin = 2. * radius + crate::job::num(op, "surface_error_mm")? + 0.02;
    let mut envelopes: Vec<[[f64; 2]; 2]> = Vec::new();
    for face in faces.iter().filter_map(Value::as_u64) {
        let range = &op["face_ranges"][face as usize];
        let Some((start, count)) = range[0].as_u64().zip(range[1].as_u64()) else {
            continue;
        };
        let points = indices
            .get((3 * start) as usize..(3 * (start + count)) as usize)
            .ok_or("invalid finish index range")?;
        if points.is_empty() {
            continue;
        }
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        for vertex in points {
            let offset = 3 * vertex.as_u64().ok_or("invalid finish triangle index")? as usize;
            for axis in 0..2 {
                let n = positions
                    .get(offset + axis)
                    .and_then(Value::as_f64)
                    .ok_or("invalid finish vertex")?;
                lo[axis] = lo[axis].min(n - margin);
                hi[axis] = hi[axis].max(n + margin);
            }
        }
        while let Some(index) = envelopes.iter().position(|[a, b]| {
            (0..2).all(|axis| lo[axis] <= b[axis] + 0.001 && hi[axis] >= a[axis] - 0.001)
        }) {
            let [a, b] = envelopes.remove(index);
            for axis in 0..2 {
                lo[axis] = lo[axis].min(a[axis]);
                hi[axis] = hi[axis].max(b[axis]);
            }
        }
        envelopes.push([lo, hi]);
    }
    Ok(Some(PlanarRegion {
        version: 1,
        units: "mm".into(),
        name: "Sculpted features".into(),
        boundary_error_mm: 0.,
        source: Value::Null,
        components: envelopes
            .into_iter()
            .map(|[[x0, y0], [x1, y1]]| Component {
                outer: Boundary {
                    vertices: vec![[x0, y0, 0.], [x1, y0, 0.], [x1, y1, 0.], [x0, y1, 0.]],
                },
                holes: vec![],
            })
            .collect(),
    }))
}
