//! Setup-local machining region for a selected pocket or its floor.

use std::collections::{BTreeMap, BTreeSet};

use chipwise_geom::{OffsetOptions, Point2, Region2};
use serde_json::{Value, json};

use crate::OperationTargets;

use super::{SurfaceTargets, selected_triangles};

pub(super) fn geometry(
    targets: &OperationTargets,
    templates: &[Value],
    surface: &SurfaceTargets<'_>,
) -> Result<Value, String> {
    if !targets.edges.is_empty() || targets.filter.is_some() {
        return Err("Roughing geometry selection requires pocket features or floor faces.".into());
    }
    let template = templates
        .iter()
        .find(|candidate| candidate["kind"] == "roughing");
    if let Some(refusal) = template.and_then(|template| template["refusal"].as_str()) {
        return Err(refusal.to_owned());
    }
    let mesh = &surface.part.mesh;
    if mesh["missing"]
        .as_array()
        .is_some_and(|faces| !faces.is_empty())
    {
        return Err("Roughing requires a complete part mesh.".into());
    }
    let rotation: [[f64; 3]; 3] = serde_json::from_value(surface.setup["rotation"].clone())
        .map_err(|error| format!("Setup rotation: {error}"))?;
    let horizontal: BTreeMap<u64, [f64; 3]> = surface.part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|face| {
            if face["kind"] != "plane" {
                return None;
            }
            let normal: [f64; 3] = serde_json::from_value(face["direction"].clone()).ok()?;
            let normal_z: f64 = normal.iter().zip(rotation[2]).map(|(n, z)| n * z).sum();
            if normal_z <= 0.999_999 {
                return None;
            }
            Some((
                face["id"].as_u64()?,
                serde_json::from_value(face["centroid"].clone()).ok()?,
            ))
        })
        .collect();
    if let Some(face) = targets
        .faces
        .iter()
        .find(|face| !horizontal.contains_key(face))
    {
        return Err(format!(
            "Face {face} has no upward-facing floor in this setup."
        ));
    }
    let mut floors: BTreeSet<_> = targets.faces.iter().copied().collect();
    let features = surface.part.analysis["features"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    for id in &targets.features {
        let feature = features
            .iter()
            .find(|feature| {
                feature["id"] == *id
                    && matches!(
                        feature["family"].as_str(),
                        Some("pockets" | "open_pockets" | "closed_pockets")
                    )
            })
            .ok_or_else(|| format!("Feature {id} has no recognized pocket geometry."))?;
        let candidates = pocket_floors(
            feature,
            rotation[2],
            &horizontal,
            &surface.part.mesh["face_adjacency"],
        )
        .filter(|faces| !faces.is_empty())
        .ok_or_else(|| format!("Pocket {id} has no upward-facing floor in this setup."))?;
        floors.extend(candidates);
    }
    let floors: Vec<_> = floors.into_iter().collect();
    let transform = crate::plan::setup_transform(surface.setup)?;
    let triangles = selected_triangles(
        &mesh["positions"],
        &mesh["indices"],
        &mesh["faces"],
        &floors,
    )?
    .into_iter()
    .map(|triangle| triangle.map(|point| transform(point).map(crate::plan::r)))
    .collect::<Vec<_>>();
    let floor = triangles
        .iter()
        .flatten()
        .map(|p| p[2])
        .reduce(f64::min)
        .ok_or("The selected roughing floors have no surface.")?;
    let footprint = triangles
        .iter()
        .map(|t| t.map(|[x, y, _]| Point2::new(x, y)))
        .collect::<Vec<_>>();
    let region = Region2::union_triangles(
        &footprint,
        OffsetOptions {
            tolerance_mm: 0.005,
        },
    )
    .map_err(|error| format!("Resolving the roughing footprint: {error}"))?;
    if region.components().is_empty() {
        return Err("The selected roughing floors have no planar area.".into());
    }
    // Explicit picks require a reachable floor, independent of the automatic
    // suggestions for this setup.
    let mut geometry = template.cloned().unwrap_or_else(|| {
        json!({
            "kind":"roughing",
            "top_z":surface.setup["stock"]["max"][2],
            "floor_z":floor,
        })
    });
    geometry.as_object_mut().unwrap().remove("target_features");
    geometry["selected_floor_z"] = json!(floor);
    geometry["roughing_region"] = json!(region);
    geometry["target_faces"] = json!(floors);
    geometry["features"] = json!(targets.features);
    Ok(geometry)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picked_floor_resolves_in_a_side_setup_without_a_roughing_template() {
        let part = crate::analyse_step(include_bytes!(
            "../../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let setup = crate::Setup {
            id: "front".into(),
            side: "front".into(),
            ..crate::Setup::default()
        };
        let coordinates =
            crate::plan::setup_coordinates(part.bbox, &crate::Stock::default(), &setup).unwrap();
        let setup = json!({
            "rotation":coordinates.rotation,
            "origin_model":coordinates.origin_model,
            "stock":coordinates.stock,
        });
        let face = part.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|face| {
                serde_json::from_value::<[f64; 3]>(face["direction"].clone())
                    .is_ok_and(|direction| direction == coordinates.rotation[2])
            })
            .unwrap();
        let id = face["id"].as_u64().unwrap();
        let targets = OperationTargets {
            faces: vec![id],
            ..OperationTargets::default()
        };
        let resolved = geometry(&targets, &[], &SurfaceTargets::new(&part, &setup)).unwrap();
        assert_eq!(resolved["target_faces"], json!([id]));
        let transform = crate::plan::setup_transform(&setup).unwrap();
        let centre: [f64; 3] = serde_json::from_value(face["centroid"].clone()).unwrap();
        let [x, y, z] = transform(centre);
        assert_eq!(resolved["selected_floor_z"], json!(crate::plan::r(z)));
        let region: Region2 = serde_json::from_value(resolved["roughing_region"].clone()).unwrap();
        assert!(region.signed_clearance(Point2::new(x, y)) > 0.);
    }
}

fn pocket_floors(
    feature: &Value,
    setup_axis: [f64; 3],
    horizontal: &BTreeMap<u64, [f64; 3]>,
    adjacency: &Value,
) -> Option<BTreeSet<u64>> {
    let record = &feature["record"];
    let axis = |key: &str| ["x", "y", "z"].iter().position(|axis| record[key] == *axis);
    let (width, length) = (axis("width_axis")?, axis("long_axis")?);
    if width == length {
        return None;
    }
    let depth = 3 - width - length;
    let sign = record["open_sign"].as_f64()?;
    if sign == 0.0 || setup_axis[depth] != sign {
        return None;
    }
    let floor = record[if sign > 0.0 { "d_lo" } else { "d_hi" }].as_f64()?;
    let members = feature["faces"]
        .as_array()?
        .iter()
        .filter_map(Value::as_u64);
    // A recognized pocket may identify only its walls. Follow their STEP
    // topology to a floor at the specified depth, in the same tool direction.
    Some(
        members
            .clone()
            .chain(members.flat_map(|id| {
                adjacency[id as usize]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|neighbor| {
                        neighbor["face"]
                            .as_str()?
                            .strip_prefix("face-")?
                            .parse()
                            .ok()
                    })
            }))
            .filter(|id| {
                horizontal
                    .get(id)
                    .is_some_and(|p| (p[depth] - floor).abs() <= 0.025)
            })
            .collect(),
    )
}
