//! Convert each kind of STEP trace pick to directed model-space strokes.

mod projection;

use std::collections::HashSet;

use serde_json::{Value, json};

use super::{SurfaceTargets, feature_chains, guide_chains::tangential_extension};
use crate::{GeometryChain, Operation, OperationTargets, plan, spec::OpKind};

pub(super) fn geometry(
    operation: &Operation,
    templates: &[Value],
    surface: &SurfaceTargets<'_>,
) -> Result<Value, String> {
    let targets = operation.targets.as_ref().ok_or("No edges picked.")?;
    let mut chains = targets.chains.clone();
    let mut used: HashSet<_> = chains
        .iter()
        .flat_map(|chain| chain.edges.iter().cloned())
        .collect();
    let new_picks = |ids: &[String], used: &mut HashSet<String>| {
        ids.iter()
            .map(|id| format!("edge-{}", id.strip_prefix("edge-").unwrap_or(id)))
            .filter(|id| used.insert(id.clone()))
            .collect::<Vec<_>>()
    };

    let face_picks = OperationTargets {
        faces: targets.faces.clone(),
        features: targets.features.clone(),
        filter: targets.filter.clone(),
        ..Default::default()
    };
    let faces = surface.faces(&face_picks, &OpKind::Trace.spec().targets)?;
    let projected = crate::spec::params::TRACE_DEPTH_FROM
        .get(&operation.overrides)
        .and_then(Value::as_str)
        == Some("surface");
    if !projected && !targets.trace_guide.is_empty() {
        return Err(
            "An XY trace guide requires Project onto faces. Restore it or remove the guide.".into(),
        );
    }
    if projected && (!targets.features.is_empty() || targets.filter.is_some()) {
        return Err(
            "For projection, pick the receiving faces with Faces and supply a separate stroke."
                .into(),
        );
    }
    let mut derived = if projected {
        Vec::new()
    } else {
        feature_chains::face_wires(surface, &targets.faces)?
    };
    for feature in &targets.features {
        let feature_picks = OperationTargets {
            features: vec![feature.clone()],
            ..Default::default()
        };
        let family = surface.part.analysis["features"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|candidate| candidate["id"] == *feature)
            .and_then(|candidate| candidate["family"].as_str());
        let floor_shortcut = matches!(
            family,
            Some(
                "pockets"
                    | "closed_pockets"
                    | "open_pockets"
                    | "slots"
                    | "floored_slots"
                    | "bosses"
            )
        );
        if floor_shortcut && feature_chains::area_faces(&feature_picks, surface, true)?.is_some() {
            // A recognized pocket supplies its wall runs at the floor.
            derived.extend(feature_chains::guide_chains(
                &feature_picks,
                surface,
                templates,
            )?);
        } else {
            let members = surface.faces(&feature_picks, &OpKind::Trace.spec().targets)?;
            derived.extend(feature_chains::face_wires(surface, &members)?);
        }
    }
    for chain in derived {
        let edges = new_picks(&chain.edges, &mut used);
        if edges.len() == chain.edges.len() {
            chains.push(chain);
        } else if !edges.is_empty() {
            let mut edges = edges;
            if chain.reversed {
                edges.reverse();
            }
            chains.extend(surface.part.picked_edge_chains(&edges)?);
        }
    }
    chains.extend(
        surface
            .part
            .picked_edge_chains(&new_picks(&targets.edges, &mut used))?,
    );
    let extension = tangential_extension(operation)?;
    if projected {
        return projection::geometry(surface, targets, &faces, &chains, extension);
    }
    if chains.is_empty() {
        return Err("No edges picked.".into());
    }

    let transform = plan::setup_transform(surface.setup)?;
    let mut floor = f64::INFINITY;
    let mut strokes = Vec::with_capacity(chains.len());
    for chain in &chains {
        let mut curve = surface.part.resolve_curve(chain)?;
        if !chain.closed && !chain.has_extensions() && extension > 0.0 {
            let extended = GeometryChain {
                start_extension: extension,
                end_extension: extension,
                ..chain.clone()
            };
            extended.extend_ends(&mut curve.points)?;
        } else {
            chain.extend_ends(&mut curve.points)?;
        }
        floor = curve
            .points
            .iter()
            .fold(floor, |z, point| z.min(transform(*point)[2]));
        strokes.push(json!({"edges":chain.edges,"model_points":curve.points}));
    }
    Ok(json!({
        "trace_chains": strokes,
        "target_faces": faces,
        "resolved_chains": chains,
        "reach_floor_z": floor,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyse_step;
    use std::collections::BTreeSet;

    #[test]
    fn faces_and_edge_picks_resolve_to_the_same_step_strokes() {
        let part = analyse_step(include_bytes!(
            "../../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let setup = json!({"origin_model":[0,0,0],"rotation":[[1,0,0],[0,1,0],[0,0,1]]});
        let surface = SurfaceTargets::new(&part, &setup);
        let face = part.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|face| face["direction"][2] == 1.0)
            .and_then(|face| face["id"].as_u64())
            .unwrap();
        let resolve = |targets| {
            geometry(
                &Operation {
                    targets: Some(targets),
                    ..Operation::new(OpKind::Trace)
                },
                &[],
                &surface,
            )
        };
        let by_face = resolve(OperationTargets {
            faces: vec![face],
            ..Default::default()
        })
        .unwrap();
        let wire = part.face_chains(face as usize).unwrap().remove(0);
        let edges = wire.edges.clone();
        let by_wire = resolve(OperationTargets {
            chains: vec![wire],
            ..Default::default()
        })
        .unwrap();
        let by_edges = resolve(OperationTargets {
            edges: edges.clone(),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(by_face["trace_chains"], by_wire["trace_chains"]);
        let routes = by_edges["trace_chains"].as_array().unwrap();
        assert_eq!(routes.len(), 1);
        let picked =
            serde_json::from_value::<BTreeSet<String>>(routes[0]["edges"].clone()).unwrap();
        assert_eq!(picked, edges.into_iter().collect());
        assert_eq!(by_edges["reach_floor_z"], by_face["reach_floor_z"]);
        assert!(
            resolve(OperationTargets {
                faces: vec![face],
                edges: vec!["99999".into()],
                ..Default::default()
            })
            .is_err()
        );
    }
}
