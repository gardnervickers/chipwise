#[path = "toy/gates.rs"]
mod gates;
#[path = "toy/lean_helix.rs"]
mod lean_helix;

use std::f64::consts::{FRAC_PI_2, FRAC_PI_6, TAU};

use chipwise_camcore::{
    axis::{Admissible, ChartNormal, Fixed},
    chart::{Chart, ChartGeometry, CylinderChart, PlaneChart},
    link::{EntryStyle, LinkOptions, StandardLinker},
    pattern::{LineDirection, ParallelLines, TraceCurve},
    pipeline::{
        self, CancellationToken, CollisionResponse, DirectRetractLinker, Linker, MoveFeeds,
        OpInput, PlanEnv,
    },
};
use chipwise_contact::{ClearanceScene, ObstacleKind, ToolPose, clearance};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{
    Bvh, Chart as ChartFrame, Curve3, FaceId, FaceInfo, MeshBuildOptions, Part, Point2, Point3,
    PointIn, Polyline2, Region2, Rigid, SurfaceHint, TriMesh, Unit3, UnitIn, Vec3, VecIn,
    glam::DQuat,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use chipwise_stockview::{AnalyticStock, StockBlank};
use chipwise_toolpath::{Feed, Move, MoveKind, OpId, Span, ToolId, Toolpath};
use rayon::{ThreadPool, ThreadPoolBuilder};

const BUDGET: ToleranceBudget = ToleranceBudget::finishing();
const TOOL_RADIUS: f64 = 3.0;
const ALLOWANCE: f64 = 0.04;
const STEPOVER: f64 = 0.5;
const GRID_SPACING: f64 = 0.05;
const RAMP_SLOPE: f64 = 0.2;
const BOSS_RADIUS: f64 = 8.0;
const CUT_FEED: f64 = 240.0;
const COUPON_RAMP_ANGLES: [f64; 2] = [35.0_f64.to_radians(), 80.0_f64.to_radians()];

#[derive(Clone, Copy)]
enum Coupon {
    Flat,
    Ramp,
    Boss,
}

impl Coupon {
    fn mesh(self) -> TriMesh {
        match self {
            Self::Flat => box_mesh(Point3::new(-4.0, -3.0, -1.0), Point3::new(4.0, 3.0, 0.0)),
            Self::Ramp => {
                let blank = box_mesh(Point3::new(-4.0, -3.0, -2.0), Point3::new(4.0, 3.0, 0.0));
                mesh(
                    blank
                        .vertices()
                        .iter()
                        .map(|&v| v + Unit3::Z.get() * (RAMP_SLOPE * v.x))
                        .collect(),
                    blank.triangles().to_vec(),
                )
            }
            Self::Boss => boss_mesh(),
        }
    }

    fn allowance(self) -> f64 {
        match self {
            Self::Flat | Self::Ramp => ALLOWANCE,
            Self::Boss => 0.0,
        }
    }

    fn tip_height(self, x: f64) -> f64 {
        match self {
            Self::Flat => self.allowance(),
            Self::Ramp => {
                RAMP_SLOPE * x + (TOOL_RADIUS + self.allowance()) * 1.0_f64.hypot(RAMP_SLOPE)
                    - TOOL_RADIUS
            }
            Self::Boss => ((BOSS_RADIUS + TOOL_RADIUS).powi(2) - x * x).sqrt() - TOOL_RADIUS,
        }
    }

    fn surface_height(self, x: f64) -> f64 {
        match self {
            Self::Flat => 0.0,
            Self::Ramp => RAMP_SLOPE * x,
            Self::Boss => (BOSS_RADIUS.powi(2) - x * x).sqrt(),
        }
    }

    fn region(self) -> Region2 {
        Region2::rectangle(Point2::new(-1.25, -1.0), Point2::new(1.25, 1.0)).unwrap()
    }

    fn pattern(self) -> ParallelLines {
        ParallelLines {
            // The cylindrical boss's generator runs along local Y.
            angle: if matches!(self, Self::Boss) {
                FRAC_PI_2
            } else {
                0.0
            },
            stepover: STEPOVER,
            direction: LineDirection::OneWay,
            extend: 0.2,
        }
    }
}

struct Fixture {
    part: TriMesh,
    stock: TriMesh,
}

fn part_frame(rotation: DQuat, offset: Vec3) -> Rigid<Part, Part> {
    Rigid::from_rotation_translation(rotation, offset).unwrap()
}

fn coupon_fixture(coupon: Coupon, frame: Rigid<Part, Part>) -> Fixture {
    let part = coupon.mesh();
    let stock = box_mesh(
        part.bounds().min - Vec3::splat(0.2),
        part.bounds().max + Vec3::splat(0.2),
    );
    Fixture {
        part: part.transformed(&frame).unwrap(),
        stock: stock.transformed(&frame).unwrap(),
    }
}

fn plane_frame(frame: Rigid<Part, Part>) -> PlaneChart {
    PlaneChart::new(
        Rigid::<ChartFrame, Part>::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO)
            .unwrap()
            .then(frame),
    )
}

fn plan_coupon(
    coupon: Coupon,
    frame: Rigid<Part, Part>,
    fixture: &Fixture,
    assembly: &Assembly,
    pool: &ThreadPool,
    linker: &dyn Linker,
) -> Toolpath {
    let chart = plane_frame(frame);
    let axis = frame.apply_unit(UnitIn::new(Unit3::Z)).into_inner();
    let fixed = Fixed(axis);
    let pattern = coupon.pattern();
    let region = coupon.region();
    let job = OpInput {
        op: OpId("toy-parallel-lines".into()),
        tool: ToolId("ball-6".into()),
        chart: &chart,
        region: Some(&region),
        pattern: &pattern,
        policy: &fixed,
        allowance: coupon.allowance(),
        depth: -1.0,
        feeds: feeds(),
        projection: chipwise_camcore::pipeline::Projection::ToolAxis,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        clearance_margin: 4.0,
        parameters: Default::default(),
    };
    let part_bvh = Bvh::new(&fixture.part);
    let mut scene = part_scene(&fixture.part, job.allowance);
    scene
        .add_mesh("raw box stock", ObstacleKind::Stock, &fixture.stock, 0.0)
        .unwrap();
    let admissible = Admissible::Single(axis);
    let stock =
        AnalyticStock::new(StockBlank::Box(fixture.stock.bounds()), BUDGET.total()).unwrap();
    let mut env = PlanEnv {
        pose_obstacles: None,
        part: &fixture.part,
        part_bvh: &part_bvh,
        scene: &scene,
        assembly,
        admissible: &admissible,
        tolerance: BUDGET,
        stock: Some(&stock),
        cancellation: CancellationToken::default(),
        progress: None,
    };
    pool.install(|| pipeline::plan(&job, &mut env, linker))
        .unwrap()
        .path
}

fn assert_standard_gates(
    path: &Toolpath,
    part: &TriMesh,
    stock: Option<&TriMesh>,
    assembly: &Assembly,
    allowance: f64,
) {
    path.validate(&gates::validate_options(assembly, BUDGET))
        .unwrap();
    let mut scene = part_scene(part, allowance);
    if let Some(stock) = stock {
        scene
            .add_mesh("raw box stock", ObstacleKind::Stock, stock, 0.0)
            .unwrap();
    }
    gates::gouge_limit(path, &scene, assembly, BUDGET).unwrap();
    gates::collision_clear(path, &scene, assembly, BUDGET).unwrap();
    if let Some(stock) = stock {
        let mut stock_scene = ClearanceScene::new();
        // For rapids, the cutting edge must also stay out of the raw stock.
        stock_scene
            .add_mesh("raw box stock", ObstacleKind::Fixture, stock, 0.0)
            .unwrap();
        gates::rapid_clear(path, &stock_scene, assembly, BUDGET).unwrap();
    }
}

fn assert_leftover(coupon: Coupon, frame: Rigid<Part, Part>, path: &Toolpath) {
    let local = frame.inverse();
    let transform = |p| local.apply_point(PointIn::new(p)).into_inner();
    let cuts: Vec<_> = gates::segments(path)
        .into_iter()
        .filter(|s| s.kind == MoveKind::Cut)
        .map(|s| (transform(s.from.tip), transform(s.to.tip)))
        .collect();
    assert!(!cuts.is_empty());
    for &(a, b) in &cuts {
        for p in [a, b] {
            let expected = coupon.tip_height(p.x);
            assert!(
                (p.z - expected).abs() <= BUDGET.share(ToleranceStage::Contact),
                "sample tip {p} differs from analytic height {expected}"
            );
        }
    }
    let bounds = coupon.region().bounds();
    let nx = (bounds.extent().x / GRID_SPACING).round() as usize;
    let ny = (bounds.extent().y / GRID_SPACING).round() as usize;
    let mut worst = 0.0_f64;
    for i in 0..=nx {
        for j in 0..=ny {
            let xy = bounds.min + Vec3::new(i as f64, j as f64, 0.0).truncate() * GRID_SPACING;
            let surface = coupon.surface_height(xy.x);
            let mut result = f64::INFINITY;
            for &(a, b) in &cuts {
                // Minimize height on the underside of the ball as its
                // center moves along the tip chord, including ramp slope.
                let horizontal = (b - a).truncate();
                let length = horizontal.length();
                let tangent = horizontal / length;
                let offset = xy - a.truncate();
                let along = offset.dot(tangent);
                let sideways = offset.perp_dot(tangent);
                let available = TOOL_RADIUS * TOOL_RADIUS - sideways * sideways;
                if available < 0.0 {
                    continue;
                }
                let slope = (b.z - a.z) / length;
                let closest =
                    (along - slope * available.sqrt() / 1.0_f64.hypot(slope)).clamp(0.0, length);
                let sag = available - (closest - along).powi(2);
                if sag >= 0.0 {
                    result = result.min(a.z + closest * slope + TOOL_RADIUS - sag.sqrt());
                }
            }
            assert!(result.is_finite(), "uncovered target at {xy}");
            let allowance_height = match coupon {
                Coupon::Ramp => coupon.allowance() * 1.0_f64.hypot(RAMP_SLOPE),
                _ => coupon.allowance(),
            };
            worst = worst.max(result - surface - allowance_height);
        }
    }
    assert!(
        worst <= BUDGET.total() + 2.0 * GRID_SPACING,
        "leftover {worst} mm"
    );
    if matches!(coupon, Coupon::Flat) {
        let cusp = TOOL_RADIUS - (TOOL_RADIUS * TOOL_RADIUS - (STEPOVER / 2.0).powi(2)).sqrt();
        assert!(
            (worst - cusp).abs() < 1.0e-8,
            "measured cusp {worst} mm, analytic {cusp} mm"
        );
    }
}

fn assert_rotated(baseline: &Toolpath, path: &Toolpath, frame: Rigid<Part, Part>, stock: &TriMesh) {
    let original = gates::segments(baseline);
    let rotated = gates::segments(path);
    assert_eq!(
        original.len(),
        rotated.len(),
        "rotation changed the sample count"
    );
    // The stock query encloses a rotated box in a part-frame AABB.
    let tool_axis = frame.apply_unit(UnitIn::new(Unit3::Z)).into_inner().get();
    let bounds = stock.bounds();
    let box_top = bounds.center().dot(tool_axis) + bounds.extent().dot(tool_axis.abs()) / 2.0;
    let stock_top = stock
        .vertices()
        .iter()
        .map(|p| p.dot(tool_axis))
        .fold(f64::NEG_INFINITY, f64::max);
    let extra_height = box_top - stock_top;
    // A straight ramp starts at stock support plus the entry margin. Its
    // axial start moves with that support, and its lateral run is set by
    // the first configured angle that fits the straight cutting row.
    let ramp_starts: Vec<_> = original
        .iter()
        .enumerate()
        .filter(|(_, segment)| segment.kind == MoveKind::Ramp)
        .map(|(i, ramp)| {
            let delta = ramp.from.tip - ramp.to.tip;
            let tangent = Unit3::new(delta.with_z(0.0)).unwrap().get();
            let last = original[i + 1..]
                .iter()
                .take_while(|segment| segment.kind == MoveKind::Cut)
                .last()
                .unwrap();
            let travel = (last.to.tip - ramp.to.tip).dot(tangent);
            let run = COUPON_RAMP_ANGLES
                .into_iter()
                .map(|angle| (delta.z + extra_height) / angle.tan())
                .find(|&run| run <= travel)
                .expect("a straight ramp fits the coupon at its new stock height");
            let shift = tangent * (run - delta.dot(tangent));
            (ramp.from.tip, shift)
        })
        .collect();
    for (i, (a, b)) in original.iter().zip(&rotated).enumerate() {
        assert_eq!((a.kind, a.reposition), (b.kind, b.reposition), "motion {i}");
        for (end, (before, after)) in [(a.from, b.from), (a.to, b.to)].into_iter().enumerate() {
            let mut tip = frame.apply_point(PointIn::new(before.tip)).into_inner();
            let ramp_shift = if !a.kind.is_cutting()
                || a.kind == MoveKind::Plunge
                || (a.kind == MoveKind::Ramp && end == 0)
            {
                ramp_starts.iter().find(|(start, _)| {
                    (before.tip - *start).with_z(0.0).length() < 1.0e-9
                        && before.tip.z >= start.z - 1.0e-9
                })
            } else {
                None
            };
            if let Some((_, shift)) = ramp_shift {
                tip += frame.apply_vec(VecIn::new(*shift)).into_inner();
            }
            // An axial lead-out and its retract meet at the stock support
            // height, which increases with the rotated enclosure.
            let at_lead_out_end = (a.kind, end) == (MoveKind::Lead, 1)
                || (a.kind, end) == (MoveKind::Retract, 0)
                    && i > 0
                    && original[i - 1].kind == MoveKind::Lead;
            if ramp_shift.is_some()
                || at_lead_out_end
                || matches!(
                    (a.kind, end),
                    (MoveKind::Rapid | MoveKind::Link, _)
                        | (MoveKind::Plunge, 0)
                        | (MoveKind::Retract, 1)
                )
            {
                tip += tool_axis * extra_height;
            }
            let axis = frame.apply_unit(UnitIn::new(before.axis)).into_inner();
            assert!(
                tip.distance(after.tip) <= BUDGET.total(),
                "motion {i} {:?} endpoint {end}, expected {tip}, got {}",
                a.kind,
                after.tip
            );
            assert!(
                axis.angle_to(&after.axis) <= 1.0e-9,
                "motion {i}, axis changed"
            );
        }
    }
}

#[test]
fn thin_plane_strategy_passes_standard_gates_in_three_orientations() {
    let standard = StandardLinker::new(
        LinkOptions {
            entry: chipwise_camcore::link::EntryOptions {
                // The stock enclosure may contain the contact tip. Its extra
                // support in the compound tilt can require a steeper straight ramp.
                styles: COUPON_RAMP_ANGLES
                    .into_iter()
                    .map(|ramp_angle| EntryStyle::RampAlongPass { ramp_angle })
                    .collect(),
                ..Default::default()
            },
            ..Default::default()
        },
        None,
    );
    check_plane_coupons(&DirectRetractLinker, &ball());
    // Material entry and release must keep the shank above the stock
    // enclosure, which can extend more than 6 mm above the tilted ramp cut.
    check_plane_coupons(&standard, &ball_with_flute_length(8.0));
}

fn check_plane_coupons(linker: &dyn Linker, assembly: &Assembly) {
    let one = pool(1);
    let batch = pool(4);
    let base = Rigid::<Part, Part>::identity();
    let tilt = Unit3::new(Vec3::new(0.537, -0.643, 0.281)).unwrap();
    let frames = [
        base,
        part_frame(
            DQuat::from_axis_angle(tilt.get(), FRAC_PI_6),
            Vec3::new(1.3, -2.1, 4.0),
        ),
        part_frame(
            DQuat::from_axis_angle(Unit3::X.get(), FRAC_PI_2),
            Vec3::new(2.6, 8.1, -0.4),
        ),
    ];
    for coupon in [Coupon::Flat, Coupon::Ramp, Coupon::Boss] {
        let mut reference = None;
        for frame in frames {
            let fixture = coupon_fixture(coupon, frame);
            let path = plan_coupon(coupon, frame, &fixture, assembly, &one, linker);
            let first = serde_json::to_vec(&path).unwrap();
            for candidate in [&batch, &batch] {
                let next = plan_coupon(coupon, frame, &fixture, assembly, candidate, linker);
                assert_eq!(
                    first,
                    serde_json::to_vec(&next).unwrap(),
                    "thread count or repetition changed the output bytes"
                );
            }
            assert_standard_gates(
                &path,
                &fixture.part,
                Some(&fixture.stock),
                assembly,
                coupon.allowance(),
            );
            assert_leftover(coupon, frame, &path);
            if let Some(baseline) = &reference {
                assert_rotated(baseline, &path, frame, &fixture.stock);
            } else {
                reference = Some(path);
            }
        }
    }
}

#[test]
fn cylinder_trace_crosses_the_seam_with_radial_admissible_axes() {
    let radius = 10.0;
    let stock = cylinder_stock(radius, Rigid::<Part, Part>::identity());
    let standard = StandardLinker::new(LinkOptions::default(), Some(&stock));
    for linker in [&DirectRetractLinker as &dyn Linker, &standard] {
        check_wrapped_trace(radius, linker);
    }
}

fn check_wrapped_trace(radius: f64, linker: &dyn Linker) {
    let depth = -0.08;
    let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, radius, Unit3::Y).unwrap();
    let period = chart.period().unwrap().y;
    let start = Point2::new(-0.6, period - 0.55);
    let end = Point2::new(0.6, 0.55);
    let trace = TraceCurve::shortest_wrap(Polyline2::new(vec![start, end]).unwrap(), depth);
    let mesh = cylinder_mesh(radius, 256);
    let assembly = ball();
    let scene = part_scene(&mesh, ALLOWANCE);
    let bvh = Bvh::new(&mesh);
    let admissible = Admissible::GreatCircle { normal: Unit3::X };
    let job = OpInput {
        op: OpId("toy-wrapped-trace".into()),
        tool: ToolId("ball-6".into()),
        chart: &chart,
        region: None,
        pattern: &trace,
        policy: &ChartNormal,
        allowance: ALLOWANCE,
        depth,
        feeds: feeds(),
        projection: chipwise_camcore::pipeline::Projection::ToolAxis,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        clearance_margin: 4.0,
        parameters: Default::default(),
    };
    let mut env = PlanEnv {
        pose_obstacles: None,
        part: &mesh,
        part_bvh: &bvh,
        scene: &scene,
        assembly: &assembly,
        admissible: &admissible,
        tolerance: BUDGET,
        stock: None,
        cancellation: CancellationToken::default(),
        progress: None,
    };
    let run = |threads, env: &mut PlanEnv<'_>| {
        pool(threads)
            .install(|| pipeline::plan(&job, env, linker))
            .unwrap()
            .path
    };
    let path = run(1, &mut env);
    assert_eq!(
        serde_json::to_vec(&path).unwrap(),
        serde_json::to_vec(&run(4, &mut env)).unwrap(),
    );
    assert_standard_gates(&path, &mesh, None, &assembly, ALLOWANCE);
    assert!(path.tolerance.used(ToleranceStage::Tessellation) > 0.0);
    assert!(path.tolerance.used(ToleranceStage::Orientation) > 0.0);
    assert!(
        path.spans
            .iter()
            .any(|span| matches!(span, Span::Simultaneous { .. }))
    );
    let cuts: Vec<_> = gates::segments(&path)
        .into_iter()
        .filter(|s| s.kind == MoveKind::Cut)
        .collect();
    let first = cuts.first().unwrap().from;
    let last = cuts.last().unwrap().to;
    assert!(first.tip.z < 0.0 && last.tip.z > 0.0);
    assert!((first.tip.x - start.x).abs() <= 1.0e-8 && (last.tip.x - end.x).abs() <= 1.0e-8);
    for pair in cuts.windows(2) {
        assert!(
            pair[0].to.tip.distance(pair[1].from.tip) < 1e-9,
            "the wrapped cut must stay continuous at the seam"
        );
    }
    let mut measured = 0.0;
    for cut in &cuts {
        for sample in [cut.from, cut.to] {
            let radial = Vec3::new(0.0, sample.tip.y, sample.tip.z);
            assert!(
                (radial.length() - (radius + ALLOWANCE)).abs()
                    <= BUDGET.share(ToleranceStage::Contact),
                "wrapped tip {}",
                sample.tip
            );
            assert!(
                sample.axis.angle_to(&Unit3::new(radial).unwrap()) * assembly.reach()
                    <= BUDGET.share(ToleranceStage::Orientation)
            );
            assert!(admissible.contains(sample.axis, 1e-9));
        }
        assert!(cut.to.tip.x > cut.from.tip.x);
        measured += cut.from.tip.distance(cut.to.tip);
    }
    for span in &path.spans {
        if let Span::Simultaneous { samples, .. } = span {
            assert!(samples.iter().all(|p| p.feed == Feed::PerMinute(CUT_FEED)));
        }
    }
    let unwrapped = chart.unwrap_near(end, start);
    let expected = chart
        .metric(start, ALLOWANCE)
        .unwrap()
        .length(unwrapped - start);
    assert!(
        (measured - expected).abs() <= BUDGET.total(),
        "wrapped length {measured}, metric {expected}"
    );
}

#[test]
fn gates_reject_allowance_rapid_and_axis_mutations() {
    let coupon = Coupon::Flat;
    let frame = Rigid::<Part, Part>::identity();
    let fixture = coupon_fixture(coupon, frame);
    let assembly = ball();
    let original = plan_coupon(
        coupon,
        frame,
        &fixture,
        &assembly,
        &pool(1),
        &DirectRetractLinker,
    );
    let first_cut = gates::segments(&original)
        .into_iter()
        .find(|s| s.kind == MoveKind::Cut)
        .unwrap();

    let mut negated = original.clone();
    let Span::ConstantAxis { moves, .. } = &mut negated.spans[first_cut.span] else {
        panic!("expected a constant-axis cut")
    };
    let Curve3::Line { to, .. } = &mut moves[first_cut.item].curve else {
        panic!("expected a line")
    };
    *to -= Unit3::Z.get() * (2.0 * ALLOWANCE);
    let scene = part_scene(&fixture.part, ALLOWANCE);
    let gouge = gates::gouge_limit(&negated, &scene, &assembly, BUDGET).unwrap_err();
    assert_eq!((gouge.span, gouge.item), (first_cut.span, first_cut.item));
    assert!(gouge.tip.z < ALLOWANCE - BUDGET.total());

    let rapid = gates::segments(&original)
        .into_iter()
        .find(|s| s.kind == MoveKind::Rapid)
        .unwrap();
    let jaw_center = Point3::new(6.0, rapid.from.tip.y, rapid.from.tip.z + 1.0);
    let jaw = box_mesh(
        jaw_center - Vec3::splat(0.45),
        jaw_center + Vec3::splat(0.45),
    );
    let mut scene = part_scene(&fixture.part, ALLOWANCE);
    scene
        .add_mesh("vise jaw", ObstacleKind::Fixture, &jaw, 0.0)
        .unwrap();
    gates::collision_clear(&original, &scene, &assembly, BUDGET).unwrap();
    let detour = Point3::new(10.0, rapid.from.tip.y, rapid.from.tip.z);
    assert!(
        clearance(
            &scene,
            &assembly,
            ToolPose {
                tip: detour,
                axis: rapid.from.axis
            },
            BUDGET.share(ToleranceStage::Contact)
        )
        .unwrap()
        .ok
    );
    let through_jaw = rapid_detour(&original, rapid, detour);
    through_jaw
        .validate(&gates::validate_options(&assembly, BUDGET))
        .unwrap();
    let collision = gates::collision_clear(&through_jaw, &scene, &assembly, BUDGET).unwrap_err();
    assert_eq!((collision.span, collision.item), (rapid.span, rapid.item));
    assert!((collision.tip.x - jaw_center.x).abs() <= TOOL_RADIUS + 0.5);

    let through_stock = rapid_detour(&original, rapid, Point3::new(0.0, -0.5, 0.1));
    let mut stock_scene = ClearanceScene::new();
    stock_scene
        .add_mesh("raw box stock", ObstacleKind::Fixture, &fixture.stock, 0.0)
        .unwrap();
    let stock_hit =
        gates::rapid_clear(&through_stock, &stock_scene, &assembly, BUDGET).unwrap_err();
    assert_eq!((stock_hit.span, stock_hit.item), (rapid.span, rapid.item));
    assert!(stock_hit.tip.z <= fixture.stock.bounds().max.z);

    let mut flipped = original;
    for span in &mut flipped.spans {
        let Span::ConstantAxis { axis, .. } = span else {
            panic!("the flat coupon uses a constant axis for every span");
        };
        *axis = -*axis;
    }
    flipped
        .validate(&gates::validate_options(&assembly, BUDGET))
        .unwrap();
    let part_only = part_scene(&fixture.part, ALLOWANCE);
    gates::collision_clear(&flipped, &part_only, &assembly, BUDGET).unwrap();
    let gouge = gates::gouge_limit(&flipped, &part_only, &assembly, BUDGET).unwrap_err();
    let motion = gates::segments(&flipped)
        .into_iter()
        .find(|s| (s.span, s.item) == (gouge.span, gouge.item))
        .unwrap();
    assert_eq!(motion.kind, MoveKind::Plunge);
    assert!(gouge.tip.z > ALLOWANCE);
}

fn rapid_detour(path: &Toolpath, rapid: gates::Segment, tip: Point3) -> Toolpath {
    let mut path = path.clone();
    let Span::ConstantAxis { moves, .. } = &mut path.spans[rapid.span] else {
        panic!("expected a constant-axis rapid")
    };
    let seed = moves[rapid.item].clone();
    moves.splice(
        rapid.item..=rapid.item,
        [
            Move {
                curve: Curve3::Line {
                    from: rapid.from.tip,
                    to: tip,
                },
                ..seed.clone()
            },
            Move {
                curve: Curve3::Line {
                    from: tip,
                    to: rapid.to.tip,
                },
                ..seed
            },
        ],
    );
    path
}

fn ball() -> Assembly {
    ball_with_flute_length(6.0)
}

fn ball_with_flute_length(flute_length: f64) -> Assembly {
    Assembly::new(
        Cutter::new(
            CutterShape::Ball {
                diameter: 2.0 * TOOL_RADIUS,
            },
            flute_length,
        )
        .unwrap(),
        AssemblyGeometry {
            stickout: 16.0,
            shank_diameter: 2.0 * TOOL_RADIUS,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

fn feeds() -> MoveFeeds {
    MoveFeeds {
        cut: CUT_FEED,
        lead: 100.0,
        plunge: 80.0,
        ramp: 100.0,
        link: 120.0,
        retract: 200.0,
        rapid: None,
    }
}

fn pool(threads: usize) -> ThreadPool {
    ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap()
}

fn part_scene(part: &TriMesh, allowance: f64) -> ClearanceScene<'_> {
    let mut scene = ClearanceScene::new();
    scene.add_part("coupon", part, 0.0, allowance).unwrap();
    scene
}

fn mesh(vertices: Vec<Point3>, triangles: Vec<[u32; 3]>) -> TriMesh {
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
    mesh(
        vertices,
        vec![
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
        ],
    )
}

fn boss_mesh() -> TriMesh {
    let mut ring = Vec::new();
    let angle = 0.45;
    for i in 0..=64 {
        let t = -angle + 2.0 * angle * i as f64 / 64.0;
        ring.push(Point2::new(BOSS_RADIUS * t.sin(), BOSS_RADIUS * t.cos()));
    }
    let edge = ring[0];
    ring.extend([
        Point2::new(-edge.x, edge.y - 1.0),
        Point2::new(edge.x, edge.y - 1.0),
    ]);
    // The profile is clockwise in X/Z; Y is its positive face normal.
    prism(&ring, |p, v| Point3::new(p.x, v, p.y))
}

fn cylinder_stock(radius: f64, frame: Rigid<Part, Part>) -> AnalyticStock {
    let point = |x| {
        frame
            .apply_point(PointIn::new(Point3::new(x, 0.0, 0.0)))
            .into_inner()
    };
    AnalyticStock::new(
        StockBlank::Cylinder {
            start: point(-3.0),
            end: point(3.0),
            radius,
        },
        BUDGET.share(ToleranceStage::Tessellation),
    )
    .unwrap()
}

fn cylinder_mesh(radius: f64, count: usize) -> TriMesh {
    let ring: Vec<_> = (0..count)
        .map(|i| {
            let t = TAU * i as f64 / count as f64;
            Point2::new(radius * t.cos(), radius * t.sin())
        })
        .collect();
    prism(&ring, |p, v| Point3::new(v, p.x, p.y))
}

fn prism(ring: &[Point2], point: impl Fn(Point2, f64) -> Point3) -> TriMesh {
    let n = ring.len() as u32;
    let vertices = [-3.0, 3.0]
        .into_iter()
        .flat_map(|v| ring.iter().map(move |&p| (p, v)))
        .map(|(p, v)| point(p, v))
        .collect();
    let mut triangles = Vec::new();
    for i in 0..n {
        let j = (i + 1) % n;
        triangles.extend([[i, j, j + n], [i, j + n, i + n]]);
    }
    for i in 1..n - 1 {
        triangles.extend([[0, i + 1, i], [n, i + n, i + n + 1]]);
    }
    mesh(vertices, triangles)
}
