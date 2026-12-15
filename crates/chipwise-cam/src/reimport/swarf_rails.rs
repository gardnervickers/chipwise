//! Recover an unchanged straight rail span when its edge is split into pieces.

use chipwise_geom::{Point3, Unit3};
use std::collections::BTreeMap;

use super::{Matches, SAME};
use crate::{GeometryChain, Part};

pub(super) fn remap_split(chain: &GeometryChain, matches: &Matches<'_>) -> Option<GeometryChain> {
    let old = matches.old.chain_steps(chain)?;
    if old
        .iter()
        .all(|(edge, _)| matches.edges.contains_key(edge) && !matches.resized_edges.contains(edge))
    {
        return None;
    }
    let mut split = false;
    let mut expected = Vec::new();
    let mut spans = BTreeMap::new();
    for (edge, forward) in old {
        let start = expected.len();
        let replacements = (!matches.edges.contains_key(&edge)
            || matches.resized_edges.contains(&edge))
        .then(|| split_span(matches, edge))
        .flatten();
        if let Some(mut replacements) = replacements {
            split = true;
            if !forward {
                replacements.reverse();
            }
            expected.extend(
                replacements
                    .into_iter()
                    .map(|(id, along)| (id, along == forward)),
            );
        } else {
            expected.push((
                *matches.edges.get(&edge)?,
                forward ^ matches.reversed_edges.contains(&edge),
            ));
        }
        spans.insert(format!("edge-{edge}"), start..expected.len());
    }
    if !split {
        return None;
    }
    let mut waypoints = Vec::new();
    for old in &chain.waypoints {
        waypoints.extend(
            expected[spans.get(old)?.clone()]
                .iter()
                .map(|(id, _)| format!("edge-{id}")),
        );
    }
    let mut candidate = GeometryChain {
        edges: expected
            .iter()
            .map(|(id, _)| format!("edge-{id}"))
            .collect(),
        waypoints,
        ..chain.clone()
    };
    let senses = matches
        .new
        .chain_steps(&candidate)?
        .into_iter()
        .collect::<BTreeMap<_, _>>();
    let mut flip = None;
    for (edge, sense) in expected {
        let reverse = sense != *senses.get(&edge)?;
        if flip
            .replace(reverse)
            .is_some_and(|previous| previous != reverse)
        {
            return None;
        }
    }
    candidate.reversed ^= flip?;
    Some(candidate)
}

fn points(part: &Part, id: usize) -> Option<Vec<Point3>> {
    let flat: Vec<f64> = serde_json::from_value(part.mesh["edges"].get(id)?.clone()).ok()?;
    let (points, tail) = flat.as_chunks::<3>();
    (tail.is_empty() && points.len() >= 2 && flat.iter().all(|v| v.is_finite()))
        .then(|| points.iter().map(|&p| Point3::from_array(p)).collect())
}

fn split_span(matches: &Matches<'_>, old: usize) -> Option<Vec<(usize, bool)>> {
    let original = points(matches.old, old)?;
    let (a, b) = (*original.first()?, *original.last()?);
    let length = a.distance(b);
    let axis = Unit3::new(b - a)?.get();
    let interval = |points: &[Point3]| {
        let mut stations = Vec::with_capacity(points.len());
        for &p in points {
            let offset = p - a;
            let station = offset.dot(axis);
            if station < -SAME
                || station > length + SAME
                || (offset - axis * station).length() > SAME
            {
                return None;
            }
            stations.push(station);
        }
        let (start, end) = (stations[0], *stations.last()?);
        let along = start < end;
        if start == end
            || stations
                .windows(2)
                .any(|s| if along { s[0] > s[1] } else { s[0] < s[1] })
        {
            return None;
        }
        Some((start.min(end), start.max(end), along))
    };
    interval(&original)?;
    let edges = matches.new.mesh["edges"].as_array()?;
    let mut spans = (0..edges.len())
        .filter_map(|id| {
            let (start, end, along) = interval(&points(matches.new, id)?)?;
            Some((start, end, id, along))
        })
        .collect::<Vec<_>>();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    if spans.len() < 2 || spans.first()?.0.abs() > SAME || (length - spans.last()?.1).abs() > SAME {
        return None;
    }
    if spans.windows(2).any(|s| (s[0].1 - s[1].0).abs() > SAME) {
        return None;
    }
    Some(
        spans
            .into_iter()
            .map(|(_, _, id, along)| (id, along))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Job, Operation, OperationTargets, reimport, spec::OpKind};
    use serde_json::json;

    #[test]
    fn reimport_and_reopen_keep_manual_points_when_an_upper_rail_splits() {
        let part = |mesh| Part {
            model: None,
            sha256: String::new(),
            bbox: crate::Bounds {
                min: [0.; 3],
                max: [60., 0., 20.],
            },
            analysis: json!({}),
            mesh,
        };
        let old = part(json!({"edges":[[0,0,0,40,0,0], [0,0,20,60,0,20]],
            "edge_vertices":[[0,1],[2,3]]}));
        // The old upper edge becomes three. The new canonical walk
        // runs backward and the middle edge's native samples run forward.
        let mesh = json!({"edges":[[0,0,0,40,0,0], [15,0,20,0,0,20], [15,0,20,45,0,20], [60,0,20,45,0,20]],
            "edge_vertices":[[0,1],[5,6],[5,4],[3,4]]});
        let new = part(mesh.clone());
        let mut found = reimport::matches(&old, &new);
        found.edges.insert(0, 0);
        let manual = json!({"mode":"manual","pairs":[{"lower":[10.,0.,0.],"upper":[30.,0.,20.]}]});
        let mut job = Job {
            operations: vec![Operation {
            targets: Some(serde_json::from_value::<OperationTargets>(json!({
                "chains":[{"edges":["edge-0"],"closed":false},{"edges":["edge-1"],"waypoints":["edge-1"],"closed":false}],
                "swarf":manual,
            })).unwrap()),
            ..Operation::new(OpKind::SwarfFinish)
        }],
            ..Default::default()
        };
        let mut client = serde_json::to_value(&job.operations[0].targets).unwrap();
        assert!(
            reimport::renumber_target_value(&mut client, &found, OpKind::SwarfFinish).is_empty()
        );
        assert!(reimport::renumber(&mut job, &found).is_empty());
        let reopened: Job = serde_json::from_str(&serde_json::to_string(&job).unwrap()).unwrap();
        let targets = reopened.operations[0].targets.as_ref().unwrap();
        assert_eq!(serde_json::to_value(&targets.swarf).unwrap(), manual);
        assert_eq!(client, serde_json::to_value(targets).unwrap());
        assert_eq!(
            new.resolve_chain(&targets.chains[1]).unwrap(),
            [
                [0., 0., 20.],
                [15., 0., 20.],
                [45., 0., 20.],
                [60., 0., 20.]
            ]
        );
        assert!(targets.chains[1].reversed);
        assert_eq!(targets.chains[1].waypoints, ["edge-1", "edge-2", "edge-3"]);

        let mut ambiguous = mesh;
        ambiguous["edges"]
            .as_array_mut()
            .unwrap()
            .push(json!([15, 0, 20, 45, 0, 20]));
        let ambiguous = part(ambiguous);
        let found = reimport::matches(&old, &ambiguous);
        let chain = old.geometry_chain(&["edge-1".into()], false).unwrap();
        assert!(remap_split(&chain, &found).is_none());
    }
}
