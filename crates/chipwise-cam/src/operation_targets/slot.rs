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
    fn indexed_slots_belong_to_the_cutting_plane_and_all_selectors_agree() {
        let part = analyse_step(include_bytes!(
            "../../../../cam/fixtures/coupons/filleted-slot.step"
        ))
        .unwrap();
        // A rolled frame with a displaced datum. Neither in-plane axis is
        // parallel to the slot, but the cutter still faces the entire floor.
        let (s, c) = chipwise_trig::sin_cos(0.37);
        let mut setup = json!({
            "rotation":[[c,s,0.],[-s,c,0.],[0.,0.,1.]],
            "origin_model":[7.,-2.,3.],
            "stock":{"min":[-60.,-60.,-20.],"max":[60.,60.,20.]}
        });
        let slots = plan::indexed_sections(&part, &setup, OpKind::Slot).unwrap();
        let resolve = |picks: OperationTargets| {
            super::super::geometry(
                &Operation {
                    targets: Some(picks),
                    ..Operation::new(OpKind::Slot)
                },
                &slots,
                &SurfaceTargets::new(&part, &setup),
            )
            .unwrap()
        };
        let scope = resolve(OperationTargets {
            filter: Some(TargetFilter::One("allSlots".into())),
            ..Default::default()
        });
        assert_eq!(scope["floor_z"], 2.);
        assert_eq!(scope["rim_z"], 7.);
        assert_eq!(scope["width"], 10.);
        assert_eq!(scope["length"], 33.);
        let faces: Vec<u64> = serde_json::from_value(scope["faces"].clone()).unwrap();
        let features: Vec<String> = serde_json::from_value(scope["features"].clone()).unwrap();
        for selected in [
            OperationTargets {
                faces: faces.clone(),
                ..Default::default()
            },
            OperationTargets {
                features,
                ..Default::default()
            },
            OperationTargets {
                face_contours: Some(super::super::FaceContours {
                    faces: faces.iter().map(|&id| id as usize).collect(),
                    loops: super::super::FaceContourLoops::All,
                }),
                ..Default::default()
            },
        ] {
            let single = resolve(selected);
            for key in [
                "a",
                "b",
                "floor_z",
                "rim_z",
                "ends",
                "width",
                "resolved_chains",
            ] {
                assert_eq!(single[key], scope[key], "{key}");
            }
        }
        setup["rotation"] = json!([[1., 0., 0.], [0., -1., 0.], [0., 0., -1.]]);
        assert!(
            plan::indexed_sections(&part, &setup, OpKind::Slot)
                .unwrap()
                .is_empty()
        );
        // A closed outline alone would also be a valid boundary on the
        // reverse side. A face recipe still identifies the actual floor.
        for kind in [OpKind::Slot, OpKind::Roughing, OpKind::FlatFinish] {
            let mut op = Operation::new(kind);
            op.targets = Some(OperationTargets {
                face_contours: Some(super::super::FaceContours {
                    faces: faces.iter().map(|&id| id as usize).collect(),
                    loops: super::super::FaceContourLoops::Outer,
                }),
                ..Default::default()
            });
            let message =
                super::super::geometry(&op, &[], &SurfaceTargets::new(&part, &setup)).unwrap_err();
            assert!(message.contains("tool direction"), "{kind}: {message}");
        }
    }

    #[test]
    fn an_indexed_capsule_does_not_follow_the_tool_onto_another_face() {
        let part = analyse_step(include_bytes!(
            "../../../../cam/fixtures/coupons/slots.step"
        ))
        .unwrap();
        let mut setup = json!({
            "rotation":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]],
            "origin_model":[0.,0.,0.],
            "stock":{"min":[-30.,-30.,-20.],"max":[30.,30.,20.]}
        });
        let mut widths: Vec<_> = plan::indexed_sections(&part, &setup, OpKind::Slot)
            .unwrap()
            .iter()
            .map(|slot| slot["width"].as_f64().unwrap())
            .collect();
        widths.sort_by(f64::total_cmp);
        assert_eq!(widths, [6., 12.]);
        setup["rotation"] = json!([[1., 0., 0.], [0., 0., 1.], [0., -1., 0.]]);
        assert!(
            plan::indexed_sections(&part, &setup, OpKind::Slot)
                .unwrap()
                .is_empty()
        );
    }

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
