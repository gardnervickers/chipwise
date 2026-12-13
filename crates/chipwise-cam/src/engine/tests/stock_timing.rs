use std::{
    cell::Cell,
    time::{Duration, Instant},
};

use chipwise_camcore::{
    axis::MachineAdmissible,
    link::StandardLinker,
    pipeline::{self, OpInput, PlanEnv},
};

use crate::{Job, OperationPlanningSource, Planned, Planner, analyse_step};

use super::super::{NextPlanError, NextRegistry, PlannedOperation, facing};
use super::rest::{add_mold_rest, mold_draft_well_chain, mold_rest_prefix, rest_research_registry};
use crate::chain;
use chipwise_toolpath::Toolpath;
use serde_json::json;
use sha2::{Digest, Sha256};

fn paths(plan: &Planned) -> Vec<&Toolpath> {
    plan.programs
        .iter()
        .flat_map(|setup| &setup.toolpaths)
        .collect()
}

fn replanned(plan: &Planned) -> Vec<&str> {
    plan.operation_outcomes
        .iter()
        .filter_map(|outcome| {
            let planning = outcome.planning?;
            (planning.source == OperationPlanningSource::Planned)
                .then(|| outcome["id"].as_str().unwrap())
        })
        .collect()
}

fn time_edit(
    job: &Job,
    baseline: &Planned,
    id: &str,
    expected: &[&str],
    timed: impl FnOnce(Job) -> (Planned, f64),
) -> f64 {
    let mut edit = job.clone();
    edit.operations.clone_from(&baseline.job.operations);
    let operation = edit.operations.iter_mut().find(|op| op.id == id).unwrap();
    let (parameter, value) = if matches!(operation.kind.as_str(), "roughing" | "waterline_finish") {
        let feed = operation.calculated.as_ref().unwrap()["feed_mm_min"]
            .as_f64()
            .unwrap();
        ("feed_mm_min", feed * 0.9)
    } else {
        ("pass_angle_deg", 7.0)
    };
    operation.overrides.insert(parameter.into(), json!(value));
    let (planned, elapsed_ms) = timed(edit);
    assert_eq!(replanned(&planned), expected, "{id}");
    let edited_paths = paths(&planned);
    let edited = edited_paths
        .iter()
        .find(|path| path.op.0 == id)
        .unwrap_or_else(|| panic!("{id} not planned: {:?}", planned.export.blocking_reasons));
    let original_paths = paths(baseline);
    let original = original_paths.iter().find(|path| path.op.0 == id).unwrap();
    assert_ne!(edited, original, "{id} must change the stock key");
    elapsed_ms
}

#[test]
#[ignore = "wall-clock measurements on the three STEP samples"]
fn sample_stock_plan_timings() {
    // Keep the original sample workload comparable when the production
    // registry adds new strategies. The job still has its default inputs.
    let mut registry = NextRegistry::default();
    registry.register("facing", facing::Planner);
    time_samples(&registry);
}

#[test]
#[ignore = "wall-clock measurements with all production strategies"]
fn production_sample_plan_timings() {
    time_samples(NextRegistry::production());
}

const DEFAULT_SAMPLES: [(&str, &[u8]); 3] = [
    (
        "bracket",
        include_bytes!("../../../../../cam/samples/bracket.step"),
    ),
    (
        "manifold",
        include_bytes!("../../../../../cam/samples/manifold.step"),
    ),
    (
        "mold",
        include_bytes!("../../../../../cam/samples/mold.step"),
    ),
];

#[test]
#[ignore = "stock cache sizes for the default production jobs"]
fn production_sample_commit_cache_storage() {
    for (name, step) in DEFAULT_SAMPLES {
        let part = analyse_step(step).unwrap();
        let mut planner = Planner::default();
        planner
            .plan_preview(
                &part,
                crate::Planner::default()
                    .with_suggested_setups(&part, Job::default())
                    .unwrap(),
            )
            .unwrap();
        planner.operations.commits.report_storage(name);
    }
}

fn time_samples(registry: &NextRegistry) {
    for (name, step) in DEFAULT_SAMPLES {
        let part = analyse_step(step).unwrap();
        let mut job = Job::default();
        if let Ok(machine) = std::env::var("CHIPWISE_SAMPLE_MACHINE") {
            job.machine = machine;
        }
        let timed = |planner: &mut Planner, job| {
            let start = Instant::now();
            let plan = planner
                .plan_preview_with_registry(&part, job, registry)
                .unwrap();
            (plan, start.elapsed().as_secs_f64() * 1000.0)
        };
        let mut last_edit = Planner::default();
        let (cold, cold_ms) = timed(&mut last_edit, job.clone());
        let (warm, warm_ms) = timed(&mut last_edit, job.clone());
        let cold_bytes = serde_json::to_vec(&cold).unwrap();
        assert_eq!(cold_bytes, serde_json::to_vec(&warm).unwrap());
        let cold_paths = paths(&cold);
        let ids: Vec<_> = cold_paths.iter().map(|path| path.op.0.as_str()).collect();
        let attempted = replanned(&cold);
        assert!(ids.iter().all(|id| attempted.contains(id)), "{name}");
        assert!(replanned(&warm).is_empty(), "{name}");
        let first = ids.first().unwrap();
        let last = ids.last().unwrap();
        let suffix = |id| &attempted[attempted.iter().position(|op| *op == id).unwrap()..];
        let last_ms = time_edit(&job, &cold, last, suffix(*last), |edited| {
            timed(&mut last_edit, edited)
        });

        // Match the last-edit cache state without retaining any result of that edit.
        let mut first_edit = Planner::default();
        timed(&mut first_edit, job.clone());
        timed(&mut first_edit, job.clone());
        let first_ms = time_edit(&job, &cold, first, suffix(*first), |edited| {
            timed(&mut first_edit, edited)
        });
        eprintln!(
            "{name}: {cold_ms:.1} ms cold, {warm_ms:.1} ms warm, {last_ms:.1} ms last edit, {first_ms:.1} ms first edit ({} paths, {} attempts)",
            ids.len(),
            attempted.len()
        );
        eprintln!("{name} plan SHA-256 {:x}", Sha256::digest(cold_bytes));
    }
}

#[test]
#[ignore = "cold mold rest planning budget"]
fn mold_rest_rough_plan_timings() {
    // The waterline prefix enters at the 10° surface-finish ramp since
    // e5efc7e8: the same 50 entries and passes, 1188 mm of ramp instead of
    // 2276 mm at 3°. Its shorter helices clear less around each entry, so
    // rest roughing plans 6570 spans instead of 4758 and its fastest of
    // three cold plans went from 2.99 s to 4.60 s on the NixOS box.
    mold_shallow_rest_plan_timing("rest_rough", "em3", 7.0);
}

#[test]
#[ignore = "cold mold rest planning budget"]
fn mold_rest_finish_plan_timings() {
    mold_shallow_rest_plan_timing("rest", "bm3", 3.0);
}

#[test]
#[ignore = "cold mold rest planning budget"]
fn mold_rest_pencil_plan_timings() {
    let part = analyse_step(super::MOLD).unwrap();
    let (job, [upper, rough, finish, pencil]) = mold_draft_well_chain(&part);
    mold_rest_plan_timing(&part, job, [upper, rough, finish], pencil, 2.0);
}

fn mold_shallow_rest_plan_timing(kind: &str, tool: &str, budget: f64) {
    let part = analyse_step(super::MOLD).unwrap();
    let (mut job, first) = mold_rest_prefix(&part);
    let id = add_mold_rest(&mut job, &first, kind, tool);
    mold_rest_plan_timing(&part, job, [first], id, budget);
}

fn mold_rest_plan_timing(
    part: &crate::Part,
    job: Job,
    prefix: impl IntoIterator<Item = String>,
    id: String,
    budget: f64,
) {
    let registry = rest_research_registry();
    MEASURE_REST.set(true);
    let start = Instant::now();
    let plan = Planner::default()
        .plan_preview_with_registry(part, job.clone(), &registry)
        .unwrap();
    let elapsed = start.elapsed().as_secs_f64();
    let prefix: Vec<_> = prefix
        .into_iter()
        .map(|id| plan.job.operations.iter().find(|op| op.id == id).unwrap())
        .map(|op| (op.kind.as_str(), op.status.as_deref(), op.reason.as_deref()))
        .collect();
    let rest_op = plan.job.operations.iter().find(|op| op.id == id).unwrap();
    let kind = &rest_op.kind;
    let timing = plan
        .operation_outcomes
        .iter()
        .find(|op| op["id"] == id)
        .unwrap()
        .planning;
    let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    eprintln!(
        "mold {kind}: cold {elapsed:.3}s, operation {timing:?}, prefix {prefix:?}, rest {:?} {:?}, load {}",
        rest_op.status,
        rest_op.reason,
        load.trim()
    );
    if rest_op.status.as_deref() == Some("refused") {
        eprintln!(
            "  cutting inputs {:?}",
            rest_op.calculated.as_ref().map(|v| &v["notes"])
        );
    }
    let enforce = std::env::var("CHIPWISE_ENFORCE_PLAN_BUDGET").as_deref() == Ok("1");
    let digest = std::env::var("CHIPWISE_CAM_TIMINGS").as_deref() == Ok("1");
    if enforce || digest {
        let path = registry.plan_operation(&plan, &id);
        if digest && let Ok(path) = &path {
            // The preview assigns a new operation ID on every run. Hash
            // the motion spans so different worker counts can be compared.
            let bytes = serde_json::to_vec(&path.spans).unwrap();
            eprintln!("mold {kind} motion SHA-256 {:x}", Sha256::digest(bytes));
        }
        if !enforce {
            return;
        }
        // Judge the budget on the fastest of three cold plans so a loaded
        // host does not fail it on scheduling noise alone.
        let operation_s = (0..2).fold(
            timing.map_or(f64::INFINITY, |timing| timing.time_ms / 1000.0),
            |fastest, _| {
                let retry = Planner::default()
                    .plan_preview_with_registry(part, job.clone(), &registry)
                    .unwrap();
                retry
                    .operation_outcomes
                    .iter()
                    .find(|op| op["id"] == id)
                    .and_then(|op| op.planning)
                    .map_or(fastest, |timing| fastest.min(timing.time_ms / 1000.0))
            },
        );
        let length = path.map(|path| path.cutting_length());
        for (predecessor, status, reason) in prefix {
            assert_eq!(status, Some("planned"), "{kind}: {predecessor}: {reason:?}");
        }
        assert!(
            operation_s <= budget,
            "{kind}: {operation_s:.3}s exceeds {budget:.3}s"
        );
        assert!(matches!(length, Ok(mm) if mm > 0.0), "{kind}: {length:?}");
    }
}

thread_local! {
    static MEASURE_REST: Cell<bool> = const { Cell::new(false) };
}

pub(in crate::engine) fn measure_rest(kind: crate::spec::OpKind) -> bool {
    MEASURE_REST.get() && matches!(kind.as_str(), "rest_rough" | "rest" | "pencil")
}

pub(super) fn plan_thread_cpu() -> Option<Duration> {
    scheduler_cpu("/proc/thread-self/schedstat")
}

fn scheduler_cpu(path: impl AsRef<std::path::Path>) -> Option<Duration> {
    let stat = std::fs::read_to_string(path).ok()?;
    Some(Duration::from_nanos(
        stat.split_whitespace().next()?.parse().ok()?,
    ))
}

// The timing tests run serially. Include the long-lived Rayon workers when
// estimating the CPU demand that four idle workers would have to serve.
pub(super) fn plan_process_cpu() -> Option<Duration> {
    Some(
        std::fs::read_dir("/proc/self/task")
            .ok()?
            .filter_map(|thread| scheduler_cpu(thread.ok()?.path().join("schedstat")))
            .sum(),
    )
}

pub(in crate::engine) fn plan_measured(
    op: &OpInput<'_>,
    input: chain::PlanInput<'_, '_>,
    backend: chipwise_contact::ContactBackend,
) -> Result<PlannedOperation, NextPlanError> {
    let start = Instant::now();
    let cpu_start = plan_thread_cpu();
    let process_start = plan_process_cpu();
    let failure = |stage, location, message| NextPlanError::Strategy {
        operation: op.op.0.clone(),
        stage,
        location,
        message,
    };
    let scene =
        chain::clearance_scene_with_backend(input.part, input.fixtures, op.allowance, backend)
            .map_err(|error| failure("Configure".into(), None, error.to_string()))?;
    let local;
    let part_bvh = if let Some(bvh) = scene.part_bvh(input.part) {
        bvh
    } else {
        local = chipwise_geom::Bvh::new(input.part)
            .with_simd_candidates(backend == chipwise_contact::ContactBackend::Simd);
        &local
    };
    let options = chipwise_chain::planning_options(&input.link_options);
    let linker = StandardLinker::new(input.link_options, Some(input.stock));
    let stages = super::timing::StageTiming::default();
    let mut env = PlanEnv {
        part: input.part,
        part_bvh,
        scene: &scene,
        pose_obstacles: None,
        assembly: input.assembly,
        admissible: &MachineAdmissible {
            model: input.machine,
            setup: input.setup,
        },
        tolerance: input.tolerance,
        stock: Some(input.stock),
        cancellation: Default::default(),
        progress: Some(&stages),
    };
    let result = pipeline::plan_with_stats(op, &mut env, &linker, &options);
    let elapsed = start.elapsed();
    let cpu = cpu_start
        .zip(plan_thread_cpu())
        .map(|(a, b)| b.saturating_sub(a));
    let process_cpu = process_start
        .zip(plan_process_cpu())
        .map(|(a, b)| b.saturating_sub(a));
    stages.advance(None);
    let (path, stats) = result.map_err(|error| {
        failure(
            format!("{:?}", error.stage),
            error.location.map(|p| p.to_array()),
            error.to_string(),
        )
    })?;
    let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    eprintln!(
        "{} PlanTimings {:?}, wall {elapsed:.3?}, plan thread CPU {cpu:.3?}, process CPU {process_cpu:.3?}, load {}",
        op.op.0,
        stats.timings,
        load.trim()
    );
    eprintln!("{} PlanWork {:?}", op.op.0, stats.work);
    Ok(PlannedOperation::linked(path, op.allowance))
}

#[test]
#[ignore = "alternating optimized scalar and SIMD sample planning timings"]
fn sample_contact_backend_timing() {
    use chipwise_contact::ContactBackend;

    for (name, step) in [
        (
            "bracket",
            &include_bytes!("../../../../../cam/samples/bracket.step")[..],
        ),
        (
            "manifold",
            &include_bytes!("../../../../../cam/samples/manifold.step")[..],
        ),
        (
            "mold",
            &include_bytes!("../../../../../cam/samples/mold.step")[..],
        ),
    ] {
        let part = analyse_step(step).unwrap();
        let mut job = Planner::default()
            .plan_preview_with_registry(
                &part,
                crate::Planner::default()
                    .with_suggested_setups(&part, Job::default())
                    .unwrap(),
                &NextRegistry::default(),
            )
            .unwrap()
            .job;
        for operation in &mut job.operations {
            operation.enabled &= matches!(
                operation.kind.as_str(),
                "parallel_finish" | "waterline_finish" | "outside_profile" | "facing"
            );
        }
        let backends = [ContactBackend::Scalar, ContactBackend::Simd];
        let baseline_dir = std::env::var_os("CHIPWISE_BASELINE_PLANS");
        let mut expected = baseline_dir.map(|dir| {
            std::fs::read(std::path::Path::new(&dir).join(format!("{name}.json"))).unwrap()
        });
        let mut durations = [[[0.0; 5]; 2]; 2];
        for trial in 0..5 {
            for backend in [trial % 2, 1 - trial % 2] {
                let mut planner = Planner::default().with_contact_backend(backends[backend]);
                for (phase, times) in durations[backend].iter_mut().enumerate() {
                    let start = Instant::now();
                    let plan = planner.plan_preview(&part, job.clone()).unwrap();
                    times[trial] = start.elapsed().as_secs_f64() * 1000.0;
                    let bytes = serde_json::to_vec(&plan).unwrap();
                    if let Some(expected) = &expected {
                        let difference = expected.iter().zip(&bytes).position(|(a, b)| a != b);
                        assert!(
                            expected == &bytes,
                            "{name} backend {backend} phase {phase}: first differing byte {difference:?}, lengths {} and {}",
                            expected.len(),
                            bytes.len()
                        );
                    } else {
                        expected = Some(bytes);
                    }
                }
            }
        }
        let [[scalar_cold, scalar_warm], [simd_cold, simd_warm]] = durations.map(|phases| {
            phases.map(|mut times| {
                times.sort_by(f64::total_cmp);
                times[2]
            })
        });
        println!(
            "{name}: scalar {scalar_cold:.3} ms cold, {scalar_warm:.3} ms warm; SIMD {simd_cold:.3} ms cold, {simd_warm:.3} ms warm",
        );
        println!(
            "{name} plan SHA-256 {:x}",
            Sha256::digest(expected.unwrap())
        );
    }
}
