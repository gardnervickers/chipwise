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
    /// Part-frame z at the top of travel, where the machine knows it.
    top: Option<f64>,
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

    fn safe_height(&self, tip: Point3, axis: Unit3) -> Option<f64> {
        let top = self.top?;
        let rise = axis.get().z;
        (rise > 0.0).then(|| (top - tip.z) / rise)
    }
}

fn body<F: Fn(Point3, Unit3) -> bool + Send + Sync>(blocks: F) -> Body<F> {
    Body {
        kind: PoseHitKind::Body,
        blocks,
        top: None,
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
        top: None,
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
            entry: chipwise_camcore::link::EntryOptions {
                styles: vec![EntryStyle::Plunge],
                ..Default::default()
            },
            leads: chipwise_camcore::link::LeadOptions {
                inbound: vec![LeadStyle::None],
                ..Default::default()
            },
            stock: chipwise_camcore::link::StockOptions {
                margin: 0.0,
                ..Default::default()
            },
            ..Default::default()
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
    let path = path.path;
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
        path.path
            .spans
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

/// Two rows on the floor, 2 mm apart end to start along x, at a level
/// just above the part so a link can stay down between them.
struct Rows;

const ROW_LEVEL: f64 = 0.05;

impl chipwise_camcore::pattern::Pattern for Rows {
    fn generate(
        &self,
        _: &chipwise_camcore::pattern::PatternCtx<'_>,
    ) -> Result<Vec<chipwise_camcore::pattern::Pass>, chipwise_camcore::pipeline::PlanError> {
        use chipwise_camcore::pattern::{Pass, PassInfo};
        Ok([(-3.0, -1.0), (1.0, 3.0)]
            .into_iter()
            .enumerate()
            .map(|(id, (from, to))| {
                Pass::chart_polyline(
                    PassInfo::cut(u32::try_from(id).unwrap(), ROW_LEVEL),
                    Polyline2::new(vec![Point2::new(from, 0.0), Point2::new(to, 0.0)]).unwrap(),
                )
            })
            .collect())
    }
}

/// Plans the two rows with a stay-down linker, against `machine` if given.
fn rows_plan(
    machine: Option<&dyn PoseObstacles>,
) -> Result<
    (
        chipwise_toolpath::Toolpath,
        chipwise_camcore::pipeline::PlanStats,
    ),
    chipwise_camcore::pipeline::PlanError,
> {
    use chipwise_camcore::{
        link::{EntryStyle, LeadStyle, LinkOptions, StandardLinker},
        pipeline::{PlanOptions, Projection, plan_with_stats},
    };
    let coupon = Coupon::new(DQuat::IDENTITY);
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&[]);
    let mut env = coupon.env(&bvh, &scene, &Admissible::All);
    env.pose_obstacles = machine;
    let fixed = Fixed(Unit3::Z);
    let mut job = coupon.job(&fixed, CollisionResponse::Fail);
    job.pattern = &Rows;
    job.projection = Projection::CheckOnly;
    job.depth = ROW_LEVEL;
    let linker = StandardLinker::new(
        LinkOptions {
            entry: chipwise_camcore::link::EntryOptions {
                styles: vec![EntryStyle::Plunge],
                ..Default::default()
            },
            leads: chipwise_camcore::link::LeadOptions {
                inbound: vec![LeadStyle::None],
                ..Default::default()
            },
            stock: chipwise_camcore::link::StockOptions {
                margin: 0.0,
                ..Default::default()
            },
            ..Default::default()
        },
        None,
    );
    plan_with_stats(&job, &mut env, &linker, &PlanOptions::default())
        .map(|(linked, stats)| (linked.path, stats))
}

/// Tip points along every non-cutting move, no more than 0.05 mm apart.
fn link_points(path: &chipwise_toolpath::Toolpath) -> Vec<Point3> {
    use chipwise_toolpath::{MoveKind, Span};
    let mut points = Vec::new();
    for span in &path.spans {
        match span {
            Span::ConstantAxis { moves, .. } => {
                for item in moves.iter().filter(|item| item.kind != MoveKind::Cut) {
                    let length = item.curve.length();
                    let steps = (length / 0.05).ceil().max(1.0) as u32;
                    points.extend((0..=steps).map(|i| {
                        item.curve
                            .point_at(length * f64::from(i) / f64::from(steps))
                    }));
                }
            }
            Span::Simultaneous { samples, .. } => {
                points.extend(samples.iter().map(|sample| sample.tip));
            }
            Span::Spline { curve, .. } => {
                points.extend((0..=64).map(|i| curve.point(f64::from(i) / 64.0)));
            }
            Span::Reposition { from, to, .. } => points.extend([from.tip, to.tip]),
            _ => {}
        }
    }
    points
}

#[test]
fn a_machine_that_meets_no_link_leaves_the_rows_unchanged() {
    let (reference, _) = rows_plan(None).unwrap();
    let nothing = body(|_, _| false);
    let (path, stats) = rows_plan(Some(&nothing)).unwrap();
    assert_eq!(path, reference);
    assert!(stats.work.machine_chord_checks > 0);
}

/// Height in mm of the body between the rows above the part.
const BODY_TOP: f64 = 2.0;

#[test]
fn a_link_that_would_meet_the_machine_goes_over_it() {
    let (reference, _) = rows_plan(None).unwrap();
    // The low route between the rows passes through the body.
    assert!(
        link_points(&reference)
            .iter()
            .any(|point| point.x.abs() < 0.5 && point.z < BODY_TOP)
    );
    let between = body(|tip, _| tip.x.abs() < 0.5 && tip.z < BODY_TOP);
    let (path, stats) = rows_plan(Some(&between)).unwrap();
    assert_ne!(path, reference);
    let crossing: Vec<_> = link_points(&path)
        .into_iter()
        .filter(|point| point.x.abs() < 0.5)
        .collect();
    assert!(!crossing.is_empty());
    let lowest = crossing.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
    assert!(lowest >= BODY_TOP, "the link dips to z {lowest}");
    // Both rows are still cut in full.
    let cut: f64 = path
        .spans
        .iter()
        .filter_map(|span| match span {
            chipwise_toolpath::Span::ConstantAxis { moves, .. } => Some(
                moves
                    .iter()
                    .filter(|item| item.kind == chipwise_toolpath::MoveKind::Cut)
                    .map(|item| item.curve.length())
                    .sum::<f64>(),
            ),
            _ => None,
        })
        .sum();
    assert!((cut - 4.0).abs() < 1e-9, "{cut}");
    // A deterministic budget, a little above the 9 machine chords and 12
    // link candidates measured when this was written.
    assert!(
        stats.work.machine_chord_checks <= 12,
        "{}",
        stats.work.machine_chord_checks
    );
    assert!(
        stats.work.link_candidates_tried <= 16,
        "{}",
        stats.work.link_candidates_tried
    );
}

#[test]
fn a_piece_only_the_machine_keeps_from_linking_names_both_bodies() {
    let wall = body(|tip, _| tip.x.abs() < 0.5);
    let error = rows_plan(Some(&wall)).unwrap_err();
    assert_eq!(error.stage, Stage::Linking);
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    let hit = error.pose_hit.as_deref().expect("machine finding");
    assert_eq!(
        (hit.first.as_str(), hit.second.as_str()),
        ("Spindle housing", "A chuck")
    );
    assert!(hit.location.x.abs() < 0.5, "{hit:?}");
    assert!(
        error
            .message
            .contains("Spindle housing cannot clear A chuck"),
        "{}",
        error.message
    );
}

/// Height in mm of a body between the rows that no rung of the retract
/// ladder clears (the highest tops out near z 83 on this coupon), and the
/// top of z travel above it.
const TOWER_TOP: f64 = 100.0;
const TRAVEL_TOP: f64 = 150.0;

/// A tall body between the rows, under a machine that stops at
/// `TRAVEL_TOP` and knows that as its safe height when `top` says so.
fn tower(top: Option<f64>) -> Body<impl Fn(Point3, Unit3) -> bool + Send + Sync> {
    Body {
        kind: PoseHitKind::Body,
        blocks: |tip: Point3, _: Unit3| {
            (tip.x.abs() < 0.5 && tip.z < TOWER_TOP) || tip.z > TRAVEL_TOP
        },
        top,
    }
}

#[test]
fn a_link_boxed_in_by_the_machine_climbs_to_its_safe_height() {
    let (path, _) = rows_plan(Some(&tower(Some(TRAVEL_TOP)))).unwrap();
    let points = link_points(&path);
    let crossing: Vec<_> = points.iter().filter(|point| point.x.abs() < 0.5).collect();
    assert!(!crossing.is_empty());
    let lowest = crossing.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
    assert!(lowest >= TOWER_TOP, "the link dips to z {lowest}");
    // The top of the link is the safe height, less the linker's margin.
    let highest = points.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
    assert!(
        (highest - (TRAVEL_TOP - 1.0)).abs() < 1e-6,
        "the link tops out at z {highest}"
    );
    let cut: f64 = path
        .spans
        .iter()
        .filter_map(|span| match span {
            chipwise_toolpath::Span::ConstantAxis { moves, .. } => Some(
                moves
                    .iter()
                    .filter(|item| item.kind == chipwise_toolpath::MoveKind::Cut)
                    .map(|item| item.curve.length())
                    .sum::<f64>(),
            ),
            _ => None,
        })
        .sum();
    assert!((cut - 4.0).abs() < 1e-9, "{cut}");

    // A link the ladder already gets over never climbs that far.
    let low = Body {
        kind: PoseHitKind::Body,
        blocks: |tip: Point3, _: Unit3| tip.x.abs() < 0.5 && tip.z < BODY_TOP,
        top: Some(TRAVEL_TOP),
    };
    let over = body(|tip, _| tip.x.abs() < 0.5 && tip.z < BODY_TOP);
    assert_eq!(
        rows_plan(Some(&low)).unwrap().0,
        rows_plan(Some(&over)).unwrap().0
    );
}

#[test]
fn without_a_safe_height_the_boxed_in_link_is_still_refused() {
    let error = rows_plan(Some(&tower(None))).unwrap_err();
    assert_eq!(error.stage, Stage::Linking);
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    let hit = error.pose_hit.as_deref().expect("machine finding");
    assert_eq!(
        (hit.first.as_str(), hit.second.as_str()),
        ("Spindle housing", "A chuck")
    );
}

#[test]
fn an_uncertified_approach_is_not_retried_from_high_above_the_same_column() {
    // A bounded sweep can be inconclusive at one subdivision and clear
    // with another. The linker must not climb to get a different answer
    // about the descent that starts the first row.
    struct Unresolved;
    impl PoseObstacles for Unresolved {
        fn pose_hit(&self, _: Point3, _: Unit3) -> Option<PoseHit> {
            None
        }

        fn motion_hit(&self, from: ToolPose, to: ToolPose) -> Option<PoseHit> {
            (from.tip.z > to.tip.z && from.tip.z < 10.0).then(|| PoseHit {
                kind: PoseHitKind::Body,
                first: "Head".into(),
                second: "Table".into(),
                location: to.tip,
                unresolved: true,
            })
        }

        fn safe_height(&self, tip: Point3, _: Unit3) -> Option<f64> {
            Some(TRAVEL_TOP - tip.z)
        }
    }
    let error = rows_plan(Some(&Unresolved)).unwrap_err();
    assert_eq!(error.stage, Stage::Linking);
    assert!(error.pose_hit.is_some_and(|hit| hit.unresolved));
}

#[test]
fn a_machine_height_below_a_blocked_approach_can_still_clear_the_crossing() {
    let top = 15.0;
    let body = Body {
        kind: PoseHitKind::Body,
        blocks: |tip: Point3, _: Unit3| (tip.x.abs() < 0.5 && tip.z < 10.0) || tip.z > top,
        top: Some(top),
    };
    let (path, _) = rows_plan(Some(&body)).unwrap();
    let points = link_points(&path);
    assert!(points.iter().all(|p| p.z <= top));
    assert!(points.iter().any(|p| p.x.abs() < 0.5 && p.z >= 10.0));
}

/// Records where every chained machine query is seeded from, and answers
/// as the body it wraps.
struct Seeds<'a> {
    body: &'a dyn PoseObstacles,
    seen: std::sync::Mutex<Vec<(ToolPose, ToolPose)>>,
}

impl PoseObstacles for Seeds<'_> {
    fn pose_hit(&self, tip: Point3, axis: Unit3) -> Option<PoseHit> {
        self.body.pose_hit(tip, axis)
    }

    fn motion_hit(&self, from: ToolPose, to: ToolPose) -> Option<PoseHit> {
        self.body.motion_hit(from, to)
    }

    fn path_hit_from(&self, near: ToolPose, poses: &[ToolPose]) -> Option<PoseHit> {
        self.seen.lock().unwrap().push((near, poses[0]));
        self.body.path_hit_from(near, poses)
    }
}

#[test]
fn a_link_is_judged_from_the_end_of_the_previous_piece() {
    let between = body(|tip, _| tip.x.abs() < 0.5 && tip.z < BODY_TOP);
    let (reference, _) = rows_plan(Some(&between)).unwrap();
    let seeds = Seeds {
        body: &between,
        seen: Default::default(),
    };
    let (path, _) = rows_plan(Some(&seeds)).unwrap();
    assert_eq!(path, reference);
    let seen = seeds.seen.into_inner().unwrap();
    // The link over the body leaves the first row in more than one move.
    // Each move after the first is judged from where the link began.
    let seeded: Vec<_> = seen
        .iter()
        .filter(|(near, start)| near != start)
        .map(|(near, _)| *near)
        .collect();
    assert!(!seeded.is_empty(), "{seen:?}");
    assert!(seeded.iter().all(|near| *near == seeded[0]), "{seeded:?}");
    // The first row ends at x = -1.
    assert!(seeded[0].tip.x < -0.5, "{:?}", seeded[0]);
}
