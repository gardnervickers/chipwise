use super::*;
use chipwise_camcore::{
    axis::{AxisCtx, AxisFreedom, AxisRequest, Interpolated, LeadLean, PassPoint},
    pipeline::{PlanOptions, Projection, resolve_with_stats},
};

struct AimAt(Point3);

impl AxisPolicy for AimAt {
    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        AxisRequest::new(
            Unit3::new(self.0 - at.guide).unwrap(),
            AxisFreedom::Flexible,
        )
    }
}

fn on_arc(a: Unit3, b: Unit3, t: f64) -> Unit3 {
    let angle = a.angle_to(&b);
    if angle <= 1.0e-12 {
        return a;
    }
    Unit3::new(a.get() * ((1.0 - t) * angle).sin() + b.get() * (t * angle).sin()).unwrap()
}

#[test]
fn aiming_at_a_point_tracks_the_true_axis_over_a_long_row() {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let a = Point3::new(-3.5, 0.0, -1.0);
    let b = Point3::new(3.5, 0.0, -1.0);
    let aim = AimAt(Point3::new(0.0, 0.0, 4.0));
    let pattern = guide(&[a, b]);
    let env = env(&bvh, &scene, &assembly, &Admissible::All);
    let result = resolve(&op(&chart, &pattern, &aim), &env).unwrap();
    assert_eq!(
        result.passes.len(),
        1,
        "{:?}",
        result
            .passes
            .iter()
            .map(|piece| (piece.split_before, piece.split_after))
            .collect::<Vec<_>>()
    );
    let pass = &result.passes[0];
    let parameters = pass.guide_parameters.as_ref().unwrap();
    assert_eq!(parameters[0], 0.0);
    assert!((parameters.last().unwrap() - a.distance(b)).abs() < 1.0e-12);

    // Aim and endpoint interpolation agree at the midpoint by symmetry.
    // At the quarter point, the original edge misses by much more than the share.
    let true_axis = |s: f64| Unit3::new(aim.0 - a.lerp(b, s / a.distance(b))).unwrap();
    let err_mm = |axis: Unit3, requested: Unit3| {
        2.0 * assembly.reach() * (axis.angle_to(&requested) / 2.0).sin()
    };
    let share = BUDGET.share(ToleranceStage::Orientation);
    assert!(err_mm(on_arc(true_axis(0.0), true_axis(7.0), 0.5), true_axis(3.5)) < 1e-12);
    assert!(
        err_mm(
            on_arc(true_axis(0.0), true_axis(7.0), 0.25),
            true_axis(1.75)
        ) > 10.0 * share
    );
    let mut maximum: f64 = 0.0;
    for (poses, arc) in pass.samples.windows(2).zip(parameters.windows(2)) {
        for n in 0..=32 {
            let t = f64::from(n) / 32.0;
            let requested = true_axis((arc[1] - arc[0]).mul_add(t, arc[0]));
            maximum = maximum.max(err_mm(on_arc(poses[0].axis, poses[1].axis, t), requested));
        }
    }
    assert!(
        maximum <= share,
        "dense orientation error {maximum} mm exceeds {share} mm"
    );
    let recorded = result.tolerance.used(ToleranceStage::Orientation);
    assert!(recorded > 0.0 && recorded <= share, "{recorded}");
    assert!(
        maximum <= recorded,
        "dense orientation error {maximum} mm exceeds the reported use {recorded} mm"
    );
}

#[test]
fn constant_policy_retains_the_original_guide_vertices() {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let a = Point3::new(-3.5, 0.0, -1.0);
    let b = Point3::new(3.5, 0.0, -1.0);
    let path = Polyline3::new(vec![a, b]).unwrap();
    let pattern = guide(path.points());
    let env = env(&bvh, &scene, &assembly, &Admissible::All);
    let result = resolve(&op(&chart, &pattern, &Fixed(Unit3::Z)), &env).unwrap();
    let locator = Locator::new(&bvh, assembly.cutter(), 0.0, &BUDGET).unwrap();
    let baseline = locator
        .sample_guide(
            &Guide {
                path: &path,
                axes: GuideAxes::Fixed(Unit3::Z),
                projection: GuideProjection::ToolAxis,
                t_min: 0.0,
                t_max: 3.0,
            },
            &AdaptiveOptions::default(),
            &BUDGET,
        )
        .unwrap();
    assert_eq!(result.passes.len(), 1);
    assert_eq!(
        result.passes[0].guide_parameters.as_deref().unwrap(),
        baseline
            .samples
            .iter()
            .map(|sample| sample.s)
            .collect::<Vec<_>>(),
    );
    assert_eq!(result.tolerance.used(ToleranceStage::Orientation), 0.0);
}

struct TurnAlongRow;

impl AxisPolicy for TurnAlongRow {
    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        AxisRequest::new(row_axis(at.guide.x), AxisFreedom::Flexible)
    }
}

fn row_axis(x: f64) -> Unit3 {
    let (sin, cos) = (0.02 * x).sin_cos();
    Unit3::new(Vec3::new(sin, 0.0, cos)).unwrap()
}

#[test]
fn orientation_tolerance_includes_the_locators_certified_bound() {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let start = Point3::new(-3.0, 0.0, -1.0);
    let end = Point3::new(3.0, 0.0, -1.0);
    let path = Polyline3::new(vec![start, end]).unwrap();
    let pattern = guide(path.points());
    let job = op(&chart, &pattern, &TurnAlongRow);
    let result = resolve(&job, &env(&bvh, &scene, &assembly, &Admissible::All)).unwrap();

    // TurnAlongRow varies the angle linearly along a great circle. Its
    // endpoint slerp is the requested field, so the policy residual is zero
    // up to roundoff and the locator has effectively the full budget.
    let axes = [row_axis(start.x), row_axis(end.x)];
    let part_radius = part
        .vertices()
        .iter()
        .map(|p| p.distance(start))
        .fold(0.0, f64::max);
    let expected = Locator::new(&bvh, assembly.cutter(), job.allowance, &BUDGET)
        .unwrap()
        .sample_guide(
            &Guide {
                path: &path,
                axes: GuideAxes::PerVertex(&axes),
                projection: GuideProjection::ToolAxis,
                t_min: 0.0,
                t_max: part_radius + path.length() + job.clearance_margin + job.allowance,
            },
            &AdaptiveOptions::default(),
            &BUDGET,
        )
        .unwrap()
        .stats
        .max_orientation_deviation;
    assert!(expected > 1.0e-6, "fixture must produce a meaningful bound");
    let recorded = result.tolerance.used(ToleranceStage::Orientation);
    assert!(
        (recorded - expected).abs() < 1.0e-12,
        "Orientation records {recorded} mm, but the locator certified {expected} mm"
    );
}

#[test]
fn located_intermediate_axes_must_remain_in_the_machine_set() {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let pattern = guide(&[Point3::new(-3.0, 0.0, -1.0), Point3::new(3.0, 0.0, -1.0)]);
    // The policy endpoints and all three refinement probes are reachable.
    // The locator inserts additional poses between these five directions.
    let set = Admissible::Union(
        [-3.0, -1.5, 0.0, 1.5, 3.0]
            .into_iter()
            .map(|x| Admissible::Single(row_axis(x)))
            .collect(),
    );
    let job = op(&chart, &pattern, &TurnAlongRow);
    let baseline = resolve(&job, &env(&bvh, &scene, &assembly, &Admissible::All)).unwrap();
    assert!(
        baseline
            .passes
            .iter()
            .flat_map(|piece| &piece.samples)
            .any(|s| set.project(s.axis).error_rad > 0.001)
    );
    let error = resolve(&job, &env(&bvh, &scene, &assembly, &set)).unwrap_err();
    assert_eq!(error.stage, Stage::Admissibility);
    assert!(
        matches!(error.kind, PlanErrorKind::UnreachableOrientation { error_rad } if error_rad > 0.001)
    );
    assert!(
        error
            .location
            .is_some_and(|tip| (-3.0..3.0).contains(&tip.x))
    );
}

#[test]
fn explicit_pose_chord_checks_admissibility_between_valid_endpoints() {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let mut left = explicit(Point3::new(-2.0, 0.0, 1.0));
    let mut right = explicit(Point3::new(2.0, 0.0, 1.0));
    left.axis = row_axis(-2.0);
    right.axis = row_axis(2.0);
    let set = Admissible::Union(vec![
        Admissible::Single(left.axis),
        Admissible::Single(right.axis),
    ]);
    assert!(set.contains(left.axis, 0.0) && set.contains(right.axis, 0.0));
    let pattern = Passes(vec![Pass::Poses {
        info: PassInfo::cut(18, 0.0),
        samples: vec![left, right],
    }]);
    let job = op(&chart, &pattern, &SolverAxes);
    assert_eq!(
        resolve(&job, &env(&bvh, &scene, &assembly, &Admissible::All))
            .unwrap()
            .passes
            .len(),
        1
    );
    let error = resolve(&job, &env(&bvh, &scene, &assembly, &set)).unwrap_err();
    assert_eq!(error.stage, Stage::Admissibility);
    assert!(
        matches!(error.kind, PlanErrorKind::UnreachableOrientation { error_rad } if error_rad > 0.001)
    );
    assert_eq!(error.location, Some(Point3::new(-1.0, 0.0, 1.0)));
}

struct Discontinuous;

impl AxisPolicy for Discontinuous {
    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        AxisRequest::new(
            row_axis(if at.guide.x < 0.137 { -2.0 } else { 2.0 }),
            AxisFreedom::Flexible,
        )
    }
}

#[test]
fn unresolvable_policy_reports_tolerance_at_the_refinement_depth_cap() {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let pattern = linear_guide();
    let error = resolve(
        &op(&chart, &pattern, &Discontinuous),
        &env(&bvh, &scene, &assembly, &Admissible::All),
    )
    .unwrap_err();
    assert_eq!(error.stage, Stage::AxisPolicy);
    assert_eq!(error.kind, PlanErrorKind::ToleranceNotAchievable);
    assert!(error.location.is_some_and(|p| (p.x - 0.137).abs() < 0.001));
}

#[test]
fn converged_contact_axes_with_a_jump_get_one_sided_pieces() {
    struct ContactJump;
    impl AxisPolicy for ContactJump {
        fn axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> AxisRequest {
            if at.contact_normal.is_some() {
                Discontinuous.axis(at, ctx)
            } else {
                AxisRequest::new(at.chart_normal, AxisFreedom::Flexible)
            }
        }

        fn needs_contact_normal(&self) -> bool {
            true
        }
    }

    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let result = resolve(
        &op(&chart, &linear_guide(), &ContactJump),
        &env(&bvh, &scene, &assembly, &Admissible::All),
    )
    .unwrap();
    let [left, right] = result.passes.as_slice() else {
        panic!("expected two one-sided pieces");
    };
    assert_eq!(left.split_after, Some(SplitReason::PolicyDiscontinuity));
    assert_eq!(right.split_before, Some(SplitReason::PolicyDiscontinuity));
    let a = *left.guide_parameters.as_ref().unwrap().last().unwrap();
    let b = right.guide_parameters.as_ref().unwrap()[0];
    assert!(a < 4.137 && b >= 4.137);
    assert!(b - a <= BUDGET.share(ToleranceStage::Contact) / 8.0);
    for (pass, row) in [(left, -2.0), (right, 2.0)] {
        assert!(pass.samples.iter().all(|sample| {
            axis_error_mm(sample.axis, row_axis(row), assembly.reach())
                <= BUDGET.share(ToleranceStage::Orientation)
        }));
    }
}

struct FeedLean(f64);

impl AxisPolicy for FeedLean {
    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        AxisRequest::new(
            Unit3::new(at.chart_normal.get() + self.0 * at.feed_direction.get()).unwrap(),
            AxisFreedom::Flexible,
        )
    }
}

fn lean_axis(tangent: Vec3, strength: f64) -> Unit3 {
    Unit3::new(Vec3::Z + strength * tangent).unwrap()
}

fn axis_error_mm(a: Unit3, b: Unit3, reach: f64) -> f64 {
    2.0 * reach * (a.angle_to(&b) / 2.0).sin()
}

#[test]
fn feed_lean_follows_a_sampled_part_frame_arc() {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let increment = 10_f64.to_radians();
    let start = -60_f64.to_radians();
    let vertices: Vec<_> = (0..=12)
        .map(|i| {
            let (sin, cos) = (start + f64::from(i) * increment).sin_cos();
            Point3::new(2.8 * cos, 2.8 * sin, -1.0)
        })
        .collect();
    let chord = vertices[0].distance(vertices[1]);
    let pattern = guide(&vertices);
    let result = resolve(
        &op(&chart, &pattern, &FeedLean(0.1)),
        &env(&bvh, &scene, &assembly, &Admissible::All),
    )
    .unwrap();
    assert_eq!(result.passes.len(), 1, "{:?}", result.passes);
    let pass = &result.passes[0];
    assert_eq!((pass.split_before, pass.split_after), (None, None));
    let parameters = pass.guide_parameters.as_ref().unwrap();
    assert!((parameters.last().unwrap() - 12.0 * chord).abs() < 1.0e-10);
    let mut probes = 0;
    let mut maximum: f64 = 0.0;
    for (poses, arc) in pass.samples.windows(2).zip(parameters.windows(2)) {
        for n in 0..=16 {
            let t = f64::from(n) / 16.0;
            let s = (arc[1] - arc[0]).mul_add(t, arc[0]);
            // The incoming and outgoing chords determine the symmetric
            // estimate at interior vertices. Open endpoints are one-sided.
            if !(chord + 1.0e-12..11.0 * chord - 1.0e-12).contains(&s) {
                continue;
            }
            let (sin, cos) = (start + increment * s / chord).sin_cos();
            let expected = lean_axis(Vec3::new(-sin, cos, 0.0), 0.1);
            let actual = on_arc(poses[0].axis, poses[1].axis, t);
            maximum = maximum.max(axis_error_mm(actual, expected, assembly.reach()));
            probes += 1;
        }
    }
    assert!(probes > 100);
    let share = BUDGET.share(ToleranceStage::Orientation);
    assert!(
        maximum <= share,
        "sampled circular guide axis error {maximum} mm exceeds {share} mm"
    );
}

fn right_angle_guide() -> Passes {
    guide(&[
        Point3::new(-3.0, 0.0, -1.0),
        Point3::new(0.0, 0.0, -1.0),
        Point3::new(0.0, 2.0, -1.0),
    ])
}

#[test]
fn a_sharp_feed_lean_corner_splits_and_links() {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let pattern = right_angle_guide();
    let job = op(&chart, &pattern, &FeedLean(0.1));
    let mut env = env(&bvh, &scene, &assembly, &Admissible::All);
    let result = resolve(&job, &env).unwrap();
    let [incoming, outgoing] = result.passes.as_slice() else {
        panic!("expected two guide pieces, got {}", result.passes.len());
    };
    assert_eq!(incoming.split_after, Some(SplitReason::AxisCorner));
    assert_eq!(outgoing.split_before, Some(SplitReason::AxisCorner));
    let before = tool_pose(incoming.samples.last().unwrap());
    let after = tool_pose(outgoing.samples.first().unwrap());
    assert!(before.axis.angle_to(&lean_axis(Vec3::X, 0.1)) < 1.0e-12);
    assert!(after.axis.angle_to(&lean_axis(Vec3::Y, 0.1)) < 1.0e-12);

    let path = plan(&job, &mut env, &DirectRetractLinker).unwrap().path;
    path.validate(&ValidateOptions {
        axis_lever: assembly.reach(),
        ..ValidateOptions::default()
    })
    .unwrap();
    let mut repositions = path
        .spans
        .iter()
        .enumerate()
        .filter_map(|(i, span)| match span {
            Span::Reposition { from, to, .. } => Some((i, from, to)),
            _ => None,
        });
    let (index, from, to) = repositions.next().expect("expected a checked reposition");
    assert!(repositions.next().is_none(), "unexpected extra reposition");
    let raised_from = ToolPose {
        tip: from.tip,
        axis: from.axis,
    };
    let raised_to = ToolPose {
        tip: to.tip,
        axis: to.axis,
    };
    for (span, kind, start, end) in [
        (
            &path.spans[index - 1],
            MoveKind::Retract,
            before,
            raised_from,
        ),
        (&path.spans[index + 1], MoveKind::Plunge, raised_to, after),
    ] {
        let Span::ConstantAxis { axis, moves } = span else {
            panic!("expected an axial link, got {span:?}");
        };
        let [motion] = moves.as_slice() else {
            panic!("expected one axial link move, got {moves:?}");
        };
        assert_eq!(motion.kind, kind);
        assert_eq!(
            motion.curve,
            Curve3::Line {
                from: start.tip,
                to: end.tip
            }
        );
        assert_eq!(*axis, start.axis);
        assert_eq!(*axis, end.axis);
    }
    assert!(raised_from.tip.z > 0.0 && raised_to.tip.z > 0.0);
    for (a, b) in [
        (before, raised_from),
        (raised_from, raised_to),
        (raised_to, after),
    ] {
        assert_checked_line(&scene, &assembly, a, b);
        let sweep = LinearMove::new(a, b, &assembly).unwrap();
        assert!(matches!(
            swept_gouge(
                &scene,
                &assembly,
                &sweep,
                SweepOptions {
                    tolerance: BUDGET.total(),
                    ..SweepOptions::default()
                }
            )
            .unwrap()
            .status,
            SweepStatus::Clear
        ));
    }
}

#[test]
fn a_corner_with_matching_projected_axes_stays_in_one_piece() {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let pattern = right_angle_guide();
    let aim = AimAt(Point3::new(1.0, 0.5, 18.0));
    let fixed = Fixed(Unit3::Z);
    let normal = ChartNormal;
    let lean = FeedLean(0.1);
    let single = Admissible::Single(Unit3::Z);
    let all = Admissible::All;
    let results: Vec<_> = [
        (&fixed as &dyn AxisPolicy, &all),
        (&normal, &all),
        (&aim, &all),
        (&lean, &single),
    ]
    .into_iter()
    .map(|(policy, admissible)| {
        let result = resolve(
            &op(&chart, &pattern, policy),
            &env(&bvh, &scene, &assembly, admissible),
        )
        .unwrap();
        assert_eq!(result.passes.len(), 1, "{:?}", result.passes);
        let mut pass = result.passes.into_iter().next().unwrap();
        assert_eq!((pass.split_before, pass.split_after), (None, None));
        pass.guide_parameters.take().unwrap()
    })
    .collect();
    // The constant policies and the projected lean have exactly the same
    // locator sampling as the original two guide edges.
    let Pass::Guide { path, .. } = &pattern.0[0] else {
        unreachable!();
    };
    let original = Locator::new(&bvh, assembly.cutter(), 0.0, &BUDGET)
        .unwrap()
        .sample_guide(
            &Guide {
                path,
                axes: GuideAxes::Fixed(Unit3::Z),
                projection: GuideProjection::ToolAxis,
                t_min: 0.0,
                t_max: 3.0,
            },
            &AdaptiveOptions::default(),
            &BUDGET,
        )
        .unwrap()
        .samples
        .into_iter()
        .map(|sample| sample.s)
        .collect::<Vec<_>>();
    for index in [0, 1, 3] {
        assert_eq!(results[index], original);
    }
    assert!(results[2].contains(&3.0));
}

#[test]
fn a_sub_tolerance_corner_jump_is_accounted_for_without_splitting() {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let pattern = right_angle_guide();
    let share = BUDGET.share(ToleranceStage::Orientation);
    let strength = 0.8 * share / (std::f64::consts::SQRT_2 * assembly.reach());
    let incoming = lean_axis(Vec3::X, strength);
    let outgoing = lean_axis(Vec3::Y, strength);
    let jump = axis_error_mm(incoming, outgoing, assembly.reach());
    assert!((0.75 * share..share).contains(&jump));

    let result = resolve(
        &op(&chart, &pattern, &FeedLean(strength)),
        &env(&bvh, &scene, &assembly, &Admissible::All),
    )
    .unwrap();
    let [pass] = result.passes.as_slice() else {
        panic!(
            "sub-tolerance corner split into {} pieces",
            result.passes.len()
        );
    };
    let corner_index = pass
        .guide_parameters
        .as_ref()
        .unwrap()
        .iter()
        .position(|&s| s == 3.0)
        .unwrap();
    let actual = pass.samples[corner_index].axis;
    let error = axis_error_mm(actual, incoming, assembly.reach()).max(axis_error_mm(
        actual,
        outgoing,
        assembly.reach(),
    ));
    let used = result.tolerance.used(ToleranceStage::Orientation);
    assert!(
        error <= used + 1.0e-12 && used <= share,
        "corner deviation {error} mm and recorded use {used} mm"
    );
}

#[test]
fn corner_split_retains_the_original_lifted_guide_arclength() {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let pattern = right_angle_guide();
    let result = resolve(
        &op(&chart, &pattern, &FeedLean(0.1)),
        &env(&bvh, &scene, &assembly, &Admissible::All),
    )
    .unwrap();
    let [incoming, outgoing] = result.passes.as_slice() else {
        panic!("expected two corner pieces, got {}", result.passes.len());
    };
    assert_eq!(incoming.info.id, outgoing.info.id);
    for (piece, [first, last]) in [(incoming, [0.0, 3.0]), (outgoing, [3.0, 5.0])] {
        let parameters = piece.guide_parameters.as_ref().unwrap();
        assert_eq!(parameters.len(), piece.samples.len());
        assert_eq!(parameters.first().copied(), Some(first));
        assert_eq!(parameters.last().copied(), Some(last));
        assert!(parameters.windows(2).all(|pair| pair[0] < pair[1]));
    }
}

#[test]
fn an_off_grid_orientation_key_is_a_retained_guide_sample() {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let pattern = linear_guide();
    let key = 2.137;
    let keyed_axis = Unit3::new(Vec3::new(0.08, 0.03, 1.0)).unwrap();
    let policy =
        Interpolated::new(vec![(0.0, Unit3::Z), (key, keyed_axis), (8.0, Unit3::Z)]).unwrap();
    let result = resolve(
        &op(&chart, &pattern, &policy),
        &env(&bvh, &scene, &assembly, &Admissible::All),
    )
    .unwrap();
    let sample = result
        .passes
        .iter()
        .flat_map(|piece| {
            piece
                .guide_parameters
                .as_ref()
                .unwrap()
                .iter()
                .zip(&piece.samples)
        })
        .find(|(s, _)| (*s - key).abs() <= 1e-12)
        .expect("the key must be retained even when it falls between regular probes")
        .1;
    assert_eq!(sample.axis, keyed_axis);
}

#[test]
fn contact_policy_with_no_fixed_point_reports_its_sample() {
    struct Oscillating;
    impl AxisPolicy for Oscillating {
        fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
            let x = if at.tip.is_some_and(|tip| tip.x > at.guide.x) {
                -0.1
            } else {
                0.1
            };
            AxisRequest::new(
                Unit3::new(Vec3::new(x, 0.0, 1.0)).unwrap(),
                AxisFreedom::Flexible,
            )
        }

        fn needs_contact_normal(&self) -> bool {
            true
        }
    }

    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let pattern = linear_guide();
    let error = resolve(
        &op(&chart, &pattern, &Oscillating),
        &env(&bvh, &scene, &assembly, &Admissible::All),
    )
    .unwrap_err();
    assert_eq!(error.stage, Stage::AxisPolicy);
    assert_eq!(error.kind, PlanErrorKind::ToleranceNotAchievable);
    assert_eq!(error.location, Some(Point3::new(-4.0, 0.0, -1.0)));
}

#[test]
fn ball_lead_lean_splits_a_concave_crease_between_certified_shoulders() {
    let half_angle = 15.0_f64.to_radians();
    let z = 4.0 * half_angle.tan();
    let part = mesh(
        vec![
            Point3::new(-4.0, -3.0, z),
            Point3::new(0.0, -3.0, 0.0),
            Point3::new(4.0, -3.0, z),
            Point3::new(-4.0, 3.0, z),
            Point3::new(0.0, 3.0, 0.0),
            Point3::new(4.0, 3.0, z),
        ],
        vec![[0, 1, 4], [0, 4, 3], [1, 2, 5], [1, 5, 4]],
    );
    let (assembly, chart) = (ball(), chart());
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let pattern = guide(&[Point3::new(-2.0, 0.0, -0.5), Point3::new(2.0, 0.0, -0.5)]);
    let mut job = op(
        &chart,
        &pattern,
        &LeadLean {
            lead: 0.12,
            lean: 0.0,
        },
    );
    job.projection = Projection::Fixed(Unit3::Z);
    let env = env(&bvh, &scene, &assembly, &Admissible::All);
    let run = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                let (resolved, stats) =
                    resolve_with_stats(&job, &env, &PlanOptions::default()).unwrap();
                (resolved, stats.work)
            })
    };
    let (resolved, work) = run(1);
    assert_eq!((resolved.clone(), work), run(4));
    assert_eq!(work.policy_splits, 1);
    let [left, right] = resolved.passes.as_slice() else {
        panic!(
            "expected the two certified crease shoulders, got {:?}",
            resolved
                .passes
                .iter()
                .map(|pass| (pass.split_before, pass.split_after))
                .collect::<Vec<_>>()
        );
    };
    assert_eq!(left.split_after, Some(SplitReason::PolicyDiscontinuity));
    assert_eq!(right.split_before, Some(SplitReason::PolicyDiscontinuity));
    let left_s = left.guide_parameters.as_ref().unwrap();
    let right_s = right.guide_parameters.as_ref().unwrap();
    assert_eq!(left_s[0], 0.0);
    assert_eq!(right_s.last().copied(), Some(4.0));
    // The ball center shifts by radius * axis.x. Around the join,
    // either flank's requested axis casts the ball onto the other flank.
    let gap = right_s[0] - left_s.last().unwrap();
    assert!(gap > 0.1 && gap < 0.35, "{gap}");
    for (piece, tilt) in [(left, 0.12 + half_angle), (right, 0.12 - half_angle)] {
        let expected = Unit3::new(Vec3::new(tilt.sin(), 0.0, tilt.cos())).unwrap();
        for sample in &piece.samples {
            assert!(
                axis_error_mm(sample.axis, expected, assembly.reach())
                    <= BUDGET.share(ToleranceStage::Orientation)
            );
        }
    }
}

#[test]
fn ruled_pass_follows_original_arclength_or_fails_at_the_machine_projection() {
    use chipwise_camcore::axis::{Ruled, RulingSource};

    struct Rulings;
    impl RulingSource for Rulings {
        fn ruling(&self, s: f64) -> Unit3 {
            let (sin, cos) = (s * 0.005).sin_cos();
            Unit3::new(Vec3::new(sin, 0.0, cos)).unwrap()
        }
    }

    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let pattern = linear_guide();
    let job = op(&chart, &pattern, &Ruled { source: &Rulings });
    let result = resolve(&job, &env(&bvh, &scene, &assembly, &Admissible::All)).unwrap();
    assert!(!result.passes.is_empty());
    for pass in result.passes {
        for (sample, s) in pass.samples.iter().zip(pass.guide_parameters.unwrap()) {
            assert!(sample.axis.angle_to(&Rulings.ruling(s)) <= 1e-12);
        }
    }
    let error = resolve(
        &job,
        &env(&bvh, &scene, &assembly, &Admissible::Single(Unit3::Z)),
    )
    .unwrap_err();
    assert!(matches!(
        error.kind,
        PlanErrorKind::UnreachableOrientation { .. }
    ));
    assert!(error.location.is_some());
}

#[test]
fn machine_projection_cannot_hide_an_exact_operation_tilt_violation() {
    use chipwise_camcore::axis::AxisStack;

    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let pattern = linear_guide();
    let fixed = Fixed(Unit3::Z);
    let operation_axis = lean_axis(Vec3::X, 0.1);
    let policy = AxisStack::new(&fixed)
        .max_tilt_from(operation_axis, 0.0)
        .unwrap();
    let machine = Admissible::Single(Unit3::Z);
    assert_eq!(machine.project(operation_axis).axis, fixed.0);
    assert!(
        axis_error_mm(fixed.0, operation_axis, assembly.reach())
            > BUDGET.share(ToleranceStage::Orientation)
    );
    let error = resolve(
        &op(&chart, &pattern, &policy),
        &env(&bvh, &scene, &assembly, &machine),
    )
    .unwrap_err();
    assert_eq!(error.stage, Stage::Admissibility);
    assert!(matches!(
        error.kind,
        PlanErrorKind::UnreachableOrientation { .. }
    ));
    assert_eq!(error.location, Some(Point3::new(-4.0, 0.0, -1.0)));
}

#[test]
fn policy_context_matches_resolved_pass_parameters_and_predecessors_across_workers() {
    use chipwise_camcore::{axis::AxisEnv, pattern::DirectionHint};
    use rayon::ThreadPoolBuilder;

    type Observation = (PassInfo, u64, Option<Unit3>);
    struct RecordingPolicy<'a> {
        expected: AxisEnv<'a>,
        checked: Mutex<Vec<Observation>>,
        probes: Mutex<usize>,
    }

    impl AxisPolicy for RecordingPolicy<'_> {
        fn axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> AxisRequest {
            let services = ctx.env.expect("pipeline must supply the planning view");
            assert!(std::ptr::eq(services.part_bvh, self.expected.part_bvh));
            assert!(std::ptr::eq(services.scene, self.expected.scene));
            assert!(std::ptr::addr_eq(
                services.admissible,
                self.expected.admissible
            ));
            if at.tip.is_some() {
                self.checked.lock().unwrap().push((
                    at.pass,
                    at.guide_parameter.to_bits(),
                    at.previous_axis,
                ));
            } else {
                assert_eq!(at.previous_axis, None, "unordered guide evaluation");
                *self.probes.lock().unwrap() += 1;
            }
            FeedLean(0.1).axis(at, ctx)
        }

        fn guide_keys(&self) -> &[(f64, Unit3)] {
            &[(0.777, Unit3::Z), (4.017, Unit3::Z)]
        }
    }

    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let admissible = Admissible::All;
    let env = env(&bvh, &scene, &assembly, &admissible);
    let pattern = Passes(
        [
            (37, -1.0, DirectionHint::Forward),
            (8, -0.9, DirectionHint::Reverse),
        ]
        .into_iter()
        .map(|(id, depth, direction)| Pass::Guide {
            projection: None,
            info: PassInfo {
                direction,
                ..PassInfo::cut(id, depth)
            },
            path: Polyline3::new(vec![
                Point3::new(-3.171, -1.07, depth),
                Point3::new(0.21, -1.07, depth),
                Point3::new(0.21, 1.24, depth),
            ])
            .unwrap(),
        })
        .collect(),
    );
    let key = |(info, s, previous): &Observation| (info.id, *s, previous.is_some());
    let run = |threads| {
        let policy = RecordingPolicy {
            expected: AxisEnv {
                part_bvh: &bvh,
                scene: &scene,
                admissible: &admissible,
            },
            checked: Mutex::new(Vec::new()),
            probes: Mutex::new(0),
        };
        let pool = ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let result = pool
            .install(|| resolve(&op(&chart, &pattern, &policy), &env))
            .unwrap();
        assert_eq!(result.passes.len(), 4);
        assert!(
            *policy.probes.lock().unwrap() > 12,
            "exercise adaptive probes as well as vertices"
        );

        let mut expected = Vec::new();
        for piece in &result.passes {
            let mut previous = None;
            assert!(
                piece.split_before == Some(SplitReason::AxisCorner)
                    || piece.split_after == Some(SplitReason::AxisCorner)
            );
            for (parameter, sample) in piece
                .guide_parameters
                .as_ref()
                .unwrap()
                .iter()
                .zip(&piece.samples)
            {
                expected.push((piece.info, parameter.to_bits(), previous));
                previous = Some(sample.axis);
            }
        }
        let mut observed = policy.checked.into_inner().unwrap();
        expected.sort_by_key(key);
        observed.sort_by_key(key);
        assert_eq!(observed, expected);
        (result, observed)
    };
    assert_eq!(run(1), run(4));
}

struct ContactRecheckBias(Unit3);

impl AxisPolicy for ContactRecheckBias {
    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        let requested = if at.previous_axis.is_some() {
            self.0
        } else {
            at.contact_normal.unwrap_or(at.chart_normal)
        };
        AxisRequest::new(requested, AxisFreedom::Exact)
    }

    fn needs_contact_normal(&self) -> bool {
        true
    }
}

fn contact_recheck_bias_case(admissible: &dyn AdmissibleAxes) -> (ResolvedOperation, f64) {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let pattern = linear_guide();
    // The prepared field is flat. Only the ordered recheck sees a
    // predecessor and asks for this bias. Its displacement fits inside
    // the contact iteration convergence threshold (one eighth of the share).
    let share = BUDGET.share(ToleranceStage::Orientation);
    let angle = 2.0 * (share / (32.0 * assembly.reach())).asin();
    let bias = Unit3::new(Vec3::new(angle.sin(), 0.0, angle.cos())).unwrap();
    let displacement_mm = axis_error_mm(Unit3::Z, bias, assembly.reach());
    let policy = ContactRecheckBias(bias);
    let job = op(&chart, &pattern, &policy);
    let result = resolve(&job, &env(&bvh, &scene, &assembly, admissible)).unwrap();
    assert_eq!(result.passes.len(), 1);
    assert!(result.passes[0].samples.len() > 1);
    (result, displacement_mm)
}

#[test]
fn axis_decision_reports_the_emitted_axis_after_contact_policy_recheck() {
    let (result, _) = contact_recheck_bias_case(&Admissible::All);
    let pass = &result.passes[0];
    assert!(
        pass.axis_decisions
            .iter()
            .zip(&pass.samples)
            .any(|(decision, sample)| decision.requested != sample.axis),
        "the recheck must propose an axis distinct from the retained axis"
    );
    for (decision, sample) in pass.axis_decisions.iter().zip(&pass.samples) {
        assert_eq!(decision.final_axis, sample.axis);
        assert_eq!(
            decision.error_rad,
            decision.requested.angle_to(&sample.axis)
        );
    }
}

#[test]
fn orientation_use_includes_contact_recheck_residual_and_exact_projection() {
    // With All the bias remains as residual from the located axis. With a
    // fixed machine the bias appears only as exact projection displacement.
    // Both cases have zero orientation bound on the flat prepared field.
    for admissible in [Admissible::All, Admissible::Single(Unit3::Z)] {
        let (result, expected_mm) = contact_recheck_bias_case(&admissible);
        let recorded = result.tolerance.used(ToleranceStage::Orientation);
        assert!(expected_mm > 1e-5);
        assert!(
            (recorded - expected_mm).abs() < 1e-12,
            "{admissible:?} recorded {recorded} mm, expected {expected_mm} mm"
        );
    }
}
