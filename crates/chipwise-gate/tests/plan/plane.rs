use std::collections::BTreeMap;

use chipwise_camcheck::{Case, Fixture, Operation};
use chipwise_camcore::{
    axis::{AxisCtx, AxisPolicy, AxisRequest, Fixed, PassPoint},
    chart::PlaneChart,
    pattern::{DirectionHint, LineDirection, ParallelLines, Pass, PassInfo, Pattern, PatternCtx},
    pipeline::PlanError,
};
use chipwise_chain::{self as chain, LowerInput, LowerTool, PlanInput, PostInput};
use chipwise_dexel::stock::StockShape;
use chipwise_gate::{GateRun, Slice};
use chipwise_geom::{
    Aabb3, FaceId, Part, Point2, Point3, Region2, Rigid, Unit3, Vec3, glam::DQuat,
    tolerance::ToleranceBudget,
};
use chipwise_kinematics::{Setup, profiles};
use chipwise_post::{WorkOffset, tcp::ToolAssignment};
use chipwise_stockview::{AnalyticStock, StockBlank};
use chipwise_toolpath::{MoveKind, Span, Toolpath};
use chipwise_tools::ToolKind;

use super::{cut_spans, operation, stock_entry, tool};

const TILT_DEG: f64 = 18.0;
const ROWS: ParallelLines = ParallelLines {
    angle: 0.0,
    stepover: 0.8,
    direction: LineDirection::OneWay,
    extend: 0.0,
};

fn tilt(degrees: f64) -> Unit3 {
    Unit3::new(DQuat::from_rotation_x(degrees.to_radians()) * Vec3::Z).unwrap()
}

fn part() -> Case {
    let min = Point3::new(-2.0, -1.6, -1.0);
    let max = Point3::new(2.0, 1.6, 0.0);
    let mut case = Case::from_mesh(
        "gate/plane",
        "Plane scanned with a ball cutter",
        Fixture::box_from_bounds("plane", min, max).unwrap().mesh,
        StockShape::Box {
            min: min.to_array(),
            max: (max + Vec3::Z * 0.35).to_array(),
        },
    );
    case.face_sets.insert("top".into(), [FaceId(1)].into());
    case.tools.push(tool(ToolKind::BallEndmill, 2.0, 3.0));
    case
}

fn verify(
    pattern: &dyn Pattern,
    policy: &dyn AxisPolicy,
    machine: &str,
    dialect: &str,
    setup: Setup,
) -> GateRun {
    let case = part();
    let frame = Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap();
    let chart = PlaneChart::new(frame);
    let region = Region2::rectangle(Point2::new(-2.0, -1.6), Point2::new(2.0, 1.6)).unwrap();
    let mut operation = operation(&case, "plane-lines", &chart, pattern, policy);
    operation.region = Some(&region);
    GateRun::verify_twice(&Slice {
        preparation: &[],
        case: &case,
        operation: &operation,
        machine,
        dialect,
        setup,
        assembly: None,
        target_faces: &["top".into()],
        spacing_mm: 0.12,
        link_options: stock_entry(),
    })
    .unwrap_or_else(|err| panic!("{machine}/{dialect}: {err}"))
}

#[test]
fn plane_lines_z_up_and_tilted_fixed_axis() {
    let rotation = DQuat::from_rotation_x(-TILT_DEG.to_radians());
    let mount = Rigid::<Part, Part>::from_rotation_translation(rotation, Vec3::ZERO).unwrap();
    let tilted_setup = Setup {
        work_from_part: mount.to_matrix().transpose().to_cols_array(),
        ..Setup::default()
    };
    for (axis, setup) in [(Unit3::Z, Setup::default()), (tilt(TILT_DEG), tilted_setup)] {
        let report = verify(&ROWS, &Fixed(axis), "xyz", "iso-tcp", setup);
        for span in cut_spans(&report.canonical.unwrap()) {
            assert!(matches!(span, Span::ConstantAxis { axis: cut_axis, .. }
                if axis.angle_to(cut_axis) < 1e-8));
        }
    }
}

#[test]
fn prepared_slice_measures_removal_after_preparation() {
    let case = part();
    let policy = Fixed(Unit3::Z);
    let frame = Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap();
    let chart = PlaneChart::new(frame);
    let region = Region2::rectangle(Point2::new(-2.0, -1.6), Point2::new(2.0, 1.6)).unwrap();
    let mut finish = operation(&case, "plane-finish", &chart, &ROWS, &policy);
    finish.region = Some(&region);
    finish.allowance = 0.06;
    let mut slice = Slice {
        preparation: &[],
        case: &case,
        operation: &finish,
        machine: "xyz",
        dialect: "iso-tcp",
        setup: Setup::default(),
        assembly: None,
        target_faces: &["top".into()],
        spacing_mm: 0.12,
        link_options: stock_entry(),
    };
    let prep = verify(&ROWS, &policy, "xyz", "iso-tcp", Setup::default());
    let preparation = [Operation {
        path: prep.canonical.unwrap(),
        allowance_mm: 0.01,
        target_faces: Vec::new(),
    }];
    assert!(
        GateRun::run(&slice)
            .gates
            .iter()
            .any(|gate| gate.name == "stock_removed" && gate.pass)
    );
    slice.preparation = &preparation;
    let report = GateRun::run(&slice);
    let removed = report
        .gates
        .iter()
        .find(|gate| gate.name == "stock_removed");
    assert!(
        removed.is_some_and(|gate| !gate.pass),
        "{:?}",
        report.failure
    );
}

#[test]
fn public_chain_matches_gate_z_up_linuxcnc() {
    let case = part();
    let frame = Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap();
    let chart = PlaneChart::new(frame);
    let region = Region2::rectangle(Point2::new(-2.0, -1.6), Point2::new(2.0, 1.6)).unwrap();
    let mut operation = operation(&case, "plane-lines", &chart, &ROWS, &Fixed(Unit3::Z));
    operation.region = Some(&region);

    let tool = &case.tools[0];
    let assembly = tool.assembly().unwrap();
    let machine = profiles::named("xyz").unwrap();
    let gauge_length = tool
        .definition
        .assembly_gauge_length(tool.holder.as_ref())
        .unwrap_or_else(|| assembly.reach());
    let mut setup = Setup {
        work_offset: Some([0.0; 3]),
        gauge_lengths: BTreeMap::from([(operation.tool.0.clone(), gauge_length)]),
        ..Setup::default()
    };
    let tolerance = ToleranceBudget::finishing()
        .scaled_to(case.tolerance_mm)
        .unwrap();
    let StockShape::Box { min, max } = case.stock else {
        panic!("plane fixture needs box stock");
    };
    let stock = AnalyticStock::new(
        StockBlank::Box(Aabb3 {
            min: min.into(),
            max: max.into(),
        }),
        tolerance.total(),
    )
    .unwrap();
    let input = || PlanInput {
        part: &case.part,
        fixtures: &[],
        assembly: &assembly,
        machine: &machine,
        setup: &setup,
        tolerance,
        stock: &stock,
        link_options: stock_entry(),
        cancellation: Default::default(),
    };
    // Direct hosts know startup at planning time. A host that chooses it
    // after planning must get exactly the same events and limits.
    let start = Some(chain::OperationStart {
        rpm: 7200.0,
        direction: chipwise_toolpath::SpindleDirection::Ccw,
        coolant: Some(chipwise_toolpath::CoolantMode::Mist),
    });
    let direct = chain::plan_and_link(&operation, input(), start)
        .unwrap()
        .into_path();
    let draft = chain::draft_and_link(&operation, input()).unwrap();
    let delayed = draft.finish(start).unwrap();
    assert_eq!(&*direct, delayed.path().as_ref());
    assert_eq!(direct.options(), delayed.path().options());
    assert_eq!(direct.options().axis_lever, assembly.reach());
    assert_eq!(direct.options().budget, tolerance);
    let planned = chain::plan_and_link(&operation, input(), None).unwrap();
    let run = |paths: &[Toolpath],
               setup: &Setup,
               tools: &BTreeMap<String, LowerTool<'_>>,
               assignments: &BTreeMap<String, ToolAssignment>| {
        chain::lower_and_post(
            LowerInput {
                paths,
                machine: &machine,
                setup,
                tolerance,
                scene: planned.scene(),
                stock: &stock,
                tools,
            },
            PostInput {
                dialect: "linuxcnc-tcp",
                assignments,
                work_offset: WorkOffset::G54,
                header_comments: std::slice::from_ref(&case.title),
            },
        )
        .unwrap()
    };
    let lower_tool = || LowerTool {
        assembly: &assembly,
        axis_lever_mm: None,
    };
    let mut tools = BTreeMap::from([(operation.tool.0.clone(), lower_tool())]);
    let mut assignments = BTreeMap::from([(
        operation.tool.0.clone(),
        ToolAssignment {
            number: tool.number(),
            length_register: tool.number(),
            comment: Some(operation.tool.0.clone()),
        },
    )]);
    let (lowering, posted) = run(
        std::slice::from_ref(planned.path().as_ref()),
        &setup,
        &tools,
        &assignments,
    );
    let report = verify(
        &ROWS,
        &Fixed(Unit3::Z),
        "xyz",
        "linuxcnc-tcp",
        setup.clone(),
    );
    assert_eq!(
        report.posted_text.as_deref(),
        Some(posted.program.text.as_str())
    );
    chipwise_gate::decode_posted(lowering, posted, 0.12).unwrap();

    // Run the same path with a second physical tool of matching geometry.
    let mut second = Toolpath::clone(planned.path());
    second.op.0.push_str("-second");
    second.tool.0.push_str("-second");
    setup
        .gauge_lengths
        .insert(second.tool.0.clone(), gauge_length);
    tools.insert(second.tool.0.clone(), lower_tool());
    let second_number = tool.number() + 1;
    assignments.insert(
        second.tool.0.clone(),
        ToolAssignment {
            number: second_number,
            length_register: second_number,
            comment: None,
        },
    );
    let paths = [Toolpath::clone(planned.path()), second];
    let (lowering, posted) = run(&paths, &setup, &tools, &assignments);
    assert_eq!(lowering.lowered.ops, paths.map(|path| path.op));
    let changes: Vec<_> = posted
        .program
        .tool_changes
        .iter()
        .map(|t| t.number)
        .collect();
    assert_eq!(changes, [tool.number(), second_number]);
    chipwise_gate::decode_posted(lowering, posted, 0.12).unwrap();
}

struct IndexedRows;

impl Pattern for IndexedRows {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let mut forward = ROWS.generate(ctx)?;
        let first_reverse_id = forward.iter().map(|pass| pass.info().id).max().unwrap_or(0) + 1;
        let reverse: Vec<_> = forward
            .iter()
            .enumerate()
            .map(|(i, pass)| {
                let Pass::Chart {
                    info,
                    path,
                    projection,
                } = pass
                else {
                    unreachable!("parallel lines generate chart passes");
                };
                let mut path = path.clone();
                path.segments.reverse();
                for segment in &mut path.segments {
                    *segment = segment.reversed();
                }
                Pass::Chart {
                    info: PassInfo {
                        id: first_reverse_id + i as u32,
                        direction: DirectionHint::Reverse,
                        ..*info
                    },
                    path,
                    projection: projection.clone(),
                }
            })
            .collect();
        forward.extend(reverse);
        Ok(forward)
    }
}

impl AxisPolicy for IndexedRows {
    fn axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> AxisRequest {
        let angle = if at.feed_direction.get().x < 0.0 {
            -TILT_DEG
        } else {
            TILT_DEG
        };
        Fixed(tilt(angle)).axis(at, ctx)
    }
}

#[test]
fn plane_lines_at_two_a_angles_share_one_stock_run() {
    let report = verify(
        &IndexedRows,
        &IndexedRows,
        "xyza-table",
        "linuxcnc-tcp",
        Setup::default(),
    );
    let canonical = report.canonical.unwrap();
    assert!(
        canonical
            .spans
            .iter()
            .any(|span| matches!(span, Span::Reposition { from, to, .. }
        if from.axis.angle_to(&to.axis) > 2.0 * (TILT_DEG - 1.0).to_radians()))
    );
    let lowered = report.lowered.unwrap();
    let cuts: Vec<_> = lowered
        .moves()
        .filter(|motion| motion.semantic == MoveKind::Cut)
        .collect();
    let cut_passes = |angle: f64| {
        cuts.iter()
            .filter(|motion| (motion.to[3] - angle).abs() < 1e-7)
            .filter_map(|motion| motion.tag.as_ref()?.pass)
            .collect::<std::collections::BTreeSet<_>>()
    };
    let first = cut_passes(-TILT_DEG);
    let second = cut_passes(TILT_DEG);
    assert!(first.len() >= 2);
    assert_eq!(first.len(), second.len());
    assert!(first.is_disjoint(&second));
    assert!(report.posted_text.unwrap().split_whitespace().any(|word| {
        word.strip_prefix('A')
            .is_some_and(|value| value.parse::<f64>().is_ok())
    }));
}
