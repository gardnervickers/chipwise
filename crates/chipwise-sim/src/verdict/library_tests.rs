use std::{collections::BTreeSet, f64::consts::TAU};

use chipwise_geom::array::{IDENTITY, Pose, add, scale, sub};
use chipwise_geom::{Point3, RemovalCylinder, Unit3, removal::RemovalVolumes};
use chipwise_tools::{
    BarrelGeometry, BarrelKind, Geometry, Holder, HolderSegment, ToolKind as LibraryKind,
};

use super::*;
use chipwise_cutter::CutterShape;
use chipwise_dexel::{
    stock::{CylinderGrid, PlaneGrid, planning},
    tool::Component,
};

const SHAPE: StockShape = StockShape::Box {
    min: [0.0; 3],
    max: [6.0, 4.0, 4.0],
};

fn cut(tool_axis: Point, from: Point, to: Point, op: usize, t0: f64) -> PoseMove {
    PoseMove {
        from: Pose {
            axis: tool_axis,
            tip: from,
        },
        to: Pose {
            axis: tool_axis,
            tip: to,
        },
        t0,
        t1: t0 + 2.0,
        line: 7 + op,
        tool: Some(1),
        op: Some(op),
        rapid: false,
    }
}

fn tools() -> BTreeMap<u32, Tool> {
    BTreeMap::from([(
        1,
        Tool::from_shape(1, CutterShape::Flat { diameter: 1.0 }, 6.0, 6.0, 1.0, &[]).unwrap(),
    )])
}

#[test]
fn repeated_cut_replay_preserves_dexel_snapshot() {
    use sha2::{Digest, Sha256};

    let mut moves: Vec<_> = (0..40)
        .map(|index| {
            let y = 0.5 + f64::from(index as u32) / 16.0;
            cut(
                [0.0, 0.0, 1.0],
                [0.25, y, 1.5],
                [5.75, y, 1.5],
                index,
                index as f64 * 2.0,
            )
        })
        .collect();
    moves.push(cut(
        [0.0, 0.6, 0.8],
        [3.75, 0.5, 2.5],
        [3.75, 3.5, 2.0],
        moves.len(),
        moves.len() as f64 * 2.0,
    ));
    let tool = tools();
    let settings = Settings {
        spacing: Some(0.0625),
        ..Settings::default()
    };
    let replay = simulate_poses(&moves, SHAPE, &tool, None, settings).unwrap();
    let mut hash = Sha256::new();
    let grid = replay.grid();
    for axis in 0..3 {
        let (u, v) = axes(axis);
        for slot in 0..grid.dims[u] * grid.dims[v] {
            hash.update((replay.runs(axis, slot).count() as u32).to_le_bytes());
            for interval in replay.runs(axis, slot) {
                hash.update(interval.range.low.to_bits().to_le_bytes());
                hash.update(interval.range.high.to_bits().to_le_bytes());
                hash.update(interval.source.to_le_bytes());
            }
        }
    }
    // Reference with ray-local coordinates and stable axial cap clipping.
    // Against the absolute-coordinate solver all 179,736 intervals kept
    // their order and source. Boundaries shifted by at most 2.45e-14 mm.
    assert_eq!(
        format!("{:x}", hash.finalize()),
        "badfb85237d8ef5dd13a6bddd90ef7d3c6b3ad6eaaf29ccd5e8ef7108a6e68c5"
    );
}

fn barrel() -> Tool {
    let definition = chipwise_tools::Tool {
        id: "tangent6".into(),
        kind: LibraryKind::BarrelEndmill,
        geometry: Geometry {
            diameter: Some(6.0),
            flute_length: Some(4.0),
            shank_diameter: Some(6.0),
            neck_diameter: Some(3.0),
            neck_length: Some(1.0),
            barrel: Some(BarrelGeometry {
                form: BarrelKind::Tangent,
                profile_radius: 10.0,
                contact_zone_length: 3.0,
                crown_height: Some(2.0),
            }),
            ..Geometry::default()
        },
        stickout: Some(8.0),
        ..chipwise_tools::Tool::default()
    };
    let holder = Holder {
        segments: vec![HolderSegment {
            lower_diameter: 4.0,
            upper_diameter: 8.0,
            height: 2.0,
        }],
        ..Holder::default()
    };
    let tool = Tool::from_definition(1, &definition, Some(&holder)).unwrap();
    // The replay wire profile carries the whole assembly, neck included.
    serde_json::from_str(&serde_json::to_string(&tool).unwrap()).unwrap()
}

#[test]
fn tilted_barrel_leaves_the_meridian_circle_in_native_stock() {
    let cos: f64 = 0.1;
    let sin = (1.0 - cos.powi(2)).sqrt();
    let axis = [sin, 0.0, cos];
    let radial = [cos, 0.0, -sin];
    // Put the center of the revolved meridian in the probe plane at (0, 10),
    // using the lower side of its radius-10 circle to finish the plane.
    let tip = add(sub([0.0, -1.0, 10.0], scale(axis, 2.0)), scale(radial, 7.0));
    let sim = simulate_poses(
        &[cut(axis, tip, add(tip, [0.0, 2.0, 0.0]), 0, 0.0)],
        StockShape::Box {
            min: [-0.75, -0.8, -0.25],
            max: [0.75, 0.8, 0.125],
        },
        &BTreeMap::from([(1, barrel())]),
        None,
        Settings {
            spacing: Some(0.04),
            ..Settings::default()
        },
    )
    .unwrap();
    assert!(sim.collisions.is_empty());
    let grid = sim.sampling_grid();
    for i in 0..grid.dims[0] {
        let x = grid.min[0] + (i as f64 + 0.5) * grid.pitch[0];
        let expected = 10.0 - (100.0 - x * x).sqrt();
        let mut ray = sim.dexel_intervals(2, [i, grid.dims[1] / 2]).unwrap();
        let [_, actual] = ray.next().unwrap();
        assert!(
            (expected - actual).abs() < 2e-8,
            "x={x}, {expected} vs {actual}"
        );
        assert!(ray.next().is_none());
    }
}

#[test]
fn barrel_assembly_replay_distinguishes_holder_taper_and_shank() {
    let tools = BTreeMap::from([(1, barrel())]);
    let movement = cut([0.0, 0.0, 1.0], [0.0; 3], [0.1, 0.0, 0.0], 0, 0.0);
    for (low, high, expected) in [
        (4.3, 4.7, None),
        (5.2, 5.7, Some(Component::Shank)),
        (8.1, 8.3, None),
        (9.6, 9.8, Some(Component::Holder)),
    ] {
        let sim = simulate_poses(
            &[movement],
            StockShape::Box {
                min: [2.5, -0.15, low],
                max: [2.75, 0.15, high],
            },
            &tools,
            None,
            Settings {
                spacing: Some(0.08),
                ..Settings::default()
            },
        )
        .unwrap();
        assert_eq!(sim.collisions.len(), usize::from(expected.is_some()));
        assert_eq!(
            sim.collisions.first().map(|collision| collision.component),
            expected
        );
    }
}

fn target_with_internal_cavity() -> PartMesh {
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    let mut faces = Vec::new();
    for (shell, (lo, hi)) in [
        ([0.0; 3], [6.0, 4.0, 4.0]),
        ([2.0, 1.0, 1.0], [4.0, 3.0, 3.0]),
    ]
    .into_iter()
    .enumerate()
    {
        positions.extend((0..8).map(|bits| {
            std::array::from_fn(|axis| {
                if bits & (1 << axis) == 0 {
                    lo[axis]
                } else {
                    hi[axis]
                }
            })
        }));
        for (index, mut triangle) in [
            [0, 2, 1],
            [1, 2, 3],
            [4, 5, 7],
            [4, 7, 6],
            [0, 4, 6],
            [0, 6, 2],
            [1, 3, 7],
            [1, 7, 5],
            [0, 1, 5],
            [0, 5, 4],
            [2, 6, 7],
            [2, 7, 3],
        ]
        .into_iter()
        .enumerate()
        {
            if shell == 1 {
                triangle.swap(1, 2);
            }
            triangles.push(triangle.map(|vertex| vertex + 8 * shell as u32));
            faces.push(6 * shell + index / 2);
        }
    }
    PartMesh::with_face_ids(positions, triangles, faces).unwrap()
}

#[test]
fn scoped_volumetric_excess_finds_hidden_material_and_subtracts_represented_cells() {
    let part = target_with_internal_cavity();
    let sim = simulate_poses(
        &[],
        SHAPE,
        &BTreeMap::new(),
        Some(&part),
        Settings {
            finish_tolerance: 0.01,
            ..Settings::default()
        },
    )
    .unwrap();
    // The highest dexel agrees with the top of the target although the cavity
    // beneath that surface is still completely filled.
    assert_eq!(sim.top_z([3.0, 2.0]), Some(4.0));
    let all = sim.leftover_where(|_, hit| hit.face >= 6);
    assert_eq!(all.len(), 1);
    assert!((all[0].volume_mm3 - 8.0).abs() < 1e-9);
    let review = sim
        .leftover_review_where(
            |_, hit| hit.face >= 6,
            |point, _| point[0] >= 2.6 && point[0] < 3.4,
            &NEVER_CANCELED,
        )
        .unwrap();
    assert_eq!(review.regions.len(), 2);
    assert!((review.max_mm - all[0].max_mm).abs() < 1e-6);
    assert!(
        review
            .regions
            .iter()
            .all(|region| region.fingerprint != all[0].fingerprint)
    );
    assert!(
        (review
            .regions
            .iter()
            .map(|region| region.volume_mm3)
            .sum::<f64>()
            - 4.8)
            .abs()
            < 1e-9
    );
}

#[test]
fn leftover_continuation_requires_a_connected_in_scope_path_on_one_face() {
    let part = target_with_internal_cavity();
    let stock = simulate_poses(
        &[cut(
            [0.0, 0.0, 1.0],
            [3.0, -1.0, 4.0],
            [3.0, 5.0, 4.0],
            0,
            0.0,
        )],
        StockShape::Box {
            min: [0.0; 3],
            max: [6.0, 4.0, 5.0],
        },
        &tools(),
        Some(&part),
        Settings {
            spacing: Some(0.25),
            ..Settings::default()
        },
    )
    .unwrap();
    let start = [0.125, 2.125, 4.375];
    let face = stock.nearest_part_surface(start).unwrap().face;
    let reaches = |evidence: fn(Point, &SurfaceHit) -> Option<bool>| {
        stock
            .leftover_slice_reaches(start, face, 6.0, evidence, &NEVER_CANCELED)
            .unwrap()
    };
    assert!(reaches(|point, _| Some(point[0] > 1.5)));
    // The other surface patch has the same STEP face, but a real cut
    // separates it from the reviewed material.
    assert!(!reaches(|point, _| Some(point[0] > 4.0)));
    assert!(!reaches(|point, _| {
        ((point[0] < 1.0) || (point[0] >= 1.5)).then_some(point[0] > 1.5)
    }));
}

#[test]
fn caller_supplied_poses_cut_sideways_and_restrict_metrics_by_op_and_face() {
    let part = target_with_internal_cavity();
    let moves = [
        cut([1.0, 0.0, 0.0], [7.0, 2.0, 2.0], [3.0, 2.0, 2.0], 1, 0.0),
        cut([-1.0, 0.0, 0.0], [-1.0, 2.0, 2.0], [3.0, 2.0, 2.0], 2, 2.0),
    ];
    let geometry = tools();
    let sim = simulate_poses(&moves, SHAPE, &geometry, Some(&part), Settings::default()).unwrap();
    assert_eq!(sim.top_z([3.0, 2.0]), Some(4.0));
    assert!(sim.contains([3.4, 2.0, 2.0], 0.0));
    assert!(!sim.contains([3.4, 2.0, 2.0], f64::INFINITY));
    assert!(sim.collisions.is_empty());
    let first_op = sim
        .deviation_metrics(DeviationScope {
            operation: Some(1),
            faces: None,
        })
        .unwrap();
    let second_op = sim
        .deviation_metrics(DeviationScope {
            operation: Some(2),
            faces: None,
        })
        .unwrap();
    let final_state = sim.deviation_metrics(DeviationScope::default()).unwrap();
    assert!(first_op.leftover_volume_mm3 > second_op.leftover_volume_mm3);
    assert!(first_op.gouge_volume_mm3 > 0.0 && second_op.gouge_volume_mm3 > 0.0);
    assert!(
        (final_state.gouge_volume_mm3 - first_op.gouge_volume_mm3 - second_op.gouge_volume_mm3)
            .abs()
            < 1e-9
    );
    let top_face = BTreeSet::from([1]);
    let top = sim
        .deviation_metrics(DeviationScope {
            operation: Some(1),
            faces: Some(&top_face),
        })
        .unwrap();
    assert_eq!(top, DeviationMetrics::default());

    let transfer = StockTransfer::new(&sim, IDENTITY).unwrap();
    let continued = simulate_poses_with_transfer(
        &[],
        SHAPE,
        &geometry,
        None,
        Settings::default(),
        Some(transfer),
    )
    .unwrap();
    assert!(!continued.contains([3.4, 2.0, 2.0], 0.0));
    assert!((continued.summary.remaining_mm3 - sim.summary.remaining_mm3).abs() < 1e-9);
}

#[test]
fn permitted_removal_keeps_stock_motion_and_attributes_gouge_by_operation() {
    let part = target_with_internal_cavity();
    let moves = [
        cut([0.0, 0.0, 1.0], [1.0, 2.0, 4.1], [1.0, 2.0, 2.0], 0, 0.0),
        cut([0.0, 0.0, 1.0], [5.0, 2.0, 4.1], [5.0, 2.0, 2.0], 1, 2.0),
    ];
    let scoped = |simulation: &Simulation, op| {
        simulation
            .deviation_metrics(DeviationScope {
                operation: Some(op),
                faces: None,
            })
            .unwrap()
    };
    let simulate = |moves: &[PoseMove], removal| {
        simulate_poses_with_transfer_and_removal(
            moves,
            SHAPE,
            &tools(),
            Some(&part),
            Settings {
                spacing: Some(0.10),
                ..Default::default()
            },
            None,
            removal,
        )
        .unwrap()
    };
    let baseline = simulate(&moves, None);
    let cylinder =
        |x, depth| RemovalCylinder::new(Point3::new(x, 2., 4.), Unit3::Z, depth, 0.5).unwrap();
    let authorize = |cylinders| {
        let volumes = RemovalVolumes::from_cylinders(cylinders);
        Some(RemovalAuthorization::distance(move |op, point| {
            if op == 0 {
                volumes.deviation_distance(Point3::from_array(point))
            } else {
                f64::INFINITY
            }
        }))
    };
    let short_authorization = authorize(vec![cylinder(1., 1.8)]);
    let short = simulate(&moves, short_authorization.clone());
    let full = simulate(&moves, authorize(vec![cylinder(1., 2.), cylinder(5., 2.)]));
    assert_eq!(full.summary.remaining_mm3, baseline.summary.remaining_mm3);
    assert_eq!(
        serde_json::to_value(&full.collisions).unwrap(),
        serde_json::to_value(&baseline.collisions).unwrap()
    );
    let original = scoped(&baseline, 0).gouge_volume_mm3;
    let short_metrics = scoped(&short, 0);
    assert!(short_metrics.gouge_volume_mm3 > 0. && short_metrics.gouge_volume_mm3 < original);
    // The cut reaches Z2 and the authorization Z2.2: 0.2 mm, measured
    // exactly along the rays rather than at the Z2.05 cell centre.
    assert!(
        (short_metrics.gouge_max_mm - 0.2).abs() < 1e-9,
        "{short_metrics:?}"
    );
    let one_cut = simulate(&moves[..1], short_authorization.clone());
    let final_metrics = one_cut
        .deviation_metrics(DeviationScope::default())
        .unwrap();
    assert_eq!(final_metrics, short_metrics);
    let all_faces = (0..12).collect();
    let final_scoped = one_cut
        .deviation_metrics(DeviationScope {
            operation: Some(0),
            faces: Some(&all_faces),
        })
        .unwrap();
    assert_eq!(final_scoped, short_metrics);
    let mut encoded = simulate(&moves, short_authorization);
    let crossings = part_crossings(encoded.grid(), &part, &NEVER_CANCELED).unwrap();
    encoded
        .classify_runs(&part, &crossings, encoded.finish_tolerance, &NEVER_CANCELED)
        .unwrap();
    // As the replay does after either classification.
    encoded
        .find_surface_gouges(&part, encoded.finish_tolerance, &NEVER_CANCELED)
        .unwrap();
    assert_eq!(scoped(&encoded, 0), short_metrics);
    assert_eq!(
        encoded
            .deviation_metrics(DeviationScope::default())
            .unwrap(),
        short.deviation_metrics(DeviationScope::default()).unwrap(),
    );
    assert_eq!(
        serde_json::to_value(&encoded.regions).unwrap(),
        serde_json::to_value(&short.regions).unwrap()
    );
    assert_eq!(scoped(&full, 0).gouge_volume_mm3, 0.);
    assert_eq!(scoped(&full, 1), scoped(&baseline, 1));
    assert!(
        full.regions
            .iter()
            .filter(|r| r.kind == RegionKind::Gouge)
            .all(|r| r.op == Some(1))
    );
}

#[test]
fn plane_cylinder_and_arbitrary_axis_queries_follow_side_cut() {
    let motion = cut([1.0, 0.0, 0.0], [7.0, 2.0, 2.0], [2.0, 2.0, 2.0], 0, 0.0);
    let sim = simulate_poses(&[motion], SHAPE, &tools(), None, Settings::default()).unwrap();
    let grid = sim.sampling_grid();
    assert_eq!(grid.pitch, [0.2; 3]);
    let ray = sim
        .dexel_intervals(0, [10, 10])
        .unwrap()
        .collect::<Vec<_>>();
    assert_eq!(ray, vec![[0.0, 2.0]]);
    let intervals = sim.ray_intervals([0.0, 2.0, 2.0], [2.0, 0.0, 0.0]).unwrap();
    assert_eq!(intervals, vec![[0.0, 2.0]]);
    let oblique = sim.ray_intervals([0.0, 2.0, 2.0], [1.0, 0.1, 0.0]).unwrap();
    assert_eq!(oblique.len(), 2);
    assert!(oblique[0][1] > 2.0 && oblique[1][0] > 4.0);
    for (origin, direction) in [
        ([0.0, 2.0, 2.0], [1.0, 0.1, 0.0]),
        ([0.0, 2.0, 2.0], [-1.0, -0.1, 0.0]),
        ([0.0, 2.0, 2.0], [1.0, 1e-16, 0.0]),
        ([0.0, -1.0, 2.0], [1.0, -0.1, 0.0]),
    ] {
        let intervals = sim.ray_intervals(origin, direction).unwrap();
        assert_eq!(
            sim.ray_top(origin, direction).unwrap(),
            intervals.last().map(|range| range[1]),
        );
    }

    let plane = PlaneGrid {
        origin: [0.0, 1.9, 1.9],
        u: [0.0, 0.2, 0.0],
        v: [0.0, 0.0, 0.2],
        dims: [1, 1],
    };
    assert_eq!(sim.heightfield(plane).unwrap(), vec![Some(2.0)]);
    let slice = PlaneGrid {
        origin: [4.0, 1.9, 1.9],
        ..plane
    };
    assert_eq!(sim.plane_section(slice, 0.0).unwrap(), vec![true]);
    assert_eq!(
        sim.plane_section(slice, f64::INFINITY).unwrap(),
        vec![false]
    );

    let cylinder = CylinderGrid {
        center: [0.0, 2.0, 2.0],
        axis: [1.0, 0.0, 0.0],
        reference: [0.0, 1.0, 0.0],
        radius: 0.25,
        angle: [0.0, TAU],
        axial: [3.0, 5.0],
        dims: [8, 2],
    };
    assert!(
        sim.cylinder_section(cylinder, 0.0)
            .unwrap()
            .into_iter()
            .all(|occupied| occupied)
    );
    assert!(
        sim.cylinder_section(cylinder, f64::INFINITY)
            .unwrap()
            .into_iter()
            .all(|occupied| !occupied)
    );
}

#[test]
fn authorized_removal_is_spatial_and_uses_the_cut_that_removed_stock() {
    let part = target_with_internal_cavity();
    let tools = tools();
    let cut_at = |x, op, time| cut([0., 0., 1.], [x, 0., 3.5], [x, 4., 3.5], op, time);
    let moves = [cut_at(1., 1, 0.), cut_at(5., 2, 2.)];
    let settings = Settings {
        spacing: Some(0.2),
        finish_tolerance: 0.0,
    };
    let run = |moves: &[PoseMove], removal| {
        simulate_poses_with_transfer_and_removal(
            moves,
            SHAPE,
            &tools,
            Some(&part),
            settings,
            None,
            removal,
        )
        .unwrap()
    };
    let authorization = RemovalAuthorization::membership(|op, p| op == 1 && p[1] <= 2.0);
    let baseline = run(&moves, None);
    let authorized = run(&moves, Some(authorization.clone()));
    let metrics = |simulation: &Simulation, op| {
        simulation
            .deviation_metrics(DeviationScope {
                operation: Some(op),
                faces: None,
            })
            .unwrap()
    };
    let first = metrics(&authorized, 1);
    assert!(first.gouge_volume_mm3 > 0.0);
    assert!(first.gouge_volume_mm3 < metrics(&baseline, 1).gouge_volume_mm3);
    let second = metrics(&authorized, 2);
    assert_eq!(second, metrics(&baseline, 2));
    let first_only = run(&moves[..1], Some(authorization.clone()));
    assert_eq!(first, metrics(&first_only, 1));
    let final_metrics = authorized
        .deviation_metrics(DeviationScope::default())
        .unwrap();
    assert!(
        (final_metrics.gouge_volume_mm3 - first.gouge_volume_mm3 - second.gouge_volume_mm3).abs()
            < 1e-9
    );
    assert_eq!(
        authorized.summary.remaining_mm3,
        baseline.summary.remaining_mm3
    );
    assert!(authorized.collisions.is_empty());
    assert!(authorized.regions.iter().any(|region| {
        region.kind == RegionKind::Gouge && region.op == Some(1) && region.location[1] > 2.0
    }));

    // Workbench playback classifies at its own voxel pitch.
    let before = baseline.volume(32, 4.0);
    let after = authorized.volume(32, 4.0);
    let [nx, ny, nz] = before.spec.dims;
    let count = nx * ny * nz;
    assert_eq!(before.bytes[..3 * count], after.bytes[..3 * count]);
    let mut reclassified = 0;
    for i in 0..count {
        let before_class = before.bytes[3 * count + i];
        let after_class = after.bytes[3 * count + i];
        if before_class != after_class {
            assert_eq!((before_class, after_class), (GOUGE, AIR));
            assert_eq!(after.bytes[2 * count + i], 1);
            let y = (i / nx % ny) as f64 + 0.5;
            assert!(4.0 * y / ny as f64 <= 2.0);
            reclassified += 1;
        }
    }
    assert!(reclassified > 0);

    let mut encoded = simulate_poses_from_with_removal(
        &moves,
        StockSource::Shape(SHAPE),
        &tools,
        Some(&part),
        settings,
        Some(authorization.clone()),
    )
    .unwrap();
    let crossings = part_crossings(encoded.grid(), &part, &NEVER_CANCELED).unwrap();
    encoded
        .classify_runs(
            &part,
            &crossings,
            settings.finish_tolerance,
            &NEVER_CANCELED,
        )
        .unwrap();
    assert_eq!(
        encoded
            .deviation_metrics(DeviationScope::default())
            .unwrap(),
        final_metrics
    );
    assert_eq!(
        serde_json::to_vec(&encoded.regions).unwrap(),
        serde_json::to_vec(&authorized.regions).unwrap()
    );

    let mut rapid = moves[0];
    rapid.rapid = true;
    let illegal = run(&[rapid], Some(authorization));
    assert!(!illegal.collisions.is_empty());
    assert_eq!(metrics(&illegal, 1), metrics(&run(&[rapid], None), 1));
}

#[test]
fn stale_stock_work_observes_cancellation_without_returning_partial_artifacts() {
    let settings = Settings::default();
    let stopped = AtomicBool::new(true);
    let sim = simulate_poses(&[], SHAPE, &BTreeMap::new(), None, settings).unwrap();
    assert!(sim.volume_until(64, 0.0, &stopped).is_none());
    assert!(sim.mesh_until(&stopped).is_none());
}

#[test]
fn mesh_stock_keeps_internal_voids_and_can_be_cut() {
    let mesh = target_with_internal_cavity();
    let motion = cut([1.0, 0.0, 0.0], [7.0, 2.0, 2.0], [3.0, 2.0, 2.0], 0, 0.0);
    let sim = simulate_poses_from(
        &[motion],
        StockSource::Mesh(&mesh),
        &tools(),
        None,
        Settings::default(),
    )
    .unwrap();
    assert!(!sim.contains([3.0, 2.0, 2.0], 0.0));
    assert!(sim.contains([5.0, 2.0, 2.0], 0.0));
    assert!(!sim.contains([5.0, 2.0, 2.0], f64::INFINITY));
    assert!(sim.contains([1.0, 2.0, 2.0], f64::INFINITY));
    assert_eq!(
        sim.dexel_intervals(0, [10, 10])
            .unwrap()
            .collect::<Vec<_>>(),
        [[0.0, 2.0]]
    );
    assert!(sim.summary.remaining_mm3 < 88.0);
}

#[test]
fn replay_inherits_planning_stock_on_its_native_grid() {
    let settings = Settings {
        spacing: Some(0.125),
        ..Settings::default()
    };
    let motion = cut([1.0, 0.0, 0.0], [7.0, 2.0, 2.0], [2.0, 2.0, 2.0], 0, 0.0);
    let slabs = BTreeMap::from([(
        1,
        vec![planning::ProfileSlab {
            z: [0.0, 6.0],
            radius: planning::SlabRadius::Linear {
                low: 0.5,
                high: 0.5,
            },
            component: Component::Cutter,
        }],
    )]);
    let prior = planning::sweep(&[motion], SHAPE, &slabs, settings, None)
        .unwrap()
        .stock;
    let resume = |moves: &[PoseMove]| {
        simulate_poses_from(
            moves,
            StockSource::Transferred(prior.simulation_transfer(IDENTITY).unwrap()),
            &tools(),
            None,
            Settings::default(),
        )
        .unwrap()
    };
    let inherited = resume(&[]);
    assert_eq!(inherited.sampling_grid(), prior.sampling_grid());
    assert_eq!(inherited.summary.remaining_mm3, prior.remaining_mm3());
    assert!(!inherited.contains([4.0, 2.0, 2.0], 0.0));
    let next = cut([1.0, 0.0, 0.0], [7.0, 3.0, 3.0], [2.0, 3.0, 3.0], 0, 0.0);
    let replay = resume(&[next]);
    assert!(!replay.contains([4.0, 2.0, 2.0], 0.0));
    assert!(replay.contains([4.0, 3.0, 3.0], 0.0));
    assert!(!replay.contains([4.0, 3.0, 3.0], f64::INFINITY));
    assert!(prior.contains([4.0, 3.0, 3.0], f64::INFINITY));
}

#[test]
fn cylindrical_stock_continuation_matches_a_single_sweep() {
    let shape = StockShape::Cylinder {
        start: [0.0, 0.0, -2.0],
        end: [0.0, 0.0, 2.0],
        radius: 3.0,
    };
    let settings = Settings {
        spacing: Some(0.125),
        ..Settings::default()
    };
    let slabs = BTreeMap::from([(
        1,
        vec![planning::ProfileSlab {
            z: [0.0, 6.0],
            radius: planning::SlabRadius::Linear {
                low: 0.5,
                high: 0.5,
            },
            component: Component::Cutter,
        }],
    )]);
    let axis = [0.0, 0.0, 1.0];
    let first = cut(axis, [-4.0, 0.0, -1.0], [4.0, 0.0, -1.0], 0, 0.0);
    let second = cut(axis, [-4.0, 1.5, -1.0], [4.0, 1.5, -1.0], 1, 4.0);
    let prior = planning::sweep(&[first], shape, &slabs, settings, None).unwrap();
    let resumed = planning::sweep(&[second], shape, &slabs, settings, Some(&prior.stock)).unwrap();
    let combined = planning::sweep(&[first, second], shape, &slabs, settings, None).unwrap();
    assert_eq!(
        resumed.stock.remaining_mm3(),
        combined.stock.remaining_mm3()
    );
    assert!((prior.removed_mm3 + resumed.removed_mm3 - combined.removed_mm3).abs() < 1e-9);

    let first_cut = [0.0, 0.0, 0.0];
    let second_cut = [0.0, 1.5, 0.0];
    assert!(resumed.stock.contains(first_cut, 0.0));
    assert!(!resumed.stock.contains(first_cut, 3.0));
    assert!(resumed.stock.contains(second_cut, 3.0));
    assert!(!resumed.stock.contains(second_cut, f64::INFINITY));
    assert!(resumed.stock.contains([0.0, -1.5, 0.0], f64::INFINITY));
    assert!(!resumed.stock.contains([2.75, 2.75, 0.0], 0.0));

    let replay = simulate_poses(&[first, second], shape, &tools(), None, settings).unwrap();
    assert_eq!(replay.summary.remaining_mm3, combined.stock.remaining_mm3());
}

#[test]
fn encoded_classes_match_dense_regions_metrics_mesh_and_volume() {
    let part = target_with_internal_cavity();
    let moves = [
        cut([1.0, 0.0, 0.0], [7.0, 2.0, 2.0], [2.0, 2.0, 2.0], 0, 0.0),
        PoseMove {
            rapid: true,
            ..cut([0.0, 0.0, 1.0], [3.0, 1.0, 5.0], [3.0, 1.0, 0.9], 1, 2.0)
        },
    ];
    let settings = Settings {
        spacing: Some(0.125),
        finish_tolerance: 0.01,
    };
    let replay = || simulate_poses(&moves, SHAPE, &tools(), Some(&part), settings).unwrap();
    let dense = replay();
    let pool = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
    };
    for threads in [1, 4] {
        let mut encoded = replay();
        let crossings = part_crossings(encoded.grid(), &part, &NEVER_CANCELED).unwrap();
        pool(threads).install(|| {
            encoded
                .classify_runs(
                    &part,
                    &crossings,
                    settings.finish_tolerance,
                    &NEVER_CANCELED,
                )
                .unwrap();
            // As the replay does after either classification.
            encoded
                .find_surface_gouges(&part, settings.finish_tolerance, &NEVER_CANCELED)
                .unwrap();
            assert_eq!(
                serde_json::to_vec(&dense.regions).unwrap(),
                serde_json::to_vec(&encoded.regions).unwrap()
            );
            assert_eq!(
                serde_json::to_vec(&dense.summary).unwrap(),
                serde_json::to_vec(&encoded.summary).unwrap()
            );
            assert_eq!(dense.mesh(), encoded.mesh());
            assert!(encoded.mesh_bounded_until(&NEVER_CANCELED, 1).is_none());
            for resolution in [32, 48] {
                assert_eq!(
                    dense.volume(resolution, 4.0).bytes,
                    encoded.volume(resolution, 4.0).bytes
                );
            }
            for op in [None, Some(0), Some(1)] {
                let scope = DeviationScope {
                    operation: op,
                    faces: None,
                };
                assert_eq!(
                    dense.deviation_metrics(scope).unwrap(),
                    encoded.deviation_metrics(scope).unwrap()
                );
            }
            let review = |sim: &Simulation| {
                sim.leftover_review_where(
                    |_, hit| hit.face >= 6,
                    |point, _| point[0] > 2.7 && point[0] < 3.2,
                    &NEVER_CANCELED,
                )
                .unwrap()
            };
            let a = review(&dense);
            let b = review(&encoded);
            assert_eq!(a.max_mm, b.max_mm);
            assert_eq!(
                serde_json::to_vec(&a.regions).unwrap(),
                serde_json::to_vec(&b.regions).unwrap()
            );
            let witness = a
                .regions
                .iter()
                .max_by(|a, b| a.max_mm.total_cmp(&b.max_mm))
                .map(|region| region.location);
            assert!(witness.is_some());
            let distance_at = |index| {
                let point = dense.grid().point(dense.grid().xyz(index));
                part.nearest_surface(point)
                    .filter(|hit| hit.face >= 6 && !(point[0] > 2.7 && point[0] < 3.2))
                    .map(|hit| hit.distance as f32)
            };
            for sim in [&dense, &encoded] {
                assert_eq!(
                    sim.scoped_leftover_witness(distance_at, &NEVER_CANCELED)
                        .unwrap(),
                    witness
                );
            }
        });
    }
}

#[test]
#[ignore = "explicit 100 mm stock memory and timing check"]
fn hundred_millimeter_blank_at_five_hundredths() {
    let motion = cut(
        [0.0, 0.0, 1.0],
        [50.0, 50.0, 101.0],
        [50.0, 50.0, 99.0],
        0,
        0.0,
    );
    let sim = simulate_poses(
        &[motion],
        StockShape::Box {
            min: [0.0; 3],
            max: [100.0; 3],
        },
        &tools(),
        None,
        Settings {
            spacing: Some(0.05),
            ..Settings::default()
        },
    )
    .unwrap();
    assert_eq!(sim.sampling_grid().dims, [2000; 3]);
    let removed = 1_000_000.0 - sim.summary.remaining_mm3;
    assert!((removed - std::f64::consts::PI * 0.25).abs() < 0.02);
    assert_eq!(sim.top_z([50.0, 50.0]), Some(99.0));
    assert!(sim.contains([50.0, 50.0, 99.5], 0.0));
    assert!(!sim.contains([50.0, 50.0, 99.5], f64::INFINITY));
    assert!(
        sim.volume(32, 1.0).bytes[3 * 32_usize.pow(3)..]
            .iter()
            .all(|&class| class == STOCK)
    );
}

#[test]
fn playback_volume_keeps_stock_thinner_than_a_voxel() {
    // Rough the top of a 24x4.5x4.5 blank to 0.2 mm above a part whose top
    // is Z2. Volume voxels are 0.75 mm, so no voxel centre lies in that skin.
    let mut positions = Vec::new();
    positions.extend((0..8).map(|bits: u32| {
        std::array::from_fn(|axis| {
            let hi = [24.0, 4.5, 2.0][axis];
            if bits & (1 << axis) == 0 { 0.0 } else { hi }
        })
    }));
    let triangles = vec![
        [0, 2, 1],
        [1, 2, 3],
        [4, 5, 7],
        [4, 7, 6],
        [0, 4, 6],
        [0, 6, 2],
        [1, 3, 7],
        [1, 7, 5],
        [0, 1, 5],
        [0, 5, 4],
        [2, 6, 7],
        [2, 7, 3],
    ];
    let part = PartMesh::new(positions, triangles).unwrap();
    let moves: Vec<_> = (0..10)
        .map(|index| {
            let y = f64::from(index as u32) * 0.5;
            cut(
                [0.0, 0.0, 1.0],
                [-1.0, y, 2.2],
                [25.0, y, 2.2],
                0,
                index as f64 * 2.0,
            )
        })
        .collect();
    let settings = Settings {
        spacing: Some(0.1),
        finish_tolerance: 0.05,
    };
    let stock = StockShape::Box {
        min: [0.0; 3],
        max: [24.0, 4.5, 4.5],
    };
    let sim = simulate_poses(&moves, stock, &tools(), Some(&part), settings).unwrap();
    let volume = sim.volume(32, 20.0);
    let [nx, ny, nz] = volume.spec.dims;
    assert_eq!([nx, ny, nz], [32, 6, 6]);
    let n = nx * ny * nz;
    let class = |x: usize, y: usize, z: usize| volume.bytes[3 * n + x + nx * (y + ny * z)];
    let time = |x: usize, y: usize, z: usize| {
        let index = 2 * (x + nx * (y + ny * z));
        u16::from_le_bytes([volume.bytes[index], volume.bytes[index + 1]])
    };
    // Layer 2 spans Z1.5 to Z2.25 and holds the skin. Layer 3 is cut clean
    // by the end, so it may only stay until its last material is removed.
    for x in 1..nx - 1 {
        for y in 1..ny - 1 {
            assert_eq!(class(x, y, 2), THIN, "{x} {y}");
            assert_eq!(time(x, y, 2), 65535);
            assert_eq!(class(x, y, 1), STOCK);
            assert!(time(x, y, 3) < 65535);
        }
    }
}

/// A long box part, so the default grid is coarse, with its top face on a
/// cell boundary. Cell centres then lie half a pitch above and below the
/// face, and none lies within the first 0.5 mm below it.
fn coarse_slab() -> (StockShape, PartMesh, f64, f64, f64) {
    let stock = [300.0, 20.0, 20.0];
    let pitch: [f64; 3] = std::array::from_fn(|axis| {
        // As the default spacing and Grid::with_pitch choose it.
        let spacing = 0.2f64.max(300.0 / 256.0);
        let dims = (stock[axis] / spacing - 1e-9).ceil();
        stock[axis] / dims
    });
    let top = 16.0 * pitch[2];
    let positions = (0..8)
        .map(|bits: u32| {
            std::array::from_fn(|axis| {
                let hi = [stock[0], stock[1], top][axis];
                if bits & (1 << axis) == 0 { 0.0 } else { hi }
            })
        })
        .collect();
    let triangles = vec![
        [0, 2, 1],
        [1, 2, 3],
        [4, 5, 7],
        [4, 7, 6],
        [0, 4, 6],
        [0, 6, 2],
        [1, 3, 7],
        [1, 7, 5],
        [0, 1, 5],
        [0, 5, 4],
        [2, 6, 7],
        [2, 7, 3],
    ];
    let shape = StockShape::Box {
        min: [0.0; 3],
        max: stock,
    };
    // A row of cell centres in Y, so only depth decides what is seen.
    let y = 9.5 * pitch[1];
    (
        shape,
        PartMesh::new(positions, triangles).unwrap(),
        top,
        y,
        pitch[2],
    )
}

#[test]
fn a_shallow_gouge_between_coarse_cell_centres_is_found() {
    let (shape, part, top, y, pitch) = coarse_slab();
    assert!(pitch > 1.0, "{pitch}");
    let settings = Settings {
        spacing: None,
        finish_tolerance: 0.05,
    };
    let simulate = |depth: f64| {
        let pass = cut(
            [0.0, 0.0, 1.0],
            [20.0, y, top - depth],
            [280.0, y, top - depth],
            0,
            0.0,
        );
        simulate_poses(&[pass], shape, &tools(), Some(&part), settings).unwrap()
    };
    let gouge = |sim: &Simulation| {
        sim.deviation_metrics(DeviationScope::default())
            .unwrap()
            .gouge_max_mm
    };
    // Deep enough to reach the first centre below the face.
    assert!(gouge(&simulate(0.6)) > 0.05);
    // Three times the tolerance, between centres: found at its depth and
    // reported as a region of the operation that cut it.
    let shallow = simulate(0.15);
    assert!((gouge(&shallow) - 0.15).abs() < 1e-6, "{}", gouge(&shallow));
    let scoped = shallow
        .deviation_metrics(DeviationScope {
            operation: Some(0),
            faces: None,
        })
        .unwrap();
    assert!((scoped.gouge_max_mm - 0.15).abs() < 1e-6, "{scoped:?}");
    let region = shallow
        .regions
        .iter()
        .find(|region| region.kind == RegionKind::Gouge)
        .expect("a gouge region");
    assert_eq!(region.op, Some(0));
    assert!((region.max_mm - 0.15).abs() < 1e-6, "{region:?}");
    assert!(
        (region.location[2] - (top - 0.15)).abs() < 1e-6,
        "{region:?}"
    );
    assert!((shallow.summary.gouge_max_mm - 0.15).abs() < 1e-6);
    // Within tolerance, or above the face, is no gouge.
    for depth in [0.03, -0.01] {
        let sim = simulate(depth);
        assert_eq!(gouge(&sim), 0.0, "{depth}");
        assert!(
            sim.regions
                .iter()
                .all(|region| region.kind != RegionKind::Gouge)
        );
    }
}

/// Not a pass or fail check. Prints how long classification takes, for
/// comparing two builds: run with `--run-ignored only --no-capture`.
#[test]
#[ignore = "explicit classification timing check"]
fn classification_timing() {
    let part = target_with_internal_cavity();
    let moves = [
        cut([1.0, 0.0, 0.0], [7.0, 2.0, 2.0], [2.0, 2.0, 2.0], 0, 0.0),
        PoseMove {
            rapid: true,
            ..cut([0.0, 0.0, 1.0], [3.0, 1.0, 5.0], [3.0, 1.0, 0.9], 1, 2.0)
        },
    ];
    let settings = Settings {
        spacing: Some(0.03),
        finish_tolerance: 0.01,
    };
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    pool.install(|| {
        let mut dense = f64::INFINITY;
        let mut runs = f64::INFINITY;
        let mut cells = [0; 3];
        for _ in 0..5 {
            let started = std::time::Instant::now();
            let mut replay =
                simulate_poses(&moves, SHAPE, &tools(), Some(&part), settings).unwrap();
            dense = dense.min(started.elapsed().as_secs_f64());
            cells = replay.grid().dims;
            let crossings = part_crossings(replay.grid(), &part, &NEVER_CANCELED).unwrap();
            let started = std::time::Instant::now();
            replay
                .classify_runs(
                    &part,
                    &crossings,
                    settings.finish_tolerance,
                    &NEVER_CANCELED,
                )
                .unwrap();
            runs = runs.min(started.elapsed().as_secs_f64());
        }
        eprintln!(
            "classification timing: replay with dense classes {dense:.3} s, run classes \
             {runs:.3} s (best of 5, one thread, {cells:?} cells)"
        );
    });
}

#[test]
fn interior_blocks_require_both_stock_votes_and_unbroken_target_columns() {
    let settings = Settings {
        spacing: Some(0.25),
        ..Settings::default()
    };
    let blank = simulate_poses(&[], SHAPE, &tools(), None, settings).unwrap();
    let grid = blank.grid();
    let part = target_with_internal_cavity();
    let mut columns = part_crossings(grid, &part, &NEVER_CANCELED).unwrap();
    let begin = [1, 1, 1];
    let end = [7, 15, 15];
    assert!(blank.stock_interior(begin, end, &columns));
    for z in begin[2]..end[2] {
        for y in begin[1]..end[1] {
            for x in begin[0]..end[0] {
                let xyz = [x, y, z];
                let column = &columns[x + y * grid.dims[0]];
                let cell = blank.classify_cell(
                    xyz,
                    grid.point(xyz),
                    Some((&part, column)),
                    0.0,
                    &mut Samples::default(),
                );
                assert_eq!((cell.class, cell.distance), (STOCK, 0.0));
            }
        }
    }
    // Both ends of this column lie inside the solid. The middle is void.
    assert!(!blank.stock_interior([10, 6, 1], [12, 8, 15], &columns));
    let i = 6 + 14 * grid.dims[0];
    let lo = grid.coordinate(2, 1);
    let hi = grid.coordinate(2, 14);
    for (line, expected) in [
        (vec![lo, hi.next_up()], true),
        (vec![lo, hi], false),
        (vec![lo.next_up(), hi.next_up()], false),
        (vec![lo, hi.next_up(), 5.], false),
        (vec![], false),
    ] {
        columns[i] = line;
        assert_eq!(blank.stock_interior(begin, end, &columns), expected);
    }

    let tool = cut([0., 0., 1.], [1., 1., 1.], [1., 3., 1.], 0, 0.);
    let cut = simulate_poses(&[tool], SHAPE, &tools(), None, settings).unwrap();
    columns[i] = vec![0., 4.];
    assert!(blank.stock_interior(begin, end, &columns));
    assert!(!cut.stock_interior(begin, end, &columns));
}

#[test]
fn interior_blocks_preserve_majority_at_split_and_partial_edge() {
    let settings = Settings {
        spacing: Some(0.25),
        ..Settings::default()
    };
    let tool = cut(
        [0., 0., 1.],
        [1.125, 0.625, 1.125],
        [2.125, 0.625, 1.125],
        0,
        0.,
    );
    let sim = simulate_poses(&[tool], SHAPE, &tools(), None, settings).unwrap();
    let grid = sim.grid();
    let part = target_with_internal_cavity();
    let columns = part_crossings(grid, &part, &NEVER_CANCELED).unwrap();
    // At the rightmost tangent only the X ray has a positive cut ending
    // at the centre. The Y and Z rays still outvote it.
    let xyz = [10, 2, 4];
    let point = grid.point(xyz);
    let removed = [0, 1, 2].map(|axis| {
        let (u, v) = axes(axis);
        sim.run_at(axis, xyz[u] + grid.dims[u] * xyz[v], point[axis])
            .unwrap()
            .source
            != UNCUT
    });
    assert_eq!(
        (point, removed),
        ([2.625, 0.625, 1.125], [true, false, false])
    );
    // A span across the split must fall back even with two uncut endpoints.
    assert!(!sim.stock_interior([2, 2, 4], [12, 3, 5], &columns));
    for (begin, end, expected) in [
        // The uncut interval owns the left seam.
        ([0, 2, 4], [3, 3, 5], true),
        (xyz, [11, 3, 5], false),
        ([11, 2, 4], [24, 3, 5], true),
        ([16, 0, 0], grid.dims, true),
    ] {
        let fast = sim.stock_interior(begin, end, &columns);
        assert_eq!(fast, expected);
        let build = |interior| {
            classes::RunGrid::block(begin, end, &NEVER_CANCELED, interior, |p| {
                let line = &columns[p[0] + grid.dims[0] * p[1]];
                let cell = sim.classify_cell(
                    p,
                    grid.point(p),
                    Some((&part, line)),
                    0.,
                    &mut Samples::default(),
                );
                assert_eq!((cell.class, cell.distance.to_bits()), (STOCK, 0));
                cell
            })
            .unwrap()
            .labels()
        };
        assert_eq!(build(fast), build(false));
    }
}

mod display_stock;
