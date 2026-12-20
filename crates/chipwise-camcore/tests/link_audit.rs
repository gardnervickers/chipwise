#[path = "link/audit.rs"]
mod audit;

use std::{io::Read, time::Instant};

use audit::{BUDGET, audit, audit_with_margin};
use chipwise_camcore::{
    axis::{
        Admissible, AxisCtx, AxisFreedom, AxisPolicy, AxisRequest, ChartNormal, Fixed, PassPoint,
    },
    chart::{Chart, CylinderChart, PlaneChart},
    link::{EntryStyle, LinkKind, LinkOptions, LinkReport, OrderingMode, StandardLinker},
    pattern::{LineDirection, ParallelLines, Pass, PassInfo, Pattern, PatternCtx, TraceCurve},
    pipeline::{
        CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanError, ResolvedOperation, ResolvedPass,
        SplitReason, resolve,
    },
};
use chipwise_contact::{
    ClearanceScene, LinearMove, ObstacleKind, SweepOptions, SweepStatus, ToolPose, swept_clearance,
};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{
    Aabb3, Bvh, Chart as ChartFrame, Curve3, FaceId, FaceInfo, Part, Point2, Point3, PointIn,
    Polyline2, Rigid, SurfaceHint, TriMesh, Unit3, UnitIn, Vec3, glam::DQuat, plane2d::Region2,
};
use chipwise_stockview::{
    CommitOptions, DexelSettings, DexelStock, StockBlank, StockView, ToolTable,
};
use chipwise_toolpath::{
    Clearance, Feed, Move, MoveKind, OpId, PoseSample, RepositionReason, Span, ToolId, Toolpath,
};
use flate2::read::GzDecoder;
use rayon::ThreadPoolBuilder;

const PITCH: f64 = 0.16;
const STOCK_MARGIN: f64 = 0.12;

fn flat(diameter: f64, flute: f64) -> Assembly {
    assembly(CutterShape::Flat { diameter }, diameter, flute)
}

fn assembly(shape: CutterShape, diameter: f64, flute: f64) -> Assembly {
    Assembly::new(
        Cutter::new(shape, flute).unwrap(),
        AssemblyGeometry {
            stickout: flute + 2.0,
            shank_diameter: diameter,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

fn mesh(vertices: Vec<Point3>, faces: Vec<[u32; 3]>) -> TriMesh {
    let id = FaceId(0);
    let face_of = vec![id; faces.len()];
    TriMesh::new(
        vertices,
        faces,
        face_of,
        vec![FaceInfo {
            id,
            hint: SurfaceHint::Freeform,
        }],
        Default::default(),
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
    let mut faces = vec![[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7]];
    for i in 0..4 {
        let j = (i + 1) % 4;
        faces.extend([[i, j, i + 4], [j, j + 4, i + 4]]);
    }
    mesh(vertices, faces)
}

fn stock(blank: StockBlank) -> DexelStock {
    DexelStock::new(
        blank,
        DexelSettings {
            spacing: Some(PITCH),
            finish_tolerance: 0.02,
        },
    )
    .unwrap()
}

fn box_stock(min: Point3, max: Point3) -> DexelStock {
    stock(StockBlank::Box(Aabb3 { min, max }))
}

fn rotate(rotation: DQuat) -> Rigid<Part, Part> {
    Rigid::from_rotation_translation(rotation, Vec3::ZERO).unwrap()
}

fn apply(frame: &Rigid<Part, Part>, point: Point3) -> Point3 {
    frame.apply_point(PointIn::new(point)).into_inner()
}

fn plane(rotation: DQuat) -> PlaneChart {
    PlaneChart::new(
        Rigid::<ChartFrame, Part>::from_rotation_translation(rotation, Vec3::ZERO).unwrap(),
    )
}

fn part_scene(part: &TriMesh) -> ClearanceScene<'_> {
    let mut scene = ClearanceScene::new();
    scene.add_part("part", part, 0.0, 0.0).unwrap();
    scene
}

fn job<'a>(name: &str, chart: &'a dyn Chart, pattern: &'a dyn Pattern) -> OpInput<'a> {
    OpInput {
        op: OpId(name.into()),
        tool: ToolId("cutter".into()),
        chart,
        region: None,
        pattern,
        policy: &ChartNormal,
        projection: Default::default(),
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: 0.0,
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

fn env<'a>(bvh: &'a Bvh<'a>, scene: &'a ClearanceScene<'a>, assembly: &'a Assembly) -> PlanEnv<'a> {
    PlanEnv {
        pose_obstacles: None,
        part: bvh.mesh(),
        part_bvh: bvh,
        scene,
        assembly,
        admissible: &Admissible::All,
        tolerance: BUDGET,
        stock: None,
        cancellation: Default::default(),
        progress: None,
    }
}

fn options() -> LinkOptions {
    LinkOptions {
        stock: chipwise_camcore::link::StockOptions {
            margin: STOCK_MARGIN,
            ..Default::default()
        },
        transfers: chipwise_camcore::link::TransferOptions {
            max_stay_down_distance: Some(0.70),
            min_lift_height: 0.30,
            direct_link_max_length: 0.01,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn cutting_options() -> LinkOptions {
    let ramp_angle = 25.0_f64.to_radians();
    {
        let mut policy = options();
        policy.entry.styles = vec![
            EntryStyle::RampAlongPass { ramp_angle },
            EntryStyle::Helix {
                radius_fraction: 0.6,
                ramp_angle,
            },
            EntryStyle::RampZigzag { ramp_angle },
        ];
        policy
    }
}

fn make_path(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    stock: &DexelStock,
    options: LinkOptions,
) -> (Toolpath, LinkReport, Vec<ResolvedPass>) {
    link_path(job, env, stock, options, resolve(job, env).unwrap())
}

fn link_path(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    stock: &DexelStock,
    options: LinkOptions,
    resolved: ResolvedOperation,
) -> (Toolpath, LinkReport, Vec<ResolvedPass>) {
    let (spans, report) = StandardLinker::new(options, Some(stock))
        .link_with_report(&resolved.passes, job, env)
        .unwrap_or_else(|e| panic!("{e}"));
    (
        Toolpath {
            op: job.op.clone(),
            tool: job.tool.clone(),
            spans,
            tolerance: resolved.tolerance,
        },
        report,
        resolved.passes,
    )
}

fn movement(from: Point3, to: Point3, kind: MoveKind) -> Move {
    Move {
        curve: Curve3::line(from, to).unwrap(),
        kind,
        feed: Feed::PerMinute(250.0),
        tag: Default::default(),
    }
}

fn fixed_move(from: Point3, to: Point3, axis: Unit3, kind: MoveKind) -> Span {
    Span::ConstantAxis {
        axis,
        moves: vec![movement(from, to, kind)],
    }
}

struct Rows(Vec<Pass>);

impl Pattern for Rows {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Ok(self.0.clone())
    }
}

struct Pocket;

impl Pattern for Pocket {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let raster = ParallelLines {
            angle: 0.0,
            stepover: 0.22,
            direction: LineDirection::Zigzag,
            extend: 0.0,
        };
        let mut all = Vec::new();
        for center in [-1.8, 1.8] {
            // Deliberately emit the lower level first to exercise precedence.
            for depth in [0.20, 0.65] {
                let region = Region2::rectangle(
                    Point2::new(-2.0, center - 0.2),
                    Point2::new(2.0, center + 0.2),
                )
                .unwrap();
                let sub = PatternCtx {
                    region: Some(&region),
                    depth,
                    ..*ctx
                };
                for mut pass in raster.generate(&sub)? {
                    let Pass::Chart { info, .. } = &mut pass else {
                        unreachable!();
                    };
                    info.id = all.len() as u32;
                    all.push(pass);
                }
            }
        }
        Ok(all)
    }
}

fn rails(stock: &DexelStock, frame: &Rigid<Part, Part>, axis: Unit3) -> DexelStock {
    let preclear = flat(1.6, 5.0);
    let id = ToolId("preclear".into());
    let mut tools = ToolTable::new();
    tools.insert(id.clone(), preclear);
    let spans = [-1.8, 1.8]
        .into_iter()
        .enumerate()
        .flat_map(|(i, center)| {
            let left = apply(frame, Point3::new(-5.0, center, 0.43));
            let right = apply(frame, Point3::new(5.0, center, 0.43));
            let [from, to] = if i == 0 { [left, right] } else { [right, left] };
            let top = |tip| tip + axis.get() * 5.0;
            let mut spans = Vec::new();
            if i == 1 {
                let old = apply(frame, Point3::new(5.0, -1.8, 0.43));
                spans.push(fixed_move(top(old), top(from), axis, MoveKind::Rapid));
            }
            spans.extend([
                fixed_move(top(from), from, axis, MoveKind::Plunge),
                fixed_move(from, to, axis, MoveKind::Cut),
                fixed_move(to, top(to), axis, MoveKind::Retract),
            ]);
            spans
        })
        .collect();
    let path = Toolpath {
        op: OpId("prior pocket clearing".into()),
        tool: id,
        spans,
        tolerance: Default::default(),
    };
    let next = stock
        .commit(
            &path,
            &tools,
            CommitOptions {
                budget: BUDGET,
                ..CommitOptions::default()
            },
        )
        .unwrap();
    assert!(next.last_commit().unwrap().collisions.is_empty());
    assert!(next.last_commit().unwrap().removed_mm3 > 1.0);
    next
}

fn assert_exterior_rapids(path: &Toolpath, clearance: Clearance) {
    let mut checked = 0;
    for span in &path.spans {
        let Span::ConstantAxis { axis, moves } = span else {
            continue;
        };
        for movement in moves.iter().filter(|m| m.kind == MoveKind::Rapid) {
            let Curve3::Line { from, to } = movement.curve else {
                panic!("expected a checked straight traverse");
            };
            // An approach or withdrawal rapids along the tool axis down to
            // just above the stock. Only transfers stay on the surface.
            if (to - from).cross(axis.get()).length() <= 1e-9 * (to - from).length() {
                continue;
            }
            let margin = match clearance {
                Clearance::Plane { point, normal } => (from - point)
                    .dot(normal.get())
                    .min((to - point).dot(normal.get())),
                Clearance::Cylinder {
                    point,
                    axis,
                    radius,
                } => {
                    let project = |p: Point3| {
                        let v = p - point;
                        v - axis.get() * v.dot(axis.get())
                    };
                    closest_radius(project(from), project(to)) - radius
                }
                Clearance::Sphere { center, radius } => {
                    closest_radius(from - center, to - center) - radius
                }
            };
            assert!(
                margin >= -1e-8,
                "interior Rapid margin {margin}: {movement:?}"
            );
            checked += 1;
        }
    }
    assert!(checked > 0, "expected at least one exterior Rapid");
}

fn closest_radius(start: Vec3, finish: Vec3) -> f64 {
    let chord = finish - start;
    let length2 = chord.length_squared();
    if length2 == 0.0 {
        start.length()
    } else {
        let nearest = (-start.dot(chord) / length2).clamp(0.0, 1.0);
        (start + chord * nearest).length()
    }
}

fn cut_span(span: &Span) -> bool {
    match span {
        Span::ConstantAxis { moves, .. } => moves.iter().all(|m| m.kind == MoveKind::Cut),
        Span::Simultaneous { samples, .. } => samples.iter().all(|s| s.kind == MoveKind::Cut),
        _ => false,
    }
}

fn cuts(path: &Toolpath) -> Vec<[Point3; 2]> {
    path.spans
        .iter()
        .filter(|s| cut_span(s))
        .map(|s| [s.start_pose().unwrap().tip, s.end_pose().unwrap().tip])
        .collect()
}

fn bypass(path: &Toolpath, pick: impl Fn(Point3, Point3) -> bool) -> Toolpath {
    let cuts = path
        .spans
        .iter()
        .enumerate()
        .filter(|(_, span)| cut_span(span))
        .collect::<Vec<_>>();
    let [(left, before), (right, after)] = cuts
        .windows(2)
        .find(|pair| {
            pick(
                pair[0].1.end_pose().unwrap().tip,
                pair[1].1.start_pose().unwrap().tip,
            )
        })
        .unwrap()
    else {
        unreachable!();
    };
    let from = before.end_pose().unwrap();
    let to = after.start_pose().unwrap();
    assert!(from.axis.angle_to(&to.axis) < 1e-12);
    let mut mutant = path.clone();
    mutant.spans.splice(
        left + 1..*right,
        [fixed_move(from.tip, to.tip, from.axis, MoveKind::Link)],
    );
    mutant
}

#[test]
fn pocket_levels_and_separate_regions_are_audited_at_both_plane_orientations() {
    let mut baseline: Option<Vec<PlaneResult>> = None;
    for rotation in [DQuat::IDENTITY, DQuat::from_rotation_x(0.30)] {
        let frame = rotate(rotation);
        let chart = plane(rotation);
        let axis = frame.apply_unit(UnitIn::new(Unit3::Z)).into_inner();
        let part = box_mesh(Point3::new(-4.0, -4.0, -2.0), Point3::new(4.0, 4.0, -1.1))
            .transformed(&frame)
            .unwrap();
        let jaw = box_mesh(Point3::new(-4.0, -0.10, 1.42), Point3::new(4.0, 0.10, 3.6))
            .transformed(&frame)
            .unwrap();
        let bvh = Bvh::new(&part);
        let mut scene = part_scene(&part);
        scene
            .add_mesh(
                "bridge jaw over the stock web",
                ObstacleKind::Fixture,
                &jaw,
                0.0,
            )
            .unwrap();
        let assembly = flat(0.50, 4.0);
        let env = env(&bvh, &scene, &assembly);
        let fixed = Fixed(axis);
        let mut job = job("two multi-level pockets", &chart, &Pocket);
        job.policy = &fixed;
        let incoming = rails(
            &box_stock(Point3::new(-1.55, -4.0, -2.0), Point3::new(1.55, 4.0, 1.4)),
            &frame,
            axis,
        );
        assert!(
            incoming
                .occupied(Point3::new(0.0, 0.0, 0.4))
                .unwrap()
                .inside
        );
        let mut run = Vec::new();
        for ordering in [OrderingMode::ByDepth, OrderingMode::ByRegion] {
            let (path, report, _) = make_path(&job, &env, &incoming, {
                let mut policy = options();
                policy.schedule.ordering = ordering;
                // Adjacent rows take a 0.22 mm shift with a 0.30 mm lift and drop.
                policy.transfers.max_stay_down_distance = Some(0.9);
                policy
            });
            assert!(
                audit_with_margin(&path, &scene, &assembly, &incoming, STOCK_MARGIN).unwrap() > 0.0
            );
            assert!(
                matches!(report.clearance, Clearance::Plane { normal, .. } if normal.angle_to(&axis) < 1e-12)
            );
            let links: Vec<_> = report.pieces.iter().map(|piece| piece.incoming).collect();
            assert!(links.contains(&LinkKind::StayDown), "{links:?}");
            assert!(links.contains(&LinkKind::FullRetract), "{links:?}");
            assert_exterior_rapids(&path, report.clearance);
            let local = cuts(&path)
                .into_iter()
                .map(|ends| ends.map(|point| apply(&frame.inverse(), point)))
                .collect::<Vec<_>>();
            assert_eq!(local.len(), 8);
            if ordering == OrderingMode::ByDepth {
                assert!(local[..4].iter().all(|ends| ends[0].z > 0.6));
                assert!(local[4..].iter().all(|ends| ends[0].z < 0.3));
            } else {
                assert!(local[..4].iter().all(|ends| ends[0].y < 0.0));
                assert!(local[4..].iter().all(|ends| ends[0].y > 0.0));
                for region in local.as_chunks::<4>().0 {
                    assert!(region[..2].iter().all(|ends| ends[0].z > 0.6));
                    assert!(region[2..].iter().all(|ends| ends[0].z < 0.3));
                }

                // A shortcut across the pockets would strike the bridge jaw.
                let mutant = bypass(&path, |from, to| (from.y - to.y).abs() > 2.0);
                let error = audit(&mutant, &scene, &assembly, &incoming).unwrap_err();
                assert!(
                    error.violation == Some(audit::Violation::Scene),
                    "{error:?}"
                );
            }
            run.push((links, local));
        }
        if let Some(previous) = &baseline {
            assert_matching_plane_results(previous, &run);
        } else {
            baseline = Some(run);
        }
    }
}

type PlaneResult = (Vec<LinkKind>, Vec<[Point3; 2]>);

fn assert_matching_plane_results(a: &[PlaneResult], b: &[PlaneResult]) {
    for ((modes_a, rows_a), (modes_b, rows_b)) in a.iter().zip(b) {
        assert_eq!(modes_a, modes_b);
        for ([a, b], [c, d]) in rows_a.iter().zip(rows_b) {
            assert!(a.distance(*c) < 1e-8 && b.distance(*d) < 1e-8);
        }
    }
}

fn explicit(id: u32, depth: f64, poses: &[(Point3, Unit3)]) -> Pass {
    Pass::Poses {
        info: PassInfo::cut(id, depth),
        samples: poses
            .iter()
            .map(|&(tip, axis)| PoseSample {
                tip,
                axis,
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(250.0),
                tag: Default::default(),
                contact: None,
            })
            .collect(),
    }
}

#[test]
fn direct_link_retraces_stock_cleared_by_this_operation() {
    let part = box_mesh(Point3::new(-2.3, -1.0, -1.8), Point3::new(2.3, 1.0, -0.8));
    let scene = part_scene(&part);
    let bvh = Bvh::new(&part);
    let assembly = flat(0.50, 3.0);
    let env = env(&bvh, &scene, &assembly);
    let incoming = box_stock(Point3::new(-2.3, -1.0, -1.8), Point3::new(2.3, 1.0, 0.9));
    let chart = plane(DQuat::IDENTITY);
    let start = Point3::new(-1.2, 0.0, 0.20);
    let end = Point3::new(1.2, 0.0, 0.20);
    let forward = [(start, Unit3::Z), (end, Unit3::Z)];
    let pattern = Rows(vec![
        explicit(0, 0.20, &forward),
        explicit(1, 0.20, &forward),
    ]);
    let mut job = job("in-process cut then retrace", &chart, &pattern);
    job.policy = &chipwise_camcore::axis::SolverAxes;
    assert!(incoming.occupied(start.midpoint(end)).unwrap().inside);

    for (cap, expected) in [
        (start.distance(end), LinkKind::Direct),
        (0.70, LinkKind::MinimumLift),
    ] {
        let (path, report, _) = make_path(&job, &env, &incoming, {
            let mut policy = options();
            policy.transfers.direct_link_max_length = 3.0;
            policy.transfers.max_stay_down_distance = Some(cap);
            policy.entry.styles = vec![EntryStyle::FromOutsideStock { max_distance: 5.0 }];
            policy
        });
        assert_eq!(report.pieces[1].incoming, expected);
        let retraces = path.spans.iter().any(|span| {
            matches!(
                span,
                Span::ConstantAxis { moves, .. }
                    if moves.iter().any(|m| m.kind == MoveKind::Link
                        && m.curve.start().distance(end) < 1e-12
                        && m.curve.end().distance(start) < 1e-12)
            )
        });
        assert_eq!(retraces, expected == LinkKind::Direct);
        assert!(audit(&path, &scene, &assembly, &incoming).unwrap() > 0.0);
    }
}

#[test]
fn nearby_ramp_entry_uses_a_certified_local_transfer() {
    let part = box_mesh(Point3::new(-2.3, -1.0, -1.8), Point3::new(2.3, 1.0, -0.8));
    let scene = part_scene(&part);
    let bvh = Bvh::new(&part);
    let assembly = flat(0.50, 3.0);
    let env = env(&bvh, &scene, &assembly);
    let incoming = box_stock(Point3::new(-2.3, -1.0, -1.8), Point3::new(2.3, 1.0, 0.9));
    let chart = plane(DQuat::IDENTITY);
    let start = Point3::new(-1.2, -0.2, 0.2);
    let end = Point3::new(1.2, -0.2, 0.2);
    let offset = Vec3::Y * 0.55;
    let pattern = Rows(vec![
        explicit(0, 0.2, &[(start, Unit3::Z), (end, Unit3::Z)]),
        explicit(
            1,
            0.2,
            &[(end + offset, Unit3::Z), (start + offset, Unit3::Z)],
        ),
    ]);
    let mut job = job("short transfer to a separate ramp", &chart, &pattern);
    job.policy = &chipwise_camcore::axis::SolverAxes;
    assert!(incoming.occupied(end + offset).unwrap().inside);

    let (path, report, _) = make_path(&job, &env, &incoming, {
        let mut policy = options();
        policy.transfers.prefer_local_link = true;
        policy.stock.local_clearance = true;
        policy.transfers.max_stay_down_distance = Some(3.0);
        policy.entry.styles = vec![EntryStyle::RampAlongPass {
            ramp_angle: 25.0_f64.to_radians(),
        }];
        policy
    });
    assert_eq!(report.pieces[1].incoming, LinkKind::StayDown);
    assert!(report.pieces[1].entry.is_some());
    assert!(audit(&path, &scene, &assembly, &incoming).unwrap() > 0.0);
}

#[test]
fn cylinder_clearance_transfers_around_actual_cylinder_stock() {
    let center = Point3::ZERO;
    let stock = stock(StockBlank::Cylinder {
        start: Point3::new(-1.5, 0.0, 0.0),
        end: Point3::new(1.5, 0.0, 0.0),
        radius: 2.0,
    });
    let part = box_mesh(Point3::splat(-0.85), Point3::splat(0.85));
    let scene = part_scene(&part);
    let bvh = Bvh::new(&part);
    let assembly = flat(0.45, 3.0);
    let env = env(&bvh, &scene, &assembly);
    let radius = 1.82;
    let chart = CylinderChart::with_seam(center, Unit3::X, radius, Unit3::Y).unwrap();
    let mut passes = Vec::new();
    for (i, angle) in [-2.0, 2.0].into_iter().enumerate() {
        let points = vec![Point2::new(-1.0, angle), Point2::new(0.9, angle)];
        passes.push(Pass::chart_polyline(
            PassInfo::cut(i as u32, 0.0),
            Polyline2::new(points).unwrap(),
        ));
    }
    // Use continuous, unwrapped chart coordinates around a complete ring.
    let circumference = std::f64::consts::TAU * radius;
    passes.push(Pass::chart_polyline(
        PassInfo::cut(2, 0.0),
        Polyline2::new(vec![
            Point2::new(0.35, 0.0),
            Point2::new(0.35, circumference),
        ])
        .unwrap(),
    ));
    let rows = Rows(passes);
    let job = job("cylinder axial rows and ring", &chart, &rows);
    let (path, report, pieces) = make_path(&job, &env, &stock, cutting_options());
    assert!(audit(&path, &scene, &assembly, &stock).unwrap() > 0.0);
    let ring: Vec<_> = pieces
        .iter()
        .filter(|piece| piece.info.id == 2)
        .flat_map(|piece| &piece.samples)
        .collect();
    assert!(ring.len() > 8);
    assert!(ring.first().unwrap().tip.distance(ring.last().unwrap().tip) < 1e-6);
    assert!(ring.iter().all(|sample| (sample.tip.x - 0.35).abs() < 1e-8));
    assert!(
        matches!(report.clearance, Clearance::Cylinder { axis, radius, .. } if axis.angle_to(&Unit3::X).min(axis.angle_to(&Unit3::NEG_X)) < 1e-12 && radius > 2.0)
    );
    assert_exterior_rapids(&path, report.clearance);
    let mut requests = 0;
    for span in &path.spans {
        if let Span::Reposition {
            from,
            to,
            via:
                Clearance::Cylinder {
                    point,
                    axis,
                    radius,
                },
            reason,
        } = span
        {
            assert!(matches!(
                reason,
                RepositionReason::OrientationChange | RepositionReason::BetweenPasses
            ));
            // A change of angle turns the tool about the bar, tip and axis
            // together, at one radius (#340): nothing on that arc is
            // closer to the axis than its ends.
            let offset = |tip: Point3| {
                let delta = tip - *point;
                delta - axis.get() * delta.dot(axis.get())
            };
            if *reason == RepositionReason::OrientationChange && from.tip != to.tip {
                let (a, b) = (offset(from.tip), offset(to.tip));
                assert!((a.length() - b.length()).abs() < 1e-9, "{span:?}");
                assert!(
                    a.length() + 1e-8 >= *radius,
                    "turn inside clearance: {span:?}"
                );
                requests += 1;
                continue;
            }
            for i in 0..=32 {
                let delta = from.tip.lerp(to.tip, f64::from(i) / 32.0) - *point;
                let radial = delta - axis.get() * delta.dot(axis.get());
                assert!(
                    radial.length() + 1e-8 >= *radius,
                    "radial chord too close: {span:?}"
                );
            }
            requests += 1;
        }
    }
    assert!(requests > 0);
}

struct CornerTilt;

impl AxisPolicy for CornerTilt {
    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        let lean = Vec3::Y * (0.08 * (at.guide.x + at.guide.y));
        let axis = Unit3::new(Vec3::Z + at.feed_direction.get() * 0.50 + lean).unwrap();
        AxisRequest::new(axis, AxisFreedom::Exact)
    }
}

#[test]
fn simultaneous_axis_corner_uses_a_clear_in_place_pivot() {
    axis_corner(false, LinkKind::Pivot);
}

#[test]
fn simultaneous_axis_corner_retracts_when_a_fixture_blocks_the_pivot() {
    axis_corner(true, LinkKind::FullRetract);
}

fn axis_corner(blocked: bool, expected: LinkKind) {
    let part = box_mesh(Point3::new(-2.3, -2.3, -1.7), Point3::new(2.3, 2.3, -0.7));
    let fixture = box_mesh(Point3::new(0.40, 0.40, 1.95), Point3::new(0.60, 0.60, 2.10));
    let mut scene = part_scene(&part);
    if blocked {
        scene
            .add_mesh(
                "jaw obstructing the middle of the pivot",
                ObstacleKind::Fixture,
                &fixture,
                0.0,
            )
            .unwrap();
    }
    let bvh = Bvh::new(&part);
    let assembly = flat(0.42, 3.0);
    let env = env(&bvh, &scene, &assembly);
    let blank = box_stock(
        Point3::new(-1.38, -1.38, -1.7),
        Point3::new(1.38, 1.38, 0.60),
    );
    let stock = preclear_corner(&blank);
    let chart = plane(DQuat::IDENTITY);
    let trace = TraceCurve::new(
        Polyline2::new(vec![
            Point2::new(-1.8, 0.0),
            Point2::ZERO,
            Point2::new(0.0, 1.8),
        ])
        .unwrap(),
        0.28,
    );
    let mut job = job("one-sided lean about a corner", &chart, &trace);
    job.policy = &CornerTilt;
    let (path, report, pieces) = make_path(&job, &env, &stock, cutting_options());
    assert!(audit(&path, &scene, &assembly, &stock).unwrap() > 0.0);
    assert!(matches!(report.clearance, Clearance::Sphere { .. }));
    let corner = pieces
        .windows(2)
        .position(|pair| {
            pair[0].split_after == Some(SplitReason::AxisCorner)
                && pair[1].split_before == Some(SplitReason::AxisCorner)
        })
        .expect("corner splits into two retained pieces");
    assert_eq!(report.pieces[corner + 1].incoming, expected, "{report:?}");

    // Certify that the narrowly located jaw blocks only the interpolated
    // orientation, while both cutting legs independently pass resolution.
    let before = pieces[corner].samples.last().unwrap();
    let after = &pieces[corner + 1].samples[0];
    let motion = LinearMove::new(
        ToolPose {
            tip: before.tip,
            axis: before.axis,
        },
        ToolPose {
            tip: after.tip,
            axis: after.axis,
        },
        &assembly,
    )
    .unwrap();
    let status = swept_clearance(&scene, &assembly, &motion, SweepOptions::default())
        .unwrap()
        .status;
    if blocked {
        assert!(
            matches!(status, SweepStatus::Violation { .. }),
            "{status:?}"
        );
        assert!(path.spans.iter().any(|span| matches!(
            span,
            Span::Reposition {
                reason: RepositionReason::OrientationChange,
                via: Clearance::Sphere { .. },
                ..
            }
        )));
    } else {
        assert!(matches!(status, SweepStatus::Clear));
    }
}

fn preclear_corner(stock: &DexelStock) -> DexelStock {
    let tool = ToolId("prior corner relief".into());
    let mut tools = ToolTable::new();
    tools.insert(tool.clone(), flat(1.7, 3.0));
    let low = Point3::new(0.0, 0.0, 0.0);
    let high = low + Vec3::Z * 1.0;
    let path = Toolpath {
        op: OpId("clear corner above both cutting legs".into()),
        tool,
        spans: vec![
            fixed_move(high, low, Unit3::Z, MoveKind::Plunge),
            fixed_move(low, high, Unit3::Z, MoveKind::Retract),
        ],
        tolerance: Default::default(),
    };
    let stock = stock
        .commit(
            &path,
            &tools,
            CommitOptions {
                budget: BUDGET,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(stock.last_commit().unwrap().collisions.is_empty());
    stock
}

#[test]
fn simultaneous_passes_request_spherical_clearance_between_orientations() {
    let part = box_mesh(Point3::new(-1.8, -1.8, -1.8), Point3::new(1.8, 1.8, -0.6));
    let scene = part_scene(&part);
    let bvh = Bvh::new(&part);
    let cutter = flat(0.4, 3.0);
    let env = env(&bvh, &scene, &cutter);
    let stock = box_stock(Point3::new(-2.0, -0.45, -2.0), Point3::new(2.0, 0.45, 1.10));
    let chart = plane(DQuat::IDENTITY);
    let tilted = |x, y| Unit3::new(Vec3::new(x, y, 1.0)).unwrap();
    let pattern = Rows(vec![
        explicit(
            0,
            0.8,
            &[
                (Point3::new(-1.5, -0.8, 0.8), tilted(0.1, -0.1)),
                (Point3::new(-1.5, 0.8, 0.8), tilted(0.2, 0.2)),
            ],
        ),
        explicit(
            1,
            0.8,
            &[
                (Point3::new(1.5, 0.8, 0.8), tilted(-0.15, 0.15)),
                (Point3::new(1.5, -0.8, 0.8), tilted(-0.25, -0.15)),
            ],
        ),
    ]);
    let mut job = job("simultaneous orientation transfer", &chart, &pattern);
    job.policy = &chipwise_camcore::axis::SolverAxes;
    let (path, report, _) = make_path(&job, &env, &stock, {
        let mut policy = cutting_options();
        policy.transfers.max_stay_down_distance = Some(0.0);
        policy.transfers.direct_link_max_length = 0.0;
        policy
    });
    assert!(audit(&path, &scene, &cutter, &stock).unwrap() > 0.0);
    assert!(matches!(report.clearance, Clearance::Sphere { .. }));
    assert!(
        report
            .pieces
            .iter()
            .any(|piece| piece.incoming == LinkKind::FullRetract)
    );
    assert!(path.spans.iter().any(|span| matches!(
        span,
        Span::Simultaneous { samples, .. }
            if samples[0].kind == MoveKind::Cut && samples[0].axis != samples[1].axis
    )));
    assert_exterior_rapids(&path, report.clearance);
    let mut requests = 0;
    for span in &path.spans {
        if let Span::Reposition {
            from,
            to,
            via: Clearance::Sphere { center, radius },
            reason,
        } = span
        {
            assert!(matches!(
                reason,
                RepositionReason::OrientationChange | RepositionReason::BetweenPasses
            ));
            for i in 0..=32 {
                let tip = from.tip.lerp(to.tip, f64::from(i) / 32.0);
                assert!(tip.distance(*center) + 1e-8 >= *radius, "{span:?}");
            }
            requests += 1;
        }
    }
    assert!(requests > 0);
}

fn mold() -> TriMesh {
    let mut json = Vec::new();
    GzDecoder::new(
        include_bytes!("../../chipwise-geom/tests/fixtures/mesh/mold.json.gz").as_slice(),
    )
    .read_to_end(&mut json)
    .unwrap();
    serde_json::from_slice(&json).unwrap()
}

struct SampledRaster;

impl Pattern for SampledRaster {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let raster = ParallelLines {
            angle: 0.0,
            stepover: 1.0,
            direction: LineDirection::Zigzag,
            extend: 0.0,
        };
        let passes = raster.generate(ctx)?;
        Ok(passes
            .into_iter()
            .map(|pass| {
                let Pass::Chart { info, path, .. } = pass else {
                    unreachable!();
                };
                let segment = path.segments[0];
                let points = (0..=12)
                    .map(|i| segment.from().lerp(segment.to(), f64::from(i) / 12.0))
                    .collect();
                Pass::chart_polyline(info, Polyline2::new(points).unwrap())
            })
            .collect())
    }
}

#[test]
fn mold_contact_trim_leaves_uncut_stock_in_the_gap() {
    let original = mold();
    for rotation in [DQuat::IDENTITY, DQuat::from_rotation_x(0.20)] {
        let frame = rotate(rotation);
        let part = original.transformed(&frame).unwrap();
        let scene = part_scene(&part);
        let bvh = Bvh::new(&part);
        let cutter = flat(0.40, 3.5);
        let env = env(&bvh, &scene, &cutter);
        let chart = plane(rotation);
        let raster = ParallelLines {
            angle: 0.0,
            stepover: 0.45,
            direction: LineDirection::Zigzag,
            extend: 0.0,
        };
        let window = Region2::rectangle(Point2::new(-42.0, -0.8), Point2::new(-38.5, 0.8)).unwrap();
        let mut job = job("mold surface transition with uncut stock", &chart, &raster);
        job.depth = 30.5;
        job.region = Some(&window);
        job.collision_response = CollisionResponse::Trim;
        // StockBlank boxes are axis-aligned. This box encloses the rotated
        // local machining blank and keeps the witness inside modeled material.
        let blank = stock(StockBlank::Box(
            box_mesh(
                Point3::new(-42.5, -1.2, 29.8),
                Point3::new(-38.0, 1.2, 31.4),
            )
            .transformed(&frame)
            .unwrap()
            .bounds(),
        ));
        // An off-window stock view runs the exact same part queries and establishes
        // that the low connector is admissible in the absence of machining stock.
        let air = box_stock(Point3::new(-15.0, 9.0, 0.0), Point3::new(-14.6, 9.4, 0.4));
        let options = {
            let mut policy = cutting_options();
            policy.transfers.max_stay_down_distance = Some(2.0);
            policy.transfers.direct_link_max_length = 2.0;
            policy
        };
        let resolved = resolve(&job, &env).unwrap();
        let (_, in_air) = StandardLinker::new(options.clone(), Some(&air))
            .link_with_report(&resolved.passes, &job, &env)
            .unwrap();
        let (path, report, pieces) = link_path(&job, &env, &blank, options, resolved);
        assert!(audit(&path, &scene, &cutter, &blank).unwrap() > 0.0);
        let gap = pieces
        .windows(2)
        .enumerate()
        .position(|(i, pair)| {
            pair[0].info.id == pair[1].info.id
                && matches!(pair[0].split_after,
                    Some(SplitReason::ContactTransition { .. } | SplitReason::ContactUnresolved))
                && in_air.pieces[i + 1].incoming == LinkKind::Direct
                && !matches!(report.pieces[i + 1].incoming, LinkKind::Direct | LinkKind::StayDown)
        })
        .expect("an otherwise clear Direct link across the mold contact break must be rejected with solid stock");
        let from = pieces[gap].samples.last().unwrap().tip;
        let to = pieces[gap + 1].samples[0].tip;
        assert!(from.distance(to) > 1e-6);
        let witness = from.midpoint(to) + (rotation * Vec3::Z) * 0.22;
        assert!(blank.occupied(witness).unwrap().inside);
        let shortcut = bypass(&path, |a, b| {
            a.distance(from) < 1e-8 && b.distance(to) < 1e-8
        });
        let error = audit(&shortcut, &scene, &cutter, &blank).unwrap_err();
        assert_eq!(
            error.violation,
            Some(audit::Violation::StockContact(MoveKind::Link)),
            "{}",
            error.reason
        );
    }
}

#[test]
fn mold_fixture_trim_prevents_low_transfer_through_the_jaw() {
    let original = mold();
    for rotation in [DQuat::IDENTITY, DQuat::from_rotation_x(0.20)] {
        let frame = rotate(rotation);
        let part = original.transformed(&frame).unwrap();
        let chart = plane(rotation);
        let fixture = box_mesh(
            Point3::new(37.7, 25.7, 35.38),
            Point3::new(38.3, 26.3, 36.10),
        )
        .transformed(&frame)
        .unwrap();
        let mut scene = part_scene(&part);
        scene
            .add_mesh(
                "fixture crossing the middle row",
                ObstacleKind::Fixture,
                &fixture,
                0.0,
            )
            .unwrap();
        let bvh = Bvh::new(&part);
        let cutter = flat(0.40, 3.5);
        let env = env(&bvh, &scene, &cutter);
        let window = Region2::rectangle(Point2::new(36.5, 24.7), Point2::new(39.5, 27.3)).unwrap();
        let mut job = job("mold fixture Trim window", &chart, &SampledRaster);
        job.depth = 33.0;
        job.region = Some(&window);
        job.collision_response = CollisionResponse::Trim;
        let blank = stock(StockBlank::Cylinder {
            start: apply(&frame, Point3::new(38.0, 26.0, 34.75)),
            end: apply(&frame, Point3::new(38.0, 26.0, 35.37)),
            radius: 2.5,
        });

        let (path, report, pieces) = make_path(&job, &env, &blank, {
            let mut policy = cutting_options();
            policy.transfers.max_stay_down_distance = Some(4.0);
            policy.transfers.direct_link_max_length = 4.0;
            policy
        });
        assert!(audit(&path, &scene, &cutter, &blank).unwrap() > 0.0);
        let gap = pieces
            .windows(2)
            .position(|pair| {
                pair[0].info.id == pair[1].info.id
                    && matches!(
                        pair[0].split_after,
                        Some(SplitReason::PoseCollision | SplitReason::SweepCollision)
                    )
            })
            .expect("fixture must produce a Trim gap in a single row");
        assert!(!matches!(
            report.pieces[gap + 1].incoming,
            LinkKind::Direct | LinkKind::StayDown
        ));
        let from = pieces[gap].samples.last().unwrap().tip;
        let to = pieces[gap + 1].samples[0].tip;
        let mutant = bypass(&path, |a, b| {
            a.distance(from) < 1e-8 && b.distance(to) < 1e-8
        });
        let error = audit(&mutant, &scene, &cutter, &blank).unwrap_err();
        assert!(
            error.violation == Some(audit::Violation::Scene),
            "{error:?}"
        );
        assert!(error.span > 0);
        assert_eq!(error.item, 0);
    }
}

#[test]
fn audit_catches_a_skipped_fixture_sweep_between_clear_poses() {
    let part = box_mesh(Point3::new(-2.0, -2.0, -2.0), Point3::new(2.0, 2.0, -1.1));
    let fixture = box_mesh(Point3::new(-0.15, -0.5, 0.15), Point3::new(0.15, 0.5, 0.5));
    let mut scene = part_scene(&part);
    scene
        .add_mesh("vise jaw", ObstacleKind::Fixture, &fixture, 0.0)
        .unwrap();
    let stock = box_stock(Point3::splat(-2.0), Point3::new(2.0, 2.0, -0.5));
    let assembly = flat(0.45, 2.0);
    let start = Point3::new(-1.0, 0.0, 0.0);
    let end = Point3::new(1.0, 0.0, 0.0);
    let lift = Vec3::Z * 0.9;
    let path = Toolpath {
        op: OpId("skip sweep mutation".into()),
        tool: ToolId("cutter".into()),
        spans: vec![
            fixed_move(start, start + lift, Unit3::Z, MoveKind::Retract),
            fixed_move(start + lift, end + lift, Unit3::Z, MoveKind::Link),
            fixed_move(end + lift, end, Unit3::Z, MoveKind::Link),
        ],
        tolerance: Default::default(),
    };
    audit(&path, &scene, &assembly, &stock).unwrap();
    let mutant = Toolpath {
        spans: vec![fixed_move(start, end, Unit3::Z, MoveKind::Link)],
        ..path
    };
    let failure = audit(&mutant, &scene, &assembly, &stock).unwrap_err();
    assert!(
        failure.violation == Some(audit::Violation::Scene),
        "{failure:?}"
    );
}

#[test]
#[ignore = "measures the shared resolver and StandardLinker on the mold window"]
fn link_mold_window_timing() {
    let original = mold();
    let window = Region2::rectangle(Point2::new(35.0, 23.0), Point2::new(41.0, 29.0)).unwrap();
    let assembly = assembly(CutterShape::Ball { diameter: 6.0 }, 6.0, 40.0);
    let pattern = ParallelLines {
        angle: 0.0,
        stepover: 0.5,
        direction: LineDirection::Zigzag,
        extend: 0.0,
    };
    let pool = ThreadPoolBuilder::new().num_threads(4).build().unwrap();
    let tilt = DQuat::from_axis_angle(Vec3::new(1.0, 2.0, -0.5).normalize(), 30_f64.to_radians());
    // Tilt the chart around the window center at the mold top so the
    // inclined approach still targets the same patch on the upright mold.
    let pivot = Vec3::new(38.0, 26.0, original.bounds().max.z);
    for (name, mold_rotation, chart_rotation, translation) in [
        ("up", DQuat::IDENTITY, DQuat::IDENTITY, Vec3::ZERO),
        ("tilted", tilt, tilt, Vec3::ZERO),
        ("tilted-chart", DQuat::IDENTITY, tilt, pivot - tilt * pivot),
    ] {
        let part = original.transformed(&rotate(mold_rotation)).unwrap();
        let bvh = Bvh::new(&part);
        let scene = part_scene(&part);
        let mut env = env(&bvh, &scene, &assembly);
        env.tolerance = chipwise_geom::tolerance::ToleranceBudget::finishing();
        let chart = PlaneChart::new(
            Rigid::<ChartFrame, Part>::from_rotation_translation(chart_rotation, translation)
                .unwrap(),
        );
        let mut job = job("mold window timing", &chart, &pattern);
        job.region = Some(&window);
        job.collision_response = CollisionResponse::Trim;
        job.depth = original.bounds().min.z - 0.5;
        job.clearance_margin = 3.0;
        pool.install(|| {
            let started = Instant::now();
            let work = resolve(&job, &env).unwrap();
            let resolve_time = started.elapsed();
            let started = Instant::now();
            let result = StandardLinker::new(LinkOptions::default(), None).link_with_report(&work.passes, &job, &env);
            let link_time = started.elapsed();
            let percent = 100.0 * link_time.as_secs_f64() / (link_time + resolve_time).as_secs_f64();
            match result {
                Ok((spans, report)) => eprintln!(
                    "mold {name}: {} pieces, {} spans, {} swept queries, resolve {resolve_time:?}, link {link_time:?} ({percent:.2}%)",
                    work.passes.len(), spans.len(), report.swept_queries,
                ),
                Err(error) => panic!(
                    "mold {name}: {} pieces, resolve {resolve_time:?}, link {link_time:?} ({percent:.2}%) {error}",
                    work.passes.len(),
                ),
            }
        });
    }
}

#[path = "link/prepared.rs"]
mod prepared;

/// Rows at two angles around a bar, cut by a tool on a long shank: the
/// change of angle turns the tool about the bar at the first clearance
/// rung, pointing away from the axis all the way round, instead of
/// climbing until a ball of twice the tool's reach clears the stock (#340).
#[test]
fn a_turn_about_the_bar_stays_at_the_first_clearance_rung() {
    let stock = stock(StockBlank::Cylinder {
        start: Point3::new(-1.5, 0.0, 0.0),
        end: Point3::new(1.5, 0.0, 0.0),
        radius: 2.0,
    });
    let part = box_mesh(Point3::splat(-0.85), Point3::splat(0.85));
    let scene = part_scene(&part);
    let bvh = Bvh::new(&part);
    let long = Assembly::new(
        Cutter::new(CutterShape::Flat { diameter: 0.45 }, 3.0).unwrap(),
        AssemblyGeometry {
            stickout: 20.0,
            shank_diameter: 0.45,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let env = env(&bvh, &scene, &long);
    let radius = 1.82;
    let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, radius, Unit3::Y).unwrap();
    let passes = [-2.0, 2.0]
        .into_iter()
        .enumerate()
        .map(|(i, angle)| {
            Pass::chart_polyline(
                PassInfo::cut(i as u32, 0.0),
                Polyline2::new(vec![Point2::new(-1.0, angle), Point2::new(0.9, angle)]).unwrap(),
            )
        })
        .collect();
    let rows = Rows(passes);
    let job = job("two rows round a bar", &chart, &rows);
    let options = cutting_options();
    let retract = options.clearance.retract_distance;
    let (path, report, _) = make_path(&job, &env, &stock, options);
    assert!(audit(&path, &scene, &long, &stock).unwrap() > 0.0);
    let Clearance::Cylinder {
        radius: surface, ..
    } = report.clearance
    else {
        panic!("{:?}", report.clearance)
    };
    let radial = |pose: &chipwise_toolpath::Pose| {
        let out = Vec3::new(0.0, pose.tip.y, pose.tip.z);
        (out.length(), pose.axis.get().dot(out.normalize()))
    };
    let mut turns = 0;
    for span in &path.spans {
        if let Span::Reposition {
            from,
            to,
            via: Clearance::Cylinder { radius: via, .. },
            reason: RepositionReason::OrientationChange,
        } = span
        {
            // The first rung of the ladder, not twice the tool's 20 mm reach.
            assert!(*via <= surface + retract + 1e-6, "{via} {span:?}");
            let ((r0, c0), (r1, c1)) = (radial(from), radial(to));
            assert!(c0 > 1.0 - 1e-9 && c1 > 1.0 - 1e-9, "{span:?}");
            assert!((r0 - r1).abs() < 1e-9 && r0 <= via + 1e-6, "{r0} {r1}");
            turns += 1;
        }
    }
    assert_eq!(turns, 1);
}

/// The automatic cylinder about a rotary chart holds round stock within
/// the farther end of the blank's axis from the chart's axis plus the
/// blank's radius, not the corners of the stock's box (#529), whichever way
/// the linker reads the stock: the incoming snapshot, local stock or
/// scoped local clearance. Blanks along, beside, across and skew to the
/// chart's axis; a box blank, with no round proof, keeps its corners, while
/// a cross bar keeps its round bound even when its corners are closer.
#[test]
fn automatic_cylinder_clearance_holds_round_stock_by_its_axis() {
    let part = box_mesh(Point3::splat(-0.85), Point3::splat(0.85));
    let scene = part_scene(&part);
    let bvh = Bvh::new(&part);
    let assembly = flat(0.45, 3.0);
    let env = env(&bvh, &scene, &assembly);
    let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, 1.82, Unit3::Y).unwrap();
    let rows = Rows(
        [-2.0, 2.0]
            .into_iter()
            .enumerate()
            .map(|(i, angle)| {
                Pass::chart_polyline(
                    PassInfo::cut(i as u32, 0.0),
                    Polyline2::new(vec![Point2::new(-1.0, angle), Point2::new(0.9, angle)])
                        .unwrap(),
                )
            })
            .collect(),
    );
    let job = job("rows round a blank", &chart, &rows);
    let margin = cutting_options().clearance.safe_distance
        + STOCK_MARGIN
        + job.clearance_margin
        + job.allowance
        + BUDGET.total();
    // Distance from the chart's axis.
    let reach = |p: Point3| p.y.hypot(p.z);
    let round = |start: Point3, end: Point3, radius: f64| {
        let blank = StockBlank::Cylinder { start, end, radius };
        (blank, reach(start).max(reach(end)) + radius, true)
    };
    let p = Point3::new;
    let cases = [
        round(p(-1.5, 0.0, 0.0), p(1.5, 0.0, 0.0), 2.0),
        round(p(-1.5, 0.3, 0.0), p(1.5, 0.3, 0.0), 2.0),
        round(p(-1.5, -0.2, 0.0), p(1.5, 0.2, 0.0), 2.0),
        round(p(-1.5, -0.2, 0.25), p(1.5, 0.2, 0.25), 2.0),
        (
            StockBlank::Box(Aabb3 {
                min: p(-1.5, -2.0, -2.0),
                max: p(1.5, 2.0, 2.0),
            }),
            8.0_f64.sqrt(),
            false,
        ),
        // The same cross bar at two clock angles. The box corners can
        // move inside the round bound but the physical envelope is fixed.
        (
            StockBlank::Cylinder {
                start: -Point3::Y * 3.,
                end: Point3::Y * 3.,
                radius: 0.5,
            },
            3.5,
            false,
        ),
        {
            let end = p(0., 12., 5.) * (3. / 13.);
            (
                StockBlank::Cylinder {
                    start: -end,
                    end,
                    radius: 0.5,
                },
                3.5,
                false,
            )
        },
    ];
    let mut cross_bar = None;
    for (blank, expected, tighter) in cases {
        if matches!(blank, StockBlank::Cylinder { .. }) && !tighter {
            // Compare the *same* solid without resampling on a different
            // dexel lattice. Changing coordinates must preserve its radius.
            let analytic = chipwise_stockview::AnalyticStock::new(blank, BUDGET.total()).unwrap();
            let resolved = resolve(&job, &env).unwrap();
            let (_, report) = StandardLinker::new(cutting_options(), Some(&analytic))
                .link_with_report(&resolved.passes, &job, &env)
                .unwrap();
            let Clearance::Cylinder { radius, .. } = report.clearance else {
                panic!()
            };
            let held = radius - margin;
            let reference = *cross_bar.get_or_insert(held);
            assert!(held >= expected - 1e-9, "{blank:?}: {held} < {expected}");
            assert!(
                (held - reference).abs() <= 1e-9,
                "{blank:?}: {held} vs {reference}"
            );
        }
        let stock = stock(blank);
        let bounds = stock.material_bounds().unwrap();
        let corners = [bounds.min.y, bounds.max.y]
            .into_iter()
            .flat_map(|y| [bounds.min.z, bounds.max.z].map(|z| y.hypot(z)))
            .fold(0.0, f64::max);
        let scoped = {
            let mut options = cutting_options();
            options.stock.local_clearance = true;
            StandardLinker::new(options, Some(&stock))
        };
        let incoming = StandardLinker::new(cutting_options(), Some(&stock));
        for linker in [incoming.with_local_stock(), incoming, scoped] {
            let resolved = resolve(&job, &env).unwrap();
            let (spans, report) = linker
                .link_with_report(&resolved.passes, &job, &env)
                .unwrap_or_else(|e| panic!("{blank:?}: {e}"));
            let Clearance::Cylinder {
                point,
                axis,
                radius,
            } = report.clearance
            else {
                panic!("{:?}", report.clearance)
            };
            assert!(point.length() < 1e-9 && axis.get().x.abs() > 1.0 - 1e-12);
            let held = radius - margin;
            // Holds the blank, and within the sampled model's slack of it.
            assert!(held >= expected - 1e-9, "{blank:?}: {held} < {expected}");
            assert!(
                held <= expected + 2.0 * PITCH,
                "{blank:?}: {held} > {expected}"
            );
            if matches!(blank, StockBlank::Cylinder { .. }) {
                // A newly sampled dexel lattice has its own error bound.
                // The automatic surface must include its full allowance.
                let required = expected + 2.0 * stock.sampling_error();
                assert!(
                    (held - required).abs() <= 1e-9,
                    "{blank:?}: {held} vs {required}"
                );
            }
            if tighter {
                assert!(
                    held < corners - 0.5,
                    "{blank:?}: {held} vs corners {corners}"
                );
            }
            let path = Toolpath {
                op: job.op.clone(),
                tool: job.tool.clone(),
                spans,
                tolerance: resolved.tolerance,
            };
            // Replayed moves stay clear; the rows miss the bar across the
            // axis, so removal is not asked for.
            audit(&path, &scene, &assembly, &stock)
                .unwrap_or_else(|failure| panic!("{blank:?}: {failure:?}"));
        }
    }
}
