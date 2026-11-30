use camlib::motion::{Curve, MoveKind};
use chipwise_cam::{Bounds, Fixture, FixtureKind, Job, Setup, analyse_step, plan};

const CUBE: &[u8] = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");

#[test]
fn facing_works_around_a_clamp_and_rapids_clear_it() {
    let part = analyse_step(CUBE).unwrap();
    let job = Job {
        setups: vec![Setup::default()],
        ..Job::default()
    };
    let baseline = plan(&part, job).unwrap();
    let facing = baseline
        .job
        .operations
        .iter()
        .find(|op| op.kind == "facing")
        .unwrap()
        .id
        .clone();

    let clamp = Fixture {
        min: [10., 7., 25.4],
        max: [15., 18., 29.4],
        label: "Center clamp".into(),
        kind: FixtureKind::Clamp,
    };
    // The top setup has identity rotation. Moves use the setup's stock origin.
    let origin: [f64; 3] =
        serde_json::from_value(baseline.plan["setups"][0]["origin_model"].clone()).unwrap();
    let bounds = Bounds {
        min: std::array::from_fn(|i| clamp.min[i] - origin[i]),
        max: std::array::from_fn(|i| clamp.max[i] - origin[i]),
    };
    assert!(baseline.programs[0].motions.iter().any(|motion| {
        motion.operation == facing
            && motion.kind == MoveKind::Cut
            && matches!(motion.curve, Curve::Line { start, end } if line_crosses_box(start, end, bounds))
    }), "the unclamped facing cut must cross the clamp location");

    let plain_rows: Vec<_> = baseline.programs[0]
        .motions
        .iter()
        .filter_map(|motion| {
            let Curve::Line { start, end } = motion.curve else {
                return None;
            };
            (motion.operation == facing && motion.kind == MoveKind::Cut && start[1] == end[1])
                .then_some((start[1], end[0] < start[0]))
        })
        .collect();

    let mut job = baseline.job;
    job.fixtures.push(clamp);
    let planned = plan(&part, job).unwrap();
    assert_eq!(
        planned
            .operation_outcomes
            .iter()
            .find(|op| op["id"] == facing)
            .unwrap()["status"],
        "generated",
        "{:?}",
        planned.operation_outcomes
    );

    // Read the posted X moves independently. An interior clamp splits some
    // nominal rows in two; both pieces must keep the signed direction the
    // user selected for the original row.
    let program = &planned.programs[0];
    let posted = program.posted.as_ref().unwrap();
    let decoded = chipwise_gcode::linuxcnc::interpret(&posted.text, &Default::default());
    let mut checked = 0;
    for (motion, lines) in program.motions.iter().zip(&posted.motion_lines) {
        if motion.operation != facing || motion.kind != MoveKind::Cut {
            continue;
        }
        let Curve::Line { start, end } = motion.curve else {
            continue;
        };
        if start[1] != end[1] || start[0] == end[0] {
            continue;
        }
        let Some((_, negative)) = plain_rows.iter().find(|(y, _)| (y - start[1]).abs() < 1e-7)
        else {
            continue;
        };
        let block = decoded
            .segments
            .iter()
            .find(|s| s.line == lines.first)
            .unwrap();
        assert!(block.is_feed());
        assert_eq!(block.end_work[0] < block.start_work[0], *negative);
        checked += 1;
    }
    assert!(
        checked > plain_rows.len(),
        "the clamp must split nominal rows"
    );
    let footprint = Bounds {
        min: [bounds.min[0], bounds.min[1], f64::NEG_INFINITY],
        max: [bounds.max[0], bounds.max[1], f64::INFINITY],
    };
    let mut facing_cut = false;
    let mut rapid_over_clamp = false;
    for motion in &planned.programs[0].motions {
        facing_cut |= motion.operation == facing && motion.kind == MoveKind::Cut;
        let intersects_clamp = match motion.curve {
            Curve::Line { start, end } => {
                rapid_over_clamp |= motion.kind.is_rapid()
                    && start[2].min(end[2]) > bounds.max[2]
                    && line_crosses_box(start, end, footprint);
                line_crosses_box(start, end, bounds)
            }
            _ => {
                let curve = motion.curve.prepare(1e-5).unwrap().bounds();
                (0..3).all(|i| curve.max[i] >= bounds.min[i] && curve.min[i] <= bounds.max[i])
            }
        };
        assert!(!intersects_clamp, "motion intersects clamp: {motion:?}");
    }
    assert!(facing_cut, "facing must still cut around the clamp");
    assert!(
        rapid_over_clamp,
        "at least one rapid must pass above the clamp"
    );
}

#[test]
fn facing_clears_a_keepout_that_ends_at_the_facing_floor() {
    let part = analyse_step(CUBE).unwrap();
    let keepout = Fixture {
        min: [1., 1., part.bbox.min[2]],
        max: [7., 7., part.bbox.max[2]],
        label: "Corner keep-out".into(),
        kind: FixtureKind::Keepout,
    };
    let job = Job {
        setups: vec![Setup::default()],
        fixtures: chipwise_cam::Fixtures::Legacy(vec![keepout.clone()]),
        ..Job::default()
    };
    let planned = plan(&part, job).unwrap();
    let facing = planned
        .operation_outcomes
        .iter()
        .find(|op| op["kind"] == "facing")
        .unwrap();
    assert_eq!(facing["status"], "generated", "{facing}");
    let origin: [f64; 3] =
        serde_json::from_value(planned.plan["setups"][0]["origin_model"].clone()).unwrap();
    let bounds = Bounds {
        min: std::array::from_fn(|i| keepout.min[i] - origin[i]),
        max: std::array::from_fn(|i| keepout.max[i] - origin[i]),
    };
    assert!(
        planned.programs[0]
            .motions
            .iter()
            .filter(|motion| facing["id"] == motion.operation)
            .all(|motion| !line_crosses_box(motion.curve.start(), motion.curve.end(), bounds)),
        "facing must stay clear of the authored box even at its top plane"
    );
}

fn line_crosses_box(start: [f64; 3], end: [f64; 3], bounds: Bounds) -> bool {
    let (mut enter, mut leave) = (0.0_f64, 1.0_f64);
    for i in 0..3 {
        let delta = end[i] - start[i];
        if delta == 0.0 {
            if start[i] < bounds.min[i] || start[i] > bounds.max[i] {
                return false;
            }
        } else {
            let a = (bounds.min[i] - start[i]) / delta;
            let b = (bounds.max[i] - start[i]) / delta;
            enter = enter.max(a.min(b));
            leave = leave.min(a.max(b));
        }
    }
    enter <= leave
}

#[test]
fn scoped_fixture_reports_the_holder_that_hits_it_and_offers_a_fix() {
    use chipwise_cam::simulate;
    use serde_json::json;

    let part = analyse_step(CUBE).unwrap();
    let baseline = plan(&part, Job::default()).unwrap();
    let mut job = baseline.job;
    let drilling = "cb6ed414-1b10-4601-8703-34adb570cc68";
    job.operations.push(serde_json::from_value(json!({
        "id":drilling,"setup":"top","kind":"holes",
        "overrides":{"tool":"fixture-test-drill"},
        "geometry":{"diameter":5.,"top_z":-1.,"bottom_z":-8.,"bottom":"blind","centers":[[15.,15.]]}
    })).unwrap());
    job.fixtures = serde_json::from_value(json!({"items":[
        {"id":"Tall clamp","kind":"clamp","min":[20.,14.],"max":[22.,16.],
         "height":18., "appliesTo":[drilling]}
    ]}))
    .unwrap();
    // A drill can enter beside the clamp even when the holder cannot. Use the
    // same drilling path and fixture for both tool assemblies.
    job.tool_library.tools.push(json!({
        "id":"fixture-test-drill","type":"drill","number":99,
        "diameter":5.,"point_angle":118.,"flute_length":10.,
        "overall_length":45.,"stickout":32.,"holder_length":30.,"holder_diameter":20.,
    }));
    let clear = plan(&part, job.clone()).unwrap();
    assert!(
        clear
            .operation_outcomes
            .iter()
            .any(|op| { op["id"] == drilling && op["status"] == "generated" })
    );
    assert!(
        simulate(&clear)["problems"]
            .as_array()
            .unwrap()
            .iter()
            .all(|issue| issue["op"] != drilling || issue["contact_body"] != "fixture")
    );
    job.tool_library.tools[0]["stickout"] = json!(12.);
    let planned = plan(&part, job).unwrap();
    let simulation = simulate(&planned);
    let issues = simulation["problems"].as_array().unwrap();
    assert!(
        issues.iter().any(|problem| {
            matches!(problem["kind"].as_str(), Some("collision" | "holder"))
                && problem["what"] == "holder"
                && problem["with"] == "Tall clamp"
                && problem["object_label"] == "Tall clamp"
                && problem["contact_body"] == "fixture"
                && problem["tool_part"] == "holder"
                && problem["status"] == "violation"
                && problem["xyz"].is_array()
                && problem["op"] == drilling
                && problem["fix"]["patch"]["op"] == drilling
                && problem["moveIndex"].is_null()
                && problem["attemptedMoveIndex"].is_number()
        }),
        "{issues:?}"
    );
    assert!(
        issues
            .iter()
            .all(|problem| problem["with"] != "Tall clamp" || problem["op"] == drilling)
    );
    assert!(!planned.export.eligible);
    let patch = &issues
        .iter()
        .find(|problem| problem["what"] == "holder")
        .unwrap()["fix"]["patch"];
    let mut job = planned.job;
    let op = job
        .operations
        .iter_mut()
        .find(|op| op.id == drilling)
        .unwrap();
    op.enabled = patch["enabled"].as_bool().unwrap();
    let repaired = plan(&part, job).unwrap();
    assert!(
        repaired.export.eligible,
        "{:?}",
        repaired.export.blocking_reasons
    );
}

#[test]
fn a_current_stock_review_can_be_accepted_and_saved() {
    use chipwise_cam::simulate;

    let part = analyse_step(CUBE).unwrap();
    let mut job = plan(&part, Job::default()).unwrap().job;
    for op in &mut job.operations {
        op.enabled = false;
    }
    let planned = plan(&part, job).unwrap();
    let report = simulate(&planned);
    let finding = report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|problem| problem["kind"] == "left")
        .unwrap();
    assert_eq!(finding["severity"], "warning");
    assert_eq!(finding["blocksPost"], true);
    let job = planned
        .accept_problem(finding["id"].as_str().unwrap())
        .unwrap();
    let saved = serde_json::to_vec(&job).unwrap();
    let replanned = plan(&part, serde_json::from_slice(&saved).unwrap()).unwrap();
    let report = simulate(&replanned);
    let reviewed: Vec<_> = report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|problem| problem["stockReview"] == finding["stockReview"])
        .collect();
    assert!(
        reviewed
            .iter()
            .any(|problem| problem["id"] == finding["id"])
    );
    assert!(finding["residualCells"].as_u64().unwrap() > 1);
    assert!(reviewed.iter().all(|problem| problem["accepted"] == true));
}
