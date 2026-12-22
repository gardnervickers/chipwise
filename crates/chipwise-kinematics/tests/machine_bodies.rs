use chipwise_contact::{
    ContactBackend,
    clearance::{BodyAssembly, ClearanceScene, ObstacleKind},
};
use chipwise_cutter::{Assembly, AssemblyGeometry, AxialCylinder, Cutter, CutterShape};
use chipwise_geom::{Point3, Unit3, Vec3, tolerance::ToleranceBudget};
use chipwise_kinematics::{
    Joints, LowerOptions, LoweredItem, LoweringError, MachineBodyChecker, MachineGeometry,
    MachineModel, PoseClearance, Setup, lower, profiles,
};
use chipwise_toolpath::{
    Clearance, CubicSpline, Feed, MoveKind, OpId, Pose, RepositionReason, Span, ToolId, Toolpath,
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

struct Geometry<'a> {
    assembly: &'a Assembly,
    scene: &'a ClearanceScene<'a>,
}

impl PoseClearance for Geometry<'_> {
    fn pose_margin(&self, _tip: Point3, _axis: Unit3) -> f64 {
        f64::INFINITY
    }

    fn path_clear(&self, _poses: &[(Point3, Unit3)], _bounds: &[f64]) -> Result<(), usize> {
        Ok(())
    }

    fn machine_geometry(&self, _tool: &str) -> Option<MachineGeometry<'_>> {
        Some(MachineGeometry {
            assembly: self.assembly,
            scene: self.scene,
            stock: None,
        })
    }
}

#[test]
fn steep_a_trunnion_hits_the_nose_and_reposition_raises_the_retract() {
    let model = machine(
        "xyza-table",
        json!([
            {"name": "trunnion lug", "mount": "A", "shape": "box",
             "center": [6, 28, 0], "size": [3, 3, 3], "clearance_mm": 0.1}
        ]),
    );
    let setup = Setup {
        start_joints: Some([0.0; 6]),
        work_offset: Some([0.0; 3]),
        gauge_lengths: [("flat".into(), 15.0)].into(),
        ..Setup::default()
    };
    let checker = MachineBodyChecker::new(&model, &setup).unwrap();
    let tool = tool();
    let assembly = BodyAssembly::new(&tool).unwrap();
    let at = |angle| [0.0, 0.0, 2.0, angle, 0.0, 0.0];
    let tip = |_| 2.0 * Vec3::Z;
    let sweep =
        |a, b| checker.check_motion(Some(&assembly), &[], 15.0, at(a), at(b), tip, 0.0, true);
    assert!(sweep(0.0, 0.0).is_none());
    assert!(sweep(145.0, 145.0).is_none());
    let hit = sweep(0.0, 145.0).expect("the rotary sweep crosses the spindle nose");
    assert_eq!(
        (hit.first.as_str(), hit.second.as_str()),
        ("spindle_nose", "trunnion lug")
    );
    assert!(!hit.unresolved);
    assert!((0.0..1.0).contains(&hit.fraction));

    // Reparent the unchanged geometry to the stationary frame to simulate
    // dropping the rotary transform from the clearance query.
    let mut zero_pose = serde_json::to_value(model.machine()).unwrap();
    zero_pose["bodies"][0]["mount"] = json!("fixed");
    let zero_pose = MachineModel::from_json(&zero_pose.to_string()).unwrap();
    let zero_checker = MachineBodyChecker::new(&zero_pose, &setup).unwrap();
    assert!(
        zero_checker
            .check_motion(
                Some(&assembly),
                &[],
                15.0,
                at(0.0),
                at(145.0),
                tip,
                0.0,
                true
            )
            .is_none()
    );

    let kin = model.kinematics(&setup).unwrap();
    let pose = |angle| Pose {
        tip: Point3::ZERO,
        axis: Unit3::new(kin.forward(at(angle)).axis.into()).unwrap(),
    };
    let path = Toolpath {
        op: OpId("index".into()),
        tool: ToolId("flat".into()),
        spans: vec![Span::Reposition {
            from: pose(0.0),
            to: pose(145.0),
            via: Clearance::Sphere {
                center: Point3::ZERO,
                radius: 2.0,
            },
            reason: RepositionReason::OrientationChange,
        }],
        tolerance: Default::default(),
    };
    let scene = ClearanceScene::new();
    let provider = Geometry {
        assembly: &tool,
        scene: &scene,
    };
    let bodyless = machine("xyza-table", json!([]));
    let unchanged = lower(
        std::slice::from_ref(&path),
        &bodyless,
        &setup,
        &LowerOptions::default(),
        None,
    )
    .unwrap();
    assert_eq!(
        unchanged,
        lower(
            std::slice::from_ref(&path),
            &bodyless,
            &setup,
            &LowerOptions::default(),
            Some(&provider)
        )
        .unwrap()
    );
    let limited = LowerOptions {
        rewind_distance_mm: 0.001,
        ..LowerOptions::default()
    };
    // The positive sweep must still fail if a physical index requires it.
    let positive = LowerOptions {
        indexed_rotaries: [(path.op.0.clone(), at(145.0))].into(),
        exact_index_windings: true,
        ..limited.clone()
    };
    let solve = |machine: &MachineModel, options: &LowerOptions| {
        lower(
            std::slice::from_ref(&path),
            machine,
            &setup,
            options,
            Some(&provider),
        )
    };
    let blocked = |machine: &MachineModel, options: &LowerOptions, lug: &str| {
        let error = solve(machine, options).unwrap_err();
        let LoweringError::MachineCollision {
            at,
            collision,
            reposition: true,
        } = error
        else {
            panic!("expected named reposition refusal, got {error}");
        };
        assert_eq!(at.op_id.0, "index");
        assert_eq!(at.tip, collision.tip);
        assert_eq!(collision.first, "spindle_nose");
        assert_eq!(collision.second, lug);
        assert!(!collision.unresolved);
    };
    blocked(&model, &positive, "trunnion lug");

    // The same tool direction is reachable by turning the other way. Check
    // every emitted TCP chord, including retract and approach, with its own
    // linearly interpolated tip and unwrapped angles.
    let reverse = solve(&model, &limited).unwrap();
    let [LoweredItem::Reposition(link)] = reverse.items.as_slice() else {
        panic!("missing reverse turn")
    };
    assert!(matches!(link.via, Clearance::Sphere { radius: 2.0, .. }));
    let mut previous = setup.start_joints.unwrap();
    let point = |q: Joints| Vec3::new(q[0], q[1], q[2]);
    for motion in &link.expanded {
        let (from, to) = (motion.from, motion.to);
        assert_eq!(from, previous);
        assert!(to[3] <= from[3] && model.rotaries()[0].travel.contains(to[3]));
        assert!(matches!(
            motion.motion,
            chipwise_kinematics::TcpMotion::Rapid | chipwise_kinematics::TcpMotion::Linear
        ));
        let (a, b) = (point(from), point(to));
        assert!(b.x.abs() < 1e-9 && b.length() <= 2.0 + 1e-9);
        let hit = checker.check_motion(
            Some(&assembly),
            &[],
            15.0,
            from,
            to,
            |t| a.lerp(b, t),
            a.distance(b),
            true,
        );
        assert!(hit.is_none(), "{from:?} to {to:?}: {hit:?}");
        previous = to;
    }
    assert_eq!(point(previous), Point3::ZERO);
    assert!((previous[3] + 215.0).abs() < 1e-9);
    assert!(pose(previous[3]).axis.angle_to(&pose(145.0).axis) < 1e-9);

    // Exclude the complementary turn, then block it independently with
    // a second lug that sweeps through the spindle at A−90.
    let mut bounded = model.machine().clone();
    bounded.rotaries[0].winding_limit_deg = Some(180.0);
    let bounded = MachineModel::from_machine(&bounded).unwrap();
    let both = machine(
        "xyza-table",
        json!([
            {"name": "trunnion lug", "mount": "A", "shape": "box",
             "center": [6, 28, 0], "size": [3, 3, 3], "clearance_mm": 0.1},
            {"name": "opposite lug", "mount": "A", "shape": "box",
             "center": [6, -28, 0], "size": [3, 3, 3], "clearance_mm": 0.1}
        ]),
    );
    blocked(&bounded, &limited, "trunnion lug");
    blocked(&both, &limited, "trunnion lug");
    let negative = LowerOptions {
        indexed_rotaries: [(path.op.0.clone(), previous)].into(),
        ..positive
    };
    blocked(&both, &negative, "opposite lug");

    let raised = solve(&model, &LowerOptions::default()).unwrap();
    let scalar_scene = ClearanceScene::with_backend(ContactBackend::Scalar);
    let scalar_provider = Geometry {
        assembly: &tool,
        scene: &scalar_scene,
    };
    assert_eq!(
        raised,
        lower(
            &[path],
            &model,
            &setup,
            &LowerOptions::default(),
            Some(&scalar_provider)
        )
        .unwrap()
    );
    assert_ne!(raised, unchanged);
    assert!((raised.moves().last().unwrap().to[3] - 145.).abs() < 1e-9);
    let [LoweredItem::Reposition(link)] = raised.items.as_slice() else {
        panic!("missing reposition")
    };
    assert!(matches!(link.via, Clearance::Sphere { radius, .. } if radius > 2.0));
}

#[test]
fn head_housing_follows_both_rotaries_and_hits_a_tall_fixture() {
    let model = machine(
        "xyzbc-head-head",
        json!([
            {"name": "head housing", "mount": "B", "shape": "box",
             "center": [0, 0, 25], "size": [4, 4, 4]}
        ]),
    );
    let fixture = machine(
        "xyz",
        json!([
            {"name": "tall vise", "mount": "fixed", "shape": "box",
             "center": [0, 40, 12], "size": [5, 5, 24]}
        ]),
    );
    let mut scene = ClearanceScene::new();
    scene
        .add_mesh(
            "tall vise",
            ObstacleKind::Fixture,
            &fixture.bodies()[0].mesh,
            0.0,
        )
        .unwrap();
    let obstacles = scene.obstacles().collect::<Vec<_>>();
    let setup = Setup::default();
    let checker = MachineBodyChecker::new(&model, &setup).unwrap();
    let joints = |b, c| [0.0, 0.0, 0.0, 0.0, b, c];
    let check =
        |q: Joints| checker.check_motion(None, &obstacles, 15.0, q, q, |_| Vec3::ZERO, 0.0, true);
    assert!(check(joints(0.0, 0.0)).is_none());
    assert!(check(joints(90.0, 0.0)).is_none());
    let hit = check(joints(90.0, 90.0)).expect("outer C carries the B housing toward the vise");
    assert_eq!(
        (hit.first.as_str(), hit.second.as_str()),
        ("head housing", "tall vise")
    );
}

#[test]
fn pure_linear_table_sweep_catches_a_between_endpoint_crossing() {
    let model = machine(
        "xyz",
        json!([
            {"name": "table", "mount": "Y", "shape": "box", "center": [0, 0, 0], "size": [2, 2, 2]},
            {"name": "stop", "mount": "fixed", "shape": "box", "center": [-1, 0, 0], "size": [1, 1, 1]}
        ]),
    );
    let setup = Setup::default();
    let checker = MachineBodyChecker::new(&model, &setup).unwrap();
    let joints = |x| [x, 0.0, 0.0, 0.0, 0.0, 0.0];
    let sweep = |a: f64, b: f64| {
        checker.check_motion(
            None,
            &[],
            0.0,
            joints(a),
            joints(b),
            |f| Vec3::X * (a + f * (b - a)),
            (b - a).abs(),
            true,
        )
    };
    assert!(sweep(-10.0, -10.0).is_none());
    assert!(sweep(10.0, 10.0).is_none());
    let hit = sweep(-10.0, 10.0).unwrap();
    assert_eq!((hit.first.as_str(), hit.second.as_str()), ("table", "stop"));
    assert!(!hit.unresolved);
}

#[test]
fn spline_falls_back_when_its_curve_hits_a_machine_body_off_the_chord() {
    let model = machine(
        "xyz",
        json!([
            {"name": "table", "mount": "Y", "shape": "box", "center": [0, 0, -40], "size": [0.5, 0.5, 0.5]},
            {"name": "stop", "mount": "fixed", "shape": "box", "center": [-2.5, -2.25, -40], "size": [0.5, 0.5, 0.5]}
        ]),
    );
    let curve = CubicSpline::new([
        Vec3::ZERO,
        Vec3::new(10.0 / 3.0, 4.0, 0.0),
        Vec3::new(20.0 / 3.0, 4.0, 0.0),
        10.0 * Vec3::X,
    ])
    .unwrap();
    let path = [Toolpath {
        op: OpId("spline".into()),
        tool: ToolId("flat".into()),
        spans: vec![Span::Spline {
            axis: Unit3::Z,
            curve,
            kind: MoveKind::Link,
            feed: Feed::PerMinute(300.0),
            tag: Default::default(),
        }],
        tolerance: Default::default(),
    }];
    let setup = Setup {
        start_joints: Some([0.0; 6]),
        work_offset: Some([0.0; 3]),
        gauge_lengths: [("flat".into(), 15.0)].into(),
        ..Setup::default()
    };
    // Deliberately allow a single fallback chord along Y=0. The exact
    // curve moves the table into the stop at one quarter of the span.
    let options = LowerOptions {
        tolerance: ToleranceBudget::new(6.0, [5.0, 0.1, 0.1, 0.1, 0.1]).unwrap(),
        ..LowerOptions::default()
    };
    let bodyless = machine("xyz", json!([]));
    let baseline = lower(&path, &bodyless, &setup, &options, None).unwrap();
    assert_eq!(baseline.items.len(), 1);
    assert!(baseline.splines[0].native_travel_checked);

    let guarded = lower(&path, &model, &setup, &options, None).unwrap();
    assert_eq!(guarded.items, baseline.items);
    assert!(!guarded.splines[0].native_travel_checked);
}
