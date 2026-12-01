use std::{cell::Cell, time::Instant};

use chipwise_camcore::{
    axis::MachineAdmissible,
    link::StandardLinker,
    pipeline::{self, OpInput, PlanEnv, PlanOptions},
};

use crate::{Job, OperationPlanningSource, Planned, Planner, analyse_step};

use super::super::{NextPlanError, NextRegistry, PlannedOperation, facing};
use super::rest::{add_mold_rest, mold_rest_prefix};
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
    let (parameter, value) = if operation.kind == "waterline_finish" {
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

fn time_samples(registry: &NextRegistry) {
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
        let job = Job::default();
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
fn mold_rest_plan_timings() {
    let part = analyse_step(include_bytes!("../../../../../cam/samples/mold.step")).unwrap();
    let registry = NextRegistry::production();
    MEASURE_REST.set(true);
    let (job, first) = mold_rest_prefix(&part);
    let mut plans = Vec::new();
    for (kind, tool, budget) in [
        ("rest_rough", "em3", 3.0),
        ("rest", "bm3", 3.0),
        ("pencil", "bm3", 2.0),
    ] {
        let (mut job, first) = if kind == "pencil" {
            mold_pencil_prefix(&job)
        } else {
            (job.clone(), first.clone())
        };
        let id = add_mold_rest(&mut job, &first, kind, tool);
        if kind == "pencil" {
            let op = job.operations.iter_mut().find(|op| op.id == id).unwrap();
            op.overrides.extend([
                ("floor_z_mm".into(), json!(-11.005)),
                (
                    "containment".into(),
                    json!({"minX":50.0,"maxX":58.0,"minY":65.0,"maxY":80.0}),
                ),
            ]);
        }
        let start = Instant::now();
        let plan = Planner::default().plan_preview(&part, job).unwrap();
        let elapsed = start.elapsed().as_secs_f64();
        let first_op = plan
            .job
            .operations
            .iter()
            .find(|op| op.id == first)
            .unwrap();
        let rest_op = plan.job.operations.iter().find(|op| op.id == id).unwrap();
        let timing = plan
            .operation_outcomes
            .iter()
            .find(|op| op["id"] == id)
            .unwrap()
            .planning;
        let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
        eprintln!(
            "mold {kind}: cold {elapsed:.3}s, operation {timing:?}, first {:?}, rest {:?} {:?}, load {}",
            first_op.status,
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
        let operation_s = timing.map_or(f64::INFINITY, |timing| timing.time_ms / 1000.0);
        plans.push((
            kind,
            budget,
            operation_s,
            first_op.status.as_deref() == Some("planned"),
            registry
                .plan_operation(&plan, &id)
                .map(|path| path.cutting_length())
                .map_err(|e| e.to_string()),
        ));
    }
    if std::env::var("CHIPWISE_ENFORCE_PLAN_BUDGET").as_deref() == Ok("1") {
        for (kind, budget, elapsed, prefix_planned, result) in plans {
            assert!(
                prefix_planned,
                "{kind}: the large-tool predecessor did not plan"
            );
            assert!(
                elapsed <= budget,
                "{kind}: {elapsed:.3}s exceeds {budget:.3}s"
            );
            assert!(
                matches!(result, Ok(length) if length > 0.0),
                "{kind}: {result:?}"
            );
        }
    }
}

// Use the mold's open ledge for pencil. The draft well's 2 mm
// floor fillet is larger than the 1.5 mm pencil ball in the bundled catalog.
fn mold_pencil_prefix(job: &Job) -> (Job, String) {
    let mut job = job.clone();
    let first = job
        .operations
        .iter_mut()
        .find(|op| op.kind == "parallel_finish")
        .unwrap();
    first.overrides.extend([
        ("tool".into(), json!("bm6")),
        ("floor_z_mm".into(), json!(-11.0)),
        ("stepover_mm".into(), json!(0.5)),
        ("slope_from_deg".into(), json!(0.0)),
        ("slope_to_deg".into(), json!(5.0)),
        ("cut_direction".into(), json!("conventional")),
        ("pass_angle_deg".into(), json!(0.0)),
        (
            "containment".into(),
            json!({"minX":2.0,"maxX":54.0,"minY":65.0,"maxY":80.0}),
        ),
    ]);
    let id = first.id.clone();
    for operation in &mut job.operations {
        operation.enabled = operation.id == id;
    }
    (job, id)
}

thread_local! {
    static MEASURE_REST: Cell<bool> = const { Cell::new(false) };
}

pub(in crate::engine) fn measure_rest(op: &OpInput<'_>) -> bool {
    MEASURE_REST.get()
        && !op.op.0.contains("waterline_finish")
        && !op.op.0.contains("parallel_finish")
}

pub(in crate::engine) fn plan_measured(
    op: &OpInput<'_>,
    input: chain::PlanInput<'_, '_>,
) -> Result<PlannedOperation, NextPlanError> {
    let failure = |stage, location, message| NextPlanError::Strategy {
        operation: op.op.0.clone(),
        stage,
        location,
        message,
    };
    let scene = chain::clearance_scene(input.part, input.fixtures, op.allowance)
        .map_err(|error| failure("Configure".into(), None, error.to_string()))?;
    let local;
    let part_bvh = if let Some(bvh) = scene.part_bvh(input.part) {
        bvh
    } else {
        local = chipwise_geom::Bvh::new(input.part);
        &local
    };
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
    let result = pipeline::plan_with_stats(op, &mut env, &linker, &PlanOptions::default());
    stages.advance(None);
    let (path, stats) = result.map_err(|error| {
        failure(
            format!("{:?}", error.stage),
            error.location.map(|p| p.to_array()),
            error.to_string(),
        )
    })?;
    eprintln!("{} PlanTimings {:?}", op.op.0, stats.timings);
    Ok(PlannedOperation {
        path,
        allowance: op.allowance,
        execution: None,
    })
}
