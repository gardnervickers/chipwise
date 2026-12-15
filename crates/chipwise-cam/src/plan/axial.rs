//! Resolve drill selection against the active approach, independently of the
//! discovery templates and the tool chosen to cut the resulting sites.

use super::*;
use crate::{
    AxialMode, AxialOrder, AxialSelection, AxialSite, AxialSpan, Operation, OperationTargets,
};
use serde::Serialize;
use std::collections::{BTreeSet, HashSet};

struct Candidate {
    site: AxialSite,
    group: Value,
    seed_faces: Vec<u64>,
    pilot: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Omission {
    id: String,
    reason: OmissionReason,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
enum OmissionReason {
    MissingSeed,
    AmbiguousSeed,
    MissingExclusion,
    Inaccessible,
    Occluded,
    OutsideContainment,
    Excluded,
}

pub(crate) fn geometry(
    operation: &Operation,
    targets: &OperationTargets,
    part: &crate::Part,
    setup: &Value,
) -> Result<Value, String> {
    let selection = targets.axial.as_ref().expect("authored axial selection");
    if !crate::axial_selection(operation.kind)
        || crate::operation_targets::requested_hole_process(
            operation.kind,
            operation.method.as_deref(),
            operation.overrides.get("hole_method"),
        )? == Some("bore")
    {
        return Err("This toolpath does not accept Drill geometry.".into());
    }
    if targets.filter.is_some()
        || !targets.edges.is_empty()
        || !targets.edge_references.is_empty()
        || !targets.chains.is_empty()
        || !targets.stock_chains.is_empty()
        || targets.chain_source.is_some()
        || !targets.chain_uses.is_empty()
        || targets.open_closure.is_some()
        || targets.swarf.is_some()
    {
        return Err("Choose Drill geometry without other toolpath targets.".into());
    }
    let has_seeds = !targets.faces.is_empty()
        || !targets.features.is_empty()
        || !targets.face_references.is_empty();
    if matches!(selection.mode, AxialMode::Points | AxialMode::DiameterRange) && has_seeds {
        return Err("Clear the hole face picks before using points or a diameter range.".into());
    }
    if selection.mode == AxialMode::Points {
        if operation.orientation.is_some() {
            return Err("Hole points require the fixed-axis setup frame.".into());
        }
        if !selection.containment.is_empty() {
            return Err("Containment applies to hole-face selection.".into());
        }
        return points(selection);
    }
    if !selection.points.is_empty() {
        return Err("Clear the hole points before choosing hole faces.".into());
    }
    let tolerance = selection.tolerance_mm.unwrap_or(0.01);
    if !tolerance.is_finite() || tolerance < 0. {
        return Err("The hole matching tolerance must be finite and nonnegative.".into());
    }
    if selection.mode == AxialMode::DiameterRange {
        let range = selection
            .range
            .ok_or("Supply a minimum and maximum hole diameter.")?;
        if !range.min.is_finite()
            || !range.max.is_finite()
            || range.min < 0.
            || range.max <= 0.
            || range.min > range.max
        {
            return Err("The hole diameter range must run from a nonnegative minimum to a positive maximum.".into());
        }
    } else if !has_seeds {
        let mut geometry = output(Vec::new(), &[], selection, false);
        geometry["refusal"] = json!(if selection.mode == AxialMode::SameDiameter {
            "Pick a seed for Select Same Diameter."
        } else {
            "Pick a hole face."
        });
        return Ok(geometry);
    }

    if truthy(part.mesh.get("missing")) {
        return Err("Checking the selected hole requires a complete part mesh.".into());
    }
    let frame = setup_frame(setup)?;
    let triangles = mesh_triangles(&part.mesh)?;
    let bottom = frame
        .triangles(&triangles)
        .iter()
        .flatten()
        .map(|p| p[2])
        .fold(f64::INFINITY, f64::min);
    let name = setup["id"].as_str().unwrap_or_default();
    let faces: HashMap<_, _> = part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|face| Some((face["id"].as_u64()?, face)))
        .collect();
    let all_features = part.analysis["features"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let cx = Context {
        frames: &HashMap::from([(name, frame)]),
        preferred: &[name],
        triangles: Some(&triangles),
        deflection: part.mesh["deflection_mm"].as_f64().unwrap_or_default(),
        mesh: Some(&part.mesh),
        faces: &faces,
        part_faces: &HashMap::from([(name, bottom)]),
        all_features,
    };
    let requested = threads(&part.analysis, &mut Vec::new());
    let references: Vec<_> = targets
        .face_references
        .iter()
        .map(|reference| {
            (
                reference.to_string(),
                part.face_slot(reference).map(|slot| slot as u64),
            )
        })
        .collect();
    let mut candidates = Vec::new();
    let mut inaccessible = HashSet::new();
    for feature in all_features
        .iter()
        .filter(|feature| feature["family"] == HOLE_FEATURE_FAMILY)
    {
        let id = feature["id"].as_str().ok_or("Missing hole identity.")?;
        let members = face_ids(feature);
        if selection.mode == AxialMode::Faces
            && !targets.features.iter().any(|seed| seed == id)
            && !targets.faces.iter().any(|face| members.contains(face))
            && !references
                .iter()
                .any(|(_, face)| face.is_some_and(|face| members.contains(&face)))
        {
            continue;
        }
        match hole_approach(feature, &cx, requested.get(id), true, false)? {
            Ok((_, hole, _)) => candidates.extend(stages(hole, feature, &cx, name, selection)?),
            Err(_) => {
                inaccessible.insert(id.to_owned());
                inaccessible.extend(members.into_iter().map(face_id));
            }
        }
    }
    let (mut selected, mut omissions) = select(
        candidates,
        targets,
        &references,
        selection,
        tolerance,
        &inaccessible,
    );
    let unresolved = !omissions.is_empty();
    if !selection.containment.is_empty() {
        let boundary =
            crate::operation_targets::axial_boundary(part, setup, &selection.containment)?;
        selected.retain(|candidate| {
            let [x, y] = candidate.site.center;
            if boundary.signed_clearance(chipwise_geom::Point2::new(x, y)) >= -1e-6 {
                true
            } else {
                omissions.push(Omission {
                    id: candidate.site.id.clone(),
                    reason: OmissionReason::OutsideContainment,
                });
                false
            }
        });
    }
    if selection.check_occlusions.unwrap_or(true) {
        let mesh = cx.frames[name].triangles(&triangles);
        selected.retain(|candidate| {
            let [x, y] = candidate.site.center;
            let entry = [x, y, candidate.site.top_z];
            let radius = candidate.site.diameter.unwrap_or_default() / 2.;
            if blocked_mouth(mesh, entry, radius, cx.deflection) {
                omissions.push(Omission {
                    id: candidate.site.id.clone(),
                    reason: OmissionReason::Occluded,
                });
                false
            } else {
                true
            }
        });
    }
    let blocked_all = selected.is_empty()
        && omissions
            .iter()
            .any(|omission| matches!(omission.reason, OmissionReason::Occluded));
    let mut geometry = output(
        selected,
        &omissions,
        selection,
        operation.orientation.is_some(),
    );
    if unresolved {
        geometry["refusal"] =
            json!("One or more selected hole references need repair in this setup.");
    } else if blocked_all {
        geometry["refusal"] = json!("The selected holes are blocked from this approach.");
    }
    Ok(geometry)
}

fn face_ids(feature: &Value) -> Vec<u64> {
    feature["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .collect()
}

fn face_id(face: u64) -> String {
    format!("face-{face}")
}

fn stages(
    hole: Hole,
    feature: &Value,
    cx: &Context<'_>,
    setup: &str,
    selection: &AxialSelection,
) -> Result<Vec<Candidate>, String> {
    let center = serde_json::from_value::<[f64; 2]>(hole.center.clone())
        .map_err(|error| format!("Invalid hole center: {error}"))?;
    let whole_top = hole
        .seat
        .map_or(hole.top_z, |(rim, _, _)| rim.max(hole.top_z));
    let top_reference = selection.top_reference.unwrap_or(if selection.auto_merge {
        AxialSpan::Hole
    } else {
        AxialSpan::Segment
    });
    let members = face_ids(feature);
    let walls = walls(&members, cx, setup);
    let mut pilot = hole_operations(std::slice::from_ref(&hole))
        .pop()
        .expect("one pilot");
    let pilot_diameter = hole.diameter;
    let stage = |(diameter, top, bottom): (f64, f64, f64), group: Value, pilot: bool| {
        let segments = segments(&walls, diameter, bottom, top);
        let continuous = segments.len() == 1;
        segments
            .into_iter()
            .map(|segment| {
                let (top, bottom) = if continuous {
                    (top, bottom)
                } else {
                    (segment.high, segment.low)
                };
                let walls = segment.faces;
                // A disconnected span uses its source wall. A continuous pilot
                // retains its semantic identity across STEP reimport.
                let id = if pilot && continuous {
                    format!("{}/pilot", hole.feature)
                } else {
                    format!("{}/{}", hole.feature, face_id(walls[0]))
                };
                let top_z = if top_reference == AxialSpan::Hole {
                    whole_top
                } else {
                    top
                };
                let bottom_z = if selection.bottom_reference == Some(AxialSpan::Hole) {
                    hole.bottom_z
                } else {
                    bottom
                };
                let mut group = group.clone();
                if pilot && bottom > hole.bottom_z + LEVEL_EPS && bottom_z == bottom {
                    group["bottom"] = json!("flat");
                    group
                        .as_object_mut()
                        .expect("hole group")
                        .remove("tip_limit_z");
                    group
                        .as_object_mut()
                        .expect("hole group")
                        .remove("exit_clear_mm");
                }
                group["top_z"] = json!(top_z);
                group["bottom_z"] = json!(bottom_z);
                group["hole_faces"] = json!({(hole.feature.clone()): &walls});
                Candidate {
                    site: AxialSite {
                        id,
                        feature: Some(hole.feature.clone()),
                        faces: walls.clone(),
                        center,
                        diameter: Some(diameter),
                        segment_top_z: Some(top),
                        segment_bottom_z: Some(bottom),
                        hole_top_z: Some(whole_top),
                        hole_bottom_z: Some(hole.bottom_z),
                        top_z,
                        bottom_z,
                        seed_ids: Vec::new(),
                    },
                    group,
                    seed_faces: walls,
                    pilot,
                }
            })
            .collect::<Vec<_>>()
    };
    pilot["bore_top_z"] = json!(hole.bore_top_z);
    let mut stages = stage(
        (pilot_diameter, hole.bore_top_z, hole.bottom_z),
        pilot,
        true,
    );
    stages.extend(hole.enlargements.iter().flat_map(|&(d, top, bottom)| {
        stage(
            (d, top, bottom),
            json!({
                "kind": strategy_targets::HOLES, "diameter": d, "bottom": "flat", "bore_top_z": top,
                "centers": [center], "features": [&hole.feature]
            }),
            false,
        )
    }));
    Ok(stages)
}

struct Segment {
    low: f64,
    high: f64,
    faces: Vec<u64>,
}

fn segments(walls: &[Wall], diameter: f64, low: f64, high: f64) -> Vec<Segment> {
    let mut members: Vec<_> = walls
        .iter()
        .filter(|wall| wall.in_stage(diameter, low, high))
        .collect();
    members.sort_by(|a, b| a.low.total_cmp(&b.low));
    let mut segments: Vec<Segment> = Vec::new();
    for wall in members {
        if let Some(segment) = segments
            .last_mut()
            .filter(|segment| wall.low <= segment.high + LEVEL_EPS)
        {
            segment.high = segment.high.max(wall.high);
            segment.faces.push(wall.id);
        } else {
            segments.push(Segment {
                low: wall.low,
                high: wall.high,
                faces: vec![wall.id],
            });
        }
    }
    for segment in &mut segments {
        segment.faces.sort_unstable();
    }
    segments.reverse();
    segments
}

struct Wall {
    id: u64,
    diameter: f64,
    low: f64,
    high: f64,
}

impl Wall {
    fn in_stage(&self, diameter: f64, low: f64, high: f64) -> bool {
        // Recognized stage lengths are rounded. Demand positive interior
        // overlap as well as containment to keep adjacent stages distinct.
        (self.diameter - diameter).abs() <= LEVEL_EPS
            && self.low >= low - LEVEL_EPS
            && self.high <= high + LEVEL_EPS
            && self.high.min(high) - self.low.max(low) > LEVEL_EPS
    }
}

fn walls(members: &[u64], cx: &Context<'_>, setup: &str) -> Vec<Wall> {
    members
        .iter()
        .filter_map(|&id| {
            let face = cx.faces.get(&id)?;
            if face["kind"] != "cylinder" {
                return None;
            }
            let diameter = face["radius"].as_f64()? * 2.;
            let range = cx.mesh?["faces"].get(id as usize)?;
            let from = usize::try_from(range[0].as_u64()?).ok()?;
            let length = usize::try_from(range[1].as_u64()?).ok()?;
            let triangles = cx.frames[setup].triangles(cx.triangles?);
            let (low, high) = triangles
                .get(from..from.checked_add(length)?)?
                .iter()
                .flatten()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                    (lo.min(p[2]), hi.max(p[2]))
                });
            (high > low).then_some(Wall {
                id,
                diameter,
                low,
                high,
            })
        })
        .collect()
}

fn select(
    mut candidates: Vec<Candidate>,
    targets: &OperationTargets,
    references: &[(String, Option<u64>)],
    selection: &AxialSelection,
    tolerance: f64,
    inaccessible: &HashSet<String>,
) -> (Vec<Candidate>, Vec<Omission>) {
    let bad_seed = |id: String, picked: Option<u64>| Omission {
        reason: if inaccessible.contains(&id)
            || picked.is_some_and(|face| inaccessible.contains(&face_id(face)))
        {
            OmissionReason::Inaccessible
        } else {
            OmissionReason::MissingSeed
        },
        id,
    };
    let mut omissions: Vec<_> = selection
        .exclude
        .iter()
        .filter(|id| !candidates.iter().any(|candidate| candidate.site.id == **id))
        .map(|id| Omission {
            id: id.clone(),
            reason: OmissionReason::MissingExclusion,
        })
        .collect();
    omissions.extend(
        references
            .iter()
            .filter(|(_, face)| face.is_none())
            .map(|(id, _)| bad_seed(id.clone(), None)),
    );
    let mut seeds = Vec::new();
    for (id, picked) in targets
        .features
        .iter()
        .map(|id| (id.clone(), None))
        .chain(
            targets
                .faces
                .iter()
                .map(|&face| (face_id(face), Some(face))),
        )
        .chain(
            references
                .iter()
                .filter_map(|(id, face)| Some((id.clone(), Some((*face)?)))),
        )
    {
        let mut matches = candidates.iter().filter(|candidate| match picked {
            Some(face) => candidate.seed_faces.contains(&face),
            None => candidate.site.feature.as_deref() == Some(&id) && candidate.pilot,
        });
        match (matches.next(), matches.next()) {
            (Some(candidate), None) => seeds.push((id, candidate.site.clone())),
            (None, _) => omissions.push(bad_seed(id, picked)),
            _ => omissions.push(Omission {
                id,
                reason: OmissionReason::AmbiguousSeed,
            }),
        }
    }
    let mut matched = Vec::new();
    if matches!(selection.mode, AxialMode::Faces | AxialMode::SameDiameter) {
        for (_, seed) in &seeds {
            if let Some(i) = candidates
                .iter()
                .position(|candidate| candidate.site.id == seed.id)
            {
                matched.push(candidates.remove(i));
            }
        }
    }
    match selection.mode {
        AxialMode::SameDiameter => {
            matched.extend(candidates);
            matched.retain_mut(|candidate| {
                candidate.site.seed_ids = seeds
                    .iter()
                    .filter(|(_, seed)| matches(seed, &candidate.site, selection, tolerance))
                    .map(|(id, _)| id.clone())
                    .collect();
                !candidate.site.seed_ids.is_empty()
            });
        }
        AxialMode::Faces => {
            for candidate in &mut matched {
                candidate.site.seed_ids = seeds
                    .iter()
                    .filter(|(_, seed)| seed.id == candidate.site.id)
                    .map(|(id, _)| id.clone())
                    .collect();
            }
        }
        AxialMode::DiameterRange => {
            let range = selection.range.expect("validated range");
            matched.extend(candidates.into_iter().filter(|candidate| {
                candidate
                    .site
                    .diameter
                    .is_some_and(|d| (range.min..=range.max).contains(&d))
            }));
        }
        AxialMode::Points => unreachable!("points have no model candidates"),
    }
    (matched, omissions)
}

fn matches(
    seed: &AxialSite,
    candidate: &AxialSite,
    selection: &AxialSelection,
    tolerance: f64,
) -> bool {
    let depth = |site: &AxialSite| Some(site.segment_top_z? - site.segment_bottom_z?);
    let near = |left: Option<f64>, right: Option<f64>| {
        left.zip(right)
            .is_some_and(|(a, b)| (a - b).abs() <= tolerance)
    };
    near(seed.diameter, candidate.diameter)
        && (!selection.same_depth || near(depth(seed), depth(candidate)))
        && (!selection.same_top || near(seed.segment_top_z, candidate.segment_top_z))
}

fn order(candidates: &mut [Candidate], selection: &AxialSelection) {
    let [x, y] = [0, 1];
    let distance = |point: [f64; 2], origin: [f64; 2]| {
        chipwise_trig::hypot(point[x] - origin[x], point[y] - origin[y])
    };
    match selection.order {
        AxialOrder::Selection => {}
        AxialOrder::X => candidates.sort_by(|a, b| a.site.center[x].total_cmp(&b.site.center[x])),
        AxialOrder::Y => candidates.sort_by(|a, b| a.site.center[y].total_cmp(&b.site.center[y])),
        AxialOrder::InsideOut => {
            if !candidates.is_empty() {
                let n = candidates.len() as f64;
                let centroid = candidates.iter().fold([0.; 2], |[x, y], c| {
                    [x + c.site.center[0] / n, y + c.site.center[1] / n]
                });
                candidates.sort_by(|a, b| {
                    distance(a.site.center, centroid).total_cmp(&distance(b.site.center, centroid))
                });
            }
        }
        AxialOrder::ShortestDistance => {
            // Deterministic nearest-neighbor visits, starting at the first selected site.
            for index in 1..candidates.len() {
                let origin = candidates[index - 1].site.center;
                let next = candidates[index..]
                    .iter()
                    .enumerate()
                    .min_by(|(_, a), (_, b)| {
                        distance(a.site.center, origin).total_cmp(&distance(b.site.center, origin))
                    })
                    .map_or(index, |(i, _)| i + index);
                candidates[index..=next].rotate_right(1);
            }
        }
    }
    if selection.reverse {
        candidates.reverse();
    }
}

fn points(selection: &AxialSelection) -> Result<Value, String> {
    let mut ids = HashSet::new();
    let candidates = selection.points.iter().map(|point| {
        let [x,y,top] = point.position;
        if point.id.trim().is_empty() || !ids.insert(&point.id) {
            return Err("Drill points need unique nonempty IDs.");
        }
        if !point.position.into_iter().all(f64::is_finite) || !point.bottom_z.is_finite() || point.bottom_z >= top {
            return Err("A drill point needs finite coordinates and a tip bottom below its start.");
        }
        Ok(Candidate {
            site: AxialSite {
                id: point.id.clone(), feature: None, faces: Vec::new(), center: [x,y], diameter: None,
                segment_top_z: None, segment_bottom_z: None, hole_top_z: None, hole_bottom_z: None,
                top_z:top, bottom_z:point.bottom_z, seed_ids: vec![point.id.clone()],
            },
            group: json!({"kind": strategy_targets::HOLES, "centers": [[x,y]], "top_z": top, "bottom_z": point.bottom_z, "point_bottom_z": point.bottom_z}),
            seed_faces: Vec::new(),
            pilot: false,
        })
    }).collect::<Result<Vec<_>,_>>()?;
    if candidates.is_empty() {
        return Err("Add a drill point with a tip bottom height.".into());
    }
    Ok(output(candidates, &[], selection, false))
}

fn output(
    mut selected: Vec<Candidate>,
    omissions: &[Omission],
    selection: &AxialSelection,
    indexed: bool,
) -> Value {
    let mut excluded = Vec::new();
    selected.retain(|candidate| {
        if selection.exclude.contains(&candidate.site.id) {
            excluded.push(Omission {
                id: candidate.site.id.clone(),
                reason: OmissionReason::Excluded,
            });
            false
        } else {
            true
        }
    });
    order(&mut selected, selection);
    let mut geometry = json!({
        "centers": selected.iter().map(|candidate| candidate.site.center).collect::<Vec<_>>(),
        "features": selected.iter().filter_map(|candidate| candidate.site.feature.as_ref()).collect::<Vec<_>>(),
        "target_faces": selected.iter().flat_map(|candidate| &candidate.site.faces).copied().collect::<BTreeSet<_>>(),
        "axialSites": selected.iter().map(|candidate| &candidate.site).collect::<Vec<_>>(),
        "axialOmissions": omissions.iter().chain(&excluded).collect::<Vec<_>>(),
        "regions": selected.into_iter().map(|mut candidate| {
            candidate.group["axial_site"] = json!(candidate.site);
            candidate.group
        }).collect::<Vec<_>>(),
    });
    if indexed {
        geometry["index_chart"] = json!(true);
    }
    geometry
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DiameterRange;

    fn candidate(id: &str, face: u64, diameter: f64, top: f64, bottom: f64) -> Candidate {
        Candidate {
            site: AxialSite {
                id: format!("{id}/pilot"),
                feature: Some(id.to_owned()),
                faces: vec![face],
                center: [face as f64, 0.],
                diameter: Some(diameter),
                segment_top_z: Some(top),
                segment_bottom_z: Some(bottom),
                hole_top_z: Some(0.),
                hole_bottom_z: Some(bottom),
                top_z: top,
                bottom_z: bottom,
                seed_ids: Vec::new(),
            },
            group: Value::Null,
            seed_faces: vec![face],
            pilot: true,
        }
    }

    #[test]
    fn matching_filters_compare_independent_segment_values_and_follow_the_seed() {
        let mut selection = AxialSelection {
            mode: AxialMode::SameDiameter,
            ..Default::default()
        };
        let mut targets = OperationTargets {
            faces: vec![1],
            ..Default::default()
        };
        let resolve = |selection: &AxialSelection, targets: &OperationTargets, diameter| {
            let a = candidate("A", 1, diameter, -4., -16.);
            let b = candidate("B", 2, 6., -2., -14.);
            let c = candidate("C", 3, 6., -4., -13.);
            let d = candidate("D", 4, 8., -4., -16.);
            let (matches, omitted) = select(
                vec![a, b, c, d],
                targets,
                &[],
                selection,
                0.01,
                &HashSet::new(),
            );
            assert!(omitted.is_empty());
            matches
                .into_iter()
                .map(|candidate| candidate.site.feature.unwrap())
                .collect::<Vec<_>>()
        };
        for (depth, top, expected) in [
            (false, false, vec!["A", "B", "C"]),
            (true, false, vec!["A", "B"]),
            (false, true, vec!["A", "C"]),
            (true, true, vec!["A"]),
        ] {
            selection.same_depth = depth;
            selection.same_top = top;
            assert_eq!(resolve(&selection, &targets, 6.), expected);
        }
        assert_eq!(resolve(&selection, &targets, 8.), ["A", "D"]);
        selection.mode = AxialMode::DiameterRange;
        selection.range = Some(DiameterRange { min: 6., max: 6. });
        targets.faces.clear();
        assert_eq!(resolve(&selection, &targets, 8.), ["B", "C"]);
    }

    #[test]
    fn disjoint_equal_diameter_walls_keep_face_identity_and_refuse_ambiguous_feature_seed() {
        let walls = [
            Wall {
                id: 1,
                diameter: 6.,
                low: -16.,
                high: -12.,
            },
            Wall {
                id: 2,
                diameter: 6.,
                low: -8.,
                high: -4.,
            },
            Wall {
                id: 3,
                diameter: 6.,
                low: -8.,
                high: -4.,
            },
            Wall {
                id: 4,
                diameter: 8.,
                low: -4.,
                high: 0.,
            },
        ];
        let bands = segments(&walls, 6., -16., -4.);
        assert_eq!(bands.len(), 2);
        assert_eq!(bands[0].faces, [2, 3]);
        assert_eq!(bands[1].faces, [1]);
        let sites = || {
            vec![
                candidate("A", 1, 6., -12., -16.),
                candidate("A", 2, 6., -4., -8.),
            ]
        };
        let target = OperationTargets {
            features: vec!["A".into()],
            ..Default::default()
        };
        let (matched, omissions) = select(
            sites(),
            &target,
            &[],
            &AxialSelection::default(),
            0.01,
            &HashSet::new(),
        );
        assert!(matched.is_empty());
        assert!(matches!(omissions[0].reason, OmissionReason::AmbiguousSeed));
    }
}
