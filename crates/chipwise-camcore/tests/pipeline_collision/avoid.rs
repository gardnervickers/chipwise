use chipwise_camcore::{
    axis::ObstacleKind as DecisionObstacle,
    link::{EntryStyle, LeadStyle, LinkOptions, StandardLinker, StockLinking},
    pipeline::{DirectRetractLinker, LinkRefusal, Linker, Omission, Projection},
    select::{Avoid, AvoidGeometry, Selection},
};
use chipwise_contact::gouge;
use chipwise_geom::Aabb3;
use chipwise_stockview::{AnalyticStock, StockBlank};
use chipwise_toolpath::{MachineEvent, Span};

use super::*;

#[test]
fn avoid_volume_uses_tilt_recovery_and_names_the_zone_on_failure() {
    let rotation = DQuat::from_rotation_x(30_f64.to_radians());
    let coupon = Coupon::new(rotation);
    let wall = Coupon::wall(12.0, rotation);
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&[]);
    let env = coupon.env(&bvh, &scene, &Admissible::All);
    let policy = normal_policy();
    let selection = Selection {
        avoid: vec![Avoid {
            name: "clamp-keepout".into(),
            geometry: AvoidGeometry::Volume(wall.clone()),
            clearance: 0.05,
        }],
        ..Selection::default()
    };

    let job = coupon.job(&policy, CollisionResponse::Fail);
    let selected = job.with_selection(&selection);
    let failure = resolve(&selected.as_input(), &env).unwrap_err();
    assert_eq!(failure.stage, Stage::Clearance);
    assert_eq!(failure.kind, PlanErrorKind::CollisionUnresolved);
    assert!(failure.location.is_some());
    assert!(failure.message.contains("Pass 0"), "{failure}");
    assert!(failure.message.contains("clamp-keepout"), "{failure}");

    let job = coupon.job(&policy, tilt_away());
    let selected = job.with_selection(&selection);
    let result = resolve(&selected.as_input(), &env).unwrap();
    assert_eq!(result.passes.len(), 1);
    assert!(
        result.passes[0]
            .axis_decisions
            .iter()
            .all(|decision| decision.collision_obstacle == Some(DecisionObstacle::Avoid)),
        "{result:?}"
    );
    let mut oracle = coupon.scene(&[]);
    oracle
        .add_mesh("keepout", ObstacleKind::Fixture, &wall, 0.05)
        .unwrap();
    coupon.assert_clear(&result, &oracle);
}

#[test]
fn both_linkers_retract_over_a_volume_that_blocks_the_cutting_chord() {
    let mut coupon = Coupon::new(DQuat::IDENTITY);
    coupon.pattern = TraceCurve::new(
        Polyline2::new([-4.0, -2.0, 2.0, 4.0].map(|x| Point2::new(x, 0.0)).to_vec()).unwrap(),
        0.05,
    );
    let zone = box_mesh(
        Point3::new(-0.25, -0.25, 0.1),
        Point3::new(0.25, 0.25, 0.8),
        DQuat::IDENTITY,
    );
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&[]);
    let mut env = coupon.env(&bvh, &scene, &Admissible::All);
    let policy = Fixed(Unit3::Z);
    let mut job = coupon.job(&policy, CollisionResponse::Trim);
    job.projection = Projection::CheckOnly;
    job.depth = 0.05;
    let selection = Selection {
        avoid: vec![Avoid {
            name: "workpiece keepout".into(),
            geometry: AvoidGeometry::Volume(zone.clone()),
            clearance: 0.05,
        }],
        ..Selection::default()
    };
    let selected = job.with_selection(&selection);
    let job = selected.as_input();
    let result = resolve(&job, &env).unwrap();
    assert_eq!(result.passes.len(), 2, "{result:?}");
    assert_eq!(result.passes[0].split_after, Some(SplitReason::Avoid));
    assert_eq!(result.passes[1].split_before, Some(SplitReason::Avoid));

    let mut oracle = ClearanceScene::new();
    oracle
        .add_mesh("keepout", ObstacleKind::Fixture, &zone, 0.05)
        .unwrap();
    let standard = StandardLinker::new(
        LinkOptions {
            stock: chipwise_camcore::link::StockOptions {
                margin: 0.0,
                ..Default::default()
            },
            ..Default::default()
        },
        None,
    );
    for linker in [&DirectRetractLinker as &dyn Linker, &standard] {
        let spans = linker.link(&result.passes, &job, &mut env).unwrap().path;
        let mut found_crossing = false;
        for span in spans {
            let Span::ConstantAxis { axis, moves } = span else {
                panic!("fixed-axis coupon produced a non-constant move");
            };
            for motion in moves {
                let [from, to] = [motion.curve.start(), motion.curve.end()];
                if from.x < 0.0 && to.x > 0.0 {
                    found_crossing = true;
                    assert!(!motion.kind.is_cutting());
                }
                // Sample every 0.05 mm, a twelfth of the zone with its
                // clearance, and no more than 100 steps on a long move.
                let steps = ((motion.curve.length() / 0.05).ceil() as u32).clamp(1, 100);
                for index in 0..=steps {
                    let pose = ToolPose {
                        tip: motion.curve.point_at(f64::from(index) / f64::from(steps)),
                        axis,
                    };
                    let report = clearance(&oracle, &coupon.assembly, pose, 1e-5).unwrap();
                    assert!(report.ok, "{motion:?} at {pose:?}: {report:?}");
                }
            }
        }
        assert!(found_crossing);
    }
}

#[test]
fn both_linkers_name_the_zone_when_the_selected_approach_is_blocked() {
    let mut coupon = Coupon::new(DQuat::IDENTITY);
    coupon.pattern = TraceCurve::new(
        Polyline2::new(vec![Point2::new(-0.5, 0.0), Point2::new(0.5, 0.0)]).unwrap(),
        0.05,
    );
    let zone = box_mesh(
        Point3::new(-2.0, -2.0, 12.0),
        Point3::new(2.0, 2.0, 13.0),
        DQuat::IDENTITY,
    );
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&[]);
    let mut env = coupon.env(&bvh, &scene, &Admissible::All);
    let policy = Fixed(Unit3::Z);
    let mut job = coupon.job(&policy, CollisionResponse::Fail);
    job.projection = Projection::CheckOnly;
    job.depth = 0.05;
    let selection = Selection {
        avoid: vec![Avoid {
            name: "bridge over part".into(),
            geometry: AvoidGeometry::Volume(zone),
            clearance: 0.1,
        }],
        ..Selection::default()
    };
    let selected = job.with_selection(&selection);
    let job = selected.as_input();
    let result = resolve(&job, &env).unwrap();
    let standard = StandardLinker::new(
        LinkOptions {
            stock: chipwise_camcore::link::StockOptions {
                margin: 0.0,
                ..Default::default()
            },
            entry: chipwise_camcore::link::EntryOptions {
                styles: vec![EntryStyle::Plunge],
                ..Default::default()
            },
            leads: chipwise_camcore::link::LeadOptions {
                inbound: vec![LeadStyle::None],
                ..Default::default()
            },
            ..Default::default()
        },
        None,
    );
    for linker in [&DirectRetractLinker as &dyn Linker, &standard] {
        let failure = linker.link(&result.passes, &job, &mut env).unwrap_err();
        assert_eq!(failure.stage, Stage::Linking);
        assert_eq!(failure.kind, PlanErrorKind::CollisionUnresolved);
        assert!(failure.message.contains("bridge over part"), "{failure}");
        assert!(failure.location.is_some_and(|at| at.z > 0.05));
        // The zone is named by type too, whatever the words say.
        assert_eq!(failure.link_refusal, Some(LinkRefusal::AvoidZone));
        assert_eq!(failure.finding().code.as_str(), "plan.avoid_zone");
    }
}

#[test]
fn finishing_omits_a_protected_face_entry_and_reports_partial_coverage() {
    let mut coupon = Coupon::new(DQuat::IDENTITY);
    let mut vertices = coupon.floor.vertices().to_vec();
    let offset = vertices.len() as u32;
    vertices
        .extend([[-2., -2.], [2., -2.], [2., 2.], [-2., 2.]].map(|[x, y]| Point3::new(x, y, 12.0)));
    let mut triangles = coupon.floor.triangles().to_vec();
    triangles.extend([
        [offset, offset + 1, offset + 2],
        [offset, offset + 2, offset + 3],
    ]);
    let mut faces = coupon.floor.faces().to_vec();
    faces.push(FaceInfo {
        id: FaceId(1),
        hint: SurfaceHint::Freeform,
    });
    let mut face_of = coupon.floor.face_of().to_vec();
    face_of.extend([FaceId(1); 2]);
    coupon.floor = TriMesh::new(
        vertices,
        triangles,
        face_of,
        faces,
        MeshBuildOptions::default(),
    )
    .unwrap();
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&[]);
    let mut env = coupon.env(&bvh, &scene, &Admissible::All);
    let policy = Fixed(Unit3::Z);
    let pattern = |y| {
        TraceCurve::new(
            Polyline2::new(vec![Point2::new(-0.5, y), Point2::new(0.5, y)]).unwrap(),
            0.05,
        )
    };
    let blocked = pattern(0.0);
    let clear = pattern(6.0);
    let job = OpInput {
        pattern: &blocked,
        projection: Projection::CheckOnly,
        depth: 0.05,
        ..coupon.job(&policy, CollisionResponse::Fail)
    };
    let selection = Selection {
        avoid: vec![Avoid {
            name: "finished roof".into(),
            geometry: AvoidGeometry::ProtectedFaces(vec![FaceId(1)]),
            clearance: 0.01,
        }],
        ..Selection::default()
    };
    let selected = job.with_selection(&selection);
    let mut passes = resolve(&selected.as_input(), &env).unwrap().passes;
    assert_eq!(passes.len(), 1);
    let clear = OpInput {
        pattern: &clear,
        ..job.clone()
    };
    let clear = clear.with_selection(&selection);
    let mut clear = resolve(&clear.as_input(), &env).unwrap().passes.remove(0);
    clear.info.id = 1;
    passes.push(clear);
    // Check both a blocked approach over an air entry and a target whose
    // incoming stock makes that approach unavailable in the first place.
    for stock_top in [0.0, 0.1] {
        let stock = AnalyticStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::new(-5.0, -5.0, -1.0),
                max: Point3::new(5.0, 5.0, stock_top),
            }),
            BUDGET.total(),
        )
        .unwrap();
        let linker = StandardLinker::new(
            LinkOptions {
                stock: chipwise_camcore::link::StockOptions {
                    linking: StockLinking::Incoming,
                    margin: 0.0,
                    ..Default::default()
                },
                schedule: chipwise_camcore::link::ScheduleOptions {
                    allow_partial_coverage: true,
                    ..Default::default()
                },
                entry: chipwise_camcore::link::EntryOptions {
                    styles: vec![EntryStyle::Plunge],
                    ..Default::default()
                },
                ..Default::default()
            },
            Some(&stock),
        );
        let (spans, report) = linker
            .link_with_report(&passes, &selected.as_input(), &mut env)
            .unwrap();
        assert_eq!(report.pieces.len(), 1);
        assert_eq!(report.pieces[0].pass_id, 1);
        // The band is reported as typed evidence, not as a comment.
        assert!(
            !spans
                .iter()
                .any(|span| matches!(span, Span::Event(MachineEvent::Comment(_)))),
            "{spans:?}"
        );
        let [band] = report.omitted.as_slice() else {
            panic!("{:?}", report.omitted)
        };
        assert_eq!(band.scope, Omission::Band { left: 1, of: 2 });
        assert!(band.at().is_some(), "{band:?}");
        let refused = linker
            .link(&passes[..1], &selected.as_input(), &mut env)
            .unwrap_err();
        assert_eq!(refused.kind, PlanErrorKind::NoAdmissibleEntry);
    }
}

#[test]
fn a_tilted_flat_leaves_height_without_extending_the_wall_sideways() {
    let rotation = DQuat::from_rotation_x(70_f64.to_radians());
    let axis = Unit3::new(rotation * Vec3::Z).unwrap();
    let mut coupon = Coupon::new(rotation);
    // A closed block ending at Y=0, with the two top triangles owned by
    // another operation. In chart space its top is at 0.55 + 0.4 = 0.95.
    let block = box_mesh(
        Point3::new(-2., 0., -1.),
        Point3::new(2., 3., 0.55),
        rotation,
    );
    let mut ids = block.face_of().to_vec();
    ids[2..4].fill(FaceId(1));
    let mut faces = block.faces().to_vec();
    faces.push(FaceInfo {
        id: FaceId(1),
        hint: SurfaceHint::Freeform,
    });
    coupon.floor = TriMesh::new(
        block.vertices().to_vec(),
        block.triangles().to_vec(),
        ids,
        faces,
        MeshBuildOptions::default(),
    )
    .unwrap();
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&[]);
    let env = coupon.env(&bvh, &scene, &Admissible::All);
    let policy = Fixed(axis);
    let trace = |y, z, geometry, clearance| {
        let pattern = TraceCurve::new(
            Polyline2::new(vec![Point2::new(-0.5, y), Point2::new(0.5, y)]).unwrap(),
            z,
        );
        let job = OpInput {
            pattern: &pattern,
            depth: z,
            projection: Projection::CheckOnly,
            ..coupon.job(&policy, CollisionResponse::Fail)
        };
        let selection = Selection {
            avoid: vec![Avoid {
                name: "top".into(),
                geometry,
                clearance,
            }],
            ..Selection::default()
        };
        let selected = job.with_selection(&selection);
        resolve(&selected.as_input(), &env)
            .map(|r| r.passes.len())
            .map_err(|e| e.kind)
    };
    let flat = || AvoidGeometry::ProtectedFlat {
        faces: vec![FaceId(1)],
        axis,
        allowance_mm: 0.4,
    };
    // A 0.5-radius ball clears the side by 0.06. An authored isotropic
    // keep-out at the same distance as the axial leave must still exclude it.
    assert_eq!(trace(-0.56, 0.05, flat(), 0.01), Ok(1));
    let isotropic = AvoidGeometry::ProtectedFaces(vec![FaceId(1)]);
    assert_eq!(
        trace(-0.56, 0.05, isotropic, 0.41),
        Err(PlanErrorKind::MotionRemoved)
    );
    // Both the rounded corner and the top of the retained material matter.
    assert_eq!(
        trace(-0.24, 0.65, flat(), 0.01),
        Err(PlanErrorKind::MotionRemoved)
    );
    assert_eq!(
        trace(1., 0.90, flat(), 0.01),
        Err(PlanErrorKind::MotionRemoved)
    );
    assert_eq!(trace(1., 0.99, flat(), 0.01), Ok(1));
    assert_eq!(
        trace(1., 0.99, flat(), 0.06),
        Err(PlanErrorKind::MotionRemoved)
    );
    let retained = || AvoidGeometry::RetainedFlat {
        faces: vec![FaceId(1)],
        axis,
        allowance_mm: 0.4,
    };
    assert_eq!(trace(1., 0.95, retained(), 0.0), Ok(1));
    assert_eq!(
        trace(1., 0.90, retained(), 0.0),
        Err(PlanErrorKind::CollisionUnresolved)
    );
}

#[test]
fn protected_face_respects_requested_cutting_clearance() {
    let mut coupon = Coupon::new(DQuat::IDENTITY);
    let mut vertices = coupon.floor.vertices().to_vec();
    let offset = vertices.len() as u32;
    vertices.extend([
        Point3::new(-0.2, 0.55, 0.2),
        Point3::new(0.2, 0.55, 0.2),
        Point3::new(0.2, 0.55, 1.0),
        Point3::new(-0.2, 0.55, 1.0),
    ]);
    let mut faces = coupon.floor.faces().to_vec();
    faces.push(FaceInfo {
        id: FaceId(1),
        hint: SurfaceHint::Freeform,
    });
    let mut triangles = coupon.floor.triangles().to_vec();
    triangles.extend([
        [offset, offset + 1, offset + 2],
        [offset, offset + 2, offset + 3],
    ]);
    let mut face_of = coupon.floor.face_of().to_vec();
    face_of.extend([FaceId(1); 2]);
    coupon.floor = TriMesh::new(
        vertices,
        triangles,
        face_of,
        faces,
        MeshBuildOptions::default(),
    )
    .unwrap();
    coupon.pattern = TraceCurve::new(
        Polyline2::new([-4.0, -2.0, 2.0, 4.0].map(|x| Point2::new(x, 0.0)).to_vec()).unwrap(),
        0.05,
    );
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&[]);
    let env = coupon.env(&bvh, &scene, &Admissible::All);
    let policy = Fixed(Unit3::Z);
    let mut job = coupon.job(&policy, CollisionResponse::Trim);
    job.projection = Projection::CheckOnly;
    job.depth = 0.05;
    assert_eq!(resolve(&job, &env).unwrap().passes.len(), 1);

    let selection = Selection {
        avoid: vec![Avoid {
            name: "protected side".into(),
            geometry: AvoidGeometry::Faces(vec![FaceId(1)]),
            clearance: 0.1,
        }],
        ..Selection::default()
    };
    let selected = job.with_selection(&selection);
    let result = resolve(&selected.as_input(), &env).unwrap();
    assert_eq!(result.passes.len(), 2, "{result:?}");
    assert_eq!(result.passes[0].split_after, Some(SplitReason::Avoid));
    let mut protection = selection;
    protection.avoid[0].geometry = AvoidGeometry::ProtectedFaces(vec![FaceId(1)]);
    job.collision_response = CollisionResponse::Fail;
    let selected = job.with_selection(&protection);
    let result = resolve(&selected.as_input(), &env).unwrap();
    assert_eq!(result.passes.len(), 2, "{result:?}");
    assert_eq!(result.passes[0].split_after, Some(SplitReason::Avoid));

    // A cutter that clears the face may still travel over its chart shadow.
    let raised_pattern = TraceCurve::new(coupon.pattern.chart_polyline.clone(), 2.0);
    let raised = OpInput {
        depth: 2.0,
        pattern: &raised_pattern,
        ..job
    };
    let raised = raised.with_selection(&protection);
    assert_eq!(resolve(&raised.as_input(), &env).unwrap().passes.len(), 1);

    let face = chipwise_geom::region::restrict_faces(&coupon.floor, &[FaceId(1)])
        .materialize(&coupon.floor)
        .unwrap();
    let mut oracle = ClearanceScene::new();
    oracle.add_part("protected side", &face, 0.0, 0.0).unwrap();
    for pass in &result.passes {
        for pair in pass.samples.windows(2) {
            let path = LinearMove::new(
                ToolPose {
                    tip: pair[0].tip,
                    axis: pair[0].axis,
                },
                ToolPose {
                    tip: pair[1].tip,
                    axis: pair[1].axis,
                },
                &coupon.assembly,
            )
            .unwrap();
            for i in 0..=100 {
                let report = gouge(
                    &oracle,
                    &coupon.assembly,
                    path.pose(f64::from(i) / 100.0),
                    1e-5,
                )
                .unwrap();
                assert!(report.min_distance >= 0.1, "{report:?}");
            }
        }
    }
}
