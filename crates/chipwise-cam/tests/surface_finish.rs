//! Surface finishes on authored faces: the target silhouette builds where
//! faces overlap in projection (#55, #103), and Steep and shallow splits its
//! faces at the crossover slope.

use chipwise_cam::{Job, OperationTargets, Planned, Planner, analyse_step, engine::NextRegistry};
use serde_json::json;

/// Faces with any facet at least 6° up from upright, as a picker would
/// gather "everything that faces up".
fn upward_faces(part: &chipwise_cam::Part) -> Vec<u64> {
    let positions: Vec<f64> = serde_json::from_value(part.mesh["positions"].clone()).unwrap();
    let indices: Vec<usize> = serde_json::from_value(part.mesh["indices"].clone()).unwrap();
    let point = |i: usize| [positions[3 * i], positions[3 * i + 1], positions[3 * i + 2]];
    let mut faces = Vec::new();
    for (face, range) in part.mesh["faces"].as_array().unwrap().iter().enumerate() {
        let first = range[0].as_u64().unwrap() as usize;
        let count = range[1].as_u64().unwrap() as usize;
        let up = (first..first + count).any(|t| {
            let [a, b, c] = [0, 1, 2].map(|k| point(indices[3 * t + k]));
            let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let n = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            length > 0.0 && n[2] / length >= 6f64.to_radians().sin()
        });
        if up {
            faces.push(face as u64);
        }
    }
    faces
}

#[test]
fn a_parallel_finish_over_every_upward_bracket_face_builds_its_silhouette() {
    let part = analyse_step(include_bytes!("../../../cam/samples/bracket.step")).unwrap();
    // The suggested job, unplanned and switched off, with only the new finish.
    let mut job = Planner::default()
        .plan_preview_with_registry(
            &part,
            chipwise_cam::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
            &NextRegistry::default(),
        )
        .unwrap()
        .job;
    for operation in &mut job.operations {
        operation.enabled = false;
    }
    let faces = upward_faces(&part);
    assert!(faces.len() > 10, "{faces:?}");
    let id = job
        .add_operation(
            "parallel",
            "top",
            OperationTargets {
                faces,
                ..Default::default()
            },
            None,
            // Wide rows: the silhouette is the same and there are fewer to plan.
            serde_json::from_value(json!({"stepover_mm": 4.0})).unwrap(),
        )
        .unwrap();
    let planned = Planner::default().plan_preview(&part, job).unwrap();
    let outcomes = serde_json::to_value(&planned.operation_outcomes).unwrap();
    let outcome = outcomes
        .as_array()
        .unwrap()
        .iter()
        .find(|outcome| outcome["id"] == id.as_str())
        .unwrap();
    let reason = outcome["reason"].as_str().unwrap_or_default();
    assert!(!reason.contains("planar topology"), "{reason}");
    assert!(!reason.contains("silhouette"), "{reason}");
    // It links the rows it can reach and says how much of the faces that
    // finishes, rather than refusing over the rows it cannot (#181).
    assert_eq!(outcome["status"], "planned", "{outcome}");
    let operation = planned
        .job
        .operations
        .iter()
        .find(|operation| operation.id == id.as_str())
        .unwrap();
    let notes = &operation.readouts["operationNotes"];
    assert!(
        notes
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|note| note.as_str())
            .any(|note| note.contains("of the faces") || note.starts_with("Leaves ")),
        "{notes}"
    );
}

/// Share of an operation's cut length that holds one height, as waterline
/// levels do.
fn level_share(planned: &Planned, id: &str) -> f64 {
    let path = planned
        .programs
        .iter()
        .flat_map(|setup| &setup.toolpaths)
        .find(|path| path.op.0 == id)
        .unwrap_or_else(|| panic!("{id} published"));
    let (mut level, mut total) = (0.0, 0.0);
    for span in &path.spans {
        if let chipwise_toolpath::Span::ConstantAxis { moves, .. } = span {
            for step in moves
                .iter()
                .filter(|step| step.kind == chipwise_toolpath::MoveKind::Cut)
            {
                let bounds = step.curve.bounds();
                let length = step.curve.length();
                total += length;
                if bounds.max.z - bounds.min.z < 1e-6 {
                    level += length;
                }
            }
        }
    }
    level / total
}

#[test]
fn steep_and_shallow_moves_cutting_to_levels_as_the_crossover_drops() {
    let part = analyse_step(include_bytes!("../../../cam/fixtures/coupons/dome.step")).unwrap();
    // The suggested job, unplanned and switched off, with only the new finish
    // on the dome coupon's cap: level at the apex and about 32° at the rim, so
    // a 60° crossover leaves it all to the rows and a 30° one puts the rim on
    // levels.
    let mut job = Planner::default()
        .plan_preview_with_registry(
            &part,
            chipwise_cam::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
            &NextRegistry::default(),
        )
        .unwrap()
        .job;
    for operation in &mut job.operations {
        operation.enabled = false;
    }
    let shares: Vec<_> = [60.0, 30.0]
        .into_iter()
        .map(|crossover| {
            let mut job = job.clone();
            let id = job
                .add_operation(
                    "steepShallow",
                    "top",
                    OperationTargets {
                        // Face 6 is the spherical cap.
                        faces: vec![6],
                        ..Default::default()
                    },
                    None,
                    serde_json::from_value(json!({"crossover_slope_deg": crossover})).unwrap(),
                )
                .unwrap();
            let planned = Planner::default().plan_preview(&part, job).unwrap();
            let outcomes = serde_json::to_value(&planned.operation_outcomes).unwrap();
            let outcome = outcomes
                .as_array()
                .unwrap()
                .iter()
                .find(|outcome| outcome["id"] == id.as_str())
                .unwrap();
            assert_eq!(outcome["status"], "planned", "{outcome}");
            level_share(&planned, &id)
        })
        .collect();
    assert!(
        shares[0] < shares[1],
        "level share at 60° and 30°: {shares:?}"
    );
}

#[test]
fn a_waterline_finishes_a_selected_upright_wall_on_its_own() {
    let part = analyse_step(include_bytes!("../../../cam/fixtures/coupons/profile.step")).unwrap();
    let mut job = Planner::default()
        .plan_preview_with_registry(
            &part,
            chipwise_cam::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
            &NextRegistry::default(),
        )
        .unwrap()
        .job;
    for operation in &mut job.operations {
        operation.enabled = false;
    }
    // Face 7 is the profile coupon's 2 mm step wall, facing +Y at Y10 from
    // Z6 to the top at Z8.
    let id = job
        .add_operation(
            "waterline",
            "top",
            OperationTargets {
                faces: vec![7],
                ..Default::default()
            },
            None,
            serde_json::from_value(json!({})).unwrap(),
        )
        .unwrap();
    let planned = Planner::default().plan_preview(&part, job).unwrap();
    let outcomes = serde_json::to_value(&planned.operation_outcomes).unwrap();
    let outcome = outcomes
        .as_array()
        .unwrap()
        .iter()
        .find(|outcome| outcome["id"] == id.as_str())
        .unwrap();
    assert_eq!(outcome["status"], "planned", "{outcome}");
    assert!(level_share(&planned, &id) > 0.5);
    // The cutter works the wall's whole height from beside it, on the
    // shoulder, and never crosses over the step or below its foot.
    let cuts = cut_points(&planned, &id);
    let (low, high) = cuts
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), p| {
            (low.min(p.z), high.max(p.z))
        });
    assert!(low < 6.5 && high > 7.5, "cut from Z{low} to Z{high}");
    for point in &cuts {
        assert!(
            point.y > 9.95
                && point.y < 13.5
                && point.x.abs() < 21.5
                && (5.95..8.05).contains(&point.z),
            "{point:?} is not beside the wall"
        );
    }
}

/// Every cutting move's end, in the part frame.
fn cut_points(planned: &Planned, id: &str) -> Vec<chipwise_geom::Point3> {
    planned
        .programs
        .iter()
        .flat_map(|setup| &setup.toolpaths)
        .filter(|path| path.op.0 == id)
        .flat_map(|path| &path.spans)
        .filter_map(|span| match span {
            chipwise_toolpath::Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .filter(|step| step.kind == chipwise_toolpath::MoveKind::Cut)
        .map(|step| step.curve.end())
        .collect()
}
