//! Straight-slot targeting from selected outlines or recognized slots.

use std::collections::HashSet;

use serde_json::{Value, json};

use super::{SurfaceTargets, feature_chains, guide_chains};
use crate::{Operation, spec::OpKind};

pub(super) fn geometry(
    operation: &Operation,
    templates: &[Value],
    surface: &SurfaceTargets<'_>,
) -> Result<Value, String> {
    let targets = operation.targets.as_ref().ok_or("No slots selected.")?;
    if targets.filter.is_some() {
        // The resolver checked that the recognized scope is used alone.
        let regions: Vec<_> = templates
            .iter()
            .filter(|slot| {
                slot["kind"] == OpKind::Slot
                    && slot.get("refusal").is_none()
                    && (operation.orientation.is_none() || slot.get("orientation").is_none())
            })
            .cloned()
            .collect();
        if regions.is_empty() {
            return Err("No recognized slots in this setup.".into());
        }
        let outlines = regions
            .iter()
            .map(|slot| {
                let floors = feature_chains::slot_floors(slot, surface)?;
                if floors.is_empty() {
                    Ok(vec![feature_chains::slot_rim(slot, surface)?])
                } else {
                    feature_chains::face_wires(surface, &floors)
                }
            })
            .collect::<Result<Vec<_>, String>>();
        let mut geometry = guide_chains::combine_regions(regions)?;
        match outlines {
            Ok(outlines) => {
                geometry["resolved_chains"] =
                    json!(outlines.into_iter().flatten().collect::<Vec<_>>());
            }
            Err(reason) => {
                // Recognition resolves analytic slots even when no complete
                // STEP wire exists. Such a set cannot donate editable chains.
                geometry["chain_resolution_error"] = json!(reason);
            }
        }
        return Ok(geometry);
    }

    let mut scoped = operation.clone();
    let picks = scoped.targets.as_mut().unwrap();
    picks
        .chains
        .extend(surface.part.picked_edge_chains(&targets.edges)?);
    if picks.chains.is_empty() {
        // A floor or feature supplies the complete outline only when the
        // operator has not already specified which edges of it to follow.
        picks.chains = feature_chains::slot_chains(targets, surface, templates)?;
    }
    let mut seen = HashSet::new();
    picks.chains.retain(|chain| {
        let mut edges = chain.edges.clone();
        edges.sort_unstable();
        seen.insert(edges)
    });
    if picks.chains.is_empty() {
        return Err("No slots selected.".into());
    }
    let sources = json!(picks.chains);
    let mut geometry = guide_chains::geometry(OpKind::Slot, &scoped, templates, surface)?;
    geometry["resolved_chains"] = sources;
    Ok(geometry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{GeometryChain, OperationTargets, Setup, TargetFilter, analyse_step, plan};

    #[test]
    fn the_recognized_scope_keeps_both_slot_geometries_and_their_sources() {
        let part = analyse_step(include_bytes!(
            "../../../../cam/fixtures/coupons/slots.step"
        ))
        .unwrap();
        let plan = plan::plan(
            &part.analysis,
            Some(&part.mesh),
            &plan::Options {
                setups: vec![Setup::default()],
                ..Default::default()
            },
        )
        .unwrap();
        let setup = &plan["setups"][0];
        let templates = setup["operations"].as_array().unwrap();
        let selected = super::super::geometry(
            &Operation {
                targets: Some(OperationTargets {
                    filter: Some(TargetFilter::One("allSlots".into())),
                    ..Default::default()
                }),
                ..Operation::new(OpKind::Slot)
            },
            templates,
            &SurfaceTargets::new(&part, setup),
        )
        .unwrap();
        let mut widths: Vec<_> = selected["regions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|region| region["width"].as_f64().unwrap())
            .collect();
        widths.sort_by(f64::total_cmp);
        assert_eq!(widths, [6.0, 12.0]);
        let outlines: Vec<GeometryChain> =
            serde_json::from_value(selected["resolved_chains"].clone()).unwrap();
        assert_eq!(outlines.len(), 2);
        for outline in outlines {
            assert!(outline.closed);
            assert!(part.resolve_chain(&outline).is_ok());
        }
    }
}
