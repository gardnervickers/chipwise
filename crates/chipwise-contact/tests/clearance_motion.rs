#[path = "../src/clearance/test_support/mod.rs"]
mod clearance_support;

use chipwise_contact::*;
use chipwise_cutter::{Assembly, Cutter, CutterShape};
use chipwise_geom::{Bvh, Point3, Unit3, Vec3};
use clearance_support::{
    mold::{Seed, mold},
    *,
};
use std::{
    f64::consts::{FRAC_PI_2, PI},
    time::Instant,
};

fn tool() -> Assembly {
    assembly(
        Cutter::new(CutterShape::Flat { diameter: 0.35 }, 0.5).unwrap(),
        1.5,
        0.35,
    )
}

fn options() -> SweepOptions {
    SweepOptions {
        tolerance: 0.003,
        required_margin: 0.0,
        max_evaluations: 512,
    }
}

#[test]
fn sampled_stock_violation_obeys_cutting_roles() {
    let tool = assembly(
        Cutter::new(CutterShape::Flat { diameter: 1.0 }, 2.0).unwrap(),
        3.0,
        1.0,
    );
    let pose = at(0.0, 0.0, 0.0);
    let path = LinearMove::new(pose, pose, &tool).unwrap();
    // The cutter overlaps stock even though the full assembly's axial
    // midpoint lies above it.
    let stock = box_mesh(Point3::new(-0.1, -0.1, 0.9), Point3::new(0.1, 0.1, 1.1));
    let air_scene = fixture(&stock);
    let checker = ClearanceChecker::new(&air_scene, &tool, options()).unwrap();
    let source = MeshSource::new(&stock);
    assert!(checker.sampled_stock_violation(pose, false, 0.0, |point| source.contains(point)));
    assert!(!checker.sampled_stock_violation(pose, true, 0.0, |point| source.contains(point)));
    assert!(matches!(
        swept_clearance(&air_scene, &tool, &path, options())
            .unwrap()
            .status,
        SweepStatus::Violation { .. }
    ));
    let mut cutting_scene = ClearanceScene::new();
    cutting_scene
        .add_mesh("cuttable stock", ObstacleKind::Stock, &stock, 0.0)
        .unwrap();
    assert!(matches!(
        swept_clearance(&cutting_scene, &tool, &path, options())
            .unwrap()
            .status,
        SweepStatus::Clear
    ));
}

#[test]
fn endpoints_clear_but_interior_hits_peak() {
    let peak = peak();
    assert!(peak.is_closed());
    let fixture = fixture(&peak);
    let workpiece = part(&peak, 0.0);
    let tool = tool();
    let start = at(-1.2, 0.0, 1.96);
    let end = at(1.46, 0.0, 1.96);
    for pose in [start, end] {
        assert!(clearance(&fixture, &tool, pose, TOL).unwrap().ok);
        assert!(!gouge(&workpiece, &tool, pose, TOL).unwrap().gouging);
    }
    let path = LinearMove::new(start, end, &tool).unwrap();
    let result = swept_clearance(&fixture, &tool, &path, options()).unwrap();
    assert!(
        matches!(&result.status, SweepStatus::Violation { s, report }
        if (*s - 0.5).abs() < 0.08 && report.min_margin < 0.0),
        "{result:?}"
    );
    assert!(result.evaluations > 2);
    let cutting = swept_gouge(&workpiece, &tool, &path, options()).unwrap();
    assert!(matches!(&cutting.status, SweepStatus::Violation { report, .. } if report.gouging));
    assert_eq!(
        cutting,
        serde_json::from_slice::<SweptGouge>(&serde_json::to_vec(&cutting).unwrap()).unwrap(),
    );
    assert_eq!(
        result,
        serde_json::from_slice::<SweptClearance>(&serde_json::to_vec(&result).unwrap()).unwrap()
    );

    let facade = ClearanceChecker::new(&fixture, &tool, options()).unwrap();
    assert_eq!(facade.swept_clearance(&path, options()).unwrap(), result);
    let cutting_facade = ClearanceChecker::new(&workpiece, &tool, options()).unwrap();
    assert_eq!(
        cutting_facade.swept_gouge(&path, options()).unwrap(),
        cutting
    );
    assert!(facade.move_margin(&path) < 0.0);
    assert_eq!(
        facade.path_clear(
            &[(start.tip, start.axis), (end.tip, end.axis)],
            &[path.displacement_bound(0.0, 1.0)]
        ),
        Err(0),
    );
    let safe = LinearMove::new(at(-1.0, 0.0, 2.5), at(1.0, 0.0, 2.5), &tool).unwrap();
    assert!(facade.move_margin(&safe) >= 0.0);
    let poses = [safe.pose(0.0), safe.pose(0.5), safe.pose(1.0)].map(|p| (p.tip, p.axis));
    assert_eq!(
        facade.path_clear(
            &poses,
            &[
                safe.displacement_bound(0.0, 0.5),
                safe.displacement_bound(0.5, 1.0)
            ]
        ),
        Ok(()),
    );
}

#[test]
fn move_limits_return_unknown_and_allow_a_certified_near_miss() {
    let peak = peak();
    let fixture = fixture(&peak);
    let tool = tool();
    let path = LinearMove::new(at(-1.2, 0.0, 1.96), at(1.46, 0.0, 1.96), &tool).unwrap();
    for max_evaluations in [0, 1, 2] {
        let limited = SweepOptions {
            max_evaluations,
            ..options()
        };
        let result = swept_clearance(&fixture, &tool, &path, limited).unwrap();
        assert_eq!(result.evaluations, max_evaluations);
        assert!(matches!(
            result.status,
            SweepStatus::Unknown {
                s_range: [0.0, 1.0]
            }
        ));
    }
    let stalled = SweepOptions {
        tolerance: 6.0,
        ..options()
    };
    // Coarse endpoint sampling alone cannot resolve the peak crossing.
    // The retry requires a curve that exposes a fixed line.
    let polyline = PolylineMove::new(&[path.pose(0.0), path.pose(1.0)], &tool).unwrap();
    let result = swept_clearance(&fixture, &tool, &polyline, stalled).unwrap();
    assert_eq!(result.evaluations, 2);
    assert!(
        matches!(
            result.status,
            SweepStatus::Unknown {
                s_range: [0.0, 1.0]
            }
        ),
        "{result:?}"
    );

    // A fixed straight move can refine the same crossing within its budget.
    // At the midpoint its tip is at Z1.96 and the peak is at Z2.0.
    let result = swept_clearance(&fixture, &tool, &path, stalled).unwrap();
    assert!(
        matches!(
            &result.status,
            SweepStatus::Violation { s: 0.5, report }
            if (report.min_margin - (1.96 - 2.0)).abs() < 1e-9
        ),
        "{result:?}"
    );
    assert!(result.evaluations <= stalled.max_evaluations);

    let slab = floor();
    let fixture = clearance_support::fixture(&slab);
    let close = LinearMove::new(at(0.0, 0.0, 0.002), at(0.003, 0.0, 0.002), &tool).unwrap();
    // The flat cutter stays 0.002 mm above the entire slab.
    let result = swept_clearance(&fixture, &tool, &close, options()).unwrap();
    assert!(matches!(result.status, SweepStatus::Clear), "{result:?}");
    assert!(
        result.lower_bound >= options().required_margin,
        "{result:?}"
    );
    let extra = SweepOptions {
        required_margin: 0.003,
        ..options()
    };
    assert!(matches!(
        swept_clearance(&fixture, &tool, &close, extra)
            .unwrap()
            .status,
        SweepStatus::Violation { s: 0.0, .. }
    ));
}

#[test]
fn open_mesh_winding_transition_is_not_certified_clear() {
    let tube = open_tube();
    let fixture = fixture(&tube);
    let tool = assembly(
        Cutter::new(CutterShape::Flat { diameter: 0.01 }, 0.025).unwrap(),
        0.05,
        0.01,
    );
    let start = at(0.0, 0.0, -3.0);
    let end = at(0.0, 0.0, 3.0);
    let curve = LinearMove::new(start, end, &tool).unwrap();
    for pose in [start, end] {
        assert!(clearance(&fixture, &tool, pose, TOL).unwrap().min_margin > 1.0);
    }
    let limited = SweepOptions {
        max_evaluations: 2,
        ..options()
    };
    let result = swept_clearance(&fixture, &tool, &curve, limited).unwrap();
    assert!(matches!(result.status, SweepStatus::Unknown { .. }));
    assert!(result.lower_bound <= -1.0);
    let result = swept_clearance(&fixture, &tool, &curve, options()).unwrap();
    assert!(
        matches!(result.status, SweepStatus::Violation { report, .. }
        if report.worst.as_ref().is_some_and(|hit| hit.buried))
    );

    let seamed = seamed_box();
    let seamed = clearance_support::fixture(&seamed);
    let near_seam = LinearMove::new(at(-0.02, -0.02, 0.05), at(0.02, 0.02, 0.05), &tool).unwrap();
    assert!(matches!(
        swept_clearance(&seamed, &tool, &near_seam, options())
            .unwrap()
            .status,
        SweepStatus::Clear
    ));
}

#[test]
fn linear_antipodes_and_polyline_bounds_cover_rotation_and_reversal() {
    let tool = tool();
    let a = at(0.0, 0.0, 1.0);
    let b = ToolPose {
        tip: a.tip,
        axis: Unit3::NEG_Z,
    };
    let linear = LinearMove::new(a, b, &tool).unwrap();
    assert_eq!(linear.pose(0.0), a);
    assert_eq!(linear.pose(1.0), b);
    assert!((linear.pose(0.5).axis.angle_to(&Unit3::Z) - FRAC_PI_2).abs() < 1e-12);
    assert!(linear.displacement_bound(0.0, 1.0) >= 1.5 * PI);

    let via = ToolPose {
        tip: a.tip + Vec3::X * 5.0,
        axis: b.axis,
    };
    let path = PolylineMove::new(&[a, via, a], &tool).unwrap();
    assert_eq!(path.pose(0.5), via);
    assert_eq!(path.pose(1.0), a);
    assert!(path.displacement_bound(0.0, 1.0) >= 10.0 + 3.0 * PI);
    assert!(path.displacement_bound(0.25, 0.75) >= 5.0 + 1.5 * PI);
    assert!(PolylineMove::new(&[], &tool).is_err());
    let one = PolylineMove::new(&[a], &tool).unwrap();
    assert_eq!(one.pose(0.63), a);
    assert_eq!(one.displacement_bound(0.0, 1.0), 0.0);

    let cutter_only = LinearMove::for_gouge(a, b, tool.cutter()).unwrap();
    let empty = ClearanceScene::new();
    assert!(swept_clearance(&empty, &tool, &cutter_only, options()).is_err());
}

fn axis(seed: &mut Seed) -> Unit3 {
    let z = 2.0 * seed.uniform() - 1.0;
    let azimuth = 2.0 * PI * seed.uniform();
    let r = (1.0 - z * z).sqrt();
    Unit3::new(Vec3::new(r * azimuth.cos(), r * azimuth.sin(), z)).unwrap()
}

fn mold_poses(seed: &mut Seed, gap: f64) -> [ToolPose; 3] {
    let x = 14.0 + 34.0 * seed.uniform();
    let y = 18.0 + 18.0 * seed.uniform();
    let midpoint = Point3::new(x, y, 35.0 + gap);
    [-1.0, 0.0, 1.0].map(|offset| ToolPose {
        tip: midpoint + Vec3::new(1.3 * offset, seed.uniform() * 1.4, seed.uniform() * 0.5),
        axis: axis(seed),
    })
}

#[test]
fn status_sweep_matches_the_full_sweep() {
    let mold = mold();
    let peak = peak();
    let mut seed = Seed(0x5354_4154_5553_3031);
    let mut kinds = [0; 3];
    for (mesh, is_mold) in [(&mold, true), (&peak, false)] {
        let tool = stepped_tool(if is_mold { 0.12 } else { 0.18 });
        let center = if is_mold {
            let bvh = Bvh::new(mesh);
            bvh.ray_cast(Point3::new(38.0, 27.0, 36.0), Unit3::NEG_Z, 36.0)
                .unwrap()
                .point
        } else {
            Point3::new(0.13, 0.0, 2.0)
        };
        let mut fixture = ClearanceScene::new();
        fixture
            .add_mesh("fixed obstacle", ObstacleKind::Fixture, mesh, 0.037)
            .unwrap();
        for i in 0..16 {
            let poses = dense_move_poses(center, i, &mut seed);
            let linear = LinearMove::new(poses[0], poses[2], &tool).unwrap();
            let polyline = PolylineMove::new(&poses, &tool).unwrap();
            let curve: &dyn PoseCurve = if i.is_multiple_of(2) {
                &linear
            } else {
                &polyline
            };
            for required_margin in [0.0, 0.024, 0.3] {
                let limits = SweepOptions {
                    required_margin,
                    ..options()
                };
                let full = swept_clearance(&fixture, &tool, curve, limits).unwrap();
                let status = swept_clearance_status(&fixture, &tool, curve, limits).unwrap();
                let context = (is_mold, i, required_margin);
                match (&full.status, &status.status) {
                    (SweepStatus::Violation { s, .. }, SweepStatus::Violation { s: t, .. }) => {
                        assert_eq!(s, t, "{context:?}");
                        kinds[0] += 1;
                    }
                    (SweepStatus::Violation { .. }, _) | (_, SweepStatus::Violation { .. }) => {
                        panic!("{context:?}: {full:?} {status:?}")
                    }
                    (SweepStatus::Clear, _) => {
                        assert_eq!(full, status, "{context:?}");
                        kinds[1] += 1;
                    }
                    _ => {
                        assert_eq!(full, status, "{context:?}");
                        kinds[2] += 1;
                    }
                }
            }
        }
    }
    assert!(kinds[0] > 0 && kinds[1] > 0, "{kinds:?}");
}

#[test]
fn swept_certificate_agrees_with_2000_intervals_of_dense_sampling() {
    const MOVES_PER_FIXTURE: usize = 24;
    let mold = mold();
    let peak = peak();
    let mut seed = Seed(0x4348_4950_5750_3132);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    for (mesh, is_mold) in [(&mold, true), (&peak, false)] {
        let tool = stepped_tool(if is_mold { 0.12 } else { 0.18 });
        let center = if is_mold {
            let bvh = Bvh::new(mesh);
            bvh.ray_cast(Point3::new(38.0, 27.0, 36.0), Unit3::NEG_Z, 36.0)
                .unwrap()
                .point
        } else {
            Point3::new(0.13, 0.0, 2.0)
        };
        let mut fixture = ClearanceScene::new();
        fixture
            .add_mesh("fixed obstacle", ObstacleKind::Fixture, mesh, 0.037)
            .unwrap();
        let parts = [part(mesh, 0.0), part(mesh, 0.2)];
        let mut counts = [[0; 3]; 3];
        let mut wide_axis_move = false;

        for i in 0..MOVES_PER_FIXTURE {
            let poses = dense_move_poses(center, i, &mut seed);
            let wide = |a: ToolPose, b: ToolPose| a.axis.angle_to(&b.axis) > 2.0 * PI / 3.0;
            wide_axis_move |= if i.is_multiple_of(2) {
                wide(poses[0], poses[2])
            } else {
                poses.windows(2).any(|pair| wide(pair[0], pair[1]))
            };
            let linear = LinearMove::new(poses[0], poses[2], &tool).unwrap();
            let polyline = PolylineMove::new(&poses, &tool).unwrap();
            let curve: &dyn PoseCurve = if i.is_multiple_of(2) {
                &linear
            } else {
                &polyline
            };
            let limits = SweepOptions {
                required_margin: 0.024,
                max_evaluations: if i == 2 { 1 } else { 512 },
                ..options()
            };
            let dense: Vec<_> = (0..=2000)
                .map(|step| curve.pose(f64::from(step) / 2000.0))
                .collect();
            let context = (is_mold, i);
            let swept = swept_clearance(&fixture, &tool, curve, limits).unwrap();
            let dense_min = pool
                .install(|| clearance_batch(&fixture, &tool, &dense, limits.tolerance))
                .into_iter()
                .map(|query| query.unwrap().min_margin)
                .fold(f64::INFINITY, f64::min);
            if let SweepStatus::Violation { report, .. } = &swept.status {
                assert!(report.min_margin < limits.required_margin);
            }
            check_dense(&swept, dense_min, limits, &mut counts[0], context);
            for (index, part) in parts.iter().enumerate() {
                let swept = swept_gouge(part, &tool, curve, limits).unwrap();
                let dense_min = pool
                    .install(|| gouge_batch(part, &tool, &dense, limits.tolerance))
                    .into_iter()
                    .map(|query| query.unwrap().min_distance + limits.tolerance)
                    .fold(f64::INFINITY, f64::min);
                if let SweepStatus::Violation { report, .. } = &swept.status {
                    assert!(report.min_distance + limits.tolerance < limits.required_margin);
                }
                check_dense(&swept, dense_min, limits, &mut counts[index + 1], context);
            }
        }
        assert!(wide_axis_move);
        assert!(
            counts.iter().flatten().all(|count| *count > 0),
            "mold={is_mold}, [clearance, gouge-0, gouge-0.2]: {counts:?}"
        );
        println!(
            "mold={is_mold} [clearance, gouge-0, gouge-0.2] counts [Clear, Violation, Unknown]: {counts:?}"
        );
    }
}

fn dense_move_poses(center: Point3, index: usize, seed: &mut Seed) -> [ToolPose; 3] {
    let pose = |offset, axis| ToolPose {
        tip: center + offset,
        axis,
    };
    let high = Vec3::Z * 3.0;
    let clear = [
        pose(high - Vec3::X * 0.5, Unit3::Z),
        pose(high, Unit3::Z),
        pose(high + Vec3::X * 0.5, Unit3::Z),
    ];
    match index {
        0 => clear,
        2 => clear.map(|pose| ToolPose {
            tip: pose.tip + Vec3::Y * 0.25,
            ..pose
        }),
        1 => [clear[0], pose(Vec3::NEG_Z * 0.35, Unit3::Z), clear[2]],
        3 => {
            let tilt = 1.16 + 0.14 * seed.uniform();
            let azimuth = 0.1 * (seed.uniform() - 0.5);
            [
                pose(high - Vec3::X, tilted_axis(tilt, azimuth)),
                pose(high, Unit3::X),
                pose(high + Vec3::X, tilted_axis(tilt, PI + azimuth)),
            ]
        }
        _ => [-1.0, 0.0, 1.0].map(|x| {
            // Sample near-contact sweeps separately from wide rotations.
            // A high approach exercises arbitrary axes over the same mesh.
            let near = index.is_multiple_of(4);
            let height = if near {
                -0.07 + 0.32 * seed.uniform()
            } else {
                4.7 + 1.3 * seed.uniform()
            };
            let direction = if near {
                tilted_axis(0.8 * seed.uniform(), 2.0 * PI * seed.uniform())
            } else {
                axis(seed)
            };
            pose(
                Vec3::new(
                    x + 1.2 * (seed.uniform() - 0.5),
                    seed.uniform() - 0.5,
                    height,
                ),
                direction,
            )
        }),
    }
}

fn check_dense<R: std::fmt::Debug>(
    swept: &SweptReport<R>,
    dense: f64,
    options: SweepOptions,
    counts: &mut [usize; 3],
    context: (bool, usize),
) {
    assert!(
        swept.lower_bound <= dense + options.tolerance,
        "{context:?} dense {dense} {swept:?}"
    );
    let class = match swept.status {
        SweepStatus::Clear => {
            assert!(
                dense >= options.required_margin - options.tolerance,
                "{context:?} dense {dense} {swept:?}"
            );
            0
        }
        SweepStatus::Violation { .. } => 1,
        SweepStatus::Unknown { .. } => 2,
    };
    counts[class] += 1;
}

#[test]
fn accessibility_slot_cone_open_face_and_contact_mask() {
    let pocket = pocket();
    let slab = floor();
    let scene = part(&pocket, 0.0);
    let tool = assembly(
        Cutter::new(CutterShape::Ball { diameter: 1.0 }, 0.5).unwrap(),
        9.0,
        0.6,
    );
    let options = AccessibilityOptions {
        tolerance: TOL,
        ..Default::default()
    };
    // At the slot lip the tilted shank reaches x = h tan θ + r / cos θ.
    let width: f64 = 1.25;
    let depth: f64 = 6.0;
    let radial: f64 = 0.3;
    let half_angle = width.atan2(depth) - (radial / width.hypot(depth)).asin();
    let angles = [
        0.0,
        half_angle - 0.003,
        half_angle + 0.003,
        0.45,
        -half_angle + 0.003,
        -half_angle - 0.003,
    ];
    let toward_wall =
        angles.map(|theta| Unit3::new(Vec3::new(theta.sin(), 0.0, theta.cos())).unwrap());
    let tested = accessibility(&scene, &tool, Point3::ZERO, &toward_wall, options).unwrap();
    // The posed batch prepares the assembly once and answers identically,
    // including for poses at different points.
    let offset = Vec3::new(0.0, 0.4, 0.0);
    let poses: Vec<_> = toward_wall
        .iter()
        .flat_map(|&axis| {
            [Point3::ZERO, Point3::ZERO + offset].map(|point| chipwise_contact::AccessPose {
                point,
                tip: point,
                axis,
            })
        })
        .collect();
    let batched = chipwise_contact::accessibility_poses(&scene, &tool, &poses, TOL).unwrap();
    for (pose, batched) in poses.iter().zip(&batched) {
        let single = accessibility(&scene, &tool, pose.point, &[pose.axis], options).unwrap();
        assert_eq!(batched, &single[0]);
    }
    for (&theta, result) in angles.iter().zip(&tested) {
        assert_eq!(result.ok, theta.abs() < half_angle, "{theta}: {result:?}");
        if !result.ok {
            assert_eq!(
                result.blocker.as_ref().unwrap().tool_component,
                chipwise_cutter::ComponentKind::Shank
            );
        }
    }

    let dirs = hemisphere(Unit3::Z, FRAC_PI_2, 96).unwrap();
    assert_eq!(dirs[0], Unit3::Z);
    assert_eq!(dirs, hemisphere(Unit3::Z, FRAC_PI_2, 96).unwrap());
    assert!((dirs.last().unwrap().angle_to(&Unit3::Z) - FRAC_PI_2).abs() < 1e-12);
    assert!(hemisphere(Unit3::Z, f64::NAN, 1).is_err());
    assert!(hemisphere(Unit3::Z, 0.0, 0).is_err());
    let scene = part(&slab, 0.0);
    let open = AccessibilityOptions {
        offset: Vec3::Z * 0.51,
        ..options
    };
    let run = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| accessibility(&scene, &tool, Point3::ZERO, &dirs, open).unwrap())
    };
    let access = run(1);
    assert!(access.iter().all(|entry| entry.ok));
    let encoded = serde_json::to_vec(&access).unwrap();
    assert_eq!(encoded, serde_json::to_vec(&run(4)).unwrap());
    assert_eq!(
        access,
        serde_json::from_slice::<Vec<DirectionAccess>>(&encoded).unwrap()
    );

    let slight_overtravel = AccessibilityOptions {
        offset: Vec3::NEG_Z * 0.01,
        ..options
    };
    assert!(
        gouge(&scene, &tool, at(0.0, 0.0, -0.01), TOL)
            .unwrap()
            .gouging
    );
    assert!(
        accessibility(&scene, &tool, Point3::ZERO, &[Unit3::Z], slight_overtravel).unwrap()[0].ok
    );
    let cutter = Cutter::new(CutterShape::Flat { diameter: 1.0 }, 3.0).unwrap();
    let tool = assembly(cutter, 4.0, 1.0);
    let blocked = &accessibility(&scene, &tool, Point3::ZERO, &[Unit3::X], options).unwrap()[0];
    assert!(!blocked.ok && blocked.blocker.is_some(), "{blocked:?}");
}

#[test]
#[ignore = "release throughput on the full mold; no timing gate"]
fn mold_clearance_timing() {
    let mold = mold();
    let setup = Instant::now();
    let scene = fixture(&mold);
    let setup_time = setup.elapsed();
    let tool = tool();
    let mut seed = Seed(0x6d6f_6c64_5750_3132);
    let mut poses = Vec::new();
    let mut curves = Vec::new();
    for index in 0..160 {
        let gap = 0.1 + 2.0 * seed.uniform();
        let ends = mold_poses(&mut seed, gap);
        poses.extend(ends);
        if index < 80 {
            curves.push(LinearMove::new(ends[0], ends[2], &tool).unwrap());
        }
    }
    let threads = std::thread::available_parallelism()
        .map_or(14, std::num::NonZeroUsize::get)
        .max(2);
    println!(
        "mold: {} triangles, scene build {setup_time:.3?}",
        mold.triangles().len()
    );
    for workers in [1, threads] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(workers)
            .build()
            .unwrap();
        pool.install(|| {
            if workers == 1 {
                measure("scalar poses", poses.len(), || {
                    poses
                        .iter()
                        .map(|&pose| clearance(&scene, &tool, pose, 0.003).unwrap())
                        .collect::<Vec<_>>()
                });
                measure("scalar moves", curves.len(), || {
                    curves
                        .iter()
                        .map(|curve| swept_clearance(&scene, &tool, curve, options()).unwrap())
                        .collect::<Vec<_>>()
                });
            }
            let hits = measure(
                &format!("{workers} threads batch poses"),
                poses.len(),
                || clearance_batch(&scene, &tool, &poses, 0.003),
            );
            assert!(hits.iter().all(Result::is_ok));
            let results = measure(
                &format!("{workers} threads batch moves"),
                curves.len(),
                || swept_clearance_batch(&scene, &tool, &curves, options()),
            );
            let evaluations: usize = results
                .into_iter()
                .map(|result| result.unwrap().evaluations)
                .sum();
            println!("{workers} threads batch moves used {evaluations} pose evaluations");
        });
    }
}

fn measure<T>(label: &str, count: usize, run: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = std::hint::black_box(run());
    let elapsed = start.elapsed();
    println!(
        "{label}: {count} in {elapsed:.3?} ({:.0}/s)",
        count as f64 / elapsed.as_secs_f64()
    );
    result
}
