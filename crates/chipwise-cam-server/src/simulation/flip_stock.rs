//! Measure final material in the automatic flip's cleanup scope.

use std::{collections::BTreeSet, sync::atomic::AtomicBool};

use chipwise_sim::{
    part::SurfaceHit,
    stock::{Region, Simulation},
};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Coverage {
    setup: String,
    tolerance_mm: f64,
    flip_leftover_max_mm: f64,
    remaining_max_mm: f64,
    predecessor_residual_mm3: f64,
}

pub(super) fn review(
    stock: &Simulation,
    setup: &Value,
    plan: &Value,
    tolerance: f64,
    canceled: &AtomicBool,
    issues: &mut Vec<Value>,
) -> Result<Coverage, String> {
    let setup_id = setup["id"].as_str().ok_or("Flip setup is missing an ID")?;
    let bottom_z = setup["part_bounds"]["max"][2]
        .as_f64()
        .ok_or("Flip setup is missing the nominal bottom plane")?;
    let candidate = &plan["flip_candidate"];
    let bottom_faces: BTreeSet<_> = face_ids(&candidate["bottom"]["face_ids"])
        .chain(face_ids(&candidate["underside_faces"]))
        .collect();
    let profile_faces: BTreeSet<_> = setup["operations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|op| op["kind"] == "outside_profile" && op["required_flip_cut"] == true)
        .flat_map(|op| face_ids(op.get("target_faces").unwrap_or(&op["faces"])))
        .collect();
    let profile_floor = setup["automatic_flip"]["profile_floor_z"].as_f64();
    if profile_floor.is_some() && profile_faces.is_empty() {
        return Err("Flip setup is missing lower outside profile faces".into());
    }

    let in_scope = |point: [f64; 3], hit: &SurfaceHit| {
        point[2] > bottom_z + 1e-6
            || bottom_faces.contains(&hit.face)
            || profile_floor
                .is_some_and(|floor| point[2] >= floor && profile_faces.contains(&hit.face))
    };
    let cleanup = stock.leftover_review_where(in_scope, |_, _| false, canceled)?;
    let earlier =
        stock.leftover_review_where(|point, hit| !in_scope(point, hit), |_, _| false, canceled)?;
    issues.extend(cleanup.regions.iter().map(|region| {
        finding(
            region,
            "flip_leftover",
            "error",
            "Excess stock remains in the automatic flip cleanup",
        )
    }));
    issues.extend(earlier.regions.iter().map(|region| {
        finding(
            region,
            "left",
            "warning",
            "Stock remaining from the first setup outside the automatic flip cleanup",
        )
    }));
    Ok(Coverage {
        setup: setup_id.to_owned(),
        tolerance_mm: tolerance,
        flip_leftover_max_mm: cleanup.max_mm,
        remaining_max_mm: stock.summary.leftover_max_mm,
        predecessor_residual_mm3: earlier.regions.iter().map(|region| region.volume_mm3).sum(),
    })
}

fn face_ids(value: &Value) -> impl Iterator<Item = usize> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|id| usize::try_from(id.as_u64()?).ok())
}

fn finding(region: &Region, kind: &str, severity: &str, message: &str) -> Value {
    let size: [f64; 3] = std::array::from_fn(|i| region.max[i] - region.min[i]);
    json!({
        "kind":kind, "severity":severity, "message":message, "regionDescription":message,
        "code":if kind == "left" { "predecessor_residual" } else { "flip_leftover" },
        "contact_body":"stock", "t":region.t,
        "xyz":region.location, "depth":region.max_mm, "volumeMm3":region.volume_mm3,
        "bounds":{"min":region.min,"max":region.max}, "regionSize":size,
    })
}
