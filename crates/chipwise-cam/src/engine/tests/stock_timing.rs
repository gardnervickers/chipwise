use std::time::Instant;

use crate::{Job, OperationPlanningSource, Planned, Planner, analyse_step};

use super::super::{NextRegistry, facing};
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
            .plan_preview_with_registry(&part, Job::default(), &NextRegistry::default())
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
