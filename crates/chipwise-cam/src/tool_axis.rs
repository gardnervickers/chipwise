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
                .ok_or("The picked face is no longer in the model. Re-pick it.")?;
            if record["kind"] == "plane" {
                return serde_json::from_value(record["direction"].clone())
                    .map_err(|_| "The picked face has no normal".into());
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
                .ok_or("The picked face is no longer in the model. Re-pick it.")?;
            let centroid: [f64; 3] = serde_json::from_value(record["centroid"].clone())
                .map_err(|_| "The picked face has no centroid")?;
            if record["kind"] == "plane" {
                return Ok(centroid);
            }
            let line = crate::rotary_plan::rotary_line(part, &setting(Some(face), None))
                .map_err(|_| "Pick a planar or round face, or an edge, for the zero".to_string())?;
            Ok(line.nearest(centroid))
        }
        AxisPick::Edge(edge) => {
            Ok(crate::rotary_plan::rotary_line(part, &setting(None, Some(edge)))?.point)
        }
    }
}

/// Derive each picked tool direction from the part again. A picked
/// direction keeps the sense it was given, flipped or not; a pick the part
/// no longer has keeps its last direction.
pub(crate) fn relink(part: &Part, job: &mut Job) {
    // A zero on a picked feature follows it; a lost pick keeps its point.
    for origin in job.setups.iter_mut().map(|setup| &mut setup.origin) {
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
            model: None,
            sha256: String::new(),
            bbox: Bounds {
                min: [0.; 3],
                max: [1.; 3],
            },
            analysis: json!({"faces":[
                {"id":3,"kind":"plane","direction":normal},
                {"id":4,"kind":"cylinder","origin":[0.,0.,0.],"direction":[0.,0.,-1.]},
            ]}),
            mesh: json!({
                "edges":[[0.,0.,0., 0.,5.,0., 0.,10.,0.]],
                "chamfer_edges":[{"start":[0.,0.,0.], "end":[0.,10.,0.], "circle":null}]
            }),
        }
    }

    fn picked(axis: [f64; 3], pick: AxisPick) -> Job {
        let mut job = Job::default();
        job.operations.push(Operation {
            orientation: Some(Orientation::ToolAxis {
                axis,
                from: Some(pick),
            }),
            ..Operation::new(crate::spec::OpKind::Roughing)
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

    fn index(axis: [f64; 3]) -> Result<(), chipwise_ops_rotary::indexed::IndexError> {
        let machine = crate::catalogs::job_rotary_model(&Job {
            machine: "pm728vt".into(),
            ..Job::default()
        })
        .unwrap();
        chipwise_ops_rotary::indexed::resolve(
            &machine,
            &chipwise_kinematics::Setup::default(),
            Some(Orientation::ToolAxis { axis, from: None }),
            [0.; 6],
        )
        .map(|_| ())
    }

    #[test]
    fn tilted_rims_and_corner_arcs_keep_the_plane_axis_across_remeshing() {
        for (bytes, degrees, count) in [
            (
                include_bytes!("../../../cam/fixtures/coupons/tilted-plate.step").as_slice(),
                30_f64,
                4,
            ),
            (
                include_bytes!("../../../cam/fixtures/coupons/tilted-pocket.step").as_slice(),
                28.,
                8,
            ),
        ] {
            let part = crate::analyse_step(bytes).unwrap();
            let finer = crate::analyse_step_with_mesh_limit(bytes, 0.002).unwrap();
            let matches = crate::reimport::matches(&part, &finer);
            let (s, c) = chipwise_trig::sin_cos(degrees.to_radians());
            let mut found = 0;
            for (slot, record) in part.mesh["chamfer_edges"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
            {
                if !record["circle"].is_object() {
                    continue;
                }
                found += 1;
                let pick = AxisPick::Edge(slot);
                let up = direction(&part, pick, [0., 0., 1.]).unwrap();
                index(up).unwrap();
                assert!(
                    up[0].abs() < 1e-12 && (up[1] + s).abs() < 1e-12 && (up[2] - c).abs() < 1e-12,
                    "{up:?}"
                );
                let mut job = picked([0., 0., -1.], pick);
                assert!(crate::reimport::renumber(&mut job, &matches).is_empty());
                relink(&finer, &mut job);
                assert_eq!(axis(&job), up.map(|v| -v));
            }
            assert_eq!(found, count);
        }
    }

    #[test]
    fn a_real_tilt_lost_to_display_rounding_is_still_unreachable() {
        let mut part = part([0., 0., 1.]);
        part.mesh["chamfer_edges"] =
            json!([{"start":[0.,0.,0.], "end":[0.000001,10.,0.], "circle":null}]);
        let pick = AxisPick::Edge(0);
        let along = direction(&part, pick, [0., 1., 0.]).unwrap();
        assert!(matches!(
            index(along),
            Err(chipwise_ops_rotary::indexed::IndexError::Unreachable { .. })
        ));
        assert_eq!(pick_point(&part, pick).unwrap(), [0.0000005, 5., 0.]);
        // An unsupported curve may also look straight at display precision.
        part.mesh["chamfer_edges"][0] = serde_json::Value::Null;
        assert!(direction(&part, pick, along).is_err());
        assert!(pick_point(&part, pick).is_err());
    }
}
