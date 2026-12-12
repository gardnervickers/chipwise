#[path = "pipeline_collision/access.rs"]
mod access;
#[path = "pipeline_collision/avoid.rs"]
mod avoid;
#[path = "pipeline_collision/machine.rs"]
mod machine;
#[path = "pipeline_collision/recovered_mutations.rs"]
mod recovered_mutations;
#[path = "pipeline_collision/tilt_mutations.rs"]
mod tilt_mutations;

use chipwise_camcore::{
    axis::{
        Admissible, AdmissibleAxes, AxisPolicy, AxisPriority, AxisStack, Fixed, LeadLean,
        MachineAdmissible,
    },
    chart::PlaneChart,
    pattern::TraceCurve,
    pipeline::{
        CancellationToken, CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanErrorKind,
        ResolvedOperation, SplitReason, Stage, resolve,
    },
};
use chipwise_contact::{
    ClearanceScene, LinearMove, LocateQuery, Locator, ObstacleKind, PoseCurve, SweepOptions,
    SweepStatus, ToolPose, clearance, swept_clearance, swept_gouge,
};
use chipwise_cutter::{Assembly, Cutter, CutterShape};
use chipwise_geom::{
    Bvh, FaceId, FaceInfo, MeshBuildOptions, Point2, Point3, Polyline2, Rigid, SurfaceHint,
    TriMesh, Unit3, Vec3,
    glam::DQuat,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use chipwise_kinematics::{Setup, profiles};
use chipwise_toolpath::{OpId, ToolId};

const BALL_RADIUS: f64 = 0.5;
const STICKOUT: f64 = 6.0;
const HOLDER_RADIUS: f64 = 3.0;
const WALL_Y: f64 = 2.15;
const DEPTH: f64 = -0.5;
const MAX_TILT: f64 = 0.24;
const BUDGET: ToleranceBudget = ToleranceBudget::finishing();

fn box_mesh(lo: Point3, hi: Point3, rotation: DQuat) -> TriMesh {
    let mut vertices = Vec::new();
    for z in [lo.z, hi.z] {
        vertices.extend(
            [(lo.x, lo.y), (hi.x, lo.y), (hi.x, hi.y), (lo.x, hi.y)]
                .map(|(x, y)| rotation * Point3::new(x, y, z)),
        );
    }
    let mut triangles = vec![[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7]];
    for i in 0..4 {
        let j = (i + 1) % 4;
        triangles.extend([[i, j, i + 4], [j, j + 4, i + 4]]);
    }
    let id = FaceId(0);
    let face_of = vec![id; triangles.len()];
    TriMesh::new(
        vertices,
        triangles,
        face_of,
        vec![FaceInfo {
            id,
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap()
}

struct Coupon {
    floor: TriMesh,
    assembly: Assembly,
    chart: PlaneChart,
    pattern: TraceCurve,
}

impl Coupon {
    fn new(rotation: DQuat) -> Self {
        Self::with_tool(rotation, BALL_RADIUS, STICKOUT)
    }

    fn with_tool(rotation: DQuat, radius: f64, stickout: f64) -> Self {
        let floor = box_mesh(
            Point3::new(-5.0, -5.0, -1.0),
            Point3::new(5.0, 5.0, 0.0),
            rotation,
        );
        let assembly = serde_json::from_value(serde_json::json!({
            "cutter": Cutter::new(CutterShape::Ball { diameter: 2.0 * radius }, 2.0).unwrap(),
            "geometry": {
                "stickout": stickout, "shank_diameter": (2.0 * radius).max(1.4), "neck": null,
                "gauge_length": null, "spindle_nose": null
            },
            "holder": {
                "id": "test-holder", "name": "Test holder",
                "segments": [{
                    "lower_diameter": 2.0 * HOLDER_RADIUS,
                    "upper_diameter": 2.0 * HOLDER_RADIUS,
                    "height": 2.0
                }]
            }
        }))
        .unwrap();
        let chart =
            PlaneChart::new(Rigid::from_rotation_translation(rotation, Vec3::ZERO).unwrap());
        let pattern = TraceCurve::new(
            Polyline2::new(vec![Point2::new(-0.5, 0.0), Point2::new(0.5, 0.0)]).unwrap(),
            DEPTH,
        );
        Self {
            floor,
            assembly,
            chart,
            pattern,
        }
    }

    fn wall(top: f64, rotation: DQuat) -> TriMesh {
        box_mesh(
            Point3::new(-5.0, WALL_Y, 0.0),
            Point3::new(5.0, WALL_Y + 1.0, top),
            rotation,
        )
    }

    fn scene<'a>(&'a self, fixtures: &'a [TriMesh]) -> ClearanceScene<'a> {
        let mut scene = ClearanceScene::new();
        scene.add_part("floor", &self.floor, 0.0, 0.0).unwrap();
        for fixture in fixtures {
            scene
                .add_mesh("fixture", ObstacleKind::Fixture, fixture, 0.0)
                .unwrap();
        }
        scene
    }

    fn job<'a>(
        &'a self,
        policy: &'a dyn AxisPolicy,
        response: CollisionResponse<'a>,
    ) -> OpInput<'a> {
        OpInput {
            op: OpId("collision coupon".into()),
            tool: ToolId("ball".into()),
            chart: &self.chart,
            region: None,
            pattern: &self.pattern,
            policy,
            projection: chipwise_camcore::pipeline::Projection::ToolAxis,
            fit_located_arcs: false,
            collision_response: response,
            allowance: 0.0,
            depth: DEPTH,
            feeds: MoveFeeds {
                cut: 120.0,
                lead: 120.0,
                plunge: 60.0,
                ramp: 120.0,
                link: 180.0,
                retract: 200.0,
                rapid: None,
            },
            clearance_margin: 2.0,
            parameters: Default::default(),
        }
    }

    fn env<'a>(
        &'a self,
        bvh: &'a Bvh<'a>,
        scene: &'a ClearanceScene<'a>,
        admissible: &'a dyn AdmissibleAxes,
    ) -> PlanEnv<'a> {
        PlanEnv {
            pose_obstacles: None,
            part: &self.floor,
            part_bvh: bvh,
            scene,
            assembly: &self.assembly,
            admissible,
            tolerance: BUDGET,
            stock: None,
            cancellation: CancellationToken::default(),
            progress: None,
        }
    }

    fn assert_clear(&self, result: &ResolvedOperation, scene: &ClearanceScene<'_>) {
        let pose = |sample: &chipwise_toolpath::PoseSample| ToolPose {
            tip: sample.tip,
            axis: sample.axis,
        };
        for pass in &result.passes {
            for sample in &pass.samples {
                assert!(
                    clearance(scene, &self.assembly, pose(sample), 0.003)
                        .unwrap()
                        .ok,
                    "{sample:?}",
                );
            }
            for pair in pass.samples.windows(2) {
                let motion =
                    LinearMove::new(pose(&pair[0]), pose(&pair[1]), &self.assembly).unwrap();
                let clearance = swept_clearance(
                    scene,
                    &self.assembly,
                    &motion,
                    SweepOptions {
                        tolerance: 0.003,
                        ..SweepOptions::default()
                    },
                )
                .unwrap();
                assert!(
                    matches!(clearance.status, SweepStatus::Clear),
                    "unchecked chord {motion:?}: {clearance:?}",
                );
                let gouge = swept_gouge(
                    scene,
                    &self.assembly,
                    &motion,
                    SweepOptions {
                        tolerance: BUDGET.total(),
                        ..SweepOptions::default()
                    },
                )
                .unwrap();
                assert!(matches!(gouge.status, SweepStatus::Clear), "{gouge:?}");
            }
        }
    }
}

fn tilted(angle: f64, radial: Unit3) -> Unit3 {
    Unit3::new(Unit3::Z.get() * angle.cos() + radial.get() * angle.sin()).unwrap()
}

fn normal_policy() -> LeadLean {
    LeadLean {
        lead: 0.0,
        lean: 0.0,
    }
}

fn tilt_away() -> CollisionResponse<'static> {
    CollisionResponse::TiltAway {
        max_tilt: MAX_TILT,
        directions: 16,
    }
}

fn minimum_holder_tilt() -> f64 {
    let (mut blocked, mut clear) = (0.0, MAX_TILT);
    for _ in 0..50 {
        let angle = f64::midpoint(blocked, clear);
        // The ball centre is one radius above the floor at contact. Moving
        // along the tilted cast from the depth floor gives this axial travel.
        let travel = (BALL_RADIUS - DEPTH) / angle.cos() - BALL_RADIUS;
        let outer_y = HOLDER_RADIUS * angle.cos() - (STICKOUT + travel) * angle.sin();
        if outer_y > WALL_Y {
            blocked = angle;
        } else {
            clear = angle;
        }
    }
    clear
}

#[test]
fn tilt_away_clears_the_holder_within_one_search_ring_of_the_analytic_minimum() {
    let coupon = Coupon::new(DQuat::IDENTITY);
    let wall = [Coupon::wall(12.0, DQuat::IDENTITY)];
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&wall);
    let env = coupon.env(&bvh, &scene, &Admissible::All);
    let policy = normal_policy();
    let mut job = coupon.job(&policy, CollisionResponse::Fail);

    let error = resolve(&job, &env).unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    assert_eq!(error.stage, Stage::Clearance);
    assert!(error.location.is_some());

    let exact = Fixed(Unit3::Z);
    let exact_job = coupon.job(&exact, tilt_away());
    let error = resolve(&exact_job, &env).unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    assert!(error.location.is_some());

    job.collision_response = tilt_away();
    let result = resolve(&job, &env).unwrap();
    let [piece] = result.passes.as_slice() else {
        panic!("the complete path beside the wall should be retained");
    };
    assert!(piece.split_before.is_none() && piece.split_after.is_none());
    assert_eq!(piece.axis_decisions.len(), piece.samples.len());
    let minimum = minimum_holder_tilt();
    for (decision, sample) in piece.axis_decisions.iter().zip(&piece.samples) {
        assert_eq!(decision.binding, AxisPriority::CollisionAvoidance);
        assert_eq!(decision.requested, Unit3::Z);
        assert_eq!(decision.final_axis, sample.axis);
        assert_eq!(decision.after_collision, sample.axis);
        assert!(
            (minimum - 1e-9..=minimum + MAX_TILT / 8.0 + 1e-9).contains(&decision.error_rad),
            "{decision:?}, analytic minimum {minimum}",
        );
        assert!(sample.tip.y < 0.0 && sample.contact.is_some(), "{sample:?}");
    }
    coupon.assert_clear(&result, &scene);
    let [avoided] = result.avoidance.as_slice() else {
        panic!("one tilted stretch, got {:?}", result.avoidance);
    };
    assert_eq!(
        avoided.action,
        chipwise_camcore::pipeline::AvoidanceAction::Tilted
    );
    assert_eq!(
        avoided.obstacle,
        Some(chipwise_camcore::axis::ObstacleKind::Fixture)
    );
    assert_eq!(avoided.obstacle_name, "fixture");
    assert_eq!(
        avoided.component,
        Some(chipwise_cutter::ComponentKind::Holder)
    );
    assert_eq!(avoided.samples, piece.samples.len());
    let bytes = serde_json::to_vec(&result).unwrap();
    assert_eq!(
        serde_json::from_slice::<ResolvedOperation>(&bytes).unwrap(),
        result
    );
}

#[test]
fn tilted_chords_certify_contact_on_both_sides_of_a_wall_transition() {
    let mut coupon = Coupon::with_tool(DQuat::IDENTITY, 1.5, 3.0);
    let wall = [box_mesh(
        Point3::new(-5.0, -3.05, 0.0),
        Point3::new(5.0, -2.05, 12.0),
        DQuat::IDENTITY,
    )];
    let policy = normal_policy();
    let tilt = CollisionResponse::TiltAway {
        max_tilt: 0.36,
        directions: 2,
    };
    let responses = [tilt, CollisionResponse::Trim];
    for reverse in [false, true] {
        let mut ys = [-0.28, 0.0, 1.0, 1.07];
        if reverse {
            ys.reverse();
        }
        coupon.pattern.chart_polyline =
            Polyline2::new(ys.map(|y| Point2::new(0.0, y)).to_vec()).unwrap();
        let bvh = Bvh::new(&coupon.floor);
        let scene = coupon.scene(&wall);
        let env = coupon.env(&bvh, &scene, &Admissible::All);
        let locator = Locator::new(&bvh, coupon.assembly.cutter(), 0.0, &BUDGET).unwrap();
        let contact_share = BUDGET.share(ToleranceStage::Contact);
        let result = resolve(
            &coupon.job(&policy, CollisionResponse::Sequence(&responses)),
            &env,
        )
        .unwrap();
        let [before, after] = result.passes.as_slice() else {
            panic!("the uncertified contact chord should split intact cutting pieces: {result:?}");
        };
        assert_eq!(before.split_after, Some(SplitReason::SweepCollision));
        assert_eq!(after.split_before, Some(SplitReason::SweepCollision));

        let pose = |sample: &chipwise_toolpath::PoseSample| ToolPose {
            tip: sample.tip,
            axis: sample.axis,
        };
        let signed_y: f64 = if reverse { -1.0 } else { 1.0 };
        let deviation = |motion: &LinearMove, parameters: [f64; 2]| {
            (0..=128)
                .map(|i| {
                    let t = f64::from(i) / 128.0;
                    let target = motion.pose(t);
                    let s = (parameters[1] - parameters[0]).mul_add(t, parameters[0]);
                    let guide = Point3::new(0.0, signed_y.mul_add(s, ys[0]), DEPTH);
                    let contact = locator
                        .locate(&LocateQuery::axial(guide, target.axis, 0.0, 12.0))
                        .unwrap();
                    target.tip.distance(contact.tip)
                })
                .fold(0.0, f64::max)
        };
        let mut max_observed: f64 = 0.0;
        for piece in &result.passes {
            for (poses, s) in piece
                .samples
                .windows(2)
                .zip(piece.guide_parameters.as_ref().unwrap().windows(2))
            {
                let motion =
                    LinearMove::new(pose(&poses[0]), pose(&poses[1]), &coupon.assembly).unwrap();
                max_observed = max_observed.max(deviation(&motion, [s[0], s[1]]));
            }
        }

        let from = pose(before.samples.last().unwrap());
        let to = pose(after.samples.first().unwrap());
        let [s0, s1] = [
            *before.guide_parameters.as_ref().unwrap().last().unwrap(),
            after.guide_parameters.as_ref().unwrap()[0],
        ];
        assert!(from.axis.angle_to(&to.axis) >= 10_f64.to_radians());
        let blocked = LinearMove::new(from, to, &coupon.assembly).unwrap();
        assert!(deviation(&blocked, [s0, s1]) > contact_share);
        assert!(matches!(
            swept_clearance(&scene, &coupon.assembly, &blocked, SweepOptions::default())
                .unwrap()
                .status,
            SweepStatus::Clear
        ));
        assert!(matches!(
            swept_gouge(
                &scene,
                &coupon.assembly,
                &blocked,
                SweepOptions {
                    tolerance: BUDGET.total(),
                    ..SweepOptions::default()
                }
            )
            .unwrap()
            .status,
            SweepStatus::Clear
        ));
        // The retained tilted transition has detectable sag. The recorded
        // certificate must cover it and fit in the original contact share.
        assert!(max_observed > 0.0001, "{reverse} {max_observed}");
        let bound = result.tolerance.used(ToleranceStage::Contact);
        assert!(
            (max_observed..=contact_share).contains(&bound),
            "{reverse} {max_observed} {bound}"
        );
        assert!(result.tolerance.used(ToleranceStage::Orientation) > 0.0);
        coupon.assert_clear(&result, &scene);
        let error = resolve(&coupon.job(&policy, tilt), &env).unwrap_err();
        assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
        assert_eq!(error.stage, Stage::Clearance);
        assert!(error.message.contains("contact allowance"), "{error}");
    }
}

#[test]
fn operation_cone_can_bind_a_rechecked_avoidance_choice() {
    let coupon = Coupon::new(DQuat::IDENTITY);
    let wall = [Coupon::wall(12.0, DQuat::IDENTITY)];
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&wall);
    let env = coupon.env(&bvh, &scene, &Admissible::All);
    let policy = normal_policy();
    let reference = tilted(0.05, Unit3::Y);
    let cap = 0.188;
    let limited = AxisStack::new(&policy)
        .max_tilt_from(reference, cap)
        .unwrap();
    let job = coupon.job(&limited, tilt_away());

    let result = resolve(&job, &env).unwrap();
    for pass in &result.passes {
        assert_eq!(pass.axis_decisions.len(), pass.samples.len());
        for decision in &pass.axis_decisions {
            assert_eq!(
                decision.binding,
                AxisPriority::OperationTiltLimits,
                "{decision:?}"
            );
            assert!(
                reference.angle_to(&decision.after_collision) > cap + 1e-4,
                "{decision:?}",
            );
            assert!((reference.angle_to(&decision.final_axis) - cap).abs() < 1e-10);
        }
    }
    coupon.assert_clear(&result, &scene);

    let too_tight = AxisStack::new(&policy)
        .max_tilt_from(Unit3::Z, 0.10)
        .unwrap();
    let error = resolve(&coupon.job(&too_tight, tilt_away()), &env).unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);

    let model = profiles::named("xyza-table").unwrap();
    let setup = Setup::default();
    let machine = MachineAdmissible {
        model: &model,
        setup: &setup,
    };
    let machine_env = coupon.env(&bvh, &scene, &machine);
    let lead = LeadLean {
        lead: 0.035,
        lean: 0.0,
    };
    let lead_limited = AxisStack::new(&lead).max_tilt_from(reference, cap).unwrap();
    let machine_job = coupon.job(&lead_limited, tilt_away());
    let reached = resolve(&machine_job, &machine_env).unwrap();
    for pass in &reached.passes {
        for decision in &pass.axis_decisions {
            assert_eq!(
                decision.binding,
                AxisPriority::MachineLimits,
                "{decision:?}"
            );
            assert!(decision.requested.angle_to(&decision.after_collision) > 0.12);
            assert!(reference.angle_to(&decision.after_collision) > cap);
            assert!(decision.final_axis.get().x.abs() < 1e-12);
        }
    }
    coupon.assert_clear(&reached, &scene);

    let fixed_axis = Admissible::Single(Unit3::Z);
    let env = coupon.env(&bvh, &scene, &fixed_axis);
    let error = resolve(&job, &env).unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
}

#[test]
fn lift_fallback_reports_remaining_stock_without_a_contact_witness() {
    // This quaternion permutes the fixture coordinates exactly and sends
    // the nominal tool axis from Z to X.
    let rotation = DQuat::from_xyzw(0.5, 0.5, 0.5, 0.5);
    let mut coupon = Coupon::new(rotation);
    coupon.pattern.chart_polyline =
        Polyline2::new(vec![Point2::new(-0.125, 0.0), Point2::new(0.125, 0.0)]).unwrap();
    let top = STICKOUT + 0.7;
    let wall = Coupon::wall(top, rotation);
    // There is a clear window before the holder enters the overhead ledge.
    // An implementation that tests only the maximum lift will miss it.
    let ledge = box_mesh(
        Point3::new(-5.0, WALL_Y, STICKOUT + 2.8),
        Point3::new(5.0, WALL_Y + 1.0, STICKOUT + 4.0),
        rotation,
    );
    let fixtures = [wall, ledge];
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&fixtures);
    let env = coupon.env(&bvh, &scene, &Admissible::All);
    let axis = Unit3::new(rotation * Vec3::Z).unwrap();
    let policy = Fixed(axis);
    let at_max = ToolPose {
        tip: axis.get(),
        axis,
    };
    assert!(
        !clearance(&scene, &coupon.assembly, at_max, 0.003)
            .unwrap()
            .ok
    );
    let too_small = CollisionResponse::TiltAway {
        max_tilt: 0.02,
        directions: 1,
    };
    let chain = [
        too_small,
        CollisionResponse::Lift { max: 1.0 },
        CollisionResponse::Fail,
    ];
    let job = coupon.job(&policy, CollisionResponse::Sequence(&chain));

    let result = resolve(&job, &env).unwrap();
    let [piece] = result.passes.as_slice() else {
        panic!("lifting should retain a single piece");
    };
    assert_eq!(piece.off_contact.len(), piece.samples.len());
    for (sample, lift) in piece.samples.iter().zip(&piece.off_contact) {
        let lift = lift.expect("lift must remain visible to the linker");
        assert_eq!(sample.axis, axis);
        assert!(sample.contact.is_none(), "{sample:?}");
        let local_tip = rotation.conjugate() * sample.tip;
        assert!((local_tip.z - lift).abs() < 1e-9, "{sample:?}");
        assert!(
            (top - STICKOUT..=top - STICKOUT + 0.003).contains(&lift),
            "{lift}"
        );
    }
    coupon.assert_clear(&result, &scene);

    let chain = [
        too_small,
        CollisionResponse::Lift { max: 0.6 },
        CollisionResponse::Fail,
    ];
    let job = coupon.job(&policy, CollisionResponse::Sequence(&chain));
    let error = resolve(&job, &env).unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    assert!(error.location.is_some());

    let chain = [
        too_small,
        CollisionResponse::Lift { max: 0.6 },
        CollisionResponse::Trim,
    ];
    let job = coupon.job(&policy, CollisionResponse::Sequence(&chain));
    // The pattern made motion; trimming removed all of it.
    assert_eq!(
        resolve(&job, &env).unwrap_err().kind,
        PlanErrorKind::MotionRemoved
    );
}

#[test]
fn lift_skips_a_clear_pose_when_its_incoming_chord_hits_the_wall() {
    let coupon = Coupon::new(DQuat::IDENTITY);
    let lift_at_contact = 0.7;
    let wall = box_mesh(
        Point3::new(2.45, WALL_Y, 0.0),
        Point3::new(2.65, WALL_Y + 1.0, STICKOUT + lift_at_contact),
        DQuat::IDENTITY,
    );
    let fixtures = [wall];
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&fixtures);
    let env = coupon.env(&bvh, &scene, &Admissible::All);
    let policy = Fixed(Unit3::Z);
    // The first scan upper is 1 mm. The bisection finds clearance just
    // above 0.7 mm at the final XY, but that line enters the wall sooner,
    // before the holder has risen above it.
    let job = coupon.job(&policy, CollisionResponse::Lift { max: 16.0 });
    let pose = |x, z| ToolPose {
        tip: Point3::new(x, 0.0, z),
        axis: Unit3::Z,
    };
    let start = pose(-0.5, 0.0);
    let near = pose(0.5, lift_at_contact + BUDGET.share(ToleranceStage::Contact));
    assert!(clearance(&scene, &coupon.assembly, near, 0.003).unwrap().ok);
    // Even the highest possible result of the near-pose bisection is
    // still colliding at 90% of the incoming motion.
    let near_chord = LinearMove::new(start, near, &coupon.assembly).unwrap();
    let witness = clearance(&scene, &coupon.assembly, near_chord.pose(0.9), 0.003).unwrap();
    assert!(witness.min_margin < 0.0, "{witness:?}");

    let result = resolve(&job, &env).unwrap();
    let [piece] = result.passes.as_slice() else {
        panic!("the higher lift should keep one uninterrupted pass");
    };
    assert_eq!(piece.off_contact, vec![None, Some(1.0)]);
    assert_eq!(piece.samples[1].tip, pose(0.5, 1.0).tip);
    coupon.assert_clear(&result, &scene);
}

#[test]
fn rechecks_the_outgoing_sweep_from_a_lifted_sample() {
    let coupon = Coupon::new(DQuat::IDENTITY);
    let wall = box_mesh(
        Point3::new(-2.75, WALL_Y, 0.0),
        Point3::new(-2.5, WALL_Y + 1.0, STICKOUT + 0.7),
        DQuat::IDENTITY,
    );
    // The short wall forces the first pose up by 0.7 mm. The other end
    // remains at contact. At their interpolated height the holder can
    // hit this fixture, which lies outside both endpoint envelopes.
    let mid_chord = box_mesh(
        Point3::new(-0.01, 2.98, 8.1),
        Point3::new(0.01, 3.08, 8.3),
        DQuat::IDENTITY,
    );
    let fixtures = [wall, mid_chord];
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&fixtures);
    let env = coupon.env(&bvh, &scene, &Admissible::All);
    let policy = Fixed(Unit3::Z);
    let job = coupon.job(&policy, CollisionResponse::Lift { max: 1.0 });
    let pose = |x, z| ToolPose {
        tip: Point3::new(x, 0.0, z),
        axis: Unit3::Z,
    };
    for endpoint in [pose(-0.5, 0.701), pose(0.5, 0.0)] {
        assert!(
            clearance(&scene, &coupon.assembly, endpoint, 0.003)
                .unwrap()
                .ok
        );
    }
    assert!(
        !clearance(&scene, &coupon.assembly, pose(0.0, 0.35), 0.003)
            .unwrap()
            .ok
    );

    let error = resolve(&job, &env).unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    assert_eq!(error.stage, Stage::Clearance);
    let location = error.location.unwrap();
    assert!(location.x.abs() < 0.4, "{error}");
}

#[test]
fn primary_is_reported_until_operation_or_machine_limits_bind() {
    let coupon = Coupon::new(DQuat::IDENTITY);
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&[]);
    let job = coupon.job(
        &LeadLean {
            lead: 0.08,
            lean: 0.06,
        },
        CollisionResponse::Fail,
    );
    let env = coupon.env(&bvh, &scene, &Admissible::All);
    let primary = resolve(&job, &env).unwrap();
    for pass in &primary.passes {
        assert_eq!(pass.axis_decisions.len(), pass.samples.len());
        for decision in &pass.axis_decisions {
            assert_eq!(decision.binding, AxisPriority::Primary);
            assert_eq!(decision.requested, decision.after_collision);
            assert!(decision.requested.angle_to(&decision.final_axis) < 1e-10);
            assert!(decision.error_rad.abs() < 1e-10);
        }
    }

    let cone = AxisStack::new(job.policy)
        .max_tilt_from(Unit3::Z, 0.04)
        .unwrap();
    let job = coupon.job(&cone, CollisionResponse::Fail);
    let limited = resolve(&job, &env).unwrap();
    for pass in &limited.passes {
        assert_eq!(pass.axis_decisions.len(), pass.samples.len());
        for decision in &pass.axis_decisions {
            assert_eq!(decision.binding, AxisPriority::OperationTiltLimits);
            assert!((decision.final_axis.angle_to(&Unit3::Z) - 0.04).abs() < 1e-10);
        }
    }

    let machine = profiles::named("xyza-table").unwrap();
    let setup = Setup::default();
    let set = Admissible::for_machine(&machine, &setup);
    assert!(matches!(set, Admissible::GreatCircle { normal } if normal == Unit3::X));
    let admissible = MachineAdmissible {
        model: &machine,
        setup: &setup,
    };
    let env = coupon.env(&bvh, &scene, &admissible);
    let final_result = resolve(&job, &env).unwrap();
    for (machine, limited) in final_result.passes.iter().zip(&limited.passes) {
        assert_eq!(machine.axis_decisions.len(), machine.samples.len());
        for (decision, limited) in machine.axis_decisions.iter().zip(&limited.axis_decisions) {
            assert_eq!(decision.binding, AxisPriority::MachineLimits);
            assert!(decision.final_axis.get().x.abs() < 1e-12);
            assert!(
                decision
                    .final_axis
                    .angle_to(&set.project(limited.final_axis).axis)
                    < 1e-10
            );
        }
    }

    let fixed = Fixed(tilted(0.08, Unit3::X));
    let job = coupon.job(&fixed, CollisionResponse::Fail);
    let error = resolve(&job, &env).unwrap_err();
    let PlanErrorKind::UnreachableOrientation { error_rad } = error.kind else {
        panic!("{error}");
    };
    assert!((error_rad - 0.08).abs() < 1e-10);
    assert_eq!(error.stage, Stage::Admissibility);
    let location = error.location.unwrap();
    assert!((-0.5..=0.5).contains(&location.x));
    assert!(location.y.abs() < 1e-12);
}

#[test]
fn machine_travel_projects_to_the_limit_in_an_arbitrarily_oriented_chart() {
    let rotation = DQuat::from_rotation_y(175_f64.to_radians());
    let coupon = Coupon::new(rotation);
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&[]);
    let model = profiles::named("xyzac-table-table").unwrap();
    let setup = Setup::default();
    let admissible = MachineAdmissible {
        model: &model,
        setup: &setup,
    };
    let env = coupon.env(&bvh, &scene, &admissible);
    let policy = normal_policy();
    let job = coupon.job(&policy, CollisionResponse::Fail);

    let result = resolve(&job, &env).unwrap();
    for pass in &result.passes {
        assert_eq!(pass.axis_decisions.len(), pass.samples.len());
        for decision in &pass.axis_decisions {
            assert_eq!(
                decision.binding,
                AxisPriority::MachineLimits,
                "{decision:?}"
            );
            assert!((Unit3::Z.angle_to(&decision.requested).to_degrees() - 175.0).abs() < 1e-9);
            assert!((Unit3::Z.angle_to(&decision.final_axis).to_degrees() - 170.0).abs() < 1e-9);
            assert!((decision.error_rad.to_degrees() - 5.0).abs() < 1e-9);
        }
    }
    coupon.assert_clear(&result, &scene);
}

#[test]
fn malformed_collision_responses_return_invalid_input_errors() {
    let coupon = Coupon::new(DQuat::IDENTITY);
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&[]);
    let env = coupon.env(&bvh, &scene, &Admissible::All);
    let bad_responses = [
        CollisionResponse::Sequence(&[]),
        CollisionResponse::Lift { max: -0.1 },
        CollisionResponse::TiltAway {
            max_tilt: f64::NAN,
            directions: 8,
        },
        CollisionResponse::TiltAway {
            max_tilt: MAX_TILT,
            directions: 0,
        },
    ];
    for response in bad_responses {
        let job = coupon.job(&Fixed(Unit3::Z), response);
        let error = resolve(&job, &env).unwrap_err();
        assert_eq!(error.kind, PlanErrorKind::InvalidInput);
        assert_eq!(error.stage, Stage::Clearance);
    }
}

#[test]
fn exact_tilt_away_rejects_over_budget_proposals_before_machine_projection() {
    use std::sync::atomic::{AtomicBool, Ordering};

    struct ProjectionObserver {
        reach: f64,
        saw_over_budget_tilt: AtomicBool,
    }

    impl AdmissibleAxes for ProjectionObserver {
        fn project(&self, desired: Unit3) -> chipwise_camcore::axis::Projection {
            let tilt = Unit3::Z.angle_to(&desired);
            if 2.0 * self.reach * (tilt / 2.0).sin() > BUDGET.share(ToleranceStage::Orientation) {
                self.saw_over_budget_tilt.store(true, Ordering::Relaxed);
            }
            Admissible::Single(Unit3::Z).project(desired)
        }
    }

    let coupon = Coupon::new(DQuat::IDENTITY);
    let wall = [Coupon::wall(12.0, DQuat::IDENTITY)];
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&wall);
    let machine = ProjectionObserver {
        reach: coupon.assembly.reach(),
        saw_over_budget_tilt: AtomicBool::new(false),
    };
    let env = coupon.env(&bvh, &scene, &machine);
    let exact = Fixed(Unit3::Z);
    let error = resolve(&coupon.job(&exact, tilt_away()), &env).unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    assert!(
        !machine.saw_over_budget_tilt.load(Ordering::Relaxed),
        "an Exact rejection precedes any machine projection that could hide the raw tilt"
    );
}

#[test]
fn tilt_away_reports_the_binding_obstacle_kind_in_the_full_scene() {
    use chipwise_geom::Aabb3;
    use chipwise_stockview::{AnalyticStock, StockBlank, StockView};

    let coupon = Coupon::new(DQuat::IDENTITY);
    let bvh = Bvh::new(&coupon.floor);
    let fixed_body = Coupon::wall(12.0, DQuat::IDENTITY);
    let part_wall = box_mesh(
        Point3::new(-5.0, 2.75, 0.0),
        Point3::new(5.0, 4.0, 12.0),
        DQuat::IDENTITY,
    );
    let stock = AnalyticStock::new(
        StockBlank::Box(Aabb3::from_points([
            Point3::new(-5.0, WALL_Y, 0.0),
            Point3::new(5.0, WALL_Y + 1.0, 12.0),
        ])),
        BUDGET.total(),
    )
    .unwrap();
    let policy = normal_policy();
    let job = coupon.job(&policy, tilt_away());
    let no_fixtures = coupon.scene(&[]);
    let env = coupon.env(&bvh, &no_fixtures, &Admissible::All);
    let clear = resolve(&job, &env).unwrap();
    let default_decision = clear.passes[0].axis_decisions[0];
    let json = serde_json::to_value(default_decision).unwrap();
    assert!(json.get("collision_obstacle").is_none());
    assert_eq!(
        serde_json::from_value::<chipwise_camcore::axis::AxisDecision>(json).unwrap(),
        default_decision,
    );

    let mut part_only_error = 0.0;
    for (extra_kind, expected) in [
        (None, ObstacleKind::Part),
        (Some(ObstacleKind::Fixture), ObstacleKind::Fixture),
        (Some(ObstacleKind::Machine), ObstacleKind::Machine),
        (Some(ObstacleKind::Stock), ObstacleKind::Stock),
    ] {
        let mut scene = coupon.scene(&[]);
        scene
            .add_part("finished wall", &part_wall, 0.0, 0.0)
            .unwrap();
        if let Some(kind) = extra_kind {
            match kind {
                ObstacleKind::Stock => scene
                    .add_source(
                        "remaining blank",
                        kind,
                        stock.distance_source().unwrap(),
                        0.0,
                        0.0,
                    )
                    .unwrap(),
                ObstacleKind::Fixture | ObstacleKind::Machine => {
                    // The kind comes from the scene registration. Both use the
                    // same name, geometry and tool to isolate the kind.
                    scene.add_mesh("near body", kind, &fixed_body, 0.0).unwrap();
                }
                ObstacleKind::Part => unreachable!(),
            }
        }
        let mut env = coupon.env(&bvh, &scene, &Admissible::All);
        if extra_kind == Some(ObstacleKind::Stock) {
            env.stock = Some(&stock);
        }
        let result = resolve(&job, &env).unwrap();
        coupon.assert_clear(&result, &scene);
        let decisions: Vec<_> = result
            .passes
            .iter()
            .flat_map(|pass| &pass.axis_decisions)
            .collect();
        assert!(!decisions.is_empty());
        for decision in decisions {
            assert_eq!(decision.binding, AxisPriority::CollisionAvoidance);
            assert_eq!(
                decision.collision_obstacle,
                Some(expected.into()),
                "{decision:?}"
            );
            assert_eq!(
                serde_json::to_value(decision).unwrap()["collision_obstacle"],
                serde_json::to_value(expected).unwrap(),
            );
            if extra_kind.is_none() {
                part_only_error = decision.error_rad;
            } else {
                assert!(decision.error_rad > part_only_error, "{decision:?}");
            }
        }
    }
}

/// A trimmed pass keeps what clears on each side of an obstacle, even when
/// its pattern gives only the two ends of a long straight line: the
/// resolver samples a line it cannot certify whole and trims at the
/// blocked stretch, not the whole line.
#[test]
fn a_trimmed_straight_pass_keeps_both_sides_of_a_post_it_crosses() {
    let mut coupon = Coupon::new(DQuat::IDENTITY);
    coupon.pattern = TraceCurve::new(
        Polyline2::new(vec![Point2::new(-4.0, 0.0), Point2::new(4.0, 0.0)]).unwrap(),
        0.05,
    );
    let post = box_mesh(
        Point3::new(-0.31, -0.25, 0.0),
        Point3::new(0.31, 0.25, 3.0),
        DQuat::IDENTITY,
    );
    let bvh = Bvh::new(&coupon.floor);
    let mut scene = coupon.scene(&[]);
    scene.add_part("post", &post, 0.0, 0.0).unwrap();
    let env = coupon.env(&bvh, &scene, &Admissible::All);
    let policy = Fixed(Unit3::Z);
    let mut job = coupon.job(&policy, CollisionResponse::Fail);
    job.projection = chipwise_camcore::pipeline::Projection::CheckOnlyAnalytic;
    job.depth = 0.05;
    assert!(resolve(&job, &env).is_err());

    job.collision_response = CollisionResponse::Trim;
    let result = resolve(&job, &env).unwrap();
    let [before, after] = result.passes.as_slice() else {
        panic!("one piece each side of the post, got {:?}", result.passes);
    };
    // The 0.7 mm shank radius touches the 0.31 mm half width at 1.01,
    // deliberately between the trim search stations.
    let end = before.samples.last().unwrap().tip.x;
    let start = after.samples[0].tip.x;
    let tolerance = env.tolerance.total();
    assert!((end + 1.01).abs() <= tolerance, "{end} {tolerance}");
    assert!((start - 1.01).abs() <= tolerance, "{start} {tolerance}");
    assert!(!result.avoidance.is_empty());
    assert!(before.split_after.is_some_and(SplitReason::at_obstacle));
    assert!(after.split_before.is_some_and(SplitReason::at_obstacle));
    assert_eq!(before.samples[0].tip.x, -4.0);
    assert_eq!(after.samples.last().unwrap().tip.x, 4.0);
    coupon.assert_clear(&result, &scene);
}
