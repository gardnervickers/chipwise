//! The planning oracle agrees with the exact machine-body query.

use chipwise_contact::clearance::{BodyAssembly, ClearanceScene, ObstacleKind};
use chipwise_cutter::{Assembly, AssemblyGeometry, AxialCylinder, Cutter, CutterShape};
use chipwise_geom::{Point3, Unit3, Vec3};
use chipwise_kinematics::{
    JointName, MachineBodyChecker, MachineHit, MachineModel, MachinePoseClearance, Setup, profiles,
};
use serde_json::{Value, json};

fn machine(family: &str, bodies: Value) -> MachineModel {
    let model = profiles::named(family).unwrap();
    let mut profile = serde_json::to_value(model.machine()).unwrap();
    profile["bodies"] = bodies;
    profile["body_collision_exclusions"] = json!([]);
    for axis in profile
        .get_mut("rotaries")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        axis["center"] = json!([0, 0, 0]);
    }
    MachineModel::from_json(&profile.to_string()).unwrap()
}

fn tool() -> Assembly {
    Assembly::new(
        Cutter::new(CutterShape::Flat { diameter: 2.0 }, 4.0).unwrap(),
        AssemblyGeometry {
            stickout: 15.0,
            shank_diameter: 2.0,
            neck: None,
            gauge_length: Some(15.0),
            spindle_nose: Some(AxialCylinder {
                diameter: 20.0,
                length: 20.0,
            }),
        },
        None,
    )
    .unwrap()
}

fn setup() -> Setup {
    Setup {
        start_joints: Some([0.0; 6]),
        gauge_lengths: [("flat".into(), 15.0)].into(),
        ..Setup::default()
    }
}

#[test]
fn head_against_a_fixture_matches_the_exact_query_at_every_tip() {
    let model = machine(
        "xyz",
        json!([
            {"name": "head housing", "mount": "Z", "shape": "box",
             "center": [0, 0, 10], "size": [30, 30, 20]}
        ]),
    );
    let post = machine(
        "xyz",
        json!([
            {"name": "post", "mount": "fixed", "shape": "box",
             "center": [40, 0, 20], "size": [5, 5, 20]}
        ]),
    );
    let mut scene = ClearanceScene::new();
    scene
        .add_mesh(
            "tall clamp",
            ObstacleKind::Fixture,
            &post.bodies()[0].mesh,
            0.0,
        )
        .unwrap();
    let setup = setup();
    let tool = tool();
    let oracle = MachinePoseClearance::new(&model, &setup, "flat", &tool, &scene, None, [0.0; 6])
        .unwrap()
        .expect("the profile has a body");
    let checker = MachineBodyChecker::new(&model, &setup).unwrap();
    let assembly = BodyAssembly::new(&tool).unwrap();
    let obstacles: Vec<_> = scene.obstacles().collect();
    let exact = |tip: Point3| {
        let q = [0.0; 6];
        checker.check_motion(Some(&assembly), &obstacles, 15.0, q, q, |_| tip, 0.0, true)
    };
    let (mut blocked, mut clear) = (0, 0);
    // Twice, so the second sweep answers from certified cells.
    for _ in 0..2 {
        for ix in -6..=24 {
            for iz in 0..=12 {
                let tip = Point3::new(3.7 * f64::from(ix), 1.3, 2.9 * f64::from(iz));
                let found = oracle.pose_hit(tip, Unit3::Z);
                let expected = exact(tip);
                assert_eq!(found.is_some(), expected.is_some(), "{tip:?}");
                if let Some(MachineHit::Collision(hit)) = found {
                    blocked += 1;
                    assert_eq!(
                        (hit.first.as_str(), hit.second.as_str()),
                        ("head housing", "tall clamp")
                    );
                } else {
                    clear += 1;
                }
            }
        }
    }
    assert!(
        blocked > 20 && clear > 200,
        "{blocked} blocked, {clear} clear"
    );

    // A chord through the blocked region is caught between clear ends.
    let low = |x| Point3::new(x, 1.3, 0.0);
    assert!(oracle.pose_hit(low(-20.0), Unit3::Z).is_none());
    assert!(oracle.pose_hit(low(100.0), Unit3::Z).is_none());
    assert!(
        oracle
            .motion_hit((low(-20.0), Unit3::Z), (low(100.0), Unit3::Z))
            .is_some()
    );
    assert!(
        oracle
            .motion_hit((low(-20.0), Unit3::Z), (low(-19.0), Unit3::Z))
            .is_none()
    );
}

#[test]
fn a_rotary_lug_blocks_the_poses_and_chords_the_exact_sweep_blocks() {
    let model = machine(
        "xyza-table",
        json!([
            {"name": "trunnion lug", "mount": "A", "shape": "box",
             "center": [6, 28, 0], "size": [3, 3, 3], "clearance_mm": 0.1}
        ]),
    );
    let setup = setup();
    let tool = tool();
    let scene = ClearanceScene::new();
    let oracle = MachinePoseClearance::new(&model, &setup, "flat", &tool, &scene, None, [0.0; 6])
        .unwrap()
        .unwrap();
    let checker = MachineBodyChecker::new(&model, &setup).unwrap();
    let assembly = BodyAssembly::new(&tool).unwrap();
    let kin = model.kinematics(&setup).unwrap();
    let tip = 2.0 * Vec3::Z;
    let at = |angle| [0.0, 0.0, 2.0, angle, 0.0, 0.0];
    let axis = |angle| Unit3::new(kin.forward(at(angle)).axis.into()).unwrap();
    let mut blocked = 0;
    for step in 0..=58 {
        let angle = 2.5 * f64::from(step);
        let exact = checker.check_motion(
            Some(&assembly),
            &[],
            15.0,
            at(angle),
            at(angle),
            |_| tip,
            0.0,
            true,
        );
        let found = oracle.pose_hit(tip, axis(angle));
        assert_eq!(found.is_some(), exact.is_some(), "A{angle}");
        blocked += usize::from(found.is_some());
    }
    assert!(blocked > 0, "the lug passes through the spindle nose");
    assert!(oracle.pose_hit(tip, axis(0.0)).is_none());
    assert!(oracle.pose_hit(tip, axis(145.0)).is_none());
    let hit = oracle
        .motion_hit((tip, axis(0.0)), (tip, axis(145.0)))
        .expect("the chord sweeps the lug through the nose");
    let MachineHit::Collision(hit) = hit else {
        panic!("{hit:?}");
    };
    assert_eq!(
        (hit.first.as_str(), hit.second.as_str()),
        ("spindle_nose", "trunnion lug")
    );
}

#[test]
fn linear_travel_names_the_joint_and_needs_a_work_offset() {
    let mut profile = serde_json::to_value(profiles::named("xyz").unwrap().machine()).unwrap();
    profile["bodies"] = json!([]);
    profile["body_collision_exclusions"] = json!([]);
    profile["linear_motion"]["x"]["min"] = json!(-100.0);
    profile["linear_motion"]["x"]["max"] = json!(100.0);
    let model = MachineModel::from_json(&profile.to_string()).unwrap();
    let tool = tool();
    let scene = ClearanceScene::new();
    let unknown = setup();
    assert!(
        MachinePoseClearance::new(&model, &unknown, "flat", &tool, &scene, None, [0.0; 6])
            .unwrap()
            .is_none(),
        "no bodies and no work offset leave nothing to check"
    );
    let setup = Setup {
        work_offset: Some([60.0, 0.0, 0.0]),
        ..unknown
    };
    let oracle = MachinePoseClearance::new(&model, &setup, "flat", &tool, &scene, None, [0.0; 6])
        .unwrap()
        .unwrap();
    assert!(
        oracle
            .pose_hit(Point3::new(39.0, 0.0, 0.0), Unit3::Z)
            .is_none()
    );
    let hit = oracle
        .pose_hit(Point3::new(41.0, 0.0, 0.0), Unit3::Z)
        .unwrap();
    assert!(
        matches!(hit, MachineHit::Travel { joint: JointName::X, position, .. } if (position - 101.0).abs() < 1e-9),
        "{hit:?}"
    );
    let chord = |x| (Point3::new(x, 0.0, 0.0), Unit3::Z);
    assert!(oracle.motion_hit(chord(0.0), chord(39.0)).is_none());
    assert!(oracle.motion_hit(chord(0.0), chord(41.0)).is_some());
}
