//! Alternate entry for explicit picks only. Use the same hole and approach
//! qualification as setup discovery, restricted to this one tool direction.

use super::*;

// A feature can name several diameters. A wall pick identifies only its
// own stage, including the model diameter behind a smaller thread pilot.
pub(super) fn walls(
    feature: &Value,
    faces: &HashMap<u64, &Value>,
    op: &Value,
    tool_axis: V3,
) -> Vec<u64> {
    let diameter = if op["kind"] == strategy_targets::HOLES
        || op["kind"] == strategy_targets::COUNTERBORE_KIND
    {
        op["thread"]["model_diameter"]
            .as_f64()
            .or_else(|| op["diameter"].as_f64())
    } else {
        None
    };
    feature["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .filter(|i| {
            faces.get(i).is_some_and(|f| {
                f["kind"] == "cylinder"
                    && diameter.is_none_or(|d| {
                        f["radius"].as_f64().is_some_and(|r| {
                            (2. * r - d).abs() <= LEVEL_EPS
                                && opposed::owns_wall(&feature["record"], tool_axis, *i, 2. * r)
                        })
                    })
            })
        })
        .collect()
}

pub(super) fn bind_walls(
    ops: &mut [Value],
    features: &HashMap<&str, &Value>,
    faces: &HashMap<u64, &Value>,
    tool_axis: V3,
) {
    for op in ops {
        op["hole_faces"] = Value::Object(
            op["features"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter_map(|id| {
                    Some((
                        id.to_owned(),
                        json!(walls(features.get(id)?, faces, op, tool_axis)),
                    ))
                })
                .collect(),
        );
    }
}

/// Resolve selected counterbore stages in this frame, irrespective of which
/// setup owns the suggested pilot operation.
pub(crate) fn picked_seats(
    part: &crate::Part,
    setup: &Value,
    picked: &std::collections::BTreeSet<usize>,
) -> Result<Vec<Value>, String> {
    let mut candidates = Vec::new();
    for feature in part.analysis["features"].as_array().into_iter().flatten() {
        if feature["family"] != HOLE_FEATURE_FAMILY {
            continue;
        }
        let touched = feature["faces"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .any(|id| picked.contains(&(id as usize)));
        if touched
            && (!steps_of(&feature["record"])?.is_empty()
                || feature["record"]["reverse_entry"].is_object())
        {
            candidates.push(feature);
        }
    }
    if candidates.is_empty() {
        return Ok(vec![]);
    }
    in_setup(part, setup, &candidates)
}

fn in_setup(
    part: &crate::Part,
    setup: &Value,
    candidates: &[&Value],
) -> Result<Vec<Value>, String> {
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
    let cx = Context {
        frames: &HashMap::from([(name, frame)]),
        preferred: &[name],
        triangles: Some(&triangles),
        deflection: part.mesh["deflection_mm"].as_f64().unwrap_or_default(),
        mesh: Some(&part.mesh),
        faces: &faces,
        part_faces: &HashMap::from([(name, bottom)]),
        all_features: part.analysis["features"]
            .as_array()
            .map_or(&[], Vec::as_slice),
    };
    let requested = threads(&part.analysis, &mut Vec::new());
    let mut holes = Vec::new();
    let mut features = HashMap::new();
    for &feature in candidates {
        let id = feature["id"].as_str().ok_or("Missing hole identity.")?;
        let (_, hole, _) = hole_geometry(feature, &cx, requested.get(id), false)??;
        features.insert(id, feature);
        holes.push(hole);
    }
    let mut extra = counterbore_operations(&holes);
    bind_walls(&mut extra, &features, &faces, cx.frames[name].rows[2]);
    Ok(extra)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Operation, OperationTargets, analyse_step,
        operation_targets::{SurfaceTargets, geometry},
    };

    #[test]
    fn explicit_exit_pick_keeps_the_pilot_and_does_not_repeat_the_seat() {
        let mut part = analyse_step(include_bytes!(
            "../../../../cam/fixtures/coupons/bores.step"
        ))
        .unwrap();
        let setup = json!({"id":"rear","rotation":[[1,0,0],[0,-1,0],[0,0,-1]],
            "origin_model":[0,0,0],"stock":{"min":[-22,-15,-12],"max":[22,15,0]}});
        let bore = part.analysis["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["record"]["cbore"].is_object())
            .unwrap();
        let id = bore["id"].as_str().unwrap();
        let wall = |radius: f64| {
            bore["faces"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_u64)
                .find(|&i| part.analysis["faces"][i as usize]["radius"] == radius)
                .unwrap()
        };
        let surface = SurfaceTargets::new(&part, &setup);
        let pick = |kind, targets: Value| {
            geometry(
                &Operation {
                    targets: Some(serde_json::from_value::<OperationTargets>(targets).unwrap()),
                    ..Operation::new(kind)
                },
                &[],
                &surface,
            )
        };
        assert_eq!(
            pick(OpKind::Holes, json!({})).unwrap()["centers"],
            json!([])
        );
        for target in [json!({"features":[id]}), json!({"faces":[wall(3.)]})] {
            let pilot = pick(OpKind::Holes, target).unwrap();
            assert_eq!(pilot["centers"], json!([[11., 0.]]));
            assert_eq!(pilot["diameter"], 6.);
            assert_eq!(pilot["top_z"], 0.);
            assert_eq!(pilot["bottom_z"], -8.);
        }
        assert!(pick(OpKind::Holes, json!({"faces":[wall(7.)]})).unwrap()["refusal"].is_string());
        assert!(
            pick(OpKind::Counterbore, json!({"features":[id]})).unwrap()["refusal"].is_string()
        );

        let front = json!({"id":"front","rotation":[[1,0,0],[0,1,0],[0,0,1]],
            "origin_model":[0,0,0],"stock":{"min":[-22,-15,0],"max":[22,15,12]}});
        let front_templates = holes_along_axis(&part, &front).unwrap();
        let front_pick = |kind, face| {
            geometry(
                &Operation {
                    targets: Some(OperationTargets {
                        faces: vec![face],
                        ..Default::default()
                    }),
                    ..Operation::new(kind)
                },
                &front_templates,
                &SurfaceTargets::new(&part, &front),
            )
        };
        assert_eq!(front_pick(OpKind::Holes, wall(3.)).unwrap()["diameter"], 6.);
        assert_eq!(
            front_pick(OpKind::Counterbore, wall(7.)).unwrap()["diameter"],
            14.
        );
        assert!(front_pick(OpKind::Counterbore, wall(3.)).unwrap()["refusal"].is_string());
        assert_eq!(
            front_pick(OpKind::Holes, wall(7.)).unwrap()["diameter"],
            14.
        );

        // Put a web beyond the pilot exit. The front approach stays
        // available but the selected rear approach is obstructed.
        let target = OperationTargets {
            features: vec![id.to_owned()],
            ..Default::default()
        };
        let positions = part.mesh["positions"].as_array_mut().unwrap();
        let start = positions.len() / 3;
        positions.extend([6., -5., -1., 16., -5., -1., 11., 5., -1.].map(Value::from));
        part.mesh["indices"]
            .as_array_mut()
            .unwrap()
            .extend((start..start + 3).map(Value::from));
        let selected = Operation {
            targets: Some(target),
            ..Operation::new(OpKind::Holes)
        };
        let rear = geometry(&selected, &[], &SurfaceTargets::new(&part, &setup)).unwrap();
        assert_eq!(rear["axialOmissions"][0]["reason"], "occluded");
        assert!(rear["refusal"].is_string());
        let pilot = geometry(&selected, &[], &SurfaceTargets::new(&part, &front)).unwrap();
        assert_eq!(pilot["bore_top_z"], 8.);
        assert_eq!(pilot["bottom_z"], 0.);
        assert_eq!(pilot["exit_clear_mm"], 1.);
    }

    #[test]
    fn a_flared_entry_chord_does_not_hide_a_real_lip_or_bridge() {
        let at = [0., 0., 0.];
        let entry = [[2., 0., 0.], [1.96, 0.4, 0.], [2.3, 0., 0.3]];
        assert!(!blocked_mouth(&[entry], at, 2., 0.04));
        let above = entry.map(|[x, y, z]| [x, y, z + 1.]);
        assert!(blocked_mouth(&[above], at, 2., 0.04));
        let lip = [[2., 0., 0.], [1.99, 0., 0.1], [2.3, 0., 0.3]];
        assert!(blocked_mouth(&[entry, lip], at, 2., 0.04));
        let bridge = [[-3., -2., 0.5], [3., -2., 0.5], [0., 3., 0.5]];
        assert!(blocked_mouth(&[entry, bridge], at, 2., 0.04));
    }
}
