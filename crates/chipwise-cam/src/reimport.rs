//! Moving a job onto a changed model. Faces and edges of the new STEP are
//! matched to the old by their geometry, and every pick the job holds is
//! renumbered through the match. A pick with no match is left as it was and
//! reported, never moved onto another face.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::Value;

use crate::{Job, Orientation, Part};
use chipwise_ops_rotary::indexed::AxisPick;

/// Centroids and edge ends this close are the same place (mm).
const SAME: f64 = 1e-3;

/// Old face and edge numbers to new ones.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Matches {
    pub faces: BTreeMap<usize, usize>,
    pub edges: BTreeMap<usize, usize>,
    /// Faces matched by shape after moving: same kind, size and direction.
    pub moved_faces: BTreeSet<usize>,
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
}

#[derive(Clone, Debug, Serialize)]
pub struct Detached {
    /// `setup` or `operation`.
    pub kind: &'static str,
    pub id: String,
    /// The old picks with no match, such as `face-3`.
    pub picks: Vec<String>,
}

struct Face {
    kind: String,
    area: f64,
    centroid: [f64; 3],
    direction: Option<[f64; 3]>,
    radius: Option<f64>,
}

fn faces(part: &Part) -> BTreeMap<usize, Face> {
    part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|face| {
            let read = |key: &str| serde_json::from_value::<[f64; 3]>(face[key].clone()).ok();
            Some((
                face["id"].as_u64()? as usize,
                Face {
                    kind: face["kind"].as_str()?.to_owned(),
                    area: face["area"].as_f64()?,
                    centroid: read("centroid")?,
                    direction: read("direction"),
                    radius: face["radius"].as_f64(),
                },
            ))
        })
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

/// Each edge's ends and middle, as a polyline from the mesh.
fn edges(part: &Part) -> Vec<Option<[[f64; 3]; 3]>> {
    part.mesh["edges"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|edge| {
            let points: Vec<[f64; 3]> = edge
                .as_array()?
                .chunks_exact(3)
                .map(|p| std::array::from_fn(|i| p[i].as_f64().unwrap_or(f64::NAN)))
                .collect();
            Some([*points.first()?, points[points.len() / 2], *points.last()?])
        })
        .collect()
}

/// Match the new part's faces and edges to the old's.
pub fn matches(old: &Part, new: &Part) -> Matches {
    let (before, after) = (faces(old), faces(new));
    let mut matched = Matches::default();
    let mut taken = BTreeSet::new();
    // In place: alike and at the same centroid.
    for (id, face) in &before {
        if let Some((new_id, _)) = after.iter().find(|(new_id, candidate)| {
            !taken.contains(*new_id)
                && alike(face, candidate)
                && distance(face.centroid, candidate.centroid) <= SAME
        }) {
            matched.faces.insert(*id, *new_id);
            taken.insert(*new_id);
        }
    }
    // Moved: the one alike face left, nearest first, when no other is as
    // near.
    for (id, face) in &before {
        if matched.faces.contains_key(id) {
            continue;
        }
        let mut candidates: Vec<(f64, usize)> = after
            .iter()
            .filter(|(new_id, candidate)| !taken.contains(*new_id) && alike(face, candidate))
            .map(|(new_id, candidate)| (distance(face.centroid, candidate.centroid), *new_id))
            .collect();
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
        if let Some(&(nearest, new_id)) = candidates.first()
            && candidates.get(1).is_none_or(|next| next.0 - nearest > SAME)
        {
            matched.faces.insert(*id, new_id);
            matched.moved_faces.insert(*id);
            taken.insert(new_id);
        }
    }
    let (before, after) = (edges(old), edges(new));
    let same = |a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]| {
        distance(a[1], b[1]) <= SAME
            && (distance(a[0], b[0]) <= SAME && distance(a[2], b[2]) <= SAME
                || distance(a[0], b[2]) <= SAME && distance(a[2], b[0]) <= SAME)
    };
    let mut taken = BTreeSet::new();
    for (id, edge) in before.iter().enumerate() {
        let Some(edge) = edge else {
            continue;
        };
        if let Some(new_id) = after.iter().enumerate().position(|(new_id, candidate)| {
            !taken.contains(&new_id) && candidate.as_ref().is_some_and(|c| same(edge, c))
        }) {
            matched.edges.insert(id, new_id);
            taken.insert(new_id);
        }
    }
    matched
}

/// Renumbers picks, recording the ones with no match.
struct Renumber<'a> {
    matches: &'a Matches,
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

    fn take(&mut self) -> Vec<String> {
        std::mem::take(&mut self.lost)
    }
}

/// Renumber every pick the job holds: setup axes and zeros, operation
/// targets, chains and tool axes. Picks with no match keep their numbers
/// and are reported.
pub fn renumber(job: &mut Job, matches: &Matches) -> Vec<Detached> {
    let mut renumber = Renumber {
        matches,
        lost: Vec::new(),
    };
    let mut detached = Vec::new();
    for setup in &mut job.setups {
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
    for operation in &mut job.operations {
        if let Some(targets) = operation.targets.as_mut() {
            for face in &mut targets.faces {
                let mut index = *face as usize;
                renumber.face(&mut index);
                *face = index as u64;
            }
            for edge in &mut targets.edges {
                renumber.named(edge);
            }
            for chain in &mut targets.chains {
                for edge in &mut chain.edges {
                    renumber.named(edge);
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
    detached
}

/// Renumber a client value that names picks, as `face-3`, `edge-7` or an
/// AxisPick object, anywhere inside it.
pub fn renumber_value(value: &mut Value, matches: &Matches) -> Vec<String> {
    let mut renumber = Renumber {
        matches,
        lost: Vec::new(),
    };
    fn walk(value: &mut Value, renumber: &mut Renumber) {
        match value {
            Value::String(name) => renumber.named(name),
            Value::Array(items) => items.iter_mut().for_each(|item| walk(item, renumber)),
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
                for item in fields.values_mut() {
                    walk(item, renumber);
                }
            }
            _ => {}
        }
    }
    walk(value, &mut renumber);
    renumber.take()
}

/// The counts of a match between two parts.
pub fn report(old: &Part, new: &Part, matches: &Matches, detached: Vec<Detached>) -> Report {
    let size = |part: &Part| std::array::from_fn(|i| part.bbox.max[i] - part.bbox.min[i]);
    let lost_ids: Vec<usize> = faces(old)
        .into_keys()
        .filter(|id| !matches.faces.contains_key(id))
        .collect();
    let edge_count = old.mesh["edges"].as_array().map_or(0, Vec::len);
    Report {
        size: Size {
            before: size(old),
            after: size(new),
        },
        faces: Counts {
            kept: matches.faces.len() - matches.moved_faces.len(),
            moved: matches.moved_faces.len(),
            lost: lost_ids.len(),
            moved_ids: matches.moved_faces.iter().copied().collect(),
            lost_ids,
        },
        edges: Counts {
            kept: matches.edges.len(),
            moved: 0,
            lost: edge_count - matches.edges.len(),
            ..Counts::default()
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
        assert!(found.moved_faces.contains(&wall));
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
                ..Default::default()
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
}
