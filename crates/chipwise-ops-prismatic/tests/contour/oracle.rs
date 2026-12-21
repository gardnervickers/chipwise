use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use chipwise_camcheck::{
    Case, CaseReport, L4Options, NamedTransform, Operation, RunOptions, Tier, check_case_with_l4,
    gate::Gate,
    posted::{PostedCase, post_case},
    run_case_with_l4,
};
use chipwise_camcore::{
    axis::{AxisPolicy, Fixed, MachineAdmissible},
    chart::{Chart, PlaneChart},
    link::{EntryStyle, StandardLinker},
    pattern::Pattern,
    pipeline::{self, CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanError, Projection},
};
use chipwise_contact::ClearanceScene;
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{
    Aabb3, Bvh, Part, Rigid, Unit3, Vec3, glam::DQuat, tolerance::ToleranceBudget,
};
use chipwise_kinematics::{Setup, TcpMotion, profiles};
use chipwise_ops_prismatic::contour::{Contour, Lead, StockCutting};
use chipwise_stockview::{AnalyticStock, StockBlank, StockView};
use chipwise_toolpath::{Move, MoveKind, OpId, PoseSample, Span, ToolId, Toolpath};

pub const SPACING: f64 = 0.06;
const MOUNT: &str = "compound-mount";

pub struct Run {
    pub machine: &'static str,
    pub mounting: Option<Rigid<Part, Part>>,
    pub spacing: f64,
    pub entry: Vec<EntryStyle>,
    pub lead_in: Lead,
    pub lead_out: Lead,
    pub protect_part: bool,
}

impl Run {
    pub fn xyz() -> Self {
        Self {
            machine: "xyz",
            mounting: None,
            spacing: SPACING,
            entry: vec![
                EntryStyle::FromOutsideStock { max_distance: 8.0 },
                EntryStyle::RampAlongPass {
                    ramp_angle: 25.0_f64.to_radians(),
                },
                EntryStyle::RampZigzag {
                    ramp_angle: 25.0_f64.to_radians(),
                },
                EntryStyle::Helix {
                    radius_fraction: 0.25,
                    ramp_angle: 20.0_f64.to_radians(),
                },
            ],
            lead_in: Lead::None,
            lead_out: Lead::None,
            protect_part: true,
        }
    }

    fn l4(&self) -> L4Options<'_> {
        L4Options {
            setup: self.mounting.map(|_| MOUNT),
            ..L4Options::new(self.machine)
        }
    }

    fn mounted_case(&self, case: &Case) -> Case {
        let mut copy = case.clone();
        if let Some(rigid) = self.mounting {
            copy.transforms = vec![NamedTransform {
                name: MOUNT.into(),
                rigid,
            }];
        }
        copy
    }
}

pub fn plane() -> PlaneChart {
    PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap())
}

pub fn plan(
    case: &Case,
    pattern: &Contour,
    run: &Run,
    policy: &dyn AxisPolicy,
    chart: &dyn Chart,
) -> Result<Toolpath, PlanError> {
    plan_timed(case, pattern, run, policy, chart).map(|(path, _)| path)
}

pub fn plan_timed(
    case: &Case,
    pattern: &Contour,
    run: &Run,
    policy: &dyn AxisPolicy,
    chart: &dyn Chart,
) -> Result<(Toolpath, Duration), PlanError> {
    plan_pattern(case, pattern, pattern, run, policy, chart, None)
}

pub fn plan_stock(
    case: &Case,
    profile: &Contour,
    cutting: StockCutting,
    run: &Run,
) -> Result<(Toolpath, Duration), PlanError> {
    plan_pattern(
        case,
        profile,
        &profile.from_stock(cutting),
        run,
        &Fixed(Unit3::Z),
        &plane(),
        None,
    )
}

pub fn plan_in_process(
    case: &Case,
    profile: &Contour,
    pattern: &dyn Pattern,
    run: &Run,
    stock: &dyn StockView,
) -> Result<Toolpath, PlanError> {
    plan_pattern(
        case,
        profile,
        pattern,
        run,
        &Fixed(Unit3::Z),
        &plane(),
        Some(stock),
    )
    .map(|(path, _)| path)
}

fn plan_pattern(
    case: &Case,
    profile: &Contour,
    pattern: &dyn Pattern,
    run: &Run,
    policy: &dyn AxisPolicy,
    chart: &dyn Chart,
    incoming: Option<&dyn StockView>,
) -> Result<(Toolpath, Duration), PlanError> {
    let start = Instant::now();
    let mut scene = ClearanceScene::new();
    if run.protect_part {
        scene.add_part("target", &case.part, 0.0, 0.0).unwrap();
    }
    let tool = &case.tools[0];
    let assembly = tool.assembly().unwrap();
    let machine = profiles::named(run.machine).unwrap();
    let mount = run
        .mounting
        .unwrap_or_else(Rigid::identity)
        .to_matrix()
        .transpose()
        .to_cols_array();
    let setup = Setup {
        work_from_part: mount,
        ..Setup::default()
    };
    let tolerance = ToleranceBudget::finishing()
        .scaled_to(case.tolerance_mm)
        .unwrap();
    let stock = match case.stock {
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
    let stock = AnalyticStock::new(stock, tolerance.total()).unwrap();
    let stock = incoming.unwrap_or(&stock);
    let mut env = PlanEnv {
        part: &case.part,
        part_bvh: &Bvh::new(&case.part),
        scene: &scene,
        assembly: &assembly,
        admissible: &MachineAdmissible {
            model: &machine,
            setup: &setup,
        },
        pose_obstacles: None,
        tolerance,
        stock: Some(stock),
        cancellation: Default::default(),
        progress: None,
    };
    let operation = OpInput {
        op: OpId("profile".into()),
        tool: ToolId(tool.id().into()),
        chart,
        region: None,
        pattern,
        policy,
        projection: Projection::CheckOnly,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: profile.floor,
        feeds: MoveFeeds {
            cut: 240.0,
            lead: 120.0,
            plunge: 80.0,
            ramp: 120.0,
            link: 240.0,
            retract: 180.0,
            rapid: None,
        },
        clearance_margin: 1.0,
        parameters: Default::default(),
    };
    let mut links = profile.link_options(run.lead_in, run.lead_out);
    links.entry.styles.clone_from(&run.entry);
    links.stock.margin = 0.02;
    let result = pipeline::plan(
        &operation,
        &mut env,
        &StandardLinker::new(links, Some(stock)),
    );
    let elapsed = start.elapsed();
    eprintln!(
        "{} on {} planned in {:.3} ms",
        case.id,
        run.machine,
        elapsed.as_secs_f64() * 1e3
    );
    result.map(|linked| (linked.path, elapsed))
}

pub fn cuts(path: &Toolpath) -> impl Iterator<Item = &Move> {
    path.spans
        .iter()
        .flat_map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves.as_slice(),
            _ => &[],
        })
        .filter(|movement| movement.kind == MoveKind::Cut)
}

pub fn simultaneous_cuts(path: &Toolpath) -> impl Iterator<Item = &PoseSample> {
    path.spans
        .iter()
        .flat_map(|span| match span {
            Span::Simultaneous { samples, .. } => samples.as_slice(),
            _ => &[],
        })
        .filter(|sample| sample.kind == MoveKind::Cut)
}

pub fn assign(case: &mut Case, path: Toolpath, targets: &[&str]) {
    case.operations = vec![Operation {
        path,
        allowance_mm: 0.0,
        target_faces: targets.iter().map(|target| (*target).to_owned()).collect(),
    }];
}

fn evaluate(
    case: &Case,
    run: &Run,
    tier: Tier,
    plan_time: Option<Duration>,
    export_baseline: bool,
) -> CaseReport {
    let point_count = case.operations[0]
        .path
        .spans
        .iter()
        .map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves.len(),
            Span::Simultaneous { samples, .. } => samples.len(),
            _ => 0,
        })
        .sum();
    let case = run.mounted_case(case);
    let run_posted = if export_baseline {
        run_case_with_l4
    } else {
        check_case_with_l4
    };
    let mut report = run_posted(
        &case,
        &RunOptions {
            tier,
            spacing_mm: Some(run.spacing),
            point_count: Some(point_count),
            plan_time_s: plan_time.map(|time| time.as_secs_f64()),
            ..RunOptions::default()
        },
        run.l4(),
    )
    .unwrap();
    if let Some(metrics) = &report.metrics {
        let strict_gouge = Gate::at_most(
            "gouge/tolerance",
            "gouge_max_mm",
            Some(metrics.gouge_max_mm),
            case.tolerance_mm,
            metrics.gouge_location.clone(),
        );
        report.passed &= strict_gouge.pass;
        report.gates.push(strict_gouge);
        let removal = Gate::at_least(
            "stock_removed",
            "removed_volume_mm3",
            Some(metrics.removed_volume_mm3),
            run.spacing.powi(3),
            None,
        );
        report.passed &= removal.pass;
        report.gates.push(removal);
    }
    report
}

pub fn verify(
    case: &mut Case,
    path: Toolpath,
    run: &Run,
    targets: &[&str],
    tier: Tier,
    plan_time: Duration,
) -> CaseReport {
    assign(case, path, targets);
    let report = evaluate(
        case,
        run,
        tier,
        Some(plan_time),
        baseline_directory().is_some(),
    );
    let failures: Vec<_> = report.gates.iter().filter(|gate| !gate.pass).collect();
    assert!(report.passed, "{}: {failures:#?}", case.id);
    report
}

pub fn fails(case: &Case, path: Toolpath, run: &Run, gate_name: &str) {
    let mut mutated = case.clone();
    mutated.operations[0].path = path;
    let report = evaluate(&mutated, run, Tier::Fast, None, false);
    let failed = report
        .gates
        .iter()
        .find(|gate| gate.name == gate_name)
        .unwrap();
    assert!(!failed.pass, "{failed:?}");
    let witness = failed.location.as_ref().expect("mutation failure location");
    assert!(witness.point_mm.is_some(), "{failed:?}");
    if gate_name == "gouge/tolerance" {
        assert_eq!(witness.op_id.as_deref(), Some("profile"), "{failed:?}");
        assert!(
            witness.span.is_some() && witness.item.is_some(),
            "{failed:?}"
        );
    }
    eprintln!("{} rejected by {failed:?}", case.id);
}

pub fn program(case: &Case, run: &Run) -> PostedCase {
    post_case(&run.mounted_case(case), run.l4()).unwrap()
}

pub fn post(case: &Case, run: &Run) -> String {
    program(case, run).program.text
}

pub fn arc_gate(case: &Case, run: &Run, minimum: usize) -> Result<(), String> {
    let program = program(case, run);
    let lines: Vec<_> = program.program.text.lines().collect();
    let (lowered, posted) = program
        .lowered
        .moves()
        .zip(&program.program.move_lines)
        .filter(|(movement, _)| {
            movement.semantic == MoveKind::Cut && matches!(movement.motion, TcpMotion::Arc { .. })
        })
        .fold((0, 0), |(lowered, posted), (_, mapping)| {
            let count = mapping.lines.map_or(0, |range| {
                lines[range.first - 1..range.last]
                    .iter()
                    .filter(|line| {
                        line.split_whitespace()
                            .any(|word| matches!(word, "G2" | "G3"))
                    })
                    .count()
            });
            (lowered + 1, posted + count)
        });
    eprintln!(
        "{} contains {lowered} lowered and {posted} posted cut arcs",
        case.id
    );
    (lowered >= minimum && posted >= minimum)
        .then_some(())
        .ok_or_else(|| {
            format!("{lowered} lowered and {posted} posted cut arcs, expected {minimum} each")
        })
}

fn baseline_directory() -> Option<PathBuf> {
    std::env::var_os("CHIPWISE_CONTOUR_METRICS_DIR").map(PathBuf::from)
}

pub fn baseline(name: &str, report: &CaseReport) {
    let Some(directory) = baseline_directory() else {
        return;
    };
    std::fs::create_dir_all(&directory).unwrap();
    let tier = match report.tier {
        Tier::Fast => "fast",
        Tier::Full => "full",
    };
    std::fs::write(
        directory.join(format!("{name}.{tier}.baseline.json")),
        serde_json::to_vec_pretty(report).unwrap(),
    )
    .unwrap();
}
