//! Layer and width proposals for a straight flank, checked against the
//! straight side-contact area and the layered section kernel.

use chipwise::strategy::flank::{
    Division, LayerChoice, Layering, Limits, LowerLayers, Mode, Refusal, layer_choices,
    schedule_layers,
};
use chipwise_cutter::{Cutter, CutterShape};

/// Straight side contact of one layer: depth times the engaged arc.
fn area(diameter: f64, c: &LayerChoice) -> f64 {
    let r = diameter / 2.;
    c.stepdown * r * (1. - c.width / r).acos()
}

fn check(h: f64, d: f64, w: f64, s: f64, side: Option<f64>) -> Vec<LayerChoice> {
    let all = layer_choices(h, d, w, s, side).unwrap();
    let n = (h / s).ceil() as usize;
    assert_eq!(
        all[0],
        LayerChoice {
            width: w,
            stepdown: s,
            layers: n
        }
    );
    for (i, c) in all.iter().enumerate() {
        assert!(
            c.width > 0. && c.width <= w && c.stepdown > 0. && c.stepdown <= s,
            "{c:?}"
        );
        assert_eq!(c.layers, (h / c.stepdown).ceil() as usize, "{c:?}");
        assert!(c.layers >= n && c.layers <= 10_000, "{c:?}");
        assert!(!all[..i].contains(c), "duplicate {c:?}");
        // The equal-depth estimate leaves the original step ceiling intact.
        if c.width < w {
            assert_eq!((c.stepdown, c.layers), (s, n), "{c:?}");
        }
    }
    let at = |max: f64, c: &LayerChoice| (area(d, c) - max).abs() <= 1e-9 * max;
    match side {
        Some(max) if area(d, &all[0]) > max => {
            // The area step is offered whenever its count is representable.
            let step = max
                / area(
                    d,
                    &LayerChoice {
                        stepdown: 1.,
                        ..all[0]
                    },
                );
            if (h / step).ceil() <= 10_000. {
                assert!(all.iter().any(|c| c.width == w && at(max, c)), "{all:?}");
            }
            if area(
                d,
                &LayerChoice {
                    stepdown: h / n as f64,
                    ..all[0]
                },
            ) > max
            {
                let narrow = all.iter().find(|c| c.width < w).expect("narrower width");
                assert!(
                    at(
                        max,
                        &LayerChoice {
                            stepdown: h / n as f64,
                            ..*narrow
                        }
                    ),
                    "{narrow:?}"
                );
            }
        }
        _ => assert!(all.iter().all(|c| c.width == w && c.layers == n), "{all:?}"),
    }
    all
}

#[test]
fn choices_follow_the_straight_area_rule() {
    // r = 3, w = 1.2: arc acos(0.6). Original area 4·3·0.9273 ≈ 11.1 mm².
    let all = check(6., 6., 1.2, 4., None);
    let mid = all
        .iter()
        .find(|c| c.layers == 2 && c.stepdown < 4.)
        .expect("midpoint");
    assert!((mid.stepdown - 3.5).abs() < 1e-12, "{mid:?}");
    assert_eq!(check(6., 6., 1.2, 4., Some(20.)), all);
    // 6 mm² needs about 2.16 mm (3 layers); equal halves still exceed it.
    let all = check(6., 6., 1.2, 4., Some(6.));
    assert!(
        all.iter()
            .any(|c| c.layers == 3 && (c.stepdown - 2.5).abs() < 1e-12)
    );
    // A materially different tool, height and limit.
    for side in [None, Some(1.), Some(5.), Some(9.), Some(40.)] {
        check(7.5, 8., 2., 3., side);
        check(2.5, 10., 10., 3., side);
    }
}

#[test]
fn invalid_inputs_and_unrepresentable_counts_are_refused() {
    let (nan, inf) = (f64::NAN, f64::INFINITY);
    for (h, d, w, s, side) in [
        (0., 6., 1., 2., None),
        (-1., 6., 1., 2., None),
        (nan, 6., 1., 2., None),
        (inf, 6., 1., 2., None),
        (6., 0., 0., 2., None),
        (6., inf, 1., 2., None),
        (6., 6., 0., 2., None),
        (6., 6., 6.5, 2., None),
        (6., 6., 1., 0., None),
        (6., 6., 1., nan, None),
        (6., 6., 1., 2., Some(0.)),
        (6., 6., 1., 2., Some(-1.)),
        (6., 6., 1., 2., Some(nan)),
    ] {
        assert_eq!(
            layer_choices(h, d, w, s, side),
            Err(Refusal::Limits),
            "{h} {d} {w} {s}"
        );
    }
    for (h, s) in [(10_001., 1.), (1e308, 1e-308), (1e-308, 1e308)] {
        assert_eq!(
            layer_choices(h, 6., 1., s, None),
            Err(Refusal::Resolution),
            "{h} {s}"
        );
    }
    // At the limit the original stands; deeper counts are skipped, not refused.
    let all = check(10_000., 6., 1.2, 1., Some(0.5));
    assert!(all.iter().all(|c| c.layers == 10_000));
}

#[test]
fn layer_counts_match_the_section_kernel() {
    // Straight wall 6 tall that falls inward by 1.2, flat em6, short flute.
    let profile = [(0., 8.6), (6., 7.4)];
    let cutter = Cutter::new(CutterShape::Flat { diameter: 6. }, 4.5).unwrap();
    let all = check(6., 6., 1.2, 4., Some(6.));
    assert!(all.iter().map(|c| c.layers).max() > Some(2));
    for c in all {
        let limits = Limits {
            leave_min: 0.225,
            leave_max: 0.31,
            width: c.width,
        };
        let layering = Layering {
            division: Division::Equal,
            stepdown: c.stepdown,
            shank_diameter: 6.,
            tilt_clearance: 0.01,
            protected: 0.4,
            lower: LowerLayers::Upright,
        };
        for division in [Division::Equal, Division::DeepTop, Division::DeepBottom] {
            let layers = schedule_layers(
                &profile,
                10.,
                &cutter,
                limits,
                Mode::Levels,
                Layering {
                    division,
                    ..layering
                },
            )
            .unwrap();
            assert_eq!(layers.len(), c.layers, "{c:?} {division:?}");
        }
    }
}

#[test]
fn identical_depth_proposals_collapse_but_distinct_widths_survive() {
    // At half diameter the contact arc is pi mm. The area proposal
    // lands exactly on the midpoint between three and four mm.
    let v = layer_choices(6., 4., 2., 4., Some(3.5 * std::f64::consts::PI)).unwrap();
    assert_eq!(v.len(), 2);
    assert_eq!(v[1].stepdown, 3.5);

    // A narrow slice can round 1 - width/radius to one.
    let v = layer_choices(1., 4., 1e-20, 1., Some(1e-10)).unwrap();
    assert!(v.iter().any(|c| (c.stepdown - 0.5).abs() < 1e-12));
    assert!((v.last().unwrap().width - 2.5e-21).abs() < 1e-32);
}
