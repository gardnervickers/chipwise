//! Reference and mutation acceptance through the public runner.

use chipwise_camcheck::{
    CaseReport, DisplayBundle, RunOptions, Tier, cases, gate::Gate, metrics::Metrics, run_case,
    sweep::Level,
};

/// Running every case and its mutations is the gate's CAM acceptance fast
/// tier (scripts/acceptance.py), which fails on a case that does not pass and
/// pins each mutation's failed gates. This keeps the rule that a case
/// registers at least two.
#[test]
fn every_registered_case_declares_at_least_two_mutations() {
    for case in cases() {
        assert!(case.mutations.len() >= 2, "{}", case.id);
    }
}

#[test]
fn fast_reports_prove_every_reference_and_mutation() {
    for case in cases() {
        let report = run_case(&case, &RunOptions::default()).unwrap();
        assert!(report.mutations.len() >= 2);
        assert_accepted(&report);
    }
}

#[test]
#[ignore = "Full tier fine-grid and rigid replay"]
fn full_reports_preserve_scoped_metrics_after_rigid_motion() {
    let options = RunOptions {
        tier: Tier::Full,
        ..RunOptions::default()
    };
    for case in cases() {
        let report = run_case(&case, &options).unwrap();
        assert_eq!(report.transforms.len(), case.transforms.len());
        assert_accepted(&report);
    }
}

fn assert_accepted(report: &CaseReport) {
    let failed = |gates: &[Gate]| {
        gates
            .iter()
            .filter(|gate| !gate.pass)
            .cloned()
            .collect::<Vec<_>>()
    };
    assert!(
        report.passed,
        "{} failed. Gates: {:?}. Mutations: {:?}. Transforms: {:?}.",
        report.case_id,
        failed(&report.gates),
        report
            .mutations
            .iter()
            .filter(|mutation| !mutation.passed)
            .collect::<Vec<_>>(),
        report
            .transforms
            .iter()
            .filter(|setup| !setup.passed)
            .map(|setup| (&setup.name, failed(&setup.gates)))
            .collect::<Vec<_>>(),
    );
}

#[test]
fn stable_reports_across_runs_and_thread_counts() {
    let case = cases()
        .into_iter()
        .find(|case| case.id == "coupon/pocket-box/flat6")
        .unwrap();
    let pool = |n| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
    };
    let run = || serde_json::to_vec(&run_case(&case, &RunOptions::default()).unwrap()).unwrap();
    let one = pool(1);
    let many = pool(4);
    let baseline = one.install(run);
    assert_eq!(baseline, one.install(run));
    assert_eq!(baseline, many.install(run));
    let report: CaseReport = serde_json::from_slice(&baseline).unwrap();
    assert_eq!(serde_json::to_vec(&report).unwrap(), baseline);
    let mut timed = report.clone();
    timed.timing = Some(chipwise_camcheck::report::Timing {
        plan_time_s: Some(0.2),
        sim_time_s: Some(0.5),
        elapsed_s: 1.0,
    });
    assert_eq!(
        timed.baseline_json().unwrap(),
        report.baseline_json().unwrap()
    );
    let metrics = report.metrics.unwrap();
    let restored: Metrics = serde_json::from_slice(&serde_json::to_vec(&metrics).unwrap()).unwrap();
    assert_eq!(restored, metrics);
    for gate in report.gates {
        let restored: Gate = serde_json::from_slice(&serde_json::to_vec(&gate).unwrap()).unwrap();
        assert_eq!(restored, gate);
    }
    let display = case.display_bundle().unwrap();
    let restored: DisplayBundle =
        serde_json::from_slice(&serde_json::to_vec(&display).unwrap()).unwrap();
    assert_eq!(restored, display);
}

#[test]
fn l4_reports_its_dependency_and_invalid_pitch_is_rejected() {
    let case = cases().remove(0);
    let l4 = RunOptions {
        level: Level::L4,
        ..RunOptions::default()
    };
    assert_eq!(
        run_case(&case, &l4).unwrap_err(),
        chipwise_camcheck::Error::LevelUnavailable
    );
    let invalid = RunOptions {
        spacing_mm: Some(f64::NAN),
        ..RunOptions::default()
    };
    assert!(run_case(&case, &invalid).is_err());
}
