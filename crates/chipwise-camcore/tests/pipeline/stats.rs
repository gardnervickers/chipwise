use super::*;
use chipwise_camcore::{
    link::{LinkOptions, StandardLinker},
    pipeline::{
        Linker, PlanOptions, PlanStats, Projection, SmoothingOptions, plan_with_stats,
        resolve_with_stats,
    },
    select::{Avoid, AvoidGeometry, Boundary, BoundaryGeometry, Selection, ToolContainment},
};
use chipwise_geom::{Point2, plane2d::Region2};
use rayon::ThreadPoolBuilder;

#[test]
fn default_selection_performs_zero_selection_work() {
    let (part, assembly, chart, pattern) = (flat_part(), ball(), chart(), linear_guide());
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let job = op(&chart, &pattern, &ChartNormal);
    let admissible = Admissible::Single(Unit3::Z);
    let mut environment = env(&bvh, &scene, &assembly, &admissible);
    let standard = StandardLinker::new(LinkOptions::default(), None);
    let empty = Selection::default();
    let attached = job.with_selection(&empty);
    for job in [&job, &attached.as_input()] {
        for linker in [&DirectRetractLinker as &dyn Linker, &standard] {
            let (path, stats) =
                plan_with_stats(job, &mut environment, linker, &PlanOptions::default()).unwrap();
            assert_eq!(path, plan(job, &mut environment, linker).unwrap());
            let work = stats.work;
            assert!(work.guide_samples > 2);
            assert!(work.swept_checks + work.bounded_path_checks > 0);
            assert_eq!(work.selection_derivations, 0);
            assert_eq!(work.selection_pose_checks, 0);
            assert_eq!(work.selection_chord_checks, 0);
            assert_eq!(work.avoid_pose_checks, 0);
            assert_eq!(work.avoid_swept_checks, 0);
            assert_eq!(work.avoid_scenes, 0);
        }
    }
}

#[test]
fn check_only_prefetch_preserves_selection_avoid_diagnostics_and_work() {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let admissible = Admissible::Single(Unit3::Z);
    let pattern = guide(&[Point3::new(-4.0, 0.0, 0.0), Point3::new(4.0, 0.0, 0.0)]);
    let policy = Fixed(Unit3::Z);
    let mut job = op(&chart, &pattern, &policy);
    job.projection = Projection::CheckOnly;
    let keepout = |x| Avoid {
        name: "check-only keepout".into(),
        geometry: AvoidGeometry::Volume(box_mesh(
            Point3::new(x - 0.25, -0.25, 0.1),
            Point3::new(x + 0.25, 0.25, 0.8),
        )),
        clearance: 0.05,
    };
    let mut selection = Selection {
        containment: vec![Boundary {
            geometry: BoundaryGeometry::Chart(
                Region2::rectangle(Point2::new(-2.0, -1.0), Point2::new(2.0, 1.0))
                    .unwrap()
                    .components()[0]
                    .outer
                    .clone(),
            ),
            tool: ToolContainment::Center,
            offset: 0.0,
        }],
        avoid: vec![keepout(12.0)],
        ..Selection::default()
    };
    let run = |threads, job: &OpInput<'_>, selection: &Selection| {
        ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                let mut environment = env(&bvh, &scene, &assembly, &admissible);
                let job = job.with_selection(selection);
                let linker = StandardLinker::new(LinkOptions::default(), None);
                plan_with_stats(
                    &job.as_input(),
                    &mut environment,
                    &linker,
                    &PlanOptions::default(),
                )
            })
    };
    let (serial, serial_stats) = run(1, &job, &selection).unwrap();
    let (parallel, parallel_stats) = run(4, &job, &selection).unwrap();
    assert_eq!(
        serde_json::to_vec(&serial).unwrap(),
        serde_json::to_vec(&parallel).unwrap()
    );
    let work = parallel_stats.work;
    assert_eq!(serial_stats.work, work);
    assert!(work.guide_samples >= 8);
    assert_eq!(work.selection_pose_checks, work.guide_samples);
    assert!(work.selection_pose_checks > work.pose_gouge_checks);
    assert!(work.selection_chord_checks > 0);
    assert!(work.avoid_pose_checks > 0);
    assert!(work.avoid_swept_checks > 0);

    selection.avoid = vec![keepout(0.0)];
    let serial = run(1, &job, &selection).unwrap_err();
    let parallel = run(4, &job, &selection).unwrap_err();
    assert_eq!(serial.stage, Stage::Clearance);
    assert!(serial.to_string().contains("check-only keepout"));
    assert_eq!(serial, parallel);

    job.collision_response = CollisionResponse::Trim;
    let (serial, serial_stats) = run(1, &job, &selection).unwrap();
    let (parallel, parallel_stats) = run(4, &job, &selection).unwrap();
    assert_eq!(
        serde_json::to_vec(&serial).unwrap(),
        serde_json::to_vec(&parallel).unwrap()
    );
    assert_eq!(serial_stats.work, parallel_stats.work);
    assert!(parallel_stats.work.avoid_swept_checks > 0);
}

#[test]
fn plan_work_is_repeatable_across_thread_counts_and_caches_regions_by_level() {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let admissible = Admissible::Single(Unit3::Z);
    let pattern = Passes(
        [(-2.0, -1.0), (-1.0, -1.0), (1.0, -2.0), (2.0, -2.0)]
            .into_iter()
            .enumerate()
            .map(|(index, (y, depth))| Pass::Guide {
                projection: None,
                info: PassInfo::cut(index as u32, depth),
                path: Polyline3::new(vec![
                    Point3::new(-2.0, y, depth),
                    Point3::new(2.0, y, depth),
                ])
                .unwrap(),
            })
            .collect(),
    );
    let job = op(&chart, &pattern, &ChartNormal);
    let selection = Selection {
        containment: vec![Boundary {
            geometry: BoundaryGeometry::Chart(
                Region2::rectangle(Point2::new(-4.0, -3.0), Point2::new(4.0, 3.0))
                    .unwrap()
                    .components()[0]
                    .outer
                    .clone(),
            ),
            tool: ToolContainment::Center,
            offset: 0.0,
        }],
        height: Some((-0.05, 0.05)),
        avoid: vec![Avoid {
            name: "external keep-out".into(),
            geometry: AvoidGeometry::Volume(box_mesh(
                Point3::new(12.0, -1.0, 0.0),
                Point3::new(13.0, 1.0, 2.0),
            )),
            clearance: 0.1,
        }],
        ..Selection::default()
    };
    let selected = job.with_selection(&selection);
    let job = selected.as_input();
    let options = PlanOptions {
        smoothing: Some(SmoothingOptions {
            max_turn_per_mm: 0.2,
        }),
        ..PlanOptions::default()
    };
    let standard = StandardLinker::new(LinkOptions::default(), None);
    for linker in [&DirectRetractLinker as &dyn Linker, &standard] {
        let run = |threads| {
            ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap()
                .install(|| {
                    let mut environment = env(&bvh, &scene, &assembly, &admissible);
                    plan_with_stats(&job, &mut environment, linker, &options).unwrap()
                })
        };
        let (path, stats) = run(1);
        for (other, measured) in [run(4), run(4)] {
            assert_eq!(path, other);
            assert_eq!(stats.work, measured.work);
        }
        let work = stats.work;
        assert_eq!(work.passes, 4);
        assert_eq!(work.selection_derivations, 2);
        assert_eq!(work.avoid_scenes, 2);
        assert!(work.guide_samples > work.passes);
        assert!(work.axis_policy_queries > 0);
        assert!(work.locate_calls > 0);
        assert!(work.pose_gouge_checks > 0);
        assert!(work.pose_clearance_checks > 0);
        assert!(work.swept_checks > 0);
        assert!(work.sweep_evaluations > 0);
        assert!(work.smoothing_iterations > 0);
        assert!(work.smoothing_rate_passes > 0);
        assert!(work.link_candidates_tried > 0);
        assert!(work.selection_pose_checks > 0);
        assert!(work.selection_chord_checks > 0);
        assert!(work.avoid_pose_checks > 0);
        assert!(work.avoid_swept_checks > 0);
        let encoded = serde_json::to_vec(&stats).unwrap();
        let decoded: PlanStats = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded.work, work);
    }
    let environment = env(&bvh, &scene, &assembly, &admissible);
    let (_, stats) = resolve_with_stats(&job, &environment, &options).unwrap();
    assert_eq!(stats.work.selection_derivations, 2);
    assert_eq!(stats.work.avoid_scenes, 1);
    assert_eq!(stats.work.link_candidates_tried, 0);
    assert_eq!(stats.timings.linking_ms, 0.0);
    assert_eq!(stats.timings.validation_ms, 0.0);
}

/// Resolves `job` once serially and twice on four workers, requiring the
/// same pieces, poses, axes, splits and work counts from every run.
fn resolve_at_thread_counts<'a>(
    job: &OpInput<'_>,
    bvh: &'a Bvh<'a>,
    scene: &'a ClearanceScene<'a>,
    assembly: &'a Assembly,
    admissible: &'a Admissible,
) -> ResolvedOperation {
    let run = |threads| {
        ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                let environment = env(bvh, scene, assembly, admissible);
                resolve_with_stats(job, &environment, &PlanOptions::default()).unwrap()
            })
    };
    let (resolved, stats) = run(1);
    for (other, measured) in [run(4), run(4)] {
        assert_eq!(resolved, other);
        assert_eq!(stats.work, measured.work);
    }
    let work = stats.work;
    assert!(work.guide_samples > work.passes);
    assert!(work.axis_policy_queries > 0);
    assert!(work.locate_calls > 0);
    assert_eq!(work.link_candidates_tried, 0);
    let ids: Vec<_> = resolved.passes.iter().map(|piece| piece.info.id).collect();
    assert!(ids.windows(2).all(|pair| pair[0] <= pair[1]), "{ids:?}");
    assert_eq!(ids.first(), Some(&0));
    assert_eq!(ids.last().map(|&id| id as usize + 1), Some(work.passes));
    for piece in &resolved.passes {
        let parameters = piece.guide_parameters.as_ref().unwrap();
        assert_eq!(parameters.len(), piece.samples.len());
        assert!(parameters.windows(2).all(|pair| pair[0] < pair[1]));
    }
    resolved
}

/// One straight guide along X at depth -1 per `ys` entry, numbered in order.
fn rows(ys: &[f64]) -> Passes {
    Passes(
        ys.iter()
            .enumerate()
            .map(|(index, &y)| Pass::Guide {
                projection: None,
                info: PassInfo::cut(index as u32, -1.0),
                path: Polyline3::new(vec![Point3::new(-4.0, y, -1.0), Point3::new(4.0, y, -1.0)])
                    .unwrap(),
            })
            .collect(),
    )
}

#[test]
fn step_splits_are_identical_across_thread_counts() {
    // Every row climbs the step riser and splits at the height jump.
    let (part, chart, pattern) = (step_part(), chart(), rows(&[-2.0, 0.0, 2.0]));
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let cutter = assembly(CutterShape::Flat { diameter: 1.0 });
    let fixed = Fixed(Unit3::Z);
    let job = op(&chart, &pattern, &fixed);
    let resolved = resolve_at_thread_counts(&job, &bvh, &scene, &cutter, &Admissible::All);
    for id in 0..3 {
        assert!(
            resolved.passes.iter().any(|piece| piece.info.id == id
                && piece.split_after == Some(SplitReason::ContactTransition { height_jump: true })),
            "row {id} has no height-jump split"
        );
    }
    for sample in resolved.passes.iter().flat_map(|piece| &piece.samples) {
        assert_eq!(sample.axis, Unit3::Z);
    }
}

#[test]
fn projected_fixture_trims_are_identical_across_thread_counts() {
    // A projected, tilted axis on every sample; the jaw trims only the row
    // through it.
    let (part, cutter, chart, pattern) = (flat_part(), ball(), chart(), rows(&[-3.0, 0.0]));
    let jaw = box_mesh(Point3::new(-0.5, 0.25, 0.0), Point3::new(0.5, 2.5, 1.5));
    let (bvh, mut scene) = (Bvh::new(&part), scene(&part));
    scene
        .add_mesh("vise jaw", ObstacleKind::Fixture, &jaw, 0.0)
        .unwrap();
    let tilt: f64 = 0.2;
    let axis = Unit3::new(Vec3::new(0.0, tilt.sin(), tilt.cos())).unwrap();
    let admissible = Admissible::Single(axis);
    let mut job = op(&chart, &pattern, &ChartNormal);
    job.collision_response = CollisionResponse::Trim;
    let resolved = resolve_at_thread_counts(&job, &bvh, &scene, &cutter, &admissible);
    assert!((resolved.max_projection_error_rad - tilt).abs() < 1e-12);
    let pieces = |id| {
        resolved
            .passes
            .iter()
            .filter(move |piece| piece.info.id == id)
            .collect::<Vec<_>>()
    };
    let beside = pieces(0);
    let [clear] = beside.as_slice() else {
        panic!("the row beside the jaw must stay whole");
    };
    assert_eq!((clear.split_before, clear.split_after), (None, None));
    let trimmed = pieces(1);
    assert!(trimmed.len() >= 2, "{} pieces", trimmed.len());
    assert!(
        trimmed
            .iter()
            .any(|piece| piece.split_after == Some(SplitReason::PoseCollision))
    );
    for sample in resolved.passes.iter().flat_map(|piece| &piece.samples) {
        assert_eq!(sample.axis, axis);
        assert!(
            sample.tip.x.abs() > 0.5 || sample.tip.y < -2.0,
            "{sample:?}"
        );
    }
}
