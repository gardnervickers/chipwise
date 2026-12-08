#[path = "../src/clearance/test_support/mod.rs"]
mod clearance_support;

use chipwise_contact::*;
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{Bvh, Point3, TriMesh, Unit3, Vec3};
use clearance_support::{mold::Seed, *};
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, TAU};

const TOLERANCE: f64 = 0.003;
const OPTIONS: SweepOptions = SweepOptions {
    tolerance: TOLERANCE,
    required_margin: 0.024,
    max_evaluations: 256,
};

type Obstacle<'a> = (&'a str, ObstacleKind, &'a TriMesh, f64, f64);

fn scenes<'a>(obstacles: &[Obstacle<'a>]) -> [ClearanceScene<'a>; 2] {
    let mut current = ClearanceScene::new();
    let mut legacy = ClearanceScene::new();
    for &(name, kind, mesh, required, allowance) in obstacles {
        current
            .add_source(name, kind, MeshSource::new(mesh), required, allowance)
            .unwrap();
        legacy
            .add_source(
                name,
                kind,
                LegacyMesh(MeshSource::new(mesh)),
                required,
                allowance,
            )
            .unwrap();
    }
    [current, legacy]
}

fn close(a: f64, b: f64, tolerance: f64, context: &str) {
    assert!(
        a == b || (a - b).abs() <= tolerance,
        "{context}: {a:.8} differs from {b:.8} by more than {tolerance}"
    );
}

fn bound(lower: f64, legacy: f64, sampled: f64, tolerance: f64, context: &str) {
    close(lower, legacy, tolerance, context);
    assert!(
        lower <= sampled + tolerance,
        "{context}: bound {lower} exceeds witness {sampled}"
    );
}

fn compare_contact(a: Option<&Contact>, b: Option<&Contact>, tolerance: f64, context: &str) {
    match (a, b) {
        (Some(a), Some(b)) => {
            assert_eq!(a.buried, b.buried, "{context}");
            close(a.distance, b.distance, tolerance, context);
            close(a.margin, b.margin, tolerance, context);
        }
        (None, None) => {}
        _ => panic!("{context}: witness presence differs"),
    }
}

fn compare_clearance(a: &ClearanceReport, b: &ClearanceReport, tolerance: f64, context: &str) {
    assert_eq!((a.ok, a.complete), (b.ok, b.complete), "{context}");
    close(a.min_margin, b.min_margin, tolerance, context);
    bound(
        a.lower_bound,
        b.lower_bound,
        b.min_margin,
        tolerance,
        context,
    );
    compare_contact(a.worst.as_ref(), b.worst.as_ref(), tolerance, context);
    assert_eq!(a.per_obstacle.len(), b.per_obstacle.len(), "{context}");
    for (a, b) in a.per_obstacle.iter().zip(&b.per_obstacle) {
        assert_eq!(a.obstacle_name, b.obstacle_name, "{context}");
        close(a.min_margin, b.min_margin, tolerance, context);
        bound(
            a.lower_bound,
            b.lower_bound,
            b.min_margin,
            tolerance,
            context,
        );
        compare_contact(a.worst.as_ref(), b.worst.as_ref(), tolerance, context);
    }
}

fn compare_gouge(a: &GougeReport, b: &GougeReport, tolerance: f64, context: &str) {
    assert_eq!((a.gouging, a.buried), (b.gouging, b.buried), "{context}");
    close(a.min_distance, b.min_distance, tolerance, context);
    close(a.depth, b.depth, tolerance, context);
    bound(
        a.lower_bound,
        b.lower_bound,
        b.min_distance,
        tolerance,
        context,
    );
    assert_eq!(
        a.witness_part_point.is_some(),
        b.witness_part_point.is_some(),
        "{context}"
    );
    assert_eq!(
        a.witness_tool_point.is_some(),
        b.witness_tool_point.is_some(),
        "{context}"
    );
}

fn mold_surface(mesh: &TriMesh) -> Point3 {
    Bvh::new(mesh)
        .ray_cast(Point3::new(38.0, 27.0, 36.0), Unit3::NEG_Z, 36.0)
        .unwrap()
        .point
}

fn signed_uniform(seed: &mut Seed) -> f64 {
    2.0 * seed.uniform() - 1.0
}

fn sampled_axis(seed: &mut Seed, index: usize) -> Unit3 {
    match index % 16 {
        0 => Unit3::Z,
        1 => Unit3::X,
        2 => Unit3::Y,
        3 => tilted_axis(1e-9, FRAC_PI_4),
        4 => tilted_axis(FRAC_PI_4, FRAC_PI_4),
        _ => tilted_axis(FRAC_PI_2 * seed.uniform(), TAU * seed.uniform()),
    }
}

/// A spread of the seeded poses over each obstacle, for the suite: both tools
/// on the mold and every sampled axis family.
#[test]
fn seeded_pose_queries_agree_with_the_aabb_reference() {
    check_pose_queries(5);
}

#[test]
#[ignore = "release oracle: 512 seeded poses, 128 of them on the whole mold"]
fn pose_queries_agree_with_the_aabb_reference() {
    check_pose_queries(1);
}

/// Query seeded poses on the mold, a boss, a peak and a box with a wall and a
/// jaw, taking every `stride`-th pose of each obstacle's 128, and compare
/// gouge, clearance, accessibility and the checker with the pre-pruning
/// reference.
fn check_pose_queries(stride: usize) {
    let mold = mold::mold();
    let boss = tessellated_boss(96, 8);
    let peak = peak();
    let block = box_mesh(Point3::new(-5.0, -5.0, -2.0), Point3::new(4.0, 5.0, 0.0));
    let tall_wall = box_mesh(Point3::new(3.0, -5.0, 0.0), Point3::new(4.0, 5.0, 12.0));
    let jaw = box_mesh(Point3::new(-3.4, -2.0, -1.0), Point3::new(-2.4, 2.0, 6.0));
    let short = stepped_tool(0.18);
    let long = long_tool();
    let mut seed = Seed(0xf2ad_be5f_eb87_3331);
    for (name, mesh, center, extent) in [
        ("mold", &mold, mold_surface(&mold), Vec3::new(3.0, 3.0, 2.0)),
        ("boss", &boss, Point3::new(0.8, 0.0, 3.7), Vec3::splat(1.4)),
        (
            "peak",
            &peak,
            Point3::new(0.13, 0.0, 1.6),
            Vec3::new(1.1, 0.9, 0.9),
        ),
        (
            "box",
            &block,
            Point3::new(0.0, 0.0, 0.7),
            Vec3::new(4.0, 2.0, 1.5),
        ),
    ] {
        let mut obstacles = vec![(name, ObstacleKind::Part, mesh, 0.037, 0.012)];
        if name == "box" {
            obstacles.extend([
                ("tall wall", ObstacleKind::Part, &tall_wall, 0.037, 0.0),
                ("vise jaw", ObstacleKind::Fixture, &jaw, 0.075, 0.0),
            ]);
        }
        let [current, legacy] = scenes(&obstacles);
        for i in (0..128).step_by(stride) {
            let tool = if name == "mold" && i % 8 < 2 {
                &long
            } else {
                &short
            };
            let context = format!("{name} pose {i}");
            let tip = center
                + extent * Vec3::from_array(std::array::from_fn(|_| signed_uniform(&mut seed)));
            let axis = sampled_axis(&mut seed, i);
            let pose = ToolPose { tip, axis };
            compare_gouge(
                &gouge(&current, tool, pose, TOLERANCE).unwrap(),
                &gouge(&legacy, tool, pose, TOLERANCE).unwrap(),
                TOLERANCE,
                &context,
            );
            for stop_at_first_violation in [false, true] {
                let opts = ClearanceOptions {
                    stop_at_first_violation,
                    ..ClearanceOptions::default()
                };
                compare_clearance(
                    &clearance_with_options(&current, tool, pose, TOLERANCE, opts).unwrap(),
                    &clearance_with_options(&legacy, tool, pose, TOLERANCE, opts).unwrap(),
                    TOLERANCE,
                    &context,
                );
            }
            let offset = Vec3::Z * 0.039;
            let options = AccessibilityOptions {
                tolerance: TOLERANCE,
                offset,
            };
            let check_access =
                |scene| accessibility(scene, tool, tip - offset, &[axis], options).unwrap();
            let a = &check_access(&current)[0];
            let b = &check_access(&legacy)[0];
            assert_eq!(a.ok, b.ok, "{context}");
            close(a.min_margin, b.min_margin, TOLERANCE, &context);
            compare_contact(a.blocker.as_ref(), b.blocker.as_ref(), TOLERANCE, &context);

            let a = ClearanceChecker::new(&current, tool, OPTIONS).unwrap();
            let b = ClearanceChecker::new(&legacy, tool, OPTIONS).unwrap();
            close(
                a.pose_margin(tip, axis),
                b.pose_margin(tip, axis),
                TOLERANCE,
                &context,
            );
            let a = a.pose_report(tip, axis).unwrap();
            let b = b.pose_report(tip, axis).unwrap();
            compare_clearance(&a.clearance, &b.clearance, TOLERANCE, &context);
            compare_gouge(&a.gouge, &b.gouge, TOLERANCE, &context);
        }
    }
}

fn move_poses(seed: &mut Seed, center: Point3, index: usize) -> [ToolPose; 3] {
    let across = tilted_axis(FRAC_PI_2, TAU * seed.uniform()).get();
    let short = index % 4 < 2;
    let half_length = if short {
        0.5
    } else {
        5.5 + 4.5 * seed.uniform()
    };
    let height = match index {
        // Retain contacts, near passes, and finite-budget searches, then put
        // the remaining dense samples on fully retracted linking moves.
        0 | 1 => -0.13,
        2 | 3 => 6.5,
        4..16 => 1.6 * seed.uniform(),
        _ => 7.5 + 6.0 * seed.uniform(),
    };
    let azimuth = TAU * seed.uniform();
    let short_axis = sampled_axis(seed, index);
    std::array::from_fn(|i| {
        let fraction = i as f64 * 0.5;
        let lateral = across * (fraction * 2.0 - 1.0) * half_length;
        let jog = Vec3::new(
            0.18 * signed_uniform(seed),
            0.18 * signed_uniform(seed),
            0.0,
        );
        let axis = if short {
            short_axis
        } else {
            tilted_axis(1.1 + 0.4 * seed.uniform(), azimuth + TAU * 0.5 * fraction)
        };
        ToolPose {
            tip: center + lateral + jog + Vec3::Z * height,
            axis,
        }
    })
}

fn check_sweep<R: std::fmt::Debug>(
    a: &SweptReport<R>,
    b: &SweptReport<R>,
    dense: f64,
    options: SweepOptions,
    witness_margin: impl Fn(&R) -> f64,
    context: &str,
) {
    assert_eq!(
        std::mem::discriminant(&a.status),
        std::mem::discriminant(&b.status),
        "{context}: {a:?} vs {b:?}"
    );
    assert!(
        a.evaluations <= b.evaluations,
        "{context}: {} vs {} evaluations",
        a.evaluations,
        b.evaluations
    );
    bound(
        a.lower_bound,
        b.lower_bound,
        dense,
        options.tolerance,
        context,
    );
    close(a.min_sampled, b.min_sampled, options.tolerance, context);
    for report in [a, b] {
        match &report.status {
            SweepStatus::Clear => assert!(
                dense >= options.required_margin - options.tolerance,
                "{context}: dense {dense} vs {report:?}"
            ),
            SweepStatus::Violation { s, report } => {
                assert!((0.0..=1.0).contains(s), "{context}");
                assert!(
                    witness_margin(report) < options.required_margin,
                    "{context}: false violation at s={s}"
                );
            }
            SweepStatus::Unknown { .. } => {}
        }
    }
}

/// A spread of the seeded sweeps over each obstacle, for the suite: both
/// tools, straight and bent moves, and the single-evaluation limit.
#[test]
fn seeded_sweeps_agree_with_the_aabb_reference_and_dense_samples() {
    check_seeded_sweeps([2, 6, 7, 24]);
}

#[test]
#[ignore = "release oracle: 208 seeded sweeps, four of them over the whole mold"]
fn sweep_queries_agree_with_the_aabb_reference_and_dense_samples() {
    check_seeded_sweeps([1, 1, 1, 1]);
}

/// Sweep seeded moves over the mold, a boss, a peak and a box, taking every
/// `strides`-th move of each obstacle's sequence, and compare every swept
/// query with the pre-pruning reference and with 2,001 dense samples along
/// the move.
fn check_seeded_sweeps(strides: [usize; 4]) {
    let mold = mold::mold();
    let boss = tessellated_boss(64, 4);
    let peak = peak();
    let block = box_mesh(Point3::new(-2.0, -2.0, -0.5), Point3::new(2.0, 2.0, 0.0));
    let jaw = box_mesh(Point3::new(1.0, 0.7, 0.0), Point3::new(2.0, 1.7, 4.0));
    let stepped = stepped_tool(0.12);
    let flat = assembly(
        Cutter::new(CutterShape::Flat { diameter: 0.35 }, 0.5).unwrap(),
        1.5,
        0.35,
    );
    let mut seed = Seed(0xce69_df37_0d99_3e39);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    for ((name, mesh, center, count), stride) in [
        ("mold", &mold, mold_surface(&mold), 4),
        ("boss", &boss, Point3::Z * 4.0, 12),
        ("peak", &peak, Point3::new(0.13, 0.0, 2.0), 96),
        ("box", &block, Point3::ZERO, 96),
    ]
    .into_iter()
    .zip(strides)
    {
        let mut obstacles = vec![(name, ObstacleKind::Part, mesh, 0.037, 0.008)];
        let fixture = if name == "box" { &jaw } else { mesh };
        obstacles.push(("fixture", ObstacleKind::Fixture, fixture, 0.037, 0.0));
        let [current, legacy] = scenes(&obstacles);
        for i in (0..count).step_by(stride) {
            let tool = if i < 16 { &stepped } else { &flat };
            let options = SweepOptions {
                max_evaluations: if i % 16 == 6 {
                    1
                } else {
                    OPTIONS.max_evaluations
                },
                ..OPTIONS
            };
            let poses = move_poses(&mut seed, center, i);
            let linear = LinearMove::new(poses[0], poses[2], tool).unwrap();
            let polyline = PolylineMove::new(&poses, tool).unwrap();
            let curve: &dyn PoseCurve = if i.is_multiple_of(2) {
                &linear
            } else {
                &polyline
            };
            let context = format!("{name} sweep {i}");
            let samples: Vec<_> = (0..=2000)
                .map(|step| curve.pose(f64::from(step) / 2000.0))
                .collect();
            let (dense_clearance, dense_gouge) = pool.install(|| {
                let dense_clearance = clearance_batch(&current, tool, &samples, options.tolerance)
                    .into_iter()
                    .map(|result| result.unwrap().min_margin)
                    .fold(f64::INFINITY, f64::min);
                let dense_gouge = gouge_batch(&current, tool, &samples, options.tolerance)
                    .into_iter()
                    .map(|result| result.unwrap().min_distance + options.tolerance)
                    .fold(f64::INFINITY, f64::min);
                (dense_clearance, dense_gouge)
            });
            check_sweep(
                &swept_clearance(&current, tool, curve, options).unwrap(),
                &swept_clearance(&legacy, tool, curve, options).unwrap(),
                dense_clearance,
                options,
                |report| report.min_margin,
                &context,
            );
            check_sweep(
                &swept_gouge(&current, tool, curve, options).unwrap(),
                &swept_gouge(&legacy, tool, curve, options).unwrap(),
                dense_gouge,
                options,
                |report| report.min_distance + options.tolerance,
                &context,
            );
        }
    }
}

#[test]
fn tilted_near_misses_and_hits_preserve_the_contact() {
    let peak = peak();
    let [current, legacy] = scenes(&[
        ("peak", ObstacleKind::Part, &peak, 0.0, 0.0),
        ("fixture", ObstacleKind::Fixture, &peak, 0.0, 0.0),
    ]);
    let cutter = Cutter::new(CutterShape::Ball { diameter: 1.0 }, 1.0).unwrap();
    let tool = assembly(cutter, 1.5, 1.0);
    let peak_point = Point3::new(0.13, 0.0, 2.0);
    let radius = 0.5;
    for degrees in [30.0_f64, 60.0, 89.0] {
        let axis = tilted_axis(degrees.to_radians(), FRAC_PI_4);
        for gap in [-0.01, -0.002, 0.002, 0.01] {
            let ball_center = peak_point + Vec3::Z * (radius + gap);
            let pose = ToolPose {
                tip: ball_center - axis.get() * radius,
                axis,
            };
            let context = format!("{degrees}° at {gap} mm");
            let clear = |scene| clearance(scene, &tool, pose, TOL).unwrap();
            let cut = |scene| gouge(scene, &tool, pose, TOL).unwrap();
            let a = clear(&current);
            compare_clearance(&a, &clear(&legacy), TOL, &context);
            assert_eq!(a.ok, gap > 0.0, "{context}: {a:?}");
            close(a.min_margin, gap, TOL, &context);

            let a = cut(&current);
            let b = cut(&legacy);
            compare_gouge(&a, &b, TOL, &context);
            assert_eq!(a.gouging, gap < 0.0, "{context}: {a:?}");
            close(a.min_distance, gap, TOL, &context);
            // The apex is the unique closest point on the mesh to the ball.
            for hit in [a, b] {
                close(
                    hit.witness_part_point.unwrap().distance(peak_point),
                    0.0,
                    TOL,
                    &context,
                );
                close(
                    hit.witness_tool_point
                        .unwrap()
                        .distance(ball_center - Vec3::Z * radius),
                    0.0,
                    TOL,
                    &context,
                );
            }
        }
    }
}

#[test]
fn tilted_ball_and_bull_graze_the_upright_mold_and_plane() {
    let mold = mold::mold();
    let plane = floor();
    let mold_top = mold_surface(&mold);
    assert!((mold_top.z - mold.bounds().max.z).abs() <= 1e-10);
    let axis = tilted_axis(30_f64.to_radians(), FRAC_PI_4);
    let radial = (axis.get() * axis.get().z - Vec3::Z).normalize();
    let radius = 3.0;
    for (name, mesh, surface) in [("mold", &mold, mold_top), ("plane", &plane, Point3::ZERO)] {
        let [current, legacy] = scenes(&[
            ("part", ObstacleKind::Part, mesh, 0.0, 0.0),
            ("fixture", ObstacleKind::Fixture, mesh, 0.0, 0.0),
        ]);
        for (shape, corner) in [
            (
                CutterShape::Ball {
                    diameter: 2.0 * radius,
                },
                radius,
            ),
            (
                CutterShape::Bull {
                    diameter: 2.0 * radius,
                    corner_radius: 0.8,
                },
                0.8,
            ),
        ] {
            let tool = assembly(Cutter::new(shape.clone(), 40.0).unwrap(), 42.0, 6.0);
            // The downward support lies one corner radius below the center
            // of the nose arc in the lowest meridian.
            let support = axis.get() * corner + radial * (radius - corner) - Vec3::Z * corner;
            for gap in [-0.01, -0.002, 0.0, 0.002, 0.01] {
                let pose = ToolPose {
                    tip: surface - support + Vec3::Z * gap,
                    axis,
                };
                let context = format!("{name} {shape:?} at {gap} mm");
                let collision = |scene| clearance(scene, &tool, pose, TOL).unwrap();
                let cutting = |scene| gouge(scene, &tool, pose, TOL).unwrap();
                let a = collision(&current);
                compare_clearance(&a, &collision(&legacy), TOL, &context);
                assert_eq!(a.ok, gap > 0.0, "{context}: {a:?}");
                close(a.min_margin, gap, TOL, &context);
                assert!(a.lower_bound <= gap + 1e-10, "{context}: {a:?}");
                let g = cutting(&current);
                compare_gouge(&g, &cutting(&legacy), TOL, &context);
                assert_eq!(g.gouging, gap < -TOL, "{context}: {g:?}");
                close(g.min_distance, gap, TOL, &context);
                assert!(g.lower_bound <= gap + 1e-10, "{context}: {g:?}");
            }
        }
    }
}
