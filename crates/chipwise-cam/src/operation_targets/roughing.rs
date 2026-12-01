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
        .find(|candidate| candidate["kind"] == "roughing" && candidate.get("refusal").is_none())
        .ok_or("no qualified setup surface is available for roughing")?;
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
    let triangles = selected_triangles(template, &floors)?;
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
    let mut geometry = template.clone();
    geometry.as_object_mut().unwrap().remove("target_features");
    geometry["selected_floor_z"] = json!(floor);
    geometry["roughing_region"] = json!(region);
    geometry["target_faces"] = json!(floors);
    geometry["features"] = json!(targets.features);
    Ok(geometry)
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
