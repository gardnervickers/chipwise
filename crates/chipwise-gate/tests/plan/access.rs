use std::{collections::BTreeSet, time::Instant};

use chipwise_camcheck::{Case, Fixture};
use chipwise_camcore::{
    axis::{Accessible, AccessibleOptions, AxisPolicy, LeadLean},
    chart::PlaneChart,
    link::ClearanceChoice,
    pattern::TraceCurve,
    pipeline::Projection,
};
use chipwise_contact::{
    ClearanceScene, ObstacleKind,
    clearance::{
        AccessMap, AccessPoint, AccessStatus, AccessibilityOptions, Contact, MapOptions,
        accessibility, accessibility_map, hemisphere,
    },
};
use chipwise_cutter::{Assembly, SegmentRole};
use chipwise_dexel::stock::StockShape;
use chipwise_gate::{GateRun, Slice};
use chipwise_geom::{
    FaceId, FaceInfo, MeshBuildOptions, Point2, Point3, Polyline2, Rigid, SurfaceHint, TriMesh,
    Unit3, Vec3, glam::DQuat,
};
use chipwise_kinematics::{Admissible, Setup, profiles};
use chipwise_toolpath::{Clearance, Span};
use chipwise_tools::{Holder, HolderSegment, ToolKind};
use serde_json::{Value, json};

use super::{coupon_case, cut_spans, operation, stock_entry, tool};

const BASELINE: &str =
    include_str!("../../../../cam/acceptance/metrics/access/strategy.fast.baseline.json");
const MOLD: &str = include_str!("../fixtures/mold-mesh/mold-mesh.json");

fn scene_for(case: &Case) -> ClearanceScene<'_> {
    let mut scene = ClearanceScene::new();
    scene.add_part("part", &case.part, 0.0, 0.0).unwrap();
    for fixture in &case.fixtures {
        scene
            .add_mesh(&fixture.name, ObstacleKind::Fixture, &fixture.mesh, 0.0)
            .unwrap();
    }
    scene
}

fn mold() -> Case {
    let data: Value = serde_json::from_str(MOLD).unwrap();
    let coordinates: Vec<f64> = serde_json::from_value(data["positions"].clone()).unwrap();
    let indices: Vec<u32> = serde_json::from_value(data["indices"].clone()).unwrap();
    let (positions, []) = coordinates.as_chunks::<3>() else {
        panic!("mold positions")
    };
    let (triangles, []) = indices.as_chunks::<3>() else {
        panic!("mold triangles")
    };
    let id = FaceId(0);
    let mesh = TriMesh::new(
        positions.iter().copied().map(Point3::from_array).collect(),
        triangles.to_vec(),
        vec![id; triangles.len()],
        vec![FaceInfo {
            id,
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions {
            weld_tolerance_mm: Some(0.0),
            drop_degenerate: true,
        },
    )
    .unwrap();
    let bounds = mesh.bounds();
    let mut case = Case::from_mesh(
        "sample/mold",
        "Mold STEP mesh fixture",
        mesh,
        StockShape::Box {
            min: bounds.min.to_array(),
            max: bounds.max.to_array(),
        },
    );
    case.tools.push(tool(ToolKind::BallEndmill, 2.0, 5.0));
    case
}

fn directions_in_cell(vertices: [Unit3; 3]) -> impl Iterator<Item = Unit3> {
    const STEPS: u32 = 6;
    (0..=STEPS).flat_map(move |a| {
        (0..=STEPS - a).map(move |b| {
            Unit3::new(
                vertices[0].get() * f64::from(a)
                    + vertices[1].get() * f64::from(b)
                    + vertices[2].get() * f64::from(STEPS - a - b),
            )
            .unwrap()
        })
    })
}

fn verify_witness(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    point: AccessPoint,
    axis: Unit3,
    tolerance: f64,
    witness: &Contact,
) {
    let obstacle = scene
        .obstacles()
        .find(|obstacle| obstacle.name == witness.obstacle_name)
        .unwrap();
    let cutting_part =
        obstacle.kind == ObstacleKind::Part && witness.surface_class == SegmentRole::Cutting;
    let threshold = if cutting_part {
        obstacle.allowance - tolerance
    } else {
        obstacle.required_clearance
    };
    assert!(
        witness.distance < threshold,
        "non-violating witness {witness:?}"
    );
    let ball_radius = assembly.cutter().profile().max_radius() + tolerance;
    let tip = point.point + point.tip_offset.unwrap_or_default();
    let tool_distance = |point: Point3| {
        let offset = point - tip;
        let z = offset.dot(axis.get());
        let r = (offset - z * axis.get()).length();
        assembly.profile().signed_distance(r, z).unwrap()
    };
    if witness.buried {
        let probe = witness.witness_tool_point;
        assert!(obstacle.source.contains(probe));
        assert!(tool_distance(probe) < 1e-8);
        let boundary = obstacle.source.nearest_boundary(probe).unwrap().point;
        assert!(-probe.distance(boundary) < threshold);
        if cutting_part {
            assert!(ball_radius - probe.distance(point.point) < threshold);
        }
    } else {
        let boundary = witness.witness_part_point;
        let nearest = obstacle.source.nearest_boundary(boundary).unwrap().point;
        assert!(
            nearest.distance(boundary) < 1e-8,
            "off-boundary witness {witness:?}"
        );
        assert!(tool_distance(boundary) < threshold);
        if cutting_part {
            assert!(boundary.distance(point.point) >= ball_radius - 1e-8);
        }
    }
}

fn compare_to_point_queries(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    map: &AccessMap,
    options: MapOptions,
) -> Value {
    let exact_options = AccessibilityOptions {
        offset: map.point.tip_offset.unwrap_or_default(),
        tolerance: options.tolerance,
    };
    let mut inside_clear = Vec::new();
    let mut blocked = Vec::new();
    let mut unknown = 0;
    for cell in &map.cells {
        match &cell.status {
            AccessStatus::Clear { .. } => inside_clear.extend(directions_in_cell(cell.vertices)),
            AccessStatus::Blocked { witness } => blocked.push((cell.center, witness)),
            AccessStatus::Unknown => unknown += 1,
        }
    }
    let mut unique = BTreeSet::new();
    inside_clear.retain(|axis| {
        unique.insert(
            axis.get()
                .to_array()
                .map(|coordinate| (coordinate * 1e12).round() as i64),
        )
    });
    let query = |directions: &[Unit3]| {
        accessibility(scene, assembly, map.point.point, directions, exact_options).unwrap()
    };
    for checked in query(&inside_clear) {
        assert!(
            checked.ok,
            "false Clear at {:?}: {checked:?}",
            map.point.point
        );
    }
    for (checked, (_, expected)) in
        query(&blocked.iter().map(|(axis, _)| *axis).collect::<Vec<_>>())
            .into_iter()
            .zip(&blocked)
    {
        assert!(
            !checked.ok,
            "false Blocked at {:?}: {checked:?}",
            map.point.point
        );
        verify_witness(
            scene,
            assembly,
            map.point,
            checked.dir,
            options.tolerance,
            expected,
        );
    }
    let brute = hemisphere(map.point.normal, options.max_angle, 257).unwrap();
    let mut certified_directions = 0;
    let mut exact_clear = 0;
    for checked in query(&brute) {
        exact_clear += usize::from(checked.ok);
        if map.certified_margin(checked.dir).is_some() {
            assert!(
                checked.ok,
                "false Clear for brute-force direction {checked:?}"
            );
            certified_directions += 1;
        }
    }
    json!({
        "clear_cell_directions": inside_clear.len(),
        "verified_blocked_witnesses": blocked.len(),
        "unknown_cells": unknown,
        "brute_force_certified": certified_directions,
        "brute_force_clear": exact_clear,
        "cells_tested": map.counters.cells_tested,
        "cells_pruned": map.counters.cells_pruned,
    })
}

/// Two points for the suite: a pocket floor, with clear and blocked cells,
/// and the blade's root, blocked by a freeform surface. A 0.02 mm map
/// tolerance keeps it to a second or two; the blade root's counts match the
/// release oracle's at 0.003 mm.
#[test]
fn access_maps_agree_with_dense_queries_on_the_pocket_and_the_blade_root() {
    check_access_maps(&["pocket", "blade-root"], 0.02, "fast");
}

#[test]
#[ignore = "release oracle: the pocket, the blade's root and its fully clear tip, and two points on the whole mold"]
fn access_maps_agree_with_dense_queries_on_pocket_blade_and_mold() {
    check_access_maps(
        &[
            "pocket",
            "blade-root",
            "blade-tip",
            "mold-flank",
            "mold-lip",
        ],
        MapOptions::default().tolerance,
        "differential",
    );
}

/// Build the access map at the named points and compare its cells with dense
/// point queries and with the pinned counts.
fn check_access_maps(names: &[&str], tolerance: f64, section: &str) {
    let baseline: Value = serde_json::from_str(BASELINE).unwrap();
    let pocket = coupon_case("coupon/pocket-box/flat6");
    let blade = coupon_case(chipwise_camcheck::coupon::blade::BLADE_CASE_ID);
    let mold = mold();
    let mold_top = mold.part.bounds().max.z;
    let mold_lip = (0..mold.part.triangles().len() as u32)
        .filter(|&i| {
            mold.part
                .triangle(i)
                .unwrap()
                .iter()
                .all(|point| point.z == mold_top)
                && mold.part.triangle_normal(i) == Some(Unit3::Z)
        })
        .max_by(|&a, &b| {
            mold.part
                .triangle_area(a)
                .unwrap()
                .total_cmp(&mold.part.triangle_area(b).unwrap())
        })
        .unwrap();
    let options = MapOptions {
        max_angle: 35.0_f64.to_radians(),
        resolution: 6.0_f64.to_radians(),
        tolerance,
    };
    for (name, case, triangle) in [
        (
            "pocket",
            &pocket,
            pocket.part.face_triangle_ranges(FaceId(3))[0].start,
        ),
        (
            "blade-root",
            &blade,
            blade.part.face_triangle_ranges(
                *blade.face_sets[chipwise_camcheck::coupon::blade::AIRFOIL_FACES[0]]
                    .first()
                    .unwrap(),
            )[0]
            .start,
        ),
        (
            "blade-tip",
            &blade,
            blade
                .part
                .face_triangle_ranges(*blade.face_sets["tip"].first().unwrap())[0]
                .start,
        ),
        ("mold-flank", &mold, 36),
        ("mold-lip", &mold, mold_lip),
    ]
    .into_iter()
    .filter(|(name, ..)| names.contains(name))
    {
        let scene = scene_for(case);
        let assembly = case.tools[0].assembly().unwrap();
        let [a, b, c] = case.part.triangle(triangle).unwrap();
        let normal = case.part.triangle_normal(triangle).unwrap();
        let points = [AccessPoint {
            point: (a + b + c) / 3.0,
            normal,
            tip_offset: Some(normal.get() * 3.0),
        }];
        let start = Instant::now();
        let maps = accessibility_map(&scene, &assembly, &points, &options).unwrap();
        let map_seconds = start.elapsed().as_secs_f64();
        let counts = compare_to_point_queries(&scene, &assembly, &maps[0], options);
        println!(
            "{name}: {counts:?}, map {map_seconds:.6} s, with queries {:.6} s",
            start.elapsed().as_secs_f64()
        );
        assert!(counts["brute_force_certified"].as_u64().unwrap() > 0);
        if matches!(name, "blade-root" | "mold-flank") {
            assert!(counts["verified_blocked_witnesses"].as_u64().unwrap() > 0);
        } else if matches!(name, "pocket" | "blade-tip") {
            assert!(counts["clear_cell_directions"].as_u64().unwrap() > 0);
        }
        assert_eq!(baseline[section][name], counts, "{name}");
    }
}

const TURN_PER_MM: f64 = 0.12;

fn recessed_pass() -> Case {
    let min = Point3::new(-2.0, -0.9, -1.0);
    let max = Point3::new(2.0, 0.9, 0.0);
    let mut case = Case::from_mesh(
        "gate/access-recess",
        "Recessed floor with a raised lip near the holder",
        Fixture::box_from_bounds("floor", min, max).unwrap().mesh,
        StockShape::Box {
            min: min.to_array(),
            max: (max + Vec3::Z * 0.09).to_array(),
        },
    );
    case.face_sets.insert("floor".into(), [FaceId(1)].into());
    case.tolerance_mm = 0.045;
    let mut ball = tool(ToolKind::BallEndmill, 1.0, 2.0);
    ball.definition.stickout = Some(6.0);
    ball.holder = Some(Holder {
        id: "recess-holder".into(),
        name: "Recess holder".into(),
        segments: vec![HolderSegment {
            lower_diameter: 6.0,
            upper_diameter: 6.0,
            height: 2.0,
        }],
        ..Holder::default()
    });
    case.tools.push(ball);
    case
}

fn replay(
    case: &Case,
    axis: &dyn AxisPolicy,
    machine: &str,
    dialect: &str,
    assembly: Option<&Assembly>,
) -> GateRun {
    replay_dialects(case, axis, machine, &[dialect], assembly, false)
        .pop()
        .unwrap()
}

/// One plan on a machine, posted and replayed for each dialect. With `twice`
/// the first dialect's run is repeated and must post the same bytes.
fn replay_dialects(
    case: &Case,
    axis: &dyn AxisPolicy,
    machine: &str,
    dialects: &[&str],
    assembly: Option<&Assembly>,
    twice: bool,
) -> Vec<GateRun> {
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    let trace = TraceCurve::new(
        Polyline2::new(vec![Point2::new(-0.5, 0.0), Point2::new(0.5, 0.0)]).unwrap(),
        -0.2,
    );
    let mut op = operation(case, "access-recess", &chart, &trace, axis);
    op.projection = Projection::ToolAxis;
    op.allowance = 0.0;
    op.depth = -0.2;
    let slice = Slice {
        preparation: &[],
        case,
        operation: &op,
        machine,
        dialect: dialects[0],
        setup: Setup::default(),
        assembly,
        target_faces: &["floor".into()],
        spacing_mm: 0.08,
        link_options: {
            let mut policy = stock_entry();
            policy.clearance.surface = ClearanceChoice::Explicit(Clearance::Plane {
                point: Point3::Z * 11.0,
                normal: Unit3::Z,
            });
            policy.stock.margin = 0.05;
            policy
        },
    };
    let mut runs = GateRun::run_dialects(&slice, dialects);
    if twice {
        let first = runs.remove(0).repeat(&slice);
        runs.insert(0, first);
    }
    runs
}

#[test]
fn accessible_lead_lean_clearance_survives_posted_replay() {
    let baseline: Value = serde_json::from_str(BASELINE).unwrap();
    let open = recessed_pass();
    let mut cavity = open.clone();
    cavity.fixtures.push(
        Fixture::box_from_bounds(
            "raised lip",
            Point3::new(-3.0, 2.15, 5.0),
            Point3::new(3.0, 3.5, 8.2),
        )
        .unwrap(),
    );
    let primary = LeadLean {
        lead: 0.0,
        lean: 0.0,
    };
    let accessible = Accessible {
        primary: &primary,
        options: AccessibleOptions {
            map: MapOptions {
                max_angle: 30.0_f64.to_radians(),
                resolution: 4.0_f64.to_radians(),
                tolerance: 0.02,
            },
            max_turn_per_mm: TURN_PER_MM,
            ..AccessibleOptions::default()
        },
    };
    let machines = ["xyzac-table-table", "xyzbc-head-head"];
    let dialects = ["iso-tcp", "linuxcnc-tcp"];
    for machine in machines {
        let model = profiles::named(machine).unwrap();
        let mount = Setup::default();
        let check_axis = |axis: Unit3| {
            assert!(Admissible::project_for_machine(&model, &mount, axis).error_rad < 1e-10);
        };
        // The first machine's plan is also posted a second time.
        let runs = replay_dialects(
            &cavity,
            &accessible,
            machine,
            &dialects,
            None,
            machine == machines[0],
        );
        assert_eq!(runs.len(), dialects.len());
        for (dialect, run) in dialects.into_iter().zip(runs) {
            assert!(
                run.failure.is_none(),
                "{machine}/{dialect}: {:?}",
                run.failure
            );
            let metrics = run.metrics.unwrap();
            assert!(metrics.collisions.is_empty());
            assert_eq!(metrics.gouge_max_mm, 0.0);
            assert!(
                metrics
                    .joint_limit_margin
                    .is_some_and(|margin| margin >= 0.0)
            );
            let path = run.canonical.unwrap();
            let mut max_tilt = 0.0_f64;
            let mut max_turn = 0.0_f64;
            for span in cut_spans(&path) {
                match span {
                    Span::ConstantAxis { axis, .. } => {
                        check_axis(*axis);
                        max_tilt = max_tilt.max(axis.angle_to(&Unit3::Z))
                    }
                    Span::Simultaneous { samples, .. } => {
                        for sample in samples {
                            check_axis(sample.axis);
                            max_tilt = max_tilt.max(sample.axis.angle_to(&Unit3::Z));
                        }
                        for pair in samples.windows(2) {
                            let length = pair[0].tip.distance(pair[1].tip);
                            if length > 0.0 {
                                max_turn =
                                    max_turn.max(pair[0].axis.angle_to(&pair[1].axis) / length);
                            }
                        }
                    }
                    _ => panic!("unexpected cutting span"),
                }
            }
            assert!(max_tilt > 0.1 && max_turn <= TURN_PER_MM + 1e-9);
            let observed = json!({"collisions": metrics.collisions.len(), "gouge_mm": metrics.gouge_max_mm,
                "max_tilt_deg": (max_tilt.to_degrees()*1e6).round()/1e6,
                "max_turn_rad_per_mm": (max_turn*1e6).round()/1e6});
            println!("{machine}/{dialect}: {observed}");
            assert_eq!(baseline["posted"][machine][dialect], observed);
        }
    }

    let open_primary = LeadLean {
        lead: 8.0_f64.to_radians(),
        lean: 4.0_f64.to_radians(),
    };
    let open_accessible = Accessible {
        primary: &open_primary,
        options: accessible.options,
    };
    let with_wrapper = replay(&open, &open_accessible, machines[0], dialects[0], None);
    let without_wrapper = replay(&open, &open_primary, machines[0], dialects[0], None);
    assert!(with_wrapper.failure.is_none() && without_wrapper.failure.is_none());
    assert_eq!(with_wrapper.canonical, without_wrapper.canonical);
    assert_eq!(with_wrapper.posted_text, without_wrapper.posted_text);

    let mut holderless = cavity.tools[0].clone();
    holderless.holder = None;
    let run = replay(
        &cavity,
        &accessible,
        machines[0],
        dialects[0],
        Some(&holderless.assembly().unwrap()),
    );
    let collision = run
        .metrics
        .unwrap_or_else(|| panic!("holder mutation never made it to replay: {:?}", run.failure));
    assert!(
        collision
            .collisions
            .iter()
            .any(|event| event.fixture.as_deref() == Some("raised lip")),
        "{collision:?}"
    );
    println!(
        "holder omission detected in posted replay, {} collisions",
        collision.collisions.len()
    );
    assert_eq!(
        baseline["holder_omission_collisions"],
        json!(collision.collisions.len()),
    );
}
