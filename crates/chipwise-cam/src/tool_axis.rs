//! Tool directions taken from picked part geometry. An operation keeps the
//! pick with the direction, so the direction follows the part when it changes.

use crate::{Job, Orientation, Part};
use chipwise_ops_rotary::indexed::AxisPick;

/// Read a workbench pick such as `face-3` or `edge-12`.
pub fn parse_pick(id: &str) -> Result<AxisPick, String> {
    let index = |rest: &str| {
        rest.parse::<usize>()
            .map_err(|_| format!("Unknown STEP pick {id}"))
    };
    if let Some(rest) = id.strip_prefix("face-") {
        return index(rest).map(AxisPick::Face);
    }
    if let Some(rest) = id.strip_prefix("edge-") {
        return index(rest).map(AxisPick::Edge);
    }
    Err(format!("Unknown STEP pick {id}"))
}

/// The direction a pick gives, pointed the way of `toward` when it is only a
/// line: a planar face's outward normal, a round face's axis, a straight
/// edge's direction or a round edge's axis.
pub fn direction(part: &Part, pick: AxisPick, toward: [f64; 3]) -> Result<[f64; 3], String> {
    let line = match pick {
        AxisPick::Face(face) => {
            let record = part.analysis["faces"]
                .as_array()
                .and_then(|faces| faces.iter().find(|f| f["id"].as_u64() == Some(face as u64)))
                .ok_or_else(|| format!("Face {face} is not in the part"))?;
            if record["kind"] == "plane" {
                return serde_json::from_value(record["direction"].clone())
                    .map_err(|_| format!("Face {face} has no normal"));
            }
            crate::rotary_plan::rotary_line(part, &setting(Some(face), None)).map_err(|_| {
                "Pick a planar face, a cylindrical or conical face, or an edge".to_string()
            })?
        }
        AxisPick::Edge(edge) => crate::rotary_plan::rotary_line(part, &setting(None, Some(edge)))?,
    };
    let along: f64 = (0..3).map(|i| line.direction[i] * toward[i]).sum();
    Ok(if along < 0. {
        line.direction.map(|v| -v)
    } else {
        line.direction
    })
}

/// The rotary-axis setting that names a face or an edge, whose line resolver
/// a tool direction shares.
fn setting(face: Option<usize>, edge: Option<usize>) -> serde_json::Value {
    serde_json::to_value(crate::rotary_plan::AxisSetting {
        face: face.map(Into::into),
        edge: edge.map(Into::into),
        ..Default::default()
    })
    .unwrap_or_default()
}

/// The centre of a picked face or edge, in model coordinates: a planar
/// face's centroid, the point on a round face's axis nearest its centroid
/// (a hole's centre line), a round edge's centre or a straight edge's
/// middle.
pub fn pick_point(part: &Part, pick: AxisPick) -> Result<[f64; 3], String> {
    match pick {
        AxisPick::Face(face) => {
            let record = part.analysis["faces"]
                .as_array()
                .and_then(|faces| faces.iter().find(|f| f["id"].as_u64() == Some(face as u64)))
                .ok_or_else(|| format!("Face {face} is not in the part"))?;
            let centroid: [f64; 3] = serde_json::from_value(record["centroid"].clone())
                .map_err(|_| format!("Face {face} has no centroid"))?;
            if record["kind"] == "plane" {
                return Ok(centroid);
            }
            let line = crate::rotary_plan::rotary_line(part, &setting(Some(face), None))
                .map_err(|_| "Pick a planar or round face, or an edge, for the zero".to_string())?;
            Ok(line.nearest(centroid))
        }
        AxisPick::Edge(edge) => {
            let points: Vec<[f64; 3]> = part.mesh["edges"]
                .get(edge)
                .and_then(serde_json::Value::as_array)
                .ok_or_else(|| format!("Edge {edge} is not in the part"))?
                .chunks_exact(3)
                .map(|p| std::array::from_fn(|i| p[i].as_f64().unwrap_or(f64::NAN)))
                .collect();
            let line = crate::rotary_plan::rotary_line(part, &setting(None, Some(edge)))?;
            let (first, last) = (points[0], points[points.len() - 1]);
            let chord: [f64; 3] = std::array::from_fn(|i| last[i] - first[i]);
            let along = (0..3)
                .map(|i| chord[i] * line.direction[i])
                .sum::<f64>()
                .abs();
            let length = chord.iter().map(|v| v * v).sum::<f64>().sqrt();
            Ok(if length > 1e-6 && along > length * (1. - 1e-6) {
                std::array::from_fn(|i| (first[i] + last[i]) / 2.)
            } else {
                line.point
            })
        }
    }
}

/// Derive each picked tool direction from the part again. A picked
/// direction keeps the sense it was given, flipped or not; a pick the part
/// no longer has keeps its last direction.
pub(crate) fn relink(part: &Part, job: &mut Job) {
    // A zero on a picked feature follows it; a lost pick keeps its point.
    let origins = job
        .setups
        .iter_mut()
        .map(|setup| &mut setup.origin)
        .chain(job.origin.as_mut());
    for origin in origins {
        if let Some(point) = origin.pick.and_then(|pick| pick_point(part, pick).ok()) {
            origin.picked = Some(point);
        }
    }
    for operation in &mut job.operations {
        let Some(Orientation::ToolAxis {
            axis,
            from: Some(pick),
        }) = operation.orientation.as_mut()
        else {
            continue;
        };
        if let Ok(derived) = direction(part, *pick, *axis) {
            let along: f64 = (0..3).map(|i| derived[i] * axis[i]).sum();
            *axis = if along < 0. {
                derived.map(|v| -v)
            } else {
                derived
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{Bounds, Operation};

    fn part(normal: [f64; 3]) -> Part {
        Part {
            chamfer_surface: None,
            sha256: String::new(),
            bbox: Bounds {
                min: [0.; 3],
                max: [1.; 3],
            },
            analysis: json!({"faces":[
                {"id":3,"kind":"plane","direction":normal},
                {"id":4,"kind":"cylinder","origin":[0.,0.,0.],"direction":[0.,0.,-1.]},
            ]}),
            mesh: json!({"edges":[[0.,0.,0., 0.,5.,0., 0.,10.,0.]]}),
        }
    }

    fn picked(axis: [f64; 3], pick: AxisPick) -> Job {
        let mut job = Job::default();
        job.operations.push(Operation {
            orientation: Some(Orientation::ToolAxis {
                axis,
                from: Some(pick),
            }),
            ..Operation::default()
        });
        job
    }

    fn axis(job: &Job) -> [f64; 3] {
        match job.operations[0].orientation {
            Some(Orientation::ToolAxis { axis, .. }) => axis,
            _ => unreachable!(),
        }
    }

    #[test]
    fn a_picked_face_moves_its_direction_and_keeps_a_flip() {
        let (s, c) = (0.6, 0.8);
        let moved = part([0., -s, c]);
        for sense in [1., -1.] {
            let mut job = picked([0., 0., sense], AxisPick::Face(3));
            relink(&moved, &mut job);
            assert_eq!(axis(&job), [0., -s * sense, c * sense]);
        }
        // A pick the part no longer has keeps its last direction.
        let mut job = picked([0., 1., 0.], AxisPick::Face(9));
        relink(&moved, &mut job);
        assert_eq!(axis(&job), [0., 1., 0.]);
    }

    #[test]
    fn lines_point_the_way_asked_and_picks_parse() {
        let part = part([0., 0., 1.]);
        assert_eq!(parse_pick("face-4"), Ok(AxisPick::Face(4)));
        assert_eq!(parse_pick("edge-0"), Ok(AxisPick::Edge(0)));
        assert!(parse_pick("vertex-1").is_err());
        let toward = [0., 0.2, 1.];
        let round = direction(&part, AxisPick::Face(4), toward).unwrap();
        assert!((round[2] - 1.).abs() < 1e-12, "{round:?}");
        let edge = direction(&part, AxisPick::Edge(0), [0., -1., 0.]).unwrap();
        assert!((edge[1] + 1.).abs() < 1e-12, "{edge:?}");
    }
}
