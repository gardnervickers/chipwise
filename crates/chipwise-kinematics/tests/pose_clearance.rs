//! The planning oracle agrees with the exact machine-body query.

use chipwise_contact::clearance::{BodyAssembly, ClearanceScene, ObstacleKind};
use chipwise_cutter::{Assembly, AssemblyGeometry, AxialCylinder, Cutter, CutterShape};
use chipwise_geom::{Point3, Unit3, Vec3};
use chipwise_kinematics::{
    JointName, Joints, LowerOptions, LoweredItem, LoweringError, MachineBodyChecker,
    MachineGeometry, MachineHit, MachineModel, MachinePoseClearance, Pose, PoseClearance, Setup,
    lower, profiles,
};
use chipwise_toolpath::{Feed, InterpRule, MoveKind, OpId, PoseSample, Span, ToolId, Toolpath};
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

#[test]
fn a_seeded_chord_is_judged_on_the_branch_continued_from_the_seed() {
    // A lug on the tilting cradle meets the spindle nose with the cradle
    // tilted one way and not the other. The opposite tilt with the platter
    // turned half a turn gives the tool the same axis.
    let model = machine(
        "xyzac-table-table",
        json!([
            {"name": "cradle lug", "mount": "A", "shape": "box",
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
    let axis_at =
        |a: f64, c: f64| Unit3::new(kin.forward([0.0, 0.0, 0.0, a, 0.0, c]).axis.into()).unwrap();
    // The inverse solution nearest `near`, the rule lowering continues by.
    let branch = |axis: Unit3, near: Joints| {
        let pose = Pose {
            tip: tip.to_array(),
            axis: axis.get().to_array(),
        };
        let mut joints = kin.inverse_with_gauge(pose, near, 15.0).unwrap().best;
        joints[..3].fill(0.0);
        joints
    };
    let exact = |joints: Joints| {
        checker
            .check_motion(
                Some(&assembly),
                &[],
                15.0,
                joints,
                joints,
                |_| tip,
                0.0,
                true,
            )
            .is_some()
    };
    let target = axis_at(90.0, -60.0);
    let default = branch(target, [0.0; 6]);
    // A seed pose, itself on the setup's branch, from which the machine
    // continues to the other tilt.
    let (seed, seeded) = [-60.0, -30.0, 30.0, 60.0]
        .into_iter()
        .flat_map(|a| (-4..=4).map(move |i| (a, 20.0 * f64::from(i))))
        .find_map(|(a, c)| {
            let seed = axis_at(a, c);
            let seeded = branch(target, branch(seed, [0.0; 6]));
            (seeded[3].signum() != default[3].signum()).then_some((seed, seeded))
        })
        .expect("a seed that continues to the other tilt");
    assert_ne!(
        exact(default),
        exact(seeded),
        "the lug meets the nose on one tilt only: {default:?} {seeded:?}"
    );
    let chord = [(tip, target), (tip + 0.5 * Vec3::X, target)];
    // Unseeded, the chord is judged on the setup's branch.
    assert_eq!(
        oracle.motion_hit(chord[0], chord[1]).is_some(),
        exact(default)
    );
    // Seeded, on the branch lowering continues on from the seed.
    assert_eq!(
        oracle.path_hit_from((tip, seed), chord).is_some(),
        exact(seeded)
    );
    // Seeded from its own start, the chord is judged as unseeded.
    assert_eq!(
        oracle.path_hit_from(chord[0], chord).is_some(),
        exact(default)
    );
}

struct AssemblyClearance<'a> {
    tool: &'a Assembly,
    scene: &'a ClearanceScene<'a>,
}

impl PoseClearance for AssemblyClearance<'_> {
    fn pose_margin(&self, _tip: Point3, _axis: Unit3) -> f64 {
        f64::INFINITY
    }

    fn path_clear(&self, _poses: &[(Point3, Unit3)], _bounds: &[f64]) -> Result<(), usize> {
        Ok(())
    }

    fn machine_geometry(&self, _tool: &str) -> Option<MachineGeometry<'_>> {
        Some(MachineGeometry {
            assembly: self.tool,
            scene: self.scene,
            stock: None,
        })
    }
}

fn cradle_model(block_both_branches: bool) -> MachineModel {
    let mut bodies = vec![json!(
        {"name": "cradle lug", "mount": "A", "shape": "box",
         "center": [6, 28, 0], "size": [3, 3, 3], "clearance_mm": 0.1}
    )];
    if block_both_branches {
        bodies.push(json!(
            {"name": "opposite cradle lug", "mount": "A", "shape": "box",
             "center": [6, -28, 0], "size": [3, 3, 3], "clearance_mm": 0.1}
        ));
    }
    machine("xyzac-table-table", json!(bodies))
}

fn cradle_pass(model: &MachineModel, setup: &Setup) -> Toolpath {
    let kin = model.kinematics(setup).unwrap();
    let samples = [(0.0, 30.0), (1.0, 145.0)]
        .into_iter()
        .map(|(x, a)| PoseSample {
            tip: Point3::new(x, 0.0, 2.0),
            axis: Unit3::new(kin.forward([0.0, 0.0, 0.0, a, 0.0, 0.0]).axis.into()).unwrap(),
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(600.0),
            contact: None,
            tag: Default::default(),
        })
        .collect();
    Toolpath {
        op: OpId("cradle pass".into()),
        tool: ToolId("flat".into()),
        spans: vec![Span::Simultaneous {
            samples,
            rule: InterpRule::TipLinearAxisSlerp,
        }],
        tolerance: Default::default(),
    }
}

#[test]
fn lowering_uses_the_clear_continuous_rotary_branch() {
    let model = cradle_model(false);
    let setup = Setup {
        start_joints: None,
        ..setup()
    };
    let job = cradle_pass(&model, &setup);
    let tool = tool();
    let scene = ClearanceScene::new();
    let clearance = AssemblyClearance {
        tool: &tool,
        scene: &scene,
    };
    let options = LowerOptions {
        allow_rewind: false,
        ..Default::default()
    };
    let checker = MachineBodyChecker::new(&model, &setup).unwrap();
    let assembly = BodyAssembly::new(&tool).unwrap();
    let sweep = |from: Joints, to: Joints| {
        let tip = |q: Joints| Point3::new(q[0], q[1], q[2]);
        checker.check_motion(
            Some(&assembly),
            &[],
            15.0,
            from,
            to,
            |fraction| tip(from) + fraction * (tip(to) - tip(from)),
            tip(from).distance(tip(to)),
            true,
        )
    };
    let jobs = std::slice::from_ref(&job);

    // C=0 minimizes the setup rotation, but the cut passes through the lug.
    let unchecked = lower(jobs, &model, &setup, &options, None).unwrap();
    let mut cuts = unchecked.items.iter().filter_map(|item| match item {
        LoweredItem::Move(movement) if movement.semantic == MoveKind::Cut => Some(movement),
        _ => None,
    });
    let first = cuts.next().expect("first cut on the cheaper branch");
    let from = first.from;
    let to = cuts.last().unwrap_or(first).to;
    assert!(from[3] > 0.0 && to[3] > 0.0);
    assert!(sweep(from, from).is_none());
    assert!(sweep(to, to).is_none());
    let hit = sweep(from, to).expect("the cheaper branch hits between samples");
    assert_eq!(hit.second, "cradle lug");
    assert!((0.0..1.0).contains(&hit.fraction));

    let checked = lower(jobs, &model, &setup, &options, Some(&clearance)).unwrap();
    let kin = model.kinematics(&setup).unwrap();
    let axis = |q| Unit3::new(kin.forward(q).axis.into()).unwrap();
    let mut previous: Option<Joints> = None;
    for item in &checked.items {
        assert!(!matches!(item, LoweredItem::Reposition(_)));
        let LoweredItem::Move(movement) = item else {
            continue;
        };
        assert_eq!(movement.semantic, MoveKind::Cut);
        if let Some(previous) = previous {
            assert_eq!(movement.from, previous);
        } else {
            assert_eq!(movement.from[0], 0.0);
        }
        for joints in [movement.from, movement.to] {
            let intended_a = 30.0 + 115.0 * joints[0];
            assert!((joints[3] + intended_a).abs() < 1e-9, "{joints:?}");
            assert!((joints[5].abs() - 180.0).abs() < 1e-9, "{joints:?}");
            assert!(axis(joints).angle_to(&axis([0.0, 0.0, 0.0, intended_a, 0.0, 0.0])) < 1e-9);
        }
        assert!((movement.to[5] - movement.from[5]).abs() < 1e-9);
        assert!(sweep(movement.from, movement.to).is_none());
        previous = Some(movement.to);
    }
    assert_eq!(previous.unwrap()[0], 1.0);

    // A known starting position at the first cut pose pins the branch.
    let locked = Setup {
        start_joints: Some(from),
        ..setup
    };
    let error = lower(jobs, &model, &locked, &options, Some(&clearance)).unwrap_err();
    assert!(matches!(
        error,
        LoweringError::MachineCollision { collision, reposition: false, .. }
            if collision.second == "cradle lug"
    ));
}

#[test]
fn only_a_failed_sweep_restarts_selection_and_a_retry_can_be_cancelled() {
    use chipwise_kinematics::{LowerControl, LowerStage, lower_with_control};
    use std::{
        cell::Cell,
        sync::atomic::{AtomicBool, Ordering},
    };

    let model = cradle_model(false);
    let setup = Setup {
        start_joints: None,
        ..setup()
    };
    let job = cradle_pass(&model, &setup);
    let tool = tool();
    let scene = ClearanceScene::new();
    let clearance = AssemblyClearance {
        tool: &tool,
        scene: &scene,
    };
    for (check, stop, expected) in [(false, false, 1), (true, false, 2), (true, true, 2)] {
        let passes = Cell::new(0);
        let cancel = AtomicBool::new(false);
        let progress = |_, stage, fraction| {
            if stage == LowerStage::Select && fraction == 0.0 {
                passes.set(passes.get() + 1);
                if stop && passes.get() == 2 {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
        };
        let result = lower_with_control(
            std::slice::from_ref(&job),
            &model,
            &setup,
            &Default::default(),
            check.then_some(&clearance as &dyn PoseClearance),
            &LowerControl {
                cancel: Some(&cancel),
                progress: Some(&progress),
            },
        );
        assert_eq!(passes.get(), expected);
        if stop {
            assert!(matches!(result, Err(LoweringError::Canceled)));
        } else {
            result.unwrap();
        }
    }
}

#[test]
fn lowering_reports_the_lug_when_both_continuous_rotary_branches_collide() {
    let model = cradle_model(true);
    let setup = Setup {
        start_joints: None,
        ..setup()
    };
    let job = cradle_pass(&model, &setup);
    let tool = tool();
    let scene = ClearanceScene::new();
    let clearance = AssemblyClearance {
        tool: &tool,
        scene: &scene,
    };
    let options = LowerOptions {
        allow_rewind: false,
        ..Default::default()
    };
    let error = lower(&[job], &model, &setup, &options, Some(&clearance)).unwrap_err();
    let LoweringError::MachineCollision {
        at,
        collision,
        reposition: false,
    } = error
    else {
        panic!("expected a cutting collision, got {error}");
    };
    assert_eq!(at.op_id.0, "cradle pass");
    assert_eq!(at.index, 1);
    assert_eq!(at.tip, collision.tip);
    assert!((0.0..1.0).contains(&collision.fraction));
    assert_eq!(collision.first, "spindle_nose");
    assert!(matches!(
        collision.second.as_str(),
        "cradle lug" | "opposite cradle lug"
    ));
}

/// A profile with travel on every linear axis and no bodies.
fn limited(family: &str) -> MachineModel {
    let mut profile = serde_json::to_value(profiles::named(family).unwrap().machine()).unwrap();
    profile["bodies"] = json!([]);
    profile["body_collision_exclusions"] = json!([]);
    for axis in ["x", "y", "z"] {
        profile["linear_motion"][axis]["min"] = json!(-300.0);
        profile["linear_motion"][axis]["max"] = json!(300.0);
    }
    MachineModel::from_json(&profile.to_string()).unwrap()
}

#[test]
fn the_safe_height_is_where_a_retract_along_the_tool_reaches_travel() {
    let tool = tool();
    let scene = ClearanceScene::new();
    let unknown = setup();
    let setup = Setup {
        work_offset: Some([0.0, 0.0, -100.0]),
        ..unknown.clone()
    };
    let tip = Point3::new(10.0, -5.0, 2.0);
    // Straight up on a three-axis machine, and along a leaning tool on a
    // head-head machine, where X and Z move together on the retract.
    for (family, axis) in [
        ("xyz", Unit3::Z),
        (
            "xyzbc-head-head",
            Unit3::new(Vec3::new(0.5, 0.0, 1.0)).unwrap(),
        ),
    ] {
        let model = limited(family);
        let oracle =
            MachinePoseClearance::new(&model, &setup, "flat", &tool, &scene, None, [0.0; 6])
                .unwrap()
                .unwrap();
        let height = oracle.safe_height(tip, axis).expect("travel is known");
        assert!(height > 10.0, "{family}: {height}");
        let at = |distance: f64| oracle.pose_hit(tip + axis.get() * distance, axis);
        assert!(at(height - 0.01).is_none(), "{family}: {height}");
        assert!(
            matches!(at(height + 0.01), Some(MachineHit::Travel { .. })),
            "{family}: {height}"
        );
        // Without a work offset travel is unknown, so there is no height.
        let free =
            MachinePoseClearance::new(&model, &unknown, "flat", &tool, &scene, None, [0.0; 6])
                .unwrap();
        assert!(free.is_none_or(|free| free.safe_height(tip, axis).is_none()));
    }

    // A body met on the way up leaves no safe height.
    let mut profile = serde_json::to_value(limited("xyz").machine()).unwrap();
    profile["bodies"] = json!([
        {"name": "head housing", "mount": "Z", "shape": "box",
         "center": [0, 0, 10], "size": [30, 30, 20]}
    ]);
    let model = MachineModel::from_json(&profile.to_string()).unwrap();
    let post = machine(
        "xyz",
        json!([
            {"name": "bridge", "mount": "fixed", "shape": "box",
             "center": [10, -5, 120], "size": [60, 60, 5]}
        ]),
    );
    let mut scene = ClearanceScene::new();
    scene
        .add_mesh("bridge", ObstacleKind::Fixture, &post.bodies()[0].mesh, 0.0)
        .unwrap();
    let oracle = MachinePoseClearance::new(&model, &setup, "flat", &tool, &scene, None, [0.0; 6])
        .unwrap()
        .unwrap();
    assert!(oracle.pose_hit(tip, Unit3::Z).is_none());
    assert_eq!(oracle.safe_height(tip, Unit3::Z), None);
}
