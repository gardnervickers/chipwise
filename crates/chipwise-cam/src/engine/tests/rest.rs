//! Exercise generated rest paths against real stock and independent posted replay.

use std::{sync::Mutex, time::Instant};

use chipwise_camcheck::{
    Case, L4Options, NamedTransform, RunOptions, ToolDefinition, cases, gate::standard_gates,
    posted::post_case, run_case_with_l4,
};
use chipwise_camcore::{
    axis::{Admissible, Fixed},
    chart::PlaneChart,
    link::{EntryStyle, LinkOptions, OrderingMode, StandardLinker, StockLinking},
    pattern::Pattern,
    pipeline::{self, CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanOptions, Projection},
    select::{Selection, Target},
};
use chipwise_contact::ClearanceScene;
use chipwise_geom::{Aabb3, Bvh, Point3, Rigid, Unit3, tolerance::ToleranceBudget};
use chipwise_ops_surface::{
    pencil::Pencil,
    rest::{FinishPattern, ReferenceTool, RestFinish, RestSettings, RestSource},
    rest_rough::RestRough,
};
use chipwise_sim::stock::StockShape;
use chipwise_stockview::{CommitOptions, DexelSettings, DexelStock, StockBlank, ToolTable};
use chipwise_toolpath::Span;

use super::super::NextRegistry;
use crate::{Job, Planner};
use serde_json::json;
use sha2::{Digest, Sha256};

#[test]
fn generated_pencil_passes_posted_channel_gates() {
    verify_coupon(
        "coupon/pencil-channel/ball1.4",
        "pencil",
        0.0,
        RestSource::InProcess,
    );
}

#[test]
fn generated_rest_finishing_passes_posted_channel_gates() {
    verify_coupon(
        "coupon/rest-channel/ball0.5",
        "rest",
        0.0,
        RestSource::InProcess,
    );
}

#[test]
fn generated_rest_roughing_passes_posted_pocket_gates() {
    let in_process = verify_coupon(
        "coupon/rest-pocket/flat0.4",
        "rest_rough",
        0.20,
        RestSource::InProcess,
    );
    let reference = verify_coupon(
        "coupon/rest-pocket/flat0.4",
        "rest_rough",
        0.20,
        RestSource::Reference(ReferenceTool {
            diameter_mm: 3.0,
            corner_radius_mm: 0.0,
            allowance_mm: 0.20,
        }),
    );
    let thickness = |metrics: &chipwise_camcheck::metrics::Metrics| {
        metrics.expectations["rest/retained-floor-allowance"].value
    };
    assert!((thickness(&in_process) - thickness(&reference)).abs() <= 0.05);
}

fn verify_coupon(
    id: &str,
    kind: &str,
    allowance: f64,
    source: RestSource,
) -> chipwise_camcheck::metrics::Metrics {
    let mut case = cases().into_iter().find(|case| case.id == id).expect(id);
    let StockShape::Box { min, max } = case.stock else {
        panic!("expected a box blank");
    };
    let mut tools = ToolTable::new();
    for tool in &case.tools {
        tools.insert(
            chipwise_toolpath::ToolId(tool.id().into()),
            tool.assembly().unwrap(),
        );
    }
    let mut stock = DexelStock::new(
        StockBlank::Box(Aabb3 {
            min: Point3::from_array(min),
            max: Point3::from_array(max),
        }),
        DexelSettings {
            spacing: Some(0.08),
            finish_tolerance: case.tolerance_mm,
        },
    )
    .unwrap();
    let prior = &case.operations[0].path;
    let target = &case.operations[1].path;
    stock = stock
        .commit(prior, &tools, CommitOptions::default())
        .unwrap();
    assert!(stock.last_commit().unwrap().collisions.is_empty());
    let assembly = tools.get(&target.tool).unwrap();
    let chart = PlaneChart::new(Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 1e-9).unwrap());
    let tolerance = ToleranceBudget::finishing()
        .scaled_to(case.tolerance_mm)
        .unwrap();
    let part = Bvh::new(&case.part);
    let settings = RestSettings {
        source,
        allowance_mm: allowance,
        tolerance_mm: case.tolerance_mm,
        min_volume_mm3: 0.005,
        overlap_mm: 0.08,
    };
    let notes = Mutex::new(Vec::new());
    let pattern: Box<dyn Pattern> = match kind {
        "pencil" => Box::new(Pencil {
            part: &part,
            settings,
            offset_passes: 0,
            stepover_mm: 0.2,
            cut_feed: 180.0,
            notes: &notes,
        }),
        "rest" => Box::new(RestFinish {
            part: &part,
            settings,
            pattern: FinishPattern::Parallel,
            stepdown_mm: 0.15,
            stepover_mm: 0.18,
            angle: 0.0,
            cut_feed: 180.0,
            notes: &notes,
        }),
        "rest_rough" => Box::new(RestRough {
            part: &part,
            settings,
            stepdown_mm: 0.4,
            stepover_mm: 0.09,
            cut_feed: 180.0,
            notes: &notes,
        }),
        _ => unreachable!(),
    };
    let mut scene = ClearanceScene::new();
    scene
        .add_part("rest coupon", &case.part, 0.0, allowance)
        .unwrap();
    let mut env = PlanEnv {
        part: &case.part,
        part_bvh: &part,
        scene: &scene,
        pose_obstacles: None,
        assembly,
        admissible: &Admissible::Single(Unit3::Z),
        tolerance,
        stock: Some(&stock),
        cancellation: Default::default(),
        progress: None,
    };
    let floor = if kind == "rest_rough" { allowance } else { 0.0 };
    let job = OpInput {
        op: target.op.clone(),
        tool: target.tool.clone(),
        chart: &chart,
        region: None,
        pattern: &*pattern,
        policy: &Fixed(Unit3::Z),
        projection: Projection::ToolAxis,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Trim,
        allowance,
        depth: floor,
        feeds: MoveFeeds {
            cut: 180.0,
            lead: 180.0,
            plunge: 100.0,
            ramp: 100.0,
            link: 180.0,
            retract: 180.0,
            rapid: None,
        },
        clearance_margin: 5.0,
        parameters: Default::default(),
    };
    let ramp_angle = 8.0_f64.to_radians();
    let linker = StandardLinker::new(
        LinkOptions {
            ordering: OrderingMode::ByRegion,
            stock_linking: if kind == "rest_rough" {
                StockLinking::Rolling
            } else {
                StockLinking::Incoming
            },
            entry: vec![
                EntryStyle::RampAlongPass { ramp_angle },
                EntryStyle::RampZigzag { ramp_angle },
                EntryStyle::Helix {
                    radius_fraction: 0.2,
                    ramp_angle,
                },
            ],
            ..Default::default()
        },
        Some(&stock),
    );
    let start = Instant::now();
    let selected = Selection {
        target: if kind == "rest" {
            Target::Faces(vec![chipwise_geom::FaceId(4)])
        } else {
            Target::WholePart
        },
        ..Selection::default()
    };
    let (path, stats) = pipeline::plan_with_stats(
        &job.with_selection(&selected).as_input(),
        &mut env,
        &linker,
        &PlanOptions::default(),
    )
    .unwrap();
    let elapsed = start.elapsed().as_secs_f64();
    let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    eprintln!(
        "{id} {elapsed:.3}s {:?} SHA-256 {:x}, load {}",
        stats.timings,
        Sha256::digest(serde_json::to_vec(&path).unwrap()),
        load.trim()
    );
    if std::env::var("CHIPWISE_ENFORCE_PLAN_BUDGET").as_deref() == Ok("1") {
        assert!(elapsed <= 1.0, "{id} took {elapsed:.3}s");
    }
    assert!(path.cutting_length() > 0.0);
    assert!(
        path.spans
            .iter()
            .any(|span| matches!(span, Span::ConstantAxis { .. }))
    );
    case.operations[1].path = path;
    let report = run_case_with_l4(
        &case,
        &RunOptions {
            run_mutations: false,
            ..Default::default()
        },
        L4Options::new("xyz"),
    )
    .unwrap();
    assert!(
        report.passed,
        "{} failed: {:?}",
        id,
        report
            .gates
            .iter()
            .filter(|gate| !gate.pass)
            .collect::<Vec<_>>()
    );
    report.metrics.unwrap()
}

#[test]
#[ignore = "mold STEP planning, posting, and full stock replay"]
fn mold_rest_finish_posts_replays_and_builds_setup_sheet() {
    use super::super::environment;

    let part = crate::analyse_step(super::MOLD).unwrap();
    let (mut job, prior) = mold_rest_prefix(&part);
    let finish = add_mold_rest(&mut job, &prior, "rest", "bm3");
    let planned = crate::Planner::default()
        .plan_with_final_stock(&part, job)
        .unwrap();
    let program = planned
        .programs
        .iter()
        .find(|program| program.setup == "top")
        .unwrap();
    assert_eq!(
        program
            .toolpaths
            .iter()
            .map(|path| path.op.0.as_str())
            .collect::<Vec<_>>(),
        [prior.as_str(), finish.as_str()],
        "{:?}",
        planned.export.blocking_reasons
    );
    let stock = planned.job.stock.bounds(part.bbox).unwrap();
    let step_mesh = environment::part_mesh(&part).unwrap();
    let mut case = Case::from_mesh(
        "wp28/mold-rest-finishing",
        "Mold rest finishing",
        step_mesh,
        StockShape::Box {
            min: stock.min,
            max: stock.max,
        },
    );
    case.tolerance_mm = planned.job.finish_tolerance_mm;
    let settings = planned.plan["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| setup["id"] == "top")
        .unwrap();
    let mounted = environment::setup_mount(settings).unwrap();
    let m = mounted.work_from_part;
    case.transforms.push(NamedTransform {
        name: "workbench".into(),
        rigid: Rigid::from_axes(
            Point3::new(m[3], m[7], m[11]),
            Unit3::new(Point3::new(m[0], m[4], m[8])).unwrap(),
            Unit3::new(Point3::new(m[1], m[5], m[9])).unwrap(),
            1e-9,
        )
        .unwrap(),
    });
    let library =
        environment::import_library(&crate::effective_tool_library(&planned.job).unwrap()).unwrap();
    let mut operations = Vec::new();
    for path in &program.toolpaths {
        let op = planned
            .job
            .operations
            .iter()
            .find(|op| op.id == path.op.0)
            .unwrap();
        let tool = environment::tool_definition(&library, op, &path.tool.0).unwrap();
        let number = tool.number.unwrap();
        operations.push(json!({
            "id":op.id,"name":op.name,"kind":op.kind,"status":op.status,
            "enabled":op.enabled,"toolId":path.tool.0,"toolNumber":number,"params":op.params,
        }));
        case.tools.push(ToolDefinition {
            holder: library.holder_for(&tool).cloned(),
            definition: tool,
            tool_number: number,
        });
        case.operations.push(chipwise_camcheck::Operation {
            path: path.clone(),
            allowance_mm: program.allowances[&op.id],
            target_faces: Vec::new(),
        });
    }
    let post = post_case(
        &case,
        L4Options {
            machine: "xyz",
            dialect: "linuxcnc-tcp",
            setup: Some("workbench"),
        },
    )
    .unwrap();
    let spacing = 0.25;
    let replay = post.replay(&case, spacing).unwrap();
    let metrics = replay.measure(&case, spacing).unwrap();
    let gates = standard_gates(&case, &metrics);
    eprintln!(
        "mold rest replay: gouge {} mm, {} collisions, {} posted bytes",
        metrics.gouge_max_mm,
        metrics.collisions.len(),
        post.program.text.len()
    );
    assert!(gates.iter().all(|gate| gate.pass), "{gates:?}");
    assert_eq!(metrics.gouge_max_mm, 0.0);

    let file = "mold-rest.ngc";
    let sections: Vec<_> = case
        .operations
        .iter()
        .enumerate()
        .map(|(i, op)| {
            let ranges = post
                .program
                .move_lines
                .iter()
                .filter(|line| line.operation == i)
                .filter_map(|line| line.lines);
            let first = ranges.clone().map(|range| range.first).min().unwrap();
            let last = ranges.map(|range| range.last).max().unwrap();
            json!({"op":op.path.op.0,"setup":program.setup,"file":file,
            "startLine":first,"endLine":last,"toolNumbers":[case.tools[i].tool_number]})
        })
        .collect();
    let report = json!({
        "job":{"file":{"name":"mold.step","sha256":part.sha256},"setups":[
            {"id":program.setup,"wcs":program.work_offset,"ops":operations}
        ]},
        "post":{"files":[{"name":file,"setup":program.setup,
            "lines":post.program.text.lines().count(),"bytes":post.program.text.len()}],
            "sections":sections},
        "programs":{(file):post.program.text},
    });
    let sheet = chipwise_report::build_model(&serde_json::from_value(report).unwrap());
    assert_eq!(sheet.total_ops, 2);
    assert_eq!(
        sheet.setups[0].ops[1].name,
        operations[1]["name"].as_str().unwrap()
    );
}
pub(super) fn mold_rest_prefix(part: &crate::Part) -> (Job, String) {
    let mut job = Planner::default()
        .plan_preview_with_registry(part, Job::default(), &NextRegistry::default())
        .unwrap()
        .job;
    for setup in &mut job.setups {
        setup.fixture = Some(crate::SetupFixture::None);
    }
    let first = job
        .operations
        .iter_mut()
        .find(|op| op.kind == "waterline_finish")
        .unwrap();
    first.overrides.extend([
        ("tool".into(), json!("bm6")),
        ("floor_z_mm".into(), json!(-1.25)),
        ("stepdown_mm".into(), json!(0.75)),
    ]);
    let first = first.id.clone();
    for operation in &mut job.operations {
        operation.enabled = operation.id == first;
    }
    (job, first)
}

pub(super) fn add_mold_rest(job: &mut Job, first: &str, kind: &str, tool: &str) -> String {
    job.add_operation(
        kind,
        "top",
        Default::default(),
        Some(first),
        serde_json::from_value(json!({
            "tool": tool, "floor_z_mm": -1.5, "stepdown_mm": 0.2, "stepover_mm": 0.25,
            "minimum_rest_volume_mm3": 1.0,
            "containment": {"minX":64.0,"maxX":90.0,"minY":20.0,"maxY":41.0},
        }))
        .unwrap(),
    )
    .unwrap()
}
