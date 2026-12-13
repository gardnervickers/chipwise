//! Exercise generated rest paths against real stock and independent posted replay.

mod oblique;
mod selection;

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
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{Aabb3, Bvh, Point3, Rigid, Unit3, glam::DQuat, tolerance::ToleranceBudget};
use chipwise_ops_surface::{
    pencil::Pencil,
    rest::{FinishPattern, ReferenceTool, RestFinish, RestSettings, RestSource},
    rest_rough::RestRough,
};
use chipwise_stockview::{CommitOptions, DexelSettings, DexelStock, StockBlank, ToolTable};
use chipwise_toolpath::{Span, Toolpath};

use super::super::NextRegistry;
use crate::{Job, Planner};
use serde_json::json;
use sha2::{Digest, Sha256};

#[test]
fn generated_pencil_passes_posted_channel_gates() {
    verify_coupon(
        "coupon/pencil-channel/ball1.4",
        "pencil",
        RestSource::InProcess,
    );
}

#[test]
fn generated_rest_finishing_passes_posted_channel_gates() {
    verify_coupon("coupon/rest-channel/ball0.5", "rest", RestSource::InProcess);
}

#[test]
fn generated_rest_roughing_passes_posted_pocket_gates() {
    let in_process = verify_coupon(
        "coupon/rest-pocket/flat0.4",
        "rest_rough",
        RestSource::InProcess,
    );
    let reference = verify_coupon(
        "coupon/rest-pocket/flat0.4",
        "rest_rough",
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

fn verify_coupon(id: &str, kind: &str, source: RestSource) -> chipwise_camcheck::metrics::Metrics {
    let mut case = cases().into_iter().find(|case| case.id == id).expect(id);
    case.operations[1].path = plan_coupon(&case, kind, source, &coupon_selection(kind));
    checked_replay(&case, L4Options::new("xyz"))
}

fn coupon_selection(kind: &str) -> Selection {
    Selection {
        target: if kind == "rest" {
            Target::Faces(vec![chipwise_geom::FaceId(4)])
        } else {
            Target::WholePart
        },
        ..Selection::default()
    }
}

fn plan_coupon(case: &Case, kind: &str, source: RestSource, selected: &Selection) -> Toolpath {
    plan_coupon_with(case, kind, source, selected, CouponOptions::default())
}

#[derive(Clone, Copy)]
struct CouponOptions {
    rotation: DQuat,
    stock_margin: f64,
    rough_floor_offset: f64,
}

impl Default for CouponOptions {
    fn default() -> Self {
        Self {
            rotation: DQuat::IDENTITY,
            stock_margin: LinkOptions::default().stock.margin,
            rough_floor_offset: 0.0,
        }
    }
}

fn plan_coupon_with(
    case: &Case,
    kind: &str,
    source: RestSource,
    selected: &Selection,
    options: CouponOptions,
) -> Toolpath {
    let blank = match case.stock {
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
    let mut tools = ToolTable::new();
    for tool in &case.tools {
        tools.insert(
            chipwise_toolpath::ToolId(tool.id().into()),
            tool.assembly().unwrap(),
        );
    }
    let mut stock = DexelStock::new(
        blank,
        DexelSettings {
            spacing: Some(0.08),
            finish_tolerance: case.tolerance_mm,
        },
    )
    .unwrap();
    let prior = &case.operations[0].path;
    let target = &case.operations[1].path;
    let allowance = case.operations[1].allowance_mm;
    stock = stock
        .commit(prior, &tools, CommitOptions::default())
        .unwrap();
    assert!(stock.last_commit().unwrap().collisions.is_empty());
    let assembly = tools.get(&target.tool).unwrap();
    let axis = Unit3::new(options.rotation * Point3::Z).unwrap();
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(options.rotation, Point3::ZERO).unwrap());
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
        admissible: &Admissible::Single(axis),
        tolerance,
        stock: Some(&stock),
        cancellation: Default::default(),
        progress: None,
    };
    let floor = if kind == "rest_rough" {
        allowance + options.rough_floor_offset
    } else {
        0.0
    };
    let job = OpInput {
        op: target.op.clone(),
        tool: target.tool.clone(),
        chart: &chart,
        region: None,
        pattern: &*pattern,
        policy: &Fixed(axis),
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
    let links = LinkOptions {
        schedule: chipwise_camcore::link::ScheduleOptions {
            ordering: OrderingMode::ByRegion,
            ..Default::default()
        },
        stock: chipwise_camcore::link::StockOptions {
            margin: options.stock_margin,
            local_clearance: true,
            linking: if kind == "rest_rough" {
                StockLinking::Rolling
            } else {
                StockLinking::Incoming
            },
            ..Default::default()
        },
        transfers: chipwise_camcore::link::TransferOptions {
            prefer_local_link: kind == "rest_rough",
            ..Default::default()
        },
        entry: chipwise_camcore::link::EntryOptions {
            styles: vec![
                EntryStyle::RampAlongPass { ramp_angle },
                EntryStyle::RampZigzag { ramp_angle },
                EntryStyle::Helix {
                    radius_fraction: 0.2,
                    ramp_angle,
                },
            ],
            ..Default::default()
        },
        ..Default::default()
    };
    let linker = StandardLinker::new(links.clone(), Some(&stock));
    let start = Instant::now();
    let cpu_start = super::stock_timing::plan_thread_cpu();
    let process_start = super::stock_timing::plan_process_cpu();
    let (linked, stats) = pipeline::plan_with_stats(
        &job.with_selection(selected).as_input(),
        &mut env,
        &linker,
        &PlanOptions {
            local_stock_bounds: true,
            ..PlanOptions::default()
        },
    )
    .unwrap();
    let path = linked.path;
    let elapsed = start.elapsed().as_secs_f64();
    let cpu = cpu_start
        .zip(super::stock_timing::plan_thread_cpu())
        .map(|(a, b)| b.saturating_sub(a));
    let process_cpu = process_start
        .zip(super::stock_timing::plan_process_cpu())
        .map(|(a, b)| b.saturating_sub(a));
    let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    eprintln!(
        "{} ({kind}, axis {:?}, {} avoid zones) {elapsed:.3}s {:?}, plan thread CPU {cpu:.3?}, process CPU {process_cpu:.3?}, SHA-256 {:x}, load {}",
        case.id,
        axis.get(),
        selected.avoid.len(),
        stats.timings,
        Sha256::digest(serde_json::to_vec(&path).unwrap()),
        load.trim()
    );
    if std::env::var("CHIPWISE_ENFORCE_PLAN_BUDGET").as_deref() == Ok("1") {
        // Judge the budget on the fastest of three plans so a loaded host
        // does not fail it on scheduling noise alone.
        let fastest = (0..2).fold(elapsed, |fastest, _| {
            let linker = StandardLinker::new(links.clone(), Some(&stock));
            let start = Instant::now();
            pipeline::plan_with_stats(
                &job.with_selection(selected).as_input(),
                &mut env,
                &linker,
                &PlanOptions {
                    local_stock_bounds: true,
                    ..PlanOptions::default()
                },
            )
            .unwrap();
            fastest.min(start.elapsed().as_secs_f64())
        });
        assert!(fastest <= 1.0, "{} took {fastest:.3}s", case.id);
    }
    assert!(path.cutting_length() > 0.0);
    assert!(
        path.spans
            .iter()
            .any(|span| matches!(span, Span::ConstantAxis { .. }))
    );
    path
}

fn coupon_replay(case: &Case, options: L4Options<'_>) -> chipwise_camcheck::CaseReport {
    run_case_with_l4(
        case,
        &RunOptions {
            run_mutations: false,
            ..Default::default()
        },
        options,
    )
    .unwrap()
}

fn checked_replay(case: &Case, options: L4Options<'_>) -> chipwise_camcheck::metrics::Metrics {
    require_passing_report(case, coupon_replay(case, options))
}

fn require_passing_report(
    case: &Case,
    report: chipwise_camcheck::CaseReport,
) -> chipwise_camcheck::metrics::Metrics {
    assert!(
        report.passed,
        "{} failed: {:?}",
        case.id,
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
    let part = crate::analyse_step(super::MOLD).unwrap();
    let (mut job, prior) = mold_rest_prefix(&part);
    let finish = add_mold_rest(&mut job, &prior, "rest", "bm3");
    let planned = Planner::default()
        .plan_with_final_stock(&part, job)
        .unwrap();
    replay_mold_rest(&part, &planned, &[&prior, &finish]);
}

#[test]
#[ignore = "complete draft-well stock chain, LinuxCNC posting, and independent replay"]
fn mold_rest_chain_posts_replays_and_builds_setup_sheet() {
    let part = crate::analyse_step(super::MOLD).unwrap();
    let (mut job, ids) = mold_draft_well_chain(&part);
    // This centre band is too close to the drafted wall for the 8 mm
    // cutter below the top face. Its incoming residue still has volume.
    let blocked = job
        .add_operation(
            "rest_rough",
            "top",
            Default::default(),
            Some(&ids[3]),
            serde_json::from_value(json!({
                "tool":"em8", "floor_z_mm":-11.75, "stepdown_mm":0.75, "stepover_mm":1.0,
                "minimum_rest_volume_mm3":0.05,
                "containment":{"minX":27.0,"maxX":33.0,"minY":-30.0,"maxY":-29.2},
            }))
            .unwrap(),
        )
        .unwrap();
    let start = Instant::now();
    let planned = Planner::default()
        .plan_with_final_stock_with_registry(&part, job, &rest_research_registry())
        .unwrap();
    let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    eprintln!(
        "Mold draft-well plan {:.3}s, load {}",
        start.elapsed().as_secs_f64(),
        load.trim()
    );
    for id in &ids {
        let op = planned
            .job
            .operations
            .iter()
            .find(|op| op.id == *id)
            .unwrap();
        let outcome = planned
            .operation_outcomes
            .iter()
            .find(|op| op["id"] == *id)
            .unwrap();
        assert!(op.readouts["trimmed"]["boundary"].is_u64(), "{op:?}");
        assert!(op.readouts["restNotes"].is_array(), "{op:?}");
        eprintln!(
            "  {} {:?}, {:?}, rest notes {}, load {}",
            op.kind,
            outcome.planning,
            op.reason,
            op.readouts["restNotes"],
            load.trim()
        );
    }
    let blocked = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == blocked)
        .unwrap();
    assert_eq!(blocked.status.as_deref(), Some("skipped"), "{blocked:?}");
    let unreachable = blocked.readouts["restNotes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|note| note["kind"] == "unreachable")
        .expect("unreachable mold residue note");
    let location: [f64; 3] = serde_json::from_value(unreachable["location"].clone()).unwrap();
    assert!(location.iter().all(|v| v.is_finite()));
    let volume = unreachable["volumeMm3"].as_f64().unwrap();
    assert!(volume.is_finite() && volume > 0.0);
    eprintln!("Mold unreachable centre band {volume:.3} mm³ at {location:?} mm");
    let ids = ids.each_ref().map(String::as_str);
    let (case, post) = replay_mold_rest(&part, &planned, &ids);
    check_mold_pencil_residue(case, &post);
}

pub(super) fn mold_draft_well_chain(part: &crate::Part) -> (Job, [String; 4]) {
    let (mut job, _) = mold_rest_prefix(part);
    for setup in &mut job.setups {
        setup.origin = crate::Origin {
            custom: Some([0.0, 0.0, part.bbox.max[2]]),
            ..Default::default()
        };
    }
    job.stock = crate::Stock::grown([0.0; 3], [0.0, 0.0, 0.5]);
    // The built-in 3 mm ball has a 4 mm shank starting 10 mm from the tip.
    // Use a long-reach cutter whose shank stays above this 12 mm well.
    job.tool_library.tools.push(json!({
        "id":"mold-ball3-long", "name":"3 mm long-reach ball end mill", "number":64,
        "type":"ball_mill", "diameter":3.0, "flute_length":15.0, "shank_diameter":3.0,
        "overall_length":55.0, "stickout":22.0, "flutes":2, "tool_material":"carbide",
        "holder_length":35.0, "holder_diameter":16.0,
    }));
    job.prefs.keep_operation_order = true;
    for op in &mut job.operations {
        op.enabled = false;
    }
    // Open the top of the well with the 8 mm flat. The 6 mm flat reaches
    // the floor in the straight-sided band and reserves stock for the
    // ball finish. The 6 mm ball leaves a ridge in the R2 floor blend.
    let well = json!({"minX":15.0,"maxX":45.0,"minY":-30.0,"maxY":-14.0});
    let steps = [
        (
            "rest_rough",
            json!({
                "tool":"em8", "floor_z_mm":-4.5, "stepdown_mm":1.0, "stepover_mm":1.1,
                "stock_to_leave_mm":0.55, "minimum_rest_volume_mm3":0.05, "containment":well,
            }),
        ),
        (
            "rest_rough",
            json!({
                "tool":"em6", "floor_z_mm":-11.75, "stepdown_mm":0.6, "stepover_mm":0.7,
                "stock_to_leave_mm":0.25, "minimum_rest_volume_mm3":0.05,
                "containment":{"minX":22.0,"maxX":38.0,"minY":-27.0,"maxY":-17.0},
            }),
        ),
        (
            "rest",
            json!({
                "tool":"bm6", "floor_z_mm":-12.1, "stepdown_mm":0.35, "stepover_mm":0.65,
                "minimum_rest_volume_mm3":0.05, "rest_overlap_mm":0.2,
                "containment":{"minX":22.0,"maxX":38.0,"minY":-28.0,"maxY":-17.0},
            }),
        ),
        (
            "pencil",
            json!({
                "tool":"mold-ball3-long", "floor_z_mm":-12.1, "stepover_mm":0.25,
                "minimum_rest_volume_mm3":0.05,
                "containment":{"minX":24.0,"maxX":36.0,"minY":-28.5,"maxY":-24.5},
            }),
        ),
    ];
    let mut previous = None;
    let ids = steps.map(|(kind, overrides)| {
        let id = job
            .add_operation(
                kind,
                "top",
                Default::default(),
                previous.as_deref(),
                serde_json::from_value(overrides).unwrap(),
            )
            .unwrap();
        previous = Some(id.clone());
        id
    });
    (job, ids)
}

fn replay_mold_rest(
    part: &crate::Part,
    planned: &crate::Planned,
    ids: &[&str],
) -> (Case, chipwise_camcheck::posted::PostedCase) {
    use super::super::environment;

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
        ids,
        "{:?}",
        planned.export.blocking_reasons
    );
    assert!(planned.committed_stock().is_some());
    assert!(
        program
            .toolpaths
            .iter()
            .all(|path| path.cutting_length() > 0.0)
    );
    let stock = planned.job.stock.bounds(part.bbox).unwrap();
    let step_mesh = environment::part_mesh(&part).unwrap();
    let mut case = Case::from_mesh(
        "wp28/mold-rest-stock-chain",
        "Mold rest stock chain",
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
            native_splines: false,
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
    assert!(
        replay.fidelity_gates.iter().all(|gate| gate.pass),
        "{:?}",
        replay.fidelity_gates
    );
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
    assert_eq!(sheet.total_ops, ids.len());
    for (row, operation) in sheet.setups[0].ops.iter().zip(operations) {
        assert_eq!(row.name, operation["name"].as_str().unwrap());
    }
    (case, post)
}

fn check_mold_pencil_residue(mut case: Case, post: &chipwise_camcheck::posted::PostedCase) {
    use chipwise_camcheck::gate::signed_thickness;

    // The whole-blank replay above covers collisions. A finer independent
    // replay on the same material in this window resolves the straight R2
    // floor blend at the job's 0.1 mm finishing tolerance.
    case.stock = StockShape::Box {
        min: [24.0, -29.0, 22.0],
        max: [36.0, -25.0, 26.0],
    };
    let spacing = 0.04;
    let finished = post.replay(&case, spacing).unwrap();
    case.operations.pop().unwrap();
    let prefix = post_case(
        &case,
        L4Options {
            machine: "xyz",
            dialect: "linuxcnc-tcp",
            setup: Some("workbench"),
            native_splines: false,
        },
    )
    .unwrap()
    .replay(&case, spacing)
    .unwrap();
    let part = Bvh::new(&case.part);
    for x in [26.0, 30.0, 34.0] {
        let hit = part
            .closest_point(Point3::new(x, -27.9, 23.5), 0.2)
            .unwrap();
        assert_eq!(hit.face.0, 6);
        let thickness = |replay: &chipwise_camcheck::posted::PostedReplay| {
            signed_thickness(&replay.sweep.simulation, hit.point, hit.normal)
                .unwrap()
                .unwrap()
        };
        let before = thickness(&prefix);
        let after = thickness(&finished);
        eprintln!("Mold R2 blend at x={x} mm, before pencil {before:.3} mm, after {after:.3} mm");
        assert!(before > case.tolerance_mm);
        assert!(after.abs() <= case.tolerance_mm);
    }
}
pub(super) fn mold_rest_prefix(part: &crate::Part) -> (Job, String) {
    let mut job = Planner::default()
        .plan_preview_with_registry(
            part,
            crate::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
            &NextRegistry::default(),
        )
        .unwrap()
        .job;
    for setup in &mut job.setups {
        setup.fixture = Some(crate::SetupFixture::None);
    }
    let first_id = super::add_mold_finish(&mut job, part, "waterline_finish");
    let first = job
        .operations
        .iter_mut()
        .find(|op| op.id == first_id)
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

pub(super) fn rest_research_registry() -> NextRegistry {
    let mut registry = NextRegistry::with_builtin_strategies();
    registry.register("rest_rough", super::super::rest::RestPlanner);
    registry
}

/// Rest paths start the spindle at their own speed before they cut, as
/// every other kind does (#115). Pencil plans through the same adapter.
#[test]
fn rest_kinds_start_the_spindle_before_cutting() {
    let part = crate::analyse_step(super::MOLD).unwrap();
    use crate::spec::OpKind;
    let registry = rest_research_registry();
    for (kind, tool) in [(OpKind::Rest, "bm3"), (OpKind::RestRough, "em3")] {
        let kind = kind.as_str();
        let (mut job, prior) = mold_rest_prefix(&part);
        let id = add_mold_rest(&mut job, &prior, kind, tool);
        // Keep every residue piece so each kind cuts.
        let op = job.operations.iter_mut().find(|op| op.id == id).unwrap();
        op.overrides
            .insert("minimum_rest_volume_mm3".into(), json!(0.0));
        let planned = Planner::default()
            .plan_with_final_stock_with_registry(&part, job, &registry)
            .unwrap();
        let Some(path) = planned
            .programs
            .iter()
            .flat_map(|program| &program.toolpaths)
            .find(|path| path.op.0 == id)
        else {
            let outcome = planned
                .operation_outcomes
                .iter()
                .find(|op| op["id"] == id.as_str());
            panic!("{kind}: no path: {outcome:?}");
        };
        let first_cut = path
            .spans
            .iter()
            .position(|span| match span {
                Span::Event(_) => false,
                span => {
                    let mut one = path.clone();
                    one.spans = vec![span.clone()];
                    one.cutting_length() > 0.0
                }
            })
            .unwrap_or_else(|| panic!("{kind} never cuts"));
        assert!(
            path.spans[..first_cut].iter().any(|span| matches!(
                span,
                Span::Event(chipwise_toolpath::MachineEvent::Spindle { rpm, .. }) if *rpm > 0.0
            )),
            "{kind} cuts before it starts the spindle"
        );
    }
}
