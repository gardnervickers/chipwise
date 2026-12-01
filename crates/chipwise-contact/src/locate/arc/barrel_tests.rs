use std::hint::black_box;
use std::time::Instant;

use chipwise_cutter::{BarrelForm, Cutter, CutterShape};
use chipwise_geom::glam::DQuat;
use chipwise_geom::tolerance::ToleranceBudget;
use chipwise_geom::{Bvh, FaceId, FaceInfo, MeshBuildOptions, SurfaceHint, TriMesh, Vec3};

use crate::locate::{LocateQuery, Locator};

// Fixed pseudo-random sequence without introducing a test dependency.
fn random(state: &mut u64) -> f64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1);
    f64::from((*state >> 32) as u32) / f64::from(u32::MAX)
}

fn tangent_barrel() -> BarrelForm {
    BarrelForm::Tangent {
        diameter: 6.0,
        profile_radius: 80.0,
        corner_radius: 0.3,
        crown_height: 3.5,
    }
}

#[test]
fn random_circle_segment_poses_match_the_general_directional_solver() {
    let mut state = 0x8759_5ec7_36c8_4002;
    for (form, flank_height) in [
        (tangent_barrel(), 3.5),
        (
            BarrelForm::Taper {
                tip_diameter: 3.2,
                profile_radius: 38.0,
                corner_radius: 0.4,
                half_angle: 0.23,
            },
            3.0,
        ),
        (
            BarrelForm::Lens {
                diameter: 6.0,
                profile_radius: 22.0,
                corner_radius: 0.3,
            },
            0.1,
        ),
    ] {
        let cutter = Cutter::new(CutterShape::Barrel { form: form.clone() }, 8.0).unwrap();
        let meridian_radius = cutter.profile().radius_at(flank_height).unwrap();
        let mut contacts = 0;
        let mut flank_contacts = 0;
        let mut worst_error = 0.0_f64;
        for i in 0..1024 {
            let vector =
                |state: &mut u64| Vec3::from_array([0; 3].map(|_| 2.0 * random(state) - 1.0));
            let rotate = DQuat::from_axis_angle(
                vector(&mut state).normalize(),
                std::f64::consts::TAU * random(&mut state),
            );
            let displacement = 30.0 * vector(&mut state);
            let project = |p: Vec3| rotate * p + displacement;
            let neighborhood = Vec3::new(-meridian_radius, 0.0, flank_height);
            let triangle: Vec<_> = (0..3)
                .map(|_| project(neighborhood + 2.0 * vector(&mut state)))
                .collect();
            let mesh = TriMesh::new(
                triangle,
                vec![[0, 1, 2]],
                vec![FaceId(0)],
                vec![FaceInfo {
                    id: FaceId(0),
                    hint: SurfaceHint::Freeform,
                }],
                MeshBuildOptions::default(),
            )
            .unwrap();
            let bvh = Bvh::new(&mesh);
            let allowance = if i % 2 == 0 { 0.0 } else { 0.04 };
            let locator =
                Locator::new(&bvh, &cutter, allowance, &ToleranceBudget::finishing()).unwrap();
            let reference = Locator::from_profile(
                &bvh,
                cutter.profile(),
                allowance,
                &ToleranceBudget::finishing(),
            )
            .unwrap();
            let perturbation = vector(&mut state) * if i % 8 == 0 { 1e-8 } else { 0.65 };
            let query = LocateQuery::new(
                project(vector(&mut state)),
                rotate * Vec3::Z,
                rotate * (Vec3::X + perturbation),
                -4.0,
                4.0,
            )
            .unwrap();
            let fast = locator.locate(&query);
            let reference = reference.locate(&query);
            match (fast, reference) {
                (Ok(a), Ok(b)) => {
                    assert_eq!(a.touched, b.touched, "{form:?} pose {i}: {a:?} vs {b:?}");
                    assert_eq!(a.role, b.role, "{form:?} pose {i}");
                    let error = (a.t - b.t).abs();
                    worst_error = worst_error.max(error);
                    assert!(
                        error <= locator.numerical_tolerance(),
                        "{form:?} pose {i}: {a:?} vs {b:?}"
                    );
                    if a.touched {
                        contacts += 1;
                        let q = rotate.inverse() * (a.cc_point - a.tip);
                        let expected_z = cutter.profile().z_range();
                        if q.z > expected_z.0 + 0.6 && q.z < expected_z.1 - 0.1 {
                            flank_contacts += 1;
                        }
                        assert!(
                            a.cc_point.distance(b.cc_point) <= 1e-5,
                            "{form:?} pose {i}: {a:?} vs {b:?}"
                        );
                    }
                }
                (Err(a), Err(b)) => assert_eq!(a, b, "{form:?} pose {i}"),
                pair => panic!("{form:?} pose {i} differs: {pair:?}"),
            }
        }
        assert!(contacts > 700, "{form:?}: only {contacts} contacts");
        if !matches!(form, BarrelForm::Lens { .. }) {
            assert!(
                flank_contacts > 400,
                "{form:?}: only {flank_contacts} flank contacts"
            );
        }
        println!(
            "{form:?}: {contacts} hits, {flank_contacts} along the flank, max travel delta {worst_error:.3e} mm"
        );
    }
}

#[test]
#[ignore = "timing replay uses the camcheck blade STL named by CHIPWISE_BLADE_STL"]
fn barrel_locate_blade_timing() {
    let file = std::fs::File::open(std::env::var_os("CHIPWISE_BLADE_STL").unwrap()).unwrap();
    let mesh = chipwise_geom::mesh::io::read_stl(file).unwrap();
    let bvh = Bvh::new(&mesh);
    let cutter = Cutter::new(
        CutterShape::Barrel {
            form: tangent_barrel(),
        },
        8.0,
    )
    .unwrap();
    let locator = Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing()).unwrap();
    let reference =
        Locator::from_profile(&bvh, cutter.profile(), 0.0, &ToleranceBudget::finishing()).unwrap();
    let mut state = 0x8759_5ec7_36c8_4002;
    let queries: Vec<_> = mesh
        .triangles()
        .iter()
        .filter_map(|ids| {
            let [a, b, c] = ids.map(|i| mesh.vertices()[i as usize]);
            let point = (a + b + c) / 3.0;
            let normal = (b - a).cross(c - a).try_normalize()?;
            if !(8.0..65.0).contains(&point.z) || normal.z.abs() > 0.5 || random(&mut state) > 0.12
            {
                return None;
            }
            let span = normal.cross(Vec3::Z).cross(normal).normalize();
            let skew = (random(&mut state) - 0.5) * 0.35;
            let axis = DQuat::from_axis_angle(normal, skew) * span
                + (random(&mut state) - 0.5) * 0.055 * normal;
            LocateQuery::new(point + 3.0 * normal - 3.5 * axis, axis, normal, -2.0, 2.0).ok()
        })
        .collect();
    assert!(queries.len() > 400);
    for query in &queries {
        let a = locator.locate(query).unwrap();
        let b = reference.locate(query).unwrap();
        assert!(a.touched && b.touched);
        assert!((a.t - b.t).abs() <= locator.numerical_tolerance());
    }
    let mut timings = [Vec::new(), Vec::new()];
    let solvers = [locator, reference];
    for round in 0..7 {
        for mode in [round % 2, 1 - round % 2] {
            let start = Instant::now();
            for query in &queries {
                black_box(solvers[mode].locate(black_box(query))).unwrap();
            }
            timings[mode].push(start.elapsed());
        }
    }
    let [fast, reference] = timings.map(|mut times| {
        times.sort_unstable();
        times[times.len() / 2]
    });
    println!(
        "Blade directional locate, {} poses: {fast:?} fast vs {reference:?} reference ({:.2}x)",
        queries.len(),
        reference.as_secs_f64() / fast.as_secs_f64()
    );
}
