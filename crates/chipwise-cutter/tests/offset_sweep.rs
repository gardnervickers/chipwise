use chipwise_cutter::{BarrelForm, CutterShape, Profile};

#[test]
fn inverted_lens_with_a_small_blend_offsets_without_a_sliver() {
    let diameter = 6.3091788301268785;
    let shape = CutterShape::Barrel {
        form: BarrelForm::Lens {
            diameter,
            profile_radius: 22.325110221521093,
            corner_radius: 0.036218161822728766,
        },
    };
    let flute = diameter * 1.5;
    let source = shape.profile(flute).unwrap().inverted();
    check_offset(
        &source,
        &shape,
        flute,
        true,
        0.05,
        &mut 0x8e71_78d5_e4af_2d10,
    );
}

#[test]
fn seeded_offset_sweep_preserves_exterior_distance() {
    let mut shapes = 0xe3cf_d42a_fe5b_ad73;
    let mut queries = 0xb396_a3a2_7f4f_b20d;
    for _ in 0..192 {
        for (shape, flute) in random_shapes(&mut shapes) {
            let profile = shape
                .profile(flute)
                .unwrap_or_else(|error| panic!("{shape:?}, flute={flute}: {error:?}"));
            let reflected = profile.inverted();
            for (inverted, source) in [(false, &profile), (true, &reflected)] {
                for allowance in [0.001, 0.01, 0.05, 0.5, 4.0, 20.0] {
                    check_offset(source, &shape, flute, inverted, allowance, &mut queries);
                }
            }
        }
    }
}

fn check_offset(
    source: &Profile,
    shape: &CutterShape,
    flute: f64,
    inverted: bool,
    allowance: f64,
    queries: &mut u64,
) {
    let case = || format!("{shape:?}, flute={flute}, inverted={inverted}, allowance={allowance}");
    let offset = source
        .offset(allowance)
        .unwrap_or_else(|error| panic!("{}: {error:?}", case()));
    let (bottom, top) = source.z_range();
    let r_high = source.max_radius() + allowance + 1.0;
    let expected_distance = |r, z| source.signed_distance(r, z).unwrap() - allowance;
    let check_exterior = |r: f64, z: f64, expected: f64| {
        let actual = offset.signed_distance(r, z).unwrap();
        assert!(
            (actual - expected).abs() <= 1e-9,
            "{} at (r={r}, z={z}): got {actual}, expected {expected}",
            case()
        );
    };

    for _ in 0..32 {
        let r = sample(queries, 0.0, r_high + 1.0);
        let z = sample(queries, bottom - allowance - 1.0, top + allowance + 1.0);
        let expected = expected_distance(r, z);
        if expected > 0.0 {
            check_exterior(r, z, expected);
        }
    }

    // Find the outer radius from the source's distance alone and probe just
    // outside it, so the test also exercises short visible bands near the surface.
    for _ in 0..4 {
        let z = sample(queries, bottom - allowance, top + allowance);
        let (mut low, mut high) = (0.0_f64, r_high);
        for _ in 0..40 {
            let mid = low.midpoint(high);
            if expected_distance(mid, z) > 0.0 {
                high = mid;
            } else {
                low = mid;
            }
        }
        let r = high + 1e-7;
        check_exterior(r, z, expected_distance(r, z));
    }
}

fn random_shapes(state: &mut u64) -> [(CutterShape, f64); 6] {
    let radius = log_sample(state, 0.5, 40.0);
    let diameter = 2.0 * radius;
    let corner = |state: &mut u64| log_sample(state, 1e-3, 0.9 * radius);

    let bull = (
        CutterShape::Bull {
            diameter,
            corner_radius: corner(state),
        },
        radius * sample(state, 1.1, 4.0),
    );

    let blend = corner(state);
    let flank = radius * sample(state, 1.3, 15.0);
    let rise = (radius - blend) * sample(state, 0.05, 0.8);
    let crown = blend + chord(flank - blend, rise);
    let end_drop = radius * sample(state, 0.05, 0.9);
    let tangent = (
        CutterShape::Barrel {
            form: BarrelForm::Tangent {
                diameter,
                profile_radius: flank,
                corner_radius: blend,
                crown_height: crown,
            },
        },
        crown + chord(flank, end_drop),
    );

    let blend = corner(state);
    let flank = radius * sample(state, 1.3, 40.0);
    let angle = sample(state, 0.02, 0.95);
    let s = angle.sin();
    let join_sine = sample(state, s + 0.025 * (1.0 - s), s + 0.9 * (1.0 - s));
    let taper = (
        CutterShape::Barrel {
            form: BarrelForm::Taper {
                tip_diameter: diameter,
                profile_radius: flank,
                corner_radius: blend,
                half_angle: angle,
            },
        },
        blend + (flank - blend) * join_sine - flank * s,
    );

    let lens = (
        CutterShape::Barrel {
            form: BarrelForm::Lens {
                diameter,
                profile_radius: radius * log_sample(state, 1.02, 100.0),
                corner_radius: corner(state),
            },
        },
        3.0 * radius,
    );

    let length = radius * sample(state, 1.2, 4.0);
    let angle = sample(state, 0.01, 1.18);
    let nose = radius * (1.0 - angle.sin());
    let tapered_ball = (
        CutterShape::TaperedBall {
            ball_diameter: diameter,
            half_angle: angle,
            length,
        },
        if sample(state, 0.0, 1.0) < 0.5 {
            nose * sample(state, 0.2, 0.95)
        } else {
            sample(state, nose, length)
        },
    );

    let lollipop = (
        CutterShape::Lollipop {
            diameter,
            neck_diameter: diameter * log_sample(state, 0.003, 0.99),
        },
        radius * sample(state, 2.05, 4.0),
    );
    [bull, tangent, taper, lens, tapered_ball, lollipop]
}

fn chord(radius: f64, sagitta: f64) -> f64 {
    (sagitta * (2.0 * radius - sagitta)).sqrt()
}

fn log_sample(state: &mut u64, low: f64, high: f64) -> f64 {
    sample(state, low.ln(), high.ln()).exp()
}

fn sample(state: &mut u64, low: f64, high: f64) -> f64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    let unit = (*state >> 11) as f64 / (1_u64 << 53) as f64;
    low + (high - low) * unit
}
