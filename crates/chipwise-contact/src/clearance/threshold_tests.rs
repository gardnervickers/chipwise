use chipwise_cutter::Assembly;
use chipwise_geom::{Bvh, Point3, Unit3, Vec3};
use std::f64::consts::TAU;

use super::{
    ClearanceChecker, ClearanceScene, DistanceSource, LinearMove, MeshSource, ObstacleKind,
    PolylineMove, PoseCurve, SweepOptions, SweepStatus, clearance, gouge,
    support::ToolPose,
    swept_clearance, swept_gouge,
    test_support::{
        at, box_mesh,
        mold::{Seed, mold},
        stepped_tool, tilted_axis, with_holder,
    },
    threshold::without_threshold_pruning,
};

#[test]
fn clearance_propagates_the_boundary_budget() {
    use chipwise_geom::{Aabb3, BoundaryBudget};

    use super::{BoundaryPoint, BoundaryTriangle};
    use crate::ContactError;

    struct UnbuiltBoundary(ContactError);
    impl DistanceSource for UnbuiltBoundary {
        fn bounds(&self) -> Option<Aabb3> {
            Some(Aabb3 {
                min: Point3::new(-100.0, -100.0, -100.0),
                max: Point3::new(100.0, 100.0, 100.0),
            })
        }

        fn nearest_boundary(&self, point: Point3) -> Option<BoundaryPoint> {
            Some(BoundaryPoint {
                point,
                face_id: None,
            })
        }

        fn boundary_candidates(
            &self,
            _: &Aabb3,
            _: &mut dyn FnMut(BoundaryTriangle),
        ) -> Result<(), ContactError> {
            Err(self.0.clone())
        }

        fn contains(&self, _: Point3) -> bool {
            false
        }
    }

    let expected = ContactError::BoundaryBudget {
        location: Some(Point3::ZERO),
        budget: BoundaryBudget::Triangles { limit: 12 },
    };
    let mut scene = ClearanceScene::new();
    scene
        .add_source(
            "remaining stock",
            ObstacleKind::Fixture,
            UnbuiltBoundary(expected.clone()),
            0.0,
            0.0,
        )
        .unwrap();
    let pose = ToolPose {
        tip: Point3::ZERO,
        axis: Unit3::Z,
    };
    let tool = with_holder();
    let stay = LinearMove::new(pose, pose, &tool).unwrap();
    let sweep = |flag: Option<&AtomicBool>| {
        super::swept_clearance_status_until(&scene, &tool, &stay, OPTIONS, flag)
    };
    use std::sync::atomic::AtomicBool;
    assert!(matches!(
        sweep(Some(&AtomicBool::new(true))),
        Err(ContactError::Stopped { .. })
    ));
    assert_eq!(sweep(Some(&AtomicBool::new(false))).unwrap_err(), expected);
    assert_eq!(sweep(None).unwrap_err(), expected);
    assert_eq!(
        clearance(&scene, &with_holder(), pose, 0.01).unwrap_err(),
        expected
    );
}

const JAW_TOP: f64 = 12.0;
const JAW_CLEARANCE: f64 = 0.04;
const OPTIONS: SweepOptions = SweepOptions {
    tolerance: 0.002,
    required_margin: 0.018,
    max_evaluations: 128,
};

fn jaws() -> [chipwise_geom::TriMesh; 2] {
    // The default vise uses 150 mm-wide, 15 mm-thick box meshes. Place them
    // on both sides of the mold, leaving room for its blank.
    [(-56.0, -41.0), (41.0, 56.0)]
        .map(|(lo, hi)| box_mesh(Point3::new(-75.0, lo, -1.0), Point3::new(75.0, hi, JAW_TOP)))
}

fn add_jaws<'a>(scene: &mut ClearanceScene<'a>, jaws: &'a [chipwise_geom::TriMesh; 2]) {
    for (jaw, name) in jaws.iter().zip(["negative jaw", "positive jaw"]) {
        scene
            .add_mesh(name, ObstacleKind::Fixture, jaw, JAW_CLEARANCE)
            .unwrap();
    }
}

fn check_pose(checker: &ClearanceChecker<'_>, pose: ToolPose) -> bool {
    let exact = without_threshold_pruning(|| checker.pose_margin(pose.tip, pose.axis)) >= 0.0;
    assert_eq!(
        checker.pose_clear(pose.tip, pose.axis),
        exact,
        "pose {pose:?}"
    );
    exact
}

fn check_motion(checker: &ClearanceChecker<'_>, curve: &dyn PoseCurve, name: &str) -> (bool, bool) {
    let exact_move = without_threshold_pruning(|| checker.move_margin(curve)) >= 0.0;
    assert_eq!(checker.move_clear(curve), exact_move, "move {name}");

    let parameters = [0.0, 0.25, 0.5, 0.75, 1.0];
    let poses = parameters.map(|s| {
        let pose = curve.pose(s);
        (pose.tip, pose.axis)
    });
    let bounds = std::array::from_fn::<_, 4, _>(|i| {
        curve.displacement_bound(parameters[i], parameters[i + 1])
    });
    let exact_path = without_threshold_pruning(|| checker.path_clear(&poses, &bounds));
    assert_eq!(
        checker.path_clear(&poses, &bounds),
        exact_path,
        "path {name}"
    );
    (exact_move, exact_path.is_ok())
}

fn check_reports(
    scene: &ClearanceScene<'_>,
    tool: &Assembly,
    curve: &LinearMove,
    options: SweepOptions,
) {
    let pose = curve.pose(0.0);
    let pose_ok = || {
        (
            clearance(scene, tool, pose, options.tolerance).unwrap().ok,
            !gouge(scene, tool, pose, options.tolerance).unwrap().gouging,
        )
    };
    assert_eq!(pose_ok(), without_threshold_pruning(pose_ok), "{pose:?}");

    let sweep_ok = || {
        (
            matches!(
                swept_clearance(scene, tool, curve, options).unwrap().status,
                SweepStatus::Clear
            ),
            matches!(
                swept_gouge(scene, tool, curve, options).unwrap().status,
                SweepStatus::Clear
            ),
        )
    };
    assert_eq!(sweep_ok(), without_threshold_pruning(sweep_ok), "{curve:?}");
}

#[test]
fn seeded_threshold_decisions_match_exact_near_vise_and_mold() {
    let mold = mold();
    let bvh = Bvh::new(&mold);
    let jaws = jaws();
    let mut scene = ClearanceScene::new();
    scene.add_part("mold", &mold, 0.026, 0.012).unwrap();
    add_jaws(&mut scene, &jaws);
    let tool = with_holder();
    let checker = ClearanceChecker::new(&scene, &tool, OPTIONS).unwrap();
    let mut seed = Seed(0x7468_7265_7368_6f6c);
    let mut clear_votes = [[0; 3]; 4];
    const CASES_PER_REGION: usize = 32;

    for index in 0..4 * CASES_PER_REGION {
        let region = index % 4;
        let sign = if index % 8 < 4 { -1.0 } else { 1.0 };
        let x = 80.0 * (seed.uniform() - 0.5);
        let gap = 0.2 * (seed.uniform() - 0.5);
        let threshold = JAW_CLEARANCE + OPTIONS.required_margin;
        let tip = match region {
            0 => Point3::new(x, sign * 48.5, JAW_TOP + threshold + gap),
            1 => Point3::new(x, sign * (56.0 + 3.0 + threshold + gap), 4.5),
            2 => Point3::new(
                75.0 + 0.6 * gap,
                sign * (56.0 + gap),
                JAW_TOP + threshold + gap,
            ),
            _ => {
                let ray_start = Point3::new(38.0 + gap, 27.0 + x / 40.0, 36.0);
                bvh.ray_cast(ray_start, Unit3::NEG_Z, 36.0).unwrap().point
                    + Vec3::Z * (0.25 * (seed.uniform() - 0.4))
            }
        };
        let start = ToolPose {
            tip,
            axis: if index % 3 == 0 {
                Unit3::Z
            } else {
                tilted_axis(0.04 * seed.uniform(), TAU * seed.uniform())
            },
        };
        let end = ToolPose {
            tip: tip + Vec3::new(0.08, 0.04, 0.07 * (seed.uniform() - 0.5)),
            axis: if index % 3 == 1 {
                tilted_axis(0.04 * seed.uniform(), TAU * seed.uniform())
            } else {
                start.axis
            },
        };
        let clear_pose = check_pose(&checker, start);
        check_pose(&checker, end);
        let curve = LinearMove::new(start, end, &tool).unwrap();
        let (clear_move, clear_path) =
            check_motion(&checker, &curve, &format!("{index} {curve:?}"));
        if index % 8 < 4 {
            check_reports(&scene, &tool, &curve, OPTIONS);
        }
        for (count, clear) in clear_votes[region]
            .iter_mut()
            .zip([clear_pose, clear_move, clear_path])
        {
            *count += usize::from(clear);
        }
    }
    for (region, votes) in clear_votes.into_iter().enumerate() {
        assert!(
            votes
                .into_iter()
                .all(|count| (1..CASES_PER_REGION).contains(&count)),
            "region {region} must exercise clear and blocked outcomes: {votes:?}"
        );
    }
}

#[test]
fn threshold_decisions_preserve_tight_gaps_and_intermediate_hits() {
    let jaws = jaws();
    let mut scene = ClearanceScene::new();
    add_jaws(&mut scene, &jaws);
    let tool = with_holder();
    let options = SweepOptions {
        required_margin: 0.0,
        ..OPTIONS
    };
    let checker = ClearanceChecker::new(&scene, &tool, options).unwrap();

    for clear in [false, true] {
        let offset = if clear { 0.006 } else { -0.006 };
        let gap = JAW_CLEARANCE + offset;
        for start in [
            at(0.0, -48.5, JAW_TOP + gap),
            at(0.0, 56.0 + 3.0 + gap, 4.5),
        ] {
            let end = ToolPose {
                tip: start.tip + Vec3::X * 0.010,
                ..start
            };
            assert_eq!(check_pose(&checker, start), clear, "{start:?}");
            let curve = LinearMove::new(start, end, &tool).unwrap();
            assert_eq!(
                check_motion(&checker, &curve, &format!("{curve:?}")),
                (clear, clear)
            );
            check_reports(&scene, &tool, &curve, options);
        }
    }

    let start = at(-1.0, -48.5, JAW_TOP + 0.5);
    let middle = at(0.0, -48.5, JAW_TOP - 0.03);
    let end = at(1.0, -48.5, JAW_TOP + 0.5);
    assert!(check_pose(&checker, start) && check_pose(&checker, end));
    assert!(!check_pose(&checker, middle));
    let curve = PolylineMove::new(&[start, middle, end], &tool).unwrap();
    assert_eq!(
        check_motion(&checker, &curve, "interior hit"),
        (false, false)
    );

    let stay = LinearMove::new(start, start, &tool).unwrap();
    for budget in [0, 1] {
        let options = SweepOptions {
            max_evaluations: budget,
            ..options
        };
        let checker = ClearanceChecker::new(&scene, &tool, options).unwrap();
        assert_eq!(
            check_motion(&checker, &stay, "exhausted pose budget"),
            (false, true)
        );
    }
}

#[test]
fn exact_stock_witness_uses_the_axial_face_nearest_the_non_cutting_solid() {
    let tool = with_holder();
    for axis in [
        Unit3::X,
        Unit3::NEG_X,
        Unit3::Y,
        Unit3::NEG_Y,
        Unit3::Z,
        Unit3::NEG_Z,
    ] {
        let direction = axis.get();
        let transverse = (Vec3::ONE - direction.abs()) * 0.5;
        let far = direction;
        for gap in [0.01, 0.10] {
            let near = direction * (2.0 - gap);
            let stock = box_mesh(far.min(near) - transverse, far.max(near) + transverse);
            let mut scene = ClearanceScene::new();
            scene
                .add_mesh("stock", ObstacleKind::Stock, &stock, JAW_CLEARANCE)
                .unwrap();
            let pose = ToolPose {
                tip: Point3::ZERO,
                axis,
            };
            let query = || clearance(&scene, &tool, pose, OPTIONS.tolerance).unwrap();
            let exact = without_threshold_pruning(query);
            let actual = query();
            assert_eq!(exact.ok, gap > JAW_CLEARANCE, "{axis:?}");
            assert_eq!(actual.ok, exact.ok, "{axis:?}");
            assert!(
                (actual.min_margin - (gap - JAW_CLEARANCE)).abs() < 1e-9,
                "{actual:?}"
            );
        }
    }
}

#[test]
fn combined_open_probe_matches_separate_mold_queries_across_threads() {
    let mesh = mold();
    let bvh = Bvh::new(&mesh);
    let surface = bvh
        .ray_cast(Point3::new(38.0, 27.0, 36.0), Unit3::NEG_Z, 36.0)
        .unwrap()
        .point;
    let source = MeshSource::from_bvh(bvh);
    assert!(!source.signed_distance_is_lipschitz());
    let probes = [-4.0, -0.003, 0.003, 0.5, 5.0, 40.0].map(|height| {
        let point = surface + Vec3::Z * height;
        let nearest = source.nearest_boundary(point).unwrap().point;
        (point, 0.99 * point.distance(nearest))
    });
    let zero_radius = (surface + Vec3::Z * 40.0, 0.0);
    let expected: Vec<_> = probes
        .into_iter()
        .flat_map(|(point, distance)| [(point, distance), (point, 0.5 * distance)])
        .chain([zero_radius])
        .map(|(point, distance)| {
            let inside = source.contains(point);
            let radius = if inside {
                0.0
            } else {
                source.outside_radius(point, distance)
            };
            ((point, distance), (inside, radius))
        })
        .collect();
    assert!(expected.iter().any(|entry| entry.1.0));
    assert!(expected.iter().any(|entry| entry.1.1 > 0.0));
    assert_eq!(expected.last().unwrap().1, (false, 0.0));

    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..2 {
                    for &((point, distance), occupancy) in &expected {
                        assert_eq!(source.open_probe(point, distance), occupancy, "{point:?}");
                    }
                }
            });
        }
    });
}

#[test]
fn reused_open_probe_ball_must_cover_translation_and_travel() {
    let mesh = mold();
    let mut scene = ClearanceScene::new();
    scene.add_part("mold", &mesh, 0.026, 0.012).unwrap();
    let tool = with_holder();
    let checker = ClearanceChecker::new(&scene, &tool, OPTIONS).unwrap();
    let axis = Unit3::Z;
    let above = Point3::new(38.0, 27.0, 80.0);
    let near = above + Vec3::X * 0.1;
    let mut check = checker.open_probe_checker(axis);

    assert!(check(above, 0.1));
    assert!(check(near, 0.1));
    // These requests exceed the established ball in different ways.
    assert!(!check(near, 100.0));
    let buried = Point3::new(38.0, 27.0, -5.0);
    assert!(!checker.open_probes_clear(buried, axis, 0.1));
    assert!(!check(buried, 0.1));
    assert!(check(above, 0.1));
}

#[test]
fn straight_translation_skips_narrow_phase_above_open_mesh() {
    let mesh = mold();
    let top = mesh.bounds().max.z;
    let source = MeshSource::new(&mesh);
    assert!(!source.signed_distance_is_lipschitz());
    let mut scene = ClearanceScene::new();
    scene
        .add_source("mold", ObstacleKind::Fixture, source, JAW_CLEARANCE, 0.0)
        .unwrap();
    let tool = with_holder();
    let checker = ClearanceChecker::new(&scene, &tool, OPTIONS).unwrap();
    let from = Point3::new(38.0, 27.0, top + 1.0);
    let to = Point3::new(42.0, 20.0, top + 1.0);

    let (work, clear) =
        super::profile::profile(|| checker.translation_is_clear(from, to, Unit3::Z));
    assert!(clear);
    assert_eq!(work.poses, 0);
    assert!(checker.translation_is_clear(from, from, Unit3::Z));
    assert!(!checker.translation_is_clear(from, to, Unit3::NEG_Z));
    assert!(!checker.translation_is_clear(from, to - Vec3::Z * 2.0, Unit3::Z));
}

#[test]
fn separated_open_mesh_can_still_classify_a_probe_as_inside() {
    use chipwise_geom::{FaceId, FaceInfo, MeshBuildOptions, SurfaceHint, TriMesh};

    // Two similarly oriented open sheets give an exterior point a combined
    // winding number above the occupancy threshold.
    let vertices = [-1.0, 0.0]
        .into_iter()
        .flat_map(|z| {
            [(-500., -500.), (-500., 500.), (500., 500.), (500., -500.)]
                .map(|(x, y)| Point3::new(x, y, z))
        })
        .collect();
    let mesh = TriMesh::new(
        vertices,
        vec![[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]],
        vec![FaceId(0); 4],
        vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap();
    let tip = Point3::Z;
    let source = MeshSource::new(&mesh);
    assert!(source.contains(tip));
    let mut scene = ClearanceScene::new();
    scene
        .add_source("sheets", ObstacleKind::Fixture, source, 0.0, 0.0)
        .unwrap();
    let tool = with_holder();
    let checker = ClearanceChecker::new(&scene, &tool, OPTIONS).unwrap();
    assert!(checker.pose_margin(tip, Unit3::Z) < 0.0);
    assert!(!checker.translation_is_clear(tip, tip, Unit3::Z));
    assert!(!checker.translation_is_clear(tip, tip + Vec3::X, Unit3::Z));
}

#[test]
fn loose_travel_bound_keeps_an_unresolved_legacy_span_unresolved() {
    struct Stationary {
        pose: ToolPose,
        travel: f64,
    }

    impl PoseCurve for Stationary {
        fn pose(&self, _: f64) -> ToolPose {
            self.pose
        }

        fn displacement_bound(&self, s0: f64, s1: f64) -> f64 {
            self.travel * (s1 - s0).abs()
        }
    }

    let jaws = jaws();
    let mut scene = ClearanceScene::new();
    add_jaws(&mut scene, &jaws);
    let tool = stepped_tool(2.0);
    let options = SweepOptions {
        tolerance: 0.025,
        required_margin: 0.0,
        max_evaluations: 2,
    };
    let checker = ClearanceChecker::new(&scene, &tool, options).unwrap();
    let mut curve = Stationary {
        pose: at(-2.9951171875, -18.36, 25.0),
        travel: 0.0,
    };
    let exact =
        without_threshold_pruning(|| swept_clearance(&scene, &tool, &curve, options)).unwrap();
    assert!(matches!(exact.status, SweepStatus::Clear));
    assert!(exact.min_sampled - exact.lower_bound > options.tolerance / 16.0);
    // A loose but valid travel bound consumes a margin between the old
    // certified lower bound and the nearest sampled distance.
    curve.travel = exact.min_sampled + exact.lower_bound;
    let poses = [(curve.pose.tip, curve.pose.axis); 2];
    let bounds = [curve.travel];

    let exact_path = without_threshold_pruning(|| checker.path_clear(&poses, &bounds));
    assert_eq!(exact_path, Err(0));
    assert_eq!(checker.path_clear(&poses, &bounds), exact_path);
    assert!(without_threshold_pruning(|| checker.move_margin(&curve)) < 0.0);
    assert!(!checker.move_clear(&curve));

    let exact_sweep =
        without_threshold_pruning(|| swept_clearance(&scene, &tool, &curve, options)).unwrap();
    let actual_sweep = swept_clearance(&scene, &tool, &curve, options).unwrap();
    assert!(matches!(exact_sweep.status, SweepStatus::Unknown { .. }));
    assert!(matches!(actual_sweep.status, SweepStatus::Unknown { .. }));
}

/// The level certificate never clears a move the swept reports refuse, on
/// the mold with vise jaws and a holder, at heights through the part.
#[test]
fn level_certificate_clears_only_a_few_dozen_moves_the_swept_reports_clear() {
    check_level_certificate(40);
}

#[test]
#[ignore = "release oracle: 300 seeded moves at each of 6 heights through the mold"]
fn level_certificate_clears_only_moves_the_swept_reports_clear() {
    check_level_certificate(300);
}

/// Try this many seeded short moves at each of six heights, and require the
/// swept reports to clear every move the certificate clears.
fn check_level_certificate(moves: usize) {
    let part_mesh = mold();
    let jaws = jaws();
    let mut scene = ClearanceScene::new();
    scene.add_part("mold", &part_mesh, 0.0, 0.2).unwrap();
    add_jaws(&mut scene, &jaws);
    let tool = with_holder();
    let checker = ClearanceChecker::new(&scene, &tool, OPTIONS).unwrap();
    let bounds = part_mesh.bounds();
    let mut seed = Seed(0x5eed_1e7e1);
    let (mut certified, mut tried) = (0, 0);
    for level in 0..6 {
        let height = bounds.min.z + (bounds.max.z + 4.0 - bounds.min.z) * level as f64 / 5.0;
        let Some(certificate) = checker.level_certificate(Unit3::Z, height) else {
            continue;
        };
        for _ in 0..moves {
            let mut point = || {
                Point3::new(
                    bounds.min.x - 10.0 + (bounds.max.x - bounds.min.x + 20.0) * seed.uniform(),
                    bounds.min.y - 10.0 + (bounds.max.y - bounds.min.y + 20.0) * seed.uniform(),
                    height,
                )
            };
            let start = point();
            let end = start + (point() - start) * 0.1;
            let pose = |tip| ToolPose {
                tip,
                axis: Unit3::Z,
            };
            let curve = LinearMove::new(pose(start), pose(end), &tool).unwrap();
            tried += 1;
            if certificate.move_clear(start, end) {
                certified += 1;
                let clear = swept_clearance(&scene, &tool, &curve, OPTIONS)
                    .is_ok_and(|report| matches!(report.status, SweepStatus::Clear))
                    && swept_gouge(&scene, &tool, &curve, OPTIONS)
                        .is_ok_and(|report| matches!(report.status, SweepStatus::Clear));
                assert!(clear, "certified at height {height}: {start} to {end}");
            }
        }
    }
    // The certificate is useful, not only safe.
    assert!(certified > tried / 10, "{certified} of {tried}");
    println!("level certificate cleared {certified} of {tried} seeded moves");
}

#[test]
fn sub_tolerance_shank_gap_needs_a_bound_and_respects_the_sweep_budget() {
    // A 4 mm shank alongside a wall. Only the non-cutting band at Z8..15
    // can reach it. Clearance must cover the required margin throughout.
    let wall = box_mesh(Point3::new(-1., 2.012, 9.), Point3::new(1., 4., 12.));
    let mut scene = ClearanceScene::new();
    scene.add_part("wall", &wall, 0., 0.).unwrap();
    let tool = stepped_tool(1.);
    let check = |y, max_evaluations| {
        let line = LinearMove::new(at(-0.12, y, 0.), at(0.12, y, 0.), &tool).unwrap();
        let opts = SweepOptions {
            tolerance: 0.1,
            required_margin: 0.01,
            max_evaluations,
        };
        let result = swept_clearance(&scene, &tool, &line, opts).unwrap();
        assert!(result.evaluations <= max_evaluations);
        result
    };
    let pass = check(0., 4096);
    assert!(matches!(pass.status, SweepStatus::Clear), "{pass:?}");
    assert!(pass.lower_bound >= 0.01);
    assert!(matches!(check(0., 4).status, SweepStatus::Unknown { .. }));
    assert!(!matches!(check(0.003, 4096).status, SweepStatus::Clear));
}

#[test]
fn straight_sweep_retries_a_resolvable_gap_but_keeps_roundoff_unresolved() {
    // The radius-2 shank runs parallel to a wall with a 0.125 mm gap.
    let wall = box_mesh(Point3::new(-1., 2.125, 9.), Point3::new(1., 4., 12.));
    let mut scene = ClearanceScene::new();
    scene.add_part("wall", &wall, 0., 0.).unwrap();
    let tool = stepped_tool(1.);
    let line = LinearMove::new(at(-0.12, 0., 0.), at(0.12, 0., 0.), &tool).unwrap();
    let options = SweepOptions {
        tolerance: 0.25,
        required_margin: 0.125_f64.next_down(),
        max_evaluations: 9,
    };
    let checker = ClearanceChecker::new(&scene, &tool, options).unwrap();
    // The endpoints and midpoint finish the first sweep. An extra bit of
    // sampled clearance must not turn into a new distance tolerance.
    let coarse = checker
        .swept_clearance(
            &line,
            SweepOptions {
                max_evaluations: 3,
                ..options
            },
        )
        .unwrap();
    assert!(matches!(coarse.status, SweepStatus::Unknown { .. }));
    assert!(coarse.min_sampled > options.required_margin);
    assert!(coarse.lower_bound < options.required_margin);
    assert_eq!(checker.swept_clearance(&line, options).unwrap(), coarse);
    assert_eq!(
        checker.swept_clearance_status(&line, options).unwrap(),
        coarse
    );

    let resolvable = SweepOptions {
        required_margin: 0.125 - 0.000125,
        max_evaluations: 4096,
        ..options
    };
    let clear = checker.swept_clearance(&line, resolvable).unwrap();
    assert!(matches!(clear.status, SweepStatus::Clear), "{clear:?}");
    assert!(clear.lower_bound >= resolvable.required_margin);
}

#[test]
fn triangle_refinement_keeps_the_roundoff_allowance_at_unattainable_precision() {
    // An X-axis assembly at eight times scale has a radius-16 shank and
    // a 1 mm gap. Ask for more precision than the triangle can supply.
    let wall = box_mesh(Point3::new(72., -8., 17.), Point3::new(96., 8., 32.));
    let tool = stepped_tool(8.);
    let pose = ToolPose {
        tip: Point3::ZERO,
        axis: Unit3::X,
    };
    // A real gap clears. A positive witness inside the numerical error
    // bound stays unresolved, and a shortfall still has a negative witness.
    for (required, clear) in [(0.999, true), (1.0 - 1e-12, false), (1.001, false)] {
        let mut scene = ClearanceScene::new();
        scene
            .add_mesh("clamp", ObstacleKind::Fixture, &wall, required)
            .unwrap();
        let (work, report) =
            super::profile::profile(|| clearance(&scene, &tool, pose, f64::EPSILON).unwrap());
        let margin = 1.0 - required;
        assert!((report.min_margin - margin).abs() < 1e-12, "{report:?}");
        assert!(report.lower_bound <= margin, "{report:?}");
        assert_eq!(report.ok, clear, "{report:?}");
        assert!(
            work.triangles > 0 && work.cells < 1_000,
            "{} cells",
            work.cells
        );
    }
}
