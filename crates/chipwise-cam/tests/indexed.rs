//! Fixed-axis strategies through indexed orchestration and posted replay.

use std::{collections::BTreeMap, f64::consts::TAU, time::Instant};

use chipwise_camcheck::{
    Case, Fixture, Operation, ToolDefinition,
    gate::{Gate, standard_gates},
    metrics::Metrics,
    posted::PostedReplay,
};
use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    link::{EntryStyle, LinkOptions, OrderingMode},
    pattern::{LineDirection, Pattern},
    pipeline::{CollisionResponse, MoveFeeds, OpInput, Projection},
};
use chipwise_chain::{
    self as chain, FixtureMesh, LowerInput, LowerTool, PlanInput, PostInput, PostOutput,
};
use chipwise_contact::DistanceSource as _;
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{
    Aabb2, Aabb3, Bvh, FaceId, FaceInfo, MeshBuildOptions, Part, Point2, Point3, PointIn,
    Polyline2, Rigid, SurfaceHint, TriMesh, Unit3, Vec3, plane2d::Contour2,
    tolerance::ToleranceBudget,
};
use chipwise_kinematics::{Joints, LoweredItem, MachineModel, PoseClearance, Setup, profiles};
use chipwise_ops_prismatic::{
    contour::{
        Boundary, Compensation, Contour, Direction, Lead, Ordering, Side, StockCutting, StockReport,
    },
    facing::{self, CutDirection, Facing, FacingParams},
    trace::{self, Trace, TracePath},
};
use chipwise_ops_rotary::indexed::{Index, Orientation, connect, resolve};
use chipwise_ops_surface::{
    parallel::{CuttingDirection, ParallelFinish},
    waterline::Waterline,
};
use chipwise_post::{WorkOffset, tcp::ToolAssignment};
use chipwise_stockview::{
    AnalyticStock, CommitOptions, DexelSettings, DexelStock, StockBlank, StockView, ToolTable,
};
use chipwise_toolpath::{MoveKind, OpId, Span, ToolId, Toolpath};
use chipwise_tools::{Geometry, Holder, HolderSegment, Tool, ToolKind};

#[path = "indexed/blend_certification.rs"]
mod blend_certification;
#[path = "indexed/clearance_memo.rs"]
mod clearance_memo;

const SPACING: f64 = 0.075;
const TOLERANCE: f64 = 0.075;
const FEED: f64 = 180.0;

fn tool(kind: ToolKind) -> ToolDefinition {
    let name = match kind {
        ToolKind::BallEndmill => "ball",
        _ => "flat",
    };
    ToolDefinition {
        definition: Tool {
            id: name.into(),
            kind,
            geometry: Geometry {
                diameter: Some(0.8),
                shank_diameter: Some(0.8),
                flute_length: Some(2.4),
                ..Geometry::default()
            },
            stickout: Some(3.5),
            ..Tool::default()
        },
        tool_number: if name == "ball" { 2 } else { 1 },
        holder: Some(Holder {
            id: "coupon-holder".into(),
            segments: vec![HolderSegment {
                lower_diameter: 1.4,
                upper_diameter: 1.4,
                height: 2.0,
            }],
            ..Holder::default()
        }),
    }
}

fn budget() -> ToleranceBudget {
    ToleranceBudget::finishing().scaled_to(TOLERANCE).unwrap()
}

fn blank(case: &Case) -> AnalyticStock {
    let shape = match case.stock {
        StockShape::Box { min, max } => StockBlank::Box(Aabb3 {
            min: Point3::from_array(min),
            max: Point3::from_array(max),
        }),
        StockShape::Cylinder { start, end, radius } => StockBlank::Cylinder {
            start: Point3::from_array(start),
            end: Point3::from_array(end),
            radius,
        },
    };
    AnalyticStock::new(shape, 0.008).unwrap()
}

fn bounds(case: &Case) -> Aabb3 {
    blank(case).distance_source().unwrap().bounds().unwrap()
}

fn index(machine: &MachineModel, setup: &Setup, axis: [f64; 3], near: Joints) -> Index {
    resolve(
        machine,
        setup,
        Some(Orientation::ToolAxis { axis, from: None }),
        near,
    )
    .unwrap()
}

fn a_axis(angle: f64) -> [f64; 3] {
    let (sin, cos) = angle.to_radians().sin_cos();
    [0.0, sin, cos]
}

struct Planner<'a> {
    case: &'a Case,
    machine: &'a MachineModel,
    setup: &'a Setup,
    stock: &'a dyn StockView,
    index: &'a Index,
}

impl Planner<'_> {
    fn run(
        &self,
        id: &str,
        tool: &str,
        chart: &PlaneChart,
        pattern: &dyn Pattern,
        floor: f64,
        projection: Projection,
        link_options: LinkOptions,
    ) -> Toolpath {
        let op = OpInput {
            op: OpId(id.into()),
            tool: ToolId(tool.into()),
            chart,
            pattern,
            region: None,
            policy: &Fixed(self.index.axis),
            projection,
            collision_response: CollisionResponse::Fail,
            fit_located_arcs: false,
            allowance: 0.0,
            depth: floor,
            feeds: MoveFeeds {
                cut: FEED,
                lead: 100.0,
                plunge: 60.0,
                ramp: 90.0,
                link: 120.0,
                retract: 160.0,
                rapid: None,
            },
            clearance_margin: 1.5,
            parameters: Default::default(),
        };
        let start = Instant::now();
        let fixtures = self
            .case
            .fixtures
            .iter()
            .map(|fixture| FixtureMesh {
                name: &fixture.name,
                mesh: &fixture.mesh,
                clearance_mm: 0.0,
                retract_over: false,
            })
            .collect::<Vec<_>>();
        let result = chain::draft_and_link(
            &op,
            PlanInput {
                part: &self.case.part,
                fixtures: &fixtures,
                assembly: &self.case.tool(tool).unwrap().assembly().unwrap(),
                machine: self.machine,
                setup: self.setup,
                tolerance: budget(),
                stock: self.stock,
                link_options,
                cancellation: Default::default(),
            },
        );
        eprintln!(
            "{} {id} plan {:.3} ms",
            self.machine.machine().name,
            start.elapsed().as_secs_f64() * 1000.0
        );
        let path = result
            .unwrap_or_else(|error| panic!("{id}: {error:?}"))
            .path;
        assert!(path.cutting_length() > 0.0, "{id} emitted no cut");
        path
    }

    fn facing(&self, id: &str, floor: f64) -> Toolpath {
        let direction = LineDirection::Zigzag;
        self.run(
            id,
            "flat",
            &PlaneChart::new(self.index.frame),
            &Facing {
                params: FacingParams {
                    floor,
                    stepdown: 0.4,
                    stepover: 0.52,
                    angle: 0.0,
                    direction,
                    cut_direction: CutDirection::Climb,
                    overhang: 0.08,
                    lead_off: 0.08,
                    finish_depth: None,
                    finish_feed_mm_min: None,
                },
                feed_mm_min: FEED,
                part: &self.case.part,
                blank: None,
                keep_outs: &[],
                assembly: None,
                stand_off: &[],
            },
            floor,
            Projection::CheckOnly,
            facing::link_options(direction),
        )
    }

    fn contour(
        &self,
        id: &str,
        boundary: Contour2,
        top: f64,
        floor: f64,
    ) -> (Toolpath, StockReport) {
        let contour = Contour {
            boundaries: vec![Boundary {
                contour: boundary,
                side: Side::Outside,
            }],
            top,
            floor,
            stepdown: 0.30,
            radial_stock: 0.0,
            direction: Direction::Climb,
            finishing: None,
            spring_pass: false,
            tabs: None,
            ordering: Ordering::ByLoop,
            compensation: Compensation::Computer,
            overlap: 0.0,
        };
        let pattern = contour.from_stock(StockCutting {
            finish_stepover: 0.10,
            rough_stepover: 0.25,
            rough_stepdown: 0.30,
            rough_feed: 160.0,
            slot_stepdown: 0.12,
            slot_feed: 100.0,
        });
        let links = {
            let mut policy = contour.link_options(Lead::Line(0.55), Lead::Line(0.55));
            policy.entry.styles = entry_links().entry.styles;
            policy.stock.margin = 0.02;
            policy
        };
        let path = self.run(
            id,
            "flat",
            &PlaneChart::new(self.index.frame),
            &pattern,
            floor,
            Projection::CheckOnly,
            links,
        );
        (path, pattern.report())
    }

    fn trace(&self, floor: f64) -> Toolpath {
        // A continuous serpentine guide. The crossovers are outside the blank.
        let path = Polyline2::new(
            (-3..=3)
                .flat_map(|row| {
                    let end = if row % 2 == 0 { 1.7 } else { -1.7 };
                    [
                        Point2::new(-end, f64::from(row) * 0.36),
                        Point2::new(end, f64::from(row) * 0.36),
                    ]
                })
                .collect(),
        )
        .unwrap();
        self.run(
            "trace",
            "flat",
            &PlaneChart::new(self.index.frame),
            &Trace {
                path: TracePath::Continuous(path),
                start_level: floor,
                final_level: floor,
                stepdown: Some(0.25),
                cut_feed_mm_min: FEED,
                plunge_entry_mm_min: None,
                ramp_angle_rad: None,
            },
            floor,
            Projection::CheckOnly,
            trace::link_options(),
        )
    }

    fn parallel(&self, top: f64) -> Toolpath {
        self.run(
            "parallel",
            "ball",
            &PlaneChart::new(self.index.frame)
                .with_domain(Aabb2 {
                    min: Point2::splat(-0.83),
                    max: Point2::splat(0.83),
                })
                .unwrap(),
            &ParallelFinish {
                angle: 0.0,
                stepover: 0.28,
                direction: CuttingDirection::Zigzag,
            },
            top - 0.05,
            Projection::ChartNormal,
            entry_links(),
        )
    }

    fn waterline(&self) -> Toolpath {
        let bvh = Bvh::new(&self.case.part);
        let waterline = Waterline {
            part: &bvh,
            allowance: 0.0,
            stepdown: 0.13,
            detect_flats: false,
            flat_angle_tolerance: 0.02,
            stepover: 0.20,
            max_scallop: None,
        };
        self.run(
            "waterline",
            "flat0.9",
            &PlaneChart::new(self.index.frame),
            &waterline.fixed(self.index.axis, FEED),
            0.01,
            Projection::ChartNormal,
            LinkOptions {
                schedule: chipwise_camcore::link::ScheduleOptions {
                    ordering: OrderingMode::ByRegion,
                    ..Default::default()
                },
                entry: chipwise_camcore::link::EntryOptions {
                    styles: vec![
                        EntryStyle::FromOutsideStock { max_distance: 7.0 },
                        EntryStyle::RampAlongPass {
                            ramp_angle: 35.0_f64.to_radians(),
                        },
                        EntryStyle::RampZigzag {
                            ramp_angle: 35.0_f64.to_radians(),
                        },
                        EntryStyle::Helix {
                            radius_fraction: 0.4,
                            ramp_angle: 35.0_f64.to_radians(),
                        },
                    ],
                    ..Default::default()
                },
                ..Default::default()
            },
        )
    }
}

fn entry_links() -> LinkOptions {
    LinkOptions {
        entry: chipwise_camcore::link::EntryOptions {
            styles: vec![
                EntryStyle::FromOutsideStock { max_distance: 8.0 },
                EntryStyle::RampAlongPass { ramp_angle: 0.6 },
                EntryStyle::RampZigzag { ramp_angle: 0.6 },
                EntryStyle::Helix {
                    radius_fraction: 0.25,
                    ramp_angle: 0.35,
                },
            ],
            ..Default::default()
        },
        ..Default::default()
    }
}

fn rectangle(x: f64, y: f64) -> Contour2 {
    Contour2::from_bulges(
        &[[-x, -y, 0.0], [x, -y, 0.0], [x, y, 0.0], [-x, y, 0.0]],
        true,
        1e-9,
    )
    .unwrap()
}

fn circle(radius: f64) -> Contour2 {
    Contour2::from_bulges(&[[-radius, 0.0, 1.0], [radius, 0.0, 1.0]], true, 1e-9).unwrap()
}

fn push(
    case: &mut Case,
    mut path: Toolpath,
    faces: &[&str],
    machine: &MachineModel,
    setup: &Setup,
) {
    if let Some(previous) = case.operations.last() {
        connect(&previous.path, &mut path, machine, setup, bounds(case)).unwrap();
    }
    case.operations.push(Operation {
        path,
        allowance_mm: 0.0,
        target_faces: faces.iter().map(|name| (*name).into()).collect(),
    });
}

fn clone_paths(case: &Case) -> Vec<Toolpath> {
    case.operations.iter().map(|op| op.path.clone()).collect()
}

fn lower_and_post(
    case: &Case,
    machine: &MachineModel,
    setup: &Setup,
) -> Result<(chain::LowerOutput, PostOutput), chipwise_chain::Failure> {
    let paths = clone_paths(case);
    let assemblies = case
        .tools
        .iter()
        .map(|tool| (tool.id().to_owned(), tool.assembly().unwrap()))
        .collect::<BTreeMap<_, _>>();
    let lowering_tools = assemblies
        .iter()
        .map(|(id, assembly)| {
            (
                id.clone(),
                LowerTool {
                    assembly,
                    axis_lever_mm: None,
                },
            )
        })
        .collect();
    let assignments = case
        .tools
        .iter()
        .map(|tool| {
            (
                tool.id().to_owned(),
                ToolAssignment {
                    number: tool.number(),
                    length_register: tool.number(),
                    comment: None,
                },
            )
        })
        .collect();
    let mut setup = setup.clone();
    setup.gauge_lengths.extend(
        assemblies
            .iter()
            .map(|(id, assembly)| (id.clone(), assembly.reach())),
    );
    let scene = coupon_scene(case);
    chain::lower_and_post(
        LowerInput {
            paths: &paths,
            machine,
            setup: &setup,
            tolerance: budget(),
            scene: &scene,
            stock: &blank(case),
            tools: &lowering_tools,
        },
        PostInput {
            dialect: "iso-tcp",
            assignments: &assignments,
            work_offset: WorkOffset::G54,
            header_comments: &[],
        },
    )
}

fn replay(case: &Case, artifacts: (chain::LowerOutput, PostOutput)) -> (PostedReplay, Metrics) {
    let replay = chipwise_gate::decode_posted(artifacts.0, artifacts.1, SPACING)
        .unwrap()
        .simulate(case)
        .unwrap();
    let metrics = replay.measure(case, SPACING).unwrap();
    (replay, metrics)
}

fn gates(case: &Case, replay: &PostedReplay, metrics: &Metrics) {
    let failures = standard_gates(case, metrics)
        .into_iter()
        .chain(replay.fidelity_gates.iter().cloned())
        .filter(|gate| !gate.pass)
        .collect::<Vec<Gate>>();
    assert!(failures.is_empty(), "{failures:#?}");
    assert!(
        metrics.gouge_max_mm <= TOLERANCE,
        "gouge {:.6} mm at {:?}",
        metrics.gouge_max_mm,
        metrics.gouge_location
    );
    assert!(metrics.removed_volume_mm3 > 0.0);
    assert!(
        metrics
            .joint_limit_margin
            .is_some_and(|margin| margin >= 0.0)
    );
    eprintln!(
        "{} posted {:.3} mm³ removed, {:.4} mm gouge, {} collisions, {:?} scoped leftover",
        case.id,
        metrics.removed_volume_mm3,
        metrics.gouge_max_mm,
        metrics.collisions.len(),
        metrics
            .per_operation
            .iter()
            .map(|(id, snapshot)| (
                id,
                snapshot
                    .faces
                    .values()
                    .map(|dev| dev.leftover_max_mm)
                    .fold(0.0, f64::max)
            ))
            .collect::<Vec<_>>(),
    );
}

fn commit(stock: &DexelStock, path: &Toolpath, case: &Case) -> DexelStock {
    let mut tools = ToolTable::new();
    let tool = case.tool(&path.tool.0).unwrap();
    tools.insert(path.tool.clone(), tool.assembly().unwrap());
    let next = stock
        .commit(
            path,
            &tools,
            CommitOptions {
                budget: budget(),
                ..CommitOptions::default()
            },
        )
        .unwrap();
    assert!(next.last_commit().unwrap().collisions.is_empty());
    next
}

fn start_stock(case: &Case) -> DexelStock {
    DexelStock::from_analytic(
        &blank(case),
        DexelSettings {
            spacing: Some(SPACING),
            finish_tolerance: TOLERANCE,
        },
    )
    .unwrap()
}

fn four_flat() -> Case {
    let shape = Fixture::box_from_bounds(
        "four-flat",
        Point3::new(-1.8, -1.3, -1.3),
        Point3::new(1.8, 1.3, 1.3),
    )
    .unwrap();
    let mut case = Case::from_mesh(
        "indexed/four-flat",
        "Four flat faces on a rotary block",
        shape.mesh,
        StockShape::Box {
            min: [-2.0, -1.58, -1.58],
            max: [2.0, 1.58, 1.58],
        },
    );
    case.tolerance_mm = TOLERANCE;
    for (name, id) in [("a0", 1), ("a90", 4), ("a180", 0), ("a270", 2)] {
        case.face_sets.insert(name.into(), [FaceId(id)].into());
    }
    case.tools.push(tool(ToolKind::FlatEndmill));
    // Safe jaws lie outside cutting and reposition X ranges.
    case.fixtures.push(
        Fixture::box_from_bounds(
            "rotary vise jaw",
            Point3::new(-5.0, -0.9, -0.9),
            Point3::new(-4.0, 0.9, 0.9),
        )
        .unwrap(),
    );
    case
}

fn four_flat_paths(case: &mut Case, machine: &MachineModel, setup: &Setup) {
    let mut stock = start_stock(case);
    let blank = blank(case);
    let mut near = [0.0; 6];
    let mut roughing_rings = 0;
    for (angle, face) in [(0.0, "a0"), (90.0, "a90"), (180.0, "a180"), (270.0, "a270")] {
        let index = index(machine, setup, a_axis(angle), near);
        near = index.joints;
        let planner = Planner {
            case,
            machine,
            setup,
            stock: if angle == 0.0 { &blank } else { &stock },
            index: &index,
        };
        let face_path = planner.facing(&format!("face-{face}"), 1.3);
        if angle == 90.0 {
            let reset = Planner {
                stock: &blank,
                ..planner
            };
            let on_blank = reset.facing("face-a90-reset-stock", 1.3);
            eprintln!(
                "A90 stock handoff: {:.3} mm cutting against committed stock, {:.3} mm against blank",
                face_path.cutting_length(),
                on_blank.cutting_length()
            );
            assert!(
                on_blank.cutting_length() > face_path.cutting_length() + 0.15,
                "rest path {} mm versus {} mm on reset blank",
                face_path.cutting_length(),
                on_blank.cutting_length(),
            );
        }
        stock = commit(&stock, &face_path, case);
        push(case, face_path, &[face], machine, setup);

        let planner = Planner {
            case,
            machine,
            setup,
            stock: &stock,
            index: &index,
        };
        let (path, report) =
            planner.contour(&format!("contour-{face}"), rectangle(1.8, 1.3), 1.31, 1.00);
        roughing_rings += report.rough_rings;
        stock = commit(&stock, &path, case);
        push(case, path, &[face], machine, setup);
    }
    assert!(
        roughing_rings > 0,
        "stock-aware contour must run a pass-3 ring"
    );
    // Revisit A0 with a lower pass on the axial end wall, where the first
    // profile stopped at Z1.00. A prior flat probe must stay cleared.
    let index = index(machine, setup, a_axis(0.0), near);
    let planner = Planner {
        case,
        machine,
        setup,
        stock: &stock,
        index: &index,
    };
    let (path, _) = planner.contour("return-a0", rectangle(1.8, 1.3), 1.00, 0.68);
    push(case, path, &["a0"], machine, setup);
}

fn verify_index_words(lower: &chain::LowerOutput, case: &Case) {
    let moves = lower.lowered.moves().collect::<Vec<_>>();
    for (operation, expected) in [0.0, 0.0, 90.0, 90.0, 180.0, 180.0, 270.0, 270.0, 360.0]
        .into_iter()
        .enumerate()
    {
        let cuts = moves
            .iter()
            .filter(|motion| motion.op == operation && motion.semantic == MoveKind::Cut)
            .collect::<Vec<_>>();
        assert!(!cuts.is_empty(), "{}", case.operations[operation].path.op.0);
        assert!(
            cuts.iter().all(|motion| {
                (motion.from[3] - expected).abs() < 1e-6 && (motion.to[3] - expected).abs() < 1e-6
            }),
            "{} did not hold A{expected}",
            case.operations[operation].path.op.0
        );
    }
    assert_eq!(
        lower.lowered.items.iter().filter(|item| {
            matches!(item, LoweredItem::Reposition(reposition) if reposition.expanded.iter().any(|motion| motion.from[3] != motion.to[3]))
        }).count(),
        4
    );
}

#[test]
fn four_flat_facing_and_contour_preserve_stock_at_four_indexes() {
    let mut case = four_flat();
    let machine = profiles::named("xyza-table").unwrap();
    let setup = Setup {
        work_offset: Some([12.0, -6.0, 5.0]),
        ..Setup::default()
    };
    let start = Instant::now();
    four_flat_paths(&mut case, &machine, &setup);
    eprintln!(
        "four-flat total plan with stock commits: {:.3} ms",
        start.elapsed().as_secs_f64() * 1000.0
    );
    let (lowered, posted) = lower_and_post(&case, &machine, &setup).unwrap();
    verify_index_words(&lowered, &case);
    eprintln!("four-flat arc counts: {:?}", posted.arcs);
    assert!(posted.arcs.posted > 0);
    // The generic fourth axis has no TCP, so the pivot post writes machine
    // coordinates: each index is a turn of the table, then plain arcs.
    assert!(!machine.has_tcp());
    assert!(posted.program.text.lines().any(|line| {
        line.split_whitespace()
            .any(|word| word == "G2" || word == "G3")
    }));
    assert!(!posted.program.text.contains("G43.4") && !posted.program.text.contains("M428"));
    assert_eq!(
        posted
            .program
            .machine_config
            .rotary_a
            .as_ref()
            .unwrap()
            .initial_deg,
        0.0
    );
    for word in ["A90", "A180", "A270", "A360"] {
        assert!(
            posted
                .program
                .text
                .split_whitespace()
                .any(|value| value == word),
            "missing {word}"
        );
    }
    let (replay, metrics) = replay(&case, (lowered, posted));
    gates(&case, &replay, &metrics);
    for angle in [0.0, 90.0, 180.0, 270.0] {
        let normal = Vec3::from_array(a_axis(angle));
        let face = normal * 1.30;
        let witness = face + normal * 0.15;
        assert!(
            !replay
                .sweep
                .simulation
                .contains(witness.to_array(), metrics.cycle_time_s),
            "unmachined allowance at A{angle}: {witness}"
        );
        let inner = face - normal * 0.12;
        assert!(
            replay
                .sweep
                .simulation
                .contains(inner.to_array(), metrics.cycle_time_s),
            "gouged face A{angle}: {inner}"
        );
        let axial_wall = Vec3::X * 1.92 + normal * 1.15;
        assert!(
            !replay
                .sweep
                .simulation
                .contains(axial_wall.to_array(), metrics.cycle_time_s),
            "contour missed end wall at A{angle}: {axial_wall}"
        );
    }
    let return_wall = Point3::new(1.92, 0.0, 0.81);
    assert!(
        !replay
            .sweep
            .simulation
            .contains(return_wall.to_array(), metrics.cycle_time_s)
    );
}

fn cylinder_mesh(radius: f64, bottom: f64, top: f64) -> TriMesh {
    const SIDES: usize = 48;
    let rim = |height| {
        (0..SIDES).map(move |i| {
            let (sin, cos) = (TAU * i as f64 / SIDES as f64).sin_cos();
            Point3::new(radius * cos, radius * sin, height)
        })
    };
    let mut points = rim(bottom).chain(rim(top)).collect::<Vec<_>>();
    points.extend([Point3::Z * bottom, Point3::Z * top]);
    let mut triangles = Vec::new();
    let mut ids = Vec::new();
    for i in 0..SIDES {
        let a = i as u32;
        let b = ((i + 1) % SIDES) as u32;
        let c = SIDES as u32;
        triangles.extend([
            [a, b, b + c],
            [a, b + c, a + c],
            [2 * c, b, a],
            [2 * c + 1, a + c, b + c],
        ]);
        ids.extend([FaceId(1), FaceId(1), FaceId(2), FaceId(3)]);
    }
    TriMesh::new(
        points,
        triangles,
        ids,
        (1..=3)
            .map(|id| FaceInfo {
                id: FaceId(id),
                hint: SurfaceHint::Freeform,
            })
            .collect(),
        MeshBuildOptions::default(),
    )
    .unwrap()
}

fn housing() -> Case {
    let mut case = Case::from_mesh(
        "indexed/housing",
        "Cylindrical boss on the angled housing face",
        cylinder_mesh(0.80, 0.0, 0.70),
        StockShape::Cylinder {
            start: [0.0, 0.0, 0.0],
            end: [0.0, 0.0, 1.0],
            radius: 1.04,
        },
    );
    case.tolerance_mm = TOLERANCE;
    case.face_sets.insert("top".into(), [FaceId(3)].into());
    case.face_sets.insert("wall".into(), [FaceId(1)].into());
    case.tools
        .extend([tool(ToolKind::FlatEndmill), tool(ToolKind::BallEndmill)]);
    case
}

fn map_case(case: &Case, index: &Index) -> Case {
    let matrix = index.frame.to_matrix();
    let rotation = Rigid::<Part, Part>::from_axes(
        matrix.w_axis.truncate(),
        Unit3::new(matrix.x_axis.truncate()).unwrap(),
        Unit3::new(matrix.y_axis.truncate()).unwrap(),
        1e-9,
    )
    .unwrap();
    case.transformed(&rotation).unwrap()
}

fn run_isolated(
    machine: &MachineModel,
    setup: &Setup,
    index: &Index,
    base: &Case,
    operation: impl FnOnce(Planner<'_>) -> (Toolpath, &'static str),
) -> (Case, String, Metrics) {
    let mut case = map_case(base, index);
    let stock = blank(&case);
    let (path, target) = operation(Planner {
        case: &case,
        machine,
        setup,
        stock: &stock,
        index,
    });
    push(&mut case, path, &[target], machine, setup);
    let artifacts = lower_and_post(&case, machine, setup).unwrap();
    let text = artifacts.1.program.text.clone();
    let (replay, metrics) = replay(&case, artifacts);
    gates(&case, &replay, &metrics);
    (case, text, metrics)
}

fn compound_axis() -> [f64; 3] {
    Unit3::new(Vec3::new(0.22, -0.31, 1.0))
        .unwrap()
        .get()
        .to_array()
}

fn each_nontrivial_index(
    base: &Case,
    a_angle: f64,
    operation: impl Fn(Planner<'_>) -> (Toolpath, &'static str),
) {
    let setup = Setup::default();
    for profile in [
        "xyza-table",
        "xyzac-table-table",
        "xyzbc-head-table",
        "xyzbc-head-head",
        "xyzac-tight",
    ] {
        let machine = profiles::named(profile).unwrap();
        let direction = if profile == "xyza-table" {
            a_axis(a_angle)
        } else {
            compound_axis()
        };
        let index = index(&machine, &setup, direction, [0.0; 6]);
        assert!(index.joints[3..].iter().any(|angle| angle.abs() > 10.0));
        run_isolated(&machine, &setup, &index, base, &operation);
    }
}

#[test]
fn facing_and_trace_post_at_each_machine_family() {
    let base = housing();
    each_nontrivial_index(&base, 45.0, |planner| {
        (planner.facing("facing", 0.70), "top")
    });
    each_nontrivial_index(&base, 45.0, |planner| (planner.trace(0.70), "top"));
}

#[test]
fn stock_aware_contour_posts_at_each_machine_family() {
    each_nontrivial_index(&housing(), 45.0, |planner| {
        let (path, report) = planner.contour("contour", circle(0.80), 1.00, 0.0);
        assert!(report.rough_rings > 0);
        (path, "wall")
    });
}

#[test]
fn parallel_posts_at_each_machine_family() {
    let mut case = housing();
    if let StockShape::Cylinder { ref mut radius, .. } = case.stock {
        *radius = 0.80;
    }
    each_nontrivial_index(&case, 45.0, |planner| (planner.parallel(0.70), "top"));
}

#[test]
fn waterline_posts_at_each_machine_family() {
    let mut cone = chipwise_camcheck::cases()
        .into_iter()
        .find(|case| case.id == "coupon/cone-frustum/flat0.9")
        .unwrap();
    cone.operations.clear();
    cone.mutations.clear();
    cone.tolerance_mm = TOLERANCE;
    cone.tools[0].definition.geometry.flute_length = Some(2.8);
    each_nontrivial_index(&cone, 17.0, |planner| (planner.waterline(), "cone"));
}

fn housing_paths(machine: &MachineModel, setup: &Setup) -> (Case, Index) {
    let index = index(machine, setup, compound_axis(), [0.0; 6]);
    let mut case = map_case(&housing(), &index);
    let stock = blank(&case);
    let mut snapshot = start_stock(&case);
    let face = Planner {
        case: &case,
        machine,
        setup,
        stock: &stock,
        index: &index,
    }
    .facing("housing-face", 0.82);
    snapshot = commit(&snapshot, &face, &case);
    push(&mut case, face, &["top"], machine, setup);
    case.operations.last_mut().unwrap().allowance_mm = 0.12;
    let (profile, rough) = Planner {
        case: &case,
        machine,
        setup,
        stock: &snapshot,
        index: &index,
    }
    .contour("housing-contour", circle(0.8), 0.83, 0.0);
    assert!(rough.rough_rings > 0);
    snapshot = commit(&snapshot, &profile, &case);
    push(&mut case, profile, &["wall"], machine, setup);
    let path = Planner {
        case: &case,
        machine,
        setup,
        stock: &snapshot,
        index: &index,
    }
    .parallel(0.70);
    push(&mut case, path, &["top"], machine, setup);
    (case, index)
}

#[test]
fn compound_housing_posted_replay_and_thread_determinism() {
    let machine = profiles::named("xyzac-table-table").unwrap();
    let setup = Setup::default();
    let run = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                let start = Instant::now();
                let (case, index) = housing_paths(&machine, &setup);
                eprintln!(
                    "housing total plan ({threads} threads): {:.3} ms",
                    start.elapsed().as_secs_f64() * 1000.0
                );
                let (lowered, posted) = lower_and_post(&case, &machine, &setup).unwrap();
                assert!(index.joints[3].abs() > 10.0 && index.joints[5].abs() > 10.0);
                assert!(
                    lowered
                        .lowered
                        .moves()
                        .filter(|motion| motion.semantic == MoveKind::Cut)
                        .all(|motion| {
                            (motion.to[3] - index.joints[3]).abs() < 1e-6
                                && (motion.to[5] - index.joints[5]).abs() < 1e-6
                        })
                );
                assert!(posted.arcs.canonical > 0);
                assert_eq!(posted.arcs.posted, 0);
                assert!(
                    lowered.lowered.max_tessellation_deviation_mm
                        <= budget().share(chipwise_geom::tolerance::ToleranceStage::Tessellation)
                );
                let text = posted.program.text.clone();
                let (replay, metrics) = replay(&case, (lowered, posted));
                gates(&case, &replay, &metrics);
                text
            })
    };
    assert_eq!(run(1), run(4));
}

fn thickness(replay: &PostedReplay, index: &Index, xy: Point2, z: f64) -> f64 {
    let point = index
        .frame
        .apply_point(PointIn::new(xy.extend(z)))
        .into_inner();
    chipwise_camcheck::gate::signed_thickness(&replay.sweep.simulation, point, index.axis)
        .unwrap()
        .unwrap()
}

#[test]
fn angled_facing_matches_the_three_axis_result_on_a_prerotated_part() {
    let setup = Setup::default();
    let machine = profiles::named("xyza-table").unwrap();
    let base = housing();
    let tilted = index(&machine, &setup, a_axis(37.0), [0.0; 6]);
    let xyz = profiles::named("xyz").unwrap();
    let neutral = index(&xyz, &setup, a_axis(0.0), [0.0; 6]);
    let execute = |machine, index: &Index| {
        let mut case = map_case(&base, index);
        let stock = blank(&case);
        let path = Planner {
            case: &case,
            machine,
            setup: &setup,
            stock: &stock,
            index,
        }
        .facing("metamorphic-facing", 0.70);
        let inverse = index.frame.inverse();
        let cuts = path
            .spans
            .iter()
            .filter_map(|span| {
                let Span::ConstantAxis { axis, moves } = span else {
                    return None;
                };
                assert!(axis.angle_to(&index.axis) < 1e-9);
                Some(
                    moves
                        .iter()
                        .filter(|movement| movement.kind == MoveKind::Cut)
                        .map(|movement| {
                            [movement.curve.start(), movement.curve.end()]
                                .map(|point| inverse.apply_point(PointIn::new(point)).into_inner())
                        }),
                )
            })
            .flatten()
            .collect::<Vec<_>>();
        push(&mut case, path, &["top"], machine, &setup);
        let artifacts = lower_and_post(&case, machine, &setup).unwrap();
        let (replay, metrics) = replay(&case, artifacts);
        gates(&case, &replay, &metrics);
        (replay, cuts)
    };
    let (indexed, indexed_cuts) = execute(&machine, &tilted);
    let (vertical, vertical_cuts) = execute(&xyz, &neutral);
    assert_eq!(indexed_cuts.len(), vertical_cuts.len());
    for (indexed, vertical) in indexed_cuts.into_iter().zip(vertical_cuts) {
        for (a, b) in indexed.into_iter().zip(vertical) {
            assert!(a.distance(b) <= TOLERANCE, "{a:?} != {b:?}");
        }
    }
    for xy in [
        Point2::ZERO,
        Point2::new(-0.35, 0.35),
        Point2::new(0.25, -0.32),
    ] {
        let a = thickness(&indexed, &tilted, xy, 0.65);
        let b = thickness(&vertical, &neutral, xy, 0.65);
        assert!((a - b).abs() <= TOLERANCE, "{xy:?}: {a} vs {b}");
    }
}

#[test]
fn fixed_z_neutral_matches_three_axis_cut_bytes() {
    let setup = Setup::default();
    let base = housing();
    let run = |profile| {
        let machine = profiles::named(profile).unwrap();
        let resolved = index(&machine, &setup, a_axis(0.0), [0.0; 6]);
        let (_, text, _) = run_isolated(&machine, &setup, &resolved, &base, |planner| {
            (planner.contour("contour", circle(0.8), 1.0, 0.0).0, "wall")
        });
        let feed_blocks = text
            .lines()
            .filter(|line| {
                matches!(
                    line.split_whitespace().next(),
                    Some("G1" | "G2" | "G3" | "G17" | "G18" | "G19")
                )
            })
            .map(str::to_owned)
            .collect::<Vec<_>>();
        assert!(!feed_blocks.is_empty());
        feed_blocks
    };
    // Fixed Z uses the same cutting blocks. The rotary profile still emits
    // a TCP prologue and declares initialized rotary axes.
    let xyz = run("xyz");
    let rotary = run("xyzac-table-table");
    assert_eq!(xyz.len(), rotary.len());
    for (a, b) in xyz.iter().zip(&rotary) {
        assert_eq!(a, b);
    }
}

#[test]
fn wrong_rotary_sign_leaves_the_intended_face_uncut() {
    let mut case = four_flat();
    let machine = profiles::named("xyza-table").unwrap();
    let setup = Setup::default();
    let stock = blank(&case);
    let top = index(&machine, &setup, a_axis(0.0), [0.0; 6]);
    let wrong = index(&machine, &setup, a_axis(-90.0), top.joints);
    let first = Planner {
        case: &case,
        machine: &machine,
        setup: &setup,
        stock: &stock,
        index: &top,
    }
    .facing("top", 1.3);
    push(&mut case, first, &["a0"], &machine, &setup);
    let wrong_path = Planner {
        case: &case,
        machine: &machine,
        setup: &setup,
        stock: &stock,
        index: &wrong,
    }
    .facing("wrong-sign", 1.3);
    push(&mut case, wrong_path, &["a90"], &machine, &setup);
    let (_, metrics) = replay(&case, lower_and_post(&case, &machine, &setup).unwrap());
    let gate = standard_gates(&case, &metrics)
        .into_iter()
        .find(|gate| gate.name == "leftover/wrong-sign/a90")
        .unwrap();
    assert!(!gate.pass);
    let at = gate.location.unwrap();
    assert_eq!(at.op_id.as_deref(), Some("wrong-sign"));
    assert!(at.point_mm.unwrap().y > 1.3);
    eprintln!(
        "wrong-sign leftover: {:?} mm against {:.3?} mm",
        gate.value, gate.limit
    );
}

#[test]
fn explicit_rotary_words_follow_the_physical_sign_and_short_winding() {
    let machine = profiles::named("xyza-table").unwrap();
    let setup = Setup::default();
    let mut near = [0.0; 6];
    near[3] = 271.0;
    let resolved = resolve(
        &machine,
        &setup,
        Some(Orientation::Rotary {
            a: Some(0.0),
            b: None,
            c: None,
        }),
        near,
    )
    .unwrap();
    assert!((resolved.joints[3] - 360.0).abs() < 1e-8);
    assert!(resolved.axis.angle_to(&Unit3::Z) < 1e-9);
}

fn two_indexes() -> (Case, MachineModel, Setup) {
    let mut case = four_flat();
    let machine = profiles::named("xyza-table").unwrap();
    let setup = Setup::default();
    let stock = blank(&case);
    for (angle, name) in [(0.0, "a0"), (90.0, "a90")] {
        let index = index(&machine, &setup, a_axis(angle), [0.0; 6]);
        let operation = Planner {
            case: &case,
            machine: &machine,
            setup: &setup,
            stock: &stock,
            index: &index,
        }
        .facing(name, 1.3);
        push(&mut case, operation, &[name], &machine, &setup);
    }
    (case, machine, setup)
}

#[test]
fn dropping_the_lowered_reposition_fails_post_continuity() {
    let (case, machine, setup) = two_indexes();
    let (mut lowered, _) = lower_and_post(&case, &machine, &setup).unwrap();
    let count = lowered.lowered.items.len();
    lowered.lowered.items.retain(|item| !matches!(
        item,
        LoweredItem::Reposition(reposition) if reposition.expanded.iter().any(|motion| motion.from[3] != motion.to[3])
    ));
    assert_eq!(lowered.lowered.items.len() + 1, count);
    let error = chain::post(
        &lowered,
        PostInput {
            dialect: "iso-tcp",
            assignments: &BTreeMap::from([(
                "flat".into(),
                ToolAssignment {
                    number: 1,
                    length_register: 1,
                    comment: None,
                },
            )]),
            work_offset: WorkOffset::G54,
            header_comments: &[],
        },
    )
    .unwrap_err();
    assert_eq!(error.stage, chipwise_chain::Stage::Post);
    assert!(error.detail.contains("a90"), "{error:?}");
    eprintln!("dropped reposition: {error}");
}

#[test]
fn projecting_vise_jaw_blocks_the_middle_of_the_reposition() {
    let (mut case, machine, setup) = two_indexes();
    // Compare the same local reposition search with and without the jaw.
    // Job lowering also parks above the entire rotary sweep, which would
    // change the reference turn before the obstruction is introduced.
    let assembly = case.tools[0].assembly().unwrap();
    let stock = blank(&case);
    let paths = clone_paths(&case);
    let (clear, options) = {
        let original_scene = coupon_scene(&case);
        let clearance =
            chipwise_camcore::link::lowering_clearance(&original_scene, &assembly, Some(&stock))
                .unwrap();
        let options = chipwise_kinematics::LowerOptions {
            tolerance: budget(),
            clearance_radius_mm: clearance.clearance_radius_mm(),
            ..Default::default()
        };
        let clear =
            chipwise_kinematics::lower(&paths, &machine, &setup, &options, Some(&clearance))
                .unwrap();
        (clear, options)
    };
    let turn = clear
        .moves()
        .find(|motion| motion.from[3] < 45.0 && motion.to[3] >= 45.0)
        .unwrap();
    let t = (45.0 - turn.from[3]) / (turn.to[3] - turn.from[3]);
    let park_tip = Point3::new(turn.from[0], turn.from[1], turn.from[2])
        .lerp(Point3::new(turn.to[0], turn.to[1], turn.to[2]), t);
    let half_turn_axis = Vec3::from_array(a_axis(45.0));
    let jaw_center = park_tip + half_turn_axis * 4.6;
    case.fixtures.push(
        Fixture::box_from_bounds(
            "projecting vise jaw",
            jaw_center - Vec3::splat(0.28),
            jaw_center + Vec3::splat(0.28),
        )
        .unwrap(),
    );

    let scene = coupon_scene(&case);
    let clearance =
        chipwise_camcore::link::lowering_clearance(&scene, &assembly, Some(&stock)).unwrap();
    let kinematics = machine.kinematics(&setup).unwrap();
    let turns = clear
        .moves()
        .filter(|motion| motion.from[3] != motion.to[3])
        .collect::<Vec<_>>();
    let start = turns.first().unwrap().from;
    let end = turns.last().unwrap().to;
    let tip = |[x, y, z, ..]: Joints| Point3::new(x, y, z);
    let axis = |joints| Unit3::new(Vec3::from_array(kinematics.forward(joints).axis)).unwrap();
    assert!(clearance.pose_margin(tip(start), axis(start)) > 0.0);
    assert!(clearance.pose_margin(tip(end), axis(end)) > 0.0);

    let gauge = assembly.reach();
    let carriage = |joints| tip(kinematics.joints_for_tip(tip(joints).to_array(), joints, gauge));
    let expected = carriage(start);
    assert!(
        turns
            .iter()
            .all(|motion| carriage(motion.to).distance(expected) < 1e-8)
    );
    // With room to retract the machine can park higher and clear the jaw.
    let passes =
        chipwise_kinematics::lower(&paths, &machine, &setup, &options, Some(&clearance)).unwrap();
    let parking = |program: &chipwise_kinematics::Lowered| {
        program
            .items
            .iter()
            .find_map(|item| match item {
                LoweredItem::Reposition(turn)
                    if turn.expanded.iter().any(|m| m.from[3] != m.to[3]) =>
                {
                    Some(turn.via)
                }
                _ => None,
            })
            .expect("index reposition")
    };
    assert_ne!(parking(&passes), parking(&clear));
    let restricted = chipwise_kinematics::LowerOptions {
        rewind_distance_mm: 0.001,
        ..options
    };
    // Restrict the lift and pin the physical winding. The holder crosses
    // the jaw at +45° even though both endpoints are clear.
    let exact = chipwise_kinematics::LowerOptions {
        indexed_rotaries: BTreeMap::from([("a0".into(), start), ("a90".into(), end)]),
        exact_index_windings: true,
        ..restricted.clone()
    };
    assert_eq!((start[3], end[3]), (0., 90.));
    assert!(clearance.pose_margin(park_tip, Unit3::new(half_turn_axis).unwrap()) < 0.);
    let error =
        chipwise_kinematics::lower(&paths, &machine, &setup, &exact, Some(&clearance)).unwrap_err();
    let chipwise_kinematics::LoweringError::RepositionBlocked { at } = error else {
        panic!("{error:?}");
    };
    assert_eq!(at.op_id.0, "a90");
    assert_eq!(at.span, 0);
    assert!(
        at.tip.distance(park_tip) < 2.0,
        "{at}, mid-turn tip {park_tip}"
    );
    eprintln!("jaw blockage at {at}");

    // Without the physical pin the same restricted park can turn the other
    // way. Check the whole emitted turn independently of path_clear and the
    // rotation certificate. Half the part-frame chord plus the assembly
    // radius times half the unwrapped angle bounds any material point's
    // displacement from the midpoint, throughout each coordinated move.
    let other = chipwise_kinematics::lower(&paths, &machine, &setup, &restricted, Some(&clearance))
        .unwrap();
    assert_eq!(parking(&other), parking(&clear));
    // On this single table axis the tip rotates about the machine pivot.
    // Each chord stays in the same enclosing ball. Include the gauge when
    // bounding carriage travel between the stationary commanded endpoints.
    let pivot = Point3::from_array(machine.rotaries()[0].pivot);
    let extent = pivot.length() + tip(start).distance(pivot) + gauge;
    assert!(
        machine
            .linear()
            .iter()
            .all(|j| j.contains(-extent) && j.contains(extent))
    );
    let mut joint = start;
    let mut min_margin = f64::INFINITY;
    for turn in other.moves().filter(|m| m.from[3] != m.to[3]) {
        assert_eq!(turn.from, joint);
        assert!(matches!(
            turn.motion,
            chipwise_kinematics::TcpMotion::Rapid | chipwise_kinematics::TcpMotion::Linear
        ));
        let next = turn.to;
        assert!(next[3] < joint[3] && machine.rotaries()[0].travel.contains(next[3]));
        assert!(carriage(next).distance(expected) < 1e-8);
        assert!(pivot.length() + tip(next).distance(pivot) + gauge <= extent + 1e-8);
        let mid = std::array::from_fn(|i| joint[i].midpoint(next[i]));
        let sweep = tip(joint).distance(tip(next))
            + clearance.clearance_radius_mm() * (joint[3] - next[3]).to_radians();
        let margin = clearance.pose_margin(tip(mid), axis(mid)) - sweep / 2.;
        assert!(margin > 0., "A{} to A{} margin {margin}", joint[3], next[3]);
        min_margin = min_margin.min(margin);
        joint = next;
    }
    eprintln!("reverse turn clearance at least {min_margin:.4} mm");
    assert_eq!(joint[3], -270.);
    assert!(tip(joint).distance(tip(end)) < 1e-8);
    assert!(axis(joint).angle_to(&axis(end)) < 1e-9);

    // The open negative turn is not available on a shorter-travel machine.
    let mut limited = machine.machine().clone();
    limited.rotaries[0].winding_limit_deg = Some(180.);
    let limited = MachineModel::from_machine(&limited).unwrap();
    let error = chipwise_kinematics::lower(&paths, &limited, &setup, &restricted, Some(&clearance))
        .expect_err("the winding limit excludes the reverse turn");
    assert!(matches!(
        error,
        chipwise_kinematics::LoweringError::RepositionBlocked { .. }
    ));

    drop(clearance);
    drop(scene);

    // Also obstruct the reverse turn, retaining the same reachable endpoints.
    let reverse = other
        .moves()
        .find(|m| m.from[3] > -135. && m.to[3] <= -135.)
        .unwrap();
    let center = tip(reverse.to) + axis(reverse.to).get() * 4.6;
    case.fixtures.push(
        Fixture::box_from_bounds(
            "opposite vise jaw",
            center - Vec3::splat(0.28),
            center + Vec3::splat(0.28),
        )
        .unwrap(),
    );
    let both = coupon_scene(&case);
    let blocked =
        chipwise_camcore::link::lowering_clearance(&both, &assembly, Some(&stock)).unwrap();
    assert!(blocked.pose_margin(tip(start), axis(start)) > 0.);
    assert!(blocked.pose_margin(tip(end), axis(end)) > 0.);
    assert!(blocked.pose_margin(tip(reverse.to), axis(reverse.to)) < 0.);
    let error = chipwise_kinematics::lower(&paths, &machine, &setup, &restricted, Some(&blocked))
        .expect_err("both directions are blocked");
    assert!(matches!(
        error,
        chipwise_kinematics::LoweringError::RepositionBlocked { .. }
    ));
}

fn coupon_scene(case: &Case) -> chipwise_contact::ClearanceScene<'_> {
    let mut scene = chipwise_contact::ClearanceScene::new();
    scene.add_part("coupon", &case.part, 0.0, 0.0).unwrap();
    for fixture in &case.fixtures {
        scene
            .add_mesh(
                &fixture.name,
                chipwise_contact::ObstacleKind::Fixture,
                &fixture.mesh,
                0.0,
            )
            .unwrap();
    }
    scene
}
