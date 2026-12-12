//! Independent checks of engagement projected along the direction of travel.
use chipwise_feeds::{
    engine::RESULTANT_FORCE_FACTOR,
    physics::{Band, Contact, Motion, PreparedCut},
    RecommendationRequest,
};
use chipwise_trig::{cos, sin, tan};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

const RPM: f64 = 2000.;
const FEED: f64 = 300.;
const RADIUS: f64 = 5.;
const FLUTES: i32 = 3;
const HELIX_DEG: f64 = 34.;
const ADVANCE: f64 = FEED / RPM / FLUTES as f64;

fn model() -> PreparedCut {
    let cases: serde_json::Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/rust-feeds/evaluate_cut.json"
    ))
    .unwrap();
    let case = cases["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "flat-baseline")
        .unwrap();
    let mut request: RecommendationRequest =
        serde_json::from_value(case["input"]["request"].clone()).unwrap();
    let tool = &mut request.profiles.tool;
    tool.diameter_mm = 2. * RADIUS;
    tool.flute_length_mm = Some(15.);
    tool.flutes = FLUTES;
    tool.helix_angle_deg = HELIX_DEG;
    PreparedCut::new(&request.profiles, None).unwrap()
}

fn motion() -> Motion {
    Motion {
        rpm: RPM,
        center_mm_min: FEED,
    }
}

fn close(actual: f64, expected: f64, relative: f64) {
    assert!(
        (actual - expected).abs() <= expected.abs() * relative,
        "{actual} differs from {expected} by more than {relative} relative"
    );
}

#[test]
fn equal_span_different_position_changes_projected_volume_and_chip() {
    let model = model();
    for (lo, hi, max_fraction) in [(PI / 3., FRAC_PI_2, 0.5), (-PI / 12., PI / 12., 1.)] {
        let bands = [Band {
            z_from_tip_mm: [0., 2.],
            arcs: &[[lo, hi]],
        }];
        let load = model
            .evaluate(motion(), Contact::Lateral(&bands))
            .unwrap()
            .loads
            .unwrap();
        let width = RADIUS * (sin(hi) - sin(lo));
        close(load.mrr_cm3_min, FEED * 2. * width / 1000., 1e-12);
        close(load.max_chip_mm, ADVANCE * max_fraction, 1e-12);
        close(
            load.mean_chip_mm,
            ADVANCE * width / (RADIUS * (hi - lo)),
            1e-12,
        );
    }
}

#[test]
fn wrapping_and_splitting_identical_contact_preserve_load() {
    let model = model();
    let single = [Band {
        z_from_tip_mm: [1., 5.],
        arcs: &[[TAU - 0.5, TAU + 0.25]],
    }];
    let split = [
        Band {
            z_from_tip_mm: [1., 2.],
            arcs: &[[-0.5, 0.], [0., 0.25]],
        },
        Band {
            z_from_tip_mm: [2., 5.],
            arcs: &[[-0.5, 0.25]],
        },
    ];
    let a = model
        .evaluate(motion(), Contact::Lateral(&single))
        .unwrap()
        .loads
        .unwrap();
    let b = model
        .evaluate(motion(), Contact::Lateral(&split))
        .unwrap()
        .loads
        .unwrap();
    close(a.mrr_cm3_min, b.mrr_cm3_min, 1e-12);
    close(a.mean_chip_mm, b.mean_chip_mm, 1e-12);
    close(a.peak_resultant_force_n, b.peak_resultant_force_n, 1e-10);
}

#[test]
fn disjoint_helical_contacts_match_direct_tooth_sampling() {
    // The gap shifts the second band in phase. Collapsing it or reversing the
    // helix both change the peak by over 30% for these asymmetric arcs.
    let bands = [
        Band {
            z_from_tip_mm: [0., 2.4],
            arcs: &[[-1.48, -0.82], [0.2, 0.46]],
        },
        Band {
            z_from_tip_mm: [5., 8.5],
            arcs: &[[0.5, 1.42]],
        },
    ];
    let model = model();
    let load = model
        .evaluate(motion(), Contact::Lateral(&bands))
        .unwrap()
        .loads
        .unwrap();

    // Midpoint quadrature over one pitch and the axial coordinate. Track
    // removed cross section and active edge length at each phase, without
    // using the evaluator's projection or extremum formulas.
    const N: usize = 1024;
    let pitch = TAU / f64::from(FLUTES);
    let twist = tan(HELIX_DEG.to_radians()) / RADIUS;
    let mut total_length = 0.;
    let mut total_area = 0.;
    let mut peak_area = 0_f64;
    for i in 0..N {
        let phase = pitch * (i as f64 + 0.5) / N as f64;
        let mut area = 0.;
        for band in &bands {
            let [lo, hi] = band.z_from_tip_mm;
            let dz = (hi - lo) / N as f64;
            for j in 0..N {
                let z = lo + dz * (j as f64 + 0.5);
                for flute in 0..FLUTES {
                    let angle = phase + pitch * f64::from(flute) - twist * z;
                    let theta = (angle + PI).rem_euclid(TAU) - PI;
                    if band.arcs.iter().any(|&[a, b]| a <= theta && theta < b) {
                        total_length += dz;
                        area += ADVANCE * cos(theta) * dz;
                    }
                }
            }
        }
        total_area += area;
        peak_area = peak_area.max(area);
    }
    let mean_area = total_area / N as f64;
    let speed_mm_min = RPM * TAU * RADIUS;
    close(load.mrr_cm3_min, mean_area * speed_mm_min / 1000., 0.0005);
    close(load.mean_chip_mm, total_area / total_length, 0.0005);
    close(load.max_chip_mm, ADVANCE * cos(0.2), 1e-12);
    close(
        load.peak_resultant_force_n,
        load.mean_tangential_force_n * RESULTANT_FORCE_FACTOR * peak_area / mean_area,
        0.005,
    );
}
