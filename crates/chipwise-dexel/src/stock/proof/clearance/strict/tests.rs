use super::*;
use crate::stock::{
    StockShape,
    planning::{ProfileSlab, SlabRadius},
    seed,
};

fn mill(r: f64) -> Profile {
    Profile::from_slabs(
        &[ProfileSlab {
            z: [0., 4.],
            radius: SlabRadius::Linear { low: r, high: r },
            component: Component::Cutter,
        }],
        0.,
    )
    .unwrap()
}

fn crossing(turn: bool, bore: f64, error: f64) -> (Prefix, Stroke) {
    let mut stock = seed::shape(StockShape::Box {
        min: [-1.; 3],
        max: [1.; 3],
    })
    .unwrap();
    let point = |[x, y, z]: Point| if turn { [-z, y, x] } else { [x, y, z] };
    let vertical = point([0., 0., 1.]);
    let upper = Stroke {
        profile: mill(0.9),
        from: Pose {
            tip: point([-0.4, 0., 0.05]),
            axis: vertical,
        },
        end: point([0.3, 0., 0.05]),
        error: 0.,
        cutting: true,
    };
    let tip = point([0., -2., bore]);
    let side = Stroke {
        profile: mill(0.85),
        from: Pose {
            tip,
            axis: point([0., 1., 0.]),
        },
        end: tip,
        error,
        cutting: true,
    };
    let mut budget = Budget::new(1000, 1 << 16, &|| false);
    stock.push(upper, &mut budget).unwrap();
    stock.push(side, &mut budget).unwrap();
    (
        stock,
        Stroke {
            profile: mill(0.3),
            from: Pose {
                tip: point([0., 0., 2.]),
                axis: vertical,
            },
            end: point([0., 0., -0.95]),
            error: 0.,
            cutting: false,
        },
    )
}

fn proof(stock: &Prefix, stroke: &Stroke, gap: f64, budget: &mut Budget<'_>) -> Result<bool, Stop> {
    let chord = stroke.chord()?;
    let band = stroke.profile.bands[0];
    let region = chord
        .bounds(band, gap)
        .intersection(stock.bounds())
        .unwrap();
    let query = Travel {
        stock,
        stroke,
        chord,
        band,
        gap,
    };
    query.mixed_cover(region, budget)
}

#[test]
fn a_transverse_bore_can_meet_a_higher_channel_without_clearing_a_web() {
    // Z <= 0.05 and |X| <= 0.3 give squared distance to the axis
    // at most 0.55² + 0.3² < 0.85². The other cut covers Z > 0.05.
    // Lowering the bore to -0.95 leaves a solid web at Z=0.
    for turn in [false, true] {
        let (stock, stroke) = crossing(turn, -0.5, 0.);
        let mut budget = Budget::new(1 << 16, 1 << 20, &|| false);
        assert_eq!(proof(&stock, &stroke, 0.01, &mut budget), Ok(true));
        assert!(budget.stats().peak_bytes > 0);
        assert_eq!(budget.stats().bytes, 0);
        assert_eq!(proof(&stock, &stroke, 0.4, &mut budget), Ok(false));
        let (web, _) = crossing(turn, -0.95, 0.);
        assert_eq!(proof(&web, &stroke, 0., &mut budget), Ok(false));
        let (uncertain, _) = crossing(turn, -0.5, 0.4);
        assert_eq!(proof(&uncertain, &stroke, 0., &mut budget), Ok(false));
        let policy = Policy {
            cutter_gap: 0.,
            body_gap: 0.,
            allow_retrace: false,
        };
        assert!(matches!(
            web.check(&stroke, policy, &mut budget),
            Ok(Clearance::Contact {
                component: Component::Cutter,
                ..
            })
        ));
    }
}

#[test]
fn scratch_exhaustion_and_cancel_cannot_authorize_mixed_clearance() {
    let (stock, stroke) = crossing(false, -0.5, 0.);
    for (work, bytes) in [(3, 1 << 20), (1000, 1)] {
        let mut budget = Budget::new(work, bytes, &|| false);
        assert_eq!(proof(&stock, &stroke, 0., &mut budget), Ok(false));
        assert_eq!(budget.stats().bytes, 0);
        assert!(budget.stats().peak_bytes <= bytes);
    }
    let mut budget = Budget::new(1000, 1 << 20, &|| true);
    assert_eq!(proof(&stock, &stroke, 0., &mut budget), Err(Stop::Canceled));
}

#[test]
fn fragmented_overlapping_rows_need_the_full_center_strip_in_both_directions() {
    for gap in [-0.0001, 0.0001] {
        let mut stock = seed::shape(StockShape::Box {
            min: [-4., -2., -1.],
            max: [4., 2., 0.],
        })
        .unwrap();
        let mut budget = Budget::new(1 << 20, 4 << 20, &|| false);
        let mut swath = Stroke {
            profile: mill(1.),
            from: Pose {
                tip: [-3., 0., -0.5],
                axis: [0., 0., 1.],
            },
            end: [3., 0., -0.5],
            cutting: true,
            error: 0.,
        };
        // The two closest rows cover Y=0 only for a negative gap.
        for i in 0..256 {
            for side in [-1., 1.] {
                let y = side * (1. + gap + i as f64 / 256.);
                swath.from.tip[1] = y;
                swath.end[1] = y;
                stock.push(swath.clone(), &mut budget).unwrap();
            }
        }
        let policy = Policy {
            cutter_gap: 0.,
            body_gap: 0.,
            allow_retrace: false,
        };
        for sign in [-1., 1.] {
            let mut query = swath.clone();
            query.cutting = false;
            query.from.tip = [sign * 0.55, 0., -0.1];
            query.end = [-sign * 0.55, 0., -0.1];
            let mut q = Budget::new(1 << 18, 1 << 20, &|| false);
            let answer = stock.check(&query, policy, &mut q).unwrap();
            if gap < 0. {
                assert_eq!(answer, Clearance::Clear);
            } else {
                assert!(
                    matches!(
                        answer,
                        Clearance::Contact {
                            component: Component::Cutter,
                            ..
                        }
                    ),
                    "{answer:?}"
                );
            }
            assert_eq!(q.stats().bytes, 0);
        }
    }
}

#[test]
fn orbiting_neck_requires_the_full_disc_inside_an_earlier_pilot() {
    let slab = |z, low, high, component| ProfileSlab {
        z,
        radius: SlabRadius::Linear { low, high },
        component,
    };
    let pilot = Profile::from_slabs(&[slab([0., 5.], 2.2, 2.2, Component::Cutter)], 0.).unwrap();
    let profile = Profile::from_slabs(
        &[
            slab([0., 0.45], 1.4, 1.4, Component::Cutter),
            slab([0.45, 6.], 0.95, 0.95, Component::Shank),
        ],
        0.,
    )
    .unwrap();
    let policy = Policy {
        body_gap: 0.04,
        cutter_gap: 0.,
        allow_retrace: false,
    };
    for axis in [[0., 0., 1.], [-1., 0., 0.]] {
        let turn = |[x, y, z]: Point| if axis[2] == 1. { [x, y, z] } else { [-z, y, x] };
        let mut stock = seed::shape(StockShape::Box {
            min: [-3.; 3],
            max: [3.; 3],
        })
        .unwrap();
        let pilot = Stroke {
            from: Pose {
                tip: turn([0., -0.1, -2.4]),
                axis,
            },
            end: turn([0., 0., -2.4]),
            profile: pilot.clone(),
            error: 0.03,
            cutting: true,
        };
        let query = |x| Stroke {
            from: Pose {
                tip: turn([x, -0.2, -1.7]),
                axis,
            },
            end: turn([x, 0.2, -1.45]),
            profile: profile.clone(),
            error: 0.04,
            cutting: true,
        };
        let check = |stock: &Prefix, stroke: &Stroke, p: Policy| {
            let mut budget = Budget::new(4096, 1 << 18, &|| false);
            stock.check(stroke, p, &mut budget)
        };
        let contact = |r| {
            matches!(
                r,
                Ok(Clearance::Contact {
                    component: Component::Shank,
                    ..
                })
            )
        };
        // The same command in a full blank is a body hit. Its cutter
        // must not supply its own pilot or borrow a future cut.
        assert!(contact(check(&stock, &query(1.), policy)));
        stock
            .push(pilot, &mut Budget::new(1000, 1 << 16, &|| false))
            .unwrap();
        // The pilot reaches only to 2.6. The cap must not hide a
        // solid web between its floor and the pilot's flute end.
        let cap = |height| Stroke {
            profile: mill(4.5),
            from: Pose {
                tip: turn([0., 0., height]),
                axis,
            },
            end: turn([0., 0., height]),
            error: 0.,
            cutting: true,
        };
        let mut gap = stock.clone();
        gap.push(cap(2.75), &mut Budget::new(1000, 1 << 16, &|| false))
            .unwrap();
        assert_eq!(
            gap.classify(
                Bounds::point(turn([1., 0., 2.7])),
                &mut Budget::new(1000, 1 << 16, &|| false)
            )
            .unwrap(),
            Class::Solid
        );
        assert_ne!(check(&gap, &query(1.), policy), Ok(Clearance::Clear));
        stock
            .push(cap(2.4), &mut Budget::new(1000, 1 << 16, &|| false))
            .unwrap();
        // sqrt(1²+0.2²) + 0.95 + 0.04 gap + 0.04 error < 2.2 - 0.03.
        let good = query(1.);
        assert_eq!(check(&stock, &good, policy), Ok(Clearance::Clear));
        assert!(contact(check(&stock, &query(1.5), policy)));
        let strict = Policy {
            body_gap: 0.3,
            ..policy
        };
        assert_ne!(check(&stock, &good, strict), Ok(Clearance::Clear));
        let uncertain = Stroke {
            error: 0.3,
            ..good.clone()
        };
        assert_ne!(check(&stock, &uncertain, policy), Ok(Clearance::Clear));
        let mut deep = good;
        deep.from.tip = turn([1., -0.2, -3.]);
        deep.end = turn([1., 0.2, -2.9]);
        assert_ne!(check(&stock, &deep, policy), Ok(Clearance::Clear));
    }
}

#[test]
fn curved_shoulder_can_be_too_close_even_when_the_nominal_chord_is_clear() {
    // The first unresolved bracket leg, in part coordinates. The cutter
    // itself runs below the shoulder and receives no removal credit here.
    let shank = Profile::from_slabs(
        &[
            ProfileSlab {
                z: [0., 3.],
                radius: SlabRadius::Sphere {
                    radius: 3.,
                    center_z: 3.,
                },
                component: Component::Cutter,
            },
            ProfileSlab {
                z: [3., 18.],
                radius: SlabRadius::Linear { low: 3., high: 3. },
                component: Component::Cutter,
            },
            ProfileSlab {
                z: [18., 25.],
                radius: SlabRadius::Linear { low: 3., high: 3. },
                component: Component::Shank,
            },
        ],
        0.,
    )
    .unwrap();
    let cut = Stroke {
        from: Pose {
            tip: [57.94499327075281, -38.035684252477125, 8.003408625182738],
            axis: [0., 0., 1.],
        },
        end: [57.60357767658617, -38.006471628489464, 8.000852851751972],
        profile: shank,
        error: 0.0025,
        cutting: true,
    };
    let query = |top, stroke: &Stroke| {
        let stock = seed::shape(StockShape::Box {
            min: [-62., -42., -1.],
            max: [62., 42., top],
        })
        .unwrap();
        stock
            .check(
                stroke,
                Policy {
                    cutter_gap: 0.,
                    body_gap: 0.,
                    allow_retrace: false,
                },
                &mut Budget::new(65536, 1 << 18, &|| false),
            )
            .unwrap()
    };
    let clearance = cut.end[2] + 18. - 26.;
    assert!(clearance > 0. && clearance < cut.error);
    assert_eq!(
        query(26., &cut),
        Clearance::Unknown {
            component: Component::Shank,
            reason: Reason::Precision
        }
    );
    assert_eq!(query(25.99, &cut), Clearance::Clear);
    let nominal = Stroke { error: 0., ..cut };
    assert_eq!(query(26., &nominal), Clearance::Clear);
}

#[test]
fn axial_cut_requires_one_intact_cylinder_across_the_whole_shank() {
    let layer = |z, low, high, component| ProfileSlab {
        z,
        radius: SlabRadius::Linear { low, high },
        component,
    };
    let pointed = |top| {
        Profile::from_slabs(
            &[
                layer([0., 0.5], 0., 2.2, Component::Cutter),
                layer([0.5, top], 2.2, 2.2, Component::Cutter),
            ],
            0.,
        )
        .unwrap()
    };
    let bore = Stroke {
        profile: pointed(1.5),
        from: Pose {
            tip: [0., 0., 2.],
            axis: [0., 0., 1.],
        },
        end: [0., 0., -2.5],
        cutting: true,
        error: 0.01,
    };
    let neck = Stroke {
        profile: Profile::from_slabs(
            &[
                layer([0., 0.5], 1., 1., Component::Cutter),
                layer([0.5, 6.], 0.8, 0.8, Component::Shank),
            ],
            0.,
        )
        .unwrap(),
        from: Pose {
            tip: [1., -0.1, -1.75],
            axis: [0., 0., 1.],
        },
        end: [1., 0.1, -1.5],
        cutting: true,
        error: 0.02,
    };
    let stock = |prior: &Stroke| {
        let mut prefix = seed::shape(StockShape::Box {
            min: [-3.; 3],
            max: [3.; 3],
        })
        .unwrap();
        prefix
            .push(prior.clone(), &mut Budget::new(128, 1 << 16, &|| false))
            .unwrap();
        prefix
    };
    let policy = Policy {
        body_gap: 0.1,
        cutter_gap: 0.,
        allow_retrace: false,
    };
    let audit =
        |p: &Prefix, n: &Stroke, w| p.check(n, policy, &mut Budget::new(w, 1 << 16, &|| false));
    let p = stock(&bore);
    assert_eq!(audit(&p, &neck, 64), Ok(Clearance::Clear));
    assert_eq!(audit(&p, &neck, 1), Err(Stop::Unknown(Reason::Work)));
    assert_eq!(audit(&p, &neck, 64), Ok(Clearance::Clear));

    // The lower and upper discs both fit, but between them the prior
    // cutter had only a 0.4 mm radius. Material still hits the neck.
    let mut waist = bore.clone();
    waist.from.tip = waist.end;
    waist.profile = Profile::from_slabs(
        &[
            layer([0., 2.], 2.2, 2.2, Component::Cutter),
            layer([2., 4.], 0.4, 0.4, Component::Cutter),
            layer([4., 6.], 2.2, 2.2, Component::Cutter),
        ],
        0.,
    )
    .unwrap();
    let shaped = stock(&waist);
    for z in [-1.3, 0., 2.9] {
        let class = shaped
            .classify(
                Bounds::point([1., 0., z]),
                &mut Budget::new(128, 1 << 16, &|| false),
            )
            .unwrap();
        assert_eq!(class, if z == 0. { Class::Solid } else { Class::Air });
    }
    assert!(matches!(
        audit(&shaped, &neck, 8192),
        Ok(Clearance::Contact {
            component: Component::Shank,
            ..
        })
    ));

    // A single exact axis, an intact eroded layer and the full error
    // envelope matter even for a nominally concentric plunge.
    let simple = |a: &Stroke, b: &Stroke| {
        let band = b.profile.bands[1];
        let body = b.chord().unwrap();
        let region = body
            .bounds(band, policy.body_gap)
            .intersection(p.bounds())
            .unwrap();
        a.chord()
            .unwrap()
            .encloses_bore(a.profile.bands[1], body, band, policy.body_gap, region, 2)
    };
    assert!(simple(&bore, &neck));
    let mut tilted = bore.clone();
    tilted.from.axis = [f64::EPSILON, 0., 1.];
    assert!(!simple(&tilted, &neck));
    let moving = |s: &Stroke| Stroke {
        profile: s.profile.clone().with_angle(0.01).unwrap(),
        ..s.clone()
    };
    assert!(!simple(&moving(&bore), &neck));
    assert!(!simple(&bore, &moving(&neck)));
    let mut thin = Stroke {
        profile: pointed(0.51),
        ..bore.clone()
    };
    thin.from.tip[2] = 4.;
    assert!(!simple(&thin, &neck));
    let mut miss = neck.clone();
    miss.end[0] = 1.8;
    assert!(!simple(&bore, &miss));
    assert!(matches!(
        audit(&p, &miss, 65536),
        Ok(Clearance::Contact {
            component: Component::Shank,
            ..
        })
    ));
}
