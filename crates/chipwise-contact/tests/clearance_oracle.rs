#[path = "../src/clearance/test_support/mod.rs"]
mod clearance_support;

use chipwise_contact::*;
use chipwise_cutter::{Cutter, CutterShape, Profile, ProfilePoint, ProfileSegment, SegmentRole};
use chipwise_geom::{Bvh, Point3, TriMesh, Unit3, Vec3};
use clearance_support::{
    mold::{Seed, mold},
    *,
};
use rayon::prelude::*;
use std::f64::consts::TAU;

struct SampledProfile<'a> {
    profile: &'a Profile,
    z_low: f64,
    z_high: f64,
    radius: f64,
}

impl<'a> SampledProfile<'a> {
    fn new(profile: &'a Profile) -> Self {
        let (z_low, z_high) = profile.z_range();
        Self {
            profile,
            z_low,
            z_high,
            radius: profile.max_radius(),
        }
    }

    fn include(&self, r: f64, z: f64, best: &mut f64) {
        // Reject only points that cannot improve the minimum even against
        // the enclosing cylinder. The reference still visits the full mesh.
        let bound = (r - self.radius).max(self.z_low - z).max(z - self.z_high);
        if bound <= *best + 1e-10 {
            *best = best.min(self.profile.signed_distance(r, z).unwrap());
        }
    }
}

fn non_cutting_profile() -> Profile {
    // Dimensions from the review fixture. Construct the meridian independently
    // of the assembly component iterator and clearance's split and cap logic.
    let meridian = [
        (0.0, 5.0),
        (0.9, 5.0),
        (0.9, 8.0),
        (2.0, 8.0),
        (2.0, 15.0),
        (6.0, 15.0),
        (10.0, 23.0),
        (0.0, 23.0),
    ]
    .map(|(r, z)| ProfilePoint::new(r, z));
    Profile::new(
        meridian
            .windows(2)
            .map(|pair| ProfileSegment::Line {
                start: pair[0],
                end: pair[1],
                role: SegmentRole::NonCutting,
            })
            .collect(),
    )
    .unwrap()
}

fn sample_triangles(mesh: &TriMesh) -> Vec<Point3> {
    let mut samples = mesh.vertices().to_vec();
    for index in 0..mesh.triangles().len() as u32 {
        let [a, b, c] = mesh.triangle(index).unwrap();
        samples.extend([
            a.midpoint(b),
            b.midpoint(c),
            c.midpoint(a),
            (a + b + c) / 3.0,
        ]);
    }
    samples
}

fn brute_force_union(
    models: &[SampledProfile<'_>; 3],
    pose: ToolPose,
    points: &[Point3],
) -> [f64; 3] {
    let axis = pose.axis.get();
    let mut minimum = [f64::INFINITY; 3];
    for &point in points {
        let delta = point - pose.tip;
        let z = axis.dot(delta);
        let r = (delta - axis * z).length();
        for (profile, best) in models.iter().zip(&mut minimum) {
            profile.include(r, z, best);
        }
    }
    minimum
}

#[test]
fn seeded_mold_brute_force_agrees_with_assembly_and_role_certificates() {
    let mesh = mold();
    let fixture = fixture(&mesh);
    let mut part_scene = ClearanceScene::new();
    part_scene.add_part("mold", &mesh, 0.04, 0.2).unwrap();
    let tool = stepped_tool(1.0);
    let cutter = Cutter::new(
        CutterShape::Bull {
            diameter: 3.0,
            corner_radius: 0.5,
        },
        5.0,
    )
    .unwrap();
    let non_cutting = non_cutting_profile();
    let models = [tool.profile(), cutter.profile(), &non_cutting].map(SampledProfile::new);
    let samples = sample_triangles(&mesh);
    let bounds = mesh.bounds();
    let mut seed = Seed(0x1234567);
    let poses: Vec<_> = (0..60)
        .map(|index| {
            let azimuth = TAU * seed.uniform();
            let tilt = (if index < 48 { 1.4 } else { 2.1 }) * seed.uniform();
            let height = if index < 48 {
                -1.0 + 4.0 * seed.uniform()
            } else {
                -4.0 + 7.0 * seed.uniform()
            };
            ToolPose {
                tip: Point3::new(
                    bounds.min.x + bounds.extent().x * seed.uniform(),
                    bounds.min.y + bounds.extent().y * seed.uniform(),
                    bounds.max.z + height,
                ),
                axis: tilted_axis(tilt, azimuth),
            }
        })
        .collect();
    let tol = 0.002;
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    let results: Vec<_> = pool.install(|| {
        poses
            .par_iter()
            .map(|&pose| {
                let brute = brute_force_union(&models, pose, &samples);
                let combined = clearance(&fixture, &tool, pose, tol).unwrap();
                let cutting = gouge(&part_scene, &tool, pose, tol).unwrap();
                let rest = clearance(&part_scene, &tool, pose, tol).unwrap();
                (brute, combined, cutting, rest)
            })
            .collect()
    });
    let mut negative = [0; 3];
    for (index, (brute, combined, cutting, rest)) in results.into_iter().enumerate() {
        let cases = [
            (
                "whole",
                brute[0],
                combined.lower_bound,
                combined.min_margin,
                combined.ok,
                0.0,
            ),
            (
                "cutting",
                brute[1] - 0.2,
                cutting.lower_bound,
                cutting.min_distance,
                !cutting.gouging,
                -tol,
            ),
            (
                "non-cutting",
                brute[2] - 0.04,
                rest.lower_bound,
                rest.min_margin,
                rest.ok,
                0.0,
            ),
        ];
        for (kind, (label, sampled, lower, reported, ok, cutoff)) in cases.into_iter().enumerate() {
            assert!(
                lower <= sampled + 1e-9 && reported <= sampled + tol,
                "pose {index} {label}, brute {sampled}, bounds [{lower}, {reported}], {:?}",
                poses[index]
            );
            if sampled < cutoff {
                assert!(!ok, "pose {index} {label} has penetration at {sampled}");
                negative[kind] += 1;
            }
        }
    }
    assert!(
        negative
            .iter()
            .all(|&count| count > 0 && count < poses.len()),
        "{negative:?}"
    );
}

fn top_at(bvh: &Bvh<'_>, x: f64, y: f64) -> f64 {
    let top = bvh.mesh().bounds().max.z + 1.0;
    bvh.ray_cast(Point3::new(x, y, top), Unit3::NEG_Z, f64::INFINITY)
        .unwrap()
        .point
        .z
}

#[test]
fn facade_pose_sign_and_motion_on_real_and_analytic_scenes() {
    let pocket = pocket();
    let peak = peak();
    let boss = boss();
    let block = box_mesh(Vec3::splat(-10.0), Vec3::splat(10.0));
    let mold = mold();
    let mold_bvh = Bvh::new(&mold);
    let top = top_at(&mold_bvh, 38.0, 27.0);
    let jaw = box_mesh(Vec3::new(2.0, -1.0, 0.0), Vec3::new(3.0, 1.0, 4.0));
    let stock = box_mesh(Vec3::new(-0.2, -0.2, -0.2), Vec3::new(0.2, 0.2, 0.4));
    let machine = box_mesh(Vec3::new(4.0, -1.0, 0.0), Vec3::new(5.0, 1.0, 6.0));
    let mut multi = part(&pocket, 0.13);
    multi
        .add_mesh("stock", ObstacleKind::Stock, &stock, 0.03)
        .unwrap();
    multi
        .add_mesh("jaw", ObstacleKind::Fixture, &jaw, 0.04)
        .unwrap();
    multi
        .add_mesh("machine", ObstacleKind::Machine, &machine, 0.06)
        .unwrap();

    let mold_scene = part(&mold, 0.0);
    let tool = stepped_tool(0.3);
    let options = SweepOptions {
        tolerance: 0.002,
        ..SweepOptions::default()
    };
    let cases = [
        ("pocket", part(&pocket, 0.0), Point3::ZERO),
        ("peak", part(&peak, 0.0), Point3::new(0.13, 0.0, 2.0)),
        ("boss", part(&boss, 0.0), Point3::new(0.2, 0.1, 4.0)),
        ("buried block", part(&block, 0.0), Point3::ZERO),
        ("mold", part(&mold, 0.0), Point3::new(38.0, 27.0, top)),
        ("multi-obstacle", multi, Point3::ZERO),
    ];
    let mut seed = Seed(0x6661_6361_6465_5750);
    for (label, scene, point) in cases {
        let checker = ClearanceChecker::new(&scene, &tool, options).unwrap();
        for near in [true, false] {
            let mut matches_expected = 0;
            for _ in 0..12 {
                let offset = Vec3::new(
                    0.12 * (seed.uniform() - 0.5),
                    0.12 * (seed.uniform() - 0.5),
                    if near {
                        -0.5 - 0.1 * seed.uniform()
                    } else {
                        12.0 + seed.uniform()
                    },
                );
                let pose = ToolPose {
                    tip: point + offset,
                    axis: tilted_axis(0.35 * seed.uniform(), TAU * seed.uniform()),
                };
                let collision = clearance(&scene, &tool, pose, options.tolerance).unwrap();
                let cutting = gouge(&scene, &tool, pose, options.tolerance).unwrap();
                let ok = checker.pose_margin(pose.tip, pose.axis) >= 0.0;
                assert_eq!(ok, collision.ok && !cutting.gouging, "{label} {pose:?}");
                if ok != near {
                    matches_expected += 1;
                }
            }
            assert!(
                matches_expected != 0,
                "{label} near={near} exercised no expected poses"
            );
        }
    }

    let checker = ClearanceChecker::new(&mold_scene, &tool, options).unwrap();
    let start = at(38.0, 27.0, top + 1.0);
    let safe = at(38.45, 27.0, top + 1.0);
    let hit = at(38.0, 27.0, top - 0.35);
    for (end, clear) in [(safe, true), (hit, false)] {
        let curve = LinearMove::new(start, end, &tool).unwrap();
        assert_eq!(checker.move_margin(&curve) >= 0.0, clear);
        assert_eq!(
            checker
                .path_clear(
                    &[(start.tip, start.axis), (end.tip, end.axis)],
                    &[curve.displacement_bound(0.0, 1.0)],
                )
                .is_ok(),
            clear
        );
    }
}

#[test]
fn joined_component_interfaces_do_not_shallow_penetration() {
    let tool = stepped_tool(1.0);
    let non_cutting = non_cutting_profile();
    // The box straddles each interface near the axis, where capping the
    // individual components would create spurious internal boundaries.
    for z in [5.0, 8.0, 15.0] {
        let mesh = box_mesh(
            Vec3::new(-0.01, -0.01, z - 0.01),
            Vec3::new(0.01, 0.01, z + 0.01),
        );
        let pose = at(0.0, 0.0, 0.0);
        let expected = |profile: &Profile| {
            sample_triangles(&mesh)
                .into_iter()
                .map(|point| {
                    profile
                        .signed_distance(point.x.hypot(point.y), point.z)
                        .unwrap()
                })
                .fold(f64::INFINITY, f64::min)
        };
        let fixture = fixture(&mesh);
        let whole = clearance(&fixture, &tool, pose, TOL).unwrap();
        assert!(whole.lower_bound <= expected(tool.profile()));
        assert!(
            whole.min_margin <= expected(tool.profile()) + TOL && !whole.ok,
            "{whole:?}"
        );
        if z != 5.0 {
            let part = part(&mesh, 0.0);
            let rest = clearance(&part, &tool, pose, TOL).unwrap();
            assert!(rest.lower_bound <= expected(&non_cutting));
            assert!(
                rest.min_margin <= expected(&non_cutting) + TOL && !rest.ok,
                "{rest:?}"
            );
        }
    }
}
