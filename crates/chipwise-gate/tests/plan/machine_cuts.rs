//! Exercise the production chain's machine geometry during cutting, before linking.
use chipwise_camcheck::Fixture;
use chipwise_camcore::{
    axis::{AxisPolicy, Fixed, LeadLean, ObstacleKind},
    chart::PlaneChart,
    pattern::TraceCurve,
    pipeline::{
        AvoidanceAction, CollisionResponse, MoveFeeds, OpInput, PlanErrorKind, Projection,
        ResolvedOperation, Stage, resolve,
    },
};
use chipwise_chain::{Failure, PlanInput, with_planning_environment};
use chipwise_geom::{
    Aabb3, Point2, Point3, Polyline2, Rigid, Unit3, Vec3, glam::DQuat, tolerance::ToleranceBudget,
};
use chipwise_kinematics::{Setup, profiles};
use chipwise_stockview::{AnalyticStock, StockBlank};
use chipwise_toolpath::{OpId, ToolId};
use chipwise_tools::{Holder, HolderSegment, ToolKind};

fn cut(
    machine: &str,
    mount: [f64; 3],
    policy: &dyn AxisPolicy,
    response: CollisionResponse<'_>,
) -> Result<ResolvedOperation, Failure> {
    let min = Point3::new(-4.0, -4.0, -2.0);
    let max = Point3::new(4.0, 4.0, 0.0);
    let part = Fixture::box_from_bounds("floor", min, max).unwrap();
    let stock = AnalyticStock::new(
        StockBlank::Box(Aabb3 {
            min,
            max: max + 0.1 * Vec3::Z,
        }),
        0.01,
    )
    .unwrap();
    let mut ball = super::tool(ToolKind::BallEndmill, 2.0, 4.0);
    ball.definition.stickout = Some(10.0);
    ball.holder = Some(Holder {
        id: "holder".into(),
        name: "Holder".into(),
        segments: vec![HolderSegment {
            lower_diameter: 32.0,
            upper_diameter: 32.0,
            height: 10.0,
        }],
        ..Holder::default()
    });
    let assembly = ball.assembly().unwrap();
    let model = profiles::named(machine).unwrap();
    let setup = Setup {
        table_from_work: Some(mount),
        ..Setup::default()
    };
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    let trace = TraceCurve::new(
        Polyline2::new(vec![Point2::new(0.0, -1.0), Point2::new(0.0, 1.0)]).unwrap(),
        -0.2,
    );
    let op = OpInput {
        op: OpId("floor".into()),
        tool: ToolId(ball.id().into()),
        chart: &chart,
        region: None,
        pattern: &trace,
        policy,
        projection: Projection::ToolAxis,
        fit_located_arcs: false,
        collision_response: response,
        allowance: 0.0,
        depth: -0.2,
        feeds: MoveFeeds {
            cut: 120.0,
            lead: 120.0,
            plunge: 60.0,
            ramp: 120.0,
            link: 180.0,
            retract: 200.0,
            rapid: None,
        },
        clearance_margin: 1.0,
        parameters: Default::default(),
    };
    let (result, _) = with_planning_environment(
        &op,
        PlanInput {
            part: &part.mesh,
            fixtures: &[],
            assembly: &assembly,
            machine: &model,
            setup: &setup,
            tolerance: ToleranceBudget::finishing(),
            stock: &stock,
            link_options: Default::default(),
            cancellation: Default::default(),
        },
        |job, env, _| resolve(job, env),
    )?;
    Ok(result)
}

fn refused(failure: Failure, body: &str) {
    assert_eq!(failure.stage, chipwise_chain::Stage::Plan);
    let error = failure.plan_error.unwrap();
    assert_eq!(error.stage, Stage::Clearance);
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    let hit = error.pose_hit.unwrap();
    assert!(
        [hit.first.as_str(), hit.second.as_str()].contains(&body),
        "{hit:?}"
    );
    assert!(
        error
            .location
            .is_some_and(|p| p.x.abs() < 0.01 && p.y.abs() <= 1.01)
    );
}

#[test]
fn four_axis_lift_clears_the_chuck_jaw_only_with_sufficient_budget() {
    // Jaw ends at X -106 and Z 35. A 16 mm holder radius reaches X -107,
    // and the holder base initially sits at 24 + 10 = 34 mm in table space.
    let lift = |max| {
        cut(
            "xyza-table",
            [-91.0, 0.0, 24.0],
            &Fixed(Unit3::Z),
            CollisionResponse::Lift { max },
        )
    };
    refused(lift(0.5).unwrap_err(), "A chuck jaw");
    let result = lift(2.0).unwrap();
    let [entry] = &result.avoidance[..] else {
        panic!("{:?}", result.avoidance)
    };
    assert_eq!(entry.action, AvoidanceAction::Lifted);
    assert_eq!(entry.obstacle, Some(ObstacleKind::Machine));
    let [pass] = &result.passes[..] else {
        panic!("expected one pass")
    };
    assert!(pass.samples.len() >= 2);
    assert_eq!(pass.samples.len(), pass.off_contact.len());
    for (sample, lift) in pass.samples.iter().zip(&pass.off_contact) {
        assert!((lift.expect("off-contact withdrawal") - sample.tip.z).abs() < 0.01);
        assert_eq!(sample.axis, Unit3::Z);
        assert!((1.0..1.02).contains(&sample.tip.z), "{sample:?}");
    }
}

#[test]
fn five_axis_tilt_clears_the_cradle_cheek_while_preserving_ball_contact() {
    // At A0 C0 the cheek starts at X 46 and reaches Z 18. A vertical
    // holder at X 31 extends to X 47 from Z 10 upwards.
    let tilt = |policy: &dyn AxisPolicy| {
        cut(
            "xyzac-table-table",
            [31.0, 0.0, 0.0],
            policy,
            CollisionResponse::TiltAway {
                max_tilt: 0.24,
                directions: 16,
            },
        )
    };
    refused(tilt(&Fixed(Unit3::Z)).unwrap_err(), "Right cradle cheek");
    let result = tilt(&LeadLean {
        lead: 0.0,
        lean: 0.0,
    })
    .unwrap();
    let [entry] = &result.avoidance[..] else {
        panic!("{:?}", result.avoidance)
    };
    assert_eq!(entry.action, AvoidanceAction::Tilted);
    assert_eq!(entry.obstacle, Some(ObstacleKind::Machine));
    let [pass] = &result.passes[..] else {
        panic!("expected one pass")
    };
    assert!(pass.samples.len() >= 2);
    for sample in &pass.samples {
        let angle = sample.axis.angle_to(&Unit3::Z);
        assert!(angle > 0.0 && angle <= 0.24 + 1e-9);
        // In the cradle frame the spindle lies in YZ. Project the mounted
        // tip onto the direction perpendicular to the tilt in XY to get
        // its distance from the mid-plane for either inverse branch.
        let axis = sample.axis.get();
        let x =
            ((31.0 + sample.tip.x) * axis.y - sample.tip.y * axis.x).abs() / axis.x.hypot(axis.y);
        assert!(x + 16.0 < 46.0, "holder reaches a cheek at X {x}");
        // The centre of a 1 mm radius ball tangent to Z0 stays at Z1.
        assert!(
            (sample.tip.z + sample.axis.get().z - 1.0).abs() < 0.01,
            "{sample:?}"
        );
    }
}
