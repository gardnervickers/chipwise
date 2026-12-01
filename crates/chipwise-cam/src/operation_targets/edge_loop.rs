//! Stitch one picked STEP cycle using B-rep vertex identity in the part frame.
use std::collections::BTreeMap;

use serde::Deserialize;

use crate::Part;

impl Part {
    /// Resolve unordered workbench edge IDs to a closed polyline, including the repeated start.
    pub fn edge_loop(&self, ids: &[String]) -> Result<Vec<[f64; 3]>, String> {
        let invalid = "Select the edges of one closed loop without branches or gaps.";
        let mut segments = BTreeMap::new();
        let mut incidence = BTreeMap::<usize, Vec<usize>>::new();
        for id in ids {
            let index = id
                .strip_prefix("edge-")
                .and_then(|n| n.parse::<usize>().ok())
                .filter(|n| id == &format!("edge-{n}"))
                .ok_or_else(|| format!("Invalid boundary edge ID {id:?}."))?;
            if segments.contains_key(&index) {
                return Err(format!("Boundary edge {id} was supplied twice."));
            }
            let ends = <[usize; 2]>::deserialize(&self.mesh["edge_vertices"][index])
                .map_err(|_| format!("Unknown or unresolved boundary edge {id}."))?;
            let flat = Vec::<f64>::deserialize(&self.mesh["edges"][index])
                .map_err(|_| format!("Missing polyline for boundary edge {id}."))?;
            let (points, tail) = flat.as_chunks::<3>();
            if !tail.is_empty() || points.len() < 2 || !flat.iter().all(|x| x.is_finite()) {
                return Err(format!("Invalid polyline for boundary edge {id}."));
            }
            for end in ends {
                incidence.entry(end).or_default().push(index);
            }
            segments.insert(index, (ends, points.to_vec()));
        }
        if incidence.values().any(|edges| edges.len() != 2) {
            return Err(invalid.into());
        }
        let (&start, _) = incidence.first_key_value().ok_or(invalid)?;
        let mut cursor = start;
        let mut polyline = Vec::new();
        while let Some(&next) = incidence[&cursor]
            .iter()
            .filter(|i| segments.contains_key(*i))
            .min()
        {
            let (ends, mut points) = segments.remove(&next).expect("indexed edge");
            if ends[0] != cursor {
                points.reverse();
            }
            cursor = if ends[0] == cursor { ends[1] } else { ends[0] };
            if let Some(previous) = polyline.last() {
                if previous != &points[0] {
                    return Err(invalid.into());
                }
                polyline.extend_from_slice(&points[1..]);
            } else {
                polyline = points;
            }
        }
        if cursor != start
            || !segments.is_empty()
            || polyline.len() < 4
            || polyline.first() != polyline.last()
        {
            return Err(invalid.into());
        }
        Ok(polyline)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Bounds;
    use serde_json::{Value, json};

    #[test]
    fn picks_join_in_part_coordinates_and_require_one_topologically_closed_loop() {
        let part = Part {
            sha256: String::new(),
            bbox: Bounds {
                min: [0.; 3],
                max: [6.; 3],
            },
            analysis: Value::Null,
            mesh: json!({
                "edges":[[2,3,4,3,3,5],[3,4,5,3,3,5],[3,4,5,2,3,4],
                    [2,3,4,3,3,5,3,4,5,2,3,4],[3,4,5,2,3,4]],
                "edge_vertices":[[1,2],[3,2],[3,1],[4,4],[3,5]]
            }),
        };
        let pick = |indices: &[usize]| {
            part.edge_loop(
                &indices
                    .iter()
                    .map(|i| format!("edge-{i}"))
                    .collect::<Vec<_>>(),
            )
        };
        let expected = vec![[2., 3., 4.], [3., 3., 5.], [3., 4., 5.], [2., 3., 4.]];
        assert_eq!(pick(&[2, 0, 1]).unwrap(), expected);
        assert_eq!(pick(&[3]).unwrap(), expected);
        for ids in [
            &[][..],
            &[0, 2],
            &[0, 1, 4],
            &[0, 1, 2, 3],
            &[0, 1, 2, 2],
            &[71],
        ] {
            assert!(pick(ids).is_err(), "{ids:?}");
        }
    }

    #[test]
    fn imported_cube_edges_bound_each_face_and_normals_have_right_angles() {
        let part = crate::analyse_step(include_bytes!(
            "../../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let owners = part.edge_faces().unwrap();
        for (face, adjacency) in part.mesh["face_adjacency"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            let picked = owners
                .iter()
                .enumerate()
                .filter(|(_, fs)| fs.contains(&face))
                .map(|(i, _)| format!("edge-{i}"))
                .collect::<Vec<_>>();
            assert_eq!(picked.len(), 4);
            assert_eq!(part.edge_loop(&picked).unwrap().len(), 5);
            let neighbors = adjacency.as_array().unwrap();
            assert_eq!(neighbors.len(), 4);
            assert!(
                neighbors
                    .iter()
                    .all(|n| (n["angleDeg"].as_f64().unwrap() - 90.).abs() < 1e-8)
            );
        }
    }

    #[test]
    fn mold_has_tangent_neighbors_with_reciprocal_angles() {
        let part =
            crate::analyse_step(include_bytes!("../../../../cam/samples/mold.step")).unwrap();
        let adjacency = part.mesh["face_adjacency"].as_array().unwrap();
        let mut tangent = false;
        for (face, neighbors) in adjacency.iter().enumerate() {
            for neighbor in neighbors.as_array().unwrap() {
                let other = neighbor["face"]
                    .as_str()
                    .unwrap()
                    .strip_prefix("face-")
                    .unwrap()
                    .parse::<usize>()
                    .unwrap();
                assert!(
                    adjacency[other]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|n| n["face"] == format!("face-{face}")
                            && n["angleDeg"] == neighbor["angleDeg"])
                );
                tangent |= neighbor["angleDeg"].as_f64().unwrap() < 0.1;
            }
        }
        assert!(tangent);
    }
}
