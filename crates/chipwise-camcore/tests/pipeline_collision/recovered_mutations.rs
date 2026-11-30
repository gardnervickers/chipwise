use super::*;

#[test]
fn outgoing_lift_chord_checks_gouge_even_when_noncutting_surfaces_clear() {
    let mut coupon = Coupon::new(DQuat::IDENTITY);
    // A rising floor keeps the return chord above the short jaw until
    // the holder is past it.
    let ramp = Rigid::<chipwise_geom::Part, chipwise_geom::Part>::from_rotation_translation(
        DQuat::from_rotation_y(-0.9_f64.atan()),
        Vec3::new(0.0, 0.0, 0.25),
    )
    .unwrap();
    coupon.floor = coupon.floor.transformed(&ramp).unwrap();
    let short_jaw = box_mesh(
        Point3::new(-2.75, WALL_Y, 0.0),
        Point3::new(-2.5, WALL_Y + 1.0, STICKOUT + 0.7),
        DQuat::IDENTITY,
    );
    let fixtures = [short_jaw];
    let bvh = Bvh::new(&coupon.floor);
    // The floor remains the locate surface. This separate design feature
    // crosses only the active cutting length between the accepted poses.
    let web = box_mesh(
        Point3::new(-0.01, 0.29, 0.95),
        Point3::new(0.01, 0.31, 1.10),
        DQuat::IDENTITY,
    );
    let mut scene = coupon.scene(&fixtures);
    let axis = Fixed(Unit3::Z);
    let job = coupon.job(&axis, CollisionResponse::Lift { max: 1.0 });
    let clear = resolve(&job, &coupon.env(&bvh, &scene, &Admissible::All)).unwrap();
    let [piece] = clear.passes.as_slice() else {
        panic!("the jaw alone should leave one pass");
    };
    let [start, end] = piece.samples.as_slice() else {
        panic!("expected one lifted sample and one contact sample");
    };
    assert!(piece.off_contact[0].is_some() && piece.off_contact[1].is_none());
    let as_pose = |sample: &chipwise_toolpath::PoseSample| ToolPose {
        tip: sample.tip,
        axis: sample.axis,
    };
    let chord = LinearMove::new(as_pose(start), as_pose(end), &coupon.assembly).unwrap();

    scene.add_part("thin design web", &web, 0.0, 0.0).unwrap();
    let sweep = SweepOptions::default();
    assert!(matches!(
        swept_clearance(&scene, &coupon.assembly, &chord, sweep)
            .unwrap()
            .status,
        SweepStatus::Clear
    ));
    assert!(matches!(
        swept_gouge(
            &scene,
            &coupon.assembly,
            &chord,
            SweepOptions {
                tolerance: BUDGET.total(),
                ..sweep
            },
        )
        .unwrap()
        .status,
        SweepStatus::Violation { .. }
    ));
    for sample in [start, end] {
        let report =
            chipwise_contact::gouge(&scene, &coupon.assembly, as_pose(sample), BUDGET.total())
                .unwrap();
        assert!(report.lower_bound >= -BUDGET.total(), "{report:?}");
    }

    let error = resolve(&job, &coupon.env(&bvh, &scene, &Admissible::All)).unwrap_err();
    assert_eq!(error.stage, Stage::Clearance);
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    assert!(error.message.contains("cutting chord"), "{error}");
}

#[test]
fn outgoing_tilt_chord_cannot_cross_an_admissibility_gap() {
    let coupon = Coupon::new(DQuat::IDENTITY);
    let short_jaw = box_mesh(
        Point3::new(-3.49, 0.1, STICKOUT),
        Point3::new(-3.45, 0.2, STICKOUT + 1.0),
        DQuat::IDENTITY,
    );
    let fixtures = [short_jaw];
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&fixtures);
    let policy = normal_policy();
    let job = coupon.job(
        &policy,
        CollisionResponse::TiltAway {
            max_tilt: 0.04,
            directions: 4,
        },
    );
    let changed_axis = tilted(0.02, Unit3::X);
    let admissible = Admissible::Union(vec![
        Admissible::Single(Unit3::Z),
        Admissible::Single(changed_axis),
    ]);

    let locator = Locator::new(&bvh, coupon.assembly.cutter(), 0.0, &BUDGET).unwrap();
    let start = locator
        .locate(&LocateQuery::axial(
            Point3::new(-0.5, 0.0, DEPTH),
            changed_axis,
            0.0,
            10.0,
        ))
        .unwrap();
    let motion = LinearMove::new(
        ToolPose {
            tip: start.tip,
            axis: changed_axis,
        },
        ToolPose {
            tip: Point3::new(0.5, 0.0, 0.0),
            axis: Unit3::Z,
        },
        &coupon.assembly,
    )
    .unwrap();
    assert!(matches!(
        swept_clearance(&scene, &coupon.assembly, &motion, SweepOptions::default())
            .unwrap()
            .status,
        SweepStatus::Clear
    ));
    assert!(admissible.contains(changed_axis, 1e-12));
    assert!(admissible.contains(Unit3::Z, 1e-12));
    assert!(!admissible.contains(
        motion.pose(0.5).axis,
        BUDGET.share(ToleranceStage::Orientation) / coupon.assembly.reach()
    ));

    let error = resolve(&job, &coupon.env(&bvh, &scene, &admissible)).unwrap_err();
    assert_eq!(error.stage, Stage::Clearance);
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    assert!(error.message.contains("cutting chord"), "{error}");
}
