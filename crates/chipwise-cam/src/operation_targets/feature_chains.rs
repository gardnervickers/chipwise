//! Resolve modeling shortcuts against the same STEP edges as manual picks.
use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{SurfaceTargets, geometry_without_chains, roughing, select, target_strategy};
use crate::{
    GeometryChain, Operation, OperationTargets, plan,
    spec::{OpKind, targets as kinds},
};

/// Return the actual trimming wires of the selected machining levels, including islands.
/// An open-sided pocket still has a trimmed floor at its mouth. No closing edge is invented.
pub(super) fn area_chains(
    targets: &OperationTargets,
    surface: &SurfaceTargets<'_>,
) -> Result<Vec<GeometryChain>, String> {
    let faces =
        area_faces(targets, surface, false)?.ok_or("No planar machining face was selected.")?;
    face_wires(surface, &faces)
}

pub(super) fn face_wires(
    surface: &SurfaceTargets<'_>,
    faces: &[u64],
) -> Result<Vec<GeometryChain>, String> {
    let mut chains = Vec::new();
    for &id in faces {
        chains.extend(surface.part.face_chains(id as usize)?);
    }
    Ok(chains)
}

/// Facing at a picked face's level. Rows cover the face and run out over the
/// stock around it; the planner stands them off any part material above.
pub(super) fn facing_geometry(
    operation: &Operation,
    templates: &[Value],
    surface: &SurfaceTargets<'_>,
) -> Result<Value, String> {
    let part = surface.part;
    let faces = &operation
        .targets
        .as_ref()
        .ok_or("Missing facing targets.")?
        .faces;
    let transform = plan::setup_transform(surface.setup)?;
    let mut levels = faces.iter().map(|&id| {
        serde_json::from_value::<[f64; 3]>(part.analysis["faces"][id as usize]["centroid"].clone())
            .map(|centroid| transform(centroid)[2])
            .map_err(|_| "A picked face has no centroid.".to_owned())
    });
    let level = levels
        .next()
        .ok_or("No planar machining face was selected.")??;
    for other in levels {
        if (other? - level).abs() > 1e-3 {
            return Err("Pick facing faces at one level.".into());
        }
    }
    let mut geometry = match geometry_without_chains(operation, templates, surface) {
        Ok(geometry) => geometry,
        // A lower face has no facing template of its own.
        Err(_) => {
            let mut template = templates
                .iter()
                .find(|t| t["kind"] == kinds::FACING && t.get("refusal").is_none())
                .cloned()
                .ok_or(if surface.setup["rotary_line"].is_object() {
                    "No facing pass is available at this index. Use Flat finish on the picked flat."
                } else {
                    "No qualified facing is available in this setup."
                })?;
            let fields = template.as_object_mut().ok_or("Invalid facing template.")?;
            fields.insert("floor_z".into(), json!(level));
            template
        }
    };
    let triangles = super::selected_triangles(
        &part.mesh["positions"],
        &part.mesh["indices"],
        &part.mesh["faces"],
        faces,
    )?;
    let step = triangles.len().div_ceil(64).max(1);
    let seeds: Vec<_> = triangles
        .iter()
        .step_by(step)
        .map(|[a, b, c]| [0, 1, 2].map(|i| (a[i] + b[i] + c[i]) / 3.0))
        .collect();
    geometry["target_faces"] = json!(faces);
    geometry["stand_off_points"] = json!(seeds);
    Ok(geometry)
}

/// Preserve genuinely 3D finishing selections as surface contact targets.
/// A known planar area still has to supply its complete floor topology.
pub(super) fn area_faces(
    targets: &OperationTargets,
    surface: &SurfaceTargets<'_>,
    surface_pick: bool,
) -> Result<Option<Vec<u64>>, String> {
    let part = surface.part;
    let transform = plan::setup_transform(surface.setup)?;
    let rotation: [[f64; 3]; 3] = serde_json::from_value(surface.setup["rotation"].clone())
        .map_err(|error| format!("Invalid setup rotation: {error}"))?;
    let setup_axis = rotation[2];
    let horizontal: BTreeMap<u64, [f64; 3]> = part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|face| {
            let normal: [f64; 3] = serde_json::from_value(face["direction"].clone()).ok()?;
            let dot: f64 = normal.into_iter().zip(setup_axis).map(|(a, b)| a * b).sum();
            if face["kind"] != "plane" || dot < 0.999_999 {
                return None;
            }
            Some((
                face["id"].as_u64()?,
                serde_json::from_value(face["centroid"].clone()).ok()?,
            ))
        })
        .collect();
    let mut ids = targets.faces.iter().copied().collect::<BTreeSet<_>>();
    for &id in &ids {
        if part.analysis["faces"]
            .as_array()
            .is_none_or(|faces| faces.get(id as usize).is_none())
        {
            return Err("A picked face is no longer in the model. Re-pick or remove it.".into());
        }
        if surface_pick && !horizontal.contains_key(&id) {
            return Ok(None);
        }
    }
    for id in &targets.features {
        let feature = part.analysis["features"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|f| f["id"] == *id)
            .ok_or_else(|| format!("Unknown machining feature {id}."))?;
        let selected = match feature["family"].as_str() {
            Some("pockets" | "closed_pockets" | "open_pockets" | "slots" | "floored_slots") => {
                roughing::pocket_floors(
                    feature,
                    setup_axis,
                    &horizontal,
                    &part.mesh["face_adjacency"],
                )
            }
            Some("bosses") => {
                let location: [f64; 3] =
                    serde_json::from_value(feature["record"]["location"].clone())
                        .map_err(|_| format!("Boss {id} has no resolved end face."))?;
                let top = transform(location)[2];
                let mut caps = BTreeSet::new();
                for member in feature["faces"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_u64)
                {
                    let neighbours = part.mesh["face_adjacency"][member as usize]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|n| {
                            n[kinds::ADJACENT_FACE_FIELD]
                                .as_str()?
                                .strip_prefix("face-")?
                                .parse::<u64>()
                                .ok()
                        });
                    for face in std::iter::once(member).chain(neighbours) {
                        if horizontal
                            .get(&face)
                            .is_some_and(|p| (transform(*p)[2] - top).abs() <= 0.025)
                        {
                            caps.insert(face);
                        }
                    }
                }
                Some(caps)
            }
            _ if surface_pick => {
                let members = Vec::<u64>::deserialize(&feature["faces"])
                    .map_err(|_| format!("Feature {id} has unresolved member faces."))?;
                if members.iter().any(|f| !horizontal.contains_key(f)) {
                    return Ok(None);
                }
                Some(members.into_iter().collect())
            }
            _ => None,
        }
        .filter(|ids| !ids.is_empty());
        let Some(selected) = selected else {
            if surface_pick {
                // The same pocket/boss can be reached from the side as a 3D
                // contact surface without offering any upward floor in this setup.
                return Ok(None);
            }
            return Err(format!(
                "Feature {id} has no resolved planar machining face in this setup."
            ));
        };
        ids.extend(selected);
    }
    let raised = ids
        .iter()
        .filter(|&&id| !horizontal.contains_key(&id))
        .count();
    match raised {
        0 => Ok(Some(ids.into_iter().collect())),
        1 => Err("The picked face is not an upward planar area in this setup.".into()),
        n => Err(format!(
            "{n} picked faces are not upward planar areas in this setup."
        )),
    }
}

/// Some slot templates name their floor directly. Rounded slots can instead
/// name only the recognized wall feature. Follow its wall adjacency to the
/// qualified floor level, whose physical perimeter can include other walls
/// (for example a bore that intersects a round end of the slot).
pub(super) fn slot_floors(slot: &Value, surface: &SurfaceTargets<'_>) -> Result<Vec<u64>, String> {
    if let Some(owners) = slot
        .get("target_faces")
        .or_else(|| slot["replaces_slot_floor"].get("faces"))
    {
        let ids = Vec::<u64>::deserialize(owners).map_err(|e| e.to_string())?;
        if !ids.is_empty() {
            return Ok(ids);
        }
    }
    if slot["bottom"] != "blind" {
        return Ok(vec![]);
    }
    let level = slot["floor_z"]
        .as_f64()
        .ok_or("Missing slot floor level.")?;
    let transform = plan::setup_transform(surface.setup)?;
    let feature_ids = slot["features"]
        .as_array()
        .ok_or("Missing slot feature identity.")?;
    let mut floors = BTreeSet::new();
    for feature in surface.part.analysis["features"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if !feature_ids.contains(&feature["id"])
            || !matches!(
                feature["family"].as_str(),
                Some("pockets" | "slots" | "closed_pockets" | "open_pockets" | "floored_slots")
            )
        {
            continue;
        }
        let picks = OperationTargets {
            features: vec![
                feature["id"]
                    .as_str()
                    .ok_or("Invalid slot feature ID.")?
                    .to_owned(),
            ],
            ..Default::default()
        };
        if let Some(ids) = area_faces(&picks, surface, true)? {
            for id in ids {
                let at = serde_json::from_value(
                    surface.part.analysis["faces"][id as usize]["centroid"].clone(),
                )
                .map_err(|_| "Missing slot floor centroid.")?;
                if (transform(at)[2] - level).abs() <= 0.025 {
                    floors.insert(id);
                }
            }
        }
    }
    Ok(floors.into_iter().collect())
}

/// Resolve floor-backed slots at the floor. A recognized capsule with no
/// owning floor (including a through cut) supplies its actual level rim.
pub(super) fn slot_chains(
    targets: &OperationTargets,
    surface: &SurfaceTargets<'_>,
    templates: &[Value],
) -> Result<Vec<GeometryChain>, String> {
    // A slot feature and its own floor face name the same outline once.
    let mut faces = targets.faces.clone();
    let mut paths = Vec::new();
    for feature in &targets.features {
        let mut slots = templates.iter().filter(|slot| {
            slot["kind"] == kinds::SLOT
                && slot.get("refusal").is_none()
                && slot["features"]
                    .as_array()
                    .is_some_and(|ids| ids.iter().any(|id| id == feature))
        });
        let slot = slots
            .next()
            .ok_or_else(|| format!("Feature {feature} has no qualified slot in this setup."))?;
        if slots.next().is_some() {
            return Err(format!("Feature {feature} has several possible slots."));
        }
        let floors = slot_floors(slot, surface)?;
        if !floors.is_empty() {
            for floor in floors {
                if !faces.contains(&floor) {
                    faces.push(floor);
                }
            }
            continue;
        }
        let level = |key: &str| {
            slot[key]
                .as_f64()
                .ok_or_else(|| format!("Slot is missing {key}."))
        };
        let rim_z = slot
            .get("rim_z")
            .unwrap_or(&slot["top_z"])
            .as_f64()
            .ok_or("Missing slot rim height.")?;
        let floor_z = level("floor_z")?;
        let rim = if slot["bottom"] == "through" {
            super::guide_chains::capsule_rim(slot, surface, rim_z)
        } else {
            super::guide_chains::capsule_rim(slot, surface, floor_z)
                .or_else(|_| super::guide_chains::capsule_rim(slot, surface, rim_z))
        }?;
        paths.push(rim);
    }
    let mut chains = face_wires(surface, &faces)?;
    chains.extend(paths);
    Ok(chains)
}

/// Compose per-face regions only when the machining faces share one level.
/// A stacked or curved drive-surface selection remains three-dimensional.
pub(super) fn surface_geometry(
    operation: &Operation,
    templates: &[Value],
    surface: &SurfaceTargets<'_>,
    floors: Vec<u64>,
) -> Result<Value, String> {
    use chipwise_geom::{BooleanOp, OffsetOptions, Region2};
    let mut scoped = operation.clone();
    let picks = scoped.targets.as_mut().expect("selected operation");
    picks.faces.extend(&floors);
    picks.faces.sort_unstable();
    picks.faces.dedup();
    let mut geometry = geometry_without_chains(&scoped, templates, surface)?;
    let transform = plan::setup_transform(surface.setup)?;
    let level = |id: u64| -> Result<f64, String> {
        let p =
            serde_json::from_value(surface.part.analysis["faces"][id as usize]["centroid"].clone())
                .map_err(|_| "A picked floor has no resolved level.".to_owned())?;
        Ok(transform(p)[2])
    };
    let z = level(*floors.first().ok_or("No planar face was selected.")?)?;
    let mut touch_only = false;
    for &id in &floors {
        touch_only |= (level(id)? - z).abs() > 0.001;
    }
    if let Some(drive) = geometry["target_faces"].as_array() {
        touch_only |= drive
            .iter()
            .any(|f| f.as_u64().is_none_or(|f| !floors.contains(&f)));
    }
    let mut selected = Vec::new();
    let mut combined = Region2::default();
    for id in floors {
        let wires = surface.part.face_chains(id as usize)?;
        if !touch_only {
            let area = super::area_chains::region(surface, &wires, Default::default())?;
            combined = if combined.components().is_empty() {
                area
            } else {
                combined
                    .boolean(
                        &area,
                        BooleanOp::Union,
                        OffsetOptions { tolerance_mm: 1e-6 },
                    )
                    .map_err(|e| e.to_string())?
                    .region
            };
        }
        selected.extend(wires);
    }
    if !touch_only {
        geometry["area_region"] = json!(combined);
    }
    geometry["resolved_chains"] = json!(selected);
    Ok(geometry)
}

/// Pocket floor edges meeting walls above the floor form the cutting guide. At an open
/// mouth the adjacent side of the stock descends, so the wall chain ends at that corner.
pub(super) fn guide_chains(
    targets: &OperationTargets,
    surface: &SurfaceTargets<'_>,
    templates: &[Value],
) -> Result<Vec<GeometryChain>, String> {
    let mut guides = Vec::new();
    let incidence = surface
        .edges
        .get_or_init(|| surface.part.edge_faces())
        .as_ref()
        .map_err(Clone::clone)?;
    let transform = plan::setup_transform(surface.setup)?;
    for id in &targets.features {
        let feature = surface.part.analysis["features"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|feature| feature["id"] == *id)
            .ok_or_else(|| format!("Unknown pocket or boss {id}."))?;
        let single = OperationTargets {
            features: vec![id.clone()],
            ..Default::default()
        };
        for wire in area_chains(&single, surface)? {
            if feature["family"] == "bosses" {
                guides.push(wire);
                continue;
            }
            let z = transform(surface.part.resolve_chain(&wire)?[0])[2];
            let mask: Vec<_> = wire
                .edges
                .iter()
                .map(|edge| {
                    let index = edge
                        .strip_prefix("edge-")
                        .and_then(|s| s.parse::<usize>().ok());
                    index.and_then(|n| incidence.get(n)).is_some_and(|owners| {
                        owners.iter().any(|&f| {
                            let record = &surface.part.analysis["faces"][f];
                            serde_json::from_value::<[f64; 3]>(record["centroid"].clone())
                                .is_ok_and(|p| transform(p)[2] > z + 0.001)
                        })
                    })
                })
                .collect();
            let Some(gap) = mask.iter().position(|&wall| !wall) else {
                guides.push(wire);
                continue;
            };
            let mut edges = Vec::new();
            for i in 1..=mask.len() {
                let j = (gap + i) % mask.len();
                if mask[j] {
                    edges.push(wire.edges[j].clone());
                } else if !edges.is_empty() {
                    guides.push(surface.part.geometry_chain(&edges, false)?);
                    edges.clear();
                }
            }
        }
    }
    let setup_axis: [f64; 3] = serde_json::from_value(surface.setup["rotation"][2].clone())
        .map_err(|_| "Missing setup tool axis for wall selection.")?;
    let mut walls = BTreeSet::new();
    for &face in &targets.faces {
        let id = usize::try_from(face).map_err(|_| "Invalid wall face index.")?;
        let record = &surface.part.analysis["faces"][id];
        let up = record["kind"] == "plane"
            && serde_json::from_value::<[f64; 3]>(record["direction"].clone()).is_ok_and(
                |normal| {
                    normal
                        .into_iter()
                        .zip(setup_axis)
                        .map(|(a, b)| a * b)
                        .sum::<f64>()
                        > 0.999_999
                },
            );
        if up {
            guides.extend(surface.part.face_chains(id)?);
        } else {
            walls.insert(id);
        }
    }
    guides.extend(wall_face_chains(&walls, surface, templates, incidence)?);
    if guides.is_empty() {
        return Err("The selection has no reachable planar wall edges.".into());
    }
    Ok(guides)
}

/// Find real STEP rims on the qualified contact section of each wall band.
/// Adjacent bands (and disjoint components of a band) are independent guides.
fn wall_face_chains(
    walls: &BTreeSet<usize>,
    surface: &SurfaceTargets<'_>,
    templates: &[Value],
    incidence: &[Vec<usize>],
) -> Result<Vec<GeometryChain>, String> {
    if walls.is_empty() {
        return Ok(Vec::new());
    }
    let transform = plan::setup_transform(surface.setup)?;
    let mut unresolved = walls.clone();
    let mut chains = Vec::new();
    for band in templates
        .iter()
        .filter(|t| t["kind"] == kinds::WALL_FINISH && t.get("refusal").is_none())
        .flat_map(|t| t["wall_bands"].as_array().into_iter().flatten())
    {
        let members: BTreeSet<usize> = band["faces"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| usize::try_from(f.as_u64()?).ok())
            .filter(|id| walls.contains(id))
            .collect();
        if members.is_empty() {
            continue;
        }
        let floor = band["floor_z"]
            .as_f64()
            .ok_or("Wall band is missing its machining depth.")?;
        let qualified = json!({"kind":kinds::WALL_FINISH,"wall_bands":[band]});
        let mut picked = BTreeSet::new();
        for &face in &members {
            let mut matches = Vec::new();
            for (edge, owners) in incidence
                .iter()
                .enumerate()
                .filter(|(_, owners)| owners.contains(&face))
            {
                // An internal STEP seam does not define a machining rim.
                if !owners.iter().any(|&id| id != face) {
                    continue;
                }
                let id = format!("edge-{edge}");
                let chain = surface
                    .part
                    .geometry_chain(std::slice::from_ref(&id), false)?;
                let points = surface.part.resolve_chain(&chain)?;
                let profile: Vec<_> = points.into_iter().map(&transform).collect();
                let z = profile[0][2];
                if profile.iter().any(|p| (p[2] - z).abs() > 0.001) {
                    continue;
                }
                let xy: Vec<_> = profile[..profile.len() - usize::from(chain.closed)]
                    .iter()
                    .map(|p| [p[0], p[1], 0.0])
                    .collect();
                if super::guide_chains::wall_band(
                    &xy,
                    chain.closed,
                    z,
                    &[edge.to_string()],
                    std::slice::from_ref(&qualified),
                    surface,
                )?
                .is_some()
                {
                    matches.push(((z - floor).abs(), edge));
                }
            }
            // A face with no rim on its band is left for the others.
            let Some(min) = matches
                .iter()
                .map(|(distance, _)| *distance)
                .reduce(f64::min)
            else {
                continue;
            };
            picked.extend(
                matches
                    .into_iter()
                    .filter(|(distance, _)| *distance <= min + 0.001)
                    .map(|(_, edge)| edge),
            );
            unresolved.remove(&face);
        }
        chains.extend(connected_rims(surface.part, picked)?);
    }
    // Faces without a wall band, or whose band has no rim at one height, are
    // left uncut when others resolve. The workbench shows which walls were
    // picked; their native ids mean nothing to a machinist.
    if chains.is_empty() && !unresolved.is_empty() {
        let (picked, rims, them) = match unresolved.len() {
            1 => ("The picked wall has".to_owned(), "its rim", "it"),
            n => (format!("{n} picked walls have"), "their rims", "them"),
        };
        if surface.setup["rotary_line"].is_object() {
            return Err(format!(
                "{picked} no wall band with a rim at one height at this index. Pick {rims} with Contour and set the side and bottom height, or turn {them} toward the tool for Flat finish."
            ));
        }
        return Err(format!(
            "{picked} no wall band with a rim at one height in this setup. Pick {rims} with Contour and set the side and bottom height."
        ));
    }
    Ok(chains)
}

/// Stitch within a band only. Vertex IDs keep coincident but disconnected work independent.
fn connected_rims(
    part: &crate::Part,
    mut edges: BTreeSet<usize>,
) -> Result<Vec<GeometryChain>, String> {
    let mut vertices = BTreeMap::<usize, Vec<usize>>::new();
    let mut ends = BTreeMap::new();
    for &id in &edges {
        let pair: [usize; 2] = serde_json::from_value(part.mesh["edge_vertices"][id].clone())
            .map_err(|_| "A wall rim edge has no STEP vertices.".to_owned())?;
        for v in pair {
            vertices.entry(v).or_default().push(id);
        }
        ends.insert(id, pair);
    }
    let mut result = Vec::new();
    while let Some(start) = edges.pop_first() {
        let mut pending = vec![start];
        let mut run = Vec::new();
        while let Some(edge) = pending.pop() {
            run.push(format!("edge-{edge}"));
            for vertex in ends[&edge] {
                for next in &vertices[&vertex] {
                    if edges.remove(next) {
                        pending.push(*next);
                    }
                }
            }
        }
        result.push(part.geometry_chain(&run, false)?);
    }
    Ok(result)
}

/// Expand only the setup-qualified chamfer paths associated with these picks.
/// A single modeled feature can have unrelated edges at different heights.
pub(super) fn chamfer_chains(
    operation: &Operation,
    templates: &[Value],
    surface: &SurfaceTargets<'_>,
) -> Result<Vec<GeometryChain>, String> {
    let selected = geometry_without_chains(operation, templates, surface)?;
    let transform = plan::setup_transform(surface.setup)?;
    let mut edges = BTreeMap::new();
    for group in selected["regions"]
        .as_array()
        .map_or(std::slice::from_ref(&selected), Vec::as_slice)
    {
        for path in group["chamfer_paths"].as_array().into_iter().flatten() {
            let id = path["edge_id"]
                .as_str()
                .ok_or("A qualified chamfer path has no STEP edge ID.")?;
            let mut chain = surface
                .part
                .geometry_chain(&[format!("edge-{id}")], false)?;
            let points = surface
                .part
                .resolve_chain(&chain)?
                .into_iter()
                .map(&transform)
                .collect::<Vec<_>>();
            if points.iter().any(|p| (p[2] - points[0][2]).abs() > 0.001) {
                return Err("A chamfer edge does not lie at one height in this setup.".into());
            }
            // ChamferPath follows the retained material on its left. Keep that orientation
            // when exposing the chain for editing. A full circular rim has coincident ends.
            if chain.closed {
                let center: [f64; 2] = serde_json::from_value(path["arc"][0].clone())
                    .map_err(|_| "A closed chamfer edge has no recognized arc.".to_owned())?;
                let sweep = path["arc"][1]
                    .as_f64()
                    .ok_or("Missing chamfer arc sweep.")?;
                let sense: f64 = points
                    .windows(2)
                    .map(|p| {
                        (p[0][0] - center[0]) * (p[1][1] - center[1])
                            - (p[0][1] - center[1]) * (p[1][0] - center[0])
                    })
                    .sum();
                if sense == 0. || sweep == 0. {
                    return Err("A chamfer edge has no resolved direction.".into());
                }
                chain.reversed = sense.signum() != sweep.signum();
            } else {
                let start: [f64; 2] = serde_json::from_value(path["start"].clone())
                    .map_err(|_| "A chamfer edge has no resolved start.".to_owned())?;
                let distance =
                    |p: &[f64; 3]| chipwise_trig::hypot(p[0] - start[0], p[1] - start[1]);
                chain.reversed = distance(points.last().unwrap()) < distance(&points[0]);
            }
            if let Some(previous) = edges.insert(id.to_owned(), chain.clone())
                && previous != chain
            {
                return Err("A chamfer edge has conflicting qualified directions.".into());
            }
        }
    }
    if edges.is_empty() {
        return Err("The selected features have no eligible chamfer edges in this setup.".into());
    }
    Ok(edges.into_values().collect())
}

const MATCH_MM: f64 = 0.025;

struct BoreSegment<'a> {
    id: &'a str,
    template: &'a Value,
    enlargement: bool,
    diameter: f64,
    top: f64,
    bottom: f64,
    center: [f64; 2],
}

impl<'a> BoreSegment<'a> {
    fn segments(templates: &'a [Value]) -> Vec<Self> {
        let mut found = Vec::new();
        for template in templates {
            let enlargement = template["kind"] == kinds::COUNTERBORE_KIND;
            if (!enlargement && template["kind"] != kinds::HOLES)
                || template.get("refusal").is_some()
            {
                continue;
            }
            let diameter = template[kinds::BORE_THREAD_FIELD]["model_diameter"]
                .as_f64()
                .or_else(|| template["diameter"].as_f64());
            let top = template[if enlargement { "top_z" } else { "bore_top_z" }].as_f64();
            let bottom = template[if enlargement { "floor_z" } else { "bottom_z" }].as_f64();
            let (Some(diameter), Some(top), Some(bottom)) = (diameter, top, bottom) else {
                continue;
            };
            for (id, center) in template["features"]
                .as_array()
                .into_iter()
                .flatten()
                .zip(template["centers"].as_array().into_iter().flatten())
            {
                if let (Some(id), Ok(center)) =
                    (id.as_str(), serde_json::from_value(center.clone()))
                {
                    found.push(Self {
                        id,
                        template,
                        enlargement,
                        diameter,
                        top,
                        bottom,
                        center,
                    });
                }
            }
        }
        found
    }

    fn on_rim(&self, point: [f64; 3], height: f64) -> bool {
        let radius = chipwise_trig::hypot(point[0] - self.center[0], point[1] - self.center[1]);
        (point[2] - height).abs() <= MATCH_MM && (radius - self.diameter * 0.5).abs() <= MATCH_MM
    }

    fn owns_wall(&self, surface: &SurfaceTargets<'_>, owners: &[usize]) -> bool {
        let walls = self.template["hole_faces"][self.id].as_array();
        owners.iter().any(|&id| {
            let face = &surface.part.analysis["faces"][id];
            face["kind"] == "cylinder"
                && face["radius"]
                    .as_f64()
                    .is_some_and(|r| (r * 2.0 - self.diameter).abs() <= MATCH_MM)
                && walls.is_some_and(|ids| ids.iter().any(|v| v.as_u64() == Some(id as u64)))
        })
    }

    fn rim_chains(
        &self,
        surface: &SurfaceTargets<'_>,
        incidence: &[Vec<usize>],
        transform: &impl Fn([f64; 3]) -> [f64; 3],
    ) -> Result<Vec<GeometryChain>, String> {
        let at = |height| {
            rim_chains(
                surface,
                incidence,
                transform,
                |owners| self.owns_wall(surface, owners),
                |p| self.on_rim(p, height),
            )
        };
        let mouth = at(self.top)?;
        if mouth.iter().any(|c| c.closed) {
            return Ok(mouth);
        }
        // A slot can interrupt the mouth of a real cylinder. Prefer the closed circle
        // at its other end, otherwise expose the actual disconnected mouth arcs.
        let end = at(self.bottom)?;
        if end.iter().any(|c| c.closed) || mouth.is_empty() {
            return Ok(end);
        }
        Ok(mouth)
    }

    fn exact_circle(
        &self,
        edge: usize,
        z: f64,
        surface: &SurfaceTargets<'_>,
        transform: &impl Fn([f64; 3]) -> [f64; 3],
    ) -> bool {
        let circle = &surface.part.mesh["chamfer_edges"][edge]["circle"];
        let (Ok(center), Ok(axis)) = (
            serde_json::from_value::<[f64; 3]>(circle["center"].clone()),
            serde_json::from_value::<[f64; 3]>(circle["axis"].clone()),
        ) else {
            return false;
        };
        let c = transform(center);
        let tip = transform(std::array::from_fn(|i| center[i] + axis[i]));
        chipwise_trig::hypot(tip[0] - c[0], tip[1] - c[1]) < 1e-6
            && chipwise_trig::hypot(c[0] - self.center[0], c[1] - self.center[1]) <= MATCH_MM
            && (c[2] - z).abs() <= MATCH_MM
            && circle["sweep"].as_f64().is_some_and(|s| s.abs() > 1e-12)
    }

    fn geometry(
        &self,
        operation: &Operation,
        templates: &[Value],
        surface: &SurfaceTargets<'_>,
    ) -> Result<Value, String> {
        let strategy = target_strategy(operation.kind.as_str()).ok_or("Unknown axial strategy.")?;
        let mut scoped = operation.clone();
        scoped.targets = Some(OperationTargets {
            features: vec![self.id.into()],
            ..Default::default()
        });
        Ok(if self.enlargement {
            let mut group = one_hole(self.template, self.id)?;
            if strategy.native_kind != OpKind::Counterbore {
                let nominal = strategy
                    .targets
                    .nominal_holes
                    .is_some_and(|rule| operation.overrides.contains_key(rule.pilot_setting));
                if !nominal
                    && !matches!(
                        strategy.native_kind,
                        OpKind::Holes | OpKind::Reaming | OpKind::Drilling | OpKind::Spot
                    )
                {
                    return Err("This enlargement has no recognized thread. Pick a threaded segment or supply its pilot diameter.".into());
                }
                group["kind"] = json!(if strategy.native_kind == kinds::SPOT {
                    kinds::SPOT
                } else {
                    kinds::HOLES
                });
                group["bore_top_z"] = group["top_z"].clone();
                group["bottom_z"] = group["floor_z"].clone();
                group["bottom"] = json!("flat");
                if strategy.native_kind == kinds::SPOT {
                    let diameter = group["diameter"].as_f64().ok_or("Missing spot diameter.")?;
                    let z = group["top_z"].as_f64().ok_or("Missing spot level.")?;
                    group["depth_z"] = json!(plan::r(z - (diameter * 0.1).clamp(0.1, 0.8)));
                }
                if nominal {
                    super::apply_nominal_threads(operation, std::slice::from_mut(&mut group))?;
                }
            }
            group
        } else {
            if strategy.native_kind == kinds::COUNTERBORE_KIND {
                return Err(
                    "Pick the rim of the counterbore enlargement, rather than its pilot.".into(),
                );
            }
            let group = geometry_without_chains(&scoped, templates, surface)?;
            if group["regions"].is_array() {
                return Err(
                    "The selected cylinder does not resolve to a single axial machining segment."
                        .into(),
                );
            }
            // A pilot spot references the seat floor. Its actual retract
            // plane still clears the incoming stock at the opening.
            group
        })
    }
}

/// Supply wall bands only for picked, setup-qualified enlargements. A shared
/// hole feature also owns its pilot, so use the stage's own cylinder faces.
pub(super) fn seat_walls(
    targets: &OperationTargets,
    surface: &SurfaceTargets<'_>,
) -> Result<Option<Vec<Value>>, String> {
    let incidence = surface
        .edges
        .get_or_init(|| surface.part.edge_faces())
        .as_ref()
        .map_err(Clone::clone)?;
    let transform = plan::setup_transform(surface.setup)?;
    let mut picked: BTreeSet<_> = targets.faces.iter().map(|&i| i as usize).collect();
    for id in targets.chains.iter().flat_map(|c| &c.edges) {
        if let Some(owners) = id
            .strip_prefix("edge-")
            .and_then(|s| s.parse::<usize>().ok())
            .and_then(|i| incidence.get(i))
        {
            picked.extend(owners.iter().copied());
        }
    }
    let stages = plan::picked_seats(surface.part, surface.setup, &picked)?;
    let mut seats = Vec::new();
    for stage in BoreSegment::segments(&stages)
        .into_iter()
        .filter(|s| s.enlargement)
    {
        let Some(members) = stage.template["hole_faces"][stage.id].as_array() else {
            continue;
        };
        let members: BTreeSet<_> = members
            .iter()
            .filter_map(|v| usize::try_from(v.as_u64()?).ok())
            .collect();
        if picked.is_disjoint(&members) {
            continue;
        }
        // A cross hole or notch may leave a complete rim at just one end.
        // Require both circular rims and no other exposed trim between them.
        let mut rims = BTreeSet::new();
        for z in [stage.top, stage.bottom] {
            let chain = mouth_edges(
                surface,
                incidence,
                &transform,
                |owners| stage.owns_wall(surface, owners),
                |p| stage.on_rim(p, z),
            )?;
            for edge in &chain.edges {
                let index = edge
                    .trim_start_matches("edge-")
                    .parse::<usize>()
                    .map_err(|e| e.to_string())?;
                if !stage.exact_circle(index, z, surface, &transform) {
                    return Err("Finish walls needs circular counterbore rims at both ends.".into());
                }
                rims.insert(index);
            }
        }
        if incidence.iter().enumerate().any(|(i, owners)| {
            !rims.contains(&i)
                && owners.iter().any(|id| members.contains(id))
                && owners.iter().any(|id| !members.contains(id))
        }) {
            return Err("This counterbore wall is interrupted. Pick a continuous rim with Contour and set its bottom height.".into());
        }
        seats.push((members, stage.bottom, stage.top));
    }
    let walls = plan::picked_counterbore_walls(surface.part, surface.setup, &seats)?;
    if walls.len() != seats.len() {
        return Err("Finish walls needs a continuous counterbore with a reachable shoulder. Select its rim with Contour and set the bottom height.".into());
    }
    Ok((!walls.is_empty()).then_some(walls))
}

/// Match the full top rim of one cylindrical stage, including split cylinder walls.
pub(super) fn mouth_edges(
    surface: &SurfaceTargets<'_>,
    incidence: &[Vec<usize>],
    transform: &impl Fn([f64; 3]) -> [f64; 3],
    owns_wall: impl Fn(&[usize]) -> bool,
    on_rim: impl Fn([f64; 3]) -> bool,
) -> Result<GeometryChain, String> {
    let mut chains = rim_chains(surface, incidence, transform, owns_wall, on_rim)?;
    if chains.len() != 1 || !chains[0].closed {
        return Err("The cylindrical rim is interrupted.".into());
    }
    Ok(chains.remove(0))
}

/// Split the actual level edges by topological connectivity. Removing material across a
/// cylindrical feature can separate a valid rim into multiple open arcs.
pub(super) fn rim_chains(
    surface: &SurfaceTargets<'_>,
    incidence: &[Vec<usize>],
    transform: &impl Fn([f64; 3]) -> [f64; 3],
    owns_wall: impl Fn(&[usize]) -> bool,
    on_rim: impl Fn([f64; 3]) -> bool,
) -> Result<Vec<GeometryChain>, String> {
    let mut edges = BTreeSet::new();
    for (edge, owners) in incidence.iter().enumerate() {
        if !owns_wall(owners) {
            continue;
        }
        let flat = &surface.part.mesh["edges"][edge];
        let samples: Vec<f64> = serde_json::from_value(flat.clone())
            .map_err(|e| format!("Invalid hole rim edge: {e}"))?;
        let (points, remainder) = samples.as_chunks::<3>();
        if !remainder.is_empty() || points.len() < 2 {
            return Err("Invalid hole rim edge.".into());
        }
        if points.iter().all(|&p| on_rim(transform(p))) {
            edges.insert(edge);
        }
    }
    connected_rims(surface.part, edges)
}

/// A recognized hole selects the qualified stage of the active operation. Both shortcuts and
/// manual picks then match actual STEP rims to that stage. A stepped hole shares one feature ID
/// across its pilot and counterbores: membership alone cannot identify the intended diameter.
pub(super) fn axial_geometry(
    operation: &Operation,
    templates: &[Value],
    surface: &SurfaceTargets<'_>,
) -> Result<Option<Value>, String> {
    let Some(targets) = operation.targets.as_ref() else {
        return Ok(None);
    };
    let Some(strategy) = target_strategy(operation.kind.as_str()) else {
        return Ok(None);
    };
    if !strategy.targets.empty_centers {
        return Ok(None);
    }
    let has_shortcuts = !targets.features.is_empty()
        && targets.faces.is_empty()
        && targets.edges.is_empty()
        && targets.filter.is_none()
        && surface.part.mesh.get("edge_vertices").is_some();
    if targets.chains.is_empty() && !has_shortcuts {
        return Ok(None);
    }
    let mut segments = BoreSegment::segments(templates);
    if segments.is_empty() {
        segments = BoreSegment::segments(
            surface.setup["operations"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default(),
        );
    }
    // Historical jobs and extracted templates may predate identity-bearing hole topology.
    if segments.is_empty() && targets.chains.is_empty() {
        return Ok(None);
    }
    let transform = plan::setup_transform(surface.setup)?;
    let incidence = surface
        .edges
        .get_or_init(|| surface.part.edge_faces())
        .as_ref()
        .map_err(Clone::clone)?;
    let mut chains = targets.chains.clone();
    let mut selected = Vec::new();
    let mut original = None;
    if has_shortcuts {
        let mut scoped = operation.clone();
        scoped.targets.as_mut().unwrap().chains.clear();
        // Keep the existing setup accessibility and thread qualification checks.
        let value = geometry_without_chains(&scoped, templates, surface)?;
        if targets.chains.is_empty() {
            original = Some(value);
        }
        for id in &targets.features {
            let enlargement = strategy.native_kind == kinds::COUNTERBORE_KIND;
            let mut found = false;
            for segment in segments
                .iter()
                .filter(|s| s.id == id && s.enlargement == enlargement)
            {
                let rims = segment.rim_chains(surface, incidence, &transform)?;
                // A hole picked by itself is selected whole. Its rims only
                // show where it is, and a cross hole's rim on a curved face
                // is no flat circle to show.
                if rims.is_empty() && original.is_none() {
                    return Err(format!("Hole {id} has no selectable cylindrical rim."));
                }
                chains.extend(rims);
                found = true;
            }
            if !found {
                return Err(format!(
                    "Hole {id} has no reachable cylindrical segment for this operation."
                ));
            }
        }
    } else if !targets.features.is_empty()
        || !targets.faces.is_empty()
        || !targets.edges.is_empty()
        || targets.filter.is_some()
    {
        let mut scoped = operation.clone();
        scoped.targets.as_mut().unwrap().chains.clear();
        let value = geometry_without_chains(&scoped, templates, surface)?;
        for group in value["regions"]
            .as_array()
            .map_or(std::slice::from_ref(&value), Vec::as_slice)
        {
            for id in group["features"]
                .as_array()
                .ok_or("Missing recognized hole identities.")?
            {
                selected.push(one_hole(
                    group,
                    id.as_str().ok_or("Invalid hole identity.")?,
                )?);
            }
        }
    }
    for chain in &chains {
        let points = surface
            .part
            .resolve_chain(chain)?
            .into_iter()
            .map(&transform)
            .collect::<Vec<_>>();
        let z = points[0][2];
        if points.iter().any(|p| (p[2] - z).abs() > 0.001) {
            return Err(
                "Select a circular hole rim or arc normal to this setup's tool axis.".into(),
            );
        }
        let matches: Vec<_> = segments
            .iter()
            .filter(|s| {
                (z - s.top).abs().min((z - s.bottom).abs()) <= MATCH_MM
                    && points.iter().all(|&p| s.on_rim(p, z))
                    && chain.edges.iter().all(|edge| {
                        let n = edge
                            .strip_prefix("edge-")
                            .and_then(|s| s.parse::<usize>().ok());
                        n.is_some_and(|i| {
                            incidence
                                .get(i)
                                .is_some_and(|owners| s.owns_wall(surface, owners))
                                && (chain.closed || s.exact_circle(i, z, surface, &transform))
                        })
                    })
            })
            .collect();
        let [stage] = matches.as_slice() else {
            return Err(if matches.is_empty() {"This rim does not bound a reachable cylindrical hole segment in this setup."}
                else {"This rim matches multiple cylindrical segments. Pick the other rim of the intended segment."}.into());
        };
        if original.is_some() {
            continue;
        }
        let geometry = stage.geometry(operation, templates, surface)?;
        if !selected.contains(&geometry) {
            selected.push(geometry);
        }
    }
    let mut geometry = if let Some(original) = original {
        original
    } else if selected.len() == 1 {
        selected.pop().unwrap()
    } else {
        json!({"regions":selected})
    };
    geometry["resolved_chains"] = json!(chains);
    Ok(Some(geometry))
}
fn one_hole(group: &Value, id: &str) -> Result<Value, String> {
    select(
        group,
        &OperationTargets {
            features: vec![id.to_owned()],
            ..Default::default()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn top_templates(part: &crate::Part) -> Value {
        plan::plan(
            &part.analysis,
            Some(&part.mesh),
            &plan::Options {
                setups: vec![crate::Setup::default()],
                ..Default::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn explicit_floors_are_independent_of_the_operation_that_normally_cuts_them() {
        // Blind bore, annular counterbore seat, and both open and closed slots.
        for (step, heights) in [
            (
                include_bytes!("../../../../cam/fixtures/coupons/bores.step").as_slice(),
                [6., 8.],
            ),
            (
                include_bytes!("../../../../cam/fixtures/coupons/slots.step").as_slice(),
                [5., 12.],
            ),
        ] {
            let part = crate::analyse_step(step).unwrap();
            let proposal = top_templates(&part);
            let setup = proposal["setups"]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["id"] == "top")
                .unwrap();
            let templates = setup["operations"].as_array().unwrap();
            let surface = SurfaceTargets::new(&part, setup);
            let resolve = |targets| {
                super::super::geometry(
                    &Operation {
                        targets: Some(targets),
                        ..Operation::new(OpKind::FlatFinish)
                    },
                    templates,
                    &surface,
                )
            };
            let mut ids = Vec::new();
            for z in heights {
                let id = part.analysis["faces"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|f| {
                        f["kind"] == "plane"
                            && f["direction"][2].as_f64().unwrap() > 0.999_999
                            && (f["centroid"][2].as_f64().unwrap() - z).abs() < 1e-6
                    })
                    .unwrap()["id"]
                    .as_u64()
                    .unwrap();
                ids.push(id);
                let floor = resolve(OperationTargets {
                    faces: vec![id],
                    ..Default::default()
                })
                .unwrap_or_else(|error| panic!("floor {id} at {z}: {error}"));
                let wires = part.face_chains(id as usize).unwrap();
                let rim = resolve(OperationTargets {
                    chains: wires,
                    ..Default::default()
                })
                .unwrap();
                assert_eq!(floor["flat_levels"], rim["flat_levels"]);
                assert_eq!(floor["target_faces"], json!([id]));
                assert_eq!(floor["flat_levels"][0]["faces"], json!([id]));
                assert!(
                    !floor["flat_levels"][0]["triangles"]
                        .as_array()
                        .unwrap()
                        .is_empty()
                );
                let level = floor["flat_levels"][0]["z"].as_f64().unwrap();
                assert!((level - (z - setup["origin_model"][2].as_f64().unwrap())).abs() < 1e-5);
            }
            let both = resolve(OperationTargets {
                faces: ids.clone(),
                ..Default::default()
            })
            .unwrap();
            let mut got: Vec<_> = both["regions"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|region| region["target_faces"].as_array().unwrap())
                .map(|face| face.as_u64().unwrap())
                .collect();
            got.sort_unstable();
            ids.sort_unstable();
            assert_eq!(got, ids);
            ids.push(u32::MAX as u64);
            assert!(
                resolve(OperationTargets {
                    faces: ids,
                    ..Default::default()
                })
                .is_err()
            );
        }
    }

    #[test]
    fn rounded_pocket_feature_floor_and_rim_qualify_the_same_flat_finish() {
        let part = crate::analyse_step(include_bytes!(
            "../../../../cam/acceptance/chains/challenge.step"
        ))
        .unwrap();
        let proposal = top_templates(&part);
        let setup = proposal["setups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == "top")
            .unwrap();
        let surface = SurfaceTargets::new(&part, setup);
        let templates = setup["operations"].as_array().unwrap();
        let resolve = |targets| {
            super::super::geometry(
                &Operation {
                    targets: Some(targets),
                    ..Operation::new(OpKind::FlatFinish)
                },
                templates,
                &surface,
            )
            .unwrap()
        };
        let feature = resolve(OperationTargets {
            features: vec!["pockets:13.16.17.20".into()],
            ..Default::default()
        });
        let floor = resolve(OperationTargets {
            faces: vec![26],
            ..Default::default()
        });
        let rim = resolve(OperationTargets {
            chains: part.face_chains(26).unwrap(),
            ..Default::default()
        });
        for geometry in [&feature, &floor, &rim] {
            assert_eq!(geometry["target_faces"], json!([26]));
            assert!(
                geometry.get("area_region").is_none(),
                "a whole floor retains its native wall and open-mouth semantics"
            );
        }
        for field in ["resolved_chains", "flat_levels"] {
            assert!(!floor[field].is_null(), "{field}");
            assert_eq!(feature[field], floor[field], "{field}");
            assert_eq!(rim[field], floor[field], "{field}");
        }
    }

    #[test]
    fn rounded_slot_without_template_floor_ids_matches_its_real_step_rim() {
        let part =
            crate::analyse_step(include_bytes!("../../../../cam/samples/bracket.step")).unwrap();
        let plan = top_templates(&part);
        let setup = plan["setups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == "top")
            .unwrap();
        let surface = SurfaceTargets::new(&part, setup);
        let templates = setup["operations"].as_array().unwrap();
        let resolve = |targets| {
            super::super::geometry(
                &Operation {
                    targets: Some(targets),
                    ..Operation::new(OpKind::Slot)
                },
                templates,
                &surface,
            )
            .unwrap()
        };
        let feature = resolve(OperationTargets {
            features: vec!["pockets:30.31.32.33.34".into()],
            ..Default::default()
        });
        let chains: Vec<GeometryChain> =
            serde_json::from_value(feature["resolved_chains"].clone()).unwrap();
        assert_eq!(chains.len(), 1);
        assert!(chains[0].closed);
        let from_edges = resolve(OperationTargets {
            chains,
            ..Default::default()
        });
        assert_eq!(feature["width"], 6.0);
        assert_eq!(feature["floor_z"], -5.0);
        for field in ["a", "b", "width", "floor_z", "resolved_chains"] {
            assert_eq!(feature[field], from_edges[field], "{field}");
        }
    }

    #[test]
    fn explicit_counterbore_wall_stops_at_its_own_shoulder_with_or_without_templates() {
        for (step, diameter, depth) in [
            (
                include_bytes!("../../../../cam/fixtures/coupons/holes.step").as_slice(),
                9.,
                3.,
            ),
            (
                include_bytes!("../../../../cam/fixtures/coupons/bores.step").as_slice(),
                14.,
                4.,
            ),
        ] {
            let part = crate::analyse_step(step).unwrap();
            let proposal = top_templates(&part);
            let setup = &proposal["setups"][0];
            let templates = setup["operations"].as_array().unwrap();
            let surface = SurfaceTargets::new(&part, setup);
            let stages = BoreSegment::segments(templates);
            let seat = stages
                .iter()
                .find(|s| s.enlargement && s.diameter == diameter)
                .unwrap();
            let pilot = stages
                .iter()
                .find(|s| !s.enlargement && s.id == seat.id)
                .unwrap();
            let wall = seat.template["hole_faces"][seat.id][0].as_u64().unwrap();
            let bore = pilot.template["hole_faces"][seat.id][0].as_u64().unwrap();
            let resolve = |faces, chains, ops: &[Value], surface: &SurfaceTargets<'_>| {
                super::super::geometry(
                    &Operation {
                        targets: Some(OperationTargets {
                            faces,
                            chains,
                            ..Default::default()
                        }),
                        ..Operation::new(OpKind::WallFinish)
                    },
                    ops,
                    surface,
                )
            };
            let picked = resolve(vec![wall], vec![], &[], &surface).unwrap();
            let already_present = seat_walls(
                &OperationTargets {
                    faces: vec![wall],
                    ..Default::default()
                },
                &surface,
            )
            .unwrap()
            .unwrap();
            assert_eq!(
                picked,
                resolve(vec![wall], vec![], &already_present, &surface).unwrap()
            );
            assert_eq!(
                picked,
                resolve(vec![wall], vec![], templates, &surface).unwrap()
            );
            assert_eq!(picked["target_faces"], json!([wall]));
            let band = &picked["wall_bands"][0];
            assert_eq!(band["side"], "inside");
            assert_eq!(band["closed"], true);
            // The section retains the analytic cylinder through seam splits.
            let radius = band["concave_corner_radius"].as_f64().unwrap();
            assert!((radius - diameter * 0.5).abs() <= 1e-8);
            assert_eq!(
                band["top_z"].as_f64().unwrap() - band["floor_z"].as_f64().unwrap(),
                depth
            );
            assert_eq!(band["floor_z"], seat.bottom);
            assert!(band["wall_mesh_reserve_mm"].as_f64().unwrap() > 0.);
            // A side-grip limit above an enclosed shoulder doesn't remove
            // the shoulder from the model. Fixture clearance is checked on
            // the actual wall path, including its entry and exit.
            let mut gripped = setup.clone();
            gripped["vise_lowest_side_z"] = json!({"value": seat.bottom + depth / 2.});
            let gripped = SurfaceTargets::new(&part, &gripped);
            assert_eq!(picked, resolve(vec![wall], vec![], &[], &gripped).unwrap());
            let mut rims: Vec<GeometryChain> =
                serde_json::from_value(picked["resolved_chains"].clone()).unwrap();
            assert_eq!(rims.len(), 1);
            assert!(rims[0].closed);
            assert_eq!(
                picked,
                resolve(vec![], rims.clone(), &[], &surface).unwrap()
            );
            assert_eq!(
                picked,
                resolve(vec![], rims.clone(), &[], &gripped).unwrap()
            );
            rims[0].reversed = true;
            let reversed = resolve(vec![], rims, &[], &surface).unwrap();
            assert_eq!(reversed["wall_bands"][0]["side"], "inside");
            assert_eq!(reversed["floor_z"], seat.bottom);
            assert!(resolve(vec![bore], vec![], templates, &surface).is_err());
            assert!(resolve(vec![wall, bore], vec![], templates, &surface).is_err());

            // An additional exposed trim on a cylinder disqualifies the
            // band even when both of its circular rims still close.
            let mut incidence = part.edge_faces().unwrap();
            let interrupted = SurfaceTargets::new(&part, setup);
            incidence
                .iter_mut()
                .find(|owners| {
                    owners.contains(&(bore as usize)) && !owners.contains(&(wall as usize))
                })
                .unwrap()
                .push(wall as usize);
            interrupted.edges.set(Ok(incidence)).unwrap();
            assert!(
                resolve(vec![wall], vec![], templates, &interrupted)
                    .unwrap_err()
                    .contains("interrupted")
            );
        }
    }

    #[test]
    fn imported_stepped_hole_feature_and_rim_retain_the_same_cylindrical_stage() {
        let part =
            crate::analyse_step(include_bytes!("../../../../cam/samples/bracket.step")).unwrap();
        let setup_plan = top_templates(&part);
        let setup = setup_plan["setups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == "top")
            .unwrap();
        let templates = setup["operations"].as_array().unwrap();
        let surface = SurfaceTargets::new(&part, setup);
        let stage = templates
            .iter()
            .find(|t| t["kind"] == kinds::COUNTERBORE_KIND && t["diameter"] == 15.0)
            .unwrap();
        let feature = stage["features"][0].as_str().unwrap();
        let resolve = |kind: &str, targets: OperationTargets| {
            axial_geometry(
                &Operation {
                    targets: Some(targets),
                    ..Operation::new(kind.parse().unwrap())
                },
                templates,
                &surface,
            )
            .unwrap()
            .unwrap()
        };
        let from_feature = |kind: &str| {
            resolve(
                kind,
                OperationTargets {
                    features: vec![feature.into()],
                    ..Default::default()
                },
            )
        };
        let chain_of = |v: &Value| {
            serde_json::from_value::<Vec<GeometryChain>>(v["resolved_chains"].clone()).unwrap()
        };
        let from_rim = |kind: &str, v: &Value| {
            resolve(
                kind,
                OperationTargets {
                    chains: chain_of(v),
                    ..Default::default()
                },
            )
        };
        let upper = from_feature(kinds::COUNTERBORE_KIND.as_str());
        assert_eq!(upper["centers"].as_array().unwrap().len(), 1);
        assert_eq!(upper, from_rim(kinds::COUNTERBORE_KIND.as_str(), &upper));
        let inner = from_feature(kinds::DRILLING_KIND.as_str());
        assert_eq!(inner, from_rim(kinds::DRILLING_KIND.as_str(), &inner));
        assert_ne!(upper["resolved_chains"], inner["resolved_chains"]);
        let stepped = from_rim(kinds::HOLES.as_str(), &upper);
        assert_eq!(stepped["diameter"], 15.0);
        assert_eq!(stepped["bottom_z"], stage["floor_z"]);
        assert_eq!(stepped["top_z"], stage["top_z"]);
        assert_eq!(inner["diameter"], 9.0);
        assert_eq!(inner["bore_top_z"], stage["floor_z"]);
        assert_eq!(inner["top_z"], stage["top_z"]);
        assert!(inner["bottom_z"].as_f64().unwrap() < stepped["bottom_z"].as_f64().unwrap());
        let different_stages = resolve(
            kinds::HOLES.as_str(),
            OperationTargets {
                chains: chain_of(&upper)
                    .into_iter()
                    .chain(chain_of(&inner))
                    .collect(),
                ..Default::default()
            },
        );
        assert_eq!(different_stages["regions"].as_array().unwrap().len(), 2);

        let interrupted = OperationTargets {
            features: vec!["holes:20".into()],
            ..Default::default()
        };
        let arc_spot = resolve(kinds::SPOT.as_str(), interrupted);
        let arcs = chain_of(&arc_spot);
        assert!(arcs.len() > 1 && arcs.iter().all(|c| !c.closed));
        assert_eq!(arc_spot["top_z"], -1.0);
        assert_eq!(arc_spot["depth_z"], -1.8);
        let spotted = resolve(
            kinds::SPOT.as_str(),
            OperationTargets {
                chains: vec![arcs[0].clone()],
                ..Default::default()
            },
        );
        assert_eq!(spotted["centers"], arc_spot["centers"]);
        assert_eq!(spotted["depth_z"], arc_spot["depth_z"]);
        let pilot_spot = from_feature(kinds::SPOT.as_str());
        assert_eq!(pilot_spot["top_z"], upper["floor_z"]);
        assert_eq!(
            pilot_spot["depth_z"],
            plan::r(upper["floor_z"].as_f64().unwrap() - 0.8)
        );

        let arc_operation = Operation {
            targets: Some(OperationTargets {
                chains: arcs.clone(),
                ..Default::default()
            }),
            ..Operation::new(OpKind::Spot)
        };
        let mut duplicated = templates.to_vec();
        duplicated.push(
            templates
                .iter()
                .find(|t| {
                    t["kind"] == kinds::HOLES
                        && t["features"]
                            .as_array()
                            .is_some_and(|a| a.contains(&json!("holes:20")))
                })
                .unwrap()
                .clone(),
        );
        assert!(
            axial_geometry(&arc_operation, &duplicated, &surface)
                .unwrap_err()
                .contains("multiple cylindrical segments")
        );
        let mut noncircular = crate::Part {
            model: None,
            sha256: part.sha256.clone(),
            bbox: part.bbox,
            analysis: part.analysis.clone(),
            mesh: part.mesh.clone(),
        };
        let idx: usize = arcs[0].edges[0]
            .strip_prefix("edge-")
            .unwrap()
            .parse()
            .unwrap();
        noncircular.mesh["chamfer_edges"][idx]["circle"] = Value::Null;
        assert!(
            axial_geometry(
                &arc_operation,
                templates,
                &SurfaceTargets::new(&noncircular, setup)
            )
            .is_err()
        );

        let thread = templates
            .iter()
            .find(|t| t["kind"] == kinds::THREAD)
            .unwrap();
        let threaded = resolve(
            kinds::THREAD.as_str(),
            OperationTargets {
                features: vec![thread["features"][0].as_str().unwrap().into()],
                ..Default::default()
            },
        );
        assert_eq!(threaded, from_rim(kinds::THREAD.as_str(), &threaded));
        assert_eq!(threaded["major"], thread["major"]);
        assert_eq!(threaded["bottom_z"], thread["bottom_z"]);
    }

    #[test]
    fn open_pocket_floor_and_wall_guides_follow_their_distinct_step_edges() {
        let part = crate::Part {
            model: None,
            sha256: String::new(),
            bbox: crate::Bounds {
                min: [0., 0., 0.],
                max: [10., 10., 6.],
            },
            analysis: json!({"faces":[
                {"id":0,"kind":"plane","direction":[0,0,1],"centroid":[5,5,3]},
                {"id":1,"kind":"plane","direction":[1,0,0],"centroid":[0,5,4]},
                {"id":2,"kind":"plane","direction":[0,-1,0],"centroid":[5,0,4]},
                {"id":3,"kind":"plane","direction":[-1,0,0],"centroid":[10,5,4]},
                {"id":4,"kind":"plane","direction":[0,1,0],"centroid":[5,10,1]}],
                "features":[{"id":"channel","family":"pockets","faces":[1,2,3],
                    "record":{"long_axis":"x","width_axis":"y","d_lo":3,"open_sign":1}}]}),
            mesh: json!({
                "edges":[[0,0,3,10,0,3],[10,0,3,10,10,3],[10,10,3,0,10,3],[0,10,3,0,0,3]],
                "edge_vertices":[[0,1],[1,2],[2,3],[3,0]], "edge_face_ids":[[0,2],[0,3],[0,4],[0,1]],
                "face_wires":[[[[0,true],[1,true],[2,true],[3,true]]]],
                "face_adjacency":[[],[{(kinds::ADJACENT_FACE_FIELD):"face-0"}],[{(kinds::ADJACENT_FACE_FIELD):"face-0"}],[{(kinds::ADJACENT_FACE_FIELD):"face-0"}],[]]
            }),
        };
        let setup = json!({"origin_model":[0,0,0],"rotation":[[1,0,0],[0,1,0],[0,0,1]]});
        let surface = SurfaceTargets::new(&part, &setup);
        let target = OperationTargets {
            features: vec!["channel".into()],
            ..Default::default()
        };
        let floor = area_chains(&target, &surface).unwrap();
        assert_eq!(floor, part.face_chains(0).unwrap());
        let walls = guide_chains(&target, &surface, &[]).unwrap();
        assert_eq!(walls.len(), 1);
        assert!(!walls[0].closed);
        assert_eq!(
            walls[0]
                .edges
                .iter()
                .map(String::as_str)
                .collect::<BTreeSet<_>>(),
            BTreeSet::from(["edge-0", "edge-1", "edge-3"])
        );
        let native_wall = json!({"kind":kinds::WALL_FINISH,"wall_bands":[{
            "floor_z":3,"top_z":6,"closed":true,"side":"outside","faces":[1,2,3],
            (kinds::WALL_PROFILE_FIELD):[[0,0,0],[10,0,0],[10,10,0],[0,10,0]]}]});
        let picks = OperationTargets {
            faces: vec![1, 3],
            ..Default::default()
        };
        let from_walls = guide_chains(&picks, &surface, &[native_wall]).unwrap();
        assert_eq!(from_walls.len(), 2);
        assert!(
            from_walls
                .iter()
                .all(|chain| !chain.closed && chain.edges.len() == 1)
        );
        assert_eq!(
            from_walls
                .iter()
                .flat_map(|c| c.edges.iter().map(String::as_str))
                .collect::<BTreeSet<_>>(),
            BTreeSet::from(["edge-1", "edge-3"])
        );
        assert!(guide_chains(&picks, &surface, &[]).is_err());
    }
    #[test]
    fn chamfer_feature_expands_to_its_qualified_directed_edges_independently() {
        let part = crate::Part {
            model: None,
            sha256: String::new(),
            bbox: crate::Bounds {
                min: [0.; 3],
                max: [10.; 3],
            },
            analysis: Value::Null,
            mesh: json!({"edges":[[0,0,0,5,0,0],[5,0,0,5,5,0],[1,0,3,0,1,3,-1,0,3,0,-1,3,1,0,3]],
                "edge_vertices":[[0,1],[1,2],[3,3]],"face_wires":[]}),
        };
        let setup = json!({"origin_model":[0,0,0],"rotation":[[1,0,0],[0,1,0],[0,0,1]]});
        let surface = SurfaceTargets::new(&part, &setup);
        let templates = vec![
            json!({"kind":kinds::EDGE_CHAMFER,"top_z":0,"features":["rim","other"],"edge_ids":["0","1"],
            "chamfer_paths":[{"edge_id":"0","features":["rim"],"start":[5,0],"end":[0,0]},
                             {"edge_id":"1","features":["other"],"start":[5,0],"end":[5,5]}]}),
            json!({"kind":kinds::EDGE_CHAMFER,"top_z":3,"features":["rim"],"edge_ids":["2"],
                "chamfer_paths":[{"edge_id":"2","features":["rim"],"start":[1,0],"end":[1,0],
                    "arc":[[0,0],-std::f64::consts::TAU]}]}),
        ];
        let mut operation = Operation {
            targets: Some(OperationTargets {
                features: vec!["rim".into()],
                ..Default::default()
            }),
            ..Operation::new(OpKind::EdgeChamfer)
        };
        let result = super::super::geometry(&operation, &templates, &surface).unwrap();
        let chains: Vec<GeometryChain> =
            serde_json::from_value(result["resolved_chains"].clone()).unwrap();
        assert_eq!(chains.len(), 2);
        assert_eq!(chains[0].edges, ["edge-0"]);
        assert_eq!(chains[1].edges, ["edge-2"]);
        assert!(chains[0].reversed && !chains[0].closed);
        assert!(chains[1].reversed && chains[1].closed);
        assert_eq!(result["regions"][0]["edge_ids"], json!(["0"]));
        assert_eq!(result["regions"][1]["edge_ids"], json!(["2"]));
        operation.targets = Some(OperationTargets {
            chains,
            ..Default::default()
        });
        assert_eq!(
            result,
            super::super::geometry(&operation, &templates, &surface).unwrap()
        );
        operation.targets = Some(OperationTargets {
            features: vec!["rim".into(), "missing".into()],
            ..Default::default()
        });
        assert!(super::super::geometry(&operation, &templates, &surface).is_err());
    }
}
