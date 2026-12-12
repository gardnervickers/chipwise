use super::*;
use crate::{
    evaluate_programmed_cut, CommandStatus, ProgrammedCut, RecommendationRequest, SpindleRange,
};

fn request() -> RecommendationRequest {
    let cases: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/rust-feeds/evaluate_cut.json"
    ))
    .unwrap();
    let case = cases["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "flat-baseline")
        .unwrap();
    serde_json::from_value(case["input"]["request"].clone()).unwrap()
}
pub(super) fn profiles() -> ProfileSnapshot {
    request().profiles
}
const MOTION: Motion = Motion {
    rpm: 2000.0,
    center_mm_min: 180.0,
};
fn close(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-9 * b.abs(), "{a} vs {b}");
}

#[test]
fn straight_wall_and_signed_bands_reproduce_programmed_loads() {
    let mut r = request();
    r.profiles.machine.holder_compliance_um_per_n = 0.1;
    r.profiles
        .machine
        .energy_factors
        .push((r.profiles.material.name.clone(), 1.4));
    for flutes in [1, 2, 3, 6] {
        for helix in [0.0, 30.0, 60.0] {
            r.profiles.tool.flutes = flutes;
            r.profiles.tool.helix_angle_deg = helix;
            let m = PreparedCut::new(&r.profiles, None).unwrap();
            for fraction in [0.001_f64, 0.15, 0.5, 0.8, 1.0] {
                let width_mm = r.profiles.tool.diameter_mm * fraction;
                let depth_mm = 12.0;
                let cut = evaluate_programmed_cut(
                    &r,
                    ProgrammedCut {
                        woc_mm: width_mm,
                        doc_mm: depth_mm,
                        rpm: MOTION.rpm,
                        feed_mm_min: MOTION.center_mm_min,
                        contour_to_center: 1.0,
                    },
                );
                let end = PI / 2.0;
                let arcs = [[end - 2.0 * chipwise_trig::asin(fraction.sqrt()), end]];
                let bands = [Band {
                    z_from_tip_mm: [0.0, depth_mm],
                    arcs: &arcs,
                }];
                for contact in [
                    Contact::StraightWall { width_mm, depth_mm },
                    Contact::Lateral(&bands),
                ] {
                    let loads = m.evaluate(MOTION, contact).unwrap().loads.unwrap();
                    close(loads.mrr_cm3_min, cut.mrr_cm3_min);
                    close(loads.power_kw, cut.power_kw);
                    close(loads.torque_nm, cut.torque_nm);
                    close(loads.peak_resultant_force_n, cut.peak_cutting_force_n);
                    close(loads.deflection_mm, cut.deflection_mm);
                    close(loads.stress_mpa, cut.bending_stress_mpa);
                }
            }
        }
    }
}

#[test]
fn selected_range_stays_fixed_outside_its_rpm_interval() {
    let mut p = profiles();
    p.machine.speed_ranges = vec![
        SpindleRange {
            name: "low".into(),
            min_rpm: 100.0,
            max_rpm: 1500.0,
            peak_torque_rpm: 500.0,
            spindle_power_kw: Some(0.5),
        },
        SpindleRange {
            name: "high".into(),
            min_rpm: 1200.0,
            max_rpm: 5000.0,
            peak_torque_rpm: 2000.0,
            spindle_power_kw: None,
        },
    ];
    assert!(PreparedCut::new(&p, None).is_err());
    assert!(PreparedCut::new(&p, Some("missing")).is_err());
    let low = PreparedCut::new(&p, Some("low")).unwrap();
    let cut = low.evaluate(MOTION, Contact::Air).unwrap();
    assert_eq!(cut.spindle_range.as_deref(), Some("low"));
    close(cut.capacity.power_kw, 0.5 * p.machine.power_scale);
    close(
        cut.capacity.torque_nm,
        0.5 * TORQUE_CONSTANT / MOTION.rpm * p.machine.torque_scale,
    );
    assert_eq!(
        cut.assess(&Limits::default()).unwrap().status,
        CommandStatus::ExceedsLimits
    );
    let high = PreparedCut::new(&p, Some("high")).unwrap();
    let cut = high.evaluate(MOTION, Contact::Air).unwrap();
    assert_eq!(cut.capacity.max_rpm, p.machine.max_rpm);
    assert_eq!(
        cut.assess(&Limits::default()).unwrap().status,
        CommandStatus::WithinLimits
    );
}

#[test]
fn rejects_invalid_or_ambiguous_geometry_and_motion() {
    let mut p = profiles();
    let m = PreparedCut::new(&p, None).unwrap();
    p.tool.ballnose = true;
    assert!(PreparedCut::new(&p, None).is_err());
    for v in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(m
            .evaluate(Motion { rpm: v, ..MOTION }, Contact::Air)
            .is_err());
        assert!(m
            .evaluate(
                Motion {
                    center_mm_min: v,
                    ..MOTION
                },
                Contact::Air
            )
            .is_err());
        assert!(m
            .station(Contact::StraightWall {
                width_mm: v,
                depth_mm: 1.0
            })
            .is_err());
    }
    let band = Band {
        z_from_tip_mm: [0.0, 1.0],
        arcs: &[[0.0, 0.1]],
    };
    assert!(m.station(Contact::Lateral(&[])).is_err());
    assert!(m.station(Contact::Lateral(&[band, band])).is_err());
    for z in [[0.0, 20.0], [1.0, 0.0], [0.0, f64::NAN], [-1.0, 0.0]] {
        assert!(m
            .station(Contact::Lateral(&[Band {
                z_from_tip_mm: z,
                ..band
            }]))
            .is_err());
    }
    for arcs in [
        &[][..],
        &[[PI, PI + 0.2]],
        &[[0.0, 7.0]],
        &[[0.0, f64::NAN]],
        &[[0.5, -0.5]],
        &[[-0.5, 0.5], [6.2, 6.4]],
    ] {
        assert!(m
            .station(Contact::Lateral(&[Band { arcs, ..band }]))
            .is_err());
    }
}

#[test]
fn reused_station_preserves_volume_and_load_height() {
    let mut p = profiles();
    p.material.chip_thickness_exponent = 0.0;
    let m = PreparedCut::new(&p, None).unwrap();
    let band = Band {
        z_from_tip_mm: [0.0, 2.0],
        arcs: &[[-PI, PI]],
    };
    let station = m.station(Contact::Lateral(&[band])).unwrap();
    let a = station.evaluate(MOTION).unwrap().loads.unwrap();
    let b = station
        .evaluate(Motion {
            center_mm_min: 360.0,
            ..MOTION
        })
        .unwrap()
        .loads
        .unwrap();
    close(a.area_mm2, p.tool.diameter_mm * 2.0);
    close(a.area_mm2, b.area_mm2);
    close(a.power_kw * 2.0, b.power_kw);
    close(a.peak_resultant_force_n * 2.0, b.peak_resultant_force_n);
    close(a.torque_nm * MOTION.rpm * 2.0 * PI / 60000.0, a.power_kw);
    let c = m
        .evaluate(
            MOTION,
            Contact::Lateral(&[Band {
                z_from_tip_mm: [10.0, 12.0],
                ..band
            }]),
        )
        .unwrap()
        .loads
        .unwrap();
    close(a.peak_resultant_force_n, c.peak_resultant_force_n);
    close(c.centroid_from_tip_mm, 11.0);
    assert!(c.holder_moment_n_mm < a.holder_moment_n_mm && c.deflection_mm < a.deflection_mm);
}
