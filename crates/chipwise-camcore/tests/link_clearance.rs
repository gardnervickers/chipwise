//! Independent checks on the contact certificate passed to machine lowering.

use std::sync::Mutex;

use chipwise_camcore::{
    axis::{Admissible, SolverAxes},
    chart::PlaneChart,
    link::{ContactPoseClearance, LinkOptions, StandardLinker, lowering_clearance},
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanError, PlanErrorKind, plan},
};
use chipwise_contact::{ClearanceScene, ObstacleKind, SweepOptions};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{
    Aabb3, Bvh, Chart, FaceId, FaceInfo, MeshBuildOptions, Part, Point3, Rigid, SurfaceHint,
    TriMesh, Unit3, Vec3, glam::DQuat, tolerance::ToleranceBudget,
};
use chipwise_kinematics::{
    Joints, Kinematics, LowerOptions, Lowered, LoweredItem, LoweringError, MachineModel,
    PoseClearance, Setup, TcpMove, lower, profiles,
};
use chipwise_stockview::{
    AnalyticStock, BlankMesh, DexelSettings, DexelStock, StockBlank, StockView,
};
use chipwise_toolpath::{
    Clearance, CycleKind, Feed, HoleCycle, HoleTarget, MoveKind, OpId, Pose, PoseSample,
    RepositionReason, Span, ToolId, Toolpath,
};

#[test]
fn hole_cycles_link_at_r_then_above_an_obstructed_traverse() {
    let part = box_mesh(Point3::new(-8.0, -4.0, -5.0), Point3::new(8.0, 4.0, -3.0));
    let fixture = box_mesh(Point3::new(0.0, -0.5, -1.0), Point3::new(1.0, 0.5, 2.0));
    let mut scene = ClearanceScene::new();
    scene.add_part("part", &part, 0.0, 0.0).unwrap();
    scene
        .add_mesh("clamp", ObstacleKind::Fixture, &fixture, 0.0)
        .unwrap();
    let stock = stock_under_work();
    let env = PlanEnv {
        part: &part,
        part_bvh: &Bvh::new(&part),
        scene: &scene,
        pose_obstacles: None,
        assembly: &tool(),
        admissible: &Admissible::All,
        tolerance: ToleranceBudget::finishing(),
        stock: Some(&stock),
        cancellation: Default::default(),
        progress: None,
    };
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    let pattern = Poses(Vec::new());
    let job = operation(&chart, &pattern);
    let cycle = HoleCycle {
        kind: CycleKind::Drill,
        feed: Feed::PerMinute(100.0),
        dwell_s: None,
        peck: None,
        reentry: None,
        lift: None,
        shift: None,
        shift_angle: None,
        pitch: None,
    };
    let mut holes = [-6.0, -3.0, 5.0].map(|x| {
        (
            cycle,
            HoleTarget {
                top: Point3::new(x, 0.0, 0.5),
                depth: 2.5,
                retract: 3.5,
            },
        )
    });
    let linker = StandardLinker::new(LinkOptions::default(), Some(&stock));
    let spans = linker
        .link_cycles(Unit3::Z, &holes, None, &job, &env)
        .unwrap();
    let [
        approach,
        Span::Cycle { holes: near, .. },
        Span::ConstantAxis { moves, .. },
        Span::Cycle { holes: far, .. },
    ] = spans.as_slice()
    else {
        panic!("expected two R-plane holes followed by an initial-plane cycle: {spans:?}");
    };
    assert_eq!(approach.start_pose().unwrap().tip.z, 4.0);
    assert_eq!(near.len(), 2);
    assert!(near.iter().all(|hole| hole.retract == 0.0));
    assert_eq!(far[0].retract, 3.5);
    assert_eq!(moves.len(), 2);
    assert_eq!(moves[1].curve.start(), Point3::new(-3.0, 0.0, 4.0));
    assert_eq!(moves[1].curve.end(), Point3::new(5.0, 0.0, 4.0));

    // A transfer floor above the R plane keeps every move between holes at
    // the initial plane: no hole returns to R. One at the R plane changes
    // nothing.
    let floored = |z: f64| {
        StandardLinker::new(
            LinkOptions {
                clearance: chipwise_camcore::link::ClearanceOptions {
                    cycle_transfer_floor_point: Some(Point3::new(0.0, 0.0, z)),
                    ..Default::default()
                },
                ..Default::default()
            },
            Some(&stock),
        )
        .link_cycles(Unit3::Z, &holes, None, &job, &env)
        .unwrap()
    };
    let raised = floored(2.0);
    let returns: Vec<f64> = raised
        .iter()
        .flat_map(|span| match span {
            Span::Cycle { holes, .. } => holes.iter().map(|hole| hole.retract).collect(),
            _ => Vec::new(),
        })
        .collect();
    assert_eq!(returns, [3.5, 3.5, 3.5], "{raised:?}");
    assert_eq!(floored(0.5), spans);

    // One lower station clears the stock, one enters it. Both retain the
    // original drilling depth, and transfers involving the lower station
    // use the common initial plane.
    let local = linker
        .link_cycles_with_local_approaches(
            Unit3::Z,
            &holes,
            None,
            &job,
            &env,
            &[0.75, 1.75, 0.0],
            None,
        )
        .unwrap();
    let targets: Vec<_> = local
        .iter()
        .flat_map(|span| match span {
            Span::Cycle { holes, .. } => holes.as_slice(),
            _ => &[],
        })
        .collect();
    assert_eq!(targets.len(), 3);
    assert_eq!(targets[0].top.z, -0.25);
    assert_eq!(targets[1].top.z, holes[1].1.top.z);
    assert_eq!(targets[2].top.z, holes[2].1.top.z);
    assert!(targets.iter().all(|hole| hole.top.z - hole.depth == -2.0));
    assert!(targets.iter().all(|hole| hole.top.z + hole.retract == 4.0));

    // A valid approach can still drive the drill through the part.
    holes[0].1.depth = 4.0;
    let gouge = linker
        .link_cycles(Unit3::Z, &holes, None, &job, &env)
        .unwrap_err();
    assert_eq!(gouge.kind, PlanErrorKind::HolePartCollision);
    assert!(gouge.message.contains("gouge the part"), "{gouge}");

    holes[0].1.top.z = -1.1;
    holes[0].1.depth = 0.9;
    holes[0].1.retract = 5.1;
    let blocked = linker
        .link_cycles(Unit3::Z, &holes, None, &job, &env)
        .unwrap_err();
    assert_eq!(blocked.kind, PlanErrorKind::CollisionUnresolved);
    assert_eq!(blocked.location, Some(holes[0].1.top));
    let finding = blocked.finding();
    let [x, y, z] = finding.at.unwrap().xyz;
    let ball_center = holes[0].1.top + Vec3::Z;
    assert!(ball_center.distance(Point3::new(x, y, z)) < 1.);
    assert!(z > holes[0].1.top.z && z < -1.);
    assert!(finding.source.is_none() && finding.move_fraction.is_none());
}

#[test]
fn side_drilling_clears_local_stock_but_raises_over_a_ridge_between_holes() {
    // On the side setup the low faces end at X=-0.5. All four R stations
    // at X=0 are clear, but the stock ridge crosses the route between the
    // inner pair. The ridge isn't in the design part's clearance scene.
    let part = box_mesh(Point3::new(-1.8, -9.0, -2.0), Point3::new(-1.5, -3.0, 2.0));
    let boxes = [(-10.0, -2.0, -0.5), (0.0, 1.0, 1.0), (3.0, 10.0, -0.5)];
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for (y_min, y_max, x_max) in boxes {
        let body = box_mesh(
            Point3::new(-2.0, y_min, -3.0),
            Point3::new(x_max, y_max, 3.0),
        );
        let offset = vertices.len() as u32;
        vertices.extend(body.vertices().iter().map(|p| p.to_array()));
        triangles.extend(body.triangles().iter().map(|t| t.map(|i| i + offset)));
    }
    let blank = BlankMesh::new(vertices, triangles).unwrap();
    let (min, max) = blank.bounds();
    let stock = DexelStock::from_blank(
        StockBlank::Box(Aabb3 {
            min: min.into(),
            max: max.into(),
        }),
        Some(&blank),
        DexelSettings {
            spacing: Some(0.1),
            finish_tolerance: 0.01,
        },
    )
    .unwrap();
    let mut scene = ClearanceScene::new();
    scene.add_part("part", &part, 0.0, 0.0).unwrap();
    let env = PlanEnv {
        part: &part,
        part_bvh: &Bvh::new(&part),
        scene: &scene,
        pose_obstacles: None,
        assembly: &tool(),
        admissible: &Admissible::All,
        tolerance: ToleranceBudget::finishing(),
        stock: Some(&stock),
        cancellation: Default::default(),
        progress: None,
    };
    let chart = PlaneChart::new(Rigid::from_axes(Point3::ZERO, Unit3::Y, Unit3::Z, 1e-9).unwrap());
    let pattern = Poses(Vec::new());
    let job = operation(&chart, &pattern);
    let cycle = HoleCycle {
        kind: CycleKind::Drill,
        feed: Feed::PerMinute(100.0),
        dwell_s: None,
        peck: None,
        reentry: None,
        lift: None,
        shift: None,
        shift_angle: None,
        pitch: None,
    };
    let holes = [-8.0, -4.0, 5.0, 8.0].map(|y| {
        (
            cycle,
            HoleTarget {
                top: Point3::new(0.0, y, 0.0),
                depth: 1.2,
                retract: 3.0,
            },
        )
    });
    let spans = StandardLinker::new(LinkOptions::default(), Some(&stock))
        .link_cycles(Unit3::X, &holes, None, &job, &env)
        .unwrap();

    let [
        _,
        Span::Cycle { holes: before, .. },
        Span::ConstantAxis { moves, .. },
        Span::Cycle { holes: after, .. },
        _,
    ] = spans.as_slice()
    else {
        panic!("expected a local pair on each side of a raised transfer: {spans:?}");
    };
    assert_eq!(before.len(), 2);
    assert_eq!(after.len(), 2);
    assert!(before.iter().chain(after).all(|hole| hole.retract == 0.0));
    assert_eq!(moves.len(), 3);
    assert_eq!(moves[1].curve.start(), Point3::new(3.0, -4.0, 0.0));
    assert_eq!(moves[1].curve.end(), Point3::new(3.0, 5.0, 0.0));
}

/// The second of two grouped holes meets a clamp. At the bottom the
/// assembly ends at Z14, so only the interior of the plunge can reach the
/// higher clamp. The lower one catches the tip at bottom before a dwell.
#[test]
fn hole_preview_keeps_the_witness_on_the_blocked_plunge() {
    use chipwise_finding::{Body, CyclePhase, Frame};
    let part = box_mesh(Point3::new(-8., -4., -5.), Point3::new(8., 4., -3.));
    let stock = stock_under_work();
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    let pattern = Poses(Vec::new());
    let job = operation(&chart, &pattern);
    let linker = StandardLinker::new(LinkOptions::default(), Some(&stock));
    for (kind, tip_z, fraction) in [(CycleKind::Drill, 17., 0.5), (CycleKind::Dwell, 2., 1.)] {
        let fixture = box_mesh(
            Point3::new(4.5, -0.5, tip_z + 0.5),
            Point3::new(5.5, 0.5, tip_z + 1.5),
        );
        let mut scene = ClearanceScene::new();
        scene.add_part("part", &part, 0., 0.).unwrap();
        scene
            .add_mesh("clamp", ObstacleKind::Fixture, &fixture, 0.)
            .unwrap();
        let env = PlanEnv {
            part: &part,
            part_bvh: &Bvh::new(&part),
            scene: &scene,
            pose_obstacles: None,
            assembly: &tool(),
            admissible: &Admissible::All,
            tolerance: ToleranceBudget::finishing(),
            stock: Some(&stock),
            cancellation: Default::default(),
            progress: None,
        };
        let cycle = HoleCycle {
            kind,
            feed: Feed::PerMinute(100.),
            dwell_s: (kind == CycleKind::Dwell).then_some(0.5),
            peck: None,
            reentry: None,
            lift: None,
            shift: None,
            shift_angle: None,
            pitch: None,
        };
        let holes = [-5., 5.].map(|x| {
            (
                cycle,
                HoleTarget {
                    top: Point3::new(x, 0., 32.),
                    depth: 30.,
                    retract: 4.,
                },
            )
        });
        let mut blocked = Vec::new();
        let path = linker
            .preview_cycles(Unit3::Z, &holes, None, &job, &env, &mut blocked)
            .unwrap();
        let [(span, item, error)] = blocked.as_slice() else {
            panic!("{blocked:?}")
        };
        assert!(matches!(&path[*span], Span::Cycle { holes, .. } if holes.len() == 2));
        assert_eq!(*item, 1);
        let f = error.finding();
        assert_eq!(f.at.unwrap().frame, Frame::Part);
        assert_eq!(f.at.unwrap().xyz, [5., 0., tip_z]);
        assert_eq!(f.move_fraction.unwrap().get(), fraction);
        assert_eq!(f.cycle_stroke.unwrap().phase, CyclePhase::Plunge);
        assert_eq!(f.body, Some(Body::Fixture("clamp".into())));
        assert!(f.blocks_post());
        let strict = linker
            .link_cycles(Unit3::Z, &holes, None, &job, &env)
            .unwrap_err();
        assert_eq!(strict.finding(), f);
        assert!(
            matches!(error.kind, PlanErrorKind::HoleFixtureCollision { bottom, .. } if bottom.z == 2.)
        );

        // The same interior obstruction on a rapid approach still refuses
        // the whole path. Its witness does not belong to the hole stroke.
        if kind == CycleKind::Drill {
            let approach = HoleTarget {
                top: Point3::new(5., 0., 2.),
                depth: 1.,
                retract: 30.,
            };
            let mut contacts = Vec::new();
            let rapid = linker
                .preview_cycles(
                    Unit3::Z,
                    &[(cycle, approach)],
                    None,
                    &job,
                    &env,
                    &mut contacts,
                )
                .unwrap_err()
                .finding();
            assert!(contacts.is_empty());
            assert_eq!(rapid.at, f.at);
            assert_eq!(rapid.body, f.body);
            assert!(rapid.cycle_stroke.is_none());
            assert!(rapid.blocks_post());
        }
    }
}

#[test]
fn a_linker_cannot_replace_the_incoming_stock_for_approval() {
    use chipwise_camcore::pipeline::{DirectRetractLinker, Linked, Linker, ResolvedPass, resolve};
    use chipwise_toolpath::Move;
    struct Replace;
    impl Linker for Replace {
        fn link(
            &self,
            _: &[ResolvedPass],
            _: &OpInput<'_>,
            env: &mut PlanEnv<'_>,
        ) -> Result<Linked<Vec<Span>>, PlanError> {
            env.stock = None;
            Ok(Linked::whole(vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![Move {
                    curve: chipwise_geom::Curve3::line(
                        Point3::new(-1., 0., -1.25),
                        Point3::new(1., 0., -1.25),
                    )
                    .unwrap(),
                    kind: MoveKind::Link,
                    feed: Feed::PerMinute(100.),
                    tag: Default::default(),
                }],
            }]))
        }
    }
    let stock = stock_under_work();
    let wrong = AnalyticStock::new(
        StockBlank::Box(Aabb3 {
            min: Point3::new(-12., -3., -5.),
            max: Point3::new(24., 3., -1.5),
        }),
        0.005,
    )
    .unwrap();
    let part = box_mesh(Point3::new(-8., -4., -5.), Point3::new(8., 4., -3.));
    let mut scene = ClearanceScene::new();
    scene.add_part("part", &part, 0., 0.).unwrap();
    scene
        .add_source(
            "stock",
            ObstacleKind::Stock,
            stock.distance_source().unwrap(),
            0.,
            0.,
        )
        .unwrap();
    let mut env = PlanEnv {
        part: &part,
        part_bvh: &Bvh::new(&part),
        scene: &scene,
        pose_obstacles: None,
        assembly: &tool(),
        admissible: &Admissible::All,
        tolerance: ToleranceBudget::finishing(),
        stock: Some(&stock),
        cancellation: Default::default(),
        progress: None,
    };
    let rows = Poses(vec![
        [-1., 1.]
            .map(|x| PoseSample {
                tip: Point3::new(x, 0., 1.),
                axis: Unit3::Z,
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(250.),
                contact: None,
                tag: Default::default(),
            })
            .to_vec(),
    ]);
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    let job = operation(&chart, &rows);
    let resolved = resolve(&job, &env).unwrap();
    let passes = &resolved.passes;
    let standard = StandardLinker::new(LinkOptions::default(), Some(&wrong));
    let mismatch = standard.link_with_report(passes, &job, &env).unwrap_err();
    assert_eq!(mismatch.kind, PlanErrorKind::CollisionUnresolved);
    assert!(mismatch.message.contains("differs"), "{mismatch}");
    DirectRetractLinker.link(passes, &job, &mut env).unwrap();
    let blocked = plan(&job, &mut env, &Replace).unwrap_err();
    assert_eq!(
        blocked.kind,
        PlanErrorKind::CollisionUnresolved,
        "{blocked}"
    );
    assert!(env.stock.is_none());
    for linker in [
        &DirectRetractLinker as &dyn Linker,
        &StandardLinker::new(LinkOptions::default(), None),
    ] {
        let missing = linker.link(passes, &job, &mut env).unwrap_err();
        assert_eq!(missing.kind, PlanErrorKind::CollisionUnresolved);
        assert!(missing.message.contains("incoming stock view"), "{missing}");
    }
}

#[test]
fn linked_table_table_covers_start_orientation_change_and_end() {
    let machine = profiles::named("xyzac-table-table").unwrap();
    let setup = Setup {
        start_joints: Some([-13.0, -4.0, 4.0, 15.0, 0.0, 0.0]),
        ..Setup::default()
    };
    let kin = machine.kinematics(&setup).unwrap();
    let part = box_mesh(Point3::new(-12.0, -3.0, -5.0), Point3::new(12.0, 3.0, -2.0));
    let fixture = box_mesh(Point3::new(-3.0, 2.5, -1.0), Point3::new(3.0, 5.0, 1.5));
    let assembly = tool();
    let stock = stock_under_work();
    let rows = Poses(vec![
        [-9.0, -7.0]
            .map(|x| sample(kin.as_ref(), [x, -2.0, 1.0, 15.0, 0.0, 0.0]))
            .to_vec(),
        [7.0, 9.0]
            .map(|x| sample(kin.as_ref(), [x, -2.0, 1.0, 25.0, 0.0, 15.0]))
            .to_vec(),
    ]);
    for with_fixture in [false, true] {
        let mut scene = ClearanceScene::new();
        scene.add_part("part", &part, 0.0, 0.0).unwrap();
        let stock = with_fixture.then_some(&stock as &dyn StockView);
        if let Some(stock) = stock {
            scene
                .add_source(
                    "current stock",
                    ObstacleKind::Stock,
                    stock.distance_source().unwrap(),
                    0.0,
                    0.0,
                )
                .unwrap();
        }
        if with_fixture {
            scene
                .add_mesh("clamp", ObstacleKind::Fixture, &fixture, 0.0)
                .unwrap();
        }
        let mut path = linked(&part, &scene, &assembly, stock, &rows);
        assert!(path.spans.iter().any(|span| matches!(
            span,
            Span::Reposition {
                reason: RepositionReason::OrientationChange,
                ..
            }
        )));
        let from = path.end_pose().unwrap();
        path.spans.push(Span::Reposition {
            from,
            to: Pose {
                tip: from.tip + 3.0 * Vec3::X,
                axis: from.axis,
            },
            via: Clearance::Plane {
                point: from.tip + 2.0 * Vec3::Z,
                normal: Unit3::Z,
            },
            reason: RepositionReason::End,
        });
        let certificate = lowering_clearance(&scene, &assembly, stock).unwrap();
        let checked = check_every_reposition(
            &path,
            &machine,
            &setup,
            kin.as_ref(),
            &certificate,
            &[
                RepositionReason::Start,
                RepositionReason::OrientationChange,
                RepositionReason::End,
            ],
        );
        assert_eq!(
            certificate
                .lower(&[path], &machine, &setup, &LowerOptions::default())
                .unwrap(),
            checked
        );
    }
}

#[test]
fn linked_xyzac_tight_covers_rewind_retract_unwind_and_approach() {
    let machine = profiles::named("xyzac-tight").unwrap();
    let setup = Setup {
        start_joints: Some([-4.0, 0.0, 4.0, 20.0, 0.0, 0.0]),
        ..Setup::default()
    };
    let kin = machine.kinematics(&setup).unwrap();
    let part = box_mesh(Point3::new(-12.0, -3.0, -5.0), Point3::new(20.0, 3.0, -2.0));
    let stock = stock_under_work();
    let mut scene = ClearanceScene::new();
    scene.add_part("part", &part, 0.0, 0.0).unwrap();
    scene
        .add_source(
            "current stock",
            ObstacleKind::Stock,
            stock.distance_source().unwrap(),
            0.0,
            0.0,
        )
        .unwrap();
    let assembly = tool();
    let rows = Poses(vec![
        (0..=81)
            .map(|i| {
                let travel = f64::from(i);
                sample(
                    kin.as_ref(),
                    [travel / 5.0, 0.0, 1.0, 20.0, 0.0, travel * 5.0],
                )
            })
            .collect(),
    ]);
    let path = linked(&part, &scene, &assembly, Some(&stock), &rows);
    let certificate = lowering_clearance(&scene, &assembly, Some(&stock)).unwrap();
    let checked = check_every_reposition(
        &path,
        &machine,
        &setup,
        kin.as_ref(),
        &certificate,
        &[RepositionReason::Start, RepositionReason::Rewind],
    );
    let rewind = checked
        .items
        .iter()
        .find_map(|item| match item {
            LoweredItem::Reposition(item) if item.reason == RepositionReason::Rewind => Some(item),
            _ => None,
        })
        .unwrap();
    let [retract, unwind, .., approach] = rewind.expanded.as_slice() else {
        panic!("rewind must include its withdrawal, rotation and approach")
    };
    assert_eq!(retract.semantic, MoveKind::Retract);
    assert_eq!(unwind.semantic, MoveKind::Link);
    assert_eq!(approach.semantic, MoveKind::Lead);
    assert_eq!(unwind.from[..3], unwind.to[..3]);
    assert!((unwind.from[5] - unwind.to[5]).abs() >= 180.0);
}

#[test]
fn fixture_blocks_the_automatic_start_retract() {
    let machine = profiles::named("xyzac-table-table").unwrap();
    let start = [-10.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    let setup = Setup {
        start_joints: Some(start),
        ..Setup::default()
    };
    let kin = machine.kinematics(&setup).unwrap();
    let part = box_mesh(Point3::new(14.0, -3.0, -5.0), Point3::new(24.0, 3.0, -2.0));
    let fixture = box_mesh(Point3::new(-11.0, -1.0, 14.0), Point3::new(-9.0, 1.0, 15.0));
    let mut scene = ClearanceScene::new();
    scene.add_part("part", &part, 0.0, 0.0).unwrap();
    scene
        .add_mesh("overhead fixture", ObstacleKind::Fixture, &fixture, 0.0)
        .unwrap();
    let stock = stock_under_work();
    let assembly = tool();
    let rows = Poses(vec![
        [17.0, 20.0]
            .map(|x| sample(kin.as_ref(), [x, 0.0, 1.0, 0.0, 0.0, 0.0]))
            .to_vec(),
    ]);
    let path = linked(&part, &scene, &assembly, Some(&stock), &rows);
    let options = LowerOptions::default();
    assert_eq!(options.rewind_distance_mm, 10.0);
    let unchecked = lower(
        std::slice::from_ref(&path),
        &machine,
        &setup,
        &options,
        None,
    )
    .unwrap();
    let LoweredItem::Reposition(item) = &unchecked.items[0] else {
        panic!("start position must cause automatic clearance")
    };
    assert_eq!(item.reason, RepositionReason::Start);
    let first = &item.expanded[0];
    assert_eq!(first.semantic, MoveKind::Retract);
    assert!(first.to[2] >= 10.0);

    let certificate = lowering_clearance(&scene, &assembly, Some(&stock)).unwrap();
    assert!(certificate.pose_margin(tip(start), Unit3::Z) > 0.0);
    assert!(certificate.pose_margin(tip(start) + 6.0 * Vec3::Z, Unit3::Z) < 0.0);
    let error = certificate
        .lower(std::slice::from_ref(&path), &machine, &setup, &options)
        .unwrap_err();
    assert!(matches!(error, LoweringError::RepositionBlocked { at }
        if at.tip == tip(start) && at.op_id == path.op));
}

#[test]
fn table_table_reposition_uses_the_contact_certificate_to_raise_clearance() {
    let machine = profiles::named("xyzac-table-table").unwrap();
    let setup = Setup::default();
    let kinematics = machine.kinematics(&setup).unwrap();
    let (path, from, to) = reposition(kinematics.as_ref());
    let assembly = tool();
    let part = box_mesh(Point3::new(-2.0, -3.0, -2.0), Point3::new(2.0, 3.0, 7.0));
    let mut scene = ClearanceScene::new();
    scene.add_part("raised part", &part, 0.0, 0.0).unwrap();
    let certificate =
        ContactPoseClearance::new(&scene, &assembly, None, SweepOptions::default()).unwrap();
    let options = LowerOptions {
        clearance_radius_mm: certificate.clearance_radius_mm(),
        ..LowerOptions::default()
    };
    let unchecked = lower(
        std::slice::from_ref(&path),
        &machine,
        &setup,
        &options,
        None,
    )
    .unwrap();
    let checked = lower(&[path], &machine, &setup, &options, Some(&certificate)).unwrap();
    let [LoweredItem::Reposition(unchecked)] = unchecked.items.as_slice() else {
        panic!("missing unchecked reposition");
    };
    let [LoweredItem::Reposition(checked)] = checked.items.as_slice() else {
        panic!("missing certified reposition");
    };
    assert_eq!(checked.reason, RepositionReason::OrientationChange);
    assert!(matches!(unchecked.via, Clearance::Plane { point, .. } if point.z == 3.0));
    assert!(matches!(checked.via, Clearance::Plane { point, .. } if point.z > 7.0));
    let tip = |j: [f64; 6]| Point3::new(j[0], j[1], j[2]);
    assert!(tip(checked.expanded.first().unwrap().from).distance(from.tip) < 1e-6);
    assert!(tip(checked.expanded.last().unwrap().to).distance(to.tip) < 1e-6);
    assert!(checked.expanded.iter().any(|motion| {
        motion.from[3..] != motion.to[3..] && tip(motion.from) == tip(motion.to)
    }));
}

#[test]
fn table_table_reposition_rejects_stock_even_at_the_cutting_edge() {
    let machine = profiles::named("xyzac-table-table").unwrap();
    let setup = Setup::default();
    let kinematics = machine.kinematics(&setup).unwrap();
    let (path, from, _) = reposition(kinematics.as_ref());
    let assembly = tool();
    let scene = ClearanceScene::new();
    let stock = AnalyticStock::new(
        StockBlank::Box(Aabb3 {
            min: from.tip + Point3::new(-2.0, -2.0, -0.5),
            max: from.tip + Point3::new(2.0, 2.0, 1.5),
        }),
        0.005,
    )
    .unwrap();
    let certificate =
        ContactPoseClearance::new(&scene, &assembly, Some(&stock), SweepOptions::default())
            .unwrap();
    let options = LowerOptions {
        clearance_radius_mm: certificate.clearance_radius_mm(),
        ..LowerOptions::default()
    };
    assert!(certificate.pose_margin(from.tip, from.axis) < 0.0);
    let error = lower(&[path], &machine, &setup, &options, Some(&certificate)).unwrap_err();
    assert!(matches!(error, LoweringError::RepositionBlocked { at } if at.tip == from.tip));
}

#[test]
fn contact_provider_uses_the_lowering_displacement_bound() {
    let obstacle = box_mesh(Point3::splat(-1.0), Point3::ONE);
    let mut scene = ClearanceScene::new();
    scene.add_part("obstacle", &obstacle, 0.0, 0.0).unwrap();
    let assembly = tool();
    let certificate =
        ContactPoseClearance::new(&scene, &assembly, None, SweepOptions::default()).unwrap();
    let poses = [(Point3::new(5.0, 0.0, 2.0), Unit3::Z); 2];
    assert!(certificate.path_clear(&poses, &[0.0]).is_ok());
    assert_eq!(certificate.path_clear(&poses, &[50.0]), Err(0));
    assert_eq!(certificate.path_clear(&poses, &[f64::NAN]), Err(0));
}

/// A turn about a line is cleared when the whole assembly stays outside
/// the cylinder about that line that encloses every obstacle, by the
/// turn's travel; otherwise it is left to the step-by-step checks.
#[test]
fn contact_provider_clears_a_turn_outside_the_obstacles_cylinder() {
    let obstacle = box_mesh(Point3::splat(-1.0), Point3::ONE);
    let mut scene = ClearanceScene::new();
    scene.add_part("obstacle", &obstacle, 0.0, 0.0).unwrap();
    let assembly = tool();
    let certificate =
        ContactPoseClearance::new(&scene, &assembly, None, SweepOptions::default()).unwrap();
    let turn = |tip: Point3, axis: Unit3, travel: f64| {
        certificate.rotation_is_clear(Point3::ZERO, Unit3::X, tip, axis, travel)
    };
    let down = -Unit3::Z;
    // Pointing away from the line, or along it, well clear of the box.
    assert!(turn(Point3::new(0.0, 0.0, 20.0), Unit3::Z, 0.5));
    assert!(turn(Point3::new(0.0, 0.0, 20.0), Unit3::X, 0.5));
    // Pointing at the line: the shank's far end still clears the box.
    assert!(turn(Point3::new(0.0, 0.0, 20.0), down, 0.5));
    // The shank reaches past the box's corners, or the tip comes too close,
    // or the turn's travel takes it into the box's cylinder.
    assert!(!turn(Point3::new(0.0, 0.0, 10.0), down, 0.5));
    assert!(!turn(Point3::new(0.0, 0.0, 2.0), Unit3::Z, 0.5));
    assert!(!turn(Point3::new(0.0, 0.0, 20.0), Unit3::Z, 18.0));
}

/// A round bar holds its stock within its radius of its axis, closer than
/// the corners of its box. A tool turning about the bar just outside it is
/// cleared, over the uncut blank and over sampled stock alike.
#[test]
fn contact_provider_clears_a_turn_just_outside_a_round_bar() {
    let scene = ClearanceScene::new();
    let assembly = tool();
    let blank = StockBlank::Cylinder {
        start: Point3::ZERO,
        end: Point3::new(40.0, 0.0, 0.0),
        radius: 10.0,
    };
    let analytic = AnalyticStock::new(blank, 0.005).unwrap();
    let sampled = DexelStock::new(
        blank,
        DexelSettings {
            spacing: Some(0.25),
            finish_tolerance: 0.01,
        },
    )
    .unwrap();
    let stocks: [&dyn StockView; 2] = [&analytic, &sampled];
    for stock in stocks {
        let certificate =
            ContactPoseClearance::new(&scene, &assembly, Some(stock), SweepOptions::default())
                .unwrap();
        let turn = |center: Point3, height: f64| {
            let tip = center + Point3::new(20.0, 0.0, height);
            certificate.rotation_is_clear(center, Unit3::X, tip, Unit3::Z, 0.1)
        };
        // The box's corners reach 14.1 mm from the axis; the bar 10 mm,
        // and what a sampled model may hold beyond it under 0.4 mm more.
        // The tool is 1 mm in radius.
        assert!(turn(Point3::ZERO, 12.0));
        assert!(!turn(Point3::ZERO, 11.05));
        // About a line beside the axis the bar reaches 15 mm.
        let beside = Point3::new(0.0, 5.0, 0.0);
        assert!(turn(beside, 17.0));
        assert!(!turn(beside, 16.05));
    }
}

struct Poses(Vec<Vec<PoseSample>>);

impl Pattern for Poses {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Ok(self
            .0
            .iter()
            .enumerate()
            .map(|(index, samples)| Pass::Poses {
                info: PassInfo::cut(u32::try_from(index).unwrap(), 1.0),
                samples: samples.clone(),
            })
            .collect())
    }
}

fn linked(
    part: &TriMesh,
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    stock: Option<&dyn StockView>,
    pattern: &Poses,
) -> Toolpath {
    let chart = PlaneChart::new(
        Rigid::<Chart, Part>::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap(),
    );
    let bvh = Bvh::new(part);
    let mut env = PlanEnv {
        pose_obstacles: None,
        part,
        part_bvh: &bvh,
        scene,
        assembly,
        admissible: &Admissible::All,
        tolerance: ToleranceBudget::finishing(),
        stock,
        cancellation: Default::default(),
        progress: None,
    };
    let job = operation(&chart, pattern);
    plan(
        &job,
        &mut env,
        &StandardLinker::new(LinkOptions::default(), stock),
    )
    .unwrap()
    .path
}

fn operation<'a>(chart: &'a PlaneChart, pattern: &'a Poses) -> OpInput<'a> {
    OpInput {
        op: OpId("linked clearance".into()),
        tool: ToolId("cutter".into()),
        chart,
        region: None,
        policy: &SolverAxes,
        projection: Default::default(),
        fit_located_arcs: false,
        pattern,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: 1.0,
        feeds: MoveFeeds {
            cut: 250.0,
            lead: 120.0,
            plunge: 80.0,
            ramp: 150.0,
            link: 400.0,
            retract: 300.0,
            rapid: None,
        },
        clearance_margin: 1.0,
        parameters: Default::default(),
    }
}

fn stock_under_work() -> AnalyticStock {
    AnalyticStock::new(
        StockBlank::Box(Aabb3 {
            min: Point3::new(-12.0, -3.0, -5.0),
            max: Point3::new(24.0, 3.0, -1.0),
        }),
        0.005,
    )
    .unwrap()
}

fn tip([x, y, z, ..]: Joints) -> Point3 {
    Point3::new(x, y, z)
}

fn direction(kin: &dyn Kinematics, joints: Joints) -> Unit3 {
    Unit3::new(Vec3::from_array(kin.forward(joints).axis)).unwrap()
}

fn sample(kin: &dyn Kinematics, joints: Joints) -> PoseSample {
    PoseSample {
        tip: tip(joints),
        axis: direction(kin, joints),
        kind: MoveKind::Cut,
        feed: Feed::PerMinute(250.0),
        contact: None,
        tag: Default::default(),
    }
}

#[derive(Clone, Copy)]
struct CertifiedInterval {
    start: (Point3, Unit3),
    end: (Point3, Unit3),
    travel_bound: f64,
}

struct Recorder<'a> {
    certificate: &'a dyn PoseClearance,
    accepted: Mutex<Vec<CertifiedInterval>>,
}

impl PoseClearance for Recorder<'_> {
    fn pose_margin(&self, tip: Point3, axis: Unit3) -> f64 {
        self.certificate.pose_margin(tip, axis)
    }

    fn path_clear(&self, poses: &[(Point3, Unit3)], bounds: &[f64]) -> Result<(), usize> {
        self.certificate.path_clear(poses, bounds)?;
        self.accepted
            .lock()
            .unwrap()
            .extend(
                poses
                    .windows(2)
                    .zip(bounds)
                    .map(|(pair, &travel_bound)| CertifiedInterval {
                        start: pair[0],
                        end: pair[1],
                        travel_bound,
                    }),
            );
        Ok(())
    }
}

fn check_every_reposition(
    path: &Toolpath,
    machine: &MachineModel,
    setup: &Setup,
    kin: &dyn Kinematics,
    certificate: &ContactPoseClearance<'_>,
    reasons: &[RepositionReason],
) -> Lowered {
    let recorder = Recorder {
        certificate,
        accepted: Mutex::default(),
    };
    let options = LowerOptions {
        clearance_radius_mm: certificate.clearance_radius_mm(),
        ..LowerOptions::default()
    };
    let lowered = lower(
        std::slice::from_ref(path),
        machine,
        setup,
        &options,
        Some(&recorder),
    )
    .unwrap();
    let accepted = recorder.accepted.into_inner().unwrap();
    let repositions = lowered
        .items
        .iter()
        .filter_map(|item| match item {
            LoweredItem::Reposition(item) => Some(item),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        repositions
            .iter()
            .map(|item| item.reason)
            .collect::<Vec<_>>(),
        reasons
    );
    for reposition in repositions {
        assert!(!reposition.expanded.is_empty());
        for motion in &reposition.expanded {
            assert_motion_certified(motion, machine, kin, options.clearance_radius_mm, &accepted);
        }
    }
    lowered
}

fn assert_motion_certified(
    motion: &TcpMove,
    machine: &MachineModel,
    kin: &dyn Kinematics,
    radius: f64,
    accepted: &[CertifiedInterval],
) {
    let travel = tip(motion.from).distance(tip(motion.to))
        + radius
            * machine
                .rotaries()
                .iter()
                .map(|axis| {
                    let i = axis.name.index();
                    (motion.to[i] - motion.from[i]).abs().to_radians()
                })
                .sum::<f64>();
    let pose = |f| {
        let j = std::array::from_fn(|i| (1.0 - f) * motion.from[i] + f * motion.to[i]);
        (tip(j), direction(kin, j))
    };
    let same = |a: (Point3, Unit3), b: (Point3, Unit3)| {
        a.0.distance(b.0) < 1e-8 && a.1.angle_to(&b.1) < 1e-8
    };
    let mut intervals = vec![(0.0, 1.0, 0)];
    while let Some((a, b, depth)) = intervals.pop() {
        let from = pose(a);
        let to = pose(b);
        // A full rewind may have coincident endpoint axes. The certificate
        // must still include the material travel from the raw joint winding.
        if accepted.iter().any(|entry| {
            same(entry.start, from)
                && same(entry.end, to)
                && entry.travel_bound + 1e-10 >= travel * (b - a)
        }) {
            continue;
        }
        assert!(depth < 20, "uncertified interval {a}..{b} in {motion:?}");
        let middle = a.midpoint(b);
        intervals.push((middle, b, depth + 1));
        intervals.push((a, middle, depth + 1));
    }
}

fn reposition(kinematics: &dyn Kinematics) -> (Toolpath, Pose, Pose) {
    let axis =
        |a| Unit3::new(kinematics.forward([0.0, 0.0, 0.0, a, 0.0, 0.0]).axis.into()).unwrap();
    let from = Pose {
        tip: Point3::new(-8.0, 0.0, 1.0),
        axis: axis(15.0),
    };
    let to = Pose {
        tip: Point3::new(8.0, 0.0, 1.0),
        axis: axis(22.0),
    };
    let path = Toolpath {
        op: OpId("reposition around raised part".into()),
        tool: ToolId("cutter".into()),
        spans: vec![Span::Reposition {
            from,
            to,
            via: Clearance::Plane {
                point: Point3::new(0.0, 0.0, 3.0),
                normal: Unit3::Z,
            },
            reason: RepositionReason::OrientationChange,
        }],
        tolerance: Default::default(),
    };
    (path, from, to)
}

fn tool() -> Assembly {
    Assembly::new(
        Cutter::new(CutterShape::Ball { diameter: 2.0 }, 5.0).unwrap(),
        AssemblyGeometry {
            stickout: 12.0,
            shank_diameter: 2.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

fn box_mesh(min: Point3, max: Point3) -> TriMesh {
    let vertices = vec![
        min,
        Point3::new(max.x, min.y, min.z),
        Point3::new(max.x, max.y, min.z),
        Point3::new(min.x, max.y, min.z),
        Point3::new(min.x, min.y, max.z),
        Point3::new(max.x, min.y, max.z),
        max,
        Point3::new(min.x, max.y, max.z),
    ];
    let triangles = vec![
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
    ];
    let face = FaceId(0);
    TriMesh::new(
        vertices,
        triangles,
        vec![face; 12],
        vec![FaceInfo {
            id: face,
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap()
}
