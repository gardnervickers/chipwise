use super::*;
use chipwise_camcore::{
    axis::{AxisCtx, AxisFreedom, AxisPolicy, AxisRequest, PassPoint},
    link::ClearanceChoice,
};
use chipwise_contact::{LinearMove, PoseCurve};
use chipwise_geom::Polyline3;
use chipwise_toolpath::Clearance;

const RADIUS: f64 = 10.0;
const DEPTH: f64 = -0.08;
const HALF_ADVANCE: f64 = 0.6;
const HALF_ARC: f64 = 0.55;
const LEAN: f64 = 0.1;

struct Lean;

impl AxisPolicy for Lean {
    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        let axis = Unit3::new(at.chart_normal.get() + LEAN * at.feed_direction.get()).unwrap();
        AxisRequest::new(axis, AxisFreedom::Flexible)
    }
}

struct HelixPlan {
    path: Toolpath,
    distances: Vec<f64>,
    cuts: Vec<LinearMove>,
}

impl HelixPlan {
    fn cut_pose(&self, fraction: f64) -> ToolPose {
        let distance = fraction * self.distances.last().unwrap();
        let i = (self.distances.partition_point(|&s| s <= distance) - 1).min(self.cuts.len() - 1);
        let t = (distance - self.distances[i]) / (self.distances[i + 1] - self.distances[i]);
        self.cuts[i].pose(t)
    }
}

fn plan_lean_helix(frame: Rigid<Part, Part>, standard: bool) -> HelixPlan {
    let apply_point = |p| frame.apply_point(PointIn::new(p)).into_inner();
    let apply_unit = |axis| frame.apply_unit(UnitIn::new(axis)).into_inner();
    let chart = CylinderChart::with_seam(
        apply_point(Point3::ZERO),
        apply_unit(Unit3::X),
        RADIUS,
        apply_unit(Unit3::Y),
    )
    .unwrap();
    let period = TAU * RADIUS;
    let start = Point2::new(-HALF_ADVANCE, period - HALF_ARC);
    let end = Point2::new(HALF_ADVANCE, HALF_ARC);
    let trace = TraceCurve::shortest_wrap(Polyline2::new(vec![start, end]).unwrap(), DEPTH);
    let part = cylinder_mesh(RADIUS, 256).transformed(&frame).unwrap();
    let assembly = ball();
    let bvh = Bvh::new(&part);
    let scene = part_scene(&part, ALLOWANCE);
    let job = OpInput {
        op: OpId("lean-helix".into()),
        tool: ToolId("ball-6".into()),
        chart: &chart,
        region: None,
        pattern: &trace,
        policy: &Lean,
        allowance: ALLOWANCE,
        depth: DEPTH,
        feeds: feeds(),
        projection: chipwise_camcore::pipeline::Projection::ToolAxis,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        clearance_margin: 4.0,
        parameters: Default::default(),
    };
    let mut env = PlanEnv {
        pose_obstacles: None,
        part: &part,
        part_bvh: &bvh,
        scene: &scene,
        assembly: &assembly,
        admissible: &Admissible::All,
        tolerance: BUDGET,
        stock: None,
        cancellation: CancellationToken::default(),
        progress: None,
    };
    let thread_pool = pool(1);
    let resolved = thread_pool
        .install(|| pipeline::resolve(&job, &env))
        .unwrap();
    let stock = cylinder_stock(RADIUS, frame);
    let production = StandardLinker::new(
        LinkOptions {
            clearance: chipwise_camcore::link::ClearanceOptions {
                surface: ClearanceChoice::Explicit(Clearance::Cylinder {
                    point: apply_point(Point3::ZERO),
                    axis: apply_unit(Unit3::X),
                    radius: RADIUS + job.clearance_margin,
                }),
                ..Default::default()
            },
            ..Default::default()
        },
        Some(&stock),
    );
    let linker: &dyn Linker = if standard {
        &production
    } else {
        &DirectRetractLinker
    };
    let path = thread_pool
        .install(|| pipeline::plan(&job, &mut env, linker))
        .unwrap()
        .path;
    assert_eq!(path.tolerance, resolved.tolerance);
    assert_eq!(resolved.passes.len(), 1, "the seam split the guide");
    let pass = &resolved.passes[0];
    assert_eq!(pass.split_before, None);
    assert_eq!(pass.split_after, None);
    let parameters = pass.guide_parameters.as_ref().unwrap();
    assert_eq!(parameters.len(), pass.samples.len());

    // The lift subdivides this single straight chart edge uniformly. Its
    // equal-length chords therefore have a linear map from arc length to
    // the chart's angular coordinate, including the branch crossing.
    let unwrapped = Polyline2::new(vec![start, Point2::new(end.x, period + end.y)]).unwrap();
    let lifted = chart
        .lift_polyline(
            &unwrapped,
            DEPTH,
            BUDGET.share(ToleranceStage::Tessellation),
        )
        .unwrap();
    assert!(lifted.vertices.len() > 2, "exercise tessellation vertices");
    let guide = Polyline3::new(lifted.vertices.iter().map(|(_, v)| v.point).collect()).unwrap();
    assert_eq!(parameters[0], 0.0);
    assert!((parameters.last().unwrap() - guide.length()).abs() < 1.0e-10);
    let local = frame.inverse();
    assert!(
        local
            .apply_point(PointIn::new(pass.samples[0].tip))
            .into_inner()
            .z
            < 0.0
    );
    assert!(
        local
            .apply_point(PointIn::new(pass.samples.last().unwrap().tip))
            .into_inner()
            .z
            > 0.0
    );

    let orientation = path.tolerance.used(ToleranceStage::Orientation);
    assert!(orientation > 0.0 && orientation <= BUDGET.share(ToleranceStage::Orientation));
    let cuts: Vec<_> = gates::segments(&path)
        .into_iter()
        .filter(|segment| segment.kind == MoveKind::Cut)
        .map(|cut| LinearMove::new(cut.from, cut.to, &assembly).unwrap())
        .collect();
    assert_eq!(cuts.len() + 1, parameters.len());
    let mut observed: f64 = 0.0;
    for (motion, distance) in cuts.iter().zip(parameters.windows(2)) {
        for i in 0..=32 {
            let t = f64::from(i) / 32.0;
            let s = (distance[1] - distance[0]).mul_add(t, distance[0]);
            let angle = (2.0 * s / guide.length() - 1.0) * HALF_ARC / RADIUS;
            let (sin, cos) = angle.sin_cos();
            let radial = Vec3::new(0.0, cos, sin);
            let level_arc = HALF_ARC * (RADIUS + DEPTH) / RADIUS;
            let tangent = Vec3::new(HALF_ADVANCE, -sin * level_arc, cos * level_arc).normalize();
            let analytic = apply_unit(Unit3::new(radial + LEAN * tangent).unwrap());
            let error = motion.pose(t).axis.angle_to(&analytic);
            observed = observed.max(2.0 * assembly.reach() * (error / 2.0).sin());
        }
    }
    assert!(
        observed <= orientation + 1.0e-10,
        "analytic helix lean axis differs by {observed:.9} mm at reach, budget records {orientation:.9} mm"
    );
    HelixPlan {
        path,
        distances: parameters.clone(),
        cuts,
    }
}

#[test]
fn lean_policy_tracks_the_analytic_helix_across_the_seam() {
    for standard in [false, true] {
        plan_lean_helix(Rigid::<Part, Part>::identity(), standard);
    }
}

#[test]
fn lean_helix_commutes_with_a_rigid_tilt_and_shift() {
    let tilt = Vec3::new(0.51, -0.61, 0.19).normalize();
    let frame = part_frame(
        DQuat::from_axis_angle(tilt, FRAC_PI_6),
        Vec3::new(3.25, -2.375, 4.875),
    );
    for standard in [false, true] {
        check_helix_transform(frame, standard);
    }
}

fn check_helix_transform(frame: Rigid<Part, Part>, standard: bool) {
    let baseline = plan_lean_helix(Rigid::<Part, Part>::identity(), standard);
    let rotated = plan_lean_helix(frame, standard);
    let budget = |stage| baseline.path.tolerance.used(stage) + rotated.path.tolerance.used(stage);
    let reach = ball().reach();
    let compare = |original: ToolPose, actual: ToolPose| {
        let tip = frame.apply_point(PointIn::new(original.tip)).into_inner();
        let axis = frame.apply_unit(UnitIn::new(original.axis)).into_inner();
        assert!(
            tip.distance(actual.tip) <= budget(ToleranceStage::Contact) + 1e-9,
            "expected tip {tip} after rigid transform, got {}",
            actual.tip,
        );
        let error = 2.0 * reach * (axis.angle_to(&actual.axis) / 2.0).sin();
        assert!(
            error <= budget(ToleranceStage::Orientation) + 1e-9,
            "axis changed by {error} mm at reach after rigid transform",
        );
    };
    // Compare the curves at the same physical guide positions. Adaptive
    // contact can place its sample knots differently on rigidly moved meshes.
    for i in 0..=1024 {
        let fraction = f64::from(i) / 1024.0;
        compare(baseline.cut_pose(fraction), rotated.cut_pose(fraction));
    }
    // A withdrawal feeds while it is beside stock and rapids the rest.
    // Where it changes speed is read from a sampled height of the stock,
    // which does not turn with the part, so compare each connection whole.
    let links = |path| {
        let mut links: Vec<gates::Segment> = Vec::new();
        for segment in gates::segments(path) {
            if segment.kind == MoveKind::Cut {
                continue;
            }
            match links.last_mut() {
                Some(last) if last.to.tip == segment.from.tip && last.to.axis == segment.from.axis => {
                    last.to = segment.to;
                }
                _ => links.push(segment),
            }
        }
        links
    };
    let (a, b) = (links(&baseline.path), links(&rotated.path));
    assert_eq!(a.len(), 2);
    assert_eq!(b.len(), 2);
    for (original, actual) in a.into_iter().zip(b) {
        assert_eq!(original.kind, actual.kind);
        compare(original.from, actual.from);
        compare(original.to, actual.to);
    }
}
