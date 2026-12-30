//! Directed bevel sources on qualified STEP edges.

mod rising;

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::{SurfaceTargets, feature_chains, geometry_without_chains};
use crate::{GeometryChain, Operation, OperationTargets, plan};

pub(super) fn geometry(
    operation: &Operation,
    templates: &[Value],
    surface: &SurfaceTargets<'_>,
) -> Result<Value, String> {
    let targets = operation
        .targets
        .as_ref()
        .ok_or("Missing chamfer targets.")?;
    let explicit;
    let templates = if targets.features.is_empty() && targets.filter.is_none() {
        explicit = picked_templates(templates, targets, surface);
        explicit.as_deref().unwrap_or(templates)
    } else {
        templates
    };
    let mut selected = if targets.chains.is_empty() {
        let mut selected = geometry_without_chains(operation, templates, surface)?;
        match feature_chains::chamfer_chains(&selected, surface) {
            Ok(chains) if !chains.is_empty() => {
                if !targets.features.is_empty()
                    && targets.edges.is_empty()
                    && targets.filter.is_none()
                {
                    // Keep only the paths qualified for the selected features
                    // when binding their directed STEP guides.
                    selected = directed(operation, regions_of(&selected), surface, &chains)?;
                } else {
                    selected["resolved_chains"] = json!(chains);
                }
            }
            Ok(_) => {}
            Err(reason) => selected["chain_resolution_error"] = json!(reason),
        }
        selected
    } else {
        directed(operation, templates, surface, &targets.chains)?
    };
    if let Some(regions) = selected["regions"].as_array() {
        // Resolved IDs belong to the operation even when each proof has its own
        // region. An upper trim pick can resolve to a different lower edge.
        let mut seen = BTreeSet::new();
        let edge_ids = regions
            .iter()
            .flat_map(|region| ids(region, "edge_ids"))
            .filter(|id| seen.insert(*id))
            .collect::<Vec<_>>();
        if !edge_ids.is_empty() {
            selected["edge_ids"] = json!(edge_ids);
        }
    }
    Ok(selected)
}

fn picked_templates(
    templates: &[Value],
    targets: &OperationTargets,
    surface: &SurfaceTargets<'_>,
) -> Option<Vec<Value>> {
    let edges: BTreeSet<usize> = targets
        .edges
        .iter()
        .chain(targets.chains.iter().flat_map(|chain| &chain.edges))
        .filter_map(|edge| edge.trim_start_matches("edge-").parse().ok())
        .collect();
    let mut picked = plan::picked_planar_chamfers(
        surface.part,
        surface.setup,
        &targets.faces,
        edges.iter().copied(),
    );
    // Preserve modeled seats. A sharp explicit trim can be proved from
    // both supports even as the upper face approaches horizontal. Keep
    // the existing eligibility rules for an exactly level edge.
    let sharp = edges
        .into_iter()
        .filter_map(|id| {
            let key = id.to_string();
            let mut qualified = false;
            for t in picked.iter().chain(templates) {
                if t["kind"] == crate::spec::OpKind::EdgeChamfer
                    && ids(t, "edge_ids")
                        .chain(ids(t, "upper_edge_ids"))
                        .any(|e| e == key)
                {
                    if t["modeled"] == true {
                        return None;
                    }
                    qualified = true;
                }
            }
            Some((id, qualified))
        })
        .collect::<Vec<_>>();
    picked.extend(rising::picked(surface, &sharp));
    if picked.is_empty() {
        return None;
    }
    let trims: BTreeSet<_> = picked
        .iter()
        .flat_map(|region| ids(region, "edge_ids").chain(ids(region, "upper_edge_ids")))
        .collect();
    let remaining = templates
        .iter()
        .filter(|template| template["kind"] == crate::spec::OpKind::EdgeChamfer)
        .filter_map(|template| without_trims(template, &trims))
        .collect::<Vec<_>>();
    picked.extend(remaining);
    Some(picked)
}

fn ids<'a>(record: &'a Value, key: &str) -> impl Iterator<Item = &'a str> {
    record[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

fn without_trims(template: &Value, trims: &BTreeSet<&str>) -> Option<Value> {
    let keep = |path: &Value| {
        !path["edge_id"]
            .as_str()
            .is_some_and(|id| trims.contains(id))
            && !ids(path, "upper_edges").any(|id| trims.contains(id))
    };
    let Some(paths) = template["chamfer_paths"].as_array() else {
        return Some(template.clone());
    };
    if paths.iter().all(keep) {
        return Some(template.clone());
    }
    let paths: Vec<_> = paths.iter().filter(|path| keep(path)).collect();
    if paths.is_empty() {
        return None;
    }
    let mut remaining = template.clone();
    remaining["faces"] = json!(
        paths
            .iter()
            .flat_map(|path| path["faces"].as_array().into_iter().flatten())
            .filter_map(Value::as_u64)
            .collect::<BTreeSet<_>>()
    );
    remaining["edge_ids"] = json!(
        paths
            .iter()
            .filter_map(|path| path["edge_id"].as_str())
            .collect::<Vec<_>>()
    );
    remaining["upper_edge_ids"] = json!(
        paths
            .iter()
            .flat_map(|path| ids(path, "upper_edges"))
            .collect::<BTreeSet<_>>()
    );
    if let Some(paths) = remaining["machining_paths"].as_array_mut() {
        paths.retain(keep);
    }
    remaining["chamfer_paths"] = json!(paths);
    Some(remaining)
}

fn directed(
    operation: &Operation,
    templates: &[Value],
    surface: &SurfaceTargets<'_>,
    chains: &[GeometryChain],
) -> Result<Value, String> {
    let transform = plan::setup_transform(surface.setup)?;
    let mut selected = operation.clone();
    let mut guides = Vec::with_capacity(chains.len());
    let mut regions = Vec::new();
    for (group, chain) in chains.iter().enumerate() {
        let guide = surface.part.resolve_curve(chain)?.in_frame(&transform);
        if !chain.edges.iter().all(|id| {
            templates.iter().any(|template| {
                template["chamfer_paths"][0]["rising"] == true
                    && ids(template, "edge_ids").any(|edge| edge == id.trim_start_matches("edge-"))
            })
        }) {
            guide.planar_profile()?;
        }
        guides.push(
            guide
                .points
                .into_iter()
                .map(|[x, y, _]| [x, y])
                .collect::<Vec<_>>(),
        );
        selected.targets = Some(OperationTargets {
            edges: chain
                .edges
                .iter()
                .map(|id| id.trim_start_matches("edge-").to_owned())
                .collect(),
            ..Default::default()
        });
        let target = geometry_without_chains(&selected, templates, surface)?;
        for mut region in regions_of(&target).iter().cloned() {
            region["guide_group"] = json!(group);
            regions.push(region);
        }
    }
    let mut target = if regions.len() == 1 {
        regions.remove(0)
    } else {
        json!({"regions":regions})
    };
    target["chamfer_guides"] = json!(guides);
    target["resolved_chains"] = json!(chains);
    Ok(target)
}

fn regions_of(target: &Value) -> &[Value] {
    target["regions"]
        .as_array()
        .map_or(std::slice::from_ref(target), Vec::as_slice)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::OpKind;

    #[test]
    fn explicit_bracket_bevel_uses_the_same_trim_without_feature_inventory() {
        let mut part =
            crate::analyse_step(include_bytes!("../../../../cam/samples/bracket.step")).unwrap();
        let plan = |part: &crate::Part| {
            plan::plan(
                &part.analysis,
                Some(&part.mesh),
                &plan::Options {
                    setups: vec![crate::Setup::default()],
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let recognized = plan(&part);
        part.analysis["features"]
            .as_array_mut()
            .unwrap()
            .retain(|feature| {
                !matches!(
                    feature["family"].as_str(),
                    Some("chamfers" | "oriented_chamfers")
                ) || !feature["faces"]
                    .as_array()
                    .is_some_and(|faces| faces.contains(&json!(29)))
            });
        let unrecognized = plan(&part);
        let resolve = |setup: &Value, targets| {
            geometry(
                &Operation {
                    targets: Some(targets),
                    ..Operation::new(OpKind::EdgeChamfer)
                },
                setup["operations"].as_array().unwrap(),
                &SurfaceTargets::new(&part, setup),
            )
            .unwrap()
        };
        let mut expected = None;
        for chart in [&recognized, &unrecognized] {
            let setup = &chart["setups"][0];
            for targets in [
                OperationTargets {
                    faces: vec![29],
                    ..Default::default()
                },
                OperationTargets {
                    chains: vec![
                        serde_json::from_value(json!({"edges":["edge-57"],"closed":false}))
                            .unwrap(),
                    ],
                    ..Default::default()
                },
                OperationTargets {
                    edges: vec!["65".into()],
                    ..Default::default()
                },
            ] {
                let geometry = resolve(setup, targets);
                let [region] = regions_of(&geometry) else {
                    panic!("expected one cut on the front bevel: {geometry}");
                };
                assert_eq!(region["modeled"], true);
                assert!((region["width"].as_f64().unwrap() - 1.).abs() <= 1e-8);
                assert!((region["angle"].as_f64().unwrap() - 45.).abs() <= 1e-8);
                assert_eq!(region["edge_ids"], json!(["65"]));
                let [path] = region["chamfer_paths"].as_array().unwrap().as_slice() else {
                    panic!("expected one path on the lower trim: {region}");
                };
                let length =
                    (path["start"][0].as_f64().unwrap() - path["end"][0].as_f64().unwrap()).abs();
                assert!((length - 82.).abs() <= 1e-8);
                assert_eq!(expected.get_or_insert_with(|| path.clone()), path);
            }
        }

        let unresolved = Operation {
            targets: Some(OperationTargets {
                faces: vec![29],
                ..Default::default()
            }),
            ..Operation::new(OpKind::EdgeChamfer)
        };
        let setup_without_chart = json!({});
        let error = geometry(
            &unresolved,
            &[],
            &SurfaceTargets::new(&part, &setup_without_chart),
        )
        .unwrap_err();
        assert!(error.contains("no reachable geometry"), "{error}");
    }
}
