use std::time::{Duration, Instant};

use chipwise_cam::{Job, OperationPlanningSource, Planner, analyse_step};

#[path = "support/roughing.rs"]
mod roughing;

const BRACKET: &[u8] = include_bytes!("../../../cam/samples/bracket.step");

#[test]
#[ignore = "cold planning measurements for the default bracket job"]
fn default_bracket_plan_budget() {
    // The previous roughing implementation measured a fastest cold plan of
    // 21.0-30.4 s on a shared box; each budget is about twice the worst.
    const TOTAL_SECONDS: f64 = 61.0;
    // The pre-floors job refused both recessed finishes. Budget for the
    // completed paths and the top contour's rolling-stock retry, which
    // measured 2.86-4.20 s including its distinct stock mesh.
    const OPERATIONS: [(&str, f64); 3] = [
        ("top-flat_finish-7b510eb9549272b9", 1.0),
        ("top-flat_finish-c4c5dd7eb1aa8c2b", 1.0),
        ("top-outside_profile-a4505e7fe97c2e80", 8.4),
    ];

    let enforce =
        std::env::var_os("CHIPWISE_ENFORCE_PLAN_BUDGET").is_some_and(|value| value == "1");
    let part = analyse_step(BRACKET).unwrap();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    let mut fastest = Duration::MAX;
    let mut operation_ms = [f64::INFINITY; OPERATIONS.len()];
    for _ in 0..3 {
        let (plan, elapsed) = pool.install(|| {
            let start = Instant::now();
            let plan = Planner::default()
                .plan_preview_with_registry(
                    &part,
                    chipwise_cam::Planner::default()
                        .with_suggested_setups(&part, Job::default())
                        .unwrap(),
                    roughing::registry(),
                )
                .unwrap();
            (plan, start.elapsed())
        });
        fastest = fastest.min(elapsed);
        for outcome in &plan.operation_outcomes {
            assert_eq!(outcome["status"], "planned", "{outcome:?}");
        }
        for ((id, _), best) in OPERATIONS.iter().zip(&mut operation_ms) {
            let outcome = plan
                .operation_outcomes
                .iter()
                .find(|op| op["id"] == *id)
                .unwrap();
            assert_eq!(outcome["status"], "planned", "{id}: {outcome:?}");
            let planning = outcome.planning.unwrap();
            assert_eq!(planning.source, OperationPlanningSource::Planned);
            *best = best.min(planning.time_ms);
        }
        eprintln!("default bracket cold plan {elapsed:.3?}");
    }
    eprintln!("default bracket fastest cold plan {fastest:.3?}");
    let mut overruns = Vec::new();
    if fastest.as_secs_f64() > TOTAL_SECONDS {
        overruns.push(format!("total {fastest:.3?} exceeds {TOTAL_SECONDS:.3}s"));
    }
    for ((id, budget), time_ms) in OPERATIONS.into_iter().zip(operation_ms) {
        let elapsed = time_ms / 1000.0;
        eprintln!("{id} fastest {elapsed:.3}s");
        if elapsed > budget {
            overruns.push(format!("{id} {elapsed:.3}s exceeds {budget:.3}s"));
        }
    }
    if enforce {
        assert!(overruns.is_empty(), "{}", overruns.join("\n"));
    }
}
