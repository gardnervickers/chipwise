//! Resolve authored chains in part space. Rotary planners project these samples
//! after the mount has supplied the physical axis, seam and reference radius.
use super::{OperationTargets, SurfaceTargets, TargetSpec};
use crate::spec::OpKind;
use serde_json::{Value, json};

impl crate::Part {
    /// A native cylindrical floor can lack pickable display wires. Its triangle
    /// boundary still defines the picked face when the user chose that entire
    /// face. An edited chain needs the physical trims for its intersection.
    pub(crate) fn wrapped_floor_chains(
        &self,
        face: usize,
        whole_face: bool,
    ) -> Result<Option<Vec<crate::GeometryChain>>, String> {
        let Some(wires) = self.mesh.get("face_wires") else {
            return Ok(None);
        };
        if whole_face
            && wires.get(face).is_some_and(Value::is_null)
            && self.analysis["faces"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|record| {
                    record["id"].as_u64() == Some(face as u64) && record["kind"] == "cylinder"
                })
        {
            return Ok(None);
        }
        self.face_chains(face).map(Some)
    }
}

pub(super) fn geometry(
    kind: OpKind,
    targets: &OperationTargets,
    surface: &SurfaceTargets<'_>,
    rules: &TargetSpec,
) -> Result<Option<Value>, String> {
    if !matches!(
        kind,
        OpKind::WrappedPocket
            | OpKind::WrappedTrace
            | OpKind::RotaryRough
            | OpKind::RotaryFinish
            | OpKind::SwarfFinish
    ) {
        return Ok(None);
    }
    // Feature and manual wrapped-floor picks use the same part-space wire
    // expansion. A legacy cylindrical mesh with no pickable trimming wires
    // still has its original, triangulated floor-face route.
    let mut helper = Vec::new();
    if targets.chains.is_empty() && kind == OpKind::WrappedPocket && targets.edges.is_empty() {
        let faces = surface.faces(targets, rules)?;
        if let [face] = faces.as_slice()
            && let Some(wires) = surface.part.wrapped_floor_chains(*face as usize, true)?
        {
            helper = wires;
        }
    }
    let chains = if targets.chains.is_empty() {
        &helper
    } else {
        &targets.chains
    };
    if chains.is_empty() {
        return Ok(None);
    }
    if !targets.edges.is_empty() {
        return Err("Use a connected chain for each selected rotary or swarf edge run.".into());
    }
    if matches!(
        kind,
        OpKind::WrappedPocket | OpKind::RotaryFinish | OpKind::RotaryRough
    ) && chains.iter().any(|chain| !chain.closed)
    {
        return Err("A rotary machining area needs closed boundary chains.".into());
    }
    let paths = chains
        .iter()
        .map(|chain| surface.part.resolve_chain(chain))
        .collect::<Result<Vec<_>, _>>()?;
    let mut faces = surface.faces(targets, rules)?;
    faces.sort_unstable();
    faces.dedup();
    // A manually selected whole cylindrical floor has the same intrinsic
    // depth, analytic axis and cutter-fit hint as clicking its face.
    if kind == OpKind::WrappedPocket && faces.is_empty() {
        let incidence = surface.part.edge_faces()?;
        let ids: std::collections::BTreeSet<_> =
            chains.iter().flat_map(|c| c.edges.iter()).collect();
        let first = chains[0].edges[0]
            .strip_prefix("edge-")
            .and_then(|s| s.parse::<usize>().ok())
            .and_then(|edge| incidence.get(edge))
            .ok_or("Unknown wrapped floor edge")?;
        let mut candidates = first.iter().copied().filter(|&face| {
            surface.part.analysis["faces"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|f| f["id"].as_u64() == Some(face as u64) && f["kind"] == "cylinder")
                && surface.part.face_chains(face).is_ok_and(|loops| {
                    loops
                        .iter()
                        .flat_map(|c| c.edges.iter())
                        .collect::<std::collections::BTreeSet<_>>()
                        == ids
                })
        });
        if let Some(first) = candidates.next() {
            if candidates.next().is_some() {
                return Err(
                    "Several wrapped floors share these loops. Select the intended floor face."
                        .into(),
                );
            }
            faces.push(first as u64);
        }
    }
    let mut geometry = json!({"resolved_chains": chains});
    if !faces.is_empty() {
        geometry["faces"] = json!(faces);
        geometry["target_faces"] = json!(faces);
    }
    match kind {
        OpKind::SwarfFinish => {
            // A lower guide is a valid saved edit while the upper guide is
            // being authored. The planner still requires a complete pair.
            if let [lower] = paths.as_slice() {
                geometry["lower_guide"] = json!(lower);
                return Ok(Some(geometry));
            }
            let [lower, upper] = paths.as_slice() else {
                return Err("Select a lower chain and an upper chain for the swarf wall.".into());
            };
            if chains[0].closed != chains[1].closed {
                return Err(
                    "The lower and upper swarf guides must both be open or both closed.".into(),
                );
            }
            geometry["lower_guide"] = json!(lower);
            geometry["upper_guide"] = json!(upper);
            geometry["swarf_synchronization"] = json!(targets.swarf.clone().unwrap_or_default());
        }
        OpKind::RotaryFinish | OpKind::RotaryRough if faces.is_empty() => {
            return Err(
                "Select the rotary target surface as well as its machining boundary.".into(),
            );
        }
        OpKind::WrappedTrace if !faces.is_empty() => {
            return Err("Select the chain to engrave on the reference cylinder.".into());
        }
        _ => geometry["part_chains"] = json!(paths),
    }
    Ok(Some(geometry))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Operation;

    #[test]
    fn shaft_floor_rims_supply_the_same_pocket_and_independently_directed_rails() {
        let mut part =
            crate::analyse_step(include_bytes!("../../../../cam/samples/shaft-groove.step"))
                .unwrap();
        let face = part.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|face| {
                face["kind"] == "cylinder"
                    && face["radius"]
                        .as_f64()
                        .is_some_and(|r| (r - 10.5).abs() < 1e-6)
            })
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        let setup = json!({});
        let surface = SurfaceTargets::new(&part, &setup);
        let resolve = |kind: OpKind, targets: OperationTargets| {
            super::super::geometry(
                &Operation {
                    targets: Some(targets),
                    ..Operation::new(kind)
                },
                &[],
                &surface,
            )
        };
        let picked = resolve(
            OpKind::WrappedPocket,
            OperationTargets {
                faces: vec![face],
                ..Default::default()
            },
        )
        .unwrap();
        let mut rims = part.face_chains(face as usize).unwrap();
        assert_eq!(rims.len(), 2);
        assert!(rims.iter().all(|chain| chain.closed));
        let manual = resolve(
            OpKind::WrappedPocket,
            OperationTargets {
                chains: rims.clone(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(picked, manual);
        rims[1].reversed = !rims[1].reversed;
        let rails = resolve(
            OpKind::SwarfFinish,
            OperationTargets {
                chains: rims.clone(),
                faces: vec![face],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(rails["target_faces"], json!([face]));
        assert_eq!(rails["swarf_synchronization"], json!({"mode":"directed"}));
        assert_eq!(rails["lower_guide"], picked["part_chains"][0]);
        let trace = resolve(
            OpKind::WrappedTrace,
            OperationTargets {
                chains: rims.clone(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(trace["part_chains"][1], rails["upper_guide"]);
        assert_ne!(trace["part_chains"][1], picked["part_chains"][1]);
        let partial = resolve(
            OpKind::SwarfFinish,
            OperationTargets {
                chains: vec![rims[0].clone()],
                faces: vec![face],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(partial["lower_guide"], rails["lower_guide"]);
        assert!(partial["upper_guide"].is_null());
        let manual = json!({"mode":"manual","pairs":[{
            "lower":rails["lower_guide"][0], "upper":rails["upper_guide"][0],
        }]});
        let paired = resolve(
            OpKind::SwarfFinish,
            OperationTargets {
                chains: rims.clone(),
                faces: vec![face],
                swarf: Some(serde_json::from_value(manual.clone()).unwrap()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(paired["swarf_synchronization"], manual);
        for kind in [OpKind::RotaryFinish, OpKind::RotaryRough] {
            assert!(
                resolve(
                    kind,
                    OperationTargets {
                        chains: rims.clone(),
                        ..Default::default()
                    }
                )
                .is_err()
            );
            let scoped = resolve(
                kind,
                OperationTargets {
                    chains: rims.clone(),
                    faces: vec![face],
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(scoped["part_chains"], trace["part_chains"]);
            assert_eq!(scoped["target_faces"], json!([face]));
        }
        // A native cylinder can have an unpickable trim. Its complete face
        // remains usable, while edited scopes require a resolved trim.
        let pick = Operation {
            targets: Some(OperationTargets {
                faces: vec![face],
                ..Default::default()
            }),
            ..Operation::new(OpKind::WrappedPocket)
        };
        part.mesh["face_wires"][face as usize] = Value::Null;
        let native =
            super::super::geometry(&pick, &[], &SurfaceTargets::new(&part, &setup)).unwrap();
        assert_eq!(native["target_faces"], json!([face]));
        assert!(native.get("part_chains").is_none());
        assert!(part.wrapped_floor_chains(face as usize, false).is_err());
        part.mesh["face_wires"][face as usize] = json!("corrupt");
        assert!(
            super::super::geometry(&pick, &[], &SurfaceTargets::new(&part, &setup))
                .unwrap_err()
                .contains("trimming loop")
        );
        part.mesh.as_object_mut().unwrap().remove("face_wires");
        let legacy =
            super::super::geometry(&pick, &[], &SurfaceTargets::new(&part, &setup)).unwrap();
        assert_eq!(legacy["target_faces"], json!([face]));
        assert!(legacy.get("part_chains").is_none());
    }
}
