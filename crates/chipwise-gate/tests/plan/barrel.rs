use std::time::Instant;

use chipwise_camcheck::{
    RunOptions,
    coupon::barrel::{CUSP_MM, SPACING_MM, Surface, build},
    run_case,
};
use chipwise_camcore::axis::{CurvatureMatched, LeadLean};
use chipwise_cutter::Cutter;
use chipwise_geom::{SurfaceCurvature, Unit3};

const BASELINE: &str =
    include_str!("../../../../cam/acceptance/metrics/barrel/coupons.fast.baseline.json");

/// The acceptance baselines of the three barrel coupons. The CAM acceptance
/// fast tier replays each coupon and its mutations against stock on every
/// full check and compares the result with these.
const ACCEPTANCE: [&str; 3] = [
    include_str!(
        "../../../../cam/acceptance/metrics/barrel/coupon/barrel-plane/taper-barrel.fast.json"
    ),
    include_str!(
        "../../../../cam/acceptance/metrics/barrel/coupon/barrel-cylinder/taper-barrel.fast.json"
    ),
    include_str!(
        "../../../../cam/acceptance/metrics/barrel/coupon/barrel-sphere/taper-barrel.fast.json"
    ),
];

/// Planning each barrel coupon: within the plan budget, at more than twice a
/// ball mill's stepover for the same crest, and to the recorded steps and
/// point count. What only a replay against stock shows (the crest left
/// between passes, gouging, collisions, the mutations) is in the coupon's
/// acceptance baseline, which must record this test's baseline values.
#[test]
fn barrel_coupons_plan_within_budget_at_twice_the_ball_stepover() {
    let baselines: serde_json::Value = serde_json::from_str(BASELINE).unwrap();
    assert_eq!(baselines["pitch_mm"].as_f64(), Some(SPACING_MM));
    assert_eq!(baselines["target_crest_mm"].as_f64(), Some(CUSP_MM));
    for (surface, acceptance) in [Surface::Plane, Surface::Cylinder, Surface::Sphere]
        .into_iter()
        .zip(ACCEPTANCE)
    {
        let timer = Instant::now();
        let (case, stepovers) = build(surface).unwrap();
        let plan_time_s = timer.elapsed().as_secs_f64();
        if std::env::var_os("CHIPWISE_ENFORCE_PLAN_BUDGET").is_some_and(|value| value == "1") {
            assert!(
                plan_time_s < 1.0,
                "{} planning: {plan_time_s:.6} s",
                case.id
            );
        }
        let points: usize = case.operations[0]
            .path
            .spans
            .iter()
            .map(|span| match span {
                chipwise_toolpath::Span::Simultaneous { samples, .. } => samples.len(),
                _ => 0,
            })
            .sum();
        let ratio = stepovers.barrel_mm / stepovers.ball_mm;
        assert!(ratio >= 2.0, "{}: stepover ratio {ratio:.6}", case.id);
        let baseline = &baselines["cases"][&case.id];
        for (field, actual) in [
            ("barrel_step_mm", stepovers.barrel_mm),
            ("ball4_step_mm", stepovers.ball_mm),
        ] {
            let expected = baseline[field].as_f64().unwrap();
            assert!(
                (actual - expected).abs() <= 0.000_002,
                "{} {field}: {actual:.6}, expected {expected:.6}",
                case.id
            );
        }
        assert_eq!(points, baseline["point_count"].as_u64().unwrap() as usize);

        let acceptance: serde_json::Value = serde_json::from_str(acceptance).unwrap();
        assert_eq!(acceptance["case_id"], case.id.as_str());
        assert_eq!(acceptance["passed"], true);
        assert_eq!(acceptance["spacing_mm"].as_f64(), Some(SPACING_MM));
        assert!(acceptance["mutations"].as_array().unwrap().len() >= 2);
        let metrics = &acceptance["metrics"];
        let crest = metrics["expectations"]["barrel/inter-pass-crest"]["value"]
            .as_f64()
            .unwrap();
        assert!(
            (crest - baseline["max_crest_mm"].as_f64().unwrap()).abs() <= SPACING_MM * 0.5,
            "{}: crest {crest:.6}",
            case.id
        );
        assert_eq!(metrics["gouge_max_mm"], baseline["gouge_mm"]);
        assert_eq!(metrics["sweep_move_count"], baseline["sweep_move_count"]);
        assert_eq!(metrics["collisions"], serde_json::json!([]));
    }
}

#[test]
fn barrel_stepovers_match_stock_on_planar_cylindrical_and_spherical_coupons() {
    let baselines: serde_json::Value = serde_json::from_str(BASELINE).unwrap();
    assert_eq!(baselines["pitch_mm"].as_f64(), Some(SPACING_MM));
    assert_eq!(baselines["target_crest_mm"].as_f64(), Some(CUSP_MM));
    for surface in [Surface::Plane, Surface::Cylinder, Surface::Sphere] {
        let timer = Instant::now();
        let (case, stepovers) = build(surface).unwrap();
        let plan_time_s = timer.elapsed().as_secs_f64();
        if std::env::var_os("CHIPWISE_ENFORCE_PLAN_BUDGET").is_some_and(|value| value == "1") {
            assert!(
                plan_time_s < 1.0,
                "{} planning: {plan_time_s:.6} s",
                case.id
            );
        }
        let points = case.operations[0]
            .path
            .spans
            .iter()
            .map(|span| match span {
                chipwise_toolpath::Span::Simultaneous { samples, .. } => samples.len(),
                _ => 0,
            })
            .sum();
        let report = run_case(
            &case,
            &RunOptions {
                spacing_mm: Some(SPACING_MM),
                plan_time_s: Some(plan_time_s),
                point_count: Some(points),
                ..RunOptions::default()
            },
        )
        .unwrap();
        let metrics = report.metrics.as_ref().unwrap();
        let ratio = stepovers.barrel_mm / stepovers.ball_mm;
        assert!(ratio >= 2.0, "{}: stepover ratio {ratio:.6}", case.id);
        let crest = metrics.expectations["barrel/inter-pass-crest"].value;
        eprintln!(
            "{}: target {CUSP_MM:.6}, crest {crest:.6}, barrel step {:.6}, ball step {:.6}, ratio {ratio:.6}, gouge {:.6}, {points} points, {} sweep moves; plan {plan_time_s:.6} s",
            case.id,
            stepovers.barrel_mm,
            stepovers.ball_mm,
            metrics.gouge_max_mm,
            metrics.sweep_move_count
        );
        for mutation in &report.mutations {
            eprintln!("{}: {:?}", case.id, mutation);
        }
        assert!(
            report.passed,
            "{}: {:?} {:?}",
            case.id,
            report
                .gates
                .iter()
                .filter(|gate| !gate.pass)
                .collect::<Vec<_>>(),
            report.mutations
        );
        let baseline = &baselines["cases"][&case.id];
        for (field, actual, band) in [
            ("barrel_step_mm", stepovers.barrel_mm, 0.000_002),
            ("ball4_step_mm", stepovers.ball_mm, 0.000_002),
            ("max_crest_mm", crest, SPACING_MM * 0.5),
            ("gouge_mm", metrics.gouge_max_mm, 0.000_002),
        ] {
            let expected = baseline[field].as_f64().unwrap();
            assert!(
                (actual - expected).abs() <= band,
                "{} {field}: {actual:.6}, expected {expected:.6} ± {band:.6}",
                case.id
            );
        }
        assert_eq!(
            metrics.point_count.unwrap(),
            baseline["point_count"].as_u64().unwrap() as usize
        );
        assert_eq!(
            metrics.sweep_move_count,
            baseline["sweep_move_count"].as_u64().unwrap() as usize
        );
        assert_eq!(metrics.collisions.len(), 0);
    }
}

#[test]
fn barrel_policy_refuses_contact_outside_the_cutting_zone() {
    let fallback = LeadLean {
        lead: 0.0,
        lean: 0.0,
    };
    for fraction in [-0.01, 0.0, 1.0, 1.01] {
        assert!(CurvatureMatched::new(fraction, fallback).is_err());
    }
    let (case, _) = build(Surface::Plane).unwrap();
    let cutter = Cutter::from_tool(&case.tools[0].definition).unwrap().cutter;
    let policy = CurvatureMatched::new(0.5, fallback).unwrap();
    let frame = SurfaceCurvature::new(Unit3::Z, Unit3::X, [0.0, 0.0]).unwrap();
    assert!(policy.sample(&cutter, frame, Unit3::Y, None).is_ok());
    // A vertical spindle would touch the tip disc and leave the flank zone.
    assert!(policy.at_axis(&cutter, frame, Unit3::Y, Unit3::Z).is_err());
}
