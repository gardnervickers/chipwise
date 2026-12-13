use super::*;

const FLUTE: f64 = 4.5;
const LIMITS: Limits = Limits {
    leave_min: 0.225,
    leave_max: 0.31,
    width: 1.2,
};
// Straight wall 6 tall that falls inward by 1.2.
const DRAFT: [(f64, f64); 2] = [(0., 8.6), (6., 7.4)];

fn tool() -> Cutter {
    Cutter::new(CutterShape::Flat { diameter: 6. }, FLUTE).unwrap()
}
fn settings(lower: LowerLayers) -> Layering {
    Layering {
        stepdown: 3.,
        shank_diameter: 6.,
        tilt_clearance: 0.01,
        protected: 0.40,
        lower,
        division: Division::Equal,
    }
}
fn plan(
    p: &[(f64, f64)],
    outer: f64,
    mode: Mode,
    lower: LowerLayers,
) -> Result<Vec<Vec<Cut>>, Refusal> {
    schedule_layers(p, outer, &tool(), LIMITS, mode, settings(lower))
}
fn divided(lower: LowerLayers, stepdown: f64, division: Division) -> Layering {
    Layering {
        stepdown,
        division,
        ..settings(lower)
    }
}
fn run(p: &[(f64, f64)], outer: f64, mode: Mode, s: Layering) -> Result<Vec<Vec<Cut>>, Refusal> {
    schedule_layers(p, outer, &tool(), LIMITS, mode, s)
}
fn floors(layers: &[Vec<Cut>]) -> Vec<f64> {
    layers.iter().map(|l| l[0].z).collect()
}
fn close(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9)
}
fn same(a: &[Vec<Cut>], b: &[Vec<Cut>], dz: f64, dy: f64) {
    assert_eq!(a.len(), b.len());
    for (a, b) in a.iter().zip(b) {
        assert_eq!(a.len(), b.len());
        for (a, b) in a.iter().zip(b) {
            assert!((b.z - a.z - dz).abs() < 1e-9 && (b.y - a.y - dy).abs() < 1e-9);
            assert!((b.slope - a.slope).abs() < 1e-12);
        }
    }
}

// Layer boundaries, top first. The fewest layers no deeper than the
// stepdown. Equal splits the height evenly. DeepTop stacks full layers from
// the top and leaves the remainder at the floor. DeepBottom stacks them from
// the floor and leaves the remainder as the first cut.
fn edges(floor: f64, top: f64, s: Layering) -> Vec<f64> {
    let n = ((top - floor) / s.stepdown).ceil() as usize;
    let h = (top - floor) / n as f64;
    let e = (0..=n)
        .map(|k| match s.division {
            Division::Equal => top - h * k as f64,
            Division::DeepTop if k == n => floor,
            Division::DeepTop => top - s.stepdown * k as f64,
            Division::DeepBottom if k == 0 => top,
            Division::DeepBottom => floor + s.stepdown * (n - k) as f64,
        })
        .collect::<Vec<_>>();
    assert!(e[0] == top && e[n] == floor);
    for w in e.windows(2) {
        assert!(w[0] > w[1] && w[0] - w[1] <= s.stepdown + 1e-9, "{e:?}");
    }
    e
}
fn strokes(layers: &[Vec<Cut>]) -> usize {
    layers.iter().map(Vec::len).sum()
}
fn wall(p: &[(f64, f64)], z: f64) -> f64 {
    let i = p.partition_point(|v| v.0 <= z).clamp(1, p.len() - 1);
    let (a, b) = (p[i - 1], p[i]);
    a.1 + (b.1 - a.1) / (b.0 - a.0) * (z - a.0)
}

// Sample the work-facing generator of every stroke at local heights. Within
// the flute it must not cut into the allowance, also above its own band. The
// shank has the same diameter and must stay outside anything a layer above
// may have left. Inside its band each layer leaves the residual band.
fn check(p: &[(f64, f64)], outer: f64, s: Layering, layers: &[Vec<Cut>]) {
    let (floor, top) = (p[0].0, p[p.len() - 1].0);
    let e = edges(floor, top, s);
    assert_eq!(layers.len(), e.len() - 1);
    for (k, cuts) in layers.iter().enumerate() {
        let (lo, hi) = (e[k + 1], e[k]);
        assert!(
            (cuts[0].z - lo).abs() < 1e-9 && cuts[0].slope == 0.,
            "floor {k} {cuts:?}"
        );
        assert!(
            cuts.iter()
                .all(|c| (lo - 1e-9..hi).contains(&c.z) && c.slope <= 0.)
        );
        for i in 0..600 {
            let z = floor + (top - floor) * (i as f64 + 0.5) / 600.;
            let w = wall(p, z);
            let mut spans = vec![];
            let mut inner = outer;
            for c in cuts {
                let dz = z - c.z;
                if dz < 0. {
                    continue;
                }
                let y = c.slope.mul_add(dz, c.y);
                if dz * chipwise_trig::hypot(c.slope, 1.) > FLUTE {
                    assert!(y >= w + s.protected - 1e-9, "shank {k} {c:?} {z}");
                    continue;
                }
                assert!(y >= w + LIMITS.leave_min - 1e-9, "gouge {k} {c:?} {z}");
                if z > hi {
                    continue;
                }
                assert!(inner - y <= LIMITS.width + 1e-9, "wide {k} {c:?} {z}");
                inner = inner.min(y);
                let end = if c.slope < 0. {
                    c.y - dz / c.slope
                } else {
                    f64::INFINITY
                };
                spans.push((y, end.min(y + 6. * chipwise_trig::hypot(c.slope, 1.))));
            }
            if !(lo..hi).contains(&z) {
                continue;
            }
            spans.sort_by(|a, b| b.1.total_cmp(&a.1));
            let mut remaining = outer;
            for (y, far) in spans {
                if far >= remaining - 1e-10 {
                    remaining = remaining.min(y);
                }
            }
            assert!(
                remaining <= w + LIMITS.leave_max + 1e-9,
                "rim {k} {z} {}",
                remaining - w
            );
        }
    }
}

#[test]
fn equal_layers_from_the_top_reach_a_wall_taller_than_the_flute() {
    assert_eq!(
        super::super::schedule(&DRAFT, 10., &tool(), LIMITS, Mode::Levels),
        Err(Refusal::Flute)
    );
    for lower in [LowerLayers::Upright, LowerLayers::Above { margin: 0.10 }] {
        let layers = plan(&DRAFT, 10., Mode::Levels, lower).unwrap();
        assert_eq!(layers.len(), 2);
        check(&DRAFT, 10., settings(lower), &layers);
    }
}

#[test]
fn other_sections_and_frames() {
    // Two facets, 7 tall: three layers of 7/3 under a tilted top layer.
    let p = [(2., 5.), (5., 4.7), (9., 3.9)];
    for lower in [LowerLayers::Upright, LowerLayers::Above { margin: 0.10 }] {
        let layers = plan(&p, 7., Mode::Supports, lower).unwrap();
        assert_eq!(layers.len(), 3);
        check(&p, 7., settings(lower), &layers);
        let base = plan(&DRAFT, 10., Mode::Levels, lower).unwrap();
        let moved = DRAFT.map(|(z, y)| (z + 40., y - 25.));
        let shifted = plan(&moved, -15., Mode::Levels, lower).unwrap();
        assert_eq!(shifted.len(), base.len());
        for (a, b) in base.iter().zip(&shifted) {
            assert_eq!(a.len(), b.len());
            for (a, b) in a.iter().zip(b) {
                assert!((b.z - a.z - 40.).abs() < 1e-9 && (b.y - a.y + 25.).abs() < 1e-9);
                assert!((b.slope - a.slope).abs() < 1e-12);
            }
        }
    }
}

#[test]
fn near_vertical_wall_leaves_no_room_for_the_shank() {
    for lower in [LowerLayers::Upright, LowerLayers::Above { margin: 0.10 }] {
        assert_eq!(
            plan(&[(0., 8.6), (6., 8.59)], 10., Mode::Levels, lower),
            Err(Refusal::Shank)
        );
    }
}

#[test]
fn refuse_invalid_layering_and_limits() {
    let s = settings(LowerLayers::Above { margin: 0.10 });
    let run = |limits, s| schedule_layers(&DRAFT, 10., &tool(), limits, Mode::Levels, s);
    for stepdown in [0., -3., f64::NAN, f64::INFINITY] {
        assert_eq!(
            run(LIMITS, Layering { stepdown, ..s }),
            Err(Refusal::Limits)
        );
    }
    for protected in [0.3, -1., f64::NAN] {
        assert_eq!(
            run(LIMITS, Layering { protected, ..s }),
            Err(Refusal::Limits)
        );
    }
    for limits in [
        Limits {
            leave_max: 0.225,
            ..LIMITS
        },
        Limits {
            leave_min: -0.01,
            ..LIMITS
        },
        Limits {
            width: 0.,
            ..LIMITS
        },
    ] {
        assert_eq!(run(limits, s), Err(Refusal::Limits));
    }
}

#[test]
fn tilt_above_reaches_past_the_whole_wall() {
    let option = LowerLayers::Above { margin: 0.1 };
    let layers = plan(&DRAFT, 10., Mode::Variable, option).unwrap();
    check(&DRAFT, 10., settings(option), &layers);
    let lower = &layers[1];
    assert!(lower.iter().any(|c| c.slope < 0.));
    assert!(
        lower
            .iter()
            .filter(|c| c.slope < 0.)
            .all(|c| c.z + FLUTE / chipwise_trig::hypot(c.slope, 1.) >= 6.1)
    );
    let upright = plan(&DRAFT, 10., Mode::Variable, LowerLayers::Upright).unwrap();
    assert!(strokes(&layers) < strokes(&upright));
    let high = plan(
        &DRAFT,
        10.,
        Mode::Variable,
        LowerLayers::Above { margin: 2. },
    )
    .unwrap();
    assert_eq!(high, upright);
}

#[test]
fn refuse_oversized_shank_and_unbounded_upper_stock() {
    let base = settings(LowerLayers::Upright);
    let run = |s| schedule_layers(&DRAFT, 10., &tool(), LIMITS, Mode::Levels, s);
    assert_eq!(
        run(Layering {
            shank_diameter: 6.1,
            ..base
        }),
        Err(Refusal::Shank)
    );
    assert_eq!(
        run(Layering {
            protected: 1.5,
            ..base
        }),
        Err(Refusal::Limits)
    );
    assert_eq!(
        run(Layering {
            lower: LowerLayers::Above { margin: 0. },
            ..base
        }),
        Err(Refusal::Limits)
    );
}

#[test]
fn steeper_lower_facet_cannot_extend_an_inclined_pass_into_a_vertical_wall() {
    let profile = [(0., 8.6), (3., 7.4), (6., 7.4)];
    let upright = plan(&profile, 10., Mode::Levels, LowerLayers::Upright).unwrap();
    let lifted = plan(
        &profile,
        10.,
        Mode::Levels,
        LowerLayers::Above { margin: 0.10 },
    )
    .unwrap();
    assert_eq!(upright, lifted);
}

const LOWER: [LowerLayers; 2] = [LowerLayers::Upright, LowerLayers::Above { margin: 0.10 }];
const DEEP: [Division; 2] = [Division::DeepTop, Division::DeepBottom];

#[test]
fn deep_divisions_stack_full_layers_and_leave_one_shallow_remainder() {
    // Two drafts: 6 tall at 2.5 leaves 1, 7 tall at 3 leaves 1.
    let facets = [(2., 5.), (5., 4.7), (9., 3.9)];
    let cases: [(&[(f64, f64)], f64, Mode, f64, [f64; 3], [f64; 3]); 2] = [
        (&DRAFT, 10., Mode::Levels, 2.5, [3.5, 1., 0.], [5., 2.5, 0.]),
        (&facets, 7., Mode::Supports, 3., [6., 3., 2.], [8., 5., 2.]),
    ];
    for (p, outer, mode, stepdown, top_first, bottom_first) in cases {
        let height = p[p.len() - 1].0 - p[0].0;
        let remainder = height - 2. * stepdown;
        for lower in LOWER {
            for division in DEEP {
                let s = divided(lower, stepdown, division);
                let layers = run(p, outer, mode, s).unwrap();
                check(p, outer, s, &layers);
                let f = floors(&layers);
                let depths = std::iter::once(p[p.len() - 1].0)
                    .chain(f.iter().copied())
                    .collect::<Vec<_>>()
                    .windows(2)
                    .map(|w| w[0] - w[1])
                    .collect::<Vec<_>>();
                match division {
                    Division::DeepTop => {
                        assert!(close(&f, &top_first), "{f:?}");
                        assert!(close(&depths, &[stepdown, stepdown, remainder]));
                    }
                    Division::DeepBottom => {
                        assert!(close(&f, &bottom_first), "{f:?}");
                        assert!(close(&depths, &[remainder, stepdown, stepdown]));
                    }
                    Division::Equal => unreachable!(),
                }
            }
        }
    }
}

#[test]
fn deep_divisions_follow_translated_sections_at_an_inexact_stepdown() {
    // 6 / 2.7 needs three layers; 2.7 is not exact in binary.
    let moved = DRAFT.map(|(z, y)| (z + 40., y - 25.));
    for lower in LOWER {
        for division in DEEP {
            let s = divided(lower, 2.7, division);
            let base = run(&DRAFT, 10., Mode::Levels, s).unwrap();
            check(&DRAFT, 10., s, &base);
            let shifted = run(&moved, -15., Mode::Levels, s).unwrap();
            check(&moved, -15., s, &shifted);
            same(&base, &shifted, 40., -25.);
        }
    }
}

#[test]
fn exact_multiples_divide_identically() {
    let facets = [(2., 5.), (5., 4.7), (9., 3.9)];
    let moved = DRAFT.map(|(z, y)| (z + 40., y - 25.));
    let cases: [(&[(f64, f64)], f64, Mode, f64); 4] = [
        (&DRAFT, 10., Mode::Levels, 3.),
        (&DRAFT, 10., Mode::Levels, 2.),
        (&moved, -15., Mode::Levels, 2.),
        (&facets, 7., Mode::Supports, 3.5),
    ];
    for (p, outer, mode, stepdown) in cases {
        for lower in LOWER {
            let equal = run(p, outer, mode, divided(lower, stepdown, Division::Equal)).unwrap();
            for division in DEEP {
                let s = divided(lower, stepdown, division);
                let layers = run(p, outer, mode, s).unwrap();
                check(p, outer, s, &layers);
                same(&equal, &layers, 0., 0.);
            }
        }
    }
}

#[test]
fn deep_layer_beyond_the_flute_refuses_where_equal_layers_reach() {
    // At 5 mm, equal layers are 3 deep, but either deep division puts a 5 mm
    // layer under a 4.5 mm flute: at the top first, or at the floor.
    for lower in LOWER {
        let s = divided(lower, 5., Division::Equal);
        let layers = run(&DRAFT, 10., Mode::Levels, s).unwrap();
        check(&DRAFT, 10., s, &layers);
        for division in DEEP {
            assert_eq!(
                run(&DRAFT, 10., Mode::Levels, divided(lower, 5., division)),
                Err(Refusal::Flute)
            );
        }
    }
}

#[test]
fn deep_divisions_keep_the_shank_refusal_on_a_near_vertical_wall() {
    // Whichever layer reaches the floor puts its shank beside the wall.
    let p = [(0., 8.6), (6., 8.59)];
    for lower in LOWER {
        for division in DEEP {
            assert_eq!(
                run(&p, 10., Mode::Levels, divided(lower, 2.5, division)),
                Err(Refusal::Shank)
            );
        }
    }
}

#[test]
fn rising_draft_allows_a_raised_middle_layer_but_reversing_it_blocks_the_extension() {
    for (mid, expected) in [(7.7, true), (7.1, false)] {
        let profile = [(-1., 9.), (2., 8.3), (5., mid), (8., 6.8)];
        let s = settings(LowerLayers::Above { margin: 0.10 });
        let layers = plan(&profile, 10., Mode::Variable, s.lower).unwrap();
        check(&profile, 10., s, &layers);
        assert_eq!(layers[1].iter().any(|c| c.slope < 0.), expected);
    }
}
