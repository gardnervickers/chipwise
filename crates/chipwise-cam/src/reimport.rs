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
    /// Faces matched by shape after moving (same kind, size and
    /// direction), with how far their centroids moved (mm).
    pub moved_faces: BTreeMap<usize, [f64; 3]>,
    /// Edges matched by shape after moving (same length, ends and middle
    /// shifted together), with how far they moved (mm).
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
    /// `setup`, `operation`, or `body` (the ID is the role).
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

/// Same kind, size and direction, wherever it is.
fn alike(a: &Face, b: &Face) -> bool {
    a.kind == b.kind
        && (a.area - b.area).abs() <= 1e-4 * a.area.max(1.)
        && match (a.radius, b.radius) {
            (Some(x), Some(y)) => (x - y).abs() <= SAME,
            (None, None) => true,
            _ => false,
        }
        && match (a.direction, b.direction) {
            (Some(x), Some(y)) => (0..3).map(|i| x[i] * y[i]).sum::<f64>().abs() > 1. - 1e-9,
            (None, None) => true,
            _ => false,
        }
}

/// Each edge's ends and middle, and its length, from the mesh's polyline.
fn edges(part: &Part) -> Vec<Option<([[f64; 3]; 3], f64)>> {
    part.model
        .iter()
        .flat_map(|model| model.polylines())
        .map(|edge| {
            let points = edge?;
            let length = points
                .windows(2)
                .map(|pair| distance(pair[0], pair[1]))
                .sum();
            Some((
                [*points.first()?, points[points.len() / 2], *points.last()?],
                length,
            ))
        })
        .collect()
}

// Keep the two shortest distances so the answer does not depend on
// enumeration order. A tie in either direction leaves the pick unresolved.
#[derive(Default)]
struct Nearest {
    best: Option<(usize, f64, [f64; 3])>,
    second: Option<f64>,
}

impl Nearest {
    fn offer(&mut self, id: usize, delta: [f64; 3]) {
        let d = distance(delta, [0.; 3]);
        if !d.is_finite() {
            return;
        }
        if self.best.is_none_or(|(_, best, _)| d < best) {
            self.second = self.best.replace((id, d, delta)).map(|(_, d, _)| d);
        } else if self.second.is_none_or(|second| d < second) {
            self.second = Some(d);
        }
    }

    fn unique(&self) -> Option<(usize, [f64; 3])> {
        let (id, d, delta) = self.best?;
        self.second
            .is_none_or(|next| next - d > SAME)
            .then_some((id, delta))
    }
}

fn pair<T>(
    before: &BTreeMap<usize, T>,
    after: &BTreeMap<usize, T>,
    shift: impl Fn(&T, &T) -> Option<[f64; 3]>,
    kept: &mut BTreeMap<usize, usize>,
    moved: &mut BTreeMap<usize, [f64; 3]>,
) {
    let mut taken = std::collections::BTreeSet::new();
    // Reserve stationary geometry before comparing translated shapes.
    for stationary in [true, false] {
        let mut forward = BTreeMap::<usize, Nearest>::new();
        let mut reverse = BTreeMap::<usize, Nearest>::new();
        for (&id, old) in before {
            if kept.contains_key(&id) {
                continue;
            }
            for (&slot, new) in after {
                if taken.contains(&slot) {
                    continue;
                }
                if let Some(by) = shift(old, new) {
                    forward.entry(id).or_default().offer(slot, by);
                    reverse.entry(slot).or_default().offer(id, by);
                }
            }
        }
        for (id, nearest) in forward {
            if let Some((slot, by)) = nearest.unique()
                && reverse[&slot]
                    .unique()
                    .is_some_and(|(other, _)| other == id)
                && (distance(by, [0.; 3]) <= SAME) == stationary
            {
                kept.insert(id, slot);
                taken.insert(slot);
                if !stationary {
                    moved.insert(id, by);
                }
            }
        }
        if kept.len() == before.len() {
            break;
        }
    }
}

/// Match the new part's faces and edges to the old's.
pub fn matches<'a>(old: &'a Part, new: &'a Part) -> Matches<'a> {
    let (before, after) = (faces(old), faces(new));
    let mut matched = Matches {
        old,
        new,
        faces: BTreeMap::new(),
        edges: BTreeMap::new(),
        moved_faces: BTreeMap::new(),
        moved_edges: BTreeMap::new(),
    };
    pair(
        &before,
        &after,
        |a, b| alike(a, b).then(|| std::array::from_fn(|i| b.centroid[i] - a.centroid[i])),
        &mut matched.faces,
        &mut matched.moved_faces,
    );
    let indexed = |part| {
        edges(part)
            .into_iter()
            .enumerate()
            .filter_map(|(i, edge)| Some((i, edge?)))
            .collect::<BTreeMap<_, _>>()
    };
    let shift = |a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]| -> Option<[f64; 3]> {
        let by =
            |from: [f64; 3], to: [f64; 3]| -> [f64; 3] { std::array::from_fn(|i| to[i] - from[i]) };
        let moved = by(a[0], b[0]);
        let reversed = by(a[0], b[2]);
        let along = |d: [f64; 3], ends: [usize; 3]| {
            (0..3).all(|k| distance(by(a[k], b[ends[k]]), d) <= SAME)
        };
        if along(moved, [0, 1, 2]) {
            Some(moved)
        } else if along(reversed, [2, 1, 0]) {
            Some(reversed)
        } else {
            None
        }
    };
    pair(
        &indexed(old),
        &indexed(new),
        |(a, length), (b, other)| {
            if (length - other).abs() > SAME {
                return None;
            }
            shift(a, b)
        },
        &mut matched.edges,
        &mut matched.moved_edges,
    );
    matched
}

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

    fn take(&mut self) -> Vec<String> {
        std::mem::take(&mut self.lost)
    }
}

/// Renumber every pick the job holds: setup axes and zeros, operation
/// targets, chains and tool axes. Commit only a complete remap.
pub fn renumber(job: &mut Job, matches: &Matches) -> Vec<Detached> {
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
        if let Some(targets) = operation.targets.as_mut() {
            for face in &mut targets.faces {
                let mut index = *face as usize;
                renumber.face(&mut index);
                *face = index as u64;
            }
            for edge in &mut targets.edges {
                renumber.edge_name(edge);
            }
            for feature in &mut targets.features {
                renumber.feature(feature);
            }
            for reference in &mut targets.face_references {
                renumber.face_reference(reference);
            }
            for reference in &mut targets.edge_references {
                renumber.edge_reference(reference);
            }
            for chain in targets.chains.iter_mut().chain(&mut targets.stock_chains) {
                for edge in &mut chain.edges {
                    renumber.edge_name(edge);
                }
            }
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
        *job = candidate;
    }
    detached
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
            "face_references" if !value.is_array() => {
                return reference(value, renumber, |r, v| r.face_reference(v));
            }
            "edge_references" if !value.is_array() => {
                return reference(value, renumber, |r, v| r.edge_reference(v));
            }
            "faces" | "edges" if value.is_u64() || value.is_string() => {
                let numeric = value.is_u64();
                let slot = value.as_u64().or_else(|| value.as_str()?.parse().ok());
                if let Some(slot) = slot {
                    let mut index = slot as usize;
                    if key == "faces" {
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
                // A pick written as an AxisPick object.
                if fields.len() == 1
                    && let Ok(mut pick) =
                        serde_json::from_value::<AxisPick>(Value::Object(fields.clone()))
                {
                    renumber.pick(&mut pick);
                    *value = serde_json::to_value(pick).unwrap_or_default();
                    return;
                }
                for (key, item) in fields {
                    walk(key, item, renumber);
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
            kept: matches.faces.len() - matches.moved_faces.len(),
            moved: matches.moved_faces.len(),
            lost: lost_ids.len(),
            moved_ids: matches.moved_faces.keys().copied().collect(),
            lost_ids,
            moved_by: matches.moved_faces.clone(),
        },
        edges: Counts {
            kept: matches.edges.len() - matches.moved_edges.len(),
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
            operations: vec![crate::Operation {
                id: "hole-wall".into(),
                targets: Some(crate::OperationTargets {
                    faces: vec![wall as u64],
                    ..Default::default()
                }),
                ..crate::Operation::new(crate::spec::OpKind::Holes)
            }],
            ..Job::default()
        };
        let detached = renumber(&mut job, &found);
        assert!(detached.is_empty(), "{detached:?}");
        assert_eq!(job.setups[0].origin.pick, Some(AxisPick::Face(moved_wall)));
        assert_eq!(
            job.operations[0].targets.as_ref().unwrap().faces,
            [moved_wall as u64]
        );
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
            "stockChains":[{"edges":["2"]}],"name":"face-2"});
        assert!(renumber_value(&mut value, &found).is_empty());
        assert_eq!(
            value,
            serde_json::json!({"faces":[4],"edges":["7","edge-7"],
            "stockChains":[{"edges":["7"]}],"name":"face-2"})
        );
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
                |a, b| Some([a - b, 0., 0.]),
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
        let chain: crate::GeometryChain =
            serde_json::from_value(serde_json::json!({"edges":["2","edge-2"],"closed":true}))
                .unwrap();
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
            assert_eq!(chain.edges, ["7", "edge-7"]);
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
