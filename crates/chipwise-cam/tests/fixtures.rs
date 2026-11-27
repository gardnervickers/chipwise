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
        fixtures: vec![keepout.clone()],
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
fn short_stickout_reports_a_holder_clash_with_fixture() {
    use chipwise_cam::{ToolLibrary, simulate};
    use serde_json::json;

    let part = analyse_step(CUBE).unwrap();
    let fixture = Fixture {
        min: [10., 7., 25.4],
        max: [15., 18., 29.4],
        label: "Center clamp".into(),
        kind: FixtureKind::Clamp,
    };
    let make_job = |stickout| Job {
        fixtures: vec![fixture.clone()],
        setups: vec![Setup::default()],
        tool_library: ToolLibrary {
            only_use_these: true,
            tools: vec![json!({
                "id":"fixture-test-mill", "type":"end_mill", "number":1,
                "diameter":6.0, "flute_length":1.5, "flutes":3,
                "overall_length":25.0, "stickout":stickout,
                "holder_length":30.0, "holder_diameter":20.0,
            })],
        },
        ..Job::default()
    };
    let clear = plan(&part, make_job(12.)).unwrap();
    let clear_facing = clear
        .operation_outcomes
        .iter()
        .find(|op| op["kind"] == "facing")
        .unwrap();
    assert_eq!(clear_facing["status"], "generated", "{clear_facing}");

    let short = plan(&part, make_job(2.)).unwrap();
    let simulation = simulate(&short);
    let clashes = simulation["setups"][0]["problems"].as_array().unwrap();
    assert!(
        clashes.iter().any(|issue| {
            issue["tool_part"] == "holder"
                && issue["contact_body"] == "fixture"
                && issue["status"] == "violation"
                && issue["object_label"] == "Center clamp"
                && issue["xyz"].is_array()
        }),
        "{simulation}"
    );
    assert!(!short.export.eligible);
}
