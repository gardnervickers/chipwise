//! A finishing pass around the outside of a previously swept L-shaped slot
//! encounters fresh stock ahead of the cutter just before the inside corner.
#[path = "../examples/fixtures/mod.rs"]
pub mod fixtures;

use chipwise_feeds::{ProfileSnapshot, engine::RESULTANT_FORCE_FACTOR};
use chipwise_loads::{Metric, Policy, ReplayConfig, analyze};
use chipwise_toolpath::{Feed, Span};
use std::f64::consts::PI;

fn near(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} vs {expected} ± {tolerance}"
    );
}

#[test]
fn inside_corner_recovers_full_chip_and_the_swept_volume() {
    let mut profile: ProfileSnapshot =
        serde_json::from_str(include_str!("../examples/profile.json")).unwrap();
    // Two straight flutes and constant specific energy isolate the geometric
    // effect. Only one tooth can cut at a time on the leading half.
    profile.tool.diameter_mm = 4.;
    profile.tool.flute_length_mm = Some(4.);
    profile.tool.flutes = 2;
    profile.tool.helix_angle_deg = 0.;
    profile.material.chip_thickness_exponent = 0.;
    let stock = ReplayConfig {
        min_mm: [0., 0., -3.],
        max_mm: [12., 12., 0.],
        pitch_mm: 0.1,
        axial_step_mm: 0.5,
        path_step_mm: 0.1,
        adaptive_step_mm: None,
        angular_samples: 144,
        rpm: Some(3000.),
    };
    // Both legs enter or exit beyond the blank. Connect in air. Take the
    // rough slot slowly so that the global peak belongs to the finish pass.
    let mut doc = fixtures::coupon(
        &[
            [-3., 4.],
            [8., 4.],
            [8., 15.],
            [-3., 15.],
            [-3., 3.6],
            [8.4, 3.6],
            [8.4, 15.],
        ],
        300.,
    );
    let Span::ConstantAxis { moves, .. } = &mut doc.toolpaths[0].spans[0] else {
        unreachable!()
    };
    for m in &mut moves[..2] {
        m.feed = Feed::PerMinute(60.);
    }
    let report = analyze(&profile, None, Policy::default(), &doc, stock)
        .unwrap()
        .report;
    let straight = report.at_move(0, 4, 0.5).unwrap().reading.loads.unwrap();
    let last = report.at_move(0, 4, 0.999).unwrap();
    let corner = last.reading.loads.unwrap();

    // Straight wall is 0.4 mm wide. At the last incoming sample, the full
    // lower quadrant and part of the upper quadrant are cutting. The upper
    // intersection is on the old slot's vertical boundary x = 8 + R.
    let r = 2.;
    let depth = 2.;
    let upper = (r * r - (10. - last.tip_mm[0]).powi(2)).sqrt();
    near(straight.area_mm2, depth * 0.4, 0.015);
    near(corner.area_mm2, depth * (r + upper), 0.015);

    // At the straight wall, cos(theta_max) = sqrt(1 - (1 - 0.4/R)^2).
    // At the corner, theta = 0 is cutting and takes the whole advance.
    let advance = 300. / (3000. * 2.);
    near(straight.max_chip_mm, 0.6 * advance, 0.0001);
    near(corner.max_chip_mm, advance, 1e-9);
    let peak = report.peak(Metric::PeakResultantForceN).unwrap();
    assert_eq!(peak.sample.item, 4);
    assert!((7.9..=8.4).contains(&peak.sample.tip_mm[0]));
    let kc = 60_000. * profile.material.unit_power_kw_per_cm3_min * 1.14 * 1.25;
    near(
        peak.value,
        kc * depth * advance * RESULTANT_FORCE_FACTOR,
        1e-6,
    );
    near(
        peak.value / straight.peak_resultant_force_n,
        1. / 0.6,
        0.005,
    );

    // Outer 10.4 mm square less the untouched 6 mm inner square and
    // the complement of a quarter-circle in the outer corner.
    let exact = depth * (10.4 * 10.4 - 6. * 6. - r * r * (1. - PI / 4.));
    near(report.predicted_removed_mm3.unwrap(), exact, 0.5);
    near(report.stock_removed_mm3.unwrap(), exact, 0.5);
}
