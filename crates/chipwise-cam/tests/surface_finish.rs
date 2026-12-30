//! Surface finishes on authored faces: the target silhouette builds where
//! faces overlap in projection (#55, #103).

use chipwise_cam::{Job, OperationTargets, Planned, Planner, analyse_step, engine::NextRegistry};
use serde_json::json;

include!("support/level_share.rs");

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
    // The stock top is at Z26. The 18 mm flute reaches within 0.001 mm
    // of that surface at the bracket edge, less than the path's chord
    // tolerance. Keep this as a blocked setup. The silhouette itself
    // can be exercised with the same ball diameter and longer flutes.
    assert_eq!(job.stock.bounds(part.bbox).unwrap().max[2], 26.);
    let short = Planner::default().plan_preview(&part, job.clone()).unwrap();
    let blocked = short
        .operation_outcomes
        .iter()
        .find(|op| op["id"] == id.as_str())
        .unwrap();
    assert_eq!(blocked["status"], "refused", "{blocked:?}");
    assert_eq!(
        blocked["diagnostic"]["stockComponent"], "shank",
        "{blocked:?}"
    );
    assert_eq!(
        blocked["diagnostic"]["code"], "stock_clearance",
        "{blocked:?}"
    );

    assert_eq!(
        blocked["diagnostic"]["stockOutcome"], "unresolved",
        "{blocked:?}"
    );
    assert_eq!(
        blocked["diagnostic"]["stockReason"], "precision",
        "{blocked:?}"
    );

    job.tool_library.tools.push(json!({
        "id":"long-ball6", "name":"6 mm long-reach ball end mill", "number":64,
        "type":"ball_mill", "diameter":6.0, "flute_length":30.0, "shank_diameter":6.0,
        "overall_length":75.0, "stickout":35.0, "flutes":2, "tool_material":"carbide",
        "holder_length":35.0, "holder_diameter":20.0,
    }));
    job.operations
        .iter_mut()
        .find(|op| op.id == id.as_str())
        .unwrap()
        .overrides
        .insert("tool".into(), json!("long-ball6"));

    // On this wide-row finish, continuing the picked faces over the bores
    // lets the cutter reach every row. Keep testing the interrupted case too.
    let continuous = Planner::default().plan_preview(&part, job.clone()).unwrap();
    let outcomes = serde_json::to_value(&continuous.operation_outcomes).unwrap();
    let completed = outcomes
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == id.as_str())
        .unwrap();
    assert_eq!(completed["status"], "planned", "{completed}");
    assert!(completed["cutOmissions"].is_null(), "{completed}");
    assert!(
        !completed["intent"]["target"]["surface"]["patches"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    job.operations
        .iter_mut()
        .find(|op| op.id == id.as_str())
        .unwrap()
        .overrides
        .insert("machine_over_openings".into(), json!(false));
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
    // It links the rows it can reach and counts the rejected pieces (#181).
    let gaps = &outcome["cutOmissions"];
    let traces = gaps["tracesPart"]
        .as_array()
        .expect("uncapped openings split the rows and leave inaccessible pieces");
    assert!(!traces.is_empty() && traces.len() <= gaps["count"].as_u64().unwrap() as usize);
    assert!(
        traces
            .iter()
            .all(|trace| trace["tips"].as_array().unwrap().len() >= 2)
    );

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
            .any(|note| note.starts_with("Skipped ") && !note.contains('%')),
        "{notes}"
    );
}

#[test]
fn a_parallel_drive_face_reaches_its_rim_unless_it_also_bounds_the_tool() {
    let part = analyse_step(include_bytes!(
        "../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let faces = upward_faces(&part);
    assert_eq!(faces.len(), 1);
    let chains = part.face_chains(faces[0] as usize).unwrap();
    assert_eq!(chains.len(), 1);
    let job = Planner::default()
        .with_suggested_setups(&part, Job::default())
        .unwrap();
    let nearest_rim = |chains, boundary: serde_json::Value| {
        let mut overrides = serde_json::Map::from_iter([("stepover_mm".to_owned(), json!(2.0))]);
        if !boundary.is_null() {
            overrides.insert("boundary".to_owned(), boundary);
        }
        let (planned, id) =
            parallel_with_entry_checks(&part, job.clone(), faces[0], chains, overrides);
        cut_curves(&planned, &id)
            .map(|curve| curve.end())
            .map(|p| {
                assert!((p.z - part.bbox.max[2]).abs() < 0.05, "{p:?}");
                (p.x - part.bbox.min[0])
                    .min(part.bbox.max[0] - p.x)
                    .min(p.y - part.bbox.min[1])
                    .min(part.bbox.max[1] - p.y)
            })
            .fold(f64::INFINITY, f64::min)
    };
    let drive = nearest_rim(Vec::new(), serde_json::Value::Null);
    let chain = nearest_rim(chains, serde_json::Value::Null);
    let boundary = nearest_rim(
        Vec::new(),
        json!({"source": {"kind": "silhouette"}, "mode": "inside", "offset": 0.0}),
    );
    assert!(
        (-0.05..0.25).contains(&drive),
        "drive rim clearance {drive}"
    );
    assert!(
        (2.9..3.1).contains(&chain),
        "authored chain ended {chain} mm from the rim"
    );
    assert!(
        (2.9..3.1).contains(&boundary),
        "authored boundary ended {boundary} mm from the rim"
    );
}

#[test]
fn parallel_bridges_closed_trims_unless_disabled_or_excluded_by_a_contour() {
    let part = analyse_step(include_bytes!(
        "../../../cam/fixtures/coupons/blind-hole.step"
    ))
    .unwrap();
    let face = upward_faces(&part)
        .into_iter()
        .find(|&face| part.face_chains(face as usize).unwrap().len() == 2)
        .unwrap();
    let job = Planner::default()
        .with_suggested_setups(&part, Job::default())
        .unwrap();
    let nearest_hole = |chains, setting: Option<bool>| {
        let mut overrides = serde_json::Map::from_iter([("stepover_mm".to_owned(), json!(1.0))]);
        if let Some(enabled) = setting {
            overrides.insert("machine_over_openings".into(), json!(enabled));
        }
        let (planned, id) = parallel_with_entry_checks(&part, job.clone(), face, chains, overrides);
        let mut nearest = f64::INFINITY;
        for curve in cut_curves(&planned, &id) {
            let count = (curve.length() / 0.1).ceil().max(1.0) as usize;
            for i in 0..=count {
                let p = curve.point_at(curve.length() * i as f64 / count as f64);
                assert!((p.z - 12.0).abs() < 0.05, "{p:?}");
                nearest = nearest.min(p.x.hypot(p.y));
            }
        }
        nearest
    };
    // The part has a 5 mm mouth centered on X0 Y0.
    let over = nearest_hole(Vec::new(), None);
    let drive = nearest_hole(Vec::new(), Some(false));
    let bounded = nearest_hole(part.face_chains(face as usize).unwrap(), Some(true));
    assert!(over <= 0.52, "center of the cap missed by {over} mm");
    assert!((2.35..2.75).contains(&drive), "drive radius {drive}");
    assert!((5.25..5.75).contains(&bounded), "bounded radius {bounded}");
}

/// Keep drive-only requests unchanged. With a cutter boundary, exercise
/// the same region first on uncleared stock without a cutting ramp, then
/// with a clear stock top and finally with an explicitly permitted ramp.
fn parallel_with_entry_checks(
    part: &chipwise_cam::Part,
    job: Job,
    face: u64,
    chains: Vec<chipwise_cam::GeometryChain>,
    mut overrides: serde_json::Map<String, serde_json::Value>,
) -> (Planned, String) {
    if chains.is_empty() && !overrides.contains_key("boundary") {
        return plan_parallel(part, job, face, chains, overrides);
    }
    for explicit in [false, true] {
        if explicit {
            overrides.insert("allow_finish_ramps".into(), json!(false));
        }
        let (refused, id) =
            plan_parallel(part, job.clone(), face, chains.clone(), overrides.clone());
        let outcomes = serde_json::to_value(&refused.operation_outcomes).unwrap();
        let result = outcomes
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["id"] == id)
            .unwrap();
        assert_eq!(result["status"], "refused", "{result}");
        assert_eq!(result["planning_finding"]["code"], "plan.entry_blocked");
        let diagnostic = &result["diagnostic"];
        assert_eq!(diagnostic["stage"], "Linking");
        assert_eq!(diagnostic["code"], "entry_blocked");
        assert_eq!(diagnostic["entryBlock"], "boundary");
        let reason = result["reason"].as_str().unwrap().to_lowercase();
        for clue in ["selected boundary", "remaining stock", "clear an entry"] {
            assert!(reason.contains(clue), "{reason}");
        }
        assert!(
            refused
                .programs
                .iter()
                .flat_map(|setup| &setup.toolpaths)
                .all(|path| path.op.0 != id)
        );
    }
    let mut blank = Job::default();
    let chipwise_cam::Stock::Relative { z_max, .. } = &mut blank.stock else {
        panic!("expected relative stock")
    };
    *z_max = 0.;
    let flush = Planner::default()
        .with_suggested_setups(part, blank)
        .unwrap();
    let (cleared, id) = plan_parallel(part, flush, face, chains.clone(), overrides.clone());
    assert!(
        cut_curves(&cleared, &id).next().is_some(),
        "a clear entry must not require ramp permission"
    );
    overrides.insert("allow_finish_ramps".into(), json!(true));
    plan_parallel(part, job, face, chains, overrides)
}

fn plan_parallel(
    part: &chipwise_cam::Part,
    mut job: Job,
    face: u64,
    chains: Vec<chipwise_cam::GeometryChain>,
    overrides: serde_json::Map<String, serde_json::Value>,
) -> (Planned, String) {
    let id = job
        .add_operation(
            "parallel",
            "top",
            OperationTargets {
                faces: vec![face],
                chains,
                ..Default::default()
            },
            None,
            overrides,
        )
        .unwrap();
    let planned = Planner::default().plan_preview(part, job).unwrap();
    (planned, id)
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
    cut_curves(planned, id).map(|curve| curve.end()).collect()
}

fn cut_curves<'a>(
    planned: &'a Planned,
    id: &'a str,
) -> impl Iterator<Item = &'a chipwise_geom::Curve3> {
    planned
        .programs
        .iter()
        .flat_map(|setup| &setup.toolpaths)
        .filter(move |path| path.op.0 == id)
        .flat_map(|path| &path.spans)
        .filter_map(|span| match span {
            chipwise_toolpath::Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .filter(|step| step.kind == chipwise_toolpath::MoveKind::Cut)
        .map(|step| &step.curve)
}

#[test]
fn a_model_and_its_inclined_drive_face_both_reach_the_rim_unless_limited() {
    let part = analyse_step(include_bytes!("../../../cam/fixtures/coupons/bank.step")).unwrap();
    let faces = upward_faces(&part);
    assert_eq!(faces.len(), 1);
    let job: Job = serde_json::from_value(json!({
        "machine":"generic-mill", "material":"aluminum",
        "stock":{"kind":"relative","xMin":0,"xMax":0,"yMin":0,"yMax":0,"zMin":0,"zMax":0},
        "setups":[{"id":"top","fixture":"none","work_offset":"G54",
            "axes":{"z":{"direction":[0,0,1]},"x":{"direction":[1,0,0]}},
            "origin":{"reference":"stock","xy":"min_min","z":"top"}}]
    }))
    .unwrap();
    let reach = |whole: bool, bottom: Option<f64>| {
        let mut job = job.clone();
        let mut overrides = json!({"stepover_mm":0.2, "tool":"bm3", "pass_angle_deg":0.0});
        if let Some(z) = bottom {
            overrides["floor_z_mm"] = json!(z);
        }
        let id = job
            .add_operation(
                "parallel",
                "top",
                OperationTargets {
                    whole,
                    faces: if whole { Vec::new() } else { faces.clone() },
                    ..Default::default()
                },
                None,
                overrides.as_object().unwrap().clone(),
            )
            .unwrap();
        let planned = Planner::default().plan_preview(&part, job).unwrap();
        let mut low = chipwise_geom::Point3::splat(f64::INFINITY);
        for point in cut_curves(&planned, &id).flat_map(|curve| [curve.start(), curve.end()]) {
            low = low.min(point);
        }
        assert!(
            low.is_finite(),
            "whole {whole} {bottom:?} {:?}",
            planned.operation_outcomes
        );
        low
    };
    // The plate rises 0.09 mm/mm in both dimensions. Its normal
    // carries the 1.5 mm ball centre outside the low X edge.
    let contact_x = part.bbox.min[0] - 1.5 * 0.09 / (1.0 + 2.0 * 0.09_f64.powi(2)).sqrt();
    for whole in [true, false] {
        let low = reach(whole, None);
        assert!((low.x - contact_x).abs() < 0.02, "{low:?} vs {contact_x}");
        let limited = reach(whole, Some(-0.5));
        assert!(limited.z > low.z + 0.5, "{limited:?} vs {low:?}");
    }
}

#[test]
fn waterline_searches_to_the_low_contact_in_the_tool_frame_unless_limited() {
    let part = analyse_step(include_bytes!("../../../cam/fixtures/coupons/bank.step")).unwrap();
    let faces = upward_faces(&part);
    let axis = chipwise_geom::Vec3::new(0., 0.6, 0.8);
    // The face z = .09 (x - y) has its lowest contact at (-5,-5,0)
    // in this setup. A rounded tool's tip has to go below that point.
    let n = chipwise_geom::Vec3::new(-0.09, 0.09, 1.).normalize();
    let low = axis.dot(chipwise_geom::Point3::new(-5., -5., 0.));
    let reach = |tool: &str, bottom: Option<f64>| {
        let mut job: Job = serde_json::from_value(json!({
            "machine":"generic-mill", "material":"aluminum",
            "stock":{"kind":"relative","xMin":0,"xMax":0,"yMin":0,"yMax":0,"zMin":0,"zMax":0},
            "setups":[{"id":"top","fixture":"none","work_offset":"G54",
                "axes":{"z":{"direction":axis.to_array()},"x":{"direction":[1,0,0]}},
                "origin":{"reference":"stock","xy":"min_min","z":"top"}}]
        }))
        .unwrap();
        let mut overrides = json!({"stepdown_mm":0.18, "stepover_mm":0.5, "tool":tool});
        if let Some(z) = bottom {
            overrides["floor_z_mm"] = json!(z);
        }
        let id = job
            .add_operation(
                "waterline",
                "top",
                OperationTargets {
                    faces: faces.clone(),
                    ..Default::default()
                },
                None,
                overrides.as_object().unwrap().clone(),
            )
            .unwrap();
        let planned = Planner::default().plan_preview(&part, job).unwrap();
        cut_curves(&planned, &id)
            .flat_map(|c| [c.start(), c.end()])
            .map(|p| axis.dot(p))
            .reduce(f64::min)
            .expect("expected level cuts")
    };
    for (tool, nose) in [("bm3", 1.5), ("bull6r1", 1.0)] {
        let expected = low - nose * (1. - axis.dot(n));
        let tip = reach(tool, None);
        assert!((tip - expected).abs() < 0.02, "{tool}: {tip} vs {expected}");
        // Stock top in the tilted frame is 5*.6 + .9*.8 above the origin.
        let stop = reach(tool, Some(-5.0));
        assert!((stop - (3.72 - 5.)).abs() < 1e-6, "{tool}: {stop}");
    }
}
