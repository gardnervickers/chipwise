//! Exercise the public finishing patterns through the production planning chain.

use std::{collections::BTreeMap, f64::consts::TAU, time::Instant};

use chipwise_camcheck::{
    Case, Fixture, Operation, RunOptions, ToolDefinition, cases,
    cusp::{CuspSpec, CuspTarget},
    run_case,
};
use chipwise_camcore::{
    axis::{AxisPolicy, Fixed, LeadLean, MachineAdmissible},
    chart::{Chart, PlaneChart},
    link::{EntryStyle, LinkOptions, OrderingMode},
    pattern::{Pass, PassInfo, Pattern, PatternCtx, TraceCurve},
    pipeline::{
        CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanOptions, PlanStats, Projection,
        ResolvedOperation, SplitReason, resolve_with_stats,
    },
    select::{Avoid, AvoidGeometry, Boundary, BoundaryGeometry, Selection, ToolContainment},
};
use chipwise_chain::{PlanInput, draft_and_link};
use chipwise_contact::ClearanceScene;
use chipwise_dexel::stock::StockShape;
use chipwise_gate::{GateRun, Slice, Stage};
use chipwise_geom::{
    Aabb2, Aabb3, Bvh, Curve3, FaceId, FaceInfo, MeshBuildOptions, Part, Point2, Point3, PointIn,
    Polyline2, Polyline3, Rigid, SurfaceHint, TriMesh, Unit3, Vec3,
    glam::DQuat,
    plane2d::Region2,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use chipwise_kinematics::{Setup, profiles};
use chipwise_ops_surface::{
    parallel::{CuttingDirection, ParallelFinish},
    waterline::Waterline,
};
use chipwise_stockview::{AnalyticStock, StockBlank};
use chipwise_toolpath::{Feed, Move, MoveKind, OpId, PoseSample, Span, ToolId, Toolpath};
use chipwise_tools::{Geometry, Tool, ToolKind};

mod scallop;

const SPACING: f64 = 0.045;
const FEED: f64 = 180.0;
const BALL_RADIUS: f64 = 0.45;
const SPHERE_RADIUS: f64 = 3.0;
const SPHERE_CENTER: Point3 = Point3::new(0.0, 0.0, -2.0);
const DOME_FACE: &str = "near-apex";
const STEPOVER: f64 = 0.42;
const DOME_ANALYTIC_ANGLE_TOLERANCE: f64 = 0.045;

fn dome(kind: ToolKind) -> Case {
    dome_with_cap_hint(
        kind,
        SurfaceHint::Sphere {
            center: SPHERE_CENTER,
            radius_mm: SPHERE_RADIUS,
        },
    )
}

fn dome_with_cap_hint(kind: ToolKind, cap_hint: SurfaceHint) -> Case {
    // A compact sphere cap with a closed cylindrical skirt. Scope the
    // leftover gate to the center so that steeper fringe cuts can be tested
    // independently from coverage at the chart boundary.
    const SIDES: usize = 72;
    const RINGS: usize = 16;
    const RIM: f64 = 1.94;
    const BASE: f64 = -0.35;
    let apex = Point3::new(0.0, 0.0, sphere_z(0.0));
    let mut vertices = vec![apex];
    for ring in 1..=RINGS {
        let r = RIM * ring as f64 / RINGS as f64;
        for i in 0..SIDES {
            let (sin, cos) = (TAU * i as f64 / SIDES as f64).sin_cos();
            vertices.push(Point3::new(r * cos, r * sin, sphere_z(r)));
        }
    }
    let bottom_ring = vertices.len() as u32;
    for i in 0..SIDES {
        let (sin, cos) = (TAU * i as f64 / SIDES as f64).sin_cos();
        vertices.push(Point3::new(RIM * cos, RIM * sin, BASE));
    }
    let bottom_center = vertices.len() as u32;
    vertices.push(Point3::new(0.0, 0.0, BASE));
    let index = |ring: usize, i: usize| (1 + (ring - 1) * SIDES + i % SIDES) as u32;
    let mut triangles = Vec::new();
    let mut face_of = Vec::new();
    let mut triangle = |vertices, face| {
        triangles.push(vertices);
        face_of.push(FaceId(face));
    };
    for i in 0..SIDES {
        triangle([0, index(1, i), index(1, i + 1)], 1);
        for ring in 1..RINGS {
            let a = index(ring, i);
            let b = index(ring + 1, i);
            let c = index(ring + 1, i + 1);
            let d = index(ring, i + 1);
            let face = if ring < 8 { 1 } else { 2 };
            triangle([a, b, c], face);
            triangle([a, c, d], face);
        }
        let a = bottom_ring + i as u32;
        let b = bottom_ring + ((i + 1) % SIDES) as u32;
        triangle([a, b, index(RINGS, i + 1)], 3);
        triangle([a, index(RINGS, i + 1), index(RINGS, i)], 3);
        triangle([bottom_center, b, a], 4);
    }
    let mesh = TriMesh::new(
        vertices,
        triangles,
        face_of,
        [
            cap_hint,
            cap_hint,
            SurfaceHint::Freeform,
            SurfaceHint::Freeform,
        ]
        .into_iter()
        .enumerate()
        .map(|(index, hint)| FaceInfo {
            id: FaceId(index as u32 + 1),
            hint,
        })
        .collect(),
        MeshBuildOptions::default(),
    )
    .unwrap();
    assert!(mesh.is_closed());
    let mut case = Case::from_mesh(
        "wp26/dome",
        "Spherical finishing dome",
        mesh,
        StockShape::Cylinder {
            start: [0.0, 0.0, BASE],
            end: [0.0, 0.0, 1.10],
            radius: RIM + 0.02,
        },
    );
    case.tolerance_mm = 0.045;
    case.face_sets.insert(DOME_FACE.into(), [FaceId(1)].into());
    case.tools.push(finishing_tool(kind));
    case
}

fn finishing_tool(kind: ToolKind) -> ToolDefinition {
    ToolDefinition {
        definition: Tool {
            id: "finish".into(),
            kind,
            geometry: Geometry {
                diameter: Some(2.0 * BALL_RADIUS),
                shank_diameter: Some(2.0 * BALL_RADIUS),
                flute_length: Some(2.4),
                corner_radius: Some(0.17),
                ..Geometry::default()
            },
            stickout: Some(3.4),
            ..Tool::default()
        },
        holder: None,
        tool_number: 1,
    }
}

fn sphere_z(radius: f64) -> f64 {
    SPHERE_CENTER.z + (SPHERE_RADIUS.powi(2) - radius.powi(2)).sqrt()
}

fn coupon(id: &str) -> Case {
    let mut case = cases().into_iter().find(|case| case.id == id).unwrap();
    case.operations.clear();
    case.mutations.clear();
    case
}

fn chart(rotation: DQuat, limit: f64) -> PlaneChart {
    PlaneChart::new(Rigid::from_rotation_translation(rotation, Vec3::ZERO).unwrap())
        .with_domain(Aabb2 {
            min: Point2::splat(-limit),
            max: Point2::splat(limit),
        })
        .unwrap()
}

fn rotation() -> Rigid<Part, Part> {
    Rigid::from_rotation_translation(DQuat::from_rotation_x(0.29), Vec3::ZERO).unwrap()
}

fn mounted(rot: Rigid<Part, Part>) -> Setup {
    Setup {
        work_from_part: rot.inverse().to_matrix().transpose().to_cols_array(),
        ..Setup::default()
    }
}

fn operation<'a>(
    case: &Case,
    id: &str,
    chart: &'a dyn Chart,
    pattern: &'a dyn Pattern,
    policy: &'a dyn AxisPolicy,
    bottom: f64,
) -> OpInput<'a> {
    OpInput {
        op: OpId(id.into()),
        tool: ToolId(case.tools[0].id().into()),
        chart,
        region: None,
        pattern,
        policy,
        projection: Projection::ChartNormal,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: bottom,
        feeds: MoveFeeds {
            cut: FEED,
            lead: 100.0,
            plunge: 60.0,
            ramp: 90.0,
            link: 120.0,
            retract: 160.0,
            rapid: None,
        },
        clearance_margin: 1.0,
        parameters: Default::default(),
    }
}

fn links(ordering: OrderingMode) -> LinkOptions {
    let ramp_angle = 35.0_f64.to_radians();
    LinkOptions {
        schedule: chipwise_camcore::link::ScheduleOptions {
            ordering,
            ..Default::default()
        },
        entry: chipwise_camcore::link::EntryOptions {
            styles: vec![
                EntryStyle::FromOutsideStock { max_distance: 7.0 },
                EntryStyle::RampAlongPass { ramp_angle },
                EntryStyle::RampZigzag { ramp_angle },
                EntryStyle::Helix {
                    radius_fraction: 0.4,
                    ramp_angle,
                },
                EntryStyle::Plunge,
            ],
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Run the gate on the operation, then repeat it: the second run must post
/// the same bytes.
fn run(
    case: &Case,
    op: &OpInput<'_>,
    machine: &str,
    setup: Setup,
    faces: &[&str],
    ordering: OrderingMode,
) -> GateRun {
    gate(
        case,
        op,
        machine,
        setup,
        faces,
        ordering,
        GateRun::run_twice,
    )
}

/// As [run] without the repeat, for a long run of a strategy that another
/// test already posts twice.
fn run_once(
    case: &Case,
    op: &OpInput<'_>,
    machine: &str,
    setup: Setup,
    faces: &[&str],
    ordering: OrderingMode,
) -> GateRun {
    gate(case, op, machine, setup, faces, ordering, GateRun::run)
}

fn gate(
    case: &Case,
    op: &OpInput<'_>,
    machine: &str,
    setup: Setup,
    faces: &[&str],
    ordering: OrderingMode,
    runner: fn(&Slice<'_>) -> GateRun,
) -> GateRun {
    let targets = faces.iter().map(|face| (*face).into()).collect::<Vec<_>>();
    runner(&Slice {
        preparation: &[],
        case,
        operation: op,
        machine,
        dialect: "iso-tcp",
        setup,
        target_faces: &targets,
        spacing_mm: SPACING,
        link_options: links(ordering),
        assembly: None,
    })
}

fn verified(report: GateRun) -> Toolpath {
    assert!(
        report.failure.is_none(),
        "{:?}\n{:?}",
        report.failure,
        report
            .gates
            .iter()
            .filter(|gate| !gate.pass)
            .collect::<Vec<_>>()
    );
    for gate in report.gates.iter().filter(|gate| {
        gate.name.starts_with("leftover") || gate.name.starts_with("cusp") || gate.name == "gouge"
    }) {
        eprintln!("{} = {:?}", gate.name, gate.value);
    }
    report.canonical.unwrap()
}

fn timed_plan(case: &Case, op: &OpInput<'_>, ordering: OrderingMode, machine: &str) -> Toolpath {
    let assembly = case.tools[0].assembly().unwrap();
    let tol = ToleranceBudget::finishing()
        .scaled_to(case.tolerance_mm)
        .unwrap();
    let blank = match case.stock {
        StockShape::Box { min, max } => StockBlank::Box(Aabb3 {
            min: min.into(),
            max: max.into(),
        }),
        StockShape::Cylinder { start, end, radius } => StockBlank::Cylinder {
            start: start.into(),
            end: end.into(),
            radius,
        },
    };
    let stock = AnalyticStock::new(blank, tol.total()).unwrap();
    let start = Instant::now();
    let planned = draft_and_link(
        op,
        PlanInput {
            part: &case.part,
            fixtures: &[],
            assembly: &assembly,
            machine: &profiles::named(machine).unwrap(),
            setup: &Setup::default(),
            tolerance: tol,
            stock: &stock,
            link_options: links(ordering),
            cancellation: Default::default(),
        },
    )
    .unwrap();
    eprintln!(
        "{}/{} plan time {:.3} s",
        case.id,
        op.op.0,
        start.elapsed().as_secs_f64()
    );
    planned.path
}

fn cuts(path: &Toolpath) -> impl Iterator<Item = (&Unit3, &Move)> {
    path.spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { axis, moves } => Some((axis, moves)),
            _ => None,
        })
        .flat_map(|(axis, moves)| {
            moves
                .iter()
                .filter(|m| m.kind == MoveKind::Cut)
                .map(move |m| (axis, m))
        })
}

fn parallel() -> ParallelFinish {
    ParallelFinish {
        angle: 0.0,
        stepover: STEPOVER,
        direction: CuttingDirection::Zigzag,
    }
}

#[test]
fn parallel_dome_cusp_and_cutter_profiles() {
    let chart = chart(DQuat::IDENTITY, 1.34);
    for kind in [
        ToolKind::BallEndmill,
        ToolKind::FlatEndmill,
        ToolKind::BullnoseEndmill,
    ] {
        let mut case = dome(kind);
        if kind == ToolKind::BallEndmill {
            case.cusp.push(CuspSpec {
                operation: "parallel".into(),
                face_set: DOME_FACE.into(),
                origin_mm: Point3::ZERO,
                along_hint: Unit3::X,
                chart_axis: Unit3::Z,
                stations_mm: vec![-0.29, 0.0, 0.29],
                max_gap_mm: STEPOVER + 0.02,
                reach_mm: STEPOVER / 2.0 + 0.02,
                probe_mm: 0.35,
                min_coverage: 0.95,
                spacing_factor: 1.0,
                target: CuspTarget::FlatBall {
                    radius_mm: BALL_RADIUS,
                    stepover_mm: STEPOVER,
                },
            });
        }

        let raster = parallel();
        let op = operation(&case, "parallel", &chart, &raster, &Fixed(Unit3::Z), 0.1);
        if kind == ToolKind::BallEndmill {
            timed_plan(&case, &op, OrderingMode::AsGiven, "xyz");
        }
        let path = verified(run(
            &case,
            &op,
            "xyz",
            Setup::default(),
            &[DOME_FACE],
            OrderingMode::AsGiven,
        ));
        assert!(cuts(&path).count() > 12);
    }
}

#[test]
fn parallel_slope_limit_is_checked_against_the_sphere_normal() {
    let case = dome(ToolKind::BallEndmill);

    let chart = chart(DQuat::IDENTITY, 1.62);
    let limit = 30.0_f64.to_radians();
    let raster = parallel();
    let op = operation(
        &case,
        "parallel-slope",
        &chart,
        &raster,
        &Fixed(Unit3::Z),
        0.12,
    );
    let selection = Selection {
        slope: Some((0.0, limit)),
        ..Selection::default()
    };
    let selected = op.with_selection(&selection);
    let path = verified(run(
        &case,
        &selected.as_input(),
        "xyz",
        Setup::default(),
        &[DOME_FACE],
        OrderingMode::AsGiven,
    ));
    let slopes = cuts(&path).flat_map(|(_, motion)| {
        [motion.curve.start(), motion.curve.end()].map(|tip| {
            let normal = Unit3::new(tip + Point3::Z * BALL_RADIUS - SPHERE_CENTER).unwrap();
            normal.angle_to(&Unit3::Z)
        })
    });
    let max = slopes.reduce(f64::max).expect("slope-limited cut motion");
    eprintln!("parallel slope maximum {:.3} degrees", max.to_degrees());
    assert!(
        max > 20.0_f64.to_radians() && max <= limit + 1.0_f64.to_radians(),
        "{max}"
    );
}

#[test]
fn parallel_fixed_is_rigid_equivariant() {
    let base_case = dome(ToolKind::BallEndmill);
    let rot = rotation();
    let tilted = base_case.transformed(&rot).unwrap();
    let limit = 1.22;
    let mut paths = Vec::new();
    let q = DQuat::from_rotation_x(0.29);
    for (case, frame, setup) in [
        (&base_case, DQuat::IDENTITY, Setup::default()),
        (&tilted, q, mounted(rot)),
    ] {
        let chart = chart(frame, limit);
        let axis = Fixed(Unit3::new(frame * Vec3::Z).unwrap());

        let pattern = parallel();
        let op = operation(case, "parallel", &chart, &pattern, &axis, 0.12);
        paths.push(verified(run(
            case,
            &op,
            "xyz",
            setup,
            &[DOME_FACE],
            OrderingMode::AsGiven,
        )));
    }
    let initial = cuts(&paths[0])
        .map(|(_, motion)| motion.curve.transformed(&rot))
        .collect::<Vec<_>>();
    let transformed = cuts(&paths[1])
        .map(|(axis, motion)| {
            assert!(axis.angle_to(&Unit3::new(q * Vec3::Z).unwrap()) < 1e-8);
            motion.curve
        })
        .collect::<Vec<_>>();
    assert!(initial.len() > 10 && transformed.len() > 10);
    for (a, b) in [(&initial, &transformed), (&transformed, &initial)] {
        for point in a.iter().flat_map(|curve| [curve.start(), curve.end()]) {
            let distance = b
                .iter()
                .map(|curve| {
                    let start = curve.start();
                    let delta = curve.end() - start;
                    let t = ((point - start).dot(delta) / delta.length_squared()).clamp(0.0, 1.0);
                    point.distance(start + delta * t)
                })
                .reduce(f64::min)
                .unwrap();
            assert!(
                distance <= base_case.tolerance_mm,
                "{point:?} is off by {distance:.5} mm"
            );
        }
    }
}

#[test]
fn parallel_lead_lean_relocates_contact_on_five_axes() {
    let case = plane_coupon("wp26/plane", "Parallel LeadLean on a plane");
    let chart = chart(DQuat::IDENTITY, 1.16);
    let pattern = parallel();
    let policy = LeadLean {
        lead: 12.0_f64.to_radians(),
        lean: 9.0_f64.to_radians(),
    };
    let op = operation(
        &case,
        "parallel-lead-lean",
        &chart,
        &pattern,
        &policy,
        -0.15,
    );
    timed_plan(&case, &op, OrderingMode::AsGiven, "xyzbc-head-head");
    let path = verified(run(
        &case,
        &op,
        "xyzbc-head-head",
        Setup::default(),
        &["top"],
        OrderingMode::AsGiven,
    ));
    assert_lead_lean_cuts(&path, policy);
}

#[test]
fn parallel_lead_lean_finishes_the_dome_on_five_axes() {
    let case = dome(ToolKind::BallEndmill);
    let chart = chart(DQuat::IDENTITY, 1.16);
    let pattern = parallel();
    let policy = LeadLean {
        lead: 12.0_f64.to_radians(),
        lean: 9.0_f64.to_radians(),
    };
    let op = operation(
        &case,
        "parallel-dome-lead-lean",
        &chart,
        &pattern,
        &policy,
        0.45,
    );
    timed_plan(&case, &op, OrderingMode::AsGiven, "xyzbc-head-head");
    let path = verified(run(
        &case,
        &op,
        "xyzbc-head-head",
        Setup::default(),
        &[DOME_FACE],
        OrderingMode::AsGiven,
    ));
    assert_dome_lead_lean(&path, policy);
}

#[test]
fn parallel_dome_lead_lean_keeps_continuous_sparse_guides() {
    let case = dome(ToolKind::BallEndmill);
    assert_parallel_dome_lead_lean(&case, true);
}

#[test]
fn parallel_hint_free_dome_lead_lean_keeps_continuous_sparse_guides() {
    let case = dome_with_cap_hint(ToolKind::BallEndmill, SurfaceHint::Freeform);
    assert_parallel_dome_lead_lean(&case, false);
}

fn assert_parallel_dome_lead_lean(case: &Case, use_sphere_normal: bool) {
    let chart = chart(DQuat::IDENTITY, 1.16);
    let pattern = parallel();
    let (fixed, lead_lean, policy) = compare_dome_lead_lean(case, &chart, &pattern, 0.45);
    assert!(lead_lean.passes.len() <= fixed.passes.len() + 1);
    let reach = case.tools[0].assembly().unwrap().reach();
    let allowed_mm = if use_sphere_normal {
        ToleranceBudget::finishing()
            .scaled_to(case.tolerance_mm)
            .unwrap()
            .share(ToleranceStage::Orientation)
    } else {
        // The analytic angle at the witness includes reconstruction error.
        // The pipeline separately certifies interpolation of the policy field
        // within its smaller orientation allocation.
        2.0 * reach * (DOME_ANALYTIC_ANGLE_TOLERANCE / 2.0).sin()
    };
    let (sin_lead, cos_lead) = policy.lead.sin_cos();
    let (sin_lean, cos_lean) = policy.lean.sin_cos();
    for row in &fixed.passes {
        let guide_tangent =
            Vec3::X * (row.samples.last().unwrap().tip.x - row.samples[0].tip.x).signum();
        let pieces = lead_lean
            .passes
            .iter()
            .filter(|pass| pass.info.id == row.info.id);
        for sample in pieces
            .flat_map(|pass| &pass.samples)
            .filter(|sample| sample.kind == MoveKind::Cut)
        {
            let axis = sample.axis.get();
            let center = sample.tip + BALL_RADIUS * axis;
            let witness = sample
                .contact
                .expect("located dome cut has a contact witness");
            assert!((center.distance(witness.point) - BALL_RADIUS).abs() <= case.tolerance_mm);

            // The hinted field uses the radial through the ball center.
            // The mesh field uses the normal at the surface witness.
            let reference = if use_sphere_normal {
                center
            } else {
                witness.point
            };
            let normal = (reference - SPHERE_CENTER).normalize();
            let feed = (guide_tangent - normal * guide_tangent.dot(normal)).normalize();
            let expected =
                cos_lead * (normal * cos_lean + feed.cross(normal) * sin_lean) + sin_lead * feed;
            let error_mm = reach * axis.distance(expected);
            assert!(
                error_mm <= allowed_mm,
                "row {} at {:?} has {error_mm} mm signed orientation error at reach (allowed {allowed_mm} mm)",
                row.info.id,
                sample.tip
            );
        }
    }
    assert_dome_lead_lean_samples(
        lead_lean.passes.iter().flat_map(|pass| &pass.samples),
        policy,
    );
}

fn compare_dome_lead_lean(
    case: &Case,
    chart: &dyn Chart,
    pattern: &dyn Pattern,
    depth: f64,
) -> (ResolvedOperation, ResolvedOperation, LeadLean) {
    let policy = LeadLean {
        lead: 12.0_f64.to_radians(),
        lean: 9.0_f64.to_radians(),
    };
    let fixed_op = operation(case, "dome-fixed", chart, pattern, &Fixed(Unit3::Z), depth);
    let lead_lean_op = operation(case, "dome-lead-lean", chart, pattern, &policy, depth);
    let (fixed, fixed_stats) = resolve_dome_guide(case, &fixed_op);
    let (lead_lean, lead_lean_stats) = resolve_dome_guide(case, &lead_lean_op);
    let fixed_samples = fixed_stats.work.guide_samples;
    let lead_lean_samples = lead_lean_stats.work.guide_samples;
    let splits = lead_lean_stats.work.policy_splits;
    assert!(
        splits <= 1 && lead_lean_samples <= 4 * fixed_samples,
        "LeadLean produced {splits} policy splits and {lead_lean_samples} samples versus {fixed_samples} Fixed samples"
    );
    let guide_lengths = |resolved: &ResolvedOperation| {
        let mut lengths = BTreeMap::<u32, f64>::new();
        for piece in &resolved.passes {
            let parameters = piece.guide_parameters.as_ref().unwrap();
            let length = parameters.last().unwrap() - parameters[0];
            *lengths.entry(piece.info.id).or_default() += length;
        }
        lengths
    };
    let lead_lean_lengths = guide_lengths(&lead_lean);
    for (id, fixed_length) in guide_lengths(&fixed) {
        let lead_lean_length = lead_lean_lengths.get(&id).copied().unwrap_or(0.0);
        assert!(
            fixed_length - lead_lean_length <= case.tolerance_mm,
            "guide {id} kept {lead_lean_length} mm of {fixed_length} mm",
        );
    }
    (fixed, lead_lean, policy)
}

#[test]
fn dome_lead_lean_interpolates_across_a_contact_feature() {
    let case = dome(ToolKind::BallEndmill);
    let chart = chart(DQuat::IDENTITY, 1.16);
    let policy = LeadLean {
        lead: 12.0_f64.to_radians(),
        lean: 9.0_f64.to_radians(),
    };
    let pattern = TraceCurve::new(
        Polyline2::new(vec![Point2::new(-1.16, -1.05), Point2::new(1.16, -1.05)]).unwrap(),
        0.45,
    );
    let op = operation(
        &case,
        "dome-lead-lean-guide",
        &chart,
        &pattern,
        &policy,
        0.45,
    );
    resolve_dome_guide(&case, &op);
}

#[test]
fn dome_lead_lean_converges_on_a_projected_apex_guide() {
    struct ApexGuide;

    impl Pattern for ApexGuide {
        fn generate(
            &self,
            _: &PatternCtx<'_>,
        ) -> Result<Vec<Pass>, chipwise_camcore::pipeline::PlanError> {
            // Three consecutive vertices and their rays from the first
            // waterline loop, retaining the tangent at the middle vertex.
            let z = 0.5208404281783956;
            let path = Polyline3::new(vec![
                Point3::new(0.037893010381176935, -0.09952152130889566, z),
                Point3::new(0.05160643815509817, -0.09314172895596388, z),
                Point3::new(0.05912170192202962, -0.08854827368744733, z),
            ])
            .unwrap();
            let directions = [
                [0.007742340541781718, -0.01869166354048055, 0.99979531799115],
                [
                    0.009341964417603642,
                    -0.017945746677017205,
                    0.99979531799115,
                ],
                [
                    0.010870490303375242,
                    -0.017063251845403665,
                    0.99979531799115,
                ],
            ]
            .map(|d| Unit3::new(Vec3::from_array(d)).unwrap());
            Ok(vec![Pass::Guide {
                info: PassInfo::cut(0, 0.9977427948601741),
                path,
                projection: Some(Projection::PerVertex(directions.to_vec())),
            }])
        }
    }

    let case = dome(ToolKind::BallEndmill);
    let chart = chart(DQuat::IDENTITY, 2.0);
    let policy = LeadLean {
        lead: 12.0_f64.to_radians(),
        lean: 9.0_f64.to_radians(),
    };
    let op = operation(
        &case,
        "dome-lead-lean-apex",
        &chart,
        &ApexGuide,
        &policy,
        0.68,
    );
    resolve_dome_guide(&case, &op);
}

fn resolve_dome_guide(case: &Case, op: &OpInput<'_>) -> (ResolvedOperation, PlanStats) {
    let mut scene = ClearanceScene::new();
    scene.add_part("dome", &case.part, 0.0, 0.0).unwrap();
    let env = PlanEnv {
        part: &case.part,
        part_bvh: &Bvh::new(&case.part),
        scene: &scene,
        pose_obstacles: None,
        assembly: &case.tools[0].assembly().unwrap(),
        admissible: &MachineAdmissible {
            model: &profiles::named("xyzbc-head-head").unwrap(),
            setup: &Setup::default(),
        },
        tolerance: ToleranceBudget::finishing()
            .scaled_to(case.tolerance_mm)
            .unwrap(),
        stock: None,
        cancellation: Default::default(),
        progress: None,
    };
    let (resolved, stats) = resolve_with_stats(op, &env, &PlanOptions::default()).unwrap();
    assert!(!resolved.passes.is_empty());
    (resolved, stats)
}

fn assert_dome_lead_lean(path: &Toolpath, policy: LeadLean) {
    assert_dome_lead_lean_samples(
        path.spans.iter().flat_map(|span| match span {
            Span::Simultaneous { samples, .. } => samples.as_slice(),
            _ => &[],
        }),
        policy,
    );
}

fn assert_dome_lead_lean_samples<'a>(
    samples: impl Iterator<Item = &'a PoseSample>,
    policy: LeadLean,
) {
    let expected = (policy.lead.cos() * policy.lean.cos()).acos();
    let mut checked = 0;
    let mut min_axis_z = 1.0_f64;
    let mut max_axis_z = -1.0_f64;
    for sample in samples.filter(|s| s.kind == MoveKind::Cut) {
        let ball_center = sample.tip + BALL_RADIUS * sample.axis.get();
        let radial = ball_center - SPHERE_CENTER;
        let sphere_normal = Unit3::new(radial).unwrap();
        assert!((radial.length() - SPHERE_RADIUS - BALL_RADIUS).abs() < 0.015);
        assert!(
            (sample.axis.angle_to(&sphere_normal) - expected).abs() < DOME_ANALYTIC_ANGLE_TOLERANCE
        );
        min_axis_z = min_axis_z.min(sample.axis.get().z);
        max_axis_z = max_axis_z.max(sample.axis.get().z);
        checked += 1;
    }
    assert!(checked > 5 && max_axis_z - min_axis_z > 0.01);
}

fn plane_coupon(id: &str, title: &str) -> Case {
    let min = Point3::new(-1.30, -1.30, -0.40);
    let max = Point3::new(1.30, 1.30, 0.0);
    let part = Fixture::box_from_bounds("plane coupon", min, max)
        .unwrap()
        .mesh;
    let mut case = Case::from_mesh(
        id,
        title,
        part,
        StockShape::Box {
            min: min.to_array(),
            max: (max + 0.14 * Vec3::Z).to_array(),
        },
    );
    case.tolerance_mm = 0.045;
    case.tools.push(finishing_tool(ToolKind::BallEndmill));
    case.face_sets.insert("top".into(), [FaceId(1)].into());
    case
}

fn assert_lead_lean_cuts(path: &Toolpath, policy: LeadLean) {
    let mut directions = [0; 2];
    for (axis, motion) in cuts(path) {
        let tilt = axis.angle_to(&Unit3::Z);
        assert!((tilt - (policy.lead.cos() * policy.lean.cos()).acos()).abs() < 1e-8);
        let sign = usize::from(axis.get().x > 0.0);
        directions[sign] += 1;
        // The center of the tipped ball remains one radius above the plane.
        // Axial relocation compensates for the tilt component of the tool tip.
        let expected_tip_z = BALL_RADIUS * (1.0 - axis.get().z);
        for point in [motion.curve.start(), motion.curve.end()] {
            assert!((point.z - expected_tip_z).abs() < 0.004, "{point:?}");
        }
    }
    assert!(directions.iter().all(|&count| count > 0), "{directions:?}");
}

#[test]
fn raw_surface_parallel_points_gouge() {
    let mut case = dome(ToolKind::BallEndmill);
    let row = (0..=32)
        .map(|i| {
            let x = -1.32 + 2.64 * f64::from(i) / 32.0;
            let y = 1.35;
            Point3::new(x, y, sphere_z(x.hypot(y)))
        })
        .collect::<Vec<_>>();
    case.operations.push(Operation {
        path: Toolpath {
            op: OpId("raw-surface".into()),
            tool: ToolId(case.tools[0].id().into()),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: row
                    .windows(2)
                    .map(|p| Move {
                        curve: Curve3::line(p[0], p[1]).unwrap(),
                        kind: MoveKind::Cut,
                        feed: Feed::PerMinute(FEED),
                        tag: Default::default(),
                    })
                    .collect(),
            }],
            tolerance: Default::default(),
        },
        allowance_mm: 0.0,
        target_faces: vec![DOME_FACE.into()],
    });
    let report = run_case(
        &case,
        &RunOptions {
            spacing_mm: Some(0.020),
            ..RunOptions::default()
        },
    )
    .unwrap();
    let gouge = report.metrics.unwrap().gouge_max_mm;
    assert!(
        gouge > case.tolerance_mm,
        "raw surface caused {gouge:.5} mm gouge"
    );
    eprintln!("raw-surface mutation gouge = {gouge:.5} mm");
}

fn waterline<'a>(part: &'a Bvh<'a>, stepdown: f64) -> Waterline<'a> {
    Waterline {
        part,
        allowance: 0.0,
        stepdown,
        detect_flats: false,
        flat_angle_tolerance: 0.02,
        stepover: 0.20,
        max_scallop: None,
    }
}

fn loops(path: &Toolpath, local_from_part: Rigid<Part, Part>) -> Vec<Vec<Point3>> {
    let mut groups = BTreeMap::<u32, usize>::new();
    let mut loops = Vec::<Vec<Point3>>::new();
    let local = |p| local_from_part.apply_point(PointIn::new(p)).into_inner();
    for (_, motion) in cuts(path) {
        let Some(pass) = motion.tag.pass else {
            panic!("waterline cuts require pass provenance");
        };
        let next = loops.len();
        let index = *groups.entry(pass).or_insert(next);
        if index == next {
            loops.push(vec![local(motion.curve.start())]);
        }
        let points = &mut loops[index];
        let from = local(motion.curve.start());
        assert!(
            points.last().unwrap().distance(from) < 1e-7,
            "cut split in pass {pass}"
        );
        points.push(local(motion.curve.end()));
    }
    loops
}

fn cone_geometry(path: &Toolpath, rot: Rigid<Part, Part>, ball: bool, tolerance: f64) {
    let rings = loops(path, rot.inverse());
    let mut last = (f64::INFINITY, 0.0);
    let mut checked_radii = 0;
    let mut max_radius_error = 0.0_f64;
    let corner_height = if ball {
        BALL_RADIUS * (1.0 - 0.50 / 1.0_f64.hypot(0.50))
    } else {
        0.0
    };
    for ring in rings {
        let start = ring[0];
        let end = *ring.last().unwrap();
        let radius = start.x.hypot(start.y);
        let z = start.z;
        assert!(start.distance(end) <= 1e-7, "loop is open at {z:.4} mm");
        assert!(
            z <= last.0 + 1e-7 && radius + tolerance >= last.1,
            "waterlines must run top-down with nested radii"
        );
        last = (z, radius);
        for point in ring {
            assert!((point.z - z).abs() <= 1e-7, "loop is not in a chart level");
            if z < 1.30 - corner_height - 0.01 {
                let radial_cutter_support = if ball {
                    BALL_RADIUS * (1.0_f64.hypot(0.50) - 0.50)
                } else {
                    BALL_RADIUS
                };
                let expected = 1.20 - 0.50 * z + radial_cutter_support;
                let error = (point.x.hypot(point.y) - expected).abs();
                max_radius_error = max_radius_error.max(error);
                assert!(
                    error <= tolerance,
                    "{point:?} expected radius {expected:.5} mm"
                );
            }
        }
        checked_radii += usize::from(z < 1.30 - corner_height - 0.01);
    }
    assert!(checked_radii >= 4, "too few interior conical levels");
    eprintln!(
        "Cone maximum analytic radius error = {max_radius_error:.6} mm across {checked_radii} levels"
    );
}

#[test]
fn waterline_cone_flat_and_ball_are_closed_nested_and_top_down() {
    let mut case = coupon("coupon/cone-frustum/flat0.9");
    let chart = chart(DQuat::IDENTITY, 2.1);
    let axis = Fixed(Unit3::Z);
    for ball in [false, true] {
        if ball {
            case.tools.swap(0, 1);
        }
        let bvh = Bvh::new(&case.part);
        let waterline = waterline(&bvh, 0.13);
        let pattern = waterline.fixed(axis.0, FEED);
        let op = operation(&case, "waterline", &chart, &pattern, &axis, 0.01);
        if !ball {
            timed_plan(&case, &op, OrderingMode::ByRegion, "xyz");
        }
        let path = verified(run(
            &case,
            &op,
            "xyz",
            Setup::default(),
            &["cone"],
            OrderingMode::ByRegion,
        ));
        cone_geometry(&path, Rigid::identity(), ball, case.tolerance_mm);
    }
}

#[test]
fn waterline_cone_follows_tilted_setup_and_rejects_world_z_levels() {
    let rot = rotation();
    let mut case = coupon("coupon/cone-frustum/flat0.9")
        .transformed(&rot)
        .unwrap();
    // The standard linker bounds the rotated blank by its AABB for the
    // axial withdrawal support test. Preserve the offset circle diameter.
    case.tools[0].definition.geometry.flute_length = Some(2.6);
    let bvh = Bvh::new(&case.part);
    let waterline = waterline(&bvh, 0.13);
    let tilted = chart(DQuat::from_rotation_x(0.29), 2.1);
    let axis = Fixed(tilted.nominal_axis(Point2::ZERO, 0.0).unwrap());
    let pattern = waterline.fixed(axis.0, FEED);
    let op = operation(&case, "waterline", &tilted, &pattern, &axis, 0.01);
    let path = verified(run(
        &case,
        &op,
        "xyz",
        mounted(rot),
        &["cone"],
        OrderingMode::ByRegion,
    ));
    cone_geometry(&path, rot, false, case.tolerance_mm);

    // Keep the actual setup tool axis while replacing the level reference
    // with world Z. The fixed-axis exact-level contract must reject this.
    let wrong_chart = chart(DQuat::IDENTITY, 2.1);
    let mutant = OpInput {
        chart: &wrong_chart,
        ..op
    };
    let report = run(
        &case,
        &mutant,
        "xyz",
        mounted(rot),
        &["cone"],
        OrderingMode::ByRegion,
    );
    let failure = report
        .failure
        .expect("world-Z levels accepted under a rotated setup");
    assert_eq!(failure.stage, Stage::Plan);
    assert!(failure.detail.contains("reference normal"), "{failure}");
}

#[test]
fn waterline_finishes_one_disconnected_region_before_the_next() {
    let mut case = coupon("coupon/cone-frustum/flat0.9");
    case.id = "wp26/disjoint-cones".into();
    let part = &case.part;
    let vertices = [-3.0, 3.0]
        .into_iter()
        .flat_map(|x| part.vertices().iter().map(move |p| *p + x * Vec3::X))
        .collect();
    let n = part.vertices().len() as u32;
    let triangles = part
        .triangles()
        .iter()
        .copied()
        .chain(
            part.triangles()
                .iter()
                .map(|triangle| triangle.map(|i| i + n)),
        )
        .collect();
    let faces = part
        .face_of()
        .iter()
        .cycle()
        .take(part.triangles().len() * 2)
        .copied()
        .collect();
    case.part = TriMesh::new(
        vertices,
        triangles,
        faces,
        part.faces().to_vec(),
        MeshBuildOptions::default(),
    )
    .unwrap();
    case.stock = StockShape::Box {
        min: [-4.32, -1.32, 0.0],
        max: [4.32, 1.32, 1.30],
    };
    let bvh = Bvh::new(&case.part);
    let chart = chart(DQuat::IDENTITY, 4.8);
    let axis = Fixed(Unit3::Z);
    let waterline = waterline(&bvh, 0.26);
    let pattern = waterline.fixed(axis.0, FEED);
    let op = operation(&case, "waterline-regions", &chart, &pattern, &axis, 0.01);
    let path = timed_plan(&case, &op, OrderingMode::ByRegion, "xyz");
    let rings = loops(&path, Rigid::identity());
    let heights = rings
        .iter()
        .map(|ring| {
            let right = ring[0].x > 0.0;
            assert!(ring.iter().all(|point| (point.x > 0.0) == right));
            (right, ring[0].z)
        })
        .collect::<Vec<_>>();
    let region_boundary = heights
        .iter()
        .position(|(right, _)| *right != heights[0].0)
        .expect("program did not visit the second region");
    for region in [&heights[..region_boundary], &heights[region_boundary..]] {
        assert!(region.len() >= 4);
        assert!(region.iter().all(|(right, _)| *right == region[0].0));
        assert!(region.windows(2).all(|pair| pair[0].1 >= pair[1].1));
    }
}

#[test]
fn waterline_finds_exact_step_heights_and_flat_replay_rejects_disabling_them() {
    let case = coupon("coupon/stepped-block/flat0.5");
    let chart = chart(DQuat::IDENTITY, 1.4);
    let axis = Fixed(Unit3::Z);
    let bvh = Bvh::new(&case.part);
    let mut waterline = waterline(&bvh, 0.30);
    waterline.detect_flats = true;
    let pattern = waterline.fixed(axis.0, FEED);
    let op = operation(&case, "waterline", &chart, &pattern, &axis, 0.15);
    timed_plan(&case, &op, OrderingMode::ByRegion, "xyz");
    let report = run(
        &case,
        &op,
        "xyz",
        Setup::default(),
        &["ledge", "top"],
        OrderingMode::ByRegion,
    );
    for face in ["ledge", "top"] {
        let name = format!("leftover/waterline/{face}");
        let leftover = report
            .gates
            .iter()
            .find(|gate| gate.name == name)
            .and_then(|gate| gate.value);
        assert!(
            leftover.is_some_and(|value| value <= case.tolerance_mm),
            "{name}: {leftover:?}"
        );
    }
    let path = verified(report);
    for z in [0.23, 0.77] {
        assert!(
            cuts(&path).any(|(_, motion)| {
                [motion.curve.start(), motion.curve.end()]
                    .iter()
                    .all(|p| (p.z - z).abs() < 1e-8)
            }),
            "missing exact flat height {z:.2} mm"
        );
    }
    waterline.detect_flats = false;
    let pattern = waterline.fixed(axis.0, FEED);
    let mutant = operation(&case, "waterline", &chart, &pattern, &axis, 0.15);
    let report = run(
        &case,
        &mutant,
        "xyz",
        Setup::default(),
        &["ledge", "top"],
        OrderingMode::ByRegion,
    );
    assert_eq!(
        report.failure.as_ref().map(|failure| failure.stage),
        Some(Stage::Verify),
        "{:?}",
        report.failure
    );
    assert!(
        report.gates.iter().any(|gate| gate.name == "ledge-height"
            && !gate.pass
            && gate.value.is_some_and(|value| value > case.tolerance_mm)),
        "{:?}",
        report.gates
    );
}

fn rectangle(min: [f64; 2], max: [f64; 2]) -> chipwise_geom::plane2d::Contour2 {
    Region2::rectangle(min.into(), max.into())
        .unwrap()
        .components()[0]
        .outer
        .clone()
}

#[test]
fn waterline_contains_both_level_loops_and_flat_cleanup() {
    let case = coupon("coupon/stepped-block/flat0.5");
    let chart = chart(DQuat::IDENTITY, 1.4);
    let axis = Fixed(Unit3::Z);
    let bvh = Bvh::new(&case.part);
    let mut waterline = waterline(&bvh, 0.30);
    waterline.detect_flats = true;
    let pattern = waterline.fixed(axis.0, FEED);
    let op = operation(&case, "waterline-contained", &chart, &pattern, &axis, 0.15);
    let selection = Selection {
        containment: vec![Boundary {
            geometry: BoundaryGeometry::Chart(rectangle([-0.86, -1.4], [0.86, 1.4])),
            tool: ToolContainment::Center,
            offset: 0.0,
        }],
        ..Selection::default()
    };
    let selected = op.with_selection(&selection);
    let path = verified(run(
        &case,
        &selected.as_input(),
        "xyz",
        Setup::default(),
        &["ledge", "top"],
        OrderingMode::ByRegion,
    ));
    for height in [0.17, 0.23, 0.47, 0.77] {
        let at_height = cuts(&path)
            .filter(|(_, motion)| (motion.curve.start().z - height).abs() < 1e-8)
            .count();
        assert!(at_height > 0, "no cuts at {height:.2} mm");
    }
    for (_, motion) in cuts(&path) {
        for tip in [motion.curve.start(), motion.curve.end()] {
            assert!(
                tip.x.abs() <= 0.86 + 1e-8 && tip.y.abs() <= 1.4 + 1e-8,
                "{tip}"
            );
        }
    }
}

#[test]
fn fixed_waterline_applies_face_and_slope_selection_to_flat_witnesses() {
    let mut case = plane_coupon("wp26/waterline-flat", "Scoped waterline flat");
    case.stock = StockShape::Box {
        min: [-1.1, -1.1, -0.4],
        max: [1.1, 1.1, 0.14],
    };
    let chart = chart(DQuat::IDENTITY, 1.4);
    let axis = Fixed(Unit3::Z);
    let bvh = Bvh::new(&case.part);
    let mut waterline = waterline(&bvh, 0.30);
    waterline.detect_flats = true;
    let pattern = waterline.fixed(axis.0, FEED);
    let region = Region2::rectangle(Point2::splat(-1.2), Point2::splat(1.2)).unwrap();
    let mut op = operation(
        &case,
        "waterline-flat-slope",
        &chart,
        &pattern,
        &axis,
        -0.31,
    );
    op.region = Some(&region);
    let selection = Selection {
        target: chipwise_camcore::select::Target::Faces(vec![FaceId(1)]),
        slope: Some((0.0, 15.0_f64.to_radians())),
        ..Selection::default()
    };
    let selected = op.with_selection(&selection);
    let path = verified(run(
        &case,
        &selected.as_input(),
        "xyz",
        Setup::default(),
        &["top"],
        OrderingMode::ByRegion,
    ));
    for (_, motion) in cuts(&path) {
        for tip in [motion.curve.start(), motion.curve.end()] {
            assert!(
                tip.z.abs() < 1e-8 && tip.x.abs() <= 1.2 && tip.y.abs() <= 1.2,
                "{tip}"
            );
        }
    }
}

#[test]
fn parallel_keep_out_does_not_bridge_the_excluded_area() {
    let case = dome(ToolKind::BallEndmill);
    let chart = chart(DQuat::IDENTITY, 1.50);
    let pattern = parallel();
    let op = operation(
        &case,
        "parallel-avoid",
        &chart,
        &pattern,
        &Fixed(Unit3::Z),
        0.1,
    );
    let selection = Selection {
        avoid: vec![Avoid {
            name: "right edge".into(),
            geometry: AvoidGeometry::Boundary {
                contour: rectangle([1.07, -0.30], [1.23, 0.30]),
                tool: ToolContainment::Center,
            },
            clearance: 0.0,
        }],
        ..Selection::default()
    };
    let selected = op.with_selection(&selection);
    let path = verified(run(
        &case,
        &selected.as_input(),
        "xyz",
        Setup::default(),
        &[DOME_FACE],
        OrderingMode::AsGiven,
    ));
    assert!(cuts(&path).any(|(_, motion)| motion.curve.end().x > 1.2));
    assert!(cuts(&path).any(|(_, motion)| motion.curve.end().x < -1.0));
    for (_, motion) in cuts(&path) {
        // Check the entire line so a chord through the gap fails even if
        // both ends are clear. The boundary offset tolerance is 0.00001 mm.
        let from = motion.curve.start();
        let to = motion.curve.end();
        if from.y.abs() < 0.30 - 1e-5 {
            assert!(
                from.x.max(to.x) <= 1.07 + 1e-5 || from.x.min(to.x) >= 1.23 - 1e-5,
                "{from} to {to}"
            );
        }
    }
}

#[test]
fn surface_assignment_priority_changes_generated_parallel_cut_extent() {
    use crate::{feature_groups::GroupOverride, finish_selection::surface_contact, spec::OpKind};
    use chipwise_camcore::select::Target;
    use serde_json::json;

    let case = dome(ToolKind::BallEndmill);
    let chart = chart(DQuat::IDENTITY, 1.5);
    let pattern = parallel();
    let op = operation(
        &case,
        "surface-role-dome",
        &chart,
        &pattern,
        &Fixed(Unit3::Z),
        0.1,
    );
    let available = case.part.face_of().iter().copied().collect();
    let mut rows: Vec<GroupOverride> = serde_json::from_value(json!([
        {"selector":{"faces":[2]},"role":"avoid","params":{"additionalClearance":0.03}},
        {"selector":{"faces":[2]},"role":"machine","params":{}}
    ]))
    .unwrap();
    let extent = |rows: &[GroupOverride]| {
        let contact = surface_contact(
            OpKind::ParallelFinish,
            Target::Faces(vec![FaceId(1)]),
            &available,
            rows,
            0.0,
        )
        .unwrap();
        let selection = Selection {
            target: contact.target,
            avoid: contact.avoid,
            ..Selection::default()
        };
        let selected = op.with_selection(&selection);
        let path = timed_plan(&case, &selected.as_input(), OrderingMode::AsGiven, "xyz");
        assert!(path.cutting_length() > 1.0);
        cuts(&path)
            .flat_map(|(_, motion)| [motion.curve.start(), motion.curve.end()])
            .map(|p| p.truncate().length())
            .fold(0.0, f64::max)
    };
    let machining_extent = extent(&rows);
    rows.reverse();
    let protected_extent = extent(&rows);
    assert!(machining_extent > 1.2, "{machining_extent}");
    assert!(protected_extent < 1.15, "{protected_extent}");
}

#[test]
fn waterline_refines_shallow_sphere_to_the_requested_scallop() {
    let case = dome(ToolKind::BallEndmill);
    let bvh = Bvh::new(&case.part);
    let chart = chart(DQuat::IDENTITY, 2.0);
    let axis = Fixed(Unit3::Z);
    let mut waterline = waterline(&bvh, 0.25);
    let scallop = 0.041;
    waterline.max_scallop = Some(scallop);
    let pattern = waterline.fixed(axis.0, FEED);
    let op = operation(&case, "waterline-refined", &chart, &pattern, &axis, 0.68);
    timed_plan(&case, &op, OrderingMode::ByRegion, "xyz");
    let path = verified(run(
        &case,
        &op,
        "xyz",
        Setup::default(),
        &[DOME_FACE],
        OrderingMode::ByRegion,
    ));
    let rings = loops(&path, Rigid::identity());
    // In the meridional plane the two cutters are circles. Evaluate the
    // actual programmed ball envelope along intervening sphere normals.
    let mut max_height = 0.0_f64;
    for pair in rings.windows(2) {
        let centers = [0, 1].map(|i| {
            let p = pair[i][0];
            Point2::new(p.x.hypot(p.y), p.z - SPHERE_CENTER.z + BALL_RADIUS)
        });
        let angles = centers.map(|center| center.x.atan2(center.y));
        for i in 0..=32 {
            let angle = angles[0] + (angles[1] - angles[0]) * f64::from(i) / 32.0;
            let dir = Point2::new(angle.sin(), angle.cos());
            let retained = centers
                .iter()
                .filter_map(|center| {
                    let projection = center.dot(dir);
                    let radial = BALL_RADIUS.powi(2) - (center - projection * dir).length_squared();
                    (radial >= 0.0).then(|| projection - radial.sqrt() - SPHERE_RADIUS)
                })
                .reduce(f64::min)
                .expect("gap in cutter coverage between adjacent levels");
            max_height = max_height.max(retained);
        }
    }
    assert!(rings.len() >= 4, "shallow levels were not refined");
    assert!(
        max_height <= scallop + 0.003,
        "scallop {max_height:.6} mm exceeds {scallop:.6} mm"
    );
    eprintln!("refined waterline maximum meridional scallop {max_height:.6} mm");
}

#[test]
fn waterline_lead_lean_resolves_guides_on_five_axes() {
    let case = plane_coupon(
        "wp26/waterline-plane",
        "Waterline LeadLean on an exact flat",
    );
    let bvh = Bvh::new(&case.part);
    let chart = chart(DQuat::IDENTITY, 2.0);
    let mut pattern = waterline(&bvh, 0.08);
    pattern.detect_flats = true;
    let policy = LeadLean {
        lead: 12.0_f64.to_radians(),
        lean: 9.0_f64.to_radians(),
    };
    let region =
        chipwise_geom::Region2::rectangle(Point2::splat(-1.02), Point2::splat(1.02)).unwrap();
    let mut op = operation(&case, "waterline-lead-lean", &chart, &pattern, &policy, 0.0);
    op.region = Some(&region);
    timed_plan(&case, &op, OrderingMode::ByRegion, "xyzbc-head-head");
    let path = verified(run(
        &case,
        &op,
        "xyzbc-head-head",
        Setup::default(),
        &["top"],
        OrderingMode::ByRegion,
    ));
    assert_lead_lean_cuts(&path, policy);
}

/// A spread of another pattern's passes: the first `first` of them and
/// every `stride`-th after that, with their IDs kept.
struct Spread<'a> {
    pattern: &'a dyn Pattern,
    first: usize,
    stride: usize,
}

impl Spread<'_> {
    fn keep(&self, passes: Vec<Pass>) -> Vec<Pass> {
        passes
            .into_iter()
            .enumerate()
            .filter(|(index, _)| *index < self.first || (index - self.first) % self.stride == 0)
            .map(|(_, pass)| pass)
            .collect()
    }
}

impl Pattern for Spread<'_> {
    fn requires_containment_overlap(&self) -> bool {
        self.pattern.requires_containment_overlap()
    }

    fn generate(
        &self,
        ctx: &PatternCtx<'_>,
    ) -> Result<Vec<Pass>, chipwise_camcore::pipeline::PlanError> {
        Ok(self.keep(self.pattern.generate(ctx)?))
    }

    fn generate_selected(
        &self,
        ctx: &PatternCtx<'_>,
        selection: &Selection,
        region: Option<&Region2>,
    ) -> Result<Vec<Pass>, chipwise_camcore::pipeline::PlanError> {
        Ok(self.keep(self.pattern.generate_selected(ctx, selection, region)?))
    }
}

/// The loops at the apex and a spread of the rest, for the suite.
#[test]
fn waterline_hint_free_dome_lead_lean_keeps_a_spread_of_continuous_sparse_guides() {
    check_hint_free_waterline_dome(4, 7);
}

#[test]
#[ignore = "release oracle: all 36 waterline loops of the hint-free dome"]
fn waterline_hint_free_dome_lead_lean_keeps_continuous_sparse_guides() {
    check_hint_free_waterline_dome(0, 1);
}

/// Resolve the hint-free dome's waterline loops with a fixed axis and with
/// lead and lean, keeping the first `first` loops and every `stride`-th
/// after, and require whole loops, loops at the apex and the analytic tilt.
fn check_hint_free_waterline_dome(first: usize, stride: usize) {
    let case = dome_with_cap_hint(ToolKind::BallEndmill, SurfaceHint::Freeform);
    let bvh = Bvh::new(&case.part);
    let chart = chart(DQuat::IDENTITY, 2.0);
    let mut waterline = waterline(&bvh, 0.25);
    // The loosest scallop that still refines to loops at the apex and keeps
    // them whole: at 0.10 mm four loops split at an axis corner. Each loop
    // costs about half a second to resolve, so a finer one only adds time.
    waterline.max_scallop = Some(0.08);
    let pattern = Spread {
        pattern: &waterline,
        first,
        stride,
    };
    let (_, lead_lean, policy) = compare_dome_lead_lean(&case, &chart, &pattern, 0.68);
    assert!(
        lead_lean
            .passes
            .iter()
            .all(|pass| pass.split_after != Some(SplitReason::AxisCorner)),
        "waterline loops should follow LeadLean without axis-corner splits"
    );
    // The tight loops at the apex are the hard ones for a continuous guide.
    let apex_loops = lead_lean
        .passes
        .iter()
        .filter(|pass| {
            let radii: Vec<_> = pass
                .samples
                .iter()
                .filter(|sample| sample.kind == MoveKind::Cut)
                .map(|sample| (sample.tip.x * sample.tip.x + sample.tip.y * sample.tip.y).sqrt())
                .collect();
            !radii.is_empty() && radii.iter().sum::<f64>() / (radii.len() as f64) < 0.5
        })
        .count();
    assert!(
        apex_loops >= 3,
        "{apex_loops} loops within 0.5 mm of the apex"
    );
    let cuts = || {
        lead_lean
            .passes
            .iter()
            .flat_map(|pass| &pass.samples)
            .filter(|sample| sample.kind == MoveKind::Cut)
    };
    // The combined tilt is independent of the smoothed guide's tangent, so
    // this comparison only needs the analytic normal.
    let expected = (policy.lead.cos() * policy.lean.cos()).acos();
    for sample in cuts() {
        let contact = sample
            .contact
            .expect("located dome cut has a contact witness");
        let normal = Unit3::new(contact.point - SPHERE_CENTER).unwrap();
        let tilt_error = (sample.axis.angle_to(&normal) - expected).abs();
        assert!(
            tilt_error <= DOME_ANALYTIC_ANGLE_TOLERANCE,
            "waterline cut at {:?} has {tilt_error} rad tilt error",
            sample.tip,
        );
    }
    assert_dome_lead_lean_samples(cuts(), policy);
}

#[test]
fn waterline_lead_lean_finishes_the_dome_on_five_axes() {
    let case = dome(ToolKind::BallEndmill);
    let bvh = Bvh::new(&case.part);
    let chart = chart(DQuat::IDENTITY, 2.0);
    let mut pattern = waterline(&bvh, 0.25);
    pattern.max_scallop = Some(0.041);
    let policy = LeadLean {
        lead: 12.0_f64.to_radians(),
        lean: 9.0_f64.to_radians(),
    };
    let op = operation(
        &case,
        "waterline-dome-lead-lean",
        &chart,
        &pattern,
        &policy,
        0.68,
    );
    timed_plan(&case, &op, OrderingMode::ByRegion, "xyzbc-head-head");
    let path = verified(run_once(
        &case,
        &op,
        "xyzbc-head-head",
        Setup::default(),
        &[DOME_FACE],
        OrderingMode::ByRegion,
    ));
    assert_dome_lead_lean(&path, policy);
}
