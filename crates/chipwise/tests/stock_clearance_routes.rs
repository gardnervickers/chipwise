//! The same four cuts can leave either a thin pillar or clear air at the
//! same sampling grid. Read the post's crossing height on the tested route.
use chipwise_camcore::{
    axis::{Admissible, SolverAxes},
    chart::PlaneChart,
    link::{LinkOptions, StandardLinker, lowering_clearance},
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::{CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanError, Stage},
};
use chipwise_contact::ClearanceScene;
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{
    Aabb3, Bvh, Curve3, FaceId, FaceInfo, MeshBuildOptions, Point3, Rigid, SurfaceHint, TriMesh,
    Unit3, Vec3, glam::DQuat, tolerance::ToleranceBudget,
};
use chipwise_kinematics::{LowerOptions, Setup, lower, profiles};
use chipwise_post::{WorkOffset, tcp};
use chipwise_sim::motion::decode_with_tools;
use chipwise_stockview::{CommitOptions, DexelSettings, DexelStock, StockBlank, ToolTable};
use chipwise_toolpath::{
    CycleKind, Feed, HoleCycle, HoleTarget, MachineEvent, Move, MoveKind, OpId, Span,
    SpindleDirection, ToolId, Toolpath,
};

const LOW: f64 = 0.625;
const HIGH: f64 = 3.625;

struct Empty;

impl Pattern for Empty {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Ok(Vec::new())
    }
}
fn operation(chart: &PlaneChart) -> OpInput<'_> {
    OpInput {
        op: OpId("linked clearance".into()),
        tool: ToolId("cutter".into()),
        chart,
        region: None,
        policy: &SolverAxes,
        projection: Default::default(),
        fit_located_arcs: false,
        pattern: &Empty,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: 1.0,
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
    let triangles = vec![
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
    ];
    let face = FaceId(0);
    TriMesh::new(
        vertices,
        triangles,
        vec![face; 12],
        vec![FaceInfo {
            id: face,
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap()
}

fn p(x: f64, y: f64, z: f64) -> Point3 {
    Point3::new(x, y, z)
}
fn bounds(min: Point3, max: Point3) -> Aabb3 {
    Aabb3 { min, max }
}

fn settings(h: f64) -> DexelSettings {
    DexelSettings {
        spacing: Some(h),
        finish_tolerance: 0.01,
    }
}

fn flat(radius: f64, flute: f64) -> Assembly {
    assembly(
        CutterShape::Flat {
            diameter: 2.0 * radius,
        },
        flute,
        radius,
    )
}

fn assembly(shape: CutterShape, flute: f64, shank: f64) -> Assembly {
    Assembly::new(
        Cutter::new(shape, flute).unwrap(),
        AssemblyGeometry {
            stickout: flute + 2.0,
            shank_diameter: shank * 2.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

fn id(name: &str) -> ToolId {
    ToolId(name.into())
}

fn path(name: &str, tool: &str, spans: Vec<Span>) -> Toolpath {
    Toolpath {
        op: OpId(name.into()),
        tool: id(tool),
        spans,
        tolerance: Default::default(),
    }
}

fn movement(from: Point3, to: Point3, kind: MoveKind, rate: f64) -> Move {
    Move {
        curve: Curve3::line(from, to).unwrap(),
        kind,
        feed: Feed::PerMinute(rate),
        tag: Default::default(),
    }
}

fn lines(axis: Unit3, nodes: &[Point3]) -> Span {
    Span::ConstantAxis {
        axis,
        moves: nodes
            .windows(2)
            .map(|s| movement(s[0], s[1], MoveKind::Cut, 600.))
            .collect(),
    }
}

#[derive(Clone, Copy)]
enum Prefix {
    Pillar,
    Clear,
    LowBlank,
}

#[derive(Clone, Copy)]
enum Query {
    BetweenHoles,
    AcrossY,
    BlockedStation,
    BlockedFinish,
}

fn transfer_height(
    prefix: Prefix,
    pitch: f64,
    phase: f64,
    base: bool,
    query: Query,
) -> Result<f64, PlanError> {
    let a = p(-phase, -phase, 0.);
    let b = p(
        4. + phase,
        4. + phase,
        if matches!(prefix, Prefix::LowBlank) {
            0.125
        } else {
            1.
        },
    );
    let initial = DexelStock::new(StockBlank::Box(bounds(a, b)), settings(pitch)).unwrap();
    let drill = flat(
        if matches!(query, Query::AcrossY) {
            0.3
        } else {
            0.45
        },
        3.,
    );
    let mut tools = ToolTable::new();
    tools.insert(id("flat"), flat(2., 3.));
    let stock = match prefix {
        Prefix::LowBlank => initial,
        Prefix::Pillar | Prefix::Clear => {
            let (lo, hi) = match prefix {
                Prefix::Pillar => (-0.1, 4.1),
                Prefix::Clear => (0.1, 3.9),
                Prefix::LowBlank => unreachable!(),
            };
            let z = if base { 0.125 } else { -0.125 };
            let nodes = [
                p(lo, lo, z),
                p(hi, lo, z),
                p(hi, hi, z),
                p(lo, hi, z),
                p(lo, lo, z),
            ];
            let cut = initial
                .commit(
                    &path("preparation", "flat", vec![lines(Unit3::Z, &nodes)]),
                    &tools,
                    CommitOptions::default(),
                )
                .unwrap();
            let report = cut.last_commit().unwrap();
            assert_eq!(report.move_count, 4);
            assert!(report.collisions.is_empty());
            cut
        }
    };
    let part = box_mesh(p(0., 0., 0.), p(4., 4., 0.02));
    let mut scene = ClearanceScene::new();
    scene.add_part("part", &part, 0., 0.).unwrap();
    let env = PlanEnv {
        part: &part,
        part_bvh: &Bvh::new(&part),
        scene: &scene,
        pose_obstacles: None,
        assembly: &drill,
        admissible: &Admissible::All,
        tolerance: ToleranceBudget::finishing(),
        stock: Some(&stock),
        cancellation: Default::default(),
        progress: None,
    };
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    let job = operation(&chart);
    let cycle = HoleCycle {
        kind: CycleKind::Drill,
        feed: Feed::PerMinute(100.),
        dwell_s: None,
        peck: None,
        reentry: None,
        lift: None,
        shift: None,
        shift_angle: None,
        pitch: None,
    };
    let first = if matches!(query, Query::BlockedStation) {
        2.
    } else {
        0.8
    };
    let holes = [first, 3.2].map(|x| {
        let top = if matches!(query, Query::AcrossY) {
            p(2., x, LOW)
        } else {
            p(x, 2., LOW)
        };
        (
            cycle,
            HoleTarget {
                top,
                depth: LOW - 0.075,
                retract: HIGH - LOW,
            },
        )
    });
    let finish = matches!(query, Query::BlockedFinish).then(|| p(2., 2., LOW));
    let mut spans = StandardLinker::new(LinkOptions::default(), Some(&stock)).link_cycles(
        Unit3::Z,
        &holes,
        finish,
        &job,
        &env,
    )?;
    spans.insert(
        0,
        Span::Event(MachineEvent::Spindle {
            rpm: 1200.,
            direction: SpindleDirection::Cw,
        }),
    );
    let toolpath = path("linked clearance", "cutter", spans);
    let machine = profiles::named("xyz").unwrap();
    let start = holes[0].1.top;
    let setup = Setup {
        work_offset: Some([0.; 3]),
        start_joints: Some([start.x, start.y, HIGH, 0., 0., 0.]),
        gauge_lengths: [("cutter".into(), drill.gauge_length())].into(),
        ..Setup::default()
    };
    let options = LowerOptions::default();
    let certificate = lowering_clearance(&scene, &drill, Some(&stock)).unwrap();
    let lowered = lower(&[toolpath], &machine, &setup, &options, Some(&certificate)).unwrap();
    let request = tcp::Request {
        lowered: &lowered,
        machine: &machine,
        setup: &setup,
        tools: &[(
            "cutter".into(),
            tcp::ToolAssignment {
                number: 1,
                length_register: 1,
                comment: None,
            },
        )]
        .into(),
        operation_names: &[("linked clearance".into(), "transfer".into())].into(),
        work_offset: WorkOffset::G54,
        header_comments: &[],
        lowering_options: Some(&options),
    };
    let posted = tcp::post(
        &request,
        tcp::lookup("iso-tcp").unwrap().as_ref(),
        &tcp::Options::default(),
    )
    .unwrap();
    let kin = machine.kinematics(&setup).unwrap();
    let read = decode_with_tools(
        &posted.text,
        &posted.machine_config,
        kin.as_ref(),
        &[],
        None,
        &posted.gauge_lengths,
    );
    assert!(read.findings.is_empty(), "{:?}", read.findings);
    assert_eq!(read.tools, [1]);

    let mut crossings = read.moves.iter().filter_map(|motion| {
        let from = motion.pose(kin.as_ref(), 0.).tip;
        let to = motion.pose(kin.as_ref(), 1.).tip;
        let height = motion.pose(kin.as_ref(), 0.5).tip[2];
        (motion.is_non_cutting()
            && (if matches!(query, Query::AcrossY) {
                to[1] - from[1]
            } else {
                to[0] - from[0]
            }) > 1.)
            .then_some(height)
    });
    let height = crossings.next().expect("posted inter-hole rapid");
    assert!(crossings.next().is_none(), "unexpected extra crossing");
    Ok(height)
}

#[test]
fn hidden_pillar_cannot_approve_low_transfer() {
    let mut low_crossings = Vec::new();
    for (label, base, query) in [
        ("attached", true, Query::BetweenHoles),
        ("baseless", false, Query::BetweenHoles),
        ("other direction and tool", true, Query::AcrossY),
    ] {
        match transfer_height(Prefix::Pillar, 0.5, 0., base, query) {
            Ok(height) if height < HIGH - 1e-6 => low_crossings.push((label, height)),
            Ok(_) => {}
            Err(refusal) => assert_eq!(refusal.stage, Stage::Linking, "{refusal:?}"),
        }
    }
    assert!(
        low_crossings.is_empty(),
        "unsafe posted crossings: {low_crossings:?}"
    );
}

#[test]
fn shifted_grid_and_fine_grid_preserve_valid_high_path() {
    for (phase, pitch) in [(0.25, 0.5), (0., 0.1)] {
        let height =
            transfer_height(Prefix::Pillar, pitch, phase, true, Query::BetweenHoles).unwrap();
        assert!(height >= HIGH - 1e-6, "{phase} {pitch}: {height}");
    }
}

#[test]
fn genuinely_clear_stock_preserves_low_path() {
    for (prefix, base, query) in [
        (Prefix::Clear, true, Query::BetweenHoles),
        (Prefix::Clear, false, Query::BetweenHoles),
        (Prefix::Clear, true, Query::AcrossY),
        (Prefix::LowBlank, true, Query::BetweenHoles),
    ] {
        let height = transfer_height(prefix, 0.5, 0., base, query).unwrap();
        assert!((height - LOW).abs() < 1e-6, "posted at Z{height}");
    }
}

#[test]
fn station_and_finish_inside_pillar_cannot_be_approved() {
    let mut approved = Vec::new();
    for (label, query) in [
        ("R plane", Query::BlockedStation),
        ("finish", Query::BlockedFinish),
    ] {
        match transfer_height(Prefix::Pillar, 0.5, 0., true, query) {
            Ok(_) => approved.push(label),
            Err(refusal) => assert_eq!(refusal.stage, Stage::Linking, "{refusal:?}"),
        }
    }
    assert!(
        approved.is_empty(),
        "approved poses inside the pillar: {approved:?}"
    );
}
