use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::{GeometryChain, Part};

/// The saved face recipe expands against the current import, in pick order.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FaceContours {
    pub faces: Vec<usize>,
    pub loops: FaceContourLoops,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FaceContourLoops {
    All,
    Outer,
    Inner,
}

impl Part {
    /// The number of physical wires made from the outer STEP trim. A full
    /// cylindrical face can have a pair of rims on that trim's one wire.
    #[doc(hidden)]
    pub fn face_outer_wire_count(&self, face: usize) -> Option<usize> {
        let count = self.mesh["face_wires"][face].as_array()?.len();
        if let Some(outer) = self.mesh["face_outer_wire_counts"][face].as_u64() {
            let outer = usize::try_from(outer).ok()?;
            return (outer > 0 && outer <= count).then_some(outer);
        }
        // Older imports can classify planar trims. They did not distinguish
        // a split cylindrical outer trim from inner trims.
        let planar = self.analysis["faces"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|record| record["id"].as_u64() == Some(face as u64) && record["kind"] == "plane");
        (count == 1 || count > 1 && planar).then_some(1)
    }
}

impl FaceContours {
    pub(super) fn resolve(&self, part: &Part) -> Result<Vec<GeometryChain>, String> {
        let mut seen = HashSet::new();
        let mut chains = Vec::new();
        for &face in &self.faces {
            if part
                .model
                .as_ref()
                .is_some_and(|model| !model.machinable_face(face))
            {
                return Err(format!(
                    "Face {face} is unavailable. Re-pick the Face Contours."
                ));
            }
            let mut wires = part.face_chains(face)?;
            if self.loops != FaceContourLoops::All {
                let outer = part.face_outer_wire_count(face).ok_or(
                    "The outer and inner trimming loops are unresolved. Reimport or re-pick the face.",
                )?;
                match self.loops {
                    FaceContourLoops::All => {}
                    FaceContourLoops::Outer => wires.truncate(outer),
                    FaceContourLoops::Inner => {
                        wires.drain(..outer);
                    }
                }
            }
            for wire in wires {
                let mut edges = wire.edges.clone();
                edges.sort_unstable();
                if seen.insert(edges) {
                    chains.push(wire);
                }
            }
        }
        if chains.is_empty() {
            return Err(
                "No loops match these Face Contours. Pick a face or change the loop filter.".into(),
            );
        }
        Ok(chains)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Operation, OperationTargets,
        operation_targets::{SurfaceTargets, geometry},
        spec::OpKind,
    };
    use serde_json::{Value, json};

    #[test]
    fn face_contours_expand_each_filter_in_the_existing_guide_consumers() {
        let mut part =
            crate::analyse_step(include_bytes!("../../../../cam/samples/bracket.step")).unwrap();
        let face = (0..part.mesh["faces"].as_array().unwrap().len())
            .find(|&id| {
                part.face_outer_wire_count(id) == Some(1)
                    && part.face_chains(id).is_ok_and(|wires| wires.len() > 1)
            })
            .expect("a face with an outer trim and an aperture");
        let wires = part.face_chains(face).unwrap();
        let setup = json!({"origin_model":[0,0,0], "rotation":[[1,0,0],[0,1,0],[0,0,1]]});
        for (loops, want) in [
            (FaceContourLoops::All, wires.as_slice()),
            (FaceContourLoops::Outer, &wires[..1]),
            (FaceContourLoops::Inner, &wires[1..]),
        ] {
            let recipe = FaceContours {
                faces: vec![face],
                loops,
            };
            let authored = OperationTargets {
                face_contours: Some(recipe.clone()),
                ..Default::default()
            };
            let round_trip: OperationTargets = serde_json::from_value(json!(authored)).unwrap();
            assert_eq!(round_trip.face_contours, Some(recipe));
            let surface = SurfaceTargets::new(&part, &setup);
            for kind in [OpKind::Trace, OpKind::OutsideProfile] {
                let op = Operation {
                    targets: Some(round_trip.clone()),
                    ..Operation::new(kind)
                };
                let resolved = geometry(&op, &[], &surface).unwrap();
                assert_eq!(resolved["resolved_chains"], json!(want));
                let manual = Operation {
                    targets: Some(OperationTargets {
                        chains: want.to_vec(),
                        ..Default::default()
                    }),
                    ..Operation::new(kind)
                };
                assert_eq!(resolved, geometry(&manual, &[], &surface).unwrap());
            }
        }
        let recipe = FaceContours {
            faces: vec![face],
            loops: FaceContourLoops::Outer,
        };
        // Outer needs a complete and classified source, including the inner trim.
        part.mesh["face_wires"][face][1] = Value::Null;
        assert!(recipe.resolve(&part).unwrap_err().contains("unresolved"));
    }

    #[test]
    fn face_contours_classify_two_cylindrical_rims_as_one_outer_trim() {
        let part =
            crate::analyse_step(include_bytes!("../../../../cam/samples/bracket.step")).unwrap();
        let face = (0..part.mesh["faces"].as_array().unwrap().len())
            .find(|&id| part.face_outer_wire_count(id) == Some(2))
            .expect("a seam-split cylindrical outer trim");
        let mut recipe = FaceContours {
            faces: vec![face, face],
            loops: FaceContourLoops::Outer,
        };
        assert_eq!(recipe.resolve(&part).unwrap().len(), 2);
        recipe.loops = FaceContourLoops::Inner;
        assert!(
            recipe
                .resolve(&part)
                .unwrap_err()
                .contains("No loops match")
        );
        recipe.faces.push(usize::MAX);
        assert!(recipe.resolve(&part).unwrap_err().contains("unavailable"));
    }

    #[test]
    fn face_contours_never_use_other_targets_when_the_recipe_is_invalid() {
        let part = crate::analyse_step(include_bytes!(
            "../../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let setup = json!({"origin_model":[0,0,0], "rotation":[[1,0,0],[0,1,0],[0,0,1]]});
        let surface = SurfaceTargets::new(&part, &setup);
        let mut op = Operation {
            targets: Some(OperationTargets {
                face_contours: Some(FaceContours {
                    faces: vec![0],
                    loops: FaceContourLoops::Inner,
                }),
                ..Default::default()
            }),
            ..Operation::new(OpKind::Trace)
        };
        assert!(
            geometry(&op, &[], &surface)
                .unwrap_err()
                .contains("No loops match")
        );
        op.targets.as_mut().unwrap().chains = part.face_chains(0).unwrap();
        assert!(
            geometry(&op, &[], &surface)
                .unwrap_err()
                .contains("Choose Face Contours")
        );
        op.kind = OpKind::Spot;
        assert!(
            geometry(&op, &[], &surface)
                .unwrap_err()
                .contains("does not accept Face Contours")
        );
    }
}
