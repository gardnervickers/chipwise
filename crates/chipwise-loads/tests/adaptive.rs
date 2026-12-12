#[path = "../examples/fixtures/mod.rs"]
mod fixtures;

use chipwise_feeds::physics::Limits;
use chipwise_loads::{Policy, ReplayConfig, analyze};
use chipwise_toolpath::ToolpathDocument;

fn run(
    doc: &ToolpathDocument,
    step: f64,
    adaptive: Option<f64>,
) -> Result<chipwise_loads::Analysis, String> {
    let profiles = serde_json::from_str(include_str!("../examples/profile.json")).unwrap();
    let mut config: ReplayConfig =
        serde_json::from_str(include_str!("../examples/stock.json")).unwrap();
    config.path_step_mm = step;
    config.adaptive_step_mm = adaptive;
    config.angular_samples = 88;
    let limits = Limits {
        max_force_n: Some(105.0),
        ..Limits::default()
    };
    analyze(
        &profiles,
        None,
        Policy {
            limits,
            ..Policy::default()
        },
        doc,
        config,
    )
}

#[test]
fn residual_rib_refinement_detects_the_second_overloaded_move() {
    let doc = fixtures::rib(450.);
    let fixed = run(&doc, 0.4, None).unwrap();
    let adaptive = run(&doc, 0.4, Some(0.05)).unwrap();
    let dense = run(&doc, 0.05, None).unwrap();
    let rows = &adaptive.report.samples;
    assert!(fixed.report.samples.len() < rows.len() && rows.len() < dense.report.samples.len());
    assert!(rows.windows(2).all(|p| p[0].time_s < p[1].time_s));
    for other in [&fixed, &dense] {
        assert_eq!(
            other.stock.material_fingerprint(),
            adaptive.stock.material_fingerprint()
        );
    }
    for s in &fixed.report.samples {
        let r = &rows[rows
            .binary_search_by(|x| x.time_s.total_cmp(&s.time_s))
            .unwrap()];
        assert_eq!(r.tip_mm, s.tip_mm);
        assert_eq!(
            r.reading.loads.unwrap().peak_resultant_force_n,
            s.reading.loads.unwrap().peak_resultant_force_n
        );
    }
    for (i, length) in [22., 6.6, 22., 11., 0.15, 6.45].into_iter().enumerate() {
        let sum: f64 = rows
            .iter()
            .filter(|r| r.item == i)
            .map(|r| r.distance_mm.unwrap())
            .inspect(|d| assert!(*d > 0.0))
            .sum();
        assert!((sum - length).abs() < 1e-10);
    }
    let crossing_peak = |a: &chipwise_loads::Analysis| {
        a.report
            .samples
            .iter()
            .filter(|r| r.item == 5)
            .map(|r| r.reading.loads.unwrap().peak_resultant_force_n)
            .fold(0.0, f64::max)
    };
    assert!(crossing_peak(&fixed) < 105.);
    assert!(crossing_peak(&adaptive) > 105.);
    assert!((crossing_peak(&adaptive) - crossing_peak(&dense)).abs() < 1.);
    // The extra probes cluster at transitions. A time-weighted mean
    // should still agree with a uniformly dense reference.
    let force = adaptive.report.summary().force_n.unwrap();
    let reference = dense.report.summary().force_n.unwrap();
    assert!(
        (force.mean - reference.mean).abs() < 0.5,
        "{force:?} vs {reference:?}"
    );
    assert!((force.std_dev - reference.std_dev).abs() < 0.5);
    // Two 14 mm slots plus the swept crossing of the residual rib.
    let exact = 2. * (14. * 6.35 * 2. + 0.25 * 6.35);
    assert!((adaptive.report.predicted_removed_mm3.unwrap() - exact).abs() < 0.2);
}

#[test]
fn stable_contact_needs_only_boundary_probes_and_short_lines_keep_one_sample() {
    let doc = fixtures::coupon(&[[4., 7.], [20., 7.], [20.02, 7.]], 360.);
    let adaptive = run(&doc, 0.4, Some(0.05)).unwrap();
    let rows = &adaptive.report.samples;
    assert_eq!(rows.iter().filter(|r| r.item == 0).count(), 42);
    assert_eq!(rows.iter().filter(|r| r.item == 1).count(), 1);
    assert!((adaptive.report.predicted_removed_mm3.unwrap() - 16.02 * 6.35 * 2.).abs() < 0.01);
    assert_eq!(run(&doc, 0.4, Some(0.4)).unwrap().report.samples.len(), 41);
    for invalid in [0., -1., 0.41, f64::NAN, f64::INFINITY, f64::MIN_POSITIVE] {
        assert!(run(&doc, 0.4, Some(invalid)).is_err());
    }
}
