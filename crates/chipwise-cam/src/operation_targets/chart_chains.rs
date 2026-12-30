//! Resolve authored chains in part space. Rotary planners project these samples
//! after the mount has supplied the physical axis, seam and reference radius.
use super::{OperationTargets, SurfaceTargets, TargetSpec};
use crate::spec::OpKind;
use chipwise_geom::Point3;
use serde::Deserialize;
use serde_json::{Value, json};

pub(crate) fn picked_rotary_faces(geometry: &Value) -> Result<Vec<u32>, String> {
    geometry
        .get("target_faces")
        .map(Vec::<u32>::deserialize)
        .transpose()
        .map(Option::unwrap_or_default)
        .map_err(|error| format!("Invalid picked rotary faces: {error}"))
}

/// Part-space samples and their authored STEP sources stay paired through
/// the shared resolver. Cylindrical projection happens after reading the mount.
#[derive(Deserialize, serde::Serialize)]
pub(crate) struct ResolvedChains {
    #[serde(rename = "resolved_chains")]
    pub chains: Vec<crate::GeometryChain>,
    #[serde(rename = "part_chains")]
    pub paths: Vec<Vec<Point3>>,
}

impl ResolvedChains {
    pub fn read(geometry: &Value) -> Result<Option<Self>, String> {
        if geometry.get("resolved_chains").is_none() && geometry.get("part_chains").is_none() {
            return Ok(None);
        }
        let resolved = Self::deserialize(geometry)
            .map_err(|error| format!("Invalid resolved rotary chains: {error}"))?;
        resolved.validate()?;
        Ok(Some(resolved))
    }

    /// Only the mounted planner knows the physical radial map. Validate
    /// that the request still describes the same placed edges, then bound
    /// them in that map. A mesh-only path is already explicit geometry.
    pub(crate) fn project(
        &mut self,
        part: &crate::Part,
        frame: &chipwise_ops_rotary::wrapped::WrapFrame,
        finish_mm: f64,
    ) -> Result<(), String> {
        self.validate()?;
        if part.model.is_none() {
            return Ok(());
        }
        let source = crate::region::Source::new(part)?;
        let projection = crate::region::Projection::new(Some(frame), finish_mm)?;
        for (path, chain) in self.paths.iter_mut().zip(&self.chains) {
            let route = source.route(chain, None)?;
            if route.samples()? != *path {
                return Err("The rotary path does not match its selected STEP trim.".into());
            }
            *path = route.bounded(projection)?;
        }
        Ok(())
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.chains.is_empty()
            || self.chains.len() != self.paths.len()
            || self.paths.iter().any(|path| path.len() < 2)
        {
            return Err("Each rotary chain needs its own path.".into());
        }
        Ok(())
    }
}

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

/// Independent chart settings kept when replacing the primary STEP geometry.
pub(crate) fn retained_geometry(kind: OpKind, source: &Value) -> Option<Value> {
    let fields: &[&str] = match kind {
        OpKind::WrappedPocket => &["wrap_face", "wrap_radius_mm", "top_level_mm"],
        OpKind::WrappedTrace => &["wrap_radius_mm", "depth_mm"],
        _ => return None,
    };
    let retained: serde_json::Map<_, _> = fields
        .iter()
        .filter_map(|key| source.get(key).map(|value| ((*key).into(), value.clone())))
        .collect();
    (!retained.is_empty()).then_some(Value::Object(retained))
}

fn floor_trims(part: &crate::Part, face: u64) -> Result<Option<ResolvedChains>, String> {
    let Some(chains) = part.wrapped_floor_chains(face as usize, true)? else {
        return Ok(None);
    };
    Ok(Some(ResolvedChains {
        paths: resolve_paths(part, &chains)?
            .into_iter()
            .map(|path| path.into_iter().map(Point3::from_array).collect())
            .collect(),
        chains,
    }))
}

pub(crate) fn wrapped_floor_geometry(part: &crate::Part, face: u64) -> Result<Value, String> {
    let mut geometry = json!({"target_faces": [face]});
    if let Some(trims) = floor_trims(part, face)? {
        geometry["part_chains"] = json!(trims.paths);
        geometry["resolved_chains"] = json!(trims.chains);
    }
    Ok(geometry)
}

pub(super) fn geometry(
    operation: &crate::Operation,
    templates: &[Value],
    surface: &SurfaceTargets<'_>,
    rules: &TargetSpec,
) -> Result<Option<Value>, String> {
    let targets = operation.targets.as_ref().expect("selected geometry");
    let kind = operation.kind;
    match kind {
        OpKind::GuidedFinish => {
            if !targets.edges.is_empty()
                || !targets.features.is_empty()
                || !targets.stock_chains.is_empty()
                || targets.filter.is_some()
                || targets.whole
                || targets.face_contours.is_some()
            {
                return Err("Pick the faces to finish and two connected edge chains.".into());
            }
            if targets.chains.len() > 2 {
                return Err("Guided finish takes exactly two edge chains.".into());
            }
            // Keep partial picks editable. The planner requires all three roles.
            let mut geometry = if targets.faces.is_empty() {
                json!({})
            } else {
                super::geometry_without_chains(operation, templates, surface)?
            };
            geometry["resolved_chains"] = json!(targets.chains);
            geometry["part_chains"] = json!(resolve_paths(surface.part, &targets.chains)?);
            Ok(Some(geometry))
        }
        OpKind::SwarfFinish if !targets.chains.is_empty() => {
            swarf(targets, surface, rules).map(Some)
        }
        OpKind::WrappedPocket
        | OpKind::WrappedTrace
        | OpKind::RotaryRough
        | OpKind::RotaryFinish => rotary(operation, targets, templates, surface, rules).map(Some),
        _ => Ok(None),
    }
}

fn rotary(
    operation: &crate::Operation,
    targets: &OperationTargets,
    templates: &[Value],
    surface: &SurfaceTargets<'_>,
    rules: &TargetSpec,
) -> Result<Value, String> {
    let kind = operation.kind;
    if !targets.stock_chains.is_empty() {
        return Err(format!("{kind} does not take stock contours."));
    }
    if targets.whole && matches!(kind, OpKind::RotaryRough | OpKind::RotaryFinish) {
        let mut geometry = templates
            .iter()
            .find(|candidate| {
                candidate["kind"] == kind && candidate["target_key"] == "rotary-surface"
            })
            .cloned()
            .ok_or("There are no turned faces in this setup.")?;
        if kind == OpKind::RotaryFinish && !targets.chains.is_empty() {
            geometry["part_chains"] = json!(resolve_paths(surface.part, &targets.chains)?);
            geometry["resolved_chains"] = json!(targets.chains);
        }
        return Ok(geometry);
    }
    let mut geometry = match operation.geometry.as_ref() {
        Some(source) => {
            // Validate authored fields before merging them. Synthetic chart
            // paths and a STEP selection are alternative primary inputs.
            let authored = crate::user_geometry(kind.as_str(), source, None)?;
            let retained = retained_geometry(kind, &authored).unwrap_or_else(|| json!({}));
            if retained != authored {
                return Err(
                    "Choose either picked STEP geometry or authored chart geometry.".into(),
                );
            }
            retained
        }
        None => json!({}),
    };
    let explicit_chains = !targets.chains.is_empty();
    let chains = if targets.edges.is_empty() {
        targets.chains.clone()
    } else if kind == OpKind::WrappedTrace && !explicit_chains {
        targets
            .edges
            .iter()
            .map(|id| surface.part.native_edge_curve(id).map(|(chain, _)| chain))
            .collect::<Result<Vec<_>, _>>()?
    } else {
        return Err("Use a connected chain for each selected rotary edge run.".into());
    };
    let mut faces = if kind == OpKind::WrappedTrace {
        if !targets.faces.is_empty() || !targets.features.is_empty() || targets.filter.is_some() {
            return Err("Select the chain to engrave on the reference cylinder.".into());
        }
        if chains.is_empty() {
            return Err("No edges picked.".into());
        }
        Vec::new()
    } else {
        let mut faces = surface.faces(targets, rules)?;
        faces.sort_unstable();
        faces.dedup();
        for &face in &faces {
            if surface.part.mesh["faces"]
                .get(usize::try_from(face).map_err(|_| "Invalid face ID")?)
                .and_then(|range| range[1].as_u64())
                .unwrap_or(0)
                == 0
            {
                return Err("A picked face has no machinable STEP surface.".into());
            }
        }
        faces
    };
    if kind == OpKind::WrappedPocket {
        match faces.as_slice() {
            [] if chains.is_empty() => return Err("No pocket floor picked.".into()),
            [] => {
                if let Some((face, trims)) = matched_floor(surface.part, &chains)? {
                    // Matching a support gives a level. It cannot
                    // turn the operator's exclusions into a face seed.
                    geometry["trim_defined"] = json!(true);
                    // A change in loop order or direction must keep the
                    // intrinsic level measured from the face's own trims.
                    if trims != chains {
                        geometry["floor_paths"] = json!(resolve_paths(surface.part, &trims)?);
                    }
                    faces.push(face);
                }
            }
            [face] if !explicit_chains => {
                let floor = wrapped_floor_geometry(surface.part, *face)?;
                geometry
                    .as_object_mut()
                    .unwrap()
                    .extend(floor.as_object().unwrap().clone());
                return Ok(geometry);
            }
            [face] => {
                let wires = surface
                    .part
                    .wrapped_floor_chains(*face as usize, false)?
                    .ok_or("The picked floor needs resolved trims to limit it by a chain.")?;
                geometry["floor_paths"] = json!(resolve_paths(surface.part, &wires)?);
                // Independent limit. A chain naming a floor, even one
                // following identical edges, has no second support binding.
                geometry["floor_support"] = json!(wires);
            }
            _ if !explicit_chains => {
                // Keep every selected face's own outer loop and islands together.
                // Editing rows do not define pockets. The resolved rotary frame
                // determines whether a face is a floor or part of a rounded slot.
                let trims = faces
                    .iter()
                    .map(|&face| floor_trims(surface.part, face))
                    .collect::<Result<Vec<_>, String>>()?;
                geometry["floor_trims"] = json!(trims);
            }
            _ => {
                return Err(
                    "A separate boundary can limit one wrapped floor. Pick whole floors together or limit each in its own operation."
                        .into(),
                );
            }
        }
    } else if matches!(kind, OpKind::RotaryRough | OpKind::RotaryFinish) && faces.is_empty() {
        return Err(match kind {
            _ if explicit_chains => {
                "Select the rotary target surface as well as its machining boundary."
            }
            OpKind::RotaryFinish => "No faces around the rotary axis picked.",
            _ => "No turned faces picked.",
        }
        .into());
    }
    if !chains.is_empty() {
        let paths = resolve_paths(surface.part, &chains)?;
        geometry["part_chains"] = json!(paths);
        geometry["resolved_chains"] = json!(chains);
    }
    if !faces.is_empty() {
        geometry["target_faces"] = json!(faces);
    }
    Ok(geometry)
}

fn resolve_paths(
    part: &crate::Part,
    chains: &[crate::GeometryChain],
) -> Result<Vec<Vec<[f64; 3]>>, String> {
    let source = part
        .model
        .as_ref()
        .map(|_| crate::region::Source::new(part))
        .transpose()?;
    chains
        .iter()
        .map(|chain| {
            let display = part.resolve_chain(chain)?;
            let Some(source) = &source else {
                return Ok(display);
            };
            Ok(source
                .route(chain, None)?
                .samples()?
                .into_iter()
                .map(|p| p.to_array())
                .collect())
        })
        .collect()
}

/// An exact trim selection can carry the same floor identity as a face
/// pick. Match every component, including holes, once and require uniqueness.
fn matched_floor(
    part: &crate::Part,
    chains: &[crate::GeometryChain],
) -> Result<Option<(u64, Vec<crate::GeometryChain>)>, String> {
    use std::collections::BTreeSet;
    let signature = |chains: &[crate::GeometryChain]| {
        let mut loops: Vec<_> = chains
            .iter()
            .map(|chain| chain.edges.iter().cloned().collect::<BTreeSet<_>>())
            .collect();
        loops.sort_unstable();
        loops
    };
    let incidence = part.edge_faces()?;
    let owners = chains
        .first()
        .and_then(|chain| chain.edges.first())
        .and_then(|edge| {
            edge.strip_prefix("edge-")
                .unwrap_or(edge)
                .parse::<usize>()
                .ok()
        })
        .and_then(|edge| incidence.get(edge))
        .ok_or("Unknown wrapped floor edge")?;
    let selected = signature(chains);
    let mut candidates = owners.iter().copied().filter_map(|face| {
        let cylindrical = part.analysis["faces"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|record| {
                record["id"].as_u64() == Some(face as u64) && record["kind"] == "cylinder"
            });
        if !cylindrical {
            return None;
        }
        let trims = part.face_chains(face).ok()?;
        (signature(&trims) == selected).then_some((face as u64, trims))
    });
    let face = candidates.next();
    if candidates.next().is_some() {
        return Err(
            "Several wrapped floors share these loops. Select the intended floor face.".into(),
        );
    }
    Ok(face)
}

fn swarf(
    targets: &OperationTargets,
    surface: &SurfaceTargets<'_>,
    rules: &TargetSpec,
) -> Result<Value, String> {
    if !targets.edges.is_empty() {
        return Err("Use a connected chain for each selected swarf edge run.".into());
    }
    let chains = &targets.chains;
    let paths = resolve_paths(surface.part, chains)?;
    let mut faces = surface.faces(targets, rules)?;
    faces.sort_unstable();
    faces.dedup();
    let mut geometry = json!({"resolved_chains": chains});
    if !faces.is_empty() {
        geometry["faces"] = json!(faces);
        geometry["target_faces"] = json!(faces);
    }
    // A lower guide is a valid saved edit while the upper guide is authored.
    if let [lower] = paths.as_slice() {
        geometry["lower_guide"] = json!(lower);
        return Ok(geometry);
    }
    let [lower, upper] = paths.as_slice() else {
        return Err("Select a lower chain and an upper chain for the swarf wall.".into());
    };
    if chains[0].closed != chains[1].closed {
        return Err("The lower and upper swarf guides must both be open or both closed.".into());
    }
    geometry["lower_guide"] = json!(lower);
    geometry["upper_guide"] = json!(upper);
    geometry["swarf_synchronization"] = json!(targets.swarf.clone().unwrap_or_default());
    Ok(geometry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Operation;

    #[test]
    fn engraving_edges_keep_order_and_native_sense_when_resolved_as_chains() {
        let part = crate::Part {
            mesh: json!({
                "edges": [[0., 0., 5., 2., 0., 5.], [4., 0., 5., 6., 0., 5.]],
                "edge_vertices": [[2, 1], [3, 4]]
            }),
            model: None,
            sha256: String::new(),
            bbox: crate::Bounds {
                min: [0., 0., 5.],
                max: [6., 0., 5.],
            },
            analysis: Value::Null,
        };
        let setup = json!({});
        let surface = SurfaceTargets::new(&part, &setup);
        let mut operation = Operation {
            geometry: Some(json!({"wrap_radius_mm": 5., "depth_mm": 0.25})),
            targets: Some(OperationTargets {
                edges: vec!["1".into(), "0".into()],
                ..Default::default()
            }),
            ..Operation::new(OpKind::WrappedTrace)
        };
        let geometry = super::super::geometry(&operation, &[], &surface).unwrap();
        assert_eq!(
            geometry["part_chains"],
            json!([[[4., 0., 5.], [6., 0., 5.]], [[0., 0., 5.], [2., 0., 5.]]])
        );
        assert_eq!(geometry["resolved_chains"][0]["edges"], json!(["edge-1"]));
        assert_eq!(geometry["resolved_chains"][1]["reversed"], true);
        assert_eq!(geometry["wrap_radius_mm"], 5.);
        assert_eq!(geometry["depth_mm"], 0.25);
        operation.set_targets(OperationTargets {
            chains: serde_json::from_value(geometry["resolved_chains"].clone()).unwrap(),
            ..Default::default()
        });
        assert_eq!(
            super::super::geometry(&operation, &[], &surface).unwrap(),
            geometry
        );
        operation.geometry = Some(json!({"points": [[1., 2.], [2., 3.]]}));
        assert!(super::super::geometry(&operation, &[], &surface).is_err());
    }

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
        let mut expected = picked.clone();
        expected["trim_defined"] = json!(true);
        assert_eq!(expected, manual);
        let face_with_boundary = resolve(
            OpKind::WrappedPocket,
            OperationTargets {
                faces: vec![face],
                chains: vec![rims[0].clone()],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(face_with_boundary["floor_paths"], picked["part_chains"]);
        assert_eq!(
            face_with_boundary["part_chains"],
            json!([picked["part_chains"][0]])
        );
        rims[1].reversed = !rims[1].reversed;
        let reversed_floor = resolve(
            OpKind::WrappedPocket,
            OperationTargets {
                chains: rims.clone(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(reversed_floor["floor_paths"], picked["part_chains"]);
        assert_ne!(reversed_floor["part_chains"][1], picked["part_chains"][1]);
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
        assert!(
            resolve(
                OpKind::RotaryFinish,
                OperationTargets {
                    chains: rims.clone(),
                    ..Default::default()
                }
            )
            .is_err()
        );
        let picked_and_bounded = OperationTargets {
            chains: rims.clone(),
            faces: vec![face],
            ..Default::default()
        };
        let scoped = resolve(OpKind::RotaryFinish, picked_and_bounded.clone()).unwrap();
        assert_eq!(scoped["part_chains"], trace["part_chains"]);
        assert_eq!(scoped["target_faces"], json!([face]));
        let rough_error = resolve(OpKind::RotaryRough, picked_and_bounded).unwrap_err();
        assert!(
            rough_error.contains("Rotary Rough cuts full turns"),
            "{rough_error}"
        );
        let turned = Operation {
            targets: Some(OperationTargets {
                whole: true,
                chains: rims.clone(),
                ..Default::default()
            }),
            ..Operation::new(OpKind::RotaryFinish)
        };
        let template = json!({
            "kind": OpKind::RotaryFinish,
            "target_key": "rotary-surface",
            "target_faces": [face],
            "rotary_extent": "full_turn"
        });
        let bounded_turned = super::super::geometry(&turned, &[template], &surface).unwrap();
        assert_eq!(bounded_turned["target_faces"], json!([face]));
        assert_eq!(bounded_turned["part_chains"], trace["part_chains"]);
        assert_eq!(bounded_turned["resolved_chains"], json!(rims));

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
