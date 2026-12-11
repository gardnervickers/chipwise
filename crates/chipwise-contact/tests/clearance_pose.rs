#[path = "../src/clearance/test_support/mod.rs"]
mod clearance_support;

use chipwise_contact::*;
use chipwise_cutter::{ComponentKind, Cutter, CutterShape, SegmentRole};
use chipwise_geom::{FaceId, Point3, Unit3, Vec3};
use clearance_support::*;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI, SQRT_2};

fn near(actual: f64, expected: f64, tol: f64, context: impl std::fmt::Debug) {
    assert!(
        (actual - expected).abs() <= tol,
        "{context:?}: measured {actual:.8}, expected {expected:.8} ± {tol}"
    );
}

fn tilted(radians: f64) -> Unit3 {
    let (sin, cos) = radians.sin_cos();
    Unit3::new(Vec3::new(sin, 0.0, cos)).unwrap()
}

fn plane_oracle(shape: &CutterShape, axial: f64, radial: f64) -> (f64, f64) {
    // Minimum projection of the convex tool onto the free-side normal, and
    // its slope under inward erosion. The latter converts normal overtravel
    // to the minimum of the signed tool field on the plane.
    match *shape {
        CutterShape::Flat { .. } => (-radial, axial + radial),
        CutterShape::Ball { .. } => (axial - 1.0, 1.0),
        CutterShape::Bull {
            corner_radius: c, ..
        } => (axial * c - radial * (1.0 - c) - c, 1.0),
        CutterShape::Drill { .. } if axial >= radial => (0.0, axial * SQRT_2),
        CutterShape::Drill { .. } => (axial - radial, radial + axial * (SQRT_2 - 1.0)),
        CutterShape::TaperedBall { half_angle: a, .. } if axial >= radial * a.tan() => {
            (axial - 1.0, 1.0)
        }
        CutterShape::TaperedBall {
            half_angle: a,
            length,
            ..
        } => {
            let shaft_radius = a.cos() + (length - 1.0 + a.sin()) * a.tan();
            (
                axial * length - radial * shaft_radius,
                radial * (a.tan() + 1.0 / a.cos()) - axial,
            )
        }
        _ => unreachable!(),
    }
}

#[test]
fn analytic_planes_and_walls_at_three_orientations() {
    let slab = floor();
    let wall = wall();
    assert!(slab.is_closed() && wall.is_closed());
    let cutters = [
        CutterShape::Flat { diameter: 2.0 },
        CutterShape::Ball { diameter: 2.0 },
        CutterShape::Bull {
            diameter: 2.0,
            corner_radius: 0.25,
        },
        CutterShape::Drill {
            diameter: 2.0,
            point_angle: FRAC_PI_2,
        },
        CutterShape::TaperedBall {
            ball_diameter: 2.0,
            half_angle: PI / 18.0,
            length: 2.0,
        },
    ];
    for shape in cutters {
        let cutter = Cutter::new(shape.clone(), 2.0).unwrap();
        for (normal, mesh, face) in [(Unit3::Z, &slab, TOP), (Unit3::X, &wall, FaceId(21))] {
            let scene = part(mesh, 0.0);
            for degrees in [0.0_f64, 30.0, 60.0] {
                let axis = tilted(degrees.to_radians());
                let axial = axis.get().dot(normal.get());
                let radial = axis.get().cross(normal.get()).length();
                let (support, erosion) = plane_oracle(&shape, axial, radial);
                for gap in [-0.01, -0.002, 0.002, 0.01] {
                    let pose = ToolPose {
                        tip: normal.get() * (gap - support),
                        axis,
                    };
                    let report = gouge(&scene, &cutter, pose, TOL).unwrap();
                    let expected = if gap < 0.0 { gap / erosion } else { gap };
                    let label = (&shape, normal, degrees, gap);
                    near(report.min_distance, expected, TOL, label);
                    assert!(
                        report.lower_bound <= expected + 1e-10,
                        "{label:?}: {report:?}"
                    );
                    assert_eq!(report.face_id, Some(face), "{label:?}: {report:?}");
                    assert_eq!(report.gouging, gap < 0.0, "{label:?}: {report:?}");
                    assert!(!report.buried, "{label:?}: {report:?}");
                    near(report.depth, (-expected).max(0.0), TOL, label);
                    near(
                        report
                            .witness_part_point
                            .unwrap()
                            .distance(report.witness_tool_point.unwrap()),
                        report.min_distance.abs(),
                        1e-10,
                        label,
                    );
                }
            }
        }
    }
}

#[test]
fn analytic_edge_and_vertex_on_ball_and_bull() {
    let mesh = box_mesh(Point3::splat(-2.0), Point3::ZERO);
    let scene = part(&mesh, 0.0);
    for c in [1.0, 0.25] {
        let shape = if c == 1.0 {
            CutterShape::Ball { diameter: 2.0 }
        } else {
            CutterShape::Bull {
                diameter: 2.0,
                corner_radius: c,
            }
        };
        let cutter = Cutter::new(shape, 2.0).unwrap();
        for gap in [-0.01, -0.002, 0.002, 0.01] {
            let inward = (c + gap) * FRAC_1_SQRT_2;
            let r = 1.0 - c + inward;
            for (tip_xy, closest) in [
                (Vec3::new(r, -1.0, 0.0), Vec3::new(0.0, -1.0, 0.0)),
                (
                    Vec3::new(r * FRAC_1_SQRT_2, r * FRAC_1_SQRT_2, 0.0),
                    Vec3::ZERO,
                ),
            ] {
                let pose = ToolPose {
                    tip: tip_xy + Vec3::Z * (inward - c),
                    axis: Unit3::Z,
                };
                let report = gouge(&scene, &cutter, pose, TOL).unwrap();
                near(report.min_distance, gap, TOL, (c, pose));
                assert_eq!(report.gouging, gap < 0.0, "{report:?}");
                assert!(
                    report.witness_part_point.unwrap().distance(closest) <= 0.03,
                    "{report:?}"
                );
            }
        }
    }
}

#[test]
fn allowance_and_a_cylinder_boss() {
    let slab = floor();
    let cutter = Cutter::new(CutterShape::Flat { diameter: 2.0 }, 2.0).unwrap();
    let nominal = part(&slab, 0.0);
    let allowance = part(&slab, 0.2);
    for (tip_z, expected) in [(0.01, -0.19), (0.198, -0.002), (0.202, 0.002)] {
        let pose = at(0.0, 0.0, tip_z);
        assert!(!gouge(&nominal, &cutter, pose, TOL).unwrap().gouging);
        let report = gouge(&allowance, &cutter, pose, TOL).unwrap();
        near(report.min_distance, expected, TOL, pose);
        assert_eq!(report.gouging, expected < 0.0);
    }

    let boss = boss();
    let scene = part(&boss, 0.0);
    for gap in [-0.01, -0.002, 0.002, 0.01] {
        let report = gouge(&scene, &cutter, at(2.0 + gap, 0.0, 1.0), TOL).unwrap();
        near(report.min_distance, gap, TOL, gap);
        assert_eq!(report.gouging, gap < 0.0);
    }
}

#[test]
fn holder_wall_and_bore_reach() {
    let assembly = with_holder();
    let wall = box_mesh(Point3::new(1.2, -3.0, -8.0), Point3::new(4.0, 3.0, 0.0));
    let bore = bore();
    assert!(bore.is_closed());
    let reach = assembly.reach_for_opening(4.0).unwrap();
    near(reach, 6.0, 1e-10, "opening reach");
    for mesh in [&wall, &bore] {
        let scene = part(mesh, 0.0);
        for z in [-reach + 0.05, -reach - 0.05] {
            let pose = at(0.0, 0.0, z);
            let report = clearance(&scene, &assembly, pose, TOL).unwrap();
            let witness = report.worst.unwrap();
            assert_eq!(witness.tool_component, ComponentKind::Holder);
            assert_eq!(witness.face_id, Some(TOP));
            assert_eq!(report.ok, z > -reach);
            near(report.min_margin, z + reach, TOL, pose);
            assert!(!gouge(&scene, &assembly, pose, TOL).unwrap().gouging);
        }
    }
}

/// A boundary point inside the tool proves a pose blocked without the full
/// report. Wherever the quick check says so the report agrees, from well
/// clear to deep in the obstacle, and deep in it the quick check does say so.
#[test]
fn a_boundary_point_inside_the_tool_proves_the_pose_blocked() {
    let assembly = with_holder();
    let wall = box_mesh(Point3::new(1.2, -3.0, -8.0), Point3::new(4.0, 3.0, 0.0));
    let slab = floor();
    let reach = assembly.reach_for_opening(4.0).unwrap();
    // The holder comes down onto a wall beside the tool, as a fixture and as
    // part of the workpiece, and the cutter goes down into a floor.
    let scenes = [
        (fixture(&wall), -reach),
        (part(&wall, 0.0), -reach),
        (part(&slab, 0.0), 0.0),
    ];
    for (scene, touching) in &scenes {
        let options = SweepOptions {
            tolerance: TOL,
            ..SweepOptions::default()
        };
        let checker = ClearanceChecker::new(scene, &assembly, options).unwrap();
        for step in -3..=3 {
            let pose = at(0.0, 0.0, touching - 0.05 * f64::from(step));
            let report = checker.pose_report(pose.tip, pose.axis).unwrap();
            for gouge_tolerance in [TOL, 8.0 * TOL] {
                let clear = report.clearance.ok && report.gouge.lower_bound >= -gouge_tolerance;
                let quick = checker.proves_blocked(pose, gouge_tolerance);
                assert!(!(quick && clear), "{pose:?}: {report:?}");
                // Clear above the touching height and blocked below it.
                assert!(clear || step >= 0, "{pose:?}: {report:?}");
                assert!(!clear || step <= 0, "{pose:?}: {report:?}");
                // A tenth of a millimetre in, a boundary point is found.
                assert!(quick || step < 2, "{pose:?} at {gouge_tolerance}");
            }
        }
    }
    // Where removal is authorized the report may certify what a boundary
    // point would rule out, so the quick check stands aside.
    let (mut scene, touching) = (part(&slab, 0.0), 0.0);
    let buried = at(0.0, 0.0, touching - 0.5);
    let options = SweepOptions {
        tolerance: TOL,
        ..SweepOptions::default()
    };
    assert!(
        ClearanceChecker::new(&scene, &assembly, options)
            .unwrap()
            .proves_blocked(buried, TOL)
    );
    scene.set_authorized_removal(chipwise_geom::removal::RemovalVolumes::from_cylinders(
        vec![
            chipwise_geom::removal::RemovalCylinder::new(Point3::ZERO, Unit3::Z, 1.0, 1.0).unwrap(),
        ],
    ));
    assert!(
        !ClearanceChecker::new(&scene, &assembly, options)
            .unwrap()
            .proves_blocked(buried, TOL)
    );
}

#[test]
fn shank_end_has_its_own_cap() {
    let tool = assembly(
        Cutter::new(CutterShape::Flat { diameter: 1.0 }, 1.0).unwrap(),
        3.0,
        1.0,
    );
    for gap in [-0.01, -0.002, 0.002, 0.01] {
        let overhead = box_mesh(
            Point3::new(-2.0, -2.0, 3.0 + gap),
            Point3::new(2.0, 2.0, 3.4),
        );
        let scene = part(&overhead, 0.0);
        let report = clearance(&scene, &tool, at(0.0, 0.0, 0.0), TOL).unwrap();
        assert_eq!(
            report.worst.as_ref().unwrap().tool_component,
            ComponentKind::Shank
        );
        assert_eq!(report.ok, gap > 0.0);
        near(report.min_margin, gap, TOL, gap);
    }
}

#[test]
fn buried_cutter_empty_pocket_and_seams() {
    let block = box_mesh(Point3::splat(-8.0), Point3::splat(8.0));
    let pocket = pocket();
    assert!(pocket.is_closed());
    let seamed = seamed_box();
    assert!(!seamed.is_closed());
    let cutter = Cutter::new(CutterShape::Ball { diameter: 1.0 }, 2.0).unwrap();
    let buried = gouge(&part(&block, 0.0), &cutter, at(0.0, 0.0, 0.0), TOL).unwrap();
    assert!(buried.buried && buried.gouging, "{buried:?}");
    near(buried.depth, 7.0, TOL, "buried depth");

    let clear = gouge(&part(&pocket, 0.0), &cutter, at(0.0, 0.0, 0.05), TOL).unwrap();
    assert!(!clear.buried && !clear.gouging, "{clear:?}");
    near(clear.min_distance, 0.05, TOL, "pocket floor");

    let fixture = fixture(&seamed);
    let tool = assembly(cutter, 3.0, 1.0);
    let clear = clearance(&fixture, &tool, at(0.0, 0.0, 0.05), TOL).unwrap();
    assert!(clear.ok, "{clear:?}");
    near(clear.min_margin, 0.05, TOL, "gap over seamed floor");
    let scene = part(&seamed, 0.0);
    let hit = gouge(&scene, &tool, at(0.0, 0.0, -0.002), TOL).unwrap();
    assert!(hit.gouging, "{hit:?}");
    near(hit.min_distance, -0.002, TOL, "sub-tessellation overlap");
}

#[test]
fn fixture_machine_stock_and_early_exit() {
    let tool = assembly(
        Cutter::new(CutterShape::Flat { diameter: 1.0 }, 1.0).unwrap(),
        3.0,
        1.4,
    );
    let jaw = box_mesh(Point3::new(0.48, -2.0, -1.0), Point3::new(2.0, 2.0, 0.5));
    let upper = box_mesh(Point3::new(0.68, -2.0, 1.5), Point3::new(2.0, 2.0, 2.5));
    let pose = at(0.0, 0.0, 0.0);
    let mut scene = ClearanceScene::new();
    scene
        .add_mesh("raw stock", ObstacleKind::Stock, &jaw, 0.0)
        .unwrap();
    assert!(clearance(&scene, &tool, pose, TOL).unwrap().ok);
    scene
        .add_mesh("vise jaw", ObstacleKind::Fixture, &jaw, 0.0)
        .unwrap();
    scene
        .add_mesh("remaining stock", ObstacleKind::Stock, &upper, 0.0)
        .unwrap();
    scene
        .add_mesh("trunnion", ObstacleKind::Machine, &jaw, 0.05)
        .unwrap();

    let early = clearance_with_options(
        &scene,
        &tool,
        pose,
        TOL,
        ClearanceOptions {
            stop_at_first_violation: true,
            ..ClearanceOptions::default()
        },
    )
    .unwrap();
    assert!(!early.ok && !early.complete);
    assert_eq!(early.per_obstacle.len(), 2);
    let hit = early.worst.unwrap();
    assert_eq!(
        (
            hit.obstacle_name.as_str(),
            hit.obstacle_kind,
            hit.surface_class
        ),
        ("vise jaw", ObstacleKind::Fixture, SegmentRole::Cutting)
    );
    assert!(!gouge(&scene, &tool, pose, TOL).unwrap().gouging);

    let report = clearance(&scene, &tool, pose, TOL).unwrap();
    assert!(!report.ok && report.complete);
    let stock = report.per_obstacle[2].worst.as_ref().unwrap();
    assert_eq!(stock.tool_component, ComponentKind::Shank);
    assert!(stock.margin < 0.0);
    assert_eq!(report.worst.unwrap().obstacle_kind, ObstacleKind::Machine);
}

#[test]
fn reports_round_trip_and_batches_are_thread_stable() {
    let slab = floor();
    let mut scene = part(&slab, 0.2);
    scene
        .add_mesh("fixture", ObstacleKind::Fixture, &slab, 0.01)
        .unwrap();
    let tool = with_holder();
    let poses = [at(0.0, 0.0, 0.4), at(0.0, 0.0, 0.02), at(0.0, 0.0, -0.01)];
    let run = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                let clearances: Vec<_> = clearance_batch(&scene, &tool, &poses, TOL)
                    .into_iter()
                    .map(Result::unwrap)
                    .collect();
                let gouges: Vec<_> = gouge_batch(&scene, &tool, &poses, TOL)
                    .into_iter()
                    .map(Result::unwrap)
                    .collect();
                serde_json::to_vec(&(clearances, gouges)).unwrap()
            })
    };
    let one = run(1);
    assert_eq!(one, run(4));
    let (clearances, gouges): (Vec<ClearanceReport>, Vec<GougeReport>) =
        serde_json::from_slice(&one).unwrap();
    for (i, pose) in poses.into_iter().enumerate() {
        assert_eq!(clearances[i], clearance(&scene, &tool, pose, TOL).unwrap());
        assert_eq!(gouges[i], gouge(&scene, &tool, pose, TOL).unwrap());
    }
    let empty = ClearanceScene::new();
    let report = clearance(&empty, &tool, poses[0], TOL).unwrap();
    assert_eq!(
        report,
        serde_json::from_slice(&serde_json::to_vec(&report).unwrap()).unwrap()
    );
}

#[test]
fn facade_sign_and_typed_invalid_inputs() {
    let slab = floor();
    let part = part(&slab, 0.02);
    let fixture = fixture(&slab);
    let tool = with_holder();
    for scene in [&part, &fixture] {
        let facade = ClearanceChecker::new(
            scene,
            &tool,
            SweepOptions {
                tolerance: TOL,
                ..Default::default()
            },
        )
        .unwrap();
        fn send_sync<T: Send + Sync>(_: &T) {}
        send_sync(&facade);
        for z in [0.3, 0.01, -0.002, -0.2] {
            let pose = at(0.0, 0.0, z);
            let report = facade.pose_report(pose.tip, pose.axis).unwrap();
            assert_eq!(
                report.clearance,
                clearance(scene, &tool, pose, TOL).unwrap()
            );
            assert_eq!(report.gouge, gouge(scene, &tool, pose, TOL).unwrap());
            assert_eq!(
                facade.pose_margin(pose.tip, pose.axis) >= 0.0,
                report.clearance.ok && !report.gouge.gouging
            );
        }
        assert!(
            facade
                .pose_margin(Point3::splat(f64::NAN), Unit3::Z)
                .is_sign_negative()
        );
        assert!(gouge(scene, &tool, at(0.0, 0.0, 1.0), 0.0).is_err());
    }
}

#[test]
fn disjoint_cutting_bands_each_get_a_burial_probe() {
    use chipwise_cutter::{Profile, ProfilePoint, ProfileSegment};
    let meridian = [
        (0.0, 0.0),
        (0.3, 0.0),
        (0.3, 0.2),
        (0.0, 0.2),
        (0.0, 2.0),
        (0.3, 2.0),
        (0.3, 2.2),
    ]
    .map(|(r, z)| ProfilePoint::new(r, z));
    let segments = meridian
        .windows(2)
        .map(|pair| ProfileSegment::Line {
            start: pair[0],
            end: pair[1],
            role: SegmentRole::Cutting,
        })
        .collect();
    let cutter = Cutter::new(CutterShape::Generic(Profile::new(segments).unwrap()), 2.2).unwrap();
    let pose = at(0.0, 0.0, 0.0);
    let gap = box_mesh(Vec3::new(-0.1, -0.1, 0.9), Vec3::new(0.1, 0.1, 1.1));
    let clear = gouge(&part(&gap, 0.0), &cutter, pose, TOL).unwrap();
    assert!(!clear.gouging && !clear.buried, "{clear:?}");
    let above = box_mesh(Vec3::new(-1.0, -1.0, 1.5), Vec3::new(1.0, 1.0, 2.5));
    let hit = gouge(&part(&above, 0.0), &cutter, pose, TOL).unwrap();
    assert!(hit.gouging && hit.buried, "{hit:?}");
}

#[test]
fn tool_pose_maps_the_programmed_tip_and_axis_into_the_tool_frame() {
    use chipwise_geom::{PointIn, UnitIn};
    let pose = ToolPose {
        tip: Vec3::new(4.0, 5.0, 6.0),
        axis: tilted(0.59),
    };
    let frame = pose.to_tool_frame().unwrap();
    assert_eq!(frame, pose.to_tool_frame().unwrap());
    assert!(
        frame
            .apply_point(PointIn::new(pose.tip))
            .into_inner()
            .length()
            <= 1e-12
    );
    assert!(
        frame
            .apply_unit(UnitIn::new(pose.axis))
            .into_inner()
            .angle_to(&Unit3::Z)
            <= 1e-12
    );
}

#[test]
fn stock_snapshot_can_supply_cell_facets_without_a_bvh() {
    use chipwise_geom::Aabb3;

    struct Cell {
        bounds: Aabb3,
        facets: Vec<BoundaryTriangle>,
    }

    impl DistanceSource for Cell {
        fn bounds(&self) -> Option<Aabb3> {
            Some(self.bounds)
        }

        fn nearest_boundary(&self, point: Point3) -> Option<BoundaryPoint> {
            let mut nearest = point.clamp(self.bounds.min, self.bounds.max);
            if self.contains(point) {
                let mut distance = f64::INFINITY;
                for axis in 0..3 {
                    for end in [self.bounds.min, self.bounds.max] {
                        let gap = (point[axis] - end[axis]).abs();
                        if gap < distance {
                            distance = gap;
                            nearest = point;
                            nearest[axis] = end[axis];
                        }
                    }
                }
            }
            Some(BoundaryPoint {
                point: nearest,
                face_id: None,
            })
        }

        fn boundary_candidates(
            &self,
            _bounds: &Aabb3,
            visit: &mut dyn FnMut(BoundaryTriangle),
        ) -> Result<(), ContactError> {
            self.facets.iter().copied().for_each(visit);
            Ok(())
        }

        fn contains(&self, point: Point3) -> bool {
            self.bounds.min.cmplt(point).all() && self.bounds.max.cmpgt(point).all()
        }

        fn signed_distance_is_lipschitz(&self) -> bool {
            true
        }
    }

    let mut scene = ClearanceScene::new();
    let mesh = box_mesh(Vec3::new(-1.0, -1.0, 1.25), Vec3::new(1.0, 1.0, 4.0));
    let facets = (0..mesh.triangles().len() as u32)
        .map(|index| BoundaryTriangle {
            vertices: mesh.triangle(index).unwrap(),
            face_id: None,
        })
        .collect();
    scene
        .add_source(
            "occupied cell",
            ObstacleKind::Stock,
            Cell {
                bounds: mesh.bounds(),
                facets,
            },
            0.0,
            0.0,
        )
        .unwrap();
    drop(mesh);

    let tool = assembly(
        Cutter::new(CutterShape::Flat { diameter: 1.0 }, 1.0).unwrap(),
        3.0,
        1.0,
    );
    let hit = clearance(&scene, &tool, at(0.0, 0.0, 0.0), TOL).unwrap();
    assert!(!hit.ok);
    let contact = hit.worst.unwrap();
    assert_eq!(contact.tool_component, ComponentKind::Shank);
    assert!(contact.buried && contact.face_id.is_none());
    assert!(clearance(&scene, &tool, at(2.0, 0.0, 0.0), TOL).unwrap().ok);
}

#[test]
fn sub_tolerance_cutting_decisions_follow_the_gouge_threshold() {
    use clearance_support::mold::Seed;

    let slab = floor();
    let wall = wall();
    let shapes = [
        CutterShape::Flat { diameter: 2.0 },
        CutterShape::Ball { diameter: 2.0 },
        CutterShape::Bull {
            diameter: 2.0,
            corner_radius: 0.25,
        },
        CutterShape::Drill {
            diameter: 2.0,
            point_angle: FRAC_PI_2,
        },
        CutterShape::TaperedBall {
            ball_diameter: 2.0,
            half_angle: PI / 18.0,
            length: 2.0,
        },
    ];
    let mut seed = Seed(0x6465_6369_7369_6f6e);
    for shape in shapes {
        let cutter = Cutter::new(shape.clone(), 2.0).unwrap();
        for (normal, mesh) in [(Unit3::Z, &slab), (Unit3::X, &wall)] {
            let scene = part(mesh, 0.0);
            for (index, tol) in [0.0004, 0.003, 0.01].into_iter().enumerate() {
                for sample in 0..12 {
                    let tilt = 1.25 * seed.uniform();
                    let azimuth = PI * (seed.uniform() - 0.5);
                    let axis = Unit3::new(Vec3::new(
                        tilt.sin() * azimuth.cos(),
                        tilt.sin() * azimuth.sin(),
                        tilt.cos(),
                    ))
                    .unwrap();
                    let axial = axis.get().dot(normal.get());
                    let radial = axis.get().cross(normal.get()).length();
                    let (support, erosion) = plane_oracle(&shape, axial, radial);
                    let tangential = Vec3::Y * (seed.uniform() - 0.5);
                    for fraction in [0.0, -0.5, -0.9, -1.1, -1.2] {
                        let exact = fraction * tol;
                        let pose = ToolPose {
                            tip: tangential + normal.get() * (exact * erosion - support),
                            axis,
                        };
                        let report = gouge(&scene, &cutter, pose, tol).unwrap();
                        assert!(
                            report.lower_bound <= exact + 1e-10,
                            "{shape:?} {normal:?} {pose:?} {report:?}"
                        );
                        assert_eq!(
                            report.gouging,
                            fraction < -1.0,
                            "{shape:?} {normal:?} tol {tol}, distance {exact}, {pose:?} {report:?}"
                        );
                        if sample == index && matches!(fraction, -0.5 | -1.2) {
                            let end = ToolPose {
                                tip: pose.tip + Vec3::Y * 0.0173,
                                ..pose
                            };
                            let move_ = LinearMove::for_gouge(pose, end, &cutter).unwrap();
                            let result = swept_gouge(
                                &scene,
                                &cutter,
                                &move_,
                                SweepOptions {
                                    tolerance: tol,
                                    ..SweepOptions::default()
                                },
                            )
                            .unwrap();
                            assert!(result.lower_bound <= exact + tol + 1e-10);
                            assert!(
                                matches!(result.status, SweepStatus::Clear) && fraction == -0.5
                                    || matches!(result.status, SweepStatus::Violation { .. })
                                        && fraction == -1.2,
                                "{shape:?} {normal:?} tol {tol} distance {exact} {result:?}",
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn holder_and_shank_clearance_resolve_a_tenth_of_tolerance() {
    let assembly = with_holder();
    let ledge = box_mesh(Point3::new(1.2, -3.0, -8.0), Point3::new(4.0, 3.0, 0.0));
    let shank_wall = box_mesh(Point3::new(0.7, -3.0, 2.25), Point3::new(4.0, 3.0, 5.5));
    for tol in [0.0004, 0.003, 0.01] {
        for sign in [-1.0, 1.0] {
            let gap = sign * 0.1 * tol;
            for (mesh, pose, component) in [
                (&ledge, at(0.0, 0.0, -6.0 + gap), ComponentKind::Holder),
                (&shank_wall, at(-gap, 0.0, 0.0), ComponentKind::Shank),
            ] {
                let scene = part(mesh, 0.0);
                let report = clearance(&scene, &assembly, pose, tol).unwrap();
                assert_eq!(report.ok, sign > 0.0, "{component:?} gap {gap}: {report:?}");
                assert_eq!(report.worst.unwrap().tool_component, component);
                assert!(report.lower_bound <= gap + 1e-10);
                let facade = ClearanceChecker::new(
                    &scene,
                    &assembly,
                    SweepOptions {
                        tolerance: tol,
                        ..SweepOptions::default()
                    },
                )
                .unwrap();
                assert_eq!(facade.pose_margin(pose.tip, pose.axis) >= 0.0, sign > 0.0);
                let access = accessibility(
                    &scene,
                    &assembly,
                    pose.tip,
                    &[pose.axis],
                    AccessibilityOptions {
                        tolerance: tol,
                        ..AccessibilityOptions::default()
                    },
                )
                .unwrap();
                assert_eq!(access[0].ok, sign > 0.0);
            }
        }
    }
}
