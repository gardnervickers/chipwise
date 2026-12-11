//! The features of the part the job did not machine.
//!
//! The judgement is [chipwise_verify::features_not_cut], on the stock the
//! job's last program leaves. The features are read from the part alone:
//! each face goes with the most specific feature recognised on it, and a
//! face no feature has is a feature of its own. No toolpath is consulted.

use std::collections::BTreeMap;

use chipwise_cam::{Part, Planned};
use chipwise_finding::Finding;
use chipwise_sim::verdict::Simulation;
use chipwise_verify::{Context, PartFeature, features_not_cut};
use serde_json::Value;

use chipwise_dexel::part::PartMesh;

use crate::frame::{Frame, dot, setup_frame};

/// The recognised families a face is named by, most specific first, and
/// their names. Families made of other features (a hole pattern, a plate)
/// name none of their faces.
const FAMILIES: [(&str, &str); 17] = [
    ("counterbores", "Counterbore"),
    ("holes", "Hole"),
    ("slots", "Slot"),
    ("closed_pockets", "Pocket"),
    ("open_pockets", "Pocket"),
    ("pockets", "Pocket"),
    ("chamfers", "Chamfer"),
    ("oriented_chamfers", "Chamfer"),
    ("fillets", "Fillet"),
    ("blends", "Blend"),
    ("bosses", "Boss"),
    ("recesses", "Recess"),
    ("step_levels", "Floor"),
    ("through_steps", "Step"),
    ("risers", "Wall"),
    ("cylindrical_profiles", "Profile"),
    ("freeform_surfaces", "Surface"),
];

/// Never look further off a face than this, in mm: past a roughing
/// allowance, short of what a stepdown leaves.
const DEPTH_MM: f64 = 1.0;

/// The share of a face's points with stock standing that marks it not
/// machined: half, or for a chamfer a quarter. A chamfer's leftover is
/// thinner than the stock's ray pitch on most parts (0.17 mm off a 0.5 mm
/// chamfer against 0.3 mm rays on a 76 mm plate), so only about a third of
/// an uncut chamfer's points resolve as stock; a cut one shows none.
fn share(family: &str) -> f64 {
    if matches!(family, "chamfers" | "oriented_chamfers") {
        0.25
    } else {
        0.5
    }
}

/// How far off a face uncut material shows. A chamfer's leftover is the
/// corner it bevels, a third of its leg deep; a round face's is within
/// half its radius; any other face's is [DEPTH_MM].
fn depth(family: &str, record: &Value, face: &Value) -> f64 {
    let chamfer = matches!(family, "chamfers" | "oriented_chamfers");
    let leg = ["leg1", "leg2"]
        .iter()
        .filter_map(|leg| record[leg].as_f64())
        .fold(f64::INFINITY, f64::min);
    let depth = if chamfer && leg.is_finite() {
        leg / 3.0
    } else {
        face["radius"]
            .as_f64()
            .map_or(DEPTH_MM, |radius| radius / 2.0)
    };
    depth.clamp(0.1, DEPTH_MM)
}

/// The part's features to look for, in the part's frame.
pub(crate) fn part_features(part: &Part) -> Vec<PartFeature> {
    let faces: BTreeMap<u64, &Value> = part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|face| Some((face["id"].as_u64()?, face)))
        .collect();
    let recognised = part.analysis["features"].as_array();
    let rank = |feature: &Value| {
        FAMILIES
            .iter()
            .position(|(family, _)| feature["family"] == *family)
    };
    // Each face with the most specific feature that has it, and of those
    // the one with fewest faces.
    let mut owner = BTreeMap::<u64, (usize, usize, &Value)>::new();
    for feature in recognised.into_iter().flatten() {
        let (Some(rank), Some(members)) = (rank(feature), feature["faces"].as_array()) else {
            continue;
        };
        for face in members.iter().filter_map(Value::as_u64) {
            let candidate = (rank, members.len(), feature);
            owner
                .entry(face)
                .and_modify(|held| {
                    if (candidate.0, candidate.1) < (held.0, held.1) {
                        *held = candidate;
                    }
                })
                .or_insert(candidate);
        }
    }
    let mut features = BTreeMap::<String, PartFeature>::new();
    for (&id, face) in &faces {
        let (key, name, family, record) = match owner.get(&id) {
            Some((rank, _, feature)) => (
                feature["id"].as_str().unwrap_or_default().to_owned(),
                FAMILIES[*rank].1,
                FAMILIES[*rank].0,
                &feature["record"],
            ),
            None => (format!("face:{id}"), "Face", "", &Value::Null),
        };
        let depth = depth(family, record, face);
        let feature = features.entry(key.clone()).or_insert_with(|| PartFeature {
            id: key,
            name: name.into(),
            faces: Vec::new(),
            depth,
            share: share(family),
        });
        feature.faces.push(id as usize);
        feature.depth = feature.depth.min(depth);
    }
    features.into_values().collect()
}

/// A setup of the job, as far as where it can cut: its direction toward
/// the tool and, under a vise, the lowest its cutters go beside the part.
struct Reach {
    up: [f64; 3],
    frame: Frame,
    lowest_side: Option<f64>,
}

impl Reach {
    /// Whether this setup can cut at `probe`, off a face with outward
    /// `normal`, both in the frame `into`. A face looking away from the
    /// tool is not its to cut, nor the part's side under the vise: a point
    /// below the lowest side cut whose line along the tool axis misses the
    /// part.
    fn reaches(
        &self,
        into: Frame,
        part: Option<&PartMesh>,
        probe: [f64; 3],
        normal: [f64; 3],
    ) -> bool {
        if dot(normal, self.up) < -0.2 {
            return false;
        }
        let Some(lowest) = self.lowest_side else {
            return true;
        };
        if self.frame.work(into.model(probe))[2] >= lowest {
            return true;
        }
        let Some(axis) = (0..3).find(|axis| self.up[*axis].abs() > 0.999) else {
            return true;
        };
        let across = [[1, 2], [2, 0], [0, 1]][axis].map(|i| probe[i]);
        part.is_some_and(|part| !part.crossings_along(axis, across).is_empty())
    }
}

/// Where the job's setups can cut, in the frame `into`. A setup that turns
/// the part on a rotary axis cuts from all round it, so with one every
/// face is judged.
fn reaches(planned: &Planned, into: Frame) -> Result<Option<Vec<Reach>>, String> {
    let setups = planned.plan["setups"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    if setups.iter().any(|setup| !setup["rotary_line"].is_null()) {
        return Ok(None);
    }
    setups
        .iter()
        .map(|setup| {
            let frame = Frame::from_setup(setup)?;
            Ok(Reach {
                up: into.direction(frame.model_direction([0.0, 0.0, 1.0])),
                frame,
                lowest_side: chipwise_cam::fixtures::lowest_side_depth(setup),
            })
        })
        .collect::<Result<_, String>>()
        .map(Some)
}

/// One warning for each feature of the part still not machined when
/// `setup`, the job's last, has run. `stock` is that setup's replayed
/// stock, carried through every setup before it, and `context` the
/// replay's.
pub(crate) fn findings(
    part: &Part,
    planned: &Planned,
    setup: &str,
    stock: &Simulation,
    context: &Context<'_>,
) -> Result<Vec<Finding>, String> {
    let into = setup_frame(planned, Some(setup))?;
    let reaches = reaches(planned, into)?;
    let mesh = stock.part();
    let reachable = |probe, normal| {
        reaches.as_ref().is_none_or(|reaches| {
            reaches
                .iter()
                .any(|reach| reach.reaches(into, mesh, probe, normal))
        })
    };
    Ok(features_not_cut(
        stock,
        context,
        &part_features(part),
        &reachable,
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A counterbored hole and a chamfer: each face goes with its most
    /// specific feature, a face of none is its own, and each looks as deep
    /// as its own leftover would be.
    #[test]
    fn faces_go_with_their_most_specific_feature() {
        let part = Part {
            chamfer_surface: None,
            sha256: String::new(),
            bbox: serde_json::from_value(json!({"min":[0, 0, 0], "max":[1, 1, 1]})).unwrap(),
            analysis: json!({
            "faces":[
                {"id":1,"kind":"cylinder","radius":1.7},
                {"id":2,"kind":"cylinder","radius":3.25},
                {"id":3,"kind":"plane"},
                {"id":4,"kind":"plane"},
                {"id":5,"kind":"plane"}],
            "features":[
                {"id":"holes:1.2","family":"holes","faces":[1, 2],"record":{"diameter":3.4}},
                {"id":"hole_patterns:1.2","family":"hole_patterns","faces":[1, 2],"record":{}},
                {"id":"chamfers:4","family":"chamfers","faces":[4],"record":{"leg1":0.6,"leg2":0.5}},
                {"id":"plates:3.4.5","family":"plates","faces":[3, 4, 5],"record":{}},
                {"id":"step_levels:5","family":"step_levels","faces":[5],"record":{}},
            ]}),
            mesh: json!({}),
        };
        let features = part_features(&part);
        let summary: Vec<_> = features
            .iter()
            .map(|f| {
                (
                    f.id.as_str(),
                    f.name.as_str(),
                    f.faces.clone(),
                    f.depth,
                    f.share,
                )
            })
            .collect();
        assert_eq!(
            summary,
            [
                ("chamfers:4", "Chamfer", vec![4], 0.5 / 3.0, 0.25),
                ("face:3", "Face", vec![3], 1.0, 0.5),
                ("holes:1.2", "Hole", vec![1, 2], 0.85, 0.5),
                ("step_levels:5", "Floor", vec![5], 1.0, 0.5),
            ]
        );
    }
}
