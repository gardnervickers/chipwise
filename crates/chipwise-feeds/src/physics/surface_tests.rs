//! Surface-of-revolution checks based on swept solids and normal advance.
use super::{tests::profiles, *};

const MOTION: Motion = Motion {
    rpm: 2000.,
    center_mm_min: 200.,
};
const FULL: &[[f64; 2]] = &[[-PI, PI]];

fn snapshot() -> ProfileSnapshot {
    let mut p = profiles();
    p.tool.diameter_mm = 8.;
    p.tool.flutes = 2;
    p.tool.flute_length_mm = Some(12.);
    p
}

fn disc(z: f64, inner: f64, outer: f64) -> SurfaceBand<'static> {
    SurfaceBand {
        axial_mm: [z, z],
        radial_mm: [inner, outer],
        radius_mm: (inner + outer) / 2.,
        slope: None,
        arcs: FULL,
    }
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-9 * expected.abs().max(1.),
        "{actual} vs {expected}"
    );
}

fn check(model: &PreparedCut, axial_fraction: f64, bands: &[SurfaceBand<'_>], area: f64) -> Loads {
    let prediction = model
        .evaluate(
            MOTION,
            Contact::Surface {
                axial_fraction,
                bands,
            },
        )
        .unwrap();
    assert_eq!(prediction.coverage, Coverage::Resolved);
    let load = prediction.loads.unwrap();
    close(load.area_mm2, area);
    close(load.mrr_cm3_min, area * MOTION.center_mm_min / 1000.);
    assert!(load.power_kw > 0. && load.torque_nm > 0.);
    close(
        load.torque_nm * MOTION.rpm * 2. * PI / 60_000.,
        load.power_kw,
    );
    assert!(load.mean_tangential_force_n > 0. && load.peak_resultant_force_n > 0.);
    load
}

#[test]
fn plunge_projects_the_face_and_excludes_a_pilot_hole() {
    let model = PreparedCut::from_profile(&snapshot(), None).unwrap();
    let full = check(&model, -1., &[disc(0., 0., 4.)], 16. * PI);
    let annulus = check(&model, -1., &[disc(0., 2., 4.)], 12. * PI);
    for load in [full, annulus] {
        close(load.centroid_from_tip_mm, 0.);
        close(load.mean_chip_mm, 0.05);
        close(load.max_chip_mm, 0.05);
        assert!(load.thrust_force_n > 0.);
    }
    // Constant normal thickness gives constant specific energy. Torque
    // follows removed area while tangential force follows active lip length.
    close(annulus.power_kw / full.power_kw, 0.75);
    close(
        annulus.mean_tangential_force_n / full.mean_tangential_force_n,
        0.5,
    );
}

#[test]
fn drill_point_has_full_bore_area_and_reduced_normal_chip() {
    let mut p = snapshot();
    p.family.name = "test_drill".into();
    p.tool.family = p.family.name.clone();
    p.family.geometry = "drill".into();
    p.tool.included_angle_deg = Some(2. * chipwise_trig::atan2(4., 3.).to_degrees());
    let model = PreparedCut::from_profile(&p, None).unwrap();
    let point = SurfaceBand {
        axial_mm: [0., 3.],
        radial_mm: [0., 4.],
        radius_mm: 2.,
        slope: Some(4. / 3.),
        arcs: FULL,
    };
    let load = check(&model, -1., &[point], PI * 16.);
    close(load.mean_chip_mm, 0.05 * 4. / 5.);
    close(load.max_chip_mm, 0.05 * 4. / 5.);
    assert!(load.thrust_force_n > 0.);
}

#[test]
fn ramp_sweeps_both_disc_and_leading_side_at_their_own_velocity() {
    let model = PreparedCut::from_profile(&snapshot(), None).unwrap();
    let side = SurfaceBand {
        axial_mm: [0., 3.],
        radial_mm: [4., 4.],
        radius_mm: 4.,
        slope: Some(0.),
        arcs: FULL,
    };
    let bands = [disc(0., 0., 4.), side];
    let load = check(&model, -0.6, &bands, 0.6 * 16. * PI + 0.8 * 8. * 3.);
    close(load.max_chip_mm, 0.8 * 0.05);
    assert!(load.thrust_force_n > 0.);
}

#[test]
fn external_undercut_profile_can_cut_toward_the_spindle() {
    let model = PreparedCut::from_profile(&snapshot(), None).unwrap();
    // A reverse taper with a flat shoulder, engaged over a half-turn.
    let half = &[[0., PI]];
    let bands = [
        SurfaceBand {
            axial_mm: [3., 5.],
            radial_mm: [4., 3.],
            radius_mm: 3.5,
            slope: Some(-0.5),
            arcs: half,
        },
        SurfaceBand {
            arcs: half,
            ..disc(5., 3., 1.)
        },
    ];
    let load = check(&model, 1., &bands, PI * (16. - 1.) / 2.);
    close(load.max_chip_mm, 0.05);
    assert!((3.0..5.0).contains(&load.centroid_from_tip_mm));
}

#[test]
fn invalid_surface_evidence_cannot_be_treated_as_air() {
    let model = PreparedCut::from_profile(&snapshot(), None).unwrap();
    let invalid = |axial_fraction, bands: &[SurfaceBand<'_>]| {
        assert!(model
            .station(Contact::Surface {
                axial_fraction,
                bands
            })
            .is_err());
    };
    for fraction in [f64::NAN, -1.01, 1.01] {
        invalid(fraction, &[disc(0., 0., 4.)]);
    }
    invalid(-1., &[]);
    for band in [
        disc(0., -1., 4.),
        disc(0., 1., 1.),
        SurfaceBand {
            radius_mm: f64::NAN,
            ..disc(0., 0., 4.)
        },
        SurfaceBand {
            axial_mm: [1., 2.],
            slope: Some(f64::NAN),
            ..disc(0., 0., 4.)
        },
        SurfaceBand {
            arcs: &[[0., PI], [1., 2.]],
            ..disc(0., 0., 4.)
        },
    ] {
        invalid(-1., &[band]);
    }
    let unknown = model.evaluate(MOTION, Contact::Unresolved).unwrap();
    assert_eq!(unknown.coverage, Coverage::Unresolved);
    assert!(unknown.loads.is_none());
}

#[test]
fn descending_taper_keeps_contact_beyond_the_lateral_half_turn() {
    let model = PreparedCut::from_profile(&snapshot(), None).unwrap();
    let taper = SurfaceBand {
        axial_mm: [0., 3.],
        radial_mm: [2., 4.],
        radius_mm: 3.,
        slope: Some(2. / 3.),
        arcs: FULL,
    };
    // The signed projected advance is proportional to 0.8 cos(theta) + 0.4.
    // Its positive interval is [-2π/3, 2π/3], including part of the rear half.
    let area = 3. * 3. * (0.8 * 3_f64.sqrt() + 0.4 * 4. * PI / 3.);
    let load = check(&model, -0.6, &[taper], area);
    close(load.max_chip_mm, 0.05 * 1.2 * 3. / 13_f64.sqrt());
}

#[test]
fn named_cutter_checks_both_endpoints_and_thrust_coverage() {
    let mut p = snapshot();
    p.machine.max_thrust_n = Some(1.);
    let model = PreparedCut::new(&p, None).unwrap();
    let margin = |contact| {
        model
            .evaluate(MOTION, contact)
            .unwrap()
            .assess(&Limits::default())
            .unwrap()
            .margins
            .into_iter()
            .find(|m| m.id == LimitId::ThrustN)
            .unwrap()
            .slack()
    };
    assert_eq!(margin(Contact::Unresolved), None);
    assert_eq!(margin(Contact::Air), Some(1.));
    let bands = [disc(0., 1., 4.)];
    assert!(
        margin(Contact::Surface {
            axial_fraction: -1.,
            bands: &bands
        })
        .unwrap()
            < 0.
    );
    for invalid in [
        disc(1., 0., 4.),
        disc(0., 4., 2.),
        SurfaceBand {
            axial_mm: [0., 2.],
            radial_mm: [3., 4.],
            radius_mm: 4.,
            slope: Some(0.),
            arcs: FULL,
        },
    ] {
        assert!(model
            .station(Contact::Surface {
                axial_fraction: -0.6,
                bands: &[invalid]
            })
            .is_err());
    }
}

#[test]
fn mixed_peak_matches_explicit_flute_rotation() {
    use chipwise_trig::{cos, tan};
    let mut p = snapshot();
    let lag = tan(p.tool.helix_angle_deg.to_radians()) / 4.;
    let bands = [
        SurfaceBand {
            arcs: &[[-2., 1.]],
            ..disc(0., 1., 4.)
        },
        SurfaceBand {
            axial_mm: [0., 2.],
            radial_mm: [4., 4.],
            radius_mm: 4.,
            slope: Some(0.),
            arcs: &[[-1., 1.3]],
        },
    ];
    for teeth in [1, 3, 5] {
        p.tool.flutes = teeth;
        let model = PreparedCut::from_profile(&p, None).unwrap();
        let geometry = model.surface(-0.6, &bands).unwrap();
        let pitch = 2. * PI / f64::from(teeth);
        let (mut best, mut total) = (0_f64, 0.);
        let steps = 50000;
        for i in 0..steps {
            let mut sum = 0.;
            for j in 0..teeth {
                let theta = pitch * (f64::from(j) + f64::from(i) / f64::from(steps));
                let wrap = |x: f64| (x + PI).rem_euclid(2. * PI) - PI;
                if (-2.0..1.).contains(&wrap(theta)) {
                    sum += 1.8;
                }
                let side = wrap(theta - lag);
                if (-1.0..1.3).contains(&side) {
                    sum += 1.6 * cos(side);
                }
            }
            best = best.max(sum);
            total += sum;
        }
        let ratio = best * f64::from(steps) / total;
        assert!(
            (ratio - geometry.peak_ratio).abs() < 0.0003,
            "{teeth}: {ratio} vs {}",
            geometry.peak_ratio
        );
    }
}
