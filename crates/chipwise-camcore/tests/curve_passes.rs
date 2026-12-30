//! Analytic coupons for curve passes, contact projection, and curved sweeps.

#[allow(dead_code)]
#[path = "toy/gates.rs"]
mod gates;

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use chipwise_camcore::{
    axis::{Admissible, AxisPolicy, ChartNormal, Fixed},
    chart::{Chart, ChartGeometry, CylinderChart, PlaneChart},
    link::{LinkOptions, StandardLinker},
    pattern::{
        ChartPath, ContourPath, Pass, PassInfo, Pattern, PatternCtx, SegmentIntent, Tab, TraceCurve,
    },
    pipeline::{
        CollisionResponse, DirectRetractLinker, Linker, MoveFeeds, OpInput, PlanEnv, PlanError,
        PlanErrorKind, PlanOptions, PlanWork, Projection, ResolvedOperation, ResolvedPass,
        SmoothingOptions, SplitReason, Stage, link_resolved, plan, plan_with_stats, resolve,
        resolve_with_options, resolve_with_stats,
    },
    select::{Avoid, AvoidGeometry, Selection},
};
use chipwise_contact::{
    AdaptiveOptions, ClearanceScene, Guide, GuideAxes, GuideProjection, Locator, ObstacleKind,
    ToolPose, clearance,
};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{
    Aabb3, Bvh, Curve3, FaceId, FaceInfo, MeshBuildOptions, Point2, Point3, Polyline2, Polyline3,
    Rigid, SurfaceHint, TriMesh, Unit3, Vec3,
    glam::DQuat,
    plane2d::{Contour2, Seg2},
    tolerance::{ToleranceBudget, ToleranceStage},
};
use chipwise_stockview::{AnalyticStock, StockBlank};
use chipwise_toolpath::{Feed, Move, MoveKind, OpId, PoseSample, Span, ToolId, Toolpath};
use rayon::ThreadPoolBuilder;

const BUDGET: ToleranceBudget = ToleranceBudget::finishing();
const TOOL_RADIUS: f64 = 0.25;

fn tool(shape: CutterShape) -> Assembly {
    Assembly::new(
        Cutter::new(shape, 0.7).unwrap(),
        AssemblyGeometry {
            stickout: 0.9,
            shank_diameter: 2.0 * TOOL_RADIUS,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

fn ball() -> Assembly {
    tool(CutterShape::Ball {
        diameter: 2.0 * TOOL_RADIUS,
    })
}

fn flat() -> Assembly {
    tool(CutterShape::Flat {
        diameter: 2.0 * TOOL_RADIUS,
    })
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

fn cuboid(min: Point3, max: Point3) -> TriMesh {
    let vertices = [min.z, max.z]
        .into_iter()
        .flat_map(|z| {
            [
                (min.x, min.y),
                (max.x, min.y),
                (max.x, max.y),
                (min.x, max.y),
            ]
            .map(|(x, y)| Point3::new(x, y, z))
        })
        .collect();
    let mut triangles = vec![[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7]];
    for i in 0..4 {
        let next = (i + 1) % 4;
        triangles.extend([[i, next, i + 4], [next, next + 4, i + 4]]);
    }
    mesh(vertices, triangles)
}

fn under_work() -> TriMesh {
    cuboid(Point3::new(-8.0, -8.0, -4.0), Point3::new(8.0, 8.0, -3.0))
}

fn plane(rotation: DQuat, origin: Point3) -> PlaneChart {
    PlaneChart::new(Rigid::from_rotation_translation(rotation, origin).unwrap())
}

fn upright() -> PlaneChart {
    plane(DQuat::IDENTITY, Point3::ZERO)
}

fn scene<'a>(part: &'a TriMesh, fixture: Option<&'a TriMesh>) -> ClearanceScene<'a> {
    let mut scene = ClearanceScene::new();
    scene.add_part("coupon", part, 0.0, 0.0).unwrap();
    if let Some(fixture) = fixture {
        scene
            .add_mesh("overhanging fixture", ObstacleKind::Fixture, fixture, 0.0)
            .unwrap();
    }
    scene
}

fn env<'a>(
    part: &'a TriMesh,
    part_bvh: &'a Bvh<'a>,
    scene: &'a ClearanceScene<'a>,
    assembly: &'a Assembly,
) -> PlanEnv<'a> {
    PlanEnv {
        part,
        part_bvh,
        scene,
        assembly,
        tolerance: BUDGET,
        stock: None,
        pose_obstacles: None,
        admissible: &Admissible::All,
        cancellation: Default::default(),
        progress: None,
    }
}

fn job<'a>(
    chart: &'a dyn Chart,
    pattern: &'a dyn Pattern,
    policy: &'a dyn AxisPolicy,
    projection: Projection,
) -> OpInput<'a> {
    OpInput {
        op: OpId("curve coupon".into()),
        tool: ToolId("coupon tool".into()),
        chart,
        region: None,
        pattern,
        policy,
        projection,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: 0.0,
        feeds: MoveFeeds {
            cut: 120.0,
            lead: 90.0,
            plunge: 45.0,
            ramp: 60.0,
            link: 180.0,
            retract: 180.0,
            rapid: None,
        },
        clearance_margin: 2.0,
        parameters: Default::default(),
    }
}

fn arc(center: Point2, from: Point2, to: Point2, ccw: bool) -> Seg2 {
    Seg2::Arc {
        center,
        from,
        to,
        ccw,
    }
}

fn circle(center: Point2, radius: f64) -> Seg2 {
    let start = center + Point2::X * radius;
    arc(center, start, start, true)
}

fn contour(segments: Vec<Seg2>, closed: bool) -> Contour2 {
    Contour2::new(segments, closed, 1e-11).unwrap()
}

fn contour_path(segments: Vec<Seg2>, closed: bool, depth: f64) -> ContourPath {
    ContourPath {
        contour: contour(segments, closed),
        depth,
        tabs: vec![],
    }
}

fn assert_close(actual: f64, expected: f64, tol: f64) {
    assert!(
        (actual - expected).abs() <= tol,
        "{actual} versus {expected}, limit {tol}"
    );
}

fn pass_moves(path: &Toolpath, pass: u32) -> Vec<&Move> {
    path.spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .filter(|movement| {
            movement.tag.pass == Some(pass)
                && matches!(
                    movement.kind,
                    MoveKind::Cut | MoveKind::Lead | MoveKind::Ramp
                )
        })
        .collect()
}

struct Passes(Vec<Pass>);

impl Pattern for Passes {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Ok(self.0.clone())
    }
}

struct Profiles(Vec<ContourPath>);

impl Pattern for Profiles {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let mut passes = Vec::new();
        for (id, profile) in (0..).zip(&self.0) {
            let generated = profile.generate(ctx)?;
            for pass in generated {
                let Pass::Chart {
                    mut info, mut path, ..
                } = pass
                else {
                    unreachable!("ContourPath generates chart passes");
                };
                info.id = id;
                if id == 0 {
                    let mut intent = vec![SegmentIntent::default(); path.segments.len()];
                    intent[0].kind = Some(MoveKind::Lead);
                    intent[1].feed = Some(Feed::PerMinute(77.0));
                    path.intent = Some(intent);
                }
                passes.push(Pass::Chart {
                    info,
                    path,
                    projection: Some(Projection::CheckOnly),
                });
            }
        }
        Ok(passes)
    }
}

fn round_rectangle(radius: f64) -> Vec<Seg2> {
    let corners = [
        Point2::new(2.0, -1.0),
        Point2::new(2.0, 1.0),
        Point2::new(-2.0, 1.0),
        Point2::new(-2.0, -1.0),
    ];
    let radial = [-Point2::Y, Point2::X, Point2::Y, -Point2::X];
    let mut segments = Vec::new();
    for i in 0..4 {
        let previous = (i + 3) % 4;
        let start = corners[i] + radial[i] * radius;
        segments.push(Seg2::Line {
            from: corners[previous] + radial[i] * radius,
            to: start,
        });
        segments.push(arc(
            corners[i],
            start,
            corners[i] + radial[(i + 1) % 4] * radius,
            true,
        ));
    }
    segments
}

fn inner_fillet(radius: f64) -> Seg2 {
    let center = Point2::new(0.0, 6.0);
    arc(
        center,
        center + Point2::Y * radius,
        center + Point2::X * radius,
        false,
    )
}

// Append wound vertical faces. Convex loops get a solid cap and the
// concave fillet gets an open wall with its normal toward the cutter.
fn append_wall(
    segments: &[Seg2],
    closed: bool,
    rotation: DQuat,
    origin: Point3,
    vertices: &mut Vec<Point3>,
    triangles: &mut Vec<[u32; 3]>,
) {
    let mut boundary = Vec::new();
    for segment in segments {
        let count = if matches!(segment, Seg2::Line { .. }) {
            1
        } else {
            (segment.length() / 0.07).ceil() as usize
        };
        boundary.extend((0..count).map(|i| segment.point_at(i as f64 / count as f64)));
    }
    if !closed {
        boundary.push(segments.last().unwrap().to());
    }
    let base = u32::try_from(vertices.len()).unwrap();
    let count = u32::try_from(boundary.len()).unwrap();
    for z in [-1.0, 0.35] {
        vertices.extend(boundary.iter().map(|p| rotation * p.extend(z) + origin));
    }
    for i in 0..count - u32::from(!closed) {
        let a = base + i;
        let b = base + (i + 1) % count;
        triangles.extend([[a, b, a + count], [b, b + count, a + count]]);
    }
    if closed {
        for i in 1..count - 1 {
            triangles.extend([
                [base, base + i + 1, base + i],
                [base + count, base + count + i, base + count + i + 1],
            ]);
        }
    }
}

fn assert_analytic_contour(
    moves: &[&Move],
    guide: &[Seg2],
    wall: &[Seg2],
    depth: f64,
    rotation: DQuat,
    origin: Point3,
) {
    let local = |p| rotation.conjugate() * (p - origin);
    let mut next = 0;
    for segment in guide {
        let mut travelled = 0.0;
        while travelled < segment.length() - 1e-8 {
            let movement = moves[next];
            let curve = movement.curve;
            let start = segment.point_at(travelled / segment.length()).extend(depth);
            assert!(local(curve.start()).distance(start) < 1e-8);
            match (*segment, curve) {
                (Seg2::Line { .. }, Curve3::Line { .. }) => {}
                (
                    Seg2::Arc {
                        center: analytic,
                        ccw,
                        from,
                        ..
                    },
                    Curve3::Arc { center, normal, .. },
                ) => {
                    assert!(local(center).distance(analytic.extend(depth)) < 1e-8);
                    assert_close(curve.radius().unwrap(), from.distance(analytic), 1e-8);
                    let normal_expected = rotation * if ccw { Vec3::Z } else { -Vec3::Z };
                    assert!(normal.get().distance(normal_expected) < 1e-8);
                }
                _ => panic!("chart segment {segment:?} was emitted as {curve:?}"),
            }
            for i in 0..=8 {
                let distance = curve.length() * f64::from(i) / 8.0;
                let p = local(curve.point_at(distance));
                let expected = segment.point_at((travelled + distance) / segment.length());
                assert!(
                    p.distance(expected.extend(depth)) < 1e-8,
                    "{p} versus {expected}"
                );
                let wall_distance = wall
                    .iter()
                    .map(|segment| segment.closest_point(p.truncate()).distance(p.truncate()))
                    .fold(f64::INFINITY, f64::min);
                assert_close(wall_distance, TOOL_RADIUS, 1e-8);
            }
            travelled += curve.length();
            next += 1;
        }
        assert_close(travelled, segment.length(), 1e-8);
    }
    assert_eq!(next, moves.len());
}

fn assert_rotated_path(reference: &Toolpath, path: &Toolpath, rotation: DQuat, origin: Point3) {
    assert_eq!(path.spans.len(), reference.spans.len());
    for (reference, rotated) in reference.spans.iter().zip(&path.spans) {
        let (
            Span::ConstantAxis { axis, moves },
            Span::ConstantAxis {
                axis: rotated_axis,
                moves: rotated_moves,
            },
        ) = (reference, rotated)
        else {
            panic!("a fixed-axis coupon produced another span kind");
        };
        assert!(rotated_axis.get().distance(rotation * axis.get()) < 1e-9);
        assert_eq!(moves.len(), rotated_moves.len());
        for (movement, rotated) in moves.iter().zip(rotated_moves) {
            assert_eq!(movement.kind, rotated.kind);
            assert_eq!(movement.feed, rotated.feed);
            // The upright retract is an exact Z line. In either tilted
            // frame the spindle rise ends with a bounded join to the
            // representable station. Compare both in the upright frame.
            let mut expected = movement.tag.clone();
            assert!(expected.axial_rise.is_none());
            if movement.kind == MoveKind::Retract {
                let Curve3::Line { from, to } = movement.curve else {
                    panic!("expected a straight spindle withdrawal");
                };
                assert_eq!(axis.get(), Vec3::Z);
                assert_eq!(from.truncate(), to.truncate());
                let height = to.z - from.z;
                assert!(height > 0.);
                let rise = rotated.tag.axial_rise.as_ref().expect("tilted rise");
                let distance = rise.distance(rotated, *rotated_axis).unwrap();
                assert_close(distance, height, 1e-8);
                let start = rotated.curve.start();
                let end = rotated.curve.end();
                let high = start + rotated_axis.get().normalize() * distance;
                assert!(high.distance(end) <= rise.join_bound_mm());
                assert!((rotation.conjugate() * (high - origin) + origin).distance(to) < 1e-8);
                expected.axial_rise =
                    chipwise_toolpath::AxialRise::new(start, end, *rotated_axis).map(Box::new);
            }
            assert_eq!(expected, rotated.tag);
            assert_close(movement.curve.length(), rotated.curve.length(), 1e-8);
            for i in 0..=8 {
                let f = f64::from(i) / 8.0;
                let p = movement.curve.point_at(movement.curve.length() * f);
                let q = rotated.curve.point_at(rotated.curve.length() * f);
                assert!((rotation * (p - origin) + origin).distance(q) < 1e-8);
            }
        }
    }
}

#[test]
fn contour_arcs_and_intent_survive_planning_in_three_part_orientations() {
    let wall = [
        round_rectangle(1.0),
        vec![inner_fillet(2.0)],
        vec![circle(Point2::new(7.0, 1.0), 1.0)],
    ];
    let guide = [
        round_rectangle(1.0 + TOOL_RADIUS),
        vec![inner_fillet(2.0 - TOOL_RADIUS)],
        vec![circle(Point2::new(7.0, 1.0), 1.0 + TOOL_RADIUS)],
    ];
    let pattern = Profiles(
        guide
            .iter()
            .zip([true, false, true])
            .map(|(segments, closed)| contour_path(segments.clone(), closed, 0.0))
            .collect(),
    );
    let assembly = flat();
    let origin = Point3::new(-0.7, 0.4, 1.3);
    let rotations = [
        DQuat::IDENTITY,
        DQuat::from_rotation_y(PI / 6.0),
        DQuat::from_rotation_x(-0.62) * DQuat::from_rotation_z(0.38),
    ];
    let mut reference = None;
    for rotation in rotations {
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        for (segments, closed) in wall.iter().zip([true, false, true]) {
            append_wall(
                segments,
                closed,
                rotation,
                origin,
                &mut vertices,
                &mut triangles,
            );
        }
        let part = mesh(vertices, triangles);
        let bvh = Bvh::new(&part);
        let scene = scene(&part, None);
        let chart = plane(rotation, origin);
        let policy = Fixed(Unit3::new(rotation * Vec3::Z).unwrap());
        // The guide overrides the operation projection. A located result
        // on this wall coupon would change the programmed tip depths.
        let job = job(&chart, &pattern, &policy, Projection::ToolAxis);
        let run = |workers, linker: &dyn Linker| {
            ThreadPoolBuilder::new()
                .num_threads(workers)
                .build()
                .unwrap()
                .install(|| plan(&job, &mut env(&part, &bvh, &scene, &assembly), linker))
                .unwrap()
                .path
        };
        let path = run(1, &DirectRetractLinker);
        assert_eq!(
            serde_json::to_vec(&path).unwrap(),
            serde_json::to_vec(&run(4, &DirectRetractLinker)).unwrap()
        );
        if let Some(reference) = &reference {
            assert_rotated_path(reference, &path, rotation, origin);
        } else {
            reference = Some(path.clone());
        }
        let mut candidates = vec![path];
        if rotation == DQuat::IDENTITY {
            // The walls are present in the finished-part scene. The spaces
            // beside them are open, with remaining stock below the walls.
            let stock = AnalyticStock::new(
                StockBlank::Box(Aabb3::from_points([
                    origin + Point3::new(-10.0, -10.0, -2.0),
                    origin + Point3::new(10.0, 10.0, -1.0),
                ])),
                BUDGET.total(),
            )
            .unwrap();
            candidates.push(run(
                2,
                &StandardLinker::new(LinkOptions::default(), Some(&stock)),
            ));
        }
        for path in candidates {
            path.validate(&gates::validate_options(&assembly, BUDGET))
                .unwrap();
            gates::gouge_limit(&path, &scene, &assembly, BUDGET).unwrap();
            gates::collision_clear(&path, &scene, &assembly, BUDGET).unwrap();
            for (i, id) in (0..guide.len()).zip(0..) {
                let moves = pass_moves(&path, id);
                assert_analytic_contour(&moves, &guide[i], &wall[i], 0.0, rotation, origin);
            }
            let moves = pass_moves(&path, 0);
            assert_eq!(moves[0].kind, MoveKind::Lead);
            assert_eq!(moves[0].feed, job.feeds.for_kind(MoveKind::Lead));
            assert!(moves.iter().any(|movement| {
                matches!(movement.curve, Curve3::Arc { .. })
                    && movement.feed == Feed::PerMinute(77.0)
            }));
        }
    }
}

#[test]
fn retained_floor_keeps_certified_arcs_and_refuses_a_lower_sweep() {
    let block = cuboid(Point3::new(-5.0, -5.0, -2.0), Point3::new(5.0, 5.0, 0.0));
    let floor = FaceId(1);
    let mut tags = block.face_of().to_vec();
    tags[2..4].fill(floor);
    let mut faces = block.faces().to_vec();
    faces.push(FaceInfo {
        id: floor,
        hint: SurfaceHint::Freeform,
    });
    let part = TriMesh::new(
        block.vertices().to_vec(),
        block.triangles().to_vec(),
        tags,
        faces,
        MeshBuildOptions::default(),
    )
    .unwrap();
    let bvh = Bvh::new(&part);
    let scene = scene(&part, None);
    let assembly = flat();
    let chart = upright();
    let policy = Fixed(Unit3::Z);
    let run = |depth, avoid: Vec<Avoid>, response| {
        let pattern = Profiles(vec![
            contour_path(
                vec![
                    arc(Point2::ZERO, Point2::X * 2.0, Point2::X * -2.0, true),
                    arc(Point2::ZERO, Point2::X * -2.0, Point2::X * 2.0, true),
                ],
                true,
                depth,
            ),
            contour_path(
                vec![Seg2::Line {
                    from: Point2::new(-3.0, 0.0),
                    to: Point2::new(3.0, 0.0),
                }],
                false,
                depth,
            ),
        ]);
        let input = OpInput {
            collision_response: response,
            ..job(&chart, &pattern, &policy, Projection::CheckOnly)
        };
        let selection = Selection {
            target: chipwise_camcore::select::Target::Faces(vec![floor]),
            avoid,
            ..Selection::default()
        };
        let selected = input.with_selection(&selection);
        resolve(&selected.as_input(), &env(&part, &bvh, &scene, &assembly))
    };
    let retained = || {
        vec![Avoid {
            name: "retained floor".into(),
            geometry: AvoidGeometry::RetainedFlat {
                faces: vec![floor],
                axis: Unit3::Z,
                allowance_mm: 0.4,
            },
            clearance: 0.0,
        }]
    };
    let baseline = run(0.4, vec![], CollisionResponse::Fail).unwrap();
    let with_stock = run(0.4, retained(), CollisionResponse::Fail).unwrap();
    let [pass, straight] = with_stock.passes.as_slice() else {
        panic!("expected circle and straight pass");
    };
    assert!(
        pass.curves
            .iter()
            .all(|curve| matches!(curve, Curve3::Arc { .. }))
    );
    assert_eq!(pass.curves, baseline.passes[0].curves);
    assert!(pass.curves.len() <= 4, "{:?}", pass.curves);
    assert_eq!(straight.curves, baseline.passes[1].curves);
    assert_eq!(straight.samples, baseline.passes[1].samples);
    assert!(
        straight
            .curves
            .iter()
            .all(|curve| matches!(curve, Curve3::Line { .. }))
    );
    assert_close(
        straight
            .samples
            .windows(2)
            .map(|pair| pair[0].tip.distance(pair[1].tip))
            .sum(),
        6.0,
        1e-9,
    );
    for response in [CollisionResponse::Fail, CollisionResponse::Trim] {
        let error = run(0.35, retained(), response).unwrap_err();
        assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
        assert!(error.message.contains("retained floor"));
    }
    // Endpoints outside the retained solid cannot hide an interior gouge.
    let trace = TraceCurve::new(
        Polyline2::new(vec![Point2::new(-7.0, 0.0), Point2::new(7.0, 0.0)]).unwrap(),
        0.35,
    );
    let input = job(&chart, &trace, &policy, Projection::CheckOnly);
    let selection = Selection {
        avoid: retained(),
        ..Default::default()
    };
    let selected = input.with_selection(&selection);
    let error = resolve(&selected.as_input(), &env(&part, &bvh, &scene, &assembly)).unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    assert!(error.message.contains("retained floor"));
}

#[test]
fn tabs_preserve_plateau_material_and_exact_linear_and_helical_ramps() {
    let chart = upright();
    let segments = vec![
        Seg2::Line {
            from: Point2::new(-8.0, 0.0),
            to: Point2::ZERO,
        },
        arc(
            Point2::new(0.0, 2.0),
            Point2::ZERO,
            Point2::splat(2.0),
            true,
        ),
    ];
    let depth = -0.25;
    let tabs = vec![
        Tab {
            at: 4.0,
            length: 1.2,
            height: 0.4,
            ramp: 0.6,
        },
        Tab {
            at: 8.0 + FRAC_PI_2,
            length: 0.7,
            height: 0.65,
            ramp: 0.6,
        },
    ];
    let pattern = ContourPath {
        contour: contour(segments, false),
        depth,
        tabs: tabs.clone(),
    };
    let part = under_work();
    let bvh = Bvh::new(&part);
    let scene = scene(&part, None);
    let assembly = flat();
    let job = job(&chart, &pattern, &Fixed(Unit3::Z), Projection::CheckOnly);
    let path = plan(
        &job,
        &mut env(&part, &bvh, &scene, &assembly),
        &DirectRetractLinker,
    )
    .unwrap()
    .path;
    let moves = pass_moves(&path, 0);
    let mut s = 0.0;
    let mut ramp_lengths = [Vec::new(), Vec::new()];
    let mut plateau_lengths = [0.0; 2];
    for movement in moves {
        let curve = &movement.curve;
        let ds = match *curve {
            Curve3::Line { from, to } => from.truncate().distance(to.truncate()),
            _ => curve.radius().unwrap() * curve.sweep().unwrap(),
        };
        let changing_depth = (curve.end().z - curve.start().z).abs() > 1e-9;
        let segment_midpoint = s + ds / 2.0;
        for (i, tab) in tabs.iter().enumerate() {
            let edge_distance = (segment_midpoint - tab.at).abs() - tab.length / 2.0;
            if edge_distance < -1e-8 {
                plateau_lengths[i] += ds;
            } else if edge_distance < tab.ramp - 1e-8 {
                assert!(changing_depth);
                assert_eq!(matches!(curve, Curve3::Helix { .. }), i == 1);
                ramp_lengths[i].push(ds);
            }
        }
        for i in 0..=24 {
            let fraction = f64::from(i) / 24.0;
            let parameter = s + ds * fraction;
            let tip = curve.point_at(curve.length() * fraction);
            let expected = tabs
                .iter()
                .map(|tab| {
                    let ramp_distance = ((parameter - tab.at).abs() - tab.length / 2.0).max(0.0);
                    depth + (1.0 - ramp_distance / tab.ramp).max(0.0) * tab.height
                })
                .fold(depth, f64::max);
            assert_close(tip.z, expected, 1e-9);
            for tab in &tabs {
                if (parameter - tab.at).abs() < tab.length / 2.0 - 1e-8 {
                    assert!(
                        tip.z >= depth + tab.height - 1e-9,
                        "tab was cut at {parameter}"
                    );
                }
            }
        }
        s += ds;
    }
    assert_close(s, 8.0 + PI, 1e-9);
    for (i, tab) in tabs.iter().enumerate() {
        let [up, down] = ramp_lengths[i].as_slice() else {
            panic!("tab ramps are not two contiguous motions: {ramp_lengths:?}");
        };
        assert_close(*up, tab.ramp, 1e-9);
        assert_close(*down, tab.ramp, 1e-9);
        assert_close(plateau_lengths[i], tab.length, 1e-9);
    }
    gates::gouge_limit(&path, &scene, &assembly, BUDGET).unwrap();
}

#[test]
fn depth_only_lines_follow_the_local_normal_and_still_reject_stationary_moves() {
    let axis = Unit3::new(Vec3::new(1.0, 2.0, 3.0).normalize()).unwrap();
    let chart =
        CylinderChart::with_seam(Point3::ZERO, axis, 4.0, axis.any_orthonormal_pair().0).unwrap();
    let q = Point2::new(0.3, chart.period().unwrap().y + 1.25);
    let part = cuboid(Point3::splat(-0.7), Point3::splat(0.7));
    let bvh = Bvh::new(&part);
    let scene = scene(&part, None);
    let assembly = ball();
    let env = env(&part, &bvh, &scene, &assembly);
    let resolve_line = |depths: [f64; 2]| {
        let pattern = Passes(vec![Pass::Chart {
            info: PassInfo::cut(0, 0.0),
            path: ChartPath {
                segments: vec![Seg2::Line { from: q, to: q }],
                depths: Some(depths.to_vec()),
                intent: Some(vec![SegmentIntent {
                    kind: Some(MoveKind::Plunge),
                    feed: None,
                }]),
            },
            projection: None,
        }]);
        resolve(
            &job(&chart, &pattern, &ChartNormal, Projection::CheckOnly),
            &env,
        )
    };
    let err = resolve_line([0.2, 0.2])
        .err()
        .expect("a zero length line must fail");
    assert_eq!(err.stage, Stage::Chart);
    assert!(matches!(err.kind, PlanErrorKind::InvalidInput));
    for depths in [[0.5, -0.3], [-0.3, 0.5]] {
        let result = resolve_line(depths).unwrap();
        assert_eq!(result.passes.len(), 1);
        let pass = &result.passes[0];
        assert!(
            pass.curves
                .iter()
                .all(|curve| matches!(curve, Curve3::Line { .. }))
        );
        assert_eq!(pass.samples.len(), 2);
        for (sample, depth) in pass.samples.iter().zip(depths) {
            let expected = chart.lift(q, depth).unwrap();
            assert!(sample.tip.distance(expected.point) < 1e-9);
            assert!(sample.axis.angle_to(&expected.normal) < 1e-9);
        }
        assert_eq!(pass.samples[1].kind, MoveKind::Plunge);
        assert_eq!(pass.samples[1].feed, Feed::PerMinute(45.0));
    }
}

#[test]
fn periodic_contours_include_the_seam_and_certify_the_linearization() {
    let axis = Unit3::new(Vec3::new(1.0, 2.0, 3.0).normalize()).unwrap();
    let seam = axis.any_orthonormal_pair().0;
    let chart = CylinderChart::with_seam(Point3::ZERO, axis, 4.0, seam).unwrap();
    let period = chart.period().unwrap().y;
    // The first piece winds once and physically closes. The second is
    // a closed chart circle whose arc crosses the same seam twice.
    let round = Seg2::Line {
        from: Point2::new(0.0, period - 0.3),
        to: Point2::new(0.0, 2.0 * period - 0.3),
    };
    let seam_loop = circle(Point2::new(1.5, period), 0.7);
    let patterns = [
        contour_path(vec![round], false, 0.25),
        contour_path(vec![seam_loop], true, 0.25),
    ];
    let part = cuboid(Point3::splat(-0.7), Point3::splat(0.7));
    let bvh = Bvh::new(&part);
    let scene = scene(&part, None);
    let assembly = ball();
    for (pattern, source) in patterns.iter().zip([round, seam_loop]) {
        let job = job(&chart, pattern, &ChartNormal, Projection::CheckOnly);
        let mut env = env(&part, &bvh, &scene, &assembly);
        let resolved = resolve(&job, &env).unwrap();
        let [piece] = resolved.passes.as_slice() else {
            panic!("periodic guide was split");
        };
        assert!(
            piece
                .curves
                .iter()
                .all(|curve| matches!(curve, Curve3::Line { .. })),
            "curves were claimed on a cylinder"
        );
        assert!(
            piece
                .samples
                .first()
                .unwrap()
                .tip
                .distance(piece.samples.last().unwrap().tip)
                < 1e-10
        );
        let used = resolved.tolerance.used(ToleranceStage::Tessellation);
        assert!(used > 0.0 && used <= BUDGET.share(ToleranceStage::Tessellation));
        let lifted = |t| chart.lift(source.point_at(t), pattern.depth).unwrap().point;
        let mut previous_t = 0.0;
        for pair in piece.samples.windows(2) {
            let p = pair[1].tip;
            let branch = chart.unwrap_near(chart.to_chart(p).unwrap(), source.point_at(previous_t));
            let t = match source {
                Seg2::Line { from, to } => ((branch.y - from.y) / (to.y - from.y)).min(1.0),
                Seg2::Arc { center, .. } => {
                    let delta = branch - center;
                    let angle = delta.y.atan2(delta.x).rem_euclid(TAU);
                    if angle < 1e-10 && previous_t > 0.9 {
                        1.0
                    } else {
                        angle / TAU
                    }
                }
            };
            assert!(t > previous_t, "{previous_t} to {t}");
            for i in 0..=16 {
                let f = f64::from(i) / 16.0;
                let u = previous_t + (t - previous_t) * f;
                let deviation = lifted(u).distance(pair[0].tip.lerp(pair[1].tip, f));
                assert!(
                    deviation <= used + 1e-9,
                    "{deviation} exceeds certified {used}"
                );
            }
            previous_t = t;
        }
        assert_close(previous_t, 1.0, 1e-9);
        let path = plan(&job, &mut env, &DirectRetractLinker).unwrap().path;
        path.validate(&gates::validate_options(&assembly, BUDGET))
            .unwrap();
        gates::gouge_limit(&path, &scene, &assembly, BUDGET).unwrap();
        gates::collision_clear(&path, &scene, &assembly, BUDGET).unwrap();
    }
}

#[test]
fn fixed_projection_matches_an_independent_scan_along_the_direction() {
    let chart = upright();
    let z = |x, y| 0.1 * x - 0.15 * y + 0.3;
    let part = mesh(
        [(-3.0, -3.0), (3.0, -3.0), (3.0, 3.0), (-3.0, 3.0)]
            .map(|(x, y)| Point3::new(x, y, z(x, y)))
            .to_vec(),
        vec![[0, 1, 2], [0, 2, 3]],
    );
    let assembly = ball();
    let bvh = Bvh::new(&part);
    let scene = scene(&part, None);
    let start = Point2::new(-0.75, 0.3);
    let end = Point2::new(0.75, 0.3);
    let depth = -1.0;
    let pattern = TraceCurve::new(Polyline2::new(vec![start, end]).unwrap(), depth);
    let direction = Unit3::new(Vec3::new(0.32, -0.22, 1.0)).unwrap();
    let job = job(
        &chart,
        &pattern,
        &Fixed(Unit3::Z),
        Projection::Fixed(direction),
    );
    let normal = Vec3::new(-0.1, 0.15, 1.0).normalize();
    let result = resolve(&job, &env(&part, &bvh, &scene, &assembly)).unwrap();
    assert_eq!(result.passes.len(), 1);
    for piece in result.passes {
        for (sample, s) in piece.samples.iter().zip(piece.guide_parameters.unwrap()) {
            let guide = (start + Point2::X * s).extend(depth);
            let step = 0.0001;
            let first_hit = (0..=30_000)
                .rev()
                .map(|i| guide + direction.get() * (f64::from(i) * step))
                .find(|tip| {
                    let center = *tip + Vec3::Z * TOOL_RADIUS;
                    (center - Vec3::Z * z(0.0, 0.0)).dot(normal) <= TOOL_RADIUS
                })
                .unwrap();
            assert!(sample.tip.distance(first_hit) <= step + 1e-8, "{sample:?}");
            assert!(sample.tip.x - guide.x > 0.3);
            assert_eq!(sample.axis, Unit3::Z);
            assert!(sample.contact.is_some());
        }
    }
}

fn sphere_cap(radius: f64) -> TriMesh {
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    let width = 51;
    for iy in 0..width {
        for ix in 0..width {
            let x = 0.025 * (f64::from(ix) - 25.0);
            let y = 0.025 * (f64::from(iy) - 25.0);
            let z = (radius.powi(2) - x * x - y * y).sqrt();
            vertices.push(Point3::new(x, y, z));
            if ix > 0 && iy > 0 {
                let a = (iy - 1) * width + (ix - 1);
                triangles.extend([[a, a + 1, a + width + 1], [a, a + width + 1, a + width]]);
            }
        }
    }
    mesh(vertices, triangles)
}

#[test]
fn per_vertex_surface_normals_reach_the_ball_offset_of_a_sphere() {
    let chart = upright();
    let radius = 3.0;
    let part = sphere_cap(radius);
    let assembly = ball();
    let bvh = Bvh::new(&part);
    let scene = scene(&part, None);
    let angles = [-0.09_f64, -0.03, 0.03, 0.09];
    let normal = |angle: f64| Vec3::new(angle.sin(), 0.0, angle.cos());
    let directions = angles.map(|angle| Unit3::new(normal(angle)).unwrap());
    let guide = directions
        .iter()
        .map(|n| n.get() * (radius - 0.3) - Vec3::Z * TOOL_RADIUS)
        .collect();
    let guide = Polyline3::new(guide).unwrap();
    let pattern = Passes(vec![Pass::Guide {
        info: PassInfo::cut(0, 0.0),
        path: guide.clone(),
        projection: Some(Projection::PerVertex(directions.to_vec())),
    }]);
    let job = job(&chart, &pattern, &Fixed(Unit3::Z), Projection::ToolAxis);
    let result = resolve(&job, &env(&part, &bvh, &scene, &assembly)).unwrap();
    let [piece] = result.passes.as_slice() else {
        panic!(
            "a shallow spherical cap should retain its entire guide: {:?}",
            result.passes.len()
        );
    };
    assert!(piece.samples.len() >= 4);
    for (sample, &s) in piece
        .samples
        .iter()
        .zip(piece.guide_parameters.as_ref().unwrap())
    {
        assert_eq!(sample.axis, Unit3::Z);
        // The equal angular steps give equal guide chord lengths, so shortest-arc
        // interpolation advances at a single angular rate along the guide.
        let angle = angles[0] + (angles[3] - angles[0]) * s / guide.length();
        let direction = normal(angle);
        let offset = sample.tip - guide.point_at(s);
        let off_ray = offset.cross(direction).length();
        assert!(
            off_ray < 1e-10,
            "tip is {off_ray} mm off the locate ray at {s} mm"
        );
        assert!(offset.dot(direction) > 0.0);
        let center = sample.tip + Vec3::Z * TOOL_RADIUS;
        assert_close(center.length(), radius + TOOL_RADIUS, 0.0002);
        let witness = sample.contact.as_ref().unwrap();
        assert!(center.normalize().distance(witness.point.normalize()) < 0.008);
    }
}

#[test]
fn check_only_detects_gouge_without_relocating_a_guide() {
    let chart = upright();
    let part = cuboid(Point3::new(-2.0, -2.0, -3.0), Point3::new(2.0, 2.0, 0.0));
    let assembly = ball();
    let bvh = Bvh::new(&part);
    let scene = scene(&part, None);
    let path = Polyline2::new(vec![Point2::new(-0.5, 0.0), Point2::new(0.5, 0.0)]).unwrap();
    let env = env(&part, &bvh, &scene, &assembly);
    for depth in [0.15, -0.15] {
        let pattern = TraceCurve::new(path.clone(), depth);
        let job = job(&chart, &pattern, &Fixed(Unit3::Z), Projection::CheckOnly);
        let result = resolve(&job, &env);
        if depth > 0.0 {
            let result = result.unwrap();
            let [piece] = result.passes.as_slice() else {
                panic!("a clear guide should remain continuous");
            };
            for sample in &piece.samples {
                assert_eq!(sample.tip.z, depth);
                assert!(sample.contact.is_none());
            }
            assert_eq!(result.tolerance.used(ToleranceStage::Contact), 0.0);
        } else {
            let error = result.unwrap_err();
            assert_eq!(error.stage, Stage::Clearance);
            assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
            assert_eq!(error.location.unwrap().z, depth);
        }
    }
}

#[test]
fn check_only_tilt_away_keeps_the_tip_on_the_original_guide() {
    let chart = upright();
    let part = under_work();
    let fixture = cuboid(Point3::new(-3.0, 2.2, 0.0), Point3::new(3.0, 4.0, 12.0));
    let assembly: Assembly = serde_json::from_value(serde_json::json!({
        "cutter": Cutter::new(CutterShape::Ball { diameter: 0.5 }, 0.7).unwrap(),
        "geometry": {
            "stickout": 6.0,
            "shank_diameter": 0.5,
            "neck": null,
            "gauge_length": null,
            "spindle_nose": null
        },
        "holder": {
            "id": "coupon-holder",
            "name": "Coupon holder",
            "segments": [{
                "lower_diameter": 6.0,
                "upper_diameter": 6.0,
                "height": 2.0
            }]
        }
    }))
    .unwrap();
    let bvh = Bvh::new(&part);
    let scene = scene(&part, Some(&fixture));
    let env = env(&part, &bvh, &scene, &assembly);
    let pattern = TraceCurve::new(
        Polyline2::new(vec![Point2::new(-0.5, 0.0), Point2::new(0.5, 0.0)]).unwrap(),
        0.15,
    );
    let mut job = job(&chart, &pattern, &ChartNormal, Projection::CheckOnly);
    let blocked = resolve(&job, &env).unwrap_err();
    assert_eq!(blocked.kind, PlanErrorKind::CollisionUnresolved);
    job.collision_response = CollisionResponse::TiltAway {
        max_tilt: 0.24,
        directions: 16,
    };
    let recovered = resolve_with_options(&job, &env, &PlanOptions::for_setup()).unwrap();
    assert_eq!(recovered.passes.len(), 1);
    for sample in &recovered.passes[0].samples {
        assert_eq!(sample.tip.y, 0.0);
        assert_eq!(sample.tip.z, 0.15);
        assert!(sample.axis.get().y < -0.1);
        assert!(sample.contact.is_none());
        let pose = ToolPose {
            tip: sample.tip,
            axis: sample.axis,
        };
        assert!(clearance(&scene, &assembly, pose, 0.003).unwrap().ok);
    }
}

#[test]
fn midpoint_fixture_is_caught_in_resolution_and_in_both_linkers() {
    let chart = upright();
    let (sin, cos) = 0.038_f64.sin_cos();
    let arc = arc(
        Point2::ZERO,
        Point2::new(3.0 * sin, 3.0 * cos),
        Point2::new(-3.0 * sin, 3.0 * cos),
        true,
    );
    // Keep this below the tessellation share so resolution has one curved
    // chord and cannot discover the collision at a sampled guide vertex.
    assert!(arc.length() * arc.sweep() / 8.0 < BUDGET.share(ToleranceStage::Tessellation));
    let pattern = contour_path(vec![arc], false, 0.0);
    let part = under_work();
    let fixture = cuboid(
        Point3::new(-0.0003, 2.9997, -0.2),
        Point3::new(0.0003, 3.0003, 0.4),
    );
    let assembly = Assembly::new(
        Cutter::new(CutterShape::Ball { diameter: 0.0006 }, 0.7).unwrap(),
        AssemblyGeometry {
            stickout: 0.9,
            shank_diameter: 0.0006,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let bvh = Bvh::new(&part);
    let clear_scene = scene(&part, None);
    let blocked_scene = scene(&part, Some(&fixture));
    let mut blocked = env(&part, &bvh, &blocked_scene, &assembly);
    let job = job(&chart, &pattern, &Fixed(Unit3::Z), Projection::CheckOnly);
    let at = |t| ToolPose {
        tip: arc.point_at(t).extend(0.0),
        axis: Unit3::Z,
    };
    for t in [0.0, 1.0] {
        assert!(
            clearance(&blocked_scene, &assembly, at(t), 0.003)
                .unwrap()
                .ok
        );
    }
    let chord = chipwise_contact::LinearMove::new(at(0.0), at(1.0), &assembly).unwrap();
    let chord_report = chipwise_contact::swept_clearance(
        &blocked_scene,
        &assembly,
        &chord,
        chipwise_contact::SweepOptions::default(),
    )
    .unwrap();
    assert_eq!(chord_report.status, chipwise_contact::SweepStatus::Clear);
    assert!(
        !clearance(&blocked_scene, &assembly, at(0.5), 0.003)
            .unwrap()
            .ok
    );

    let resolution_error = resolve(&job, &blocked).unwrap_err();
    assert_eq!(resolution_error.stage, Stage::Clearance);
    assert_eq!(resolution_error.kind, PlanErrorKind::CollisionUnresolved);
    assert!(resolution_error.location.unwrap().distance(at(0.5).tip) < 0.002);

    let trimmed = resolve_with_options(&job, &blocked, &PlanOptions::for_setup()).unwrap();
    assert_eq!(trimmed.fixture_leftovers, ["overhanging fixture"]);
    assert_eq!(trimmed.passes.len(), 2);
    assert_eq!(
        trimmed.passes[0].split_after,
        Some(SplitReason::FixtureAvoid)
    );
    assert_eq!(
        trimmed.passes[1].split_before,
        Some(SplitReason::FixtureAvoid)
    );
    for piece in &trimmed.passes {
        assert!(matches!(piece.curves.as_slice(), [Curve3::Arc { .. }]));
    }

    // Resolve in the clear scene once, then pass that result to the
    // independent linker checks with the fixture installed.
    let checked = resolve(&job, &env(&part, &bvh, &clear_scene, &assembly)).unwrap();
    assert_eq!(checked.passes.len(), 1);
    assert_eq!(checked.passes[0].samples.len(), 2);
    assert!(matches!(
        checked.passes[0].curves.as_slice(),
        [Curve3::Arc { .. }]
    ));
    let standard = StandardLinker::new(LinkOptions::default(), None);
    for linker in [&DirectRetractLinker as &dyn Linker, &standard] {
        let error = linker
            .link(&checked.passes, &job, &mut blocked)
            .unwrap_err();
        assert_eq!(error.stage, Stage::Linking);
        assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
        assert!(error.location.is_some());
    }

    let error = link_resolved(&job, &mut blocked, &standard, &checked).unwrap_err();
    assert_eq!(error.stage, Stage::Linking);
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    assert!(error.location.unwrap().distance(at(0.5).tip) < 0.002);

    let trimmable = contour_path(
        vec![
            Seg2::Line {
                from: arc.from() - Point2::Y,
                to: arc.from(),
            },
            arc,
            Seg2::Line {
                from: arc.to(),
                to: arc.to() - Point2::Y,
            },
        ],
        false,
        0.0,
    );
    let trim = OpInput {
        pattern: &trimmable,
        collision_response: CollisionResponse::Trim,
        ..job
    };
    let pieces = resolve(&trim, &blocked).unwrap().passes;
    assert_eq!(pieces.len(), 2);
    assert_eq!(pieces[0].split_after, Some(SplitReason::SweepCollision));
    assert_eq!(pieces[1].split_before, Some(SplitReason::SweepCollision));
    let path = plan(&trim, &mut blocked, &DirectRetractLinker)
        .unwrap()
        .path;
    gates::gouge_limit(&path, &blocked_scene, &assembly, BUDGET).unwrap();
    gates::collision_clear(&path, &blocked_scene, &assembly, BUDGET).unwrap();
}

fn cylindrical_boss(radius: f64) -> TriMesh {
    const COUNT: u32 = 64;
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for z in [-1.0, 0.0] {
        for i in 0..COUNT {
            let theta = TAU * f64::from(i) / f64::from(COUNT);
            vertices.push(Point3::new(radius * theta.cos(), radius * theta.sin(), z));
        }
    }
    vertices.extend([Point3::new(0.0, 0.0, -1.0), Point3::ZERO]);
    for i in 0..COUNT {
        let j = (i + 1) % COUNT;
        triangles.extend([
            [i, j, COUNT + i],
            [j, COUNT + j, COUNT + i],
            [2 * COUNT, j, i],
            [2 * COUNT + 1, COUNT + i, COUNT + j],
        ]);
    }
    mesh(vertices, triangles)
}

#[test]
fn fitting_is_opt_in_and_reports_its_deviation_for_located_ball_tips() {
    let chart = upright();
    let part = cylindrical_boss(3.0);
    let assembly = ball();
    let bvh = Bvh::new(&part);
    let scene = scene(&part, None);
    let mut env = env(&part, &bvh, &scene, &assembly);
    let radius = 1.3;
    let samples = (0..=52)
        .map(|i| {
            let angle = FRAC_PI_2 * f64::from(i) / 52.0;
            Point2::new(radius * angle.cos(), radius * angle.sin())
        })
        .collect();
    let chart_path = Polyline2::new(samples).unwrap();
    let depth = -0.4;
    let guide_path = Polyline3::new(
        chart_path
            .points()
            .iter()
            .map(|&point| point.extend(depth))
            .collect(),
    )
    .unwrap();
    let pattern = TraceCurve::new(chart_path, depth);
    let mut job = job(&chart, &pattern, &Fixed(Unit3::Z), Projection::ToolAxis);
    let lines = resolve(&job, &env).unwrap();
    let located = Locator::new(&bvh, assembly.cutter(), job.allowance, &BUDGET)
        .unwrap()
        .sample_guide(
            &Guide {
                path: &guide_path,
                axes: GuideAxes::Fixed(Unit3::Z),
                projection: GuideProjection::ToolAxis,
                t_min: 0.0,
                t_max: -depth + job.clearance_margin,
            },
            &AdaptiveOptions {
                minimum_step: BUDGET.share(ToleranceStage::Contact).min(0.001),
                ..AdaptiveOptions::default()
            },
            &BUDGET,
        )
        .unwrap();
    let [line_piece] = lines.passes.as_slice() else {
        panic!("expected one uninterrupted located pass");
    };
    assert!(
        line_piece
            .samples
            .iter()
            .map(|sample| sample.tip)
            .eq(located.samples.iter().map(|sample| sample.contact.tip))
    );
    assert!(
        line_piece
            .guide_parameters
            .as_ref()
            .unwrap()
            .iter()
            .copied()
            .eq(located.samples.iter().map(|sample| sample.s))
    );
    assert_eq!(lines.tolerance.used(ToleranceStage::Fitting), 0.0);
    let line_path = plan(&job, &mut env, &DirectRetractLinker).unwrap().path;
    let line_moves = pass_moves(&line_path, 0);
    assert_eq!(line_moves.len(), located.samples.len() - 1);
    for (movement, pair) in line_moves.iter().zip(located.samples.windows(2)) {
        assert_eq!(
            movement.curve,
            Curve3::Line {
                from: pair[0].contact.tip,
                to: pair[1].contact.tip
            }
        );
    }

    job.fit_located_arcs = true;
    let fitted = resolve(&job, &env).unwrap();
    assert_eq!(fitted.passes.len(), lines.passes.len());
    let used = fitted.tolerance.used(ToleranceStage::Fitting);
    assert!(used > 0.0 && used <= BUDGET.share(ToleranceStage::Fitting));
    let path = plan(&job, &mut env, &DirectRetractLinker).unwrap().path;
    let moves = pass_moves(&path, 0);
    assert!(moves.len() < lines.passes[0].samples.len() - 1);
    let fitted_curves = moves
        .iter()
        .map(|movement| movement.curve)
        .filter(|curve| matches!(curve, Curve3::Arc { .. }))
        .collect::<Vec<_>>();
    assert!(!fitted_curves.is_empty());
    for curve in fitted_curves {
        assert_close(curve.radius().unwrap(), radius, 1e-8);
        for i in 0..=10 {
            let tip = curve.point_at(curve.length() * f64::from(i) / 10.0);
            assert_close(tip.z, 0.0, 1e-9);
        }
    }
    gates::gouge_limit(&path, &scene, &assembly, BUDGET).unwrap();
    gates::collision_clear(&path, &scene, &assembly, BUDGET).unwrap();
}

// Edit the single resolved piece into one straight cut that starts on the Z
// axis and ends at `end_axis`, as an explicit or an implicit line.
fn supplied_line(
    resolved: &ResolvedOperation,
    [from, to]: [Point3; 2],
    end_axis: Unit3,
    explicit: bool,
) -> ResolvedOperation {
    let mut supplied = resolved.clone();
    let [pass] = supplied.passes.as_mut_slice() else {
        panic!("expected one resolved piece");
    };
    let template = pass.samples.last().unwrap().clone();
    pass.samples = [(from, Unit3::Z), (to, end_axis)]
        .map(|(tip, axis)| PoseSample {
            tip,
            axis,
            contact: None,
            ..template.clone()
        })
        .to_vec();
    pass.curves = if explicit {
        vec![Curve3::Line { from, to }]
    } else {
        Vec::new()
    };
    pass.guide_parameters = None;
    pass.axis_decisions.clear();
    pass.off_contact.clear();
    supplied
}

// Link `supplied` with both raw linkers, the standard linker's report and
// `link_resolved` with both linkers.
fn built_in_routes(
    job: &OpInput<'_>,
    env: &mut PlanEnv<'_>,
    supplied: &ResolvedOperation,
) -> [(&'static str, Result<(), PlanError>); 5] {
    let standard = StandardLinker::new(LinkOptions::default(), None);
    [
        (
            "raw direct",
            DirectRetractLinker
                .link(&supplied.passes, job, env)
                .map(drop),
        ),
        (
            "raw standard",
            standard.link(&supplied.passes, job, env).map(drop),
        ),
        (
            "standard with report",
            standard
                .link_with_report(&supplied.passes, job, env)
                .map(drop),
        ),
        (
            "link_resolved direct",
            link_resolved(job, env, &DirectRetractLinker, supplied).map(drop),
        ),
        (
            "link_resolved standard",
            link_resolved(job, env, &standard, supplied).map(drop),
        ),
    ]
}

// Link each form of the supplied cut on every built-in route. A blocked cut
// must fail at linking on its chord within `reach` of `obstacle`, which a
// connector at either clear end cannot satisfy.
fn assert_supplied_straight_cut(
    job: &OpInput<'_>,
    env: &mut PlanEnv<'_>,
    resolved: &ResolvedOperation,
    ends: [Point3; 2],
    tilted: Unit3,
    blocked: Option<(Point3, f64)>,
) {
    for explicit in [true, false] {
        for end_axis in [Unit3::Z, tilted] {
            let supplied = supplied_line(resolved, ends, end_axis, explicit);
            if blocked.is_some() {
                for (tip, axis) in ends.into_iter().zip([Unit3::Z, end_axis]) {
                    let pose = ToolPose { tip, axis };
                    assert!(clearance(env.scene, env.assembly, pose, 0.003).unwrap().ok);
                }
            }
            for (linker, result) in built_in_routes(job, env, &supplied) {
                let case = format!("{linker}, explicit line {explicit}, end axis {end_axis:?}");
                let Some((obstacle, reach)) = blocked else {
                    result.unwrap_or_else(|error| panic!("{case}: {error:?}"));
                    continue;
                };
                let error = result.expect_err(&case);
                assert_eq!(error.stage, Stage::Linking, "{case}: {error:?}");
                assert_eq!(
                    error.kind,
                    PlanErrorKind::CollisionUnresolved,
                    "{case}: {error:?}"
                );
                let at = error.location.unwrap();
                let [from, to] = ends;
                let t = (at - from).dot(to - from) / from.distance_squared(to);
                assert!(
                    from.lerp(to, t).distance(at) < 1e-6 && at.distance(obstacle) < reach,
                    "{case}: {error:?}"
                );
            }
        }
    }
}

#[test]
fn supplied_straight_cut_edited_across_an_interior_post_fails_at_linking() {
    let chart = upright();
    let part = under_work();
    let post = cuboid(Point3::new(-0.1, -0.1, -0.5), Point3::new(0.1, 0.1, 0.5));
    let assembly = ball();
    let bvh = Bvh::new(&part);
    let scene = scene(&part, Some(&post));
    let mut env = env(&part, &bvh, &scene, &assembly);
    let pattern = TraceCurve::new(
        Polyline2::new(vec![Point2::new(-1.5, -1.0), Point2::new(1.5, -1.0)]).unwrap(),
        0.0,
    );
    let job = job(&chart, &pattern, &Fixed(Unit3::Z), Projection::CheckOnly);
    let resolved = resolve(&job, &env).unwrap();
    let standard = StandardLinker::new(LinkOptions::default(), None);
    for linker in [&DirectRetractLinker as &dyn Linker, &standard] {
        link_resolved(&job, &mut env, linker, &resolved).unwrap();
    }
    // The varying axis leans along travel, so the tip still meets the post.
    let tilted = Unit3::new(Vec3::new(0.3, 0.0, 1.0)).unwrap();
    let ends = |y| [Point3::new(-1.5, y, 0.0), Point3::new(1.5, y, 0.0)];
    assert_supplied_straight_cut(&job, &mut env, &resolved, ends(-1.0), tilted, None);
    let blocked = Some((Point3::ZERO, 0.6));
    assert_supplied_straight_cut(&job, &mut env, &resolved, ends(0.0), tilted, blocked);
}

#[test]
fn supplied_straight_cut_resolved_clear_hits_a_new_overhead_bar_with_its_shank() {
    let chart = upright();
    let part = under_work();
    // The bar is above the ball, so only the shank meets it mid-cut.
    let bar = cuboid(Point3::new(-3.0, -0.15, 0.8), Point3::new(3.0, 0.15, 1.5));
    let assembly = ball();
    let bvh = Bvh::new(&part);
    let clear_scene = scene(&part, None);
    let bar_scene = scene(&part, Some(&bar));
    let mut clear = env(&part, &bvh, &clear_scene, &assembly);
    let mut changed = env(&part, &bvh, &bar_scene, &assembly);
    let depth = 0.2;
    let pattern = TraceCurve::new(
        Polyline2::new(vec![Point2::new(1.0, -1.5), Point2::new(-1.0, 1.5)]).unwrap(),
        depth,
    );
    let job = job(&chart, &pattern, &Fixed(Unit3::Z), Projection::CheckOnly);
    let resolved = resolve(&job, &clear).unwrap();
    let standard = StandardLinker::new(LinkOptions::default(), None);
    for linker in [&DirectRetractLinker as &dyn Linker, &standard] {
        link_resolved(&job, &mut clear, linker, &resolved).unwrap();
    }
    // Leaning along the bar keeps the shank's crossing at the chord midpoint.
    let tilted = Unit3::new(Vec3::new(0.25, 0.0, 1.0)).unwrap();
    let ends = [Point3::new(1.0, -1.5, depth), Point3::new(-1.0, 1.5, depth)];
    assert_supplied_straight_cut(&job, &mut clear, &resolved, ends, tilted, None);
    let blocked = Some((Point3::new(0.0, 0.0, depth), 0.6));
    assert_supplied_straight_cut(&job, &mut changed, &resolved, ends, tilted, blocked);
}

// Replace the single resolved piece with the given poses and curves.
fn supplied_piece(
    resolved: &ResolvedOperation,
    poses: &[(Point3, Unit3)],
    curves: Vec<Curve3>,
) -> ResolvedOperation {
    let mut supplied = supplied_line(resolved, [Point3::ZERO, Point3::X], Unit3::Z, false);
    let pass = &mut supplied.passes[0];
    let template = pass.samples[0].clone();
    pass.samples = poses
        .iter()
        .map(|&(tip, axis)| PoseSample {
            tip,
            axis,
            ..template.clone()
        })
        .collect();
    pass.curves = curves;
    supplied
}

/// A custom linker that trusts every piece it is given.
struct Trusting;

impl Linker for Trusting {
    fn link(
        &self,
        _: &[ResolvedPass],
        _: &OpInput<'_>,
        _: &mut PlanEnv<'_>,
    ) -> Result<chipwise_camcore::pipeline::Linked<Vec<Span>>, PlanError> {
        panic!("a piece the pipeline must refuse reached a custom linker");
    }
}

// Every linking route refuses `supplied` at linking with `kind`, before a
// custom linker sees it, and within `reach` of a point when one is given.
fn assert_refused(
    job: &OpInput<'_>,
    env: &mut PlanEnv<'_>,
    supplied: &ResolvedOperation,
    kind: PlanErrorKind,
    near: Option<(Point3, f64)>,
) -> Vec<PlanError> {
    let custom = (
        "link_resolved custom",
        link_resolved(job, env, &Trusting, supplied).map(drop),
    );
    built_in_routes(job, env, supplied)
        .into_iter()
        .chain([custom])
        .map(|(route, result)| {
            let error = result.expect_err(route);
            assert_eq!(error.stage, Stage::Linking, "{route}: {error:?}");
            assert_eq!(error.kind, kind, "{route}: {error:?}");
            if let Some((point, reach)) = near {
                let at = error.location.unwrap();
                assert!(at.distance(point) < reach, "{route}: {error:?}");
            }
            error
        })
        .collect()
}

fn assert_linked(job: &OpInput<'_>, env: &mut PlanEnv<'_>, supplied: &ResolvedOperation) {
    for (route, result) in built_in_routes(job, env, supplied) {
        result.unwrap_or_else(|error| panic!("{route}: {error:?}"));
    }
}

// A clockwise half circle about Z whose apex is at (0, `apex_y`, `z`). Its
// ends, and the chord between them, lie one millimetre lower in Y.
fn half_circle(apex_y: f64, z: f64) -> Curve3 {
    let center = Point3::new(0.0, apex_y - 1.0, z);
    Curve3::arc_from_center(center - Vec3::X, center + Vec3::X, center, -Unit3::Z, 1e-10).unwrap()
}

#[test]
fn supplied_arcs_malformed_pieces_and_custom_linkers_cannot_bypass_linking_checks() {
    let chart = upright();
    let part = under_work();
    let post = cuboid(Point3::new(-0.1, -0.1, -0.5), Point3::new(0.1, 0.1, 0.5));
    let assembly = ball();
    let bvh = Bvh::new(&part);
    let scene = scene(&part, Some(&post));
    let mut env = env(&part, &bvh, &scene, &assembly);
    let pattern = TraceCurve::new(
        Polyline2::new(vec![Point2::new(-1.5, -1.0), Point2::new(1.5, -1.0)]).unwrap(),
        0.0,
    );
    let job = job(&chart, &pattern, &Fixed(Unit3::Z), Projection::CheckOnly);
    let resolved = resolve(&job, &env).unwrap();
    let arc_piece = |arc: Curve3| {
        supplied_piece(
            &resolved,
            &[(arc.start(), Unit3::Z), (arc.end(), Unit3::Z)],
            vec![arc],
        )
    };

    // An arc that bulges toward the post but stays clear links everywhere.
    assert_linked(&job, &mut env, &arc_piece(half_circle(-0.6, 0.0)));
    // The same ends, chord and axis, with the apex inside the post.
    let blocked = half_circle(0.0, 0.0);
    for tip in [blocked.start(), blocked.end()] {
        let pose = ToolPose {
            tip,
            axis: Unit3::Z,
        };
        assert!(clearance(env.scene, env.assembly, pose, 0.003).unwrap().ok);
    }
    let arc_cut = arc_piece(blocked);
    assert_refused(
        &job,
        &mut env,
        &arc_cut,
        PlanErrorKind::CollisionUnresolved,
        Some((Point3::ZERO, 0.6)),
    );
    // Straight cuts through the post, implicit and explicit, at fixed and
    // varying axes, are refused before a custom linker sees them.
    let tilted = Unit3::new(Vec3::new(0.3, 0.0, 1.0)).unwrap();
    let ends = [Point3::new(-1.5, 0.0, 0.0), Point3::new(1.5, 0.0, 0.0)];
    for explicit in [true, false] {
        for end_axis in [Unit3::Z, tilted] {
            assert_refused(
                &job,
                &mut env,
                &supplied_line(&resolved, ends, end_axis, explicit),
                PlanErrorKind::CollisionUnresolved,
                Some((Point3::ZERO, 0.6)),
            );
        }
    }

    // Malformed pieces are refused as input, including curves that could
    // hide motion through the post behind clear tool tips.
    let [from, to] = [Point3::new(-1.5, -1.0, 0.0), Point3::new(1.5, -1.0, 0.0)];
    let detour = Curve3::Line {
        from: Point3::new(-1.5, 0.0, 0.0),
        to,
    };
    let tilted_arc = half_circle(0.0, 0.0);
    let malformed = [
        supplied_line(
            &resolved,
            [Point3::new(f64::NAN, -1.0, 0.0), to],
            Unit3::Z,
            false,
        ),
        supplied_line(
            &resolved,
            [from, Point3::splat(f64::INFINITY)],
            Unit3::Z,
            true,
        ),
        supplied_piece(&resolved, &[(from, Unit3::Z)], Vec::new()),
        supplied_piece(&resolved, &[(from, Unit3::Z), (to, Unit3::Z)], vec![detour]),
        supplied_piece(
            &resolved,
            &[(from, Unit3::Z), (to, Unit3::Z)],
            vec![Curve3::Line { from, to }; 2],
        ),
        supplied_piece(
            &resolved,
            &[(tilted_arc.start(), Unit3::Z), (tilted_arc.end(), tilted)],
            vec![tilted_arc],
        ),
    ];
    for supplied in &malformed {
        assert_refused(&job, &mut env, supplied, PlanErrorKind::InvalidInput, None);
    }

    // Cancellation takes precedence over the blocked arc on every route.
    env.cancellation.cancel();
    assert_refused(&job, &mut env, &arc_cut, PlanErrorKind::Cancelled, None);
}

#[test]
fn supplied_cuts_are_held_to_part_gouge_and_to_avoid_zones_added_after_resolution() {
    let chart = upright();
    let assembly = ball();
    let tilted = Unit3::new(Vec3::new(0.0, 0.3, 1.0)).unwrap();
    let pattern = TraceCurve::new(
        Polyline2::new(vec![Point2::new(-1.5, -1.0), Point2::new(1.5, -1.0)]).unwrap(),
        0.0,
    );
    let job = job(&chart, &pattern, &Fixed(Unit3::Z), Projection::CheckOnly);
    let ends = |z| [Point3::new(-1.5, -1.0, z), Point3::new(1.5, -1.0, z)];

    // A part ridge across the cut, with its top 0.3 below the resolved tips.
    let ridge = cuboid(Point3::new(-0.1, -3.0, -4.0), Point3::new(0.1, 3.0, -0.3));
    let bvh = Bvh::new(&ridge);
    let ridge_scene = scene(&ridge, None);
    let mut ridged = env(&ridge, &bvh, &ridge_scene, &assembly);
    let resolved = resolve(&job, &ridged).unwrap();
    for end_axis in [Unit3::Z, tilted] {
        // Lowered to just above the ridge, the cut still clears it.
        assert_linked(
            &job,
            &mut ridged,
            &supplied_line(&resolved, ends(-0.05), end_axis, false),
        );
        // Lowered into the ridge, the cut gouges it between clear ends.
        assert_refused(
            &job,
            &mut ridged,
            &supplied_line(&resolved, ends(-0.5), end_axis, true),
            PlanErrorKind::CollisionUnresolved,
            Some((Point3::new(0.0, -1.0, -0.5), 0.6)),
        );
    }

    // A keep-out over the cut's shank is added only after resolution.
    let part = under_work();
    let bvh = Bvh::new(&part);
    let clear_scene = scene(&part, None);
    let mut env = env(&part, &bvh, &clear_scene, &assembly);
    let resolved = resolve(&job, &env).unwrap();
    let selection = Selection {
        avoid: vec![Avoid {
            name: "late clamp".into(),
            geometry: AvoidGeometry::Volume(cuboid(
                Point3::new(-0.2, -1.2, 0.6),
                Point3::new(0.2, -0.8, 1.5),
            )),
            clearance: 0.05,
        }],
        ..Selection::default()
    };
    let selected = job.with_selection(&selection);
    let avoiding = selected.as_input();
    for end_axis in [Unit3::Z, tilted] {
        for explicit in [true, false] {
            let errors = assert_refused(
                &avoiding,
                &mut env,
                &supplied_line(&resolved, ends(0.0), end_axis, explicit),
                PlanErrorKind::CollisionUnresolved,
                Some((Point3::new(0.0, -1.0, 0.0), 0.6)),
            );
            for error in errors {
                assert!(error.message.contains("late clamp"), "{error:?}");
            }
        }
    }
}

/// An external linker that forwards the pipeline's checked passes to `inner`
/// in the same scene, for a job with its own selection's avoid zones.
struct Forwarding<'a> {
    selection: &'a Selection,
    inner: &'a dyn Linker,
}

impl Linker for Forwarding<'_> {
    fn link(
        &self,
        _: &[ResolvedPass],
        _: &OpInput<'_>,
        _: &mut PlanEnv<'_>,
    ) -> Result<chipwise_camcore::pipeline::Linked<Vec<Span>>, PlanError> {
        panic!("the pipeline offers these passes through link_resolved");
    }

    fn link_resolved(
        &self,
        passes: chipwise_camcore::pipeline::ResolvedPasses<'_, '_>,
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
    ) -> Result<chipwise_camcore::pipeline::Linked<Vec<Span>>, PlanError> {
        let selected = job.with_selection(self.selection);
        self.inner.link_resolved(passes, &selected.as_input(), env)
    }
}

#[test]
fn checked_passes_forwarded_with_another_jobs_avoid_zones_are_held_to_them() {
    let chart = upright();
    let part = under_work();
    let assembly = ball();
    let bvh = Bvh::new(&part);
    let clear_scene = scene(&part, None);
    let mut env = env(&part, &bvh, &clear_scene, &assembly);
    let pattern = TraceCurve::new(
        Polyline2::new(vec![Point2::new(-1.5, -1.0), Point2::new(1.5, -1.0)]).unwrap(),
        0.0,
    );
    // The pipeline's job has no avoid zones, so its evidence names none.
    let job = job(&chart, &pattern, &Fixed(Unit3::Z), Projection::CheckOnly);
    let resolved = resolve(&job, &env).unwrap();
    // A keep-out over the shank at the cut's midpoint, or across from it.
    let clamp = |y: f64| Selection {
        avoid: vec![Avoid {
            name: "forwarded clamp".into(),
            geometry: AvoidGeometry::Volume(cuboid(
                Point3::new(-0.2, y - 0.2, 0.6),
                Point3::new(0.2, y + 0.2, 1.5),
            )),
            clearance: 0.05,
        }],
        ..Selection::default()
    };
    let [none, across, over] = [Selection::default(), clamp(1.0), clamp(-1.0)];
    // Fresh planning and supplied pieces both offer checked passes.
    let routes = |env: &mut PlanEnv<'_>, linker: &dyn Linker| {
        [
            ("fresh", plan(&job, env, linker).map(drop)),
            (
                "supplied",
                link_resolved(&job, env, linker, &resolved).map(drop),
            ),
        ]
    };
    let standard = StandardLinker::new(LinkOptions::default(), None);
    for (name, inner) in [
        ("direct", &DirectRetractLinker as &dyn Linker),
        ("standard", &standard),
    ] {
        let forward = |selection| Forwarding { selection, inner };
        for selection in [&none, &across] {
            for (route, result) in routes(&mut env, &forward(selection)) {
                result.unwrap_or_else(|error| panic!("{name} {route}: {error:?}"));
            }
        }
        for (route, result) in routes(&mut env, &forward(&over)) {
            let case = format!("{name} {route}");
            let error = result.expect_err(&case);
            assert_eq!(error.stage, Stage::Linking, "{case}: {error:?}");
            assert_eq!(
                error.kind,
                PlanErrorKind::CollisionUnresolved,
                "{case}: {error:?}"
            );
            assert!(
                error.message.contains("forwarded clamp"),
                "{case}: {error:?}"
            );
            let at = error.location.unwrap();
            assert!(
                at.distance(Point3::new(0.0, -1.0, 0.0)) < 0.6,
                "{case}: {error:?}"
            );
        }
    }
}

// A forwarder with its own avoid zones, whose pipeline job also has one.
// Both zones are checked once each: the pipeline's by resolution or the
// supplied-cut audit, the forwarded one by the linker.
#[test]
fn forwarded_and_pipeline_avoid_zones_are_both_held() {
    let chart = upright();
    let part = under_work();
    let assembly = ball();
    let bvh = Bvh::new(&part);
    let clear_scene = scene(&part, None);
    let mut env = env(&part, &bvh, &clear_scene, &assembly);
    let pattern = TraceCurve::new(
        Polyline2::new(vec![Point2::new(-1.5, -1.0), Point2::new(1.5, -1.0)]).unwrap(),
        0.0,
    );
    let base = job(&chart, &pattern, &Fixed(Unit3::Z), Projection::CheckOnly);
    let zone = |name: &str, y: f64| Avoid {
        name: name.into(),
        geometry: AvoidGeometry::Volume(cuboid(
            Point3::new(-0.2, y - 0.2, 0.6),
            Point3::new(0.2, y + 0.2, 1.5),
        )),
        clearance: 0.05,
    };
    let selection = |avoid| Selection {
        avoid,
        ..Selection::default()
    };
    // The pipeline job's zone stands across from the cut.
    let pipeline = selection(vec![zone("pipeline zone", 1.0)]);
    let selected = base.with_selection(&pipeline);
    let job = selected.as_input();
    let resolved = resolve(&job, &env).unwrap();
    let [clear, over] = [
        selection(vec![zone("forwarded zone", 2.0)]),
        selection(vec![zone("forwarded zone", -1.0)]),
    ];
    let standard = StandardLinker::new(LinkOptions::default(), None);
    for inner in [&DirectRetractLinker as &dyn Linker, &standard] {
        let routes = |env: &mut PlanEnv<'_>, selection| {
            let linker = Forwarding { selection, inner };
            [
                ("fresh", plan(&job, env, &linker).map(drop)),
                (
                    "supplied",
                    link_resolved(&job, env, &linker, &resolved).map(drop),
                ),
            ]
        };
        for (route, result) in routes(&mut env, &clear) {
            result.unwrap_or_else(|error| panic!("{route}: {error:?}"));
        }
        for (route, result) in routes(&mut env, &over) {
            let error = result.expect_err(route);
            assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved, "{route}");
            assert!(
                error.message.contains("forwarded zone"),
                "{route}: {error:?}"
            );
        }
    }
}

/// An external linker that forwards the pipeline's checked passes to `inner`
/// in the same scene and job, on another part mesh.
struct OnPart<'a> {
    part: &'a TriMesh,
    bvh: &'a Bvh<'a>,
    inner: &'a dyn Linker,
}

impl Linker for OnPart<'_> {
    fn link(
        &self,
        _: &[ResolvedPass],
        _: &OpInput<'_>,
        _: &mut PlanEnv<'_>,
    ) -> Result<chipwise_camcore::pipeline::Linked<Vec<Span>>, PlanError> {
        panic!("the pipeline offers these passes through link_resolved");
    }

    fn link_resolved(
        &self,
        passes: chipwise_camcore::pipeline::ResolvedPasses<'_, '_>,
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
    ) -> Result<chipwise_camcore::pipeline::Linked<Vec<Span>>, PlanError> {
        let mut moved = PlanEnv {
            part: self.part,
            part_bvh: self.bvh,
            scene: env.scene,
            pose_obstacles: env.pose_obstacles,
            assembly: env.assembly,
            admissible: env.admissible,
            tolerance: env.tolerance,
            stock: env.stock,
            cancellation: env.cancellation.clone(),
            progress: env.progress,
        };
        self.inner.link_resolved(passes, job, &mut moved)
    }
}

// The coupon's base with an upward square of face 1, `half` from its centre
// `at` to each side.
fn with_patch(at: Point3, half: f64) -> TriMesh {
    let base = under_work();
    let mut vertices = base.vertices().to_vec();
    let offset = vertices.len() as u32;
    vertices.extend(
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .map(|(x, y)| Point3::new(at.x + x * half, at.y + y * half, at.z)),
    );
    let mut triangles = base.triangles().to_vec();
    triangles.extend([
        [offset, offset + 1, offset + 2],
        [offset, offset + 2, offset + 3],
    ]);
    let mut face_of = base.face_of().to_vec();
    face_of.extend([FaceId(1); 2]);
    let mut faces = base.faces().to_vec();
    faces.push(FaceInfo {
        id: FaceId(1),
        hint: SurfaceHint::Freeform,
    });
    TriMesh::new(
        vertices,
        triangles,
        face_of,
        faces,
        MeshBuildOptions::default(),
    )
    .unwrap()
}

// A face avoid zone is made of the part's faces, which the scene does not
// hold. Passes forwarded on another part with the same scene, zones and
// face IDs are held to the faces of the part they are linked on.
#[test]
fn checked_passes_forwarded_on_another_part_are_held_to_its_face_zones() {
    let chart = upright();
    let assembly = ball();
    let pattern = TraceCurve::new(
        Polyline2::new(vec![Point2::new(-1.5, -1.0), Point2::new(1.5, -1.0)]).unwrap(),
        0.0,
    );
    let base = job(&chart, &pattern, &Fixed(Unit3::Z), Projection::CheckOnly);
    // Face 1 lies 0.02 below the cut's tips: across from the cut on the
    // planned part, under its middle on the forwarded one.
    let patch = |y| with_patch(Point3::new(0.0, y, -0.02), 0.2);
    let (part, copy, moved) = (patch(1.0), patch(1.0), patch(-1.0));
    let bvhs = [&part, &copy, &moved].map(Bvh::new);
    let planned_scene = scene(&part, None);
    let mut env = env(&part, &bvhs[0], &planned_scene, &assembly);
    let standard = StandardLinker::new(LinkOptions::default(), None);
    for geometry in [
        AvoidGeometry::Faces(vec![FaceId(1)]),
        AvoidGeometry::ProtectedFaces(vec![FaceId(1)]),
    ] {
        let selection = Selection {
            avoid: vec![Avoid {
                name: "moved face".into(),
                geometry,
                clearance: 0.05,
            }],
            ..Selection::default()
        };
        let selected = base.with_selection(&selection);
        let job = selected.as_input();
        let resolved = resolve(&job, &env).unwrap();
        for (name, inner) in [
            ("direct", &DirectRetractLinker as &dyn Linker),
            ("standard", &standard),
        ] {
            let on = |index: usize| OnPart {
                part: [&part, &copy, &moved][index],
                bvh: &bvhs[index],
                inner,
            };
            let routes = |env: &mut PlanEnv<'_>, linker: &dyn Linker| {
                [
                    ("fresh", plan(&job, env, linker).map(drop)),
                    (
                        "supplied",
                        link_resolved(&job, env, linker, &resolved).map(drop),
                    ),
                ]
            };
            // The same part, and an equal copy of it, link.
            for index in [0, 1] {
                for (route, result) in routes(&mut env, &on(index)) {
                    result.unwrap_or_else(|error| panic!("{name} {route} {index}: {error:?}"));
                }
            }
            // Only the copy's faces are swept again at linking.
            let mut avoid_sweeps = |index| {
                let (_, stats) =
                    plan_with_stats(&job, &mut env, &on(index), &PlanOptions::default()).unwrap();
                stats.work.avoid_swept_checks
            };
            let (same, copied) = (avoid_sweeps(0), avoid_sweeps(1));
            assert!(same < copied, "{name}: {same} {copied}");
            for (route, result) in routes(&mut env, &on(2)) {
                let case = format!("{name} {route}");
                let error = result.expect_err(&case);
                assert_eq!(error.stage, Stage::Linking, "{case}: {error:?}");
                assert_eq!(
                    error.kind,
                    PlanErrorKind::CollisionUnresolved,
                    "{case}: {error:?}"
                );
                assert!(error.message.contains("moved face"), "{case}: {error:?}");
                let at = error.location.unwrap();
                assert!(
                    at.distance(Point3::new(0.0, -1.0, 0.0)) < 0.6,
                    "{case}: {error:?}"
                );
            }
        }
    }
}

// Linking work on a fresh plan that cannot depend on the number of moves in
// its one straight cut, since resolution already checked each of them in
// the same scene and avoid zones.
fn fresh_linking_work(
    job: &OpInput<'_>,
    env: &mut PlanEnv<'_>,
    linker: &dyn Linker,
    options: &PlanOptions,
) -> (usize, PlanWork) {
    let (resolved, resolution) = resolve_with_stats(job, env, options).unwrap();
    let (_, total) = plan_with_stats(job, env, linker, options).unwrap();
    let [pass] = resolved.passes.as_slice() else {
        panic!("expected one resolved piece");
    };
    let (mut total, resolution) = (total.work, resolution.work);
    total.swept_checks -= resolution.swept_checks;
    total.avoid_swept_checks -= resolution.avoid_swept_checks;
    total.avoid_scenes -= resolution.avoid_scenes;
    (pass.samples.len(), total)
}

#[test]
fn fresh_plans_do_not_sweep_their_checked_cuts_again_at_linking() {
    let chart = upright();
    let part = under_work();
    let assembly = ball();
    let bvh = Bvh::new(&part);
    let clear_scene = scene(&part, None);
    let mut env = env(&part, &bvh, &clear_scene, &assembly);
    // The same straight cut as one chord and as many collinear chords.
    let polyline = |count: usize| {
        let points = (0..=count)
            .map(|i| Point2::new(-1.5 + 3.0 * i as f64 / count as f64, -1.0))
            .collect();
        TraceCurve::new(Polyline2::new(points).unwrap(), 0.0)
    };
    let (few, many) = (polyline(1), polyline(8));
    let avoid = Selection {
        avoid: vec![Avoid {
            name: "clamp across".into(),
            geometry: AvoidGeometry::Volume(cuboid(
                Point3::new(-0.2, 0.8, 0.6),
                Point3::new(0.2, 1.2, 1.5),
            )),
            clearance: 0.05,
        }],
        ..Selection::default()
    };
    let standard = StandardLinker::new(LinkOptions::default(), None);
    let smoothing = PlanOptions {
        smoothing: Some(SmoothingOptions {
            max_turn_per_mm: 0.1,
        }),
        ..PlanOptions::default()
    };
    for (name, linker) in [
        ("direct", &DirectRetractLinker as &dyn Linker),
        ("standard", &standard),
    ] {
        for selection in [&Selection::default(), &avoid] {
            for options in [&PlanOptions::default(), &smoothing] {
                let work = [&few, &many].map(|pattern| {
                    let base = job(&chart, pattern, &Fixed(Unit3::Z), Projection::CheckOnly);
                    let selected = base.with_selection(selection);
                    fresh_linking_work(&selected.as_input(), &mut env, linker, options)
                });
                let case = format!(
                    "{name}, {} avoid zones, smoothing {}",
                    selection.avoid.len(),
                    options.smoothing.is_some()
                );
                let [(few_samples, few_work), (many_samples, many_work)] = work;
                assert!(few_samples < many_samples, "{case}");
                assert_eq!(few_work.swept_checks, many_work.swept_checks, "{case}");
                assert_eq!(
                    few_work.avoid_swept_checks, many_work.avoid_swept_checks,
                    "{case}"
                );
                // Linking builds the job's avoid scenes at most once.
                for work in [few_work, many_work] {
                    assert!(work.avoid_scenes <= selection.avoid.len(), "{case}");
                }
            }
        }
    }
}

#[test]
fn chart_normal_projection_uses_the_chart_frame_with_a_distinct_axis() {
    let rotation = DQuat::from_rotation_y(-0.3);
    let chart = plane(rotation, Point3::new(0.0, 0.0, -0.8));
    let part = cuboid(Point3::new(-3.0, -3.0, -2.0), Point3::new(3.0, 3.0, 0.0));
    let assembly = ball();
    let bvh = Bvh::new(&part);
    let scene = scene(&part, None);
    let env = env(&part, &bvh, &scene, &assembly);
    let pattern = TraceCurve::new(
        Polyline2::new(vec![Point2::new(-0.4, 0.0), Point2::new(0.4, 0.0)]).unwrap(),
        0.0,
    );
    let normal = Unit3::new(rotation * Vec3::Z).unwrap();
    let mut job = job(
        &chart,
        &pattern,
        &Fixed(Unit3::Z),
        Projection::Fixed(normal),
    );
    let fixed = resolve(&job, &env).unwrap();
    job.projection = Projection::ChartNormal;
    let projected = resolve(&job, &env).unwrap();
    assert_eq!(fixed.passes.len(), projected.passes.len());
    for (fixed, projected) in fixed.passes.iter().zip(&projected.passes) {
        assert_eq!(fixed.samples.len(), projected.samples.len());
        for (a, b) in fixed.samples.iter().zip(&projected.samples) {
            assert!(a.tip.distance(b.tip) < 1e-10);
            assert_eq!(b.axis, Unit3::Z);
        }
    }
}

/// A new scene invalidates its own sweeps. An unchanged keep-out on the
/// same part and backend remains checked, even across a linker extension.
#[test]
fn pass_evidence_checks_only_the_changed_scene_on_forwarding() {
    struct InScene<'a>(&'a ClearanceScene<'a>, &'a dyn Linker);
    impl Linker for InScene<'_> {
        fn link(
            &self,
            _: &[ResolvedPass],
            _: &OpInput<'_>,
            _: &mut PlanEnv<'_>,
        ) -> Result<chipwise_camcore::pipeline::Linked<Vec<Span>>, PlanError> {
            panic!("expected checked pieces")
        }

        fn link_resolved(
            &self,
            passes: chipwise_camcore::pipeline::ResolvedPasses<'_, '_>,
            job: &OpInput<'_>,
            env: &mut PlanEnv<'_>,
        ) -> Result<chipwise_camcore::pipeline::Linked<Vec<Span>>, PlanError> {
            let mut next = PlanEnv {
                scene: self.0,
                part: env.part,
                part_bvh: env.part_bvh,
                assembly: env.assembly,
                pose_obstacles: env.pose_obstacles,
                admissible: env.admissible,
                tolerance: env.tolerance,
                stock: env.stock,
                cancellation: env.cancellation.clone(),
                progress: env.progress,
            };
            self.1.link_resolved(passes, job, &mut next)
        }
    }
    let chart = upright();
    let part = under_work();
    let assembly = ball();
    let bvh = Bvh::new(&part);
    let clear = scene(&part, None);
    let rebuilt = scene(&part, None);
    let post = cuboid(Point3::new(-0.2, -1.2, 0.6), Point3::new(0.2, -0.8, 1.5));
    let blocked = scene(&part, Some(&post));
    let mut env = env(&part, &bvh, &clear, &assembly);
    let pattern = TraceCurve::new(
        Polyline2::new(vec![Point2::new(-1.5, -1.0), Point2::new(1.5, -1.0)]).unwrap(),
        0.0,
    );
    let base = job(&chart, &pattern, &Fixed(Unit3::Z), Projection::CheckOnly);
    let selection = Selection {
        avoid: vec![Avoid {
            name: "unchanged".into(),
            geometry: AvoidGeometry::Volume(cuboid(
                Point3::new(-0.2, 0.8, 0.6),
                Point3::new(0.2, 1.2, 1.5),
            )),
            clearance: 0.05,
        }],
        ..Default::default()
    };
    let selected = base.with_selection(&selection);
    let job = selected.as_input();
    let standard = StandardLinker::new(LinkOptions::default(), None);
    for inner in [&DirectRetractLinker as &dyn Linker, &standard] {
        let mut run = |scene| {
            plan_with_stats(
                &job,
                &mut env,
                &InScene(scene, inner),
                &PlanOptions::default(),
            )
        };
        let (reference, warm) = run(&clear).unwrap();
        let (next, fresh) = run(&rebuilt).unwrap();
        assert_eq!(reference, next);
        assert!(fresh.work.swept_checks > warm.work.swept_checks);
        assert!(warm.work.avoid_swept_checks > 0);
        assert_eq!(fresh.work.avoid_swept_checks, warm.work.avoid_swept_checks);
        let error = run(&blocked).unwrap_err();
        assert_eq!(error.stage, Stage::Linking);
        assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    }
}
