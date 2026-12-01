//! Fixed-axis rest reference programs through the independent posted oracle.

use chipwise_camcheck::{L4Options, NamedTransform, RunOptions, cases, run_case, run_case_with_l4};
use chipwise_geom::{Point3, Rigid, glam::DQuat};

#[test]
fn rest_reference_reports_are_thread_independent_and_lower_at_the_tilted_axis() {
    let pool = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
    };
    let serial = pool(1);
    let parallel = pool(4);
    let rest_cases: Vec<_> = cases()
        .into_iter()
        .filter(|case| case.tags.iter().any(|tag| tag == "rest"))
        .collect();
    assert_eq!(rest_cases.len(), 3);
    for mut case in rest_cases {
        let replay = || {
            let report = run_case(&case, &RunOptions::default()).unwrap();
            assert!(report.passed, "{report:#?}");
            report.baseline_json().unwrap()
        };
        assert_eq!(
            serial.install(replay),
            parallel.install(replay),
            "{}",
            case.id
        );
        case.transforms.push(NamedTransform {
            name: "tilted-fixed-axis".into(),
            rigid: Rigid::from_rotation_translation(
                DQuat::from_rotation_z(40.0_f64.to_radians())
                    * DQuat::from_rotation_x(25.0_f64.to_radians()),
                Point3::ZERO,
            )
            .unwrap(),
        });
        let options = RunOptions {
            run_mutations: false,
            ..RunOptions::default()
        };
        let result = parallel.install(|| {
            run_case_with_l4(
                &case,
                &options,
                L4Options {
                    setup: Some("tilted-fixed-axis"),
                    ..L4Options::new("xyzbc-head-head")
                },
            )
        });
        let posted = result.unwrap_or_else(|error| panic!("{}: {error}", case.id));
        assert!(
            posted.passed,
            "{}: {:?}",
            case.id,
            posted
                .gates
                .iter()
                .filter(|gate| !gate.pass)
                .collect::<Vec<_>>(),
        );
    }
}
