//! Regression fixtures for certificates on changed smoothing chords.

use super::*;
use chipwise_contact::swept_gouge;
use chipwise_geom::{FaceInfo, MeshBuildOptions, SurfaceHint};

fn block(min: Point3, max: Point3) -> TriMesh {
    let cube = coupons::cube();
    TriMesh::new(
        cube.vertices()
            .iter()
            .map(|p| (p + Vec3::ONE) * 0.5 * (max - min) + min)
            .collect(),
        cube.triangles().to_vec(),
        cube.face_of().to_vec(),
        cube.faces()
            .iter()
            .map(|face| FaceInfo {
                id: face.id,
                hint: SurfaceHint::Freeform,
            })
            .collect(),
        MeshBuildOptions::default(),
    )
    .unwrap()
}

fn chord(pair: &[PoseSample], assembly: &Assembly) -> LinearMove {
    LinearMove::new(pose(&pair[0]), pose(&pair[1]), assembly).unwrap()
}

#[test]
fn smoothing_rechecks_the_swept_fixture_between_clear_poses() {
    let part = coupons::cube();
    let obstruction = block(
        Point3::new(-0.242, -0.062, 2.798),
        Point3::new(-0.238, -0.046, 2.802),
    );
    let mut fixture = Fixture::new(&part, 0.2);
    let step = 0.48;
    let pattern = rows(-step, 0.0, 2.0, step, 3, 1);
    let policy = field(
        [0.0, 0.16, 0.16].map(|t| spherical(t, std::f64::consts::FRAC_PI_2)),
        step,
    );
    let mut job = setup_job(&fixture.chart, &pattern, &policy, 120.0);
    // All margins at the retained poses are above this threshold.
    job.clearance_margin = 1e-5;
    let unobstructed =
        resolve_with_options(&job, &fixture.env(&Admissible::All), &options(2.0)).unwrap();
    fixture
        .scene
        .add_mesh("interior pin", ObstacleKind::Fixture, &obstruction, 0.0)
        .unwrap();
    let env = fixture.env(&Admissible::All);
    let baseline = resolve(&job, &env).unwrap();
    let sweep = |pair: &[PoseSample]| {
        swept_clearance(
            &fixture.scene,
            &fixture.assembly,
            &chord(pair, &fixture.assembly),
            SweepOptions::default(),
        )
        .unwrap()
        .status
    };
    let proposed = &unobstructed.passes[0].samples;
    let checker =
        ClearanceChecker::new(&fixture.scene, &fixture.assembly, SweepOptions::default()).unwrap();
    for sample in proposed {
        let report = checker.pose_report(sample.tip, sample.axis).unwrap();
        assert!(
            report.clearance.lower_bound > job.clearance_margin,
            "{report:?}"
        );
    }
    assert!(baseline.passes.iter().all(|p| {
        p.samples
            .windows(2)
            .all(|pair| matches!(sweep(pair), SweepStatus::Clear))
    }));
    assert!(
        proposed
            .windows(2)
            .any(|pair| matches!(sweep(pair), SweepStatus::Violation { .. }))
    );
    let accepted = resolve_with_options(&job, &env, &options(2.0)).unwrap();
    assert!(!accepted.passes.is_empty());
    for pair in accepted.passes.iter().flat_map(|p| p.samples.windows(2)) {
        assert!(
            matches!(sweep(pair), SweepStatus::Clear),
            "smoothed chord crosses the fixture despite clear endpoint poses"
        );
    }
}

#[test]
fn smoothing_accounts_for_swept_gouge_on_an_air_guide() {
    let part = coupons::cube();
    let obstruction = block(
        Point3::new(-0.122, -0.077, 2.398),
        Point3::new(-0.118, -0.075, 2.402),
    );
    let mut fixture = Fixture::new(&part, 0.2);
    let step = 0.24;
    let pattern = rows(-step, 0.0, 2.0, step, 3, 1);
    let policy = field(
        [0.0, 0.16, 0.16].map(|t| spherical(t, std::f64::consts::FRAC_PI_2)),
        step,
    );
    let mut job = setup_job(&fixture.chart, &pattern, &policy, 120.0);
    job.clearance_margin = 1e-5;
    // The locator sees the finished floor only. The full scene also
    // contains this small design feature next to the exposed cutting flute.
    fixture
        .scene
        .add_part("flute witness", &obstruction, 0.0, 0.0)
        .unwrap();
    let env = fixture.env(&Admissible::All);
    let baseline = resolve(&job, &env).unwrap();
    assert_eq!(baseline.tolerance.used(ToleranceStage::Contact), 0.0);
    let accepted = resolve_with_options(&job, &env, &options(2.0)).unwrap();
    let contact_use = accepted.tolerance.used(ToleranceStage::Contact);
    let share = env.tolerance.share(ToleranceStage::Contact);
    let mut maximum: f64 = 0.0;
    for pair in accepted.passes.iter().flat_map(|p| p.samples.windows(2)) {
        let motion = chord(pair, &fixture.assembly);
        let report = swept_gouge(
            &fixture.scene,
            &fixture.assembly,
            &motion,
            SweepOptions {
                tolerance: share,
                ..SweepOptions::default()
            },
        )
        .unwrap();
        assert!(matches!(report.status, SweepStatus::Clear), "{report:?}");
        maximum = maximum.max((share - report.lower_bound).max(0.0));
    }
    assert!(
        maximum > 1e-4,
        "coupon must expose a nonzero certificate, got {maximum}"
    );
    assert!(
        contact_use >= maximum,
        "recorded Contact use {contact_use} misses certified gouge bound {maximum}"
    );
    accepted.tolerance.check(&env.tolerance).unwrap();
}

#[test]
fn smoothing_rejects_a_new_locate_transition_between_samples() {
    let control_part = coupons::cube();
    let overhang = block(
        Point3::new(-0.242, 0.381, 3.398),
        Point3::new(-0.238, 0.391, 3.402),
    );
    let control = Fixture::new(&control_part, 0.2);
    let fixture = Fixture::new(&overhang, 0.2);
    let step = 0.48;
    let pattern = rows(-step, 0.0, 2.0, step, 3, 1);
    let policy = field(
        [0.35, 0.35, 0.0].map(|t| spherical(t, std::f64::consts::FRAC_PI_2)),
        step,
    );
    let mut job = setup_job(&fixture.chart, &pattern, &policy, 120.0);
    job.clearance_margin = 1e-5;
    let proposed =
        resolve_with_options(&job, &control.env(&Admissible::All), &options(2.0)).unwrap();
    let env = fixture.env(&Admissible::All);
    let baseline = resolve(&job, &env).unwrap();
    assert_eq!(baseline.passes.len(), 1, "{baseline:?}");
    assert_eq!(
        baseline.passes[0].guide_parameters,
        proposed.passes[0].guide_parameters,
    );

    let locator =
        Locator::new(&fixture.bvh, fixture.assembly.cutter(), 0.0, &env.tolerance).unwrap();
    let touched = |tip: ToolPose| {
        locator
            .locate(&LocateQuery::axial(tip.tip, tip.axis, 0.0, 2.0))
            .unwrap()
            .touched
    };
    let proposed = &proposed.passes[0].samples;
    assert!(proposed.iter().all(|sample| !touched(pose(sample))));
    for pair in proposed.windows(2) {
        let motion = chord(pair, &fixture.assembly);
        let report = swept_gouge(
            &fixture.scene,
            &fixture.assembly,
            &motion,
            SweepOptions::default(),
        )
        .unwrap();
        assert!(matches!(report.status, SweepStatus::Clear), "{report:?}");
        assert!(matches!(
            swept_clearance(
                &fixture.scene,
                &fixture.assembly,
                &motion,
                SweepOptions::default(),
            )
            .unwrap()
            .status,
            SweepStatus::Clear,
        ));
    }
    assert!(
        proposed
            .windows(2)
            .map(|pair| chord(pair, &fixture.assembly))
            .any(|motion| touched(motion.pose(0.5)))
    );
    // The plane of the overhang is above the cutting chord, so its gouge
    // and clearance certificates are insufficient to notice this change
    // of contact phase. Re-locating the changed chord detects the trap.
    let accepted = resolve_with_options(&job, &env, &options(2.0)).unwrap();
    assert!(!accepted.passes.is_empty());
    for pair in accepted.passes.iter().flat_map(|p| p.samples.windows(2)) {
        let motion = chord(pair, &fixture.assembly);
        for i in 0..=16 {
            assert!(
                !touched(motion.pose(f64::from(i) / 16.0)),
                "smoothed chord acquires a locate witness between two misses",
            );
        }
    }
}
