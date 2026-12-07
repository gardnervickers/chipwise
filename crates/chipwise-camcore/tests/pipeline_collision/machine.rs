//! Pose-dependent obstacles drive the same ordered recovery as the fixed scene.

use chipwise_camcore::{
    axis::{Admissible, AxisPriority, Fixed, ObstacleKind},
    pipeline::{
        AvoidanceAction, CollisionResponse, PlanErrorKind, PoseHit, PoseHitKind, PoseObstacles,
        SplitReason, Stage, resolve,
    },
};
use chipwise_contact::ToolPose;
use chipwise_geom::{Bvh, Point2, Point3, Polyline2, Unit3, glam::DQuat};

use super::{Coupon, DEPTH, MAX_TILT, TraceCurve, normal_policy, tilt_away};

/// A body that blocks the right half of the path under the stated rule.
struct Body<F: Fn(Point3, Unit3) -> bool + Send + Sync> {
    kind: PoseHitKind,
    blocks: F,
}

impl<F: Fn(Point3, Unit3) -> bool + Send + Sync> PoseObstacles for Body<F> {
    fn pose_hit(&self, tip: Point3, axis: Unit3) -> Option<PoseHit> {
        (self.blocks)(tip, axis).then(|| PoseHit {
            kind: self.kind,
            first: "Spindle housing".into(),
            second: "A chuck".into(),
            location: tip,
            unresolved: false,
        })
    }

    fn motion_hit(&self, from: ToolPose, to: ToolPose) -> Option<PoseHit> {
        [0.0, 0.5, 1.0].into_iter().find_map(|t| {
            let axis = Unit3::new(from.axis.get().lerp(to.axis.get(), t))?;
            self.pose_hit(from.tip.lerp(to.tip, t), axis)
        })
    }
}

fn body<F: Fn(Point3, Unit3) -> bool + Send + Sync>(blocks: F) -> Body<F> {
    Body {
        kind: PoseHitKind::Body,
        blocks,
    }
}

#[test]
fn a_machine_hit_fails_with_both_bodies_named() {
    let coupon = Coupon::new(DQuat::IDENTITY);
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&[]);
    let mut env = coupon.env(&bvh, &scene, &Admissible::All);
    let fixed = Fixed(Unit3::Z);
    let job = coupon.job(&fixed, CollisionResponse::Fail);
    let free = resolve(&job, &env).unwrap();
    assert!(free.avoidance.is_empty());

    let nothing = body(|_, _| false);
    env.pose_obstacles = Some(&nothing);
    assert_eq!(resolve(&job, &env).unwrap(), free);

    let chuck = body(|tip, _| tip.x > 0.2);
    env.pose_obstacles = Some(&chuck);
    let error = resolve(&job, &env).unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    assert_eq!(error.stage, Stage::Clearance);
    let hit = error.pose_hit.as_deref().expect("machine finding");
    assert_eq!(
        (hit.first.as_str(), hit.second.as_str()),
        ("Spindle housing", "A chuck")
    );
    assert!(error.location.is_some_and(|at| at.x > 0.2 - 1e-9));
    assert!(
        error
            .message
            .contains("Spindle housing cannot clear A chuck")
    );
}

#[test]
fn travel_is_reported_as_travel() {
    let coupon = Coupon::new(DQuat::IDENTITY);
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&[]);
    let mut env = coupon.env(&bvh, &scene, &Admissible::All);
    let limit = Body {
        kind: PoseHitKind::Travel,
        blocks: |tip: Point3, _: Unit3| tip.x > 0.2,
    };
    env.pose_obstacles = Some(&limit);
    let fixed = Fixed(Unit3::Z);
    let error = resolve(&coupon.job(&fixed, CollisionResponse::Fail), &env).unwrap_err();
    assert_eq!(error.pose_hit.unwrap().kind, PoseHitKind::Travel);
    assert!(error.message.contains("would leave its travel"));
}

#[test]
fn trim_keeps_the_reachable_part_of_the_pass() {
    let mut coupon = Coupon::new(DQuat::IDENTITY);
    // Trimming ends a piece at its last clear sample.
    let stations = (0..=10).map(|i| Point2::new(-0.5 + 0.1 * f64::from(i), 0.0));
    coupon.pattern = TraceCurve::new(Polyline2::new(stations.collect()).unwrap(), DEPTH);
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&[]);
    let mut env = coupon.env(&bvh, &scene, &Admissible::All);
    let chuck = body(|tip, _| tip.x > 0.2);
    env.pose_obstacles = Some(&chuck);
    let fixed = Fixed(Unit3::Z);
    let result = resolve(&coupon.job(&fixed, CollisionResponse::Trim), &env).unwrap();
    let [piece] = result.passes.as_slice() else {
        panic!("one retained piece, got {:?}", result.passes.len());
    };
    assert!(piece.samples.iter().all(|sample| sample.tip.x <= 0.2));
    // The ledger says what was left, where, and what was in the way.
    let [trimmed] = result.avoidance.as_slice() else {
        panic!("one trimmed stretch, got {:?}", result.avoidance);
    };
    assert_eq!(trimmed.action, AvoidanceAction::Trimmed);
    assert_eq!(trimmed.obstacle, Some(ObstacleKind::Machine));
    assert_eq!(
        (
            trimmed.machine_body.as_str(),
            trimmed.obstacle_name.as_str()
        ),
        ("Spindle housing", "A chuck")
    );
    // From the first blocked station to the end of the pass, including the
    // chord that arrives at the first blocked station.
    let last_kept = piece.samples.last().unwrap().tip.x;
    assert!(trimmed.start.x > 0.2 && trimmed.start.x <= last_kept + 0.1 + 1e-9);
    assert!((trimmed.end.x - 0.5).abs() < 1e-9, "{trimmed:?}");
    assert!(
        (trimmed.length_mm - (0.5 - last_kept)).abs() < 1e-9,
        "{trimmed:?}"
    );
    assert_eq!(
        serde_json::to_value(trimmed).unwrap()["action"],
        serde_json::json!("trimmed")
    );
    assert!(
        piece
            .samples
            .last()
            .is_some_and(|sample| sample.tip.x > 0.05)
    );
    assert!(matches!(
        piece.split_after,
        Some(SplitReason::PoseCollision | SplitReason::SweepCollision)
    ));
}

#[test]
fn tilt_away_answers_a_machine_hit() {
    let coupon = Coupon::new(DQuat::IDENTITY);
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&[]);
    let mut env = coupon.env(&bvh, &scene, &Admissible::All);
    // The head fouls the table unless the tool leans at least 0.1 rad.
    let needed = 0.1;
    let head = body(move |tip, axis| tip.x > 0.0 && axis.angle_to(&Unit3::Z) < needed);
    env.pose_obstacles = Some(&head);
    let policy = normal_policy();
    let result = resolve(&coupon.job(&policy, tilt_away()), &env).unwrap();
    let [piece] = result.passes.as_slice() else {
        panic!("the whole pass should survive by tilting");
    };
    let mut tilted = 0;
    for (decision, sample) in piece.axis_decisions.iter().zip(&piece.samples) {
        assert!(
            head.pose_hit(sample.tip, sample.axis).is_none(),
            "{sample:?}"
        );
        if sample.tip.x > 0.0 {
            tilted += 1;
            assert_eq!(decision.binding, AxisPriority::CollisionAvoidance);
            assert_eq!(decision.collision_obstacle, Some(ObstacleKind::Machine));
            assert!(
                (needed - 1e-9..=needed + MAX_TILT / 8.0 + 1e-9).contains(&decision.error_rad),
                "{decision:?}"
            );
        }
    }
    assert!(tilted > 0);
    coupon.assert_clear(&result, &scene);
    let [entry] = result.avoidance.as_slice() else {
        panic!("one tilted stretch, got {:?}", result.avoidance);
    };
    assert_eq!(entry.action, AvoidanceAction::Tilted);
    assert_eq!(entry.obstacle, Some(ObstacleKind::Machine));
    assert_eq!(entry.samples, tilted);
    assert!((needed..=needed + MAX_TILT / 8.0 + 1e-9).contains(&entry.max_tilt_rad));

    // An exact axis cannot tilt, so the same hit is a located failure.
    let fixed = Fixed(Unit3::Z);
    let error = resolve(&coupon.job(&fixed, tilt_away()), &env).unwrap_err();
    assert!(error.pose_hit.is_some());
}

#[test]
fn lift_answers_a_machine_hit() {
    let coupon = Coupon::new(DQuat::IDENTITY);
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&[]);
    let mut env = coupon.env(&bvh, &scene, &Admissible::All);
    let fixed = Fixed(Unit3::Z);
    let free = resolve(&coupon.job(&fixed, CollisionResponse::Fail), &env).unwrap();
    let floor = free.passes[0].samples[0].tip.z;
    // Z travel ends 0.3 mm above the programmed depth on the right half.
    let stop = body(move |tip, _| tip.x > 0.0 && tip.z < floor + 0.3);
    env.pose_obstacles = Some(&stop);
    let result = resolve(
        &coupon.job(&fixed, CollisionResponse::Lift { max: 2.0 }),
        &env,
    )
    .unwrap();
    let lifted: Vec<_> = result
        .passes
        .iter()
        .flat_map(|piece| piece.samples.iter().zip(&piece.off_contact))
        .filter(|(sample, _)| sample.tip.x > 0.0)
        .collect();
    assert!(!lifted.is_empty());
    let [entry] = result.avoidance.as_slice() else {
        panic!("one lifted stretch, got {:?}", result.avoidance);
    };
    assert_eq!(entry.action, AvoidanceAction::Lifted);
    assert_eq!(entry.samples, lifted.len());
    assert!((0.3..0.31).contains(&entry.max_lift_mm));
    for (sample, lift) in lifted {
        let lift = lift.expect("lift recorded");
        assert!((0.3..0.3 + 0.01).contains(&lift), "{lift}");
        assert!(stop.pose_hit(sample.tip, sample.axis).is_none());
    }
}

#[test]
fn linked_preview_keeps_the_complete_cut_and_reports_the_machine_contacts() {
    use chipwise_camcore::{
        link::{EntryStyle, LeadStyle, LinkOptions, StandardLinker},
        pipeline::{PlanOptions, Projection, plan, preview_linked_cuts},
    };
    use chipwise_toolpath::Span;

    let mut coupon = Coupon::new(DQuat::IDENTITY);
    coupon.pattern = TraceCurve::new(
        Polyline2::new(vec![
            Point2::new(-4.0, 0.0),
            Point2::new(-2.0, 0.0),
            Point2::new(0.0, 0.0),
            Point2::new(2.0, 0.0),
            Point2::new(4.0, 0.0),
        ])
        .unwrap(),
        0.05,
    );
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&[]);
    let mut env = coupon.env(&bvh, &scene, &Admissible::All);
    let fixed = Fixed(Unit3::Z);
    let mut job = coupon.job(&fixed, CollisionResponse::Fail);
    job.projection = Projection::CheckOnly;
    job.depth = 0.05;
    let linker = StandardLinker::new(
        LinkOptions {
            entry: vec![EntryStyle::Plunge],
            lead_in: vec![LeadStyle::None],
            stock_margin: 0.0,
            ..LinkOptions::default()
        },
        None,
    );
    let reference = plan(&job, &mut env, &linker).unwrap();
    let chuck = body(|tip, _| (tip.x.abs() - 2.0).abs() < 0.1);
    env.pose_obstacles = Some(&chuck);
    assert_eq!(
        plan(&job, &mut env, &linker).unwrap_err().kind,
        PlanErrorKind::CollisionUnresolved
    );
    let (path, hits) = preview_linked_cuts(&job, &env, &linker, &PlanOptions::default()).unwrap();
    assert_eq!(path, reference);
    for x in [-2.0, 2.0] {
        assert!(hits.iter().any(|hit| (hit.at.x - x).abs() < 0.1));
    }
    for hit in hits {
        let Span::ConstantAxis { moves, .. } = &path.spans[hit.span] else {
            panic!("expected fixed-axis cut");
        };
        let curve = &moves[hit.item].curve;
        assert!(
            curve
                .point_at(curve.length() * hit.fraction)
                .distance(hit.at)
                < 1e-8
        );
        assert!(hit.text.contains("Spindle housing"));
    }
    // The fixed-scene sweep also retains a cutter crossing a fixture.
    let fixtures = [super::box_mesh(
        Point3::new(-0.3, -0.1, 0.0),
        Point3::new(0.3, 0.1, 0.8),
        DQuat::IDENTITY,
    )];
    let scene = coupon.scene(&fixtures);
    let mut env = coupon.env(&bvh, &scene, &Admissible::All);
    assert_eq!(
        plan(&job, &mut env, &linker).unwrap_err().kind,
        PlanErrorKind::CollisionUnresolved
    );
    let (path, hits) = preview_linked_cuts(&job, &env, &linker, &PlanOptions::default()).unwrap();
    assert!(hits.iter().any(|hit| hit.text.contains("fixture")));
    assert_eq!(
        path.spans
            .iter()
            .filter_map(|s| match s {
                Span::ConstantAxis { moves, .. } => Some(
                    moves
                        .iter()
                        .filter(|m| m.kind == chipwise_toolpath::MoveKind::Cut)
                        .map(|m| m.curve.length())
                        .sum::<f64>()
                ),
                _ => None,
            })
            .sum::<f64>(),
        8.0
    );
}
