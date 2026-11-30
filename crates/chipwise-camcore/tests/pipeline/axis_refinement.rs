use super::*;
use chipwise_camcore::axis::{AxisCtx, AxisFreedom, AxisRequest, PassPoint};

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
    let job = op(&chart, &pattern, &ChartNormal);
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

    let path = plan(&job, &mut env, &DirectRetractLinker).unwrap();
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
