use std::cell::OnceCell;

use chipwise_geom::{Point2, Vec3};
use serde_json::Value;

use crate::{OperationTargets, plan};

use super::{PickedBore, SurfaceTargets, selected_triangles};

const FACE_TOLERANCE: f64 = 0.025;

pub(super) fn selections(
    targets: &OperationTargets,
    surface: &SurfaceTargets<'_>,
) -> Result<Vec<PickedBore>, String> {
    let part = surface.part;
    let transform = plan::setup_transform(surface.setup)?;
    let setup_axis = vector(&surface.setup["rotation"][2]).ok_or("Missing roughing setup axis.")?;
    let stock_bottom = surface.setup["stock"]["min"][2]
        .as_f64()
        .ok_or("Missing roughing stock bottom.")?;
    let faces = &part.analysis["faces"];
    let adjacency = &part.mesh["face_adjacency"];
    let triangles = OnceCell::new();
    let mut picked = Vec::new();
    for feature in part.analysis["features"].as_array().into_iter().flatten() {
        if feature["family"] != "holes" {
            continue;
        }
        let Some(id) = feature["id"].as_str() else {
            continue;
        };
        let members: Vec<_> = feature["faces"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .collect();
        let feature_pick = targets.features.iter().any(|target| target == id);
        let member_pick = targets.faces.iter().any(|face| members.contains(face));
        if !feature_pick
            && !member_pick
            && !members
                .iter()
                .any(|&wall| neighbours(adjacency, wall).any(|face| targets.faces.contains(&face)))
        {
            continue;
        }

        let record = &feature["record"];
        let geometry_error = || format!("Bore {id} has incomplete cylindrical geometry.");
        let entry = plan::opposed::facing_entry(record, setup_axis.to_array());
        let axis = vector(&entry["axis"])
            .and_then(|axis| axis.try_normalize())
            .ok_or_else(geometry_error)?;
        let mouth = vector(&entry["location"]).ok_or_else(geometry_error)?;
        let along_z = axis.dot(setup_axis);
        let through = record["bottom"] == "through";
        let steps = plan::steps_of(entry)?;
        let obstructed_exit = record["exit_obstructions"]
            .as_array()
            .is_some_and(|exits| !exits.is_empty());
        let reversible =
            through && steps.is_empty() && record["csink"].is_null() && !obstructed_exit;
        if axis.cross(setup_axis).length() > 1e-5 || (along_z > 0.0 && !reversible) {
            if feature_pick || member_pick {
                return Err(format!(
                    "Bore {id} does not open along this setup's tool axis."
                ));
            }
            continue;
        }
        let diameter = record["diameter"].as_f64().ok_or_else(geometry_error)?;
        let depth = record["depth"].as_f64().ok_or_else(geometry_error)?;
        let [x, y, mut z] = transform(mouth.to_array());
        let centre = Point2::new(x, y);
        for (index, (diameter, depth)) in
            steps.iter().copied().chain([(diameter, depth)]).enumerate()
        {
            let end = z + depth * along_z;
            let top = z.max(end);
            let segment_bottom = z.min(end);
            let floor = segment_bottom;
            z = end;
            let radius = diameter / 2.0;
            if !radius.is_finite() || radius <= 0.0 || !floor.is_finite() || depth <= 0.0 {
                return Err(geometry_error());
            }
            let innermost = index == steps.len();
            let walls: Vec<_> = members
                .iter()
                .copied()
                .filter(|&id| {
                    let face = &faces[id as usize];
                    face["kind"] == "cylinder"
                        && face["radius"].as_f64().is_some_and(|r| {
                            (r - radius).abs() <= FACE_TOLERANCE
                                && plan::opposed::owns_wall(
                                    record,
                                    setup_axis.to_array(),
                                    id,
                                    2. * r,
                                )
                        })
                })
                .collect();
            let mut floors = Vec::new();
            let mut drill_points = Vec::new();
            for id in walls.iter().flat_map(|&wall| neighbours(adjacency, wall)) {
                let face = &faces[id as usize];
                if face["kind"] == "plane"
                    && vector(&face["direction"])
                        .is_some_and(|normal| normal.dot(setup_axis) >= 0.999_999)
                    && vector(&face["centroid"]).is_some_and(|at| {
                        let [x, y, z] = transform(at.to_array());
                        (z - floor).abs() <= FACE_TOLERANCE
                            && Point2::new(x, y).distance(centre) <= radius + FACE_TOLERANCE
                    })
                {
                    floors.push(id);
                } else if innermost
                    && record["bottom"] == "drill_point"
                    && face["kind"] == "cone"
                    && vector(&face["centroid"])
                        .is_some_and(|at| transform(at.to_array())[2] < floor)
                {
                    drill_points.push(id);
                }
            }
            let mut stage_faces = walls;
            stage_faces.extend(&floors);
            stage_faces.extend(drill_points);
            if !(feature_pick && index == 0)
                && !stage_faces.iter().any(|id| targets.faces.contains(id))
            {
                continue;
            }
            let through = through && innermost;
            let floor = if !through && !floors.is_empty() {
                // The recognition record rounds depth. Locate a flat floor from its
                // geometry so a zero bottom allowance still ends on the plane.
                selected_triangles(
                    &part.mesh["positions"],
                    &part.mesh["indices"],
                    &part.mesh["faces"],
                    &floors,
                )?
                .into_iter()
                .flatten()
                .map(|point| transform(point)[2])
                .reduce(f64::max)
                .unwrap_or(floor)
                .max(stock_bottom)
            } else if through && !obstructed_exit && floor > stock_bottom {
                let triangles = triangles.get_or_init(|| {
                    plan::mesh_triangles(&part.mesh).map(|triangles| {
                        triangles
                            .into_iter()
                            .map(|triangle| triangle.map(&transform))
                            .collect::<Vec<_>>()
                    })
                });
                let triangles = triangles.as_ref().map_err(Clone::clone)?;
                if plan::clear_below(triangles, (x, y), floor, radius)
                    .is_none_or(|clear| floor - stock_bottom <= clear - 0.2)
                {
                    stock_bottom
                } else {
                    floor
                }
            } else {
                floor.max(stock_bottom)
            };
            stage_faces.sort_unstable();
            stage_faces.dedup();
            let mouth_chain = if part.mesh.get("face_wires").is_some() {
                let incidence = surface
                    .edges
                    .get_or_init(|| part.edge_faces())
                    .as_ref()
                    .map_err(Clone::clone)?;
                let at_level = |level: f64| {
                    super::super::feature_chains::mouth_edges(
                        surface,
                        incidence,
                        &transform,
                        |owners| {
                            owners.iter().any(|&face| {
                                stage_faces.contains(&(face as u64))
                                    && faces[face]["kind"] == "cylinder"
                            })
                        },
                        |[px, py, pz]| {
                            (pz - level).abs() <= FACE_TOLERANCE
                                && (chipwise_trig::hypot(px - x, py - y) - radius).abs()
                                    <= FACE_TOLERANCE
                        },
                    )
                };
                Some(
                    at_level(top)
                        .or_else(|_| at_level(segment_bottom))
                        .map_err(|e| format!("Bore {id} has no complete end rim: {e}")),
                )
            } else {
                None
            };
            picked.push(PickedBore {
                centre,
                radius,
                floor,
                through,
                faces: stage_faces,
                mouth_chain,
            });
        }
    }
    Ok(picked)
}

fn neighbours(adjacency: &Value, face: u64) -> impl Iterator<Item = u64> {
    adjacency[face as usize]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["face"].as_str()?.strip_prefix("face-")?.parse().ok())
}

fn vector(value: &Value) -> Option<Vec3> {
    serde_json::from_value::<[f64; 3]>(value.clone())
        .ok()
        .map(Vec3::from_array)
        .filter(|vector| vector.is_finite())
}
