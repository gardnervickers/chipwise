//! Tests of independently moving approach directions and cutter axes.

use chipwise_contact::{
    AdaptiveInterval, AdaptiveOptions, ContactError, Guide, GuideAxes, GuideProjection,
    LocateQuery, Locator,
};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{
    Bvh, FaceId, FaceInfo, MeshBuildOptions, Polyline3, SurfaceHint, TriMesh, Unit3, Vec3,
    glam::{DQuat, EulerRot},
    tolerance::{ToleranceBudget, ToleranceStage},
};
use rayon::ThreadPoolBuilder;
use std::f64::consts::PI;

const FINISH: ToleranceBudget = ToleranceBudget::finishing();
const BALL_RADIUS: f64 = 0.7;

fn plane(rotation: DQuat) -> TriMesh {
    let corners = [
        Vec3::new(-20.0, -20.0, 0.0),
        Vec3::new(20.0, -20.0, 0.0),
        Vec3::new(20.0, 20.0, 0.0),
        Vec3::new(-20.0, 20.0, 0.0),
    ];
    TriMesh::new(
        corners.map(|point| rotation * point).to_vec(),
        vec![[0, 1, 2], [0, 2, 3]],
        vec![FaceId(0); 2],
        vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap()
}

fn ball() -> Cutter {
    Cutter::new(
        CutterShape::Ball {
            diameter: 2.0 * BALL_RADIUS,
        },
        3.0,
    )
    .unwrap()
}

fn unit(x: f64, y: f64) -> Vec3 {
    Vec3::new(x, y, 1.0).normalize()
}

fn slerp(from: Vec3, to: Vec3, f: f64) -> Vec3 {
    DQuat::IDENTITY.slerp(DQuat::from_rotation_arc(from, to), f) * from
}

#[test]
fn per_vertex_projection_matches_dense_location_in_random_part_frames() {
    let mut seed = 0x3c71_2a49_8ec0_d317_u64;
    let mut random_angle = || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((seed >> 11) as f64 * 2.0_f64.powi(-53) * 2.0 - 1.0) * PI
    };
    let options = AdaptiveOptions {
        initial_spacing: 8.0,
        minimum_step: 0.0001,
        max_depth: 24,
    };
    let local_points = [
        Vec3::new(-2.0, -0.8, -0.65),
        Vec3::new(0.3, -0.6, -0.2),
        Vec3::new(2.0, 1.0, -0.9),
    ];
    let local_directions = [unit(-0.41, 0.12), unit(0.23, 0.27), unit(0.37, -0.22)];
    let cutter = ball();
    for case in 0..8 {
        let rotation = DQuat::from_euler(
            EulerRot::XYZ,
            random_angle(),
            random_angle(),
            random_angle(),
        );
        let local_axes = if case % 2 == 0 {
            [unit(0.27, -0.16), unit(-0.10, -0.26), unit(0.17, 0.10)]
        } else {
            [Vec3::Z; 3]
        };
        let mesh = plane(rotation);
        let bvh = Bvh::new(&mesh);
        let locator = Locator::new(&bvh, &cutter, 0.0, &FINISH).unwrap();
        let path = Polyline3::new(local_points.map(|point| rotation * point).to_vec()).unwrap();
        let axes = local_axes.map(|axis| Unit3::new(rotation * axis).unwrap());
        let directions =
            local_directions.map(|direction| Unit3::new(rotation * direction).unwrap());
        let guide = Guide {
            path: &path,
            axes: GuideAxes::PerVertex(&axes),
            projection: GuideProjection::PerVertex(&directions),
            t_min: 0.0,
            t_max: 3.0,
        };
        let result = locator.sample_guide(&guide, &options, &FINISH).unwrap();
        assert_eq!(result.stats.transition_intervals, 0, "case {case}");
        assert_eq!(result.stats.unresolved_intervals, 0, "case {case}");
        assert!(result.samples.len() >= 5, "case {case}");
        let first_length = path.points()[0].distance(path.points()[1]);
        for (samples, interval) in result.samples.windows(2).zip(&result.intervals) {
            let AdaptiveInterval::Certified { bound_mm } = *interval else {
                panic!("case {case} gave {interval:?}");
            };
            assert!(bound_mm <= FINISH.share(ToleranceStage::Contact));
            let a = samples[0];
            let b = samples[1];
            assert!(a.contact.touched && b.contact.touched);
            assert_eq!(a.contact.role, b.contact.role);
            for step in 0..=8 {
                let f = f64::from(step) / 8.0;
                let s = (b.s - a.s).mul_add(f, a.s);
                let (i, along) = if s <= first_length {
                    (0, s / first_length)
                } else {
                    (1, (s - first_length) / (path.length() - first_length))
                };
                let point = local_points[i].lerp(local_points[i + 1], along);
                let axis = slerp(local_axes[i], local_axes[i + 1], along);
                let direction = slerp(local_directions[i], local_directions[i + 1], along);
                let query = LocateQuery::new(
                    rotation * point,
                    rotation * axis,
                    rotation * direction,
                    guide.t_min,
                    guide.t_max,
                )
                .unwrap();
                let oracle = locator.locate(&query).unwrap();
                let tip_height = BALL_RADIUS * (1.0 - axis.z);
                let t = (tip_height - point.z) / direction.z;
                let exact = rotation * (point + t * direction);
                assert!(oracle.touched && oracle.role == a.contact.role);
                assert!(oracle.tip.distance(exact) < 1e-9);
                let chord = a.contact.tip.lerp(b.contact.tip, f);
                assert!(
                    oracle.tip.distance(chord) <= bound_mm + 1e-9,
                    "case {case}, s={s}: {oracle:?} exceeds {bound_mm} mm from chord {chord}"
                );
                if step == 0 || step == 8 {
                    assert!(oracle.tip.distance(chord) < 1e-9);
                }
            }
        }
        if case == 0 {
            let four = ThreadPoolBuilder::new().num_threads(4).build().unwrap();
            let guides = [guide; 6];
            assert!(
                four.install(|| locator.sample_guides(&guides, &options, &FINISH))
                    .iter()
                    .all(|sampled| sampled.as_ref().unwrap() == &result)
            );
        }
    }
}

#[test]
fn per_vertex_projection_checks_retained_vertex_count_and_antipodes() {
    let mesh = plane(DQuat::IDENTITY);
    let bvh = Bvh::new(&mesh);
    let cutter = ball();
    let locator = Locator::new(&bvh, &cutter, 0.0, &FINISH).unwrap();
    let guide_start = Vec3::new(-1.0, 0.0, -1.0);
    let path = Polyline3::new(vec![guide_start, guide_start, Vec3::X - Vec3::Z]).unwrap();
    let options = AdaptiveOptions::default();
    let bad_count = [Unit3::Z; 3];
    let antipodal = [Unit3::Z, Unit3::new(-Vec3::Z).unwrap()];
    for directions in [&bad_count[..], &antipodal[..]] {
        let guide = Guide {
            path: &path,
            axes: GuideAxes::Fixed(Unit3::Z),
            projection: GuideProjection::PerVertex(directions),
            t_min: 0.0,
            t_max: 3.0,
        };
        assert!(matches!(
            locator.sample_guide(&guide, &options, &FINISH),
            Err(ContactError::InvalidGuide { location, .. }) if location == guide_start
        ));
    }
}
