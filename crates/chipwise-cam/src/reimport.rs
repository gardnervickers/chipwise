//! Moving a job onto a changed model. Faces and edges of the new STEP are
//! matched to the old by their geometry, and every pick the job holds is
//! renumbered through the match. Unmatched picks invalidate the proposed update.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

use crate::geometry_identity::{EdgeReference, FaceReference};
use crate::{Job, Orientation, Part};
use chipwise_ops_rotary::indexed::AxisPick;

/// Centroids and edge ends this close are the same place (mm).
const SAME: f64 = 1e-3;

/// Old face and edge numbers to new ones.
#[derive(Clone, Serialize)]
pub struct Matches<'a> {
    #[serde(skip)]
    old: &'a Part,
    #[serde(skip)]
    new: &'a Part,
    pub faces: BTreeMap<usize, usize>,
    pub edges: BTreeMap<usize, usize>,
    #[serde(skip)]
    reversed_edges: std::collections::BTreeSet<usize>,
    #[serde(skip)]
    resized_faces: Vec<usize>,
    #[serde(skip)]
    resized_edges: Vec<usize>,
    /// Faces matched by shape after moving (same kind, size and
    /// direction), with how far their centroids moved (mm).
    pub moved_faces: BTreeMap<usize, [f64; 3]>,
    /// Edges whose samples shifted together, and how far they moved (mm).
    pub moved_edges: BTreeMap<usize, [f64; 3]>,
}

/// What a re-import keeps and loses.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    /// The part's bounding-box size in the model frame, before and after.
    pub size: Size,
    pub faces: Counts,
    pub edges: Counts,
    /// Setups and operations with a pick the new model has no match for.
    pub detached: Vec<Detached>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Size {
    pub before: [f64; 3],
    pub after: [f64; 3],
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub kept: usize,
    pub moved: usize,
    pub lost: usize,
    /// Picks retained through a change to their dimensions or trims.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub resized_ids: Vec<usize>,
    /// The old numbers of the faces matched after moving, and of those with
    /// no match.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub moved_ids: Vec<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lost_ids: Vec<usize>,
    /// How far each moved one went, by its old number (mm).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub moved_by: BTreeMap<usize, [f64; 3]>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Detached {
    /// `job`, `setup`, `operation`, or `body` (the ID is the role).
    pub kind: &'static str,
    pub id: String,
    /// The old picks with no match, such as `face-3`.
    pub picks: Vec<String>,
}

use specify_core::features::Face;

fn faces(part: &Part) -> BTreeMap<usize, &Face> {
    part.model
        .iter()
        .flat_map(|model| model.faces())
        .map(|face| (face.id, face))
        .collect()
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

fn delta(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| b[i] - a[i])
}

#[cfg(test)]
mod continuity;
mod matching;
mod swarf_rails;
mod trim;
pub use matching::matches;
#[cfg(test)]
use matching::pair;

/// Renumbers picks, recording the ones with no match.
struct Renumber<'a> {
    matches: &'a Matches<'a>,
    lost: Vec<String>,
}

impl Renumber<'_> {
    fn face(&mut self, face: &mut usize) {
        match self.matches.faces.get(face) {
            Some(new) => *face = *new,
            None => self.lost.push(format!("face-{face}")),
        }
    }

    fn edge(&mut self, edge: &mut usize) {
        match self.matches.edges.get(edge) {
            Some(new) => *edge = *new,
            None => self.lost.push(format!("edge-{edge}")),
        }
    }

    fn pick(&mut self, pick: &mut AxisPick) {
        match pick {
            AxisPick::Face(face) => self.face(face),
            AxisPick::Edge(edge) => self.edge(edge),
        }
    }

    /// A pick written as `face-3` or `edge-7`.
    fn named(&mut self, name: &mut String) {
        if let Some(mut face) = name.strip_prefix("face-").and_then(|n| n.parse().ok()) {
            self.face(&mut face);
            *name = format!("face-{face}");
        } else if let Some(mut edge) = name.strip_prefix("edge-").and_then(|n| n.parse().ok()) {
            self.edge(&mut edge);
            *name = format!("edge-{edge}");
        }
    }

    fn edge_name(&mut self, name: &mut String) {
        if let Ok(mut slot) = name.parse() {
            self.edge(&mut slot);
            *name = slot.to_string();
        } else {
            self.named(name);
        }
    }

    fn face_reference(&mut self, reference: &mut FaceReference) {
        let m = self.matches;
        let mapped = m
            .old
            .face_slot(reference)
            .and_then(|slot| m.faces.get(&slot))
            .and_then(|slot| m.new.face_reference(*slot));
        match mapped {
            Some(next)
                if matches!(
                    (&*reference, &next),
                    (FaceReference::Step(_), FaceReference::Step(_))
                ) || *reference == next =>
            {
                *reference = next
            }
            _ => self.lost.push(format!("face {reference}")),
        }
    }

    fn edge_reference(&mut self, reference: &mut EdgeReference) {
        let m = self.matches;
        match m
            .old
            .edge_slot(reference)
            .and_then(|slot| m.edges.get(&slot))
            .and_then(|slot| m.new.edge_reference(*slot))
        {
            Some(next) => *reference = next,
            None => self.lost.push(format!("edge {reference}")),
        }
    }

    fn feature(&mut self, id: &mut String) {
        let m = self.matches;
        match m
            .old
            .model
            .as_ref()
            .zip(m.new.model.as_ref())
            .and_then(|(old, new)| old.remap_feature(id, new, &m.faces))
        {
            Some(next) => *id = next.to_owned(),
            None => self.lost.push(id.clone()),
        }
    }

    fn context(&mut self, label: &str, apply: impl FnOnce(&mut Self)) {
        let start = self.lost.len();
        apply(self);
        for pick in &mut self.lost[start..] {
            *pick = format!("{label} · {pick}");
        }
    }

    fn chain(&mut self, chain: &mut crate::GeometryChain) {
        let m = self.matches;
        let old = m.old.chain_steps(chain);
        let start = self.lost.len();
        for edge in &mut chain.edges {
            self.edge_name(edge);
        }
        for waypoint in &mut chain.waypoints {
            self.edge_name(waypoint);
        }
        if self.lost.len() != start {
            return;
        }
        let Some((old, new)) = old.zip(m.new.chain_steps(chain)) else {
            self.lost.push("changed connectivity".into());
            return;
        };
        // Vertex numbers decide which way a canonical walk runs, even on
        // an open chain. Every mapped step must agree on the same reversal.
        let senses: BTreeMap<_, _> = new.into_iter().collect();
        let mut flip = None;
        for (edge, forward) in old {
            let Some(&now) = m.edges.get(&edge).and_then(|j| senses.get(j)) else {
                self.lost.push(format!("edge-{edge}"));
                return;
            };
            let reverse = forward ^ m.reversed_edges.contains(&edge) ^ now;
            if flip.replace(reverse).is_some_and(|prev| prev != reverse) {
                self.lost.push("changed direction".into());
                return;
            }
        }
        chain.reversed ^= flip.unwrap_or_default();
    }

    fn swarf_chain(&mut self, chain: &mut crate::GeometryChain) {
        if let Some(replacement) = swarf_rails::remap_split(chain, self.matches) {
            *chain = replacement;
        } else {
            self.chain(chain);
        }
    }

    fn axial(&mut self, axial: &mut crate::AxialSelection) {
        for (n, chain) in axial.containment.iter_mut().enumerate() {
            self.context(&format!("Drill containment {}", n + 1), |r| r.chain(chain));
        }
        for site in &mut axial.exclude {
            if axial.mode == crate::AxialMode::Points {
                continue;
            }
            self.context("Excluded drill site", |r| {
                let Some((feature, stage)) = site.rsplit_once('/') else {
                    r.lost.push(site.clone());
                    return;
                };
                let mut feature = feature.to_owned();
                r.feature(&mut feature);
                if let Some(mut face) = stage.strip_prefix("face-").and_then(|id| id.parse().ok()) {
                    r.face(&mut face);
                    *site = format!("{feature}/face-{face}");
                } else {
                    *site = format!("{feature}/{stage}");
                }
            });
        }
    }

    fn targets(&mut self, targets: &mut crate::OperationTargets, swarf: bool) {
        for face in &mut targets.faces {
            let mut index = *face as usize;
            self.face(&mut index);
            *face = index as u64;
        }
        if let Some(contours) = &mut targets.face_contours {
            self.context("Face Contours", |r| {
                for face in &mut contours.faces {
                    r.face(face);
                }
            });
        }
        for local in &mut targets.chain_uses {
            for edge in &mut local.edges {
                self.edge_name(edge);
            }
        }
        for edge in &mut targets.edges {
            self.edge_name(edge);
        }
        for feature in &mut targets.features {
            self.feature(feature);
        }
        if let Some(axial) = targets.axial.as_mut() {
            self.axial(axial);
        }
        for reference in &mut targets.face_references {
            self.face_reference(reference);
        }
        for reference in &mut targets.edge_references {
            self.edge_reference(reference);
        }
        for (label, chains) in [
            ("Chain", &mut targets.chains),
            ("Stock contour", &mut targets.stock_chains),
        ] {
            for (n, chain) in chains.iter_mut().enumerate() {
                if swarf && label == "Chain" {
                    let role = ["Lower guide", "Upper guide"]
                        .get(n)
                        .copied()
                        .unwrap_or("Guide");
                    self.context(role, |r| r.swarf_chain(chain));
                } else {
                    self.context(&format!("{label} {}", n + 1), |r| r.chain(chain));
                }
            }
        }
    }

    fn take(&mut self) -> Vec<String> {
        std::mem::take(&mut self.lost)
    }
}

/// Renumber every pick the job holds: setup axes and zeros, operation
/// targets, chains and tool axes. Commit only a complete remap.
pub fn renumber(job: &mut Job, matches: &Matches) -> Vec<Detached> {
    // Slot addresses only have meaning in the job's original import.
    if (!job.step.sha256.is_empty() && job.step.sha256 != matches.old.sha256)
        || job.check_step_frame(matches.old).is_err()
    {
        return vec![Detached {
            kind: "job",
            id: job.step.filename.clone(),
            picks: vec!["original STEP product".into()],
        }];
    }
    let mut renumber = Renumber {
        matches,
        lost: Vec::new(),
    };
    let mut detached = Vec::new();
    let mut candidate = job.clone();
    for setup in &mut candidate.setups {
        for axis in [&mut setup.axes.z, &mut setup.axes.x] {
            if let Some(pick) = axis.from.as_mut() {
                renumber.pick(pick);
            }
        }
        if let Some(pick) = setup.origin.pick.as_mut() {
            renumber.pick(pick);
        }
        let lost = renumber.take();
        if !lost.is_empty() {
            detached.push(Detached {
                kind: "setup",
                id: setup.id.clone(),
                picks: lost,
            });
        }
    }
    for operation in &mut candidate.operations {
        let swarf = operation.kind == crate::spec::OpKind::SwarfFinish;
        if let Some(targets) = operation.targets.as_mut() {
            renumber.targets(targets, swarf);
        }
        if operation.kind == crate::spec::OpKind::WrappedPocket
            && let Some(datum) = operation
                .geometry
                .as_mut()
                .and_then(|geometry| geometry.get_mut("wrap_face"))
                .filter(|datum| !datum.is_null())
        {
            renumber.context("Wrap cylinder", |r| {
                let Some(mut face) = datum.as_u64().and_then(|id| usize::try_from(id).ok()) else {
                    r.lost.push("invalid face reference".into());
                    return;
                };
                r.face(&mut face);
                *datum = Value::from(face);
            });
        }
        if let Some(targets) = operation.unresolved_targets.as_mut() {
            let swarf = swarf || targets.swarf.is_some();
            renumber.context("Previous method", |r| r.targets(targets, swarf));
        }
        renumber
            .lost
            .extend(renumber_settings(&mut operation.overrides, matches));
        for group in &mut operation.group_overrides {
            renumber.context("Finish group", |r| {
                for face in &mut group.selector.faces {
                    let mut slot = face.0 as usize;
                    r.face(&mut slot);
                    match u32::try_from(slot) {
                        Ok(id) => face.0 = id,
                        Err(_) => r.lost.push(format!("face-{}", face.0)),
                    }
                }
            });
        }
        if let Some(Orientation::ToolAxis {
            from: Some(pick), ..
        }) = operation.orientation.as_mut()
        {
            renumber.pick(pick);
        }
        let lost = renumber.take();
        if !lost.is_empty() {
            detached.push(Detached {
                kind: "operation",
                id: operation.id.clone(),
                picks: lost,
            });
        }
    }
    if detached.is_empty() {
        candidate.step.sha256.clone_from(&matches.new.sha256);
        candidate.step.product = Some(crate::bodies::product(matches.new));
        candidate.step.frame = matches.new.step_frame();
        candidate.step.mesh_limit_mm = matches.new.mesh_limit_mm();
        *job = candidate;
    }
    detached
}

/// Remap only declared operation settings with part references. Both a
/// native override and a workbench edit may survive to a later plan.
pub fn renumber_settings(
    values: &mut serde_json::Map<String, Value>,
    matches: &Matches,
) -> Vec<String> {
    use crate::spec::settings as fields;
    let mut lost = Vec::new();
    let mut replacements = Vec::new();
    for (key, value) in values.iter() {
        let setting = fields::PART_POINTS
            .iter()
            .copied()
            .chain([
                &fields::START_POINT,
                &fields::PROFILE_ENTRY,
                &fields::BOUNDARY,
                &fields::CONTAINMENT,
                &fields::AVOID,
            ])
            .find(|field| key == field.native || key == field.client);
        if setting.is_none() {
            continue;
        }
        let mut next = value.clone();
        let picks = renumber_value(&mut next, matches);
        if let Some(field) = setting {
            lost.extend(
                picks
                    .into_iter()
                    .map(|pick| format!("{} · {pick}", field.label)),
            );
        } else {
            lost.extend(picks);
        }
        replacements.push((key.clone(), next));
    }
    if lost.is_empty() {
        values.extend(replacements);
    }
    lost
}

/// Renumber a client value that names picks, as `face-3`, `edge-7` or an
/// AxisPick object, anywhere inside it.
pub fn renumber_value(value: &mut Value, matches: &Matches) -> Vec<String> {
    let mut renumber = Renumber {
        matches,
        lost: Vec::new(),
    };
    fn reference<T: serde::de::DeserializeOwned + Serialize>(
        value: &mut Value,
        renumber: &mut Renumber,
        update: impl FnOnce(&mut Renumber, &mut T),
    ) {
        let Ok(mut typed) = T::deserialize(&*value) else {
            renumber.lost.push("invalid geometry reference".into());
            return;
        };
        update(renumber, &mut typed);
        *value = serde_json::to_value(typed).expect("serializable geometry reference");
    }

    fn walk(key: &str, value: &mut Value, renumber: &mut Renumber) {
        match key {
            "axial" if value.is_object() => {
                // Keep omitted defaults omitted in the client document.
                let Ok(mut axial) = serde_json::from_value::<crate::AxialSelection>(value.clone())
                else {
                    renumber.lost.push("invalid hole selection".into());
                    return;
                };
                renumber.axial(&mut axial);
                if value.get("exclude").is_some() {
                    value["exclude"] = serde_json::json!(axial.exclude);
                }
                if value.get("containment").is_some() {
                    value["containment"] = serde_json::json!(axial.containment);
                }
                return;
            }
            "faceContours" if value.is_object() => {
                renumber.context("Face Contours", |r| walk("", value, r));
                return;
            }
            "face_references" if !value.is_array() => {
                return reference(value, renumber, |r, v| r.face_reference(v));
            }
            "edge_references" if !value.is_array() => {
                return reference(value, renumber, |r, v| r.edge_reference(v));
            }
            "chains" | "stockChains" if value.is_array() => {
                let label = if key == "chains" {
                    "Chain"
                } else {
                    "Stock contour"
                };
                for (n, item) in value.as_array_mut().unwrap().iter_mut().enumerate() {
                    let label = format!("{label} {}", n + 1);
                    renumber.context(&label, |r| {
                        let Ok(mut chain) =
                            serde_json::from_value::<crate::GeometryChain>(item.clone())
                        else {
                            r.lost.push("invalid chain".into());
                            return;
                        };
                        r.chain(&mut chain);
                        item["edges"] = serde_json::json!(chain.edges);
                        if item.get("waypoints").is_some() {
                            item["waypoints"] = serde_json::json!(chain.waypoints);
                        }
                        if chain.reversed || item.get("reversed").is_some() {
                            item["reversed"] = Value::Bool(chain.reversed);
                        }
                    });
                }
                return;
            }
            "face" | "faces" | "protected_faces" | "edge" | "edges"
                if value.is_u64() || value.is_string() =>
            {
                let numeric = value.is_u64();
                let slot = value.as_u64().or_else(|| value.as_str()?.parse().ok());
                if let Some(slot) = slot {
                    let mut index = slot as usize;
                    if matches!(key, "face" | "faces" | "protected_faces") {
                        renumber.face(&mut index);
                    } else {
                        renumber.edge(&mut index);
                    }
                    *value = if numeric {
                        Value::from(index)
                    } else {
                        Value::String(index.to_string())
                    };
                } else if let Value::String(name) = value {
                    renumber.named(name);
                }
                return;
            }
            _ => {}
        }
        match value {
            Value::String(name) if key == "features" => renumber.feature(name),
            Value::String(name) if matches!(key, "pick" | "from") => renumber.named(name),
            Value::Array(items) => items.iter_mut().for_each(|item| walk(key, item, renumber)),
            Value::Object(fields) => {
                // A station is measured along the edge's native samples.
                // Reversing their order must preserve the selected point.
                if let Some(edge) = fields.get("edge")
                    && let Some(slot) = edge.as_u64().map(|n| n as usize).or_else(|| {
                        let id = edge.as_str()?;
                        id.strip_prefix("edge-").unwrap_or(id).parse().ok()
                    })
                    && renumber.matches.reversed_edges.contains(&slot)
                    && let Some(at) = fields.get("at").and_then(Value::as_f64)
                {
                    fields.insert("at".into(), Value::from(1. - at));
                }
                for (key, item) in fields {
                    if key == "rotaryAxis" {
                        renumber.context("Rotary axis", |r| walk(key, item, r));
                    } else {
                        walk(key, item, renumber);
                    }
                }
            }
            _ => {}
        }
    }
    let mut candidate = value.clone();
    walk("", &mut candidate, &mut renumber);
    if renumber.lost.is_empty() {
        *value = candidate;
    }
    renumber.take()
}

/// The counts of a match between two parts.
pub fn report(old: &Part, new: &Part, matches: &Matches, detached: Vec<Detached>) -> Report {
    let size = |part: &Part| std::array::from_fn(|i| part.bbox.max[i] - part.bbox.min[i]);
    let lost_ids: Vec<usize> = faces(old)
        .into_keys()
        .filter(|id| !matches.faces.contains_key(id))
        .collect();
    let edge_count = old
        .model
        .as_ref()
        .map_or(0, |model| model.edge_faces().len());
    let lost_edges: Vec<usize> = (0..edge_count)
        .filter(|id| !matches.edges.contains_key(id))
        .collect();
    Report {
        size: Size {
            before: size(old),
            after: size(new),
        },
        faces: Counts {
            kept: matches.faces.len() - matches.moved_faces.len() - matches.resized_faces.len(),
            resized_ids: matches.resized_faces.clone(),
            moved: matches.moved_faces.len(),
            lost: lost_ids.len(),
            moved_ids: matches.moved_faces.keys().copied().collect(),
            lost_ids,
            moved_by: matches.moved_faces.clone(),
        },
        edges: Counts {
            kept: matches.edges.len() - matches.moved_edges.len() - matches.resized_edges.len(),
            resized_ids: matches.resized_edges.clone(),
            moved: matches.moved_edges.len(),
            lost: lost_edges.len(),
            moved_ids: matches.moved_edges.keys().copied().collect(),
            lost_ids: lost_edges,
            moved_by: matches.moved_edges.clone(),
        },
        detached,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Setup, analyse_step, tool_axis};

    const BLIND_HOLE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/blind-hole.step");
    const MOVED: &[u8] = include_bytes!("../../../cam/fixtures/coupons/blind-hole-moved.step");

    fn hole(part: &Part) -> usize {
        part.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|face| face["kind"] == "cylinder")
            .and_then(|face| face["id"].as_u64())
            .unwrap() as usize
    }

    /// The same model keeps every face and edge where it was.
    #[test]
    fn the_same_model_keeps_every_pick() {
        let part = analyse_step(BLIND_HOLE).unwrap();
        let found = matches(&part, &part);
        let faces = part.analysis["faces"].as_array().unwrap().len();
        assert_eq!(found.faces.len(), faces);
        assert!(found.faces.iter().all(|(old, new)| old == new));
        assert!(found.moved_faces.is_empty());
        assert_eq!(
            found.edges.len(),
            part.mesh["edges"].as_array().unwrap().len()
        );
    }

    /// With the hole moved 6 mm, a zero and a target on its wall follow it:
    /// the wall is matched as moved and the picks renumbered to it.
    #[test]
    fn a_zero_and_a_target_on_a_moved_hole_follow_it() {
        let (old, new) = (
            analyse_step(BLIND_HOLE).unwrap(),
            analyse_step(MOVED).unwrap(),
        );
        let found = matches(&old, &new);
        let (wall, moved_wall) = (hole(&old), hole(&new));
        assert_eq!(found.faces.get(&wall), Some(&moved_wall));
        assert!(found.moved_faces.contains_key(&wall));
        let mut setup = Setup::default();
        setup.origin.pick = Some(AxisPick::Face(wall));
        let mut job = Job {
            setups: vec![setup],
            operations: vec![
                crate::Operation {
                    id: "hole-wall".into(),
                    targets: Some(crate::OperationTargets {
                        faces: vec![wall as u64],
                        ..Default::default()
                    }),
                    ..crate::Operation::new(crate::spec::OpKind::Holes)
                },
                crate::Operation {
                    id: "wall-finish".into(),
                    group_overrides: serde_json::from_value(serde_json::json!([
                        {"selector":{"faces":[wall]},"params":{"leaveFloors":0.15}}
                    ]))
                    .unwrap(),
                    ..crate::Operation::new(crate::spec::OpKind::OutsideProfile)
                },
                crate::Operation {
                    id: "surface-finish".into(),
                    group_overrides: serde_json::from_value(serde_json::json!([
                        {"selector":{"faces":[wall]},"params":{"machineOverOpenings":false}}
                    ]))
                    .unwrap(),
                    ..crate::Operation::new(crate::spec::OpKind::ParallelFinish)
                },
            ],
            ..Job::default()
        };
        let detached = renumber(&mut job, &found);
        assert!(detached.is_empty(), "{detached:?}");
        assert_eq!(job.setups[0].origin.pick, Some(AxisPick::Face(moved_wall)));
        assert_eq!(
            job.operations[0].targets.as_ref().unwrap().faces,
            [moved_wall as u64]
        );
        assert_eq!(
            job.operations[1].group_overrides[0].selector.faces,
            [chipwise_geom::FaceId(moved_wall as u32)]
        );
        let surface = &job.operations[2].group_overrides[0];
        assert_eq!(
            surface.selector.faces,
            [chipwise_geom::FaceId(moved_wall as u32)]
        );
        assert_eq!(surface.params["machineOverOpenings"].as_bool(), Some(false));
        let mut unreconciled = Job::default();
        let mut wall_operation = job.operations[1].clone();
        wall_operation.group_overrides[0].selector.faces = vec![chipwise_geom::FaceId(9999)];
        unreconciled.operations.push(wall_operation);
        let pins = unreconciled.operations[0].group_overrides.clone();
        let detached = renumber(&mut unreconciled, &found);
        assert_eq!(detached[0].picks, ["Finish group · face-9999"]);
        assert_eq!(unreconciled.operations[0].group_overrides, pins);
        assert!(unreconciled.step.sha256.is_empty());
        let centre = tool_axis::pick_point(&new, AxisPick::Face(moved_wall)).unwrap();
        assert!((centre[0] - 6.).abs() < 1e-9 && centre[1].abs() < 1e-9);
        // A pick the new model has no match for keeps its number and is reported.
        let mut lost = Job {
            setups: vec![Setup::default()],
            ..Job::default()
        };
        lost.setups[0].origin.pick = Some(AxisPick::Face(9999));
        let detached = renumber(&mut lost, &found);
        assert_eq!(detached[0].picks, ["face-9999"]);
        assert_eq!(lost.setups[0].origin.pick, Some(AxisPick::Face(9999)));
        let report = report(&old, &new, &found, Vec::new());
        assert_eq!(report.faces.lost, 0);
        assert!(report.faces.lost_ids.is_empty());
        assert!(report.faces.moved_ids.contains(&wall));
        assert_eq!(report.faces.moved, report.faces.moved_ids.len());
        // The hole went 6 mm along X, and its rim edges with it.
        let six =
            |by: &[f64; 3]| (by[0] - 6.).abs() < 1e-6 && by[1].abs() < 1e-6 && by[2].abs() < 1e-6;
        assert!(
            six(&report.faces.moved_by[&wall]),
            "{:?}",
            report.faces.moved_by
        );
        assert_eq!(report.edges.lost, 0, "{:?}", report.edges.lost_ids);
        assert!(report.edges.moved > 0);
        assert!(
            report.edges.moved_by.values().all(six),
            "{:?}",
            report.edges.moved_by
        );
        // The hole moved inside the same 40 x 30 x 12 plate.
        assert_eq!(report.size.before, [40., 30., 12.]);
        assert_eq!(report.size.after, [40., 30., 12.]);
    }

    /// A plate 2 mm thinner with a through hole instead of the blind one:
    /// the size line shows the change and the faces with no match are named.
    #[test]
    fn a_changed_part_reports_its_size_and_lost_faces() {
        const DRILLED: &[u8] = include_bytes!("../../../cam/fixtures/coupons/drilled-plate.step");
        let (old, new) = (
            analyse_step(BLIND_HOLE).unwrap(),
            analyse_step(DRILLED).unwrap(),
        );
        let found = matches(&old, &new);
        let report = report(&old, &new, &found, Vec::new());
        assert_eq!(report.size.before, [40., 30., 12.]);
        assert_eq!(report.size.after, [40., 30., 10.]);
        assert!(!report.faces.lost_ids.is_empty());
        assert_eq!(report.faces.lost, report.faces.lost_ids.len());
        assert!(
            report
                .faces
                .lost_ids
                .iter()
                .all(|id| !found.faces.contains_key(id))
        );
        let json = serde_json::to_value(&report).unwrap();
        assert!(json["faces"]["lostIds"].is_array(), "{json}");
    }

    #[test]
    fn client_targets_remap_numeric_slots_without_editing_labels() {
        let part = analyse_step(BLIND_HOLE).unwrap();
        let found = Matches {
            faces: BTreeMap::from([(2, 4)]),
            edges: BTreeMap::from([(2, 7)]),
            ..matches(&part, &part)
        };
        let mut value = serde_json::json!({"faces":[2],"edges":["2","edge-2"],
            "name":"face-2"});
        assert!(renumber_value(&mut value, &found).is_empty());
        assert_eq!(
            value,
            serde_json::json!({"faces":[4],"edges":["7","edge-7"],
            "name":"face-2"})
        );
    }

    #[test]
    fn picked_containment_remaps_edges_or_reports_detachment() {
        let part = analyse_step(BLIND_HOLE).unwrap();
        let found = Matches {
            edges: BTreeMap::from([(2, 7), (3, 5)]),
            ..matches(&part, &part)
        };
        let mut linked = serde_json::from_value(serde_json::json!({
            "containment": {"edges": ["edge-2", "edge-3"]},
            "boundary": {"source": {"kind": "edgeLoop", "edges": ["edge-2"]}}
        }))
        .unwrap();
        assert!(renumber_settings(&mut linked, &found).is_empty());
        assert_eq!(
            linked["containment"]["edges"],
            serde_json::json!(["edge-7", "edge-5"])
        );
        assert_eq!(
            linked["boundary"]["source"]["edges"],
            serde_json::json!(["edge-7"])
        );
        linked["containment"]["edges"][1] = serde_json::json!("edge-999");
        let before = linked.clone();
        assert!(!renumber_settings(&mut linked, &found).is_empty());
        assert_eq!(linked, before);
    }

    #[test]
    fn a_lost_exclusion_never_silently_adds_another_drill_site() {
        let part = analyse_step(BLIND_HOLE).unwrap();
        let found = matches(&part, &part);
        let mut value =
            serde_json::json!({"axial":{"mode":"sameDiameter","exclude":["gone/face-9999"]}});
        let original = value.clone();
        let lost = renumber_value(&mut value, &found);
        assert!(lost.iter().any(|s| s.contains("Excluded drill site")));
        assert_eq!(value, original);
        let mut point = serde_json::json!({"axial":{"mode":"points","points":[
            {"id":"face-9999","position":[1,2,3],"bottomZ":-4}
        ]}});
        let initial = point.clone();
        assert!(renumber_value(&mut point, &found).is_empty());
        assert_eq!(point, initial);
    }

    #[test]
    fn equal_candidates_on_either_side_do_not_win_by_order() {
        let one = BTreeMap::from([(1, 0.)]);
        let two = BTreeMap::from([(3, 0.), (2, 0.)]);
        for (old, new) in [(&one, &two), (&two, &one)] {
            let mut kept = BTreeMap::new();
            pair(
                old,
                new,
                |a, b| Some(matching::Change::Shift([a - b, 0., 0.])),
                &mut kept,
                &mut BTreeMap::new(),
            );
            assert!(kept.is_empty());
        }
    }

    #[test]
    fn reissue_typed_references_and_reject_a_reused_slot_atomically() {
        let old = analyse_step(BLIND_HOLE).unwrap();
        let new = analyse_step(MOVED).unwrap();
        let mut found = matches(&old, &new);
        let wall = hole(&old);
        let edge = *found.moved_edges.keys().next().unwrap();
        let mut targets = crate::OperationTargets {
            face_references: vec![old.face_reference(wall).unwrap()],
            edge_references: vec![old.edge_reference(edge).unwrap()],
            edges: vec!["2".into()],
            ..Default::default()
        };
        let mut chain = old
            .geometry_chain(&[format!("edge-{edge}")], false)
            .unwrap();
        assert!(chain.closed);
        chain.waypoints.clone_from(&chain.edges);
        targets.chains.push(chain.clone());
        targets.stock_chains.push(chain);
        let mut raw = serde_json::to_value(&targets).unwrap();
        assert!(renumber_value(&mut raw, &found).is_empty());
        assert_eq!(
            raw["face_references"][0],
            serde_json::json!(new.face_reference(hole(&new)))
        );
        let next_edge = new.edge_reference(found.edges[&edge]).unwrap();
        assert_eq!(raw["edge_references"][0], serde_json::json!(next_edge));
        assert_eq!(
            raw["chains"][0]["waypoints"],
            serde_json::json!([format!("edge-{}", found.edges[&edge])])
        );
        let mut job = Job {
            operations: vec![crate::Operation {
                targets: Some(targets),
                ..crate::Operation::new(crate::spec::OpKind::Holes)
            }],
            ..Job::default()
        };
        found.edges.insert(2, 7);
        let before = serde_json::to_value(&job).unwrap();
        let next = found.faces.remove(&wall).unwrap();
        assert!(new.face_reference(wall).is_some());
        assert!(!renumber(&mut job, &found).is_empty());
        assert_eq!(serde_json::to_value(&job).unwrap(), before);
        found.faces.insert(wall, next);
        assert!(renumber(&mut job, &found).is_empty());
        let updated = job.operations[0].targets.as_ref().unwrap();
        assert_eq!(updated.face_references, [new.face_reference(next).unwrap()]);
        assert_eq!(updated.edges, ["7"]);
        for chain in [&updated.chains[0], &updated.stock_chains[0]] {
            assert_eq!(chain.edges, [format!("edge-{}", found.edges[&edge])]);
            assert_eq!(chain.waypoints, chain.edges);
        }
    }

    #[test]
    fn feature_ids_require_their_original_faces() {
        let old = analyse_step(BLIND_HOLE).unwrap();
        let new = analyse_step(MOVED).unwrap();
        let mut found = matches(&old, &new);
        let feature = old.analysis["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                f["faces"]
                    .as_array()
                    .unwrap()
                    .contains(&Value::from(hole(&old)))
            })
            .unwrap();
        let mut targets = serde_json::json!({"features":[feature["id"].clone()]});
        let mut next = targets.clone();
        assert!(renumber_value(&mut next, &found).is_empty());
        found.faces.remove(&hole(&old));
        assert_eq!(
            renumber_value(&mut targets, &found),
            [feature["id"].as_str().unwrap()]
        );
    }
}
