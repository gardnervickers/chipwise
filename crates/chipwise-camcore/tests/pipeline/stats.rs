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
