#[path = "../src/clearance/test_support/mod.rs"]
mod clearance_support;

use std::{f64::consts::FRAC_PI_2, time::Instant};

use chipwise_contact::{
    AccessibilityOptions, ClearanceScene, ObstacleKind, ToolPose, accessibility, clearance,
    clearance::{AccessMap, AccessPoint, AccessStatus, MapOptions, accessibility_map},
    hemisphere,
};
use chipwise_cutter::{Assembly, ComponentKind, Cutter, CutterShape, SegmentRole};
use chipwise_geom::{Point3, Unit3, Vec3};
use clearance_support::{assembly, box_mesh, fixture, floor, open_tube, part, pocket, with_holder};

fn samples(vertices: [Unit3; 3]) -> impl Iterator<Item = Unit3> {
    const STEPS: u32 = 8;
    (0..=STEPS).flat_map(move |u| {
        (0..=STEPS - u).map(move |v| {
            let direction = vertices[0].get() * f64::from(u)
                + vertices[1].get() * f64::from(v)
                + vertices[2].get() * f64::from(STEPS - u - v);
            Unit3::new(direction).unwrap()
        })
    })
}

fn check_cells(
    scene: &ClearanceScene<'_>,
    tool: &Assembly,
    point: AccessPoint,
    options: MapOptions,
) -> (AccessMap, [usize; 4]) {
    let map = accessibility_map(scene, tool, &[point], &options)
        .unwrap()
        .remove(0);
    let mut counts = [0; 4];
    let exact_options = AccessibilityOptions {
        offset: point.tip_offset.unwrap_or_default(),
        tolerance: options.tolerance,
    };
    let test = |directions: &[Unit3]| {
        accessibility(scene, tool, point.point, directions, exact_options).unwrap()
    };
    for cell in &map.cells {
        match &cell.status {
            AccessStatus::Clear { min_margin } => {
                assert!(*min_margin >= 0.0);
                let directions: Vec<_> = samples(cell.vertices).collect();
                for sample in test(&directions) {
                    assert!(cell.contains(sample.dir));
                    assert!(sample.ok, "{}: {sample:?}", cell.id.raw());
                    if point.normal.angle_to(&sample.dir) <= options.max_angle {
                        assert!(map.certified_margin(sample.dir).is_some());
                    }
                    counts[0] += 1;
                }
            }
            AccessStatus::Blocked { witness } => {
                let exact = test(&[cell.center]).remove(0);
                let penetration = if witness.obstacle_kind == ObstacleKind::Part
                    && witness.surface_class == SegmentRole::Cutting
                {
                    options.tolerance
                } else {
                    0.0
                };
                assert!(!exact.ok, "false blocked witness {witness:?}: {exact:?}");
                assert!(witness.margin < -penetration);
                counts[1] += 1;
            }
            AccessStatus::Unknown => {
                assert!(cell.radius <= options.resolution);
                counts[2] += 1;
            }
        }
    }
    let directions = hemisphere(point.normal, options.max_angle, 401).unwrap();
    for sample in test(&directions) {
        if map.certified_margin(sample.dir).is_some() {
            assert!(sample.ok, "unverified map direction: {sample:?}");
            counts[3] += 1;
        }
    }
    (map, counts)
}

#[test]
fn adaptive_maps_match_dense_clearance_queries() {
    let pocket = pocket();
    let tool = assembly(
        Cutter::new(CutterShape::Ball { diameter: 1.0 }, 0.5).unwrap(),
        9.0,
        0.6,
    );
    let options = MapOptions {
        max_angle: 35.0_f64.to_radians(),
        resolution: 3.0_f64.to_radians(),
        ..MapOptions::default()
    };
    let point = AccessPoint {
        point: Point3::ZERO,
        normal: Unit3::Z,
        tip_offset: None,
    };
    let (map, counts) = check_cells(&part(&pocket, 0.0), &tool, point, options);
    assert!(
        counts[0] > 0 && counts[1] > 0 && counts[2] > 0,
        "{counts:?}"
    );
    assert!(map.counters.cells_pruned > 0 && map.counters.cells_refined > 0);
    assert!(map.certified_margin(Unit3::NEG_Z).is_none());
    let open = open_tube();
    let small_tool = assembly(
        Cutter::new(CutterShape::Ball { diameter: 0.3 }, 0.35).unwrap(),
        0.5,
        0.3,
    );
    let shifted = AccessPoint {
        point: Point3::new(0.5, 0.0, 2.0),
        tip_offset: Some(Vec3::Z * 0.05),
        ..point
    };
    let (open_map, open_counts) = check_cells(&fixture(&open), &small_tool, shifted, options);
    assert!(open_counts[0] > 0, "{open_counts:?}");
    println!(
        "pocket dense/blocked/unknown/brute: {counts:?}, counters: {:?}",
        map.counters
    );
    println!(
        "open tube dense/blocked/unknown/brute: {open_counts:?}, counters: {:?}",
        open_map.counters
    );
}

#[test]
fn holder_omission_and_unknown_clear_mutations_fail() {
    let obstruction = box_mesh(Point3::new(1.2, -2.0, 6.1), Point3::new(2.2, 2.0, 7.2));
    let scene = fixture(&obstruction);
    let tool = with_holder();
    let bare_tool = assembly(tool.cutter().clone(), 6.0, 1.4);
    let options = MapOptions {
        max_angle: FRAC_PI_2,
        resolution: 12.0_f64.to_radians(),
        ..MapOptions::default()
    };
    let point = AccessPoint {
        point: Point3::ZERO,
        normal: Unit3::Z,
        tip_offset: None,
    };
    let baseline = accessibility_map(&scene, &tool, &[point], &options)
        .unwrap()
        .remove(0);
    let omitted = accessibility_map(&scene, &bare_tool, &[point], &options)
        .unwrap()
        .remove(0);
    assert!(omitted.certified_margin(Unit3::Z).is_some());
    assert!(baseline.certified_margin(Unit3::Z).is_none());
    let exact = clearance(
        &scene,
        &tool,
        ToolPose {
            tip: point.point,
            axis: Unit3::Z,
        },
        options.tolerance,
    )
    .unwrap();
    assert!(!exact.ok);
    assert_eq!(exact.worst.unwrap().tool_component, ComponentKind::Holder);

    let unknown_collision = baseline
        .cells
        .iter()
        .filter(|cell| cell.status == AccessStatus::Unknown)
        .flat_map(|cell| samples(cell.vertices))
        .filter(|direction| point.normal.angle_to(direction) <= options.max_angle)
        .find(|&axis| {
            let pose = ToolPose {
                tip: point.point,
                axis,
            };
            let report = clearance(&scene, &tool, pose, options.tolerance).unwrap();
            report.min_margin < 0.0 && baseline.certified_margin(axis).is_none()
        });
    assert!(
        unknown_collision.is_some(),
        "the Unknown-as-Clear mutation must accept a witnessed collision"
    );
}

#[test]
fn batch_reuse_and_thread_counts_are_deterministic() {
    let slab = floor();
    let scene = part(&slab, 0.0);
    let tool = with_holder();
    let points: Vec<_> = (0..48)
        .map(|i| AccessPoint {
            point: Point3::new(f64::from(i) / 100.0, 0.0, 0.0),
            normal: Unit3::Z,
            tip_offset: Some(Vec3::Z * 2.0),
        })
        .collect();
    let options = MapOptions {
        max_angle: 30.0_f64.to_radians(),
        ..MapOptions::default()
    };
    let run = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| accessibility_map(&scene, &tool, &points, &options).unwrap())
    };
    let serial = run(1);
    assert!(serial.iter().any(|map| map.counters.cells_reused > 0));
    assert_eq!(serial, run(4));
    assert_eq!(
        serde_json::to_vec(&serial).unwrap(),
        serde_json::to_vec(&run(4)).unwrap()
    );
}

#[test]
fn invalid_options_and_points_report_locations() {
    let scene = ClearanceScene::new();
    let tool = with_holder();
    let point = AccessPoint {
        point: Point3::X,
        normal: Unit3::X,
        tip_offset: None,
    };
    let invalid = MapOptions {
        resolution: 0.0,
        ..MapOptions::default()
    };
    let error = accessibility_map(&scene, &tool, &[point], &invalid).unwrap_err();
    assert!(
        matches!(error, chipwise_contact::ContactError::Clearance { location, .. } if location == point.point)
    );
    let invalid = AccessPoint {
        tip_offset: Some(Vec3::splat(f64::NAN)),
        ..point
    };
    let error =
        accessibility_map(&scene, &tool, &[point, invalid], &MapOptions::default()).unwrap_err();
    assert!(
        matches!(error, chipwise_contact::ContactError::Clearance { location, .. } if location == invalid.point)
    );

    let exact = MapOptions {
        max_angle: 0.0,
        ..MapOptions::default()
    };
    let map = accessibility_map(&scene, &tool, &[point], &exact)
        .unwrap()
        .remove(0);
    assert_eq!(map.certified_margin(Unit3::X), Some(f64::INFINITY));
    assert!(map.certified_margin(Unit3::Z).is_none());
}

#[test]
fn one_thousand_points_at_two_degrees_plan_budget() {
    let slab = floor();
    let scene = part(&slab, 0.0);
    let tool = with_holder();
    let points: Vec<_> = (0..1000)
        .map(|i| AccessPoint {
            point: Point3::new(
                f64::from(i % 40) * 0.15 - 3.0,
                f64::from(i / 40) * 0.2 - 2.5,
                0.0,
            ),
            normal: Unit3::Z,
            tip_offset: Some(Vec3::Z * 2.0),
        })
        .collect();
    let options = MapOptions {
        max_angle: 40.0_f64.to_radians(),
        ..MapOptions::default()
    };
    let start = Instant::now();
    let maps = accessibility_map(&scene, &tool, &points, &options).unwrap();
    let elapsed = start.elapsed();
    let counts = maps
        .iter()
        .fold([0; 4], |[tested, refined, pruned, reused], map| {
            assert!(map.certified_margin(Unit3::Z).is_some());
            let c = map.counters;
            [
                tested + c.cells_tested,
                refined + c.cells_refined,
                pruned + c.cells_pruned,
                reused + c.cells_reused,
            ]
        });
    println!("1,000-point 2° map: {elapsed:?}, tested/refined/pruned/reused = {counts:?}");
    if std::env::var("CHIPWISE_ENFORCE_PLAN_BUDGET").as_deref() == Ok("1") {
        assert!(
            elapsed.as_secs_f64() < 1.0,
            "1,000-point map took {elapsed:?}"
        );
    }
}
