use chipwise_cutter::{Assembly, Cutter, CutterShape};
use chipwise_geom::{Bvh, Part, Point3, Rigid, TriMesh, Unit3, Vec3, glam::DQuat};
use std::{
    f64::consts::{FRAC_PI_2, TAU},
    fmt::Debug,
    mem::discriminant,
};

use crate::{
    ClearanceChecker, ClearanceScene, LinearMove, MeshSource, ObstacleKind, PolylineMove,
    PoseCurve, SweepOptions, SweepStatus, SweptReport, ToolPose, clearance, clearance_batch, gouge,
    gouge_batch, swept_clearance, swept_gouge,
};

use super::{
    narrow::without_triangle_support,
    profile::profile,
    test_support::{
        LegacyMesh, assembly, box_mesh,
        mold::{Seed, mold},
        peak, stepped_tool, tessellated_boss, tilted_axis,
    },
    without_motion_pruning,
};

fn scenes(mesh: &TriMesh, fixture: bool, required: f64, allowance: f64) -> [ClearanceScene<'_>; 2] {
    let mut current = ClearanceScene::new();
    let mut legacy = ClearanceScene::new();
    let obstacles = [
        ("part", ObstacleKind::Part),
        ("fixture", ObstacleKind::Fixture),
    ];
    for (name, kind) in obstacles.into_iter().take(if fixture { 2 } else { 1 }) {
        let allowance = if kind == ObstacleKind::Part {
            allowance
        } else {
            0.0
        };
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

fn poses(seed: &mut Seed, center: Point3, index: usize) -> [ToolPose; 3] {
    let azimuth = TAU * seed.uniform();
    let direction = Vec3::new(azimuth.cos(), azimuth.sin(), 0.0);
    let axis = match index % 8 {
        0 => Unit3::Z,
        1 => Unit3::X,
        _ => tilted_axis(FRAC_PI_2 * seed.uniform(), TAU * seed.uniform()),
    };
    let half_length = 2.5 + 7.5 * seed.uniform();
    let height = match index % 12 {
        0 | 1 => 7.0 + seed.uniform(),
        2 | 3 => 0.02 + 0.35 * seed.uniform(),
        4..=6 => -0.25 + 0.50 * seed.uniform(),
        _ => 0.5 + 3.0 * seed.uniform(),
    };
    let middle = center + Vec3::Z * height;
    let mut pose = |offset| ToolPose {
        tip: middle + direction * offset,
        axis: if index % 4 >= 2 {
            tilted_axis(FRAC_PI_2 * seed.uniform(), TAU * seed.uniform())
        } else {
            axis
        },
    };
    [pose(-half_length), pose(0.0), pose(half_length)]
}

fn compare_sweeps<R: Debug>(
    reports: [SweptReport<R>; 3],
    dense: f64,
    options: SweepOptions,
    witness_margin: impl Fn(&R) -> f64,
    resample: impl Fn(f64) -> f64,
    context: &str,
) -> usize {
    let [current, before, legacy] = reports;
    for reference in [&before, &legacy] {
        assert_eq!(
            discriminant(&current.status),
            discriminant(&reference.status),
            "{context}: {current:?} vs {reference:?}"
        );
        assert!(
            current.evaluations <= reference.evaluations,
            "{context}: {} vs {} evaluations",
            current.evaluations,
            reference.evaluations
        );
    }
    for result in [&current, &before, &legacy] {
        assert!(
            result.lower_bound <= dense + options.tolerance,
            "{context}: dense {dense}, {result:?}"
        );
        match &result.status {
            SweepStatus::Clear => {
                assert!(result.lower_bound >= options.required_margin, "{context}");
                assert!(
                    dense >= options.required_margin - options.tolerance,
                    "{context}"
                );
            }
            SweepStatus::Violation { s, report } => {
                assert!((0.0..=1.0).contains(s), "{context}");
                assert!(
                    witness_margin(report) < options.required_margin,
                    "{context}: {result:?}"
                );
                assert!(
                    resample(*s) < options.required_margin,
                    "{context}: could not reproduce violation at {s}: {result:?}"
                );
            }
            SweepStatus::Unknown { .. } => {}
        }
    }
    match current.status {
        SweepStatus::Clear => 0,
        SweepStatus::Violation { .. } => 1,
        SweepStatus::Unknown { .. } => 2,
    }
}

fn dense_minima(
    scene: &ClearanceScene<'_>,
    tool: &Assembly,
    curve: &dyn PoseCurve,
    tolerance: f64,
    pool: &rayon::ThreadPool,
) -> [f64; 2] {
    let samples: Vec<_> = (0..=2000)
        .map(|step| curve.pose(f64::from(step) / 2000.0))
        .collect();
    pool.install(|| {
        let clearance = clearance_batch(scene, tool, &samples, tolerance)
            .into_iter()
            .map(|report| report.unwrap().min_margin)
            .fold(f64::INFINITY, f64::min);
        let gouge = gouge_batch(scene, tool, &samples, tolerance)
            .into_iter()
            .map(|report| report.unwrap().min_distance + tolerance)
            .fold(f64::INFINITY, f64::min);
        [clearance, gouge]
    })
}

fn compare_move(
    [scene, legacy]: &[ClearanceScene<'_>; 2],
    tool: &Assembly,
    curve: &dyn PoseCurve,
    options: SweepOptions,
    [dense_clearance, dense_gouge]: [f64; 2],
    context: &str,
) -> [usize; 2] {
    let collision = |scene| swept_clearance(scene, tool, curve, options).unwrap();
    let cutting = |scene| swept_gouge(scene, tool, curve, options).unwrap();
    let collision_status = compare_sweeps(
        [
            collision(scene),
            without_motion_pruning(|| collision(scene)),
            collision(legacy),
        ],
        dense_clearance,
        options,
        |report| report.min_margin,
        |s| {
            clearance(scene, tool, curve.pose(s), options.tolerance / 4.0)
                .unwrap()
                .min_margin
        },
        context,
    );
    let gouge_status = compare_sweeps(
        [
            cutting(scene),
            without_motion_pruning(|| cutting(scene)),
            cutting(legacy),
        ],
        dense_gouge,
        options,
        |report| report.min_distance + options.tolerance,
        |s| {
            gouge(scene, tool, curve.pose(s), options.tolerance / 4.0)
                .unwrap()
                .min_distance
                + options.tolerance
        },
        context,
    );

    const SPANS: u32 = 16;
    let station = |i| f64::from(i) / f64::from(SPANS);
    let path: Vec<_> = (0..=SPANS)
        .map(|i| {
            let pose = curve.pose(station(i));
            (pose.tip, pose.axis)
        })
        .collect();
    let bounds: Vec<_> = (0..SPANS)
        .map(|i| curve.displacement_bound(station(i), station(i + 1)))
        .collect();
    let check = |scene| {
        let checker = ClearanceChecker::new(scene, tool, options).unwrap();
        (
            checker.move_margin(curve),
            checker.path_clear(&path, &bounds),
        )
    };
    let current = check(scene);
    let dense = dense_clearance.min(dense_gouge);
    for (margin, path_result) in [
        current,
        without_motion_pruning(|| check(scene)),
        check(legacy),
    ] {
        assert_eq!(margin >= 0.0, current.0 >= 0.0, "{context}: move_margin");
        assert_eq!(path_result, current.1, "{context}: path_clear");
        assert!(
            margin <= dense - options.required_margin + options.tolerance,
            "{context}: checker margin {margin} vs dense {dense}"
        );
        if path_result.is_ok() {
            assert!(
                dense >= options.required_margin - options.tolerance,
                "{context}"
            );
        }
    }
    [collision_status, gouge_status]
}

/// A spread of the seeded long moves over each obstacle, for the suite.
#[test]
fn seeded_long_moves_match_pre_pruning_and_legacy_sweeps() {
    let counts = check_long_moves([6, 12, 13]);
    // Even this spread shows both comparisons every sweep status.
    assert!(
        counts.into_iter().flatten().all(|count| count > 0),
        "{counts:?}"
    );
}

#[test]
#[ignore = "release oracle: 204 seeded long moves, six of them over the whole mold"]
fn long_moves_match_pre_pruning_and_legacy_sweeps() {
    let counts = check_long_moves([1, 1, 1]);
    // Enough moves that both comparisons see every sweep status.
    assert!(
        counts.into_iter().flatten().all(|count| count > 0),
        "{counts:?}"
    );
}

/// Sweep seeded 5 to 20 mm moves over the tilted mold, a boss and a peak,
/// taking every `strides`-th move of each obstacle's sequence, and compare
/// the pruned sweep with the pre-pruning and legacy ones and with dense
/// samples. Returns how often each comparison saw each sweep status.
fn check_long_moves(strides: [usize; 3]) -> [[usize; 3]; 2] {
    let mold = mold();
    let surface = Bvh::new(&mold)
        .ray_cast(Point3::new(38.0, 27.0, 36.0), Unit3::NEG_Z, 36.0)
        .unwrap()
        .point;
    let tilt = DQuat::from_axis_angle(Vec3::new(1.0, 2.0, -0.5).normalize(), 30_f64.to_radians());
    let mold_axis = Unit3::new(tilt * Vec3::Z).unwrap();
    let mold = rotated(&mold, tilt);
    let boss = tessellated_boss(32, 2);
    let peak = peak();
    let stepped = stepped_tool(0.12);
    let flat = assembly(
        Cutter::new(CutterShape::Flat { diameter: 0.35 }, 0.5).unwrap(),
        1.5,
        0.35,
    );
    let mut seed = Seed(0x2164_c31d_52fa_481e);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    let mut counts = [[0usize; 3]; 2];
    for ((name, mesh, fixture, center, count), stride) in [
        ("mold", &mold, false, surface, 6),
        ("boss", &boss, false, Point3::Z * 4.0, 24),
        ("peak", &peak, true, Point3::new(0.13, 0.0, 2.0), 174),
    ]
    .into_iter()
    .zip(strides)
    {
        let scenes = scenes(mesh, fixture, 0.012, 0.008);
        for i in (0..count).step_by(stride) {
            let tool = if name == "mold" || i >= 24 {
                &flat
            } else {
                &stepped
            };
            let mut stations = poses(&mut seed, center, i);
            if name == "mold" {
                let height = stations[1].tip.z - surface.z;
                for station in &mut stations {
                    // Stay near the curved-to-flat transition while limiting
                    // the cost of full-distance queries at all dense stations.
                    station.tip = tilt * (station.tip - Vec3::Z * height * 0.9);
                    if matches!(i, 0 | 1 | 5) {
                        station.axis = mold_axis;
                    }
                }
            }
            let length = stations[0].tip.distance(stations[2].tip);
            assert!((5.0..=20.0).contains(&length));
            let linear = LinearMove::new(stations[0], stations[2], tool).unwrap();
            let polyline = PolylineMove::new(&stations, tool).unwrap();
            let curve: &dyn PoseCurve = if i.is_multiple_of(2) {
                &linear
            } else {
                &polyline
            };
            let options = SweepOptions {
                required_margin: 0.018,
                max_evaluations: if i.is_multiple_of(24) { 1 } else { 512 },
                ..SweepOptions::default()
            };
            let statuses = compare_move(
                &scenes,
                tool,
                curve,
                options,
                dense_minima(&scenes[0], tool, curve, options.tolerance, &pool),
                &format!("{name} move {i}"),
            );
            for (counts, status) in counts.iter_mut().zip(statuses) {
                counts[status] += 1;
            }
        }
    }
    counts
}

#[test]
fn axial_ray_prunes_seeded_long_moves_over_an_oblique_support_edge() {
    // Every axis sees the top-right edge as the mesh support. Move along it
    // with the ray hitting just inside the top face, within the query tolerance
    // of the support, so the face normal is never the tool axis.
    let mesh = box_mesh(Point3::new(-3.0, -14.0, -2.0), Point3::new(0.0, 14.0, 0.0));
    let scenes = scenes(&mesh, true, 0.012, 0.008);
    let tool = assembly(
        Cutter::new(CutterShape::Flat { diameter: 0.35 }, 0.5).unwrap(),
        1.5,
        0.35,
    );
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    let mut seed = Seed(0x241e_9bd1_4c23_b774);
    let options = SweepOptions {
        required_margin: 0.018,
        ..SweepOptions::default()
    };
    const MOVES: usize = 24;
    let mut pruned = 0;
    for i in 0..MOVES {
        let tilt = (12.0 + 63.0 * seed.uniform()).to_radians();
        let axis = tilted_axis(tilt, 0.0);
        assert!((0..mesh.triangles().len() as u32).all(|face| {
            axis.get()
                .cross(mesh.triangle_normal(face).unwrap().get())
                .length()
                > 0.1
        }));
        let length = 5.0 + 15.0 * seed.uniform();
        let height = 1.0 + 4.0 * seed.uniform();
        let origin = Point3::new(-0.000_02, -length / 2.0, 0.0) + axis.get() * height;
        let start = ToolPose { tip: origin, axis };
        let end = ToolPose {
            tip: origin + Vec3::Y * length,
            axis,
        };
        let curve = LinearMove::new(start, end, &tool).unwrap();
        let dense = dense_minima(&scenes[0], &tool, &curve, options.tolerance, &pool);
        let (stats, status) = profile(|| {
            compare_move(
                &scenes,
                &tool,
                &curve,
                options,
                dense,
                &format!("oblique edge move {i}"),
            )
        });
        assert_eq!(status, [0, 0], "oblique edge move {i}");
        pruned += usize::from(stats.axial_prunes != 0);
    }
    assert!(
        pruned >= MOVES * 3 / 4,
        "axial ray pruned {pruned}/{MOVES} moves"
    );
}

fn rotated(mesh: &TriMesh, rotation: DQuat) -> TriMesh {
    mesh.transformed(&Rigid::<Part, Part>::from_rotation_translation(rotation, Vec3::ZERO).unwrap())
        .unwrap()
}

#[test]
fn upright_mold_with_fixed_thirty_degree_ball_matches_sweep_references() {
    let mesh = mold();
    let surface = Bvh::new(&mesh)
        .ray_cast(Point3::new(38.0, 27.0, 36.0), Unit3::NEG_Z, 36.0)
        .unwrap()
        .point;
    let [scene, legacy] = scenes(&mesh, false, 0.0, 0.0);
    let tool = assembly(
        Cutter::new(CutterShape::Ball { diameter: 6.0 }, 40.0).unwrap(),
        42.0,
        6.0,
    );
    let axis = tilted_axis(30_f64.to_radians(), 30_f64.to_radians());
    let options = SweepOptions {
        tolerance: 0.01,
        ..SweepOptions::default()
    };
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    for gap in [-0.014, 0.0, 0.012] {
        let tip = surface + (Vec3::Z - axis.get()) * 3.0 + Vec3::Z * gap;
        let start = ToolPose { tip, axis };
        let end = ToolPose {
            tip: tip + Vec3::Y * 0.008,
            axis,
        };
        let curve = LinearMove::new(start, end, &tool).unwrap();
        let context = format!("upright mold 30° at {gap} mm");
        let [dense_collision, dense_cutting] =
            dense_minima(&scene, &tool, &curve, options.tolerance, &pool);
        let collision = |scene| swept_clearance(scene, &tool, &curve, options).unwrap();
        let cutting = |scene| swept_gouge(scene, &tool, &curve, options).unwrap();
        let collision_report = collision(&scene);
        let cutting_report = cutting(&scene);
        for result in [
            collision_report.lower_bound - dense_collision,
            cutting_report.lower_bound - dense_cutting,
        ] {
            assert!(
                result <= 1e-10,
                "{context}: bound exceeds sampled distance by {result}"
            );
        }
        assert_eq!(
            compare_sweeps(
                [
                    collision_report,
                    without_triangle_support(|| collision(&scene)),
                    collision(&legacy)
                ],
                dense_collision,
                options,
                |report| report.min_margin,
                |s| clearance(&scene, &tool, curve.pose(s), options.tolerance)
                    .unwrap()
                    .min_margin,
                &context,
            ),
            0
        );
        assert_eq!(
            compare_sweeps(
                [
                    cutting_report,
                    without_triangle_support(|| cutting(&scene)),
                    cutting(&legacy)
                ],
                dense_cutting,
                options,
                |report| report.min_distance + options.tolerance,
                |s| gouge(&scene, &tool, curve.pose(s), options.tolerance)
                    .unwrap()
                    .min_distance
                    + options.tolerance,
                &context,
            ),
            usize::from(gap < -options.tolerance)
        );
        let check_path = |scene| {
            ClearanceChecker::new(scene, &tool, options)
                .unwrap()
                .path_clear(
                    &[(start.tip, axis), (end.tip, axis)],
                    &[curve.displacement_bound(0.0, 1.0)],
                )
        };
        let path = check_path(&scene);
        assert_eq!(path.is_ok(), gap >= 0.0, "{context}");
        assert_eq!(
            path,
            without_triangle_support(|| check_path(&scene)),
            "{context}"
        );
        assert_eq!(path, check_path(&legacy), "{context}");
    }
}

#[test]
fn grazing_an_edge_between_clear_endpoints_preserves_the_margin_decision() {
    // The top edge at x=z=0 is closest to a ball centre displaced along
    // (1,0,1). The tool sweeps the edge in y, with both stations well past it.
    let mesh = box_mesh(Point3::new(-1.0, -0.25, -0.25), Point3::new(0.0, 0.25, 0.0));
    let tool = assembly(
        Cutter::new(CutterShape::Ball { diameter: 1.0 }, 1.0).unwrap(),
        1.5,
        1.0,
    );
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    let normal = (Vec3::X + Vec3::Z).normalize();
    for degrees in [30.0_f64, 60.0, 89.0] {
        let rotation = DQuat::from_rotation_y(degrees.to_radians());
        let mesh = rotated(&mesh, rotation);
        let scenes = scenes(&mesh, true, 0.0, 0.0);
        for direction in [Vec3::Z, normal] {
            let axis = Unit3::new(rotation * direction).unwrap();
            for gap in [-0.01, -0.002, 0.002, 0.01] {
                let tol = 0.0004;
                let tip = rotation * normal * (0.5 + gap) - axis.get() * 0.5;
                let pose = |y| ToolPose {
                    tip: tip + Vec3::Y * y,
                    axis,
                };
                let [start, mid, end] = [pose(-4.0), pose(0.0), pose(4.0)];
                let curve = LinearMove::new(start, end, &tool).unwrap();
                let context = format!("{degrees}°, axis {axis:?}, {gap} mm at the edge");
                for endpoint in [start, end] {
                    assert!(
                        clearance(&scenes[0], &tool, endpoint, tol)
                            .unwrap()
                            .lower_bound
                            > 0.015,
                        "{context}"
                    );
                    assert!(
                        gouge(&scenes[0], &tool, endpoint, tol).unwrap().lower_bound > 0.015,
                        "{context}"
                    );
                }
                for distance in [
                    clearance(&scenes[0], &tool, mid, tol).unwrap().min_margin,
                    gouge(&scenes[0], &tool, mid, tol).unwrap().min_distance,
                ] {
                    assert!((distance - gap).abs() <= tol, "{context}: got {distance}");
                }
                let dense = dense_minima(&scenes[0], &tool, &curve, tol, &pool);
                for required_margin in [0.0, 0.015] {
                    let options = SweepOptions {
                        tolerance: tol,
                        required_margin,
                        ..SweepOptions::default()
                    };
                    let statuses = compare_move(&scenes, &tool, &curve, options, dense, &context);
                    let expected = usize::from(gap < required_margin);
                    assert_eq!(
                        statuses, [expected; 2],
                        "{context}, margin {required_margin}"
                    );
                }
            }
        }
    }
}
