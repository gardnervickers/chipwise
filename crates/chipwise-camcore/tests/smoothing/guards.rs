use chipwise_geom::{FaceId, FaceInfo, MeshBuildOptions, SurfaceHint};

use super::*;

fn compact_box(half_extent: Vec3, center: Vec3) -> TriMesh {
    let cube = coupons::cube();
    TriMesh::new(
        cube.vertices()
            .iter()
            .map(|v| *v * half_extent + center)
            .collect(),
        cube.triangles().to_vec(),
        vec![FaceId(0); cube.triangles().len()],
        vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap()
}

#[test]
fn smoothing_pins_a_lift_that_started_in_air() {
    let part = coupons::cube();
    let fixture_box = compact_box(Vec3::new(0.015, 0.015, 0.035), Vec3::new(0.0, 0.164, 1.985));
    let mut fixture = Fixture::new(&part, 0.2);
    fixture
        .scene
        .add_mesh("short clamp", ObstacleKind::Fixture, &fixture_box, 0.0)
        .unwrap();

    let step = 0.36;
    let pattern = rows(-step, 0.0, 1.2, step, 3, 1);
    let policy = field(
        [0.0, 0.09, 0.0].map(|theta| spherical(theta, std::f64::consts::FRAC_PI_2)),
        step,
    );
    let mut job = setup_job(&fixture.chart, &pattern, &policy, 120.0);
    job.collision_response = CollisionResponse::Lift { max: 2.2 };
    job.clearance_margin = 0.005;
    let env = fixture.env(&Admissible::All);
    let baseline = resolve(&job, &env).unwrap();
    let smoothed = resolve_with_options(&job, &env, &options(10.0)).unwrap();
    let [before] = baseline.passes.as_slice() else {
        panic!("the fixture must keep one uninterrupted lifted pass")
    };
    let [after] = smoothed.passes.as_slice() else {
        panic!("the smoothed pass must stay uninterrupted")
    };
    assert_eq!(before.off_contact, after.off_contact);
    let mut lift_count = 0;
    for ((before, after), off_contact) in before
        .samples
        .iter()
        .zip(&after.samples)
        .zip(&before.off_contact)
    {
        assert!(
            before.contact.is_none(),
            "the original guide stays above the part"
        );
        if off_contact.is_some() {
            lift_count += 1;
            assert_eq!(before, after, "smoothing must hold the full lifted pose");
        }
    }
    assert_eq!(lift_count, 1);
}

#[test]
fn smoothing_updates_error_when_the_axis_moves() {
    let part = coupons::cube();
    let fixture = Fixture::new(&part, 0.2);
    let step = 0.24;
    let pattern = rows(-step, 0.0, 0.95, step, 3, 1);
    let policy = tilt_field(&[0.0, 0.015, 0.0], step);
    let job = setup_job(&fixture.chart, &pattern, &policy, 120.0);
    let env = fixture.env(&Admissible::All);
    let smoothed = resolve_with_options(&job, &env, &options(1.0)).unwrap();
    let mut largest_change: f64 = 0.0;
    for pass in &smoothed.passes {
        for (sample, decision) in pass.samples.iter().zip(&pass.axis_decisions) {
            let error = decision.requested.angle_to(&sample.axis);
            assert_eq!(decision.error_rad, error);
            largest_change = largest_change.max(error);
        }
    }
    assert!(
        largest_change > 0.001,
        "the fixture must move at least one axis"
    );
}
