//! Measure final material in the automatic flip's cleanup scope.

use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    sync::atomic::AtomicBool,
};

use chipwise_cam::{Part, Planned};

use chipwise_sim::{
    part::SurfaceHit,
    stock::{FlipCleanupScope, Region, Simulation},
};
use serde::Serialize;
use serde_json::{Value, json};

use crate::geometry;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Coverage {
    setup: String,
    tolerance_mm: f64,
    flip_leftover_max_mm: f64,
    remaining_max_mm: f64,
    predecessor_residual_mm3: f64,
    predecessor_residual_regions: usize,
    predecessor_suppressed_mm3: f64,
}

pub(crate) fn cleanup_scope(setup: &Value, planned: &Planned) -> Result<FlipCleanupScope, String> {
    let bottom_z = setup["part_bounds"]["max"][2]
        .as_f64()
        .ok_or("Flip setup is missing the nominal bottom plane")?;
    let candidate = &planned.plan["flip_candidate"];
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

    Ok(FlipCleanupScope {
        bottom_z,
        bottom_faces,
        profile_floor_z: profile_floor,
        profile_faces,
    })
}

pub(super) fn review(
    stock: &Simulation,
    setup: &Value,
    part: &Part,
    planned: &Planned,
    canceled: &AtomicBool,
    issues: &mut Vec<Value>,
) -> Result<Coverage, String> {
    let setup_id = setup["id"].as_str().ok_or("Flip setup is missing an ID")?;
    let scope = cleanup_scope(setup, planned)?;
    let in_scope = |point, hit: &SurfaceHit| scope.contains(point, hit.face);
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
    let tolerance = planned.job.finish_tolerance_mm;
    let predecessor_residual_regions = earlier.regions.len();
    let predecessor_residual_mm3 = earlier
        .regions
        .iter()
        .map(|region| region.volume_mm3)
        .sum::<f64>();
    let features = feature_faces(part);
    let allowances = bore_allowances(planned, &setup["automatic_flip"]["predecessor"], &features);
    let additional = if allowances.is_empty() {
        earlier.regions
    } else {
        stock
            .leftover_review_where(
                |point, hit| !in_scope(point, hit),
                |_, hit| {
                    allowances.get(&hit.face).is_some_and(|allowance| {
                        let skin = if hit.normal[2].abs() >= 0.999 {
                            allowance.floor
                        } else {
                            allowance.wall
                        };
                        skin > 0.0 && hit.distance <= skin + tolerance
                    })
                },
                canceled,
            )?
            .regions
    };
    let reported_mm3 = additional
        .iter()
        .map(|region| region.volume_mm3)
        .sum::<f64>();
    let predecessor_suppressed_mm3 = (predecessor_residual_mm3 - reported_mm3).max(0.0);
    predecessor_warnings(stock, &features, additional, issues);
    Ok(Coverage {
        setup: setup_id.to_owned(),
        tolerance_mm: tolerance,
        flip_leftover_max_mm: cleanup.max_mm,
        remaining_max_mm: stock.summary.leftover_max_mm,
        predecessor_residual_mm3,
        predecessor_residual_regions,
        predecessor_suppressed_mm3,
    })
}

fn feature_faces(part: &Part) -> BTreeMap<usize, &str> {
    let mut features = BTreeMap::new();
    for (feature, _) in geometry::machining_features(part) {
        if let Some(id) = feature["id"].as_str() {
            for face in face_ids(&feature["faces"]) {
                features.entry(face).or_insert(id);
            }
        }
    }
    features
}

struct BoreAllowance<'a> {
    feature: Option<&'a str>,
    wall: f64,
    floor: f64,
}

fn bore_allowances<'a>(
    planned: &Planned,
    predecessor: &Value,
    features: &BTreeMap<usize, &'a str>,
) -> BTreeMap<usize, BoreAllowance<'a>> {
    let mut allowances = BTreeMap::<usize, BoreAllowance>::new();
    let Some(setup) = planned.plan["setups"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|setup| setup["id"] == *predecessor)
    else {
        return allowances;
    };
    for op in setup["operations"].as_array().into_iter().flatten() {
        if op["status"] != "planned" {
            continue;
        }
        if op["kind"] != "spot" && op["kind"] != "spot_drill" {
            // A subsequent cut on the same feature supersedes the roughing skin.
            allowances.retain(|face, allowance| {
                !face_ids(&op["target_faces"]).any(|target| target == *face)
                    && !allowance.feature.is_some_and(|feature| {
                        ["features", "target_features"].into_iter().any(|key| {
                            op[key]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .any(|id| id == feature)
                        })
                    })
            });
        }
        let params = &op["params"];
        let wall = params["radial_allowance_mm"]["value"]
            .as_f64()
            .unwrap_or_default();
        let floor = params["bottom_allowance_mm"]["value"]
            .as_f64()
            .unwrap_or_default();
        for bore in op["roughing_bores"].as_array().into_iter().flatten() {
            let feature = face_ids(&bore["faces"]).find_map(|face| features.get(&face).copied());
            for face in face_ids(&bore["faces"]) {
                allowances.insert(
                    face,
                    BoreAllowance {
                        feature,
                        wall,
                        floor: if bore["through"] == true { 0.0 } else { floor },
                    },
                );
            }
        }
    }
    allowances.retain(|_, allowance| allowance.wall > 0.0 || allowance.floor > 0.0);
    allowances
}

fn predecessor_warnings(
    stock: &Simulation,
    feature_by_face: &BTreeMap<usize, &str>,
    regions: Vec<Region>,
    issues: &mut Vec<Value>,
) {
    let mut groups = BTreeMap::<String, (Region, usize)>::new();
    for mut region in regions {
        let Some(hit) = stock.nearest_part_surface(region.location) else {
            issues.push(predecessor_finding(&region, None, 1));
            continue;
        };
        let feature = feature_by_face
            .get(&hit.face)
            .map_or_else(|| geometry::face_id(hit.face), |id| (*id).to_owned());
        match groups.entry(feature) {
            Entry::Vacant(entry) => {
                entry.insert((region, 1));
            }
            Entry::Occupied(mut entry) => {
                let (merged, count) = entry.get_mut();
                *count += 1;
                if region.max_mm > merged.max_mm {
                    std::mem::swap(merged, &mut region);
                }
                merged.volume_mm3 += region.volume_mm3;
                for i in 0..3 {
                    merged.min[i] = merged.min[i].min(region.min[i]);
                    merged.max[i] = merged.max[i].max(region.max[i]);
                }
            }
        }
    }
    issues.extend(
        groups
            .into_iter()
            .map(|(feature, (region, count))| predecessor_finding(&region, Some(&feature), count)),
    );
}

fn predecessor_finding(region: &Region, feature: Option<&str>, count: usize) -> Value {
    let mut issue = finding(
        region,
        "left",
        "warning",
        "Stock remaining from the first setup outside the automatic flip cleanup",
    );
    issue["feature"] = json!(feature);
    issue["regionCount"] = json!(count);
    issue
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
