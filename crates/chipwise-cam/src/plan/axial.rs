//! Resolve holemaking sites in the active approach. A stage identifies the
//! physical wall and rims. The strategy supplies the cut made at that stage.

use super::*;
use crate::{
    AxialMode, AxialOrder, AxialSelection, AxialSite, AxialSpan, GeometryChain, Operation,
    OperationTargets, TargetFilter,
};
use serde::Serialize;
use std::collections::{BTreeSet, HashSet};

mod boss;

struct Candidate {
    site: AxialSite,
    group: Value,
    seed_faces: Vec<u64>,
    feature_seed: bool,
    rims: Vec<Rim>,
}

struct Rim {
    diameter: f64,
    levels: Vec<f64>,
    faces: Vec<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Omission {
    id: String,
    reason: OmissionReason,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum OmissionReason {
    MissingSeed,
    AmbiguousSeed,
    MissingExclusion,
    Inaccessible,
    UnsuitableCounterboreFace,
    UnrecognizedCounterboreWall,
    Occluded,
    OutsideContainment,
    Excluded,
}

#[derive(Default)]
struct SeedDiagnostics {
    inaccessible: HashSet<String>,
    counterbore_faces: HashMap<u64, OmissionReason>,
}

pub(crate) fn geometry(
    operation: &Operation,
    targets: &OperationTargets,
    part: &crate::Part,
    setup: &Value,
) -> Result<Value, String> {
    let method = crate::operation_targets::requested_hole_process(
        operation.kind,
        operation.method.as_deref(),
        operation.overrides.get("hole_method"),
    )?;
    let capabilities = strategy_targets::axial_capabilities(operation.kind, method)
        .ok_or("This toolpath does not accept holemaking geometry.")?;
    if !targets.stock_chains.is_empty()
        || targets.chain_source.is_some()
        || !targets.chain_uses.is_empty()
        || targets.open_closure.is_some()
        || targets.swarf.is_some()
    {
        return Err("Choose holemaking sites without unrelated toolpath targets.".into());
    }
    let scope = if let Some(filter) = &targets.filter {
        let preset = crate::spec::native_targets(operation.kind).feature_scope();
        if targets.axial.is_some()
            || !matches!(filter, TargetFilter::One(id) if preset.is_some_and(|scope| scope.as_str() == id))
        {
            return Err("Choose one holemaking selection mode.".into());
        }
        AxialSelection {
            mode: AxialMode::All,
            ..Default::default()
        }
    } else {
        AxialSelection::default()
    };
    let selection = targets.axial.as_ref().unwrap_or(&scope);
    if !capabilities.height_references
        && (selection.auto_merge
            || selection.top_reference.is_some()
            || selection.bottom_reference.is_some())
    {
        return Err("This cycle uses the selected feature's own cutting extent.".into());
    }
    let has_seeds = !targets.faces.is_empty()
        || !targets.features.is_empty()
        || !targets.face_references.is_empty()
        || !targets.edges.is_empty()
        || !targets.edge_references.is_empty()
        || !targets.chains.is_empty();
    if matches!(
        selection.mode,
        AxialMode::Points | AxialMode::DiameterRange | AxialMode::All
    ) && has_seeds
    {
        return Err("Choose manual picks, points, a diameter range, or the complete set.".into());
    }
    if selection.mode == AxialMode::Points {
        if !capabilities.points {
            return Err("Hole points require a drilling cycle.".into());
        }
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
    } else if matches!(selection.mode, AxialMode::Faces | AxialMode::SameDiameter) && !has_seeds {
        let mut geometry = output(Vec::new(), &[], selection, false);
        geometry["refusal"] = json!(if selection.mode == AxialMode::SameDiameter {
            "Pick a seed for Select Same Diameter."
        } else {
            "Pick a hole face or rim."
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
    let mut rims = targets.chains.clone();
    for edge in &targets.edges {
        let id = edge
            .parse::<usize>()
            .map_or_else(|_| edge.clone(), |slot| format!("edge-{slot}"));
        rims.push(part.geometry_chain(&[id], false)?);
    }
    for reference in &targets.edge_references {
        let slot = part
            .edge_slot(reference)
            .ok_or("A picked hole edge needs repair.")?;
        rims.push(part.geometry_chain(&[format!("edge-{slot}")], false)?);
    }
    let rim_picks = RimPicks::new(part, &cx.frames[name], &rims)?;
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
    if operation.kind == OpKind::Thread
        && let Some(boss) = boss::resolve(
            operation,
            part,
            &cx.frames[name],
            targets,
            selection,
            &references,
        )?
    {
        return Ok(output(
            vec![boss],
            &[],
            selection,
            operation.orientation.is_some(),
        ));
    }
    let mut candidates = Vec::new();
    let mut diagnostics = SeedDiagnostics::default();
    if operation.kind == OpKind::Counterbore {
        diagnostics.counterbore_faces = targets
            .faces
            .iter()
            .copied()
            .chain(references.iter().filter_map(|(_, slot)| *slot))
            .filter_map(|slot| {
                let face = faces.get(&slot)?;
                Some((slot, counterbore_face_issue(slot, face, all_features)))
            })
            .collect();
    }
    let openings = if operation.kind == OpKind::Spot {
        spot::Openings::new(cx.mesh, &faces, all_features, |p| cx.frames[name].point(p))
    } else {
        spot::Openings::default()
    };
    for feature in all_features
        .iter()
        .filter(|feature| feature["family"] == HOLE_FEATURE_FAMILY)
    {
        let id = feature["id"].as_str().ok_or("Missing hole identity.")?;
        let members = face_ids(feature);
        if selection.mode == AxialMode::Faces
            && rims.is_empty()
            && !capabilities.conical_faces
            && selection.exclude.is_empty()
            && !targets.features.iter().any(|seed| seed == id)
            && !targets.faces.iter().any(|face| members.contains(face))
            && !references
                .iter()
                .any(|(_, face)| face.is_some_and(|face| members.contains(&face)))
        {
            continue;
        }
        match hole_approach(feature, &cx, requested.get(id), true, false)? {
            Ok((_, hole, _)) => candidates.extend(stages(
                hole, feature, &cx, name, operation, selection, &openings,
            )?),
            Err(_) => {
                diagnostics.inaccessible.insert(id.to_owned());
                diagnostics
                    .inaccessible
                    .extend(members.into_iter().map(face_id));
            }
        }
    }
    let (mut selected, mut omissions) = select(
        candidates,
        targets,
        &references,
        &rim_picks,
        selection,
        tolerance,
        &diagnostics,
    );
    let refusal = if omissions.is_empty() {
        None
    } else if operation.kind == OpKind::Counterbore {
        Some(counterbore_refusal(&omissions))
    } else {
        Some("One or more selected hole references need repair in this setup.".to_owned())
    };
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
    if refusal.is_none() {
        specialize_threads(operation, &mut selected, selection)?;
    }
    if !targets.features.is_empty()
        && let Ok(incidence) = part.edge_faces()
    {
        let frame = &cx.frames[name];
        for candidate in &selected {
            if candidate
                .site
                .seed_ids
                .iter()
                .any(|seed| targets.features.contains(seed))
            {
                for chain in preview_rims(candidate, part, frame, &incidence) {
                    if !rims.contains(&chain) {
                        rims.push(chain);
                    }
                }
            }
        }
    }
    let mut geometry = output(
        selected,
        &omissions,
        selection,
        operation.orientation.is_some(),
    );
    if matches!(operation.kind, OpKind::Thread | OpKind::Tap) {
        publish_shared_thread_dimensions(&mut geometry);
    }
    if !rims.is_empty() {
        geometry["resolved_chains"] = json!(rims);
    }
    if let Some(refusal) = refusal {
        geometry["refusal"] = json!(refusal);
    } else if blocked_all {
        geometry["refusal"] = json!("The selected holes are blocked from this approach.");
    }
    Ok(geometry)
}

/// All regions retain their own cutting dimensions. The operation's name and
/// inspector can also report dimensions shared by every selected site.
fn publish_shared_thread_dimensions(geometry: &mut Value) {
    let Some(groups) = geometry["regions"].as_array() else {
        return;
    };
    let Some((first, remaining)) = groups.split_first() else {
        return;
    };
    let shared: serde_json::Map<_, _> = [
        "designation",
        "spec",
        "major",
        "pitch",
        "start_diameter",
        "thread_depth_mm",
    ]
    .into_iter()
    .filter_map(|key| {
        let value = first.get(key)?;
        remaining
            .iter()
            .all(|group| group.get(key) == Some(value))
            .then(|| (key.to_owned(), value.clone()))
    })
    .collect();
    geometry
        .as_object_mut()
        .expect("axial geometry")
        .extend(shared);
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

/// This classifies unresolved picks only. A cylindrical face or a hole
/// feature membership alone does not establish a safe counterbore stage.
fn counterbore_face_issue(slot: u64, face: &Value, features: &[Value]) -> OmissionReason {
    let Some(diameter) = face["radius"]
        .as_f64()
        .filter(|_| face["kind"] == "cylinder")
        .map(|radius| 2. * radius)
    else {
        return OmissionReason::UnsuitableCounterboreFace;
    };
    let mut wider_than_pilot = false;
    for feature in features.iter().filter(|feature| {
        feature["family"] == HOLE_FEATURE_FAMILY
            && feature["faces"]
                .as_array()
                .is_some_and(|faces| faces.iter().any(|face| face.as_u64() == Some(slot)))
    }) {
        let record = &feature["record"];
        if record["diameter"]
            .as_f64()
            .is_some_and(|pilot| diameter > pilot + LEVEL_EPS)
        {
            if [record, &record["reverse_entry"]].iter().any(|entry| {
                steps_of(entry).is_ok_and(|steps| {
                    steps
                        .iter()
                        .any(|(step, _)| (step - diameter).abs() <= LEVEL_EPS)
                })
            }) {
                return OmissionReason::UnsuitableCounterboreFace;
            }
            wider_than_pilot = true;
        }
    }
    if wider_than_pilot {
        OmissionReason::UnrecognizedCounterboreWall
    } else {
        OmissionReason::UnsuitableCounterboreFace
    }
}

fn counterbore_refusal(omissions: &[Omission]) -> String {
    use OmissionReason::*;
    let has = |reason| omissions.iter().any(|omission| omission.reason == reason);
    let mut messages = Vec::new();
    if has(MissingSeed) || has(MissingExclusion) {
        messages.push("One or more selected hole references need repair in this setup.");
    }
    if has(AmbiguousSeed) {
        messages.push("The selected reference matches multiple counterbore stages. Pick the wall or rim of the intended stage.");
    }
    if has(Inaccessible) {
        messages.push("The selected hole cannot be approached in this orientation. Align the tool with the hole axis from the larger opening.");
    }
    if has(UnsuitableCounterboreFace) {
        messages.push("The selected face does not identify a counterbore stage in this orientation. Pick the wall or rim of the larger bore.");
    }
    if has(UnrecognizedCounterboreWall) {
        messages.push("The selected wider wall has no recognized counterbore stage. For an interrupted seat with a planar floor, select the floor for Adaptive Roughing and Flat Finish in this orientation.");
    }
    messages.join(" ")
}

fn stages(
    hole: Hole,
    feature: &Value,
    cx: &Context<'_>,
    setup: &str,
    operation: &Operation,
    selection: &AxialSelection,
    openings: &spot::Openings<'_>,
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
    let mut walls = walls(&members, cx, setup);
    walls.retain(|wall| {
        opposed::owns_wall(
            &feature["record"],
            cx.frames[setup].rows[2],
            wall.id,
            wall.diameter,
        )
    });
    let mut pilot = hole_operations(std::slice::from_ref(&hole))
        .pop()
        .expect("one pilot");
    let pilot_diameter = hole.diameter;
    let kind = operation.kind;
    let nominal = kind == OpKind::Tap && operation.overrides.contains_key("tap_drill_mm");
    let threading = matches!(kind, OpKind::Thread | OpKind::Tap);
    let full_span =
        strategy_targets::axial_capabilities(kind, None).is_some_and(|cap| cap.height_references);
    let stage = |(diameter, top, bottom): (f64, f64, f64), group: Value, pilot: bool| {
        let mut segments = segments(&walls, diameter, bottom, top);
        // Recognition joins coaxial prongs only after checking each open gap.
        // One through site keeps that proven span. Its separate walls still
        // supply the actual selectable rims and removal geometry.
        let mut joined_rims = None;
        if pilot && feature["record"]["interrupted"] == true && segments.len() > 1 {
            joined_rims = Some(
                segments
                    .iter()
                    .map(|segment| Rim {
                        diameter,
                        levels: vec![segment.high, segment.low],
                        faces: segment.faces.clone(),
                    })
                    .collect(),
            );
            let mut faces: Vec<_> = segments
                .drain(..)
                .flat_map(|segment| segment.faces)
                .collect();
            faces.sort_unstable();
            segments.push(Segment {
                low: bottom,
                high: top,
                faces,
            });
        }
        let continuous = segments.len() == 1;
        segments
            .into_iter()
            .filter_map(|segment| {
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
                let top_z = if full_span && top_reference == AxialSpan::Hole {
                    whole_top
                } else {
                    top
                };
                let bottom_z = if full_span && selection.bottom_reference == Some(AxialSpan::Hole) {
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
                group["bore_top_z"] = json!(top);
                let mut seed_faces = walls;
                let mut match_segment = (diameter, top, bottom);
                let mut rims = joined_rims.take().unwrap_or_else(|| {
                    vec![Rim {
                        diameter,
                        levels: vec![top, bottom],
                        faces: seed_faces.clone(),
                    }]
                });
                if kind == OpKind::Counterbore {
                    group["kind"] = json!(kind);
                    group["floor_z"] = json!(bottom);
                }
                if kind == OpKind::Spot {
                    if pilot && top == hole.bore_top_z {
                        if let Some((rim_top, rim_diameter, _)) = hole.seat {
                            let faces =
                                seat_faces(cx, setup, center, diameter, top, rim_top, rim_diameter);
                            rims.push(Rim {
                                diameter: rim_diameter,
                                levels: vec![rim_top],
                                faces: faces.clone(),
                            });
                            seed_faces.extend(faces);
                            match_segment = (rim_diameter, rim_top, top);
                        }
                    } else {
                        group.as_object_mut()?.remove("seat");
                    }
                    group = openings.spots(&[group]).pop()?;
                }
                if threading {
                    if !pilot {
                        // The explicitly supplied tap-drill diameter is the
                        // pilot for a modeled major-diameter cylinder.
                        if !nominal {
                            return None;
                        }
                    } else if !nominal {
                        let thread = hole.thread.as_ref()?;
                        if thread["top_z"]
                            .as_f64()
                            .is_none_or(|z| (z - top).abs() > LEVEL_EPS)
                            || thread["bottom_z"]
                                .as_f64()
                                .is_none_or(|z| z < bottom - LEVEL_EPS)
                        {
                            return None;
                        }
                        group = thread_operations(std::slice::from_ref(&hole)).pop()?;
                    }
                }
                group["hole_faces"] = json!({(hole.feature.clone()): &seed_faces});
                let top_z = group["top_z"].as_f64()?;
                // These are the selected geometry's limits. The mounted
                // point and Heights determine the actual spot stroke.
                let bottom_z = group["bottom_z"].as_f64()?;
                Some(Candidate {
                    site: AxialSite {
                        id,
                        feature: Some(hole.feature.clone()),
                        faces: seed_faces.clone(),
                        center,
                        diameter: Some(match_segment.0),
                        segment_top_z: Some(match_segment.1),
                        segment_bottom_z: Some(match_segment.2),
                        hole_top_z: Some(whole_top.max(top_z)),
                        hole_bottom_z: Some(hole.bottom_z),
                        top_z,
                        bottom_z,
                        seed_ids: Vec::new(),
                    },
                    group,
                    seed_faces,
                    feature_seed: pilot || kind == OpKind::Counterbore,
                    rims,
                })
            })
            .collect::<Vec<_>>()
    };
    pilot["bore_top_z"] = json!(hole.bore_top_z);
    let mut stages = Vec::new();
    if kind != OpKind::Counterbore {
        stages = stage(
            (pilot_diameter, hole.bore_top_z, hole.bottom_z),
            pilot,
            true,
        );
    }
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

fn specialize_threads(
    operation: &Operation,
    selected: &mut [Candidate],
    selection: &AxialSelection,
) -> Result<(), String> {
    if operation.kind == OpKind::Tap {
        for candidate in selected
            .iter_mut()
            .filter(|candidate| !selection.exclude.contains(&candidate.site.id))
        {
            crate::operation_targets::apply_nominal_threads(
                operation,
                std::slice::from_mut(&mut candidate.group),
            )?;
            candidate.site.top_z = candidate.group["top_z"]
                .as_f64()
                .ok_or("Missing tap mouth.")?;
            candidate.site.bottom_z = candidate.group["bottom_z"]
                .as_f64()
                .ok_or("Missing tap bottom.")?;
        }
    } else if operation.kind == OpKind::Thread {
        for candidate in selected
            .iter_mut()
            .filter(|candidate| !selection.exclude.contains(&candidate.site.id))
        {
            crate::operation_targets::thread_dimensions(operation, &mut candidate.group)?;
            candidate.site.bottom_z = candidate.group["bottom_z"]
                .as_f64()
                .ok_or("Missing thread bottom.")?;
        }
        if let Some(first) = selected
            .iter()
            .find(|candidate| !selection.exclude.contains(&candidate.site.id))
            && selected
                .iter()
                .filter(|candidate| !selection.exclude.contains(&candidate.site.id))
                .any(|candidate| {
                    ["pitch", "major", "start_diameter"]
                        .iter()
                        .any(|key| candidate.group[*key] != first.group[*key])
                })
        {
            return Err("Select one thread size and pilot diameter per toolpath.".into());
        }
    }
    Ok(())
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

const RIM_TOLERANCE_MM: f64 = 0.025;

fn seat_faces(
    cx: &Context<'_>,
    setup: &str,
    center: [f64; 2],
    pilot_diameter: f64,
    pilot_top: f64,
    rim_top: f64,
    rim_diameter: f64,
) -> Vec<u64> {
    let height = rim_top - pilot_top;
    if height <= LEVEL_EPS {
        return Vec::new();
    }
    let mut faces = cx
        .all_features
        .iter()
        .filter(|feature| {
            matches!(
                feature["family"].as_str(),
                Some("countersinks" | HOLE_FEATURE_FAMILY)
            )
        })
        .flat_map(face_ids)
        .filter(|face| {
            if cx.faces.get(face).is_none_or(|face| face["kind"] != "cone") {
                return false;
            }
            let Some(points) = face_points(*face, cx, setup) else {
                return false;
            };
            points.clone().count() > 0
                && points.into_iter().all(|p| {
                    let along = p[2] - pilot_top;
                    let radius = pilot_diameter / 2.
                        + (rim_diameter - pilot_diameter) * along / (2. * height);
                    along >= -RIM_TOLERANCE_MM
                        && along <= height + RIM_TOLERANCE_MM
                        && (chipwise_trig::hypot(p[0] - center[0], p[1] - center[1]) - radius).abs()
                            <= RIM_TOLERANCE_MM
                })
        })
        .collect::<Vec<_>>();
    faces.sort_unstable();
    faces.dedup();
    faces
}

fn face_points<'a>(
    id: u64,
    cx: &'a Context<'_>,
    setup: &str,
) -> Option<impl Iterator<Item = &'a V3> + Clone> {
    let range = cx.mesh?["faces"].get(id as usize)?;
    let from = usize::try_from(range[0].as_u64()?).ok()?;
    let length = usize::try_from(range[1].as_u64()?).ok()?;
    Some(
        cx.frames[setup]
            .triangles(cx.triangles?)
            .get(from..from.checked_add(length)?)?
            .iter()
            .flatten(),
    )
}

#[derive(Default)]
struct RimPicks {
    picks: Vec<RimPick>,
}

struct RimPick {
    id: String,
    points: Vec<V3>,
    edges: Vec<Vec<usize>>,
    arc_centers: Vec<V3>,
}

impl RimPicks {
    fn new(part: &crate::Part, frame: &Frame, chains: &[GeometryChain]) -> Result<Self, String> {
        if chains.is_empty() {
            return Ok(Self::default());
        }
        let incidence = part.edge_faces()?;
        let mut picks = Vec::with_capacity(chains.len());
        for chain in chains {
            if chain.has_placement() || chain.has_extensions() {
                return Err("A hole rim cannot have an offset, cutter side, or extension.".into());
            }
            let points: Vec<_> = part
                .resolve_chain(chain)?
                .into_iter()
                .map(|p| frame.point(p))
                .collect();
            let z = points[0][2];
            if points.iter().any(|p| (p[2] - z).abs() > 0.001) {
                return Err(
                    "Pick a circular hole rim or arc normal to this setup's tool axis.".into(),
                );
            }
            let mut arc_centers = Vec::new();
            let edges = chain
                .edges
                .iter()
                .map(|edge| {
                    let id = edge
                        .strip_prefix("edge-")
                        .and_then(|slot| slot.parse::<usize>().ok())
                        .ok_or("Invalid hole rim edge.")?;
                    let owners = incidence
                        .get(id)
                        .ok_or("A hole rim edge has no source faces.")?;
                    if !chain.closed {
                        let center = crate::operation_targets::level_circle_center(part, id, |p| {
                            frame.point(p)
                        })
                        .filter(|center| (center[2] - z).abs() <= RIM_TOLERANCE_MM)
                        .ok_or(
                            "Pick a circular hole rim or arc normal to this setup's tool axis.",
                        )?;
                        arc_centers.push(center);
                    }
                    Ok(owners.clone())
                })
                .collect::<Result<Vec<_>, &str>>()?;
            picks.push(RimPick {
                id: chain.edges.join(", "),
                points,
                edges,
                arc_centers,
            });
        }
        Ok(Self { picks })
    }
}

impl RimPick {
    fn matches(&self, candidate: &Candidate) -> bool {
        let [x, y] = candidate.site.center;
        if self
            .arc_centers
            .iter()
            .any(|center| chipwise_trig::hypot(center[0] - x, center[1] - y) > RIM_TOLERANCE_MM)
        {
            return false;
        }
        candidate.rims.iter().any(|rim| {
            rim.levels
                .iter()
                .any(|z| (self.points[0][2] - z).abs() <= RIM_TOLERANCE_MM)
                && self.points.iter().all(|p| {
                    (chipwise_trig::hypot(p[0] - x, p[1] - y) - rim.diameter / 2.).abs()
                        <= RIM_TOLERANCE_MM
                })
                && self.edges.iter().all(|owners| {
                    owners
                        .iter()
                        .any(|owner| rim.faces.contains(&(*owner as u64)))
                })
        })
    }
}

fn preview_rims(
    candidate: &Candidate,
    part: &crate::Part,
    frame: &Frame,
    incidence: &[Vec<usize>],
) -> Vec<GeometryChain> {
    let [x, y] = candidate.site.center;
    let mut fallback = Vec::new();
    // Try the cutting mouth first (a Spot seat can own a larger mouth than
    // its pilot). An interrupted opening may have a closed rim at its exit.
    for rim in candidate.rims.iter().rev() {
        for &level in &rim.levels {
            let at = crate::operation_targets::feature_rims(
                part,
                incidence,
                &|p| frame.point(p),
                |owners| {
                    owners
                        .iter()
                        .any(|owner| rim.faces.contains(&(*owner as u64)))
                },
                |p| {
                    (p[2] - level).abs() <= RIM_TOLERANCE_MM
                        && (chipwise_trig::hypot(p[0] - x, p[1] - y) - rim.diameter / 2.).abs()
                            <= RIM_TOLERANCE_MM
                },
            )
            .unwrap_or_default();
            if at.iter().any(|chain| chain.closed) {
                return at;
            }
            if fallback.is_empty() {
                fallback = at;
            }
        }
    }
    fallback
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
            let (low, high) = face_points(id, cx, setup)?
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
    rims: &RimPicks,
    selection: &AxialSelection,
    tolerance: f64,
    diagnostics: &SeedDiagnostics,
) -> (Vec<Candidate>, Vec<Omission>) {
    let bad_seed = |id: String, picked: Option<u64>| {
        let face_issue = picked
            .and_then(|slot| diagnostics.counterbore_faces.get(&slot))
            .copied();
        let reason = if face_issue == Some(OmissionReason::UnrecognizedCounterboreWall) {
            OmissionReason::UnrecognizedCounterboreWall
        } else if diagnostics.inaccessible.contains(&id)
            || picked.is_some_and(|face| diagnostics.inaccessible.contains(&face_id(face)))
        {
            OmissionReason::Inaccessible
        } else {
            face_issue.unwrap_or(OmissionReason::MissingSeed)
        };
        Omission { id, reason }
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
            None => candidate.site.feature.as_deref() == Some(&id) && candidate.feature_seed,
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
    for rim in &rims.picks {
        let mut matches = candidates.iter().filter(|candidate| rim.matches(candidate));
        match (matches.next(), matches.next()) {
            (Some(candidate), None) => seeds.push((rim.id.clone(), candidate.site.clone())),
            (None, _) => omissions.push(bad_seed(rim.id.clone(), None)),
            _ => omissions.push(Omission {
                id: rim.id.clone(),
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
        AxialMode::All => matched.extend(candidates.into_iter().filter(|candidate| {
            candidate.feature_seed
                && !(candidate.group["optional_thread"] == true
                    && candidate.group["model_diameter"]
                        .as_f64()
                        .is_some_and(crate::thread_recognition::near_nominal_metric))
        })),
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
            feature_seed: false,
            rims: Vec::new(),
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
    });
    if selected.len() == 1 {
        let mut candidate = selected.pop().unwrap();
        candidate.group["axial_site"] = json!(candidate.site);
        candidate
            .group
            .as_object_mut()
            .expect("axial group")
            .append(geometry.as_object_mut().expect("axial selection"));
        geometry = candidate.group;
    } else {
        geometry["regions"] = json!(
            selected
                .into_iter()
                .map(|mut candidate| {
                    candidate.group["axial_site"] = json!(candidate.site);
                    candidate.group
                })
                .collect::<Vec<_>>()
        );
    }
    if indexed {
        geometry["index_chart"] = json!(true);
    }
    geometry
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DiameterRange;

    #[test]
    fn counterbore_distinguishes_unrecognized_walls_from_broken_face_references() {
        let mut part = crate::analyse_step(include_bytes!(
            "../../../../cam/fixtures/coupons/holes.step"
        ))
        .unwrap();
        let setup = json!({
            "id":"top", "rotation":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]],
            "origin_model":[0.,0.,0.], "stock":part.bbox,
        });
        let feature = part.analysis["features"]
            .as_array()
            .unwrap()
            .iter()
            .position(|feature| feature["record"]["cbore"].is_object())
            .unwrap();
        let record = &part.analysis["features"][feature]["record"];
        let diameter = record["cbore"]["diameter"].as_f64().unwrap();
        let wall = face_ids(&part.analysis["features"][feature])
            .into_iter()
            .find(|id| part.analysis["faces"][*id as usize]["radius"] == diameter / 2.)
            .unwrap();
        let reference = part.face_reference(wall as usize).unwrap();
        let floor = part.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|face| face["kind"] == "plane")
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        let operation = Operation::new(OpKind::Counterbore);
        let pick = |part: &crate::Part, faces, face_references| {
            geometry(
                &operation,
                &OperationTargets {
                    faces,
                    face_references,
                    ..Default::default()
                },
                part,
                &setup,
            )
            .unwrap()
        };
        let valid = pick(&part, vec![wall], Vec::new());
        assert_eq!(valid["diameter"], diameter, "{valid}");
        assert!(valid["refusal"].is_null(), "{valid}");
        let unsuitable = pick(&part, vec![floor], Vec::new());
        assert_eq!(
            unsuitable["axialOmissions"][0]["reason"],
            "unsuitableCounterboreFace"
        );

        // Preserve the wall and reference, but model recognition of only a
        // pilot from the far side, with no qualified enlargement.
        let record = &mut part.analysis["features"][feature]["record"];
        record["cbore"] = Value::Null;
        record["axis"] = json!([0., 0., 1.]);
        record["bottom"] = json!("unknown");
        let invalid = pick(&part, vec![u64::MAX], vec![reference]);
        assert_eq!(invalid["axialSites"], json!([]));
        assert_eq!(invalid["axialOmissions"][0]["reason"], "missingSeed");
        assert_eq!(
            invalid["axialOmissions"][1]["reason"],
            "unrecognizedCounterboreWall"
        );
        let refusal = invalid["refusal"].as_str().unwrap();
        assert!(
            refusal.contains("need repair") && refusal.contains("Flat Finish"),
            "{refusal}"
        );

        let intact_only = pick(&part, vec![wall], Vec::new());
        let refusal = intact_only["refusal"].as_str().unwrap();
        assert!(
            refusal.contains("planar floor") && !refusal.contains("repair"),
            "{refusal}"
        );
    }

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
            feature_seed: true,
            rims: Vec::new(),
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
                &RimPicks::default(),
                selection,
                0.01,
                &SeedDiagnostics::default(),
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
            &RimPicks::default(),
            &AxialSelection::default(),
            0.01,
            &SeedDiagnostics::default(),
        );
        assert!(matched.is_empty());
        assert!(matches!(omissions[0].reason, OmissionReason::AmbiguousSeed));
    }
}
