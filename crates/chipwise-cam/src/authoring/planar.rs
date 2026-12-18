//! Physical support faces. STEP feature membership can name only a pocket's
//! walls, so map its actual floor through the incident trims at the recorded
//! level. A different setup or index changes eligibility, never membership.
use crate::Part;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The spindle direction and the STEP faces at a recess's floor, in model coordinates.
pub struct PocketFloor {
    /// Unit vector from the floor towards the opening, independent of the setup.
    pub outward: [f64; 3],
    /// All incident flat patches at the floor. A through opening has no floor.
    pub faces: BTreeSet<u64>,
}

pub(crate) fn along(normal: [f64; 3], tool: [f64; 3]) -> bool {
    normal
        .into_iter()
        .zip(tool)
        .map(|(a, b)| a * b)
        .sum::<f64>()
        >= 0.999_999
}

fn plane(face: &Value, axis: [f64; 3]) -> Option<[f64; 3]> {
    if face["kind"] != "plane"
        || !along(
            serde_json::from_value(face["direction"].clone()).ok()?,
            axis,
        )
    {
        return None;
    }
    serde_json::from_value(face["centroid"].clone()).ok()
}

pub(crate) fn upward_faces(part: &Part, axis: [f64; 3]) -> BTreeMap<u64, [f64; 3]> {
    part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| Some((f["id"].as_u64()?, plane(f, axis)?)))
        .collect()
}

pub(crate) fn neighbours(adjacency: &Value, id: u64) -> impl Iterator<Item = u64> + '_ {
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
}

/// Resolve a recognized pocket or slot's direction without projecting it
/// onto the current tool plane. Incomplete records have no implied direction.
pub fn pocket_floor(part: &Part, feature: &Value) -> Option<PocketFloor> {
    if !matches!(
        feature["family"].as_str(),
        Some("pockets" | "closed_pockets" | "open_pockets" | "slots" | "floored_slots")
    ) {
        return None;
    }
    let record = &feature["record"];
    let axis = |key: &str| ["x", "y", "z"].iter().position(|a| record[key] == *a);
    let (w, l) = (axis("width_axis")?, axis("long_axis")?);
    let sign = record["open_sign"].as_f64()?;
    if w == l || sign.abs() != 1. {
        return None;
    }
    let d = 3 - w - l;
    let mut outward = [0.; 3];
    outward[d] = sign;
    let level = record[if sign > 0. { "d_lo" } else { "d_hi" }].as_f64()?;
    let all = part.analysis["faces"].as_array()?;
    let members = feature["faces"]
        .as_array()?
        .iter()
        .filter_map(Value::as_u64);
    let faces = members
        .clone()
        .chain(members.flat_map(|id| neighbours(&part.mesh["face_adjacency"], id)))
        .filter(|&id| {
            let face = all
                .get(id as usize)
                .filter(|f| f["id"] == id)
                .or_else(|| all.iter().find(|f| f["id"] == id));
            face.and_then(|f| plane(f, outward))
                .is_some_and(|p| (p[d] - level).abs() <= 0.025)
        })
        .collect();
    Some(PocketFloor { outward, faces })
}
