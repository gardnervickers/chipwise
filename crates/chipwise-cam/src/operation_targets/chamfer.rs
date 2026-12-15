//! Directed bevel sources on qualified STEP edges.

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
    if targets.chains.is_empty() {
        let mut selected = geometry_without_chains(operation, templates, surface)?;
        match feature_chains::chamfer_chains(&selected, surface) {
            Ok(chains) if !chains.is_empty() => {
                if !targets.features.is_empty()
                    && targets.edges.is_empty()
                    && targets.filter.is_none()
                {
                    // Keep only the paths qualified for the selected features
                    // when binding their directed STEP guides.
                    return directed(operation, regions_of(&selected), surface, &chains);
                }
                selected["resolved_chains"] = json!(chains);
            }
            Ok(_) => {}
            Err(reason) => selected["chain_resolution_error"] = json!(reason),
        }
        return Ok(selected);
    }
    directed(operation, templates, surface, &targets.chains)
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
        guide.planar_profile()?;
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
