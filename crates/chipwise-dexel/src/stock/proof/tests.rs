use super::*;
use crate::stock::{
    StockShape,
    planning::{ProfileSlab, SlabRadius},
    seed,
};
use std::cell::Cell;

mod broad_phase;

fn work() -> Budget<'static> {
    Budget::new(32 << 20, 32 << 20, &|| false)
}

fn blank(min: Point, max: Point) -> Prefix {
    seed::shape(StockShape::Box { min, max }).unwrap()
}

fn cylinder(radius: f64, low: f64, high: f64, component: Component) -> ProfileSlab {
    ProfileSlab {
        z: [low, high],
        radius: SlabRadius::Linear {
            low: radius,
            high: radius,
        },
        component,
    }
}

fn cutter(radius: f64) -> Profile {
    Profile::from_slabs(&[cylinder(radius, 0., 3., Component::Cutter)], 0.).unwrap()
}

fn line(profile: &Profile, tip: Point, end: Point, cutting: bool) -> Stroke {
    Stroke {
        profile: profile.clone(),
        from: Pose {
            tip,
            axis: [0., 0., 1.],
        },
        end,
        cutting,
        error: 0.,
    }
}

fn travel(stock: &Prefix, stroke: &Stroke, gap: f64) -> Clearance {
    stock
        .check(
            stroke,
            Policy {
                cutter_gap: gap,
                body_gap: gap,
                allow_retrace: true,
            },
            &mut work(),
        )
        .unwrap()
}

fn pillar(inset: f64, z: f64) -> Prefix {
    let profile = cutter(2.);
    let mut stock = blank([0.; 3], [4., 4., 1.]);
    let [a, b] = [inset, 4. - inset];
    let points = [[a, a, z], [a, b, z], [b, b, z], [b, a, z], [a, a, z]];
    for pair in points.windows(2) {
        stock
            .push(line(&profile, pair[0], pair[1], true), &mut work())
            .unwrap();
    }
    stock
}

#[test]
fn attached_and_free_pillar_or_true_cover_in_both_directions() {
    for z in [-0.125, 0.125] {
        let blocked = pillar(-0.1, z);
        let clear = pillar(0.1, z);
        for (r, a, b) in [
            (0.45, [0.8, 2., 0.625], [3.2, 2., 0.625]),
            (0.3, [2., 0.8, 0.625], [2., 3.2, 0.625]),
        ] {
            let s = line(&cutter(r), a, b, false);
            let Clearance::Contact {
                component: Component::Cutter,
                point,
            } = travel(&blocked, &s, 0.4431)
            else {
                panic!("missing strict pillar contact")
            };
            let u = s.witness_parameter(Component::Cutter, point).unwrap();
            assert!((u - 0.5).abs() < 1e-12);
            assert!(
                point[0] > 1.9
                    && point[0] < 2.1
                    && point[1] > 1.9
                    && point[1] < 2.1
                    && point[2] > 0.625
                    && point[2] < 1.
            );
            assert_eq!(travel(&clear, &s, 0.4431), Clearance::Clear);
            assert_eq!(
                travel(
                    &blocked,
                    &line(&cutter(r), [a[0], a[1], 3.625], [b[0], b[1], 3.625], false),
                    0.4431
                ),
                Clearance::Clear
            );
        }
    }
}

#[test]
fn axial_withdrawal_only_when_its_volume_and_assembly_are_covered() {
    let profile = cutter(0.5);
    let mut stock = blank([-1.; 3], [1.; 3]);
    let top = [0., 0., 1.2];
    let start = [0., 0., 0.];
    let end = [0., 0., -0.5];
    stock
        .push(line(&profile, top, start, true), &mut work())
        .unwrap();
    stock
        .push(line(&profile, start, end, true), &mut work())
        .unwrap();
    for to in [top, [0., 0., 4.], start] {
        assert_eq!(
            travel(&stock, &line(&profile, end, to, false), 0.02),
            Clearance::Retrace
        );
    }
    let strict = Policy {
        cutter_gap: 0.02,
        body_gap: 0.02,
        allow_retrace: false,
    };
    assert!(matches!(
        stock.check(&line(&profile, end, top, false), strict, &mut work()),
        Ok(Clearance::Unknown { .. })
    ));
    for wrong in [
        line(&profile, end, [1e-10, 0., 2.], false),
        line(&profile, end, [0., 0., -0.51], false),
        line(&cutter(0.51), end, top, false),
        Stroke {
            error: 1e-9,
            ..line(&profile, end, top, false)
        },
    ] {
        assert!(!matches!(
            travel(&stock, &wrong, 0.),
            Clearance::Clear | Clearance::Retrace
        ));
    }
    let body = Profile::from_slabs(
        &[
            cylinder(0.5, 0., 0.2, Component::Cutter),
            cylinder(1., 0.2, 2., Component::Holder),
        ],
        0.,
    )
    .unwrap();
    let mut stock = blank([-1.; 3], [1.; 3]);
    stock
        .push(line(&body, top, end, true), &mut work())
        .unwrap();
    // The earlier holder contact already spoils a solid witness. There
    // is still no positive clearance for that holder on the return.
    assert!(matches!(
        travel(&stock, &line(&body, end, top, false), 0.),
        Clearance::Unknown {
            component: Component::Holder,
            ..
        }
    ));
}

#[test]
fn lateral_cut_permits_axial_lift_and_exact_reverse_but_not_side_step() {
    let mut stock = blank([-2.; 3], [2.; 3]);
    let f = cutter(0.2);
    let a = [-1., 0., 0.];
    let b = [1., 0., 0.];
    stock.push(line(&f, a, b, true), &mut work()).unwrap();
    assert_eq!(
        travel(&stock, &line(&f, b, [1., 0., 3.], false), 0.1),
        Clearance::Retrace
    );
    assert_eq!(
        travel(&stock, &line(&f, b, [0., 0., 0.], false), 0.1),
        Clearance::Retrace
    );
    assert!(!matches!(
        travel(&stock, &line(&f, b, [0., 0.001, 0.], false), 0.),
        Clearance::Clear | Clearance::Retrace
    ));
    let mut high = blank([-4.; 3], [4.; 3]);
    high.push(line(&f, a, b, true), &mut work()).unwrap();
    assert!(!matches!(
        travel(&high, &line(&f, b, [1., 0., 5.], false), 0.),
        Clearance::Clear | Clearance::Retrace
    ));
}

#[test]
fn active_cutter_does_not_authorize_a_shank_contact_or_a_false_witness() {
    let stock = blank([-1.; 3], [1.; 3]);
    let profile = Profile::from_slabs(
        &[
            cylinder(0.4, 0., 0.5, Component::Cutter),
            cylinder(0.3, 0.5, 3., Component::Shank),
        ],
        0.,
    )
    .unwrap();
    let plunge = line(&profile, [0., 0., 2.], [0.; 3], true);
    assert!(matches!(
        travel(&stock, &plunge, 0.),
        Clearance::Unknown {
            component: Component::Shank,
            ..
        }
    ));
    let side = line(&profile, [-2., 0., 0.], [2., 0., 0.], true);
    assert!(matches!(
        travel(&stock, &side, 0.),
        Clearance::Contact {
            component: Component::Shank,
            ..
        }
    ));
}

#[test]
fn state_includes_roles_and_is_never_partially_published() {
    let mut prefix = blank([-1.; 3], [1.; 3]);
    let mut cut = prefix.clone();
    let s = line(&cutter(0.4), [-1., 0., 0.], [1., 0., 0.], true);
    let p = Bounds::point([0., 0., 0.2]);
    cut.push(s.clone(), &mut work()).unwrap();
    assert_eq!(cut.classify(p, &mut work()), Ok(Class::Air));
    assert_eq!(prefix.classify(p, &mut work()), Ok(Class::Solid));
    prefix
        .push(
            Stroke {
                cutting: false,
                ..s.clone()
            },
            &mut work(),
        )
        .unwrap();
    assert_ne!(cut.fingerprint(), prefix.fingerprint());
    assert!(matches!(
        prefix.classify(p, &mut work()),
        Ok(Class::Unknown(_))
    ));
    for (units, bytes, why) in [
        (0, 10, Reason::Work),
        (10, 0, Reason::Memory),
        (10, 1, Reason::Memory),
    ] {
        let mut fork = cut.clone();
        assert_eq!(
            fork.push(s.clone(), &mut Budget::new(units, bytes, &|| false)),
            Err(Stop::Unknown(why))
        );
        assert!(!fork.is_complete());
        assert!(fork.fingerprint().is_none());
        assert!(fork.classify(p, &mut work()).is_err());
    }
    for cancel_after in [0, 1, 2, 3, 4] {
        let n = Cell::new(0);
        let mut fork = cut.clone();
        let cancel = || {
            n.set(n.get() + 1);
            n.get() > cancel_after
        };
        let result = fork.push(s.clone(), &mut Budget::new(1 << 16, 1 << 16, &cancel));
        assert_eq!(result, Err(Stop::Canceled));
        assert!(!fork.is_complete());
        assert_eq!(cut.classify(p, &mut work()), Ok(Class::Air));
    }
}

#[test]
fn ball_enclosure_tightens_at_the_tip_without_shrinking_the_holder() {
    let f = Profile::from_slabs(
        &[
            ProfileSlab {
                z: [0., 2.],
                radius: SlabRadius::Sphere {
                    radius: 2.,
                    center_z: 2.,
                },
                component: Component::Cutter,
            },
            cylinder(2., 2., 7., Component::Cutter),
            cylinder(4., 7., 60., Component::Holder),
        ],
        0.,
    )
    .unwrap();
    assert_eq!(f.ball(), Some((2., 2.)));
    let theta = 0.05f64;
    let end = [chipwise_trig::sin(theta), 0., chipwise_trig::cos(theta)];
    let round = theta * theta * 2. / 8. + 1e-12;
    let moving = f
        .with_angle(theta)
        .unwrap()
        .with_ball_chord(end, round)
        .unwrap();
    let mut stock = blank([-10.; 3], [10.; 3]);
    stock
        .push(
            line(&moving, [-4., 0., 0.], [4., 0., 0.], true),
            &mut work(),
        )
        .unwrap();
    let check = |z| {
        stock
            .classify(Bounds::point([0., 0., z]), &mut work())
            .unwrap()
    };
    assert_eq!(check(0.01), Class::Air);
    assert_eq!(check(-0.01), Class::Solid);
    assert!(matches!(check(-0.001), Class::Unknown(_)));
    assert_eq!(
        stock.classify(
            Bounds {
                min: [-3., -0.1, 0.02],
                max: [3., 0.1, 2.3]
            },
            &mut work()
        ),
        Ok(Class::Air)
    );
    assert_ne!(
        stock.classify(Bounds::point([0., 4.2, 9.]), &mut work()),
        Ok(Class::Solid)
    );
}

#[test]
fn uncertainty_never_extends_inner_removal_across_caps_or_seams() {
    let f = cutter(0.5);
    let mut stock = blank([-2.; 3], [2.; 3]);
    stock
        .push(
            Stroke {
                error: 0.1,
                ..line(&f, [0.; 3], [1., 0., 0.], true)
            },
            &mut work(),
        )
        .unwrap();
    let at = |y, z| {
        stock
            .classify(Bounds::point([0.5, y, z]), &mut work())
            .unwrap()
    };
    assert_eq!(at(0.39, 0.11), Class::Air);
    assert_eq!(at(0.61, 0.11), Class::Solid);
    for (y, z) in [(0.4, 0.5), (0.6, 0.5), (0.3, 0.1), (0.3, -0.1)] {
        assert!(matches!(at(y, z), Class::Unknown(_)));
    }
    let domain = Domain {
        origin: [0.5, 0., 0.5],
        axes: [[0., 1., 0.], [0., 0., 1.], [1., 0., 0.]],
        local: Bounds {
            min: [-0.2; 3],
            max: [0.2; 3],
        },
    };
    assert_eq!(stock.classify_oriented(domain, &mut work()), Ok(Class::Air));
    let bad = Domain {
        axes: [[1., 0., 0.]; 3],
        ..domain
    };
    assert_eq!(
        stock.classify_oriented(bad, &mut work()),
        Err(Stop::Invalid)
    );
}

#[test]
fn exact_nominal_repeat_within_tolerance_is_not_a_retrace() {
    let mut stock = blank([-2.; 3], [2.; 3]);
    let f = cutter(0.5);
    let s = line(&f, [0., 0., 3.], [0.; 3], true);
    stock
        .push(
            Stroke {
                error: 0.01,
                ..s.clone()
            },
            &mut work(),
        )
        .unwrap();
    assert!(stock.previous_cut(&s, 0.011, &mut work()).unwrap());
    assert!(!stock.previous_cut(&s, 0.009, &mut work()).unwrap());
    let deeper = Stroke {
        end: [0., 0., -1e-12],
        ..s.clone()
    };
    assert!(!stock.previous_cut(&deeper, 0.1, &mut work()).unwrap());
    assert!(!matches!(
        travel(&stock, &line(&f, s.end, s.from.tip, false), 0.),
        Clearance::Retrace
    ));
}

#[test]
fn shear_covers_a_diagonal_overlap_but_never_the_same_size_gap() {
    let f = cutter(0.5);
    for d in [0.4999, 0.5, 0.5001] {
        let mut stock = blank([-2.; 3], [2.; 3]);
        for offset in [-d, d] {
            let p = |t: f64| [0.8 * t - 0.6 * offset, 0.6 * t + 0.8 * offset, 0.];
            stock
                .push(line(&f, p(-2.), p(2.), true), &mut work())
                .unwrap();
        }
        let q = Bounds {
            min: [-0.5, -0.5, 0.1],
            max: [0.5, 0.5, 0.2],
        };
        assert_eq!(stock.classify(q, &mut work()) == Ok(Class::Air), d < 0.5);
    }
}

#[test]
fn tilted_sweeps_match_an_independent_section_oracle() {
    // In local coordinates this cut sweeps the stadium around [-1,1]
    // in X, extruded over 0 < Z < 3. Include a large world offset.
    for shift in [0., 1e6] {
        for i in 0..17 {
            let t = i as f64 * 0.371;
            let (s, c) = chipwise_trig::sin_cos(t);
            let world =
                |x: f64, y: f64, z: f64| [shift + c * x + s * z, shift + y, shift - s * x + c * z];
            let mut stock = blank([shift - 8.; 3], [shift + 8.; 3]);
            let cut = Stroke {
                from: Pose {
                    tip: world(-1., 0., 0.),
                    axis: [s, 0., c],
                },
                end: world(1., 0., 0.),
                profile: cutter(0.5),
                error: 0.,
                cutting: true,
            };
            stock.push(cut, &mut work()).unwrap();
            for x in [-1.49f64, -1.3, -0.01, 0.31, 1.17, 1.51] {
                for y in [-0.51f64, -0.17, 0.19, 0.49] {
                    for z in [-0.001f64, 0.001, 2.999, 3.001] {
                        let d = chipwise_trig::hypot((x.abs() - 1.).max(0.), y);
                        let expected = if d < 0.5 && (0.0..3.).contains(&z) {
                            Class::Air
                        } else {
                            Class::Solid
                        };
                        let p = Bounds::point(world(x, y, z));
                        assert_eq!(
                            stock.classify(p, &mut work()),
                            Ok(expected),
                            "{x} {y} {z} turn {i} offset {shift}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_drill_is_not_its_outer_cylinder() {
    let cone = Profile::from_slabs(
        &[
            ProfileSlab {
                z: [0., 1.],
                radius: SlabRadius::Linear { low: 0., high: 1. },
                component: Component::Cutter,
            },
            cylinder(1., 1., 3., Component::Cutter),
        ],
        0.,
    )
    .unwrap();
    let mut stock = blank([-3.; 3], [3.; 3]);
    stock
        .push(line(&cone, [0.; 3], [0.; 3], true), &mut work())
        .unwrap();
    for (r, expected) in [
        (0.49, Class::Air),
        (0.50, Class::Unknown(Reason::Boundary)),
        (0.51, Class::Solid),
    ] {
        assert_eq!(
            stock.classify(Bounds::point([r, 0., 0.5]), &mut work()),
            Ok(expected)
        );
    }
    let seam = Bounds {
        min: [-0.1, -0.1, 0.95],
        max: [0.1, 0.1, 1.05],
    };
    assert_eq!(stock.classify(seam, &mut work()), Ok(Class::Air));
}

#[test]
fn certify_the_actual_oriented_strip_not_the_stock_in_its_box() {
    let mut stock = blank([-5.; 3], [5.; 3]);
    stock
        .push(
            line(&cutter(0.3), [-3., -4., 0.], [3., 4., 0.], true),
            &mut work(),
        )
        .unwrap();
    let strip = Domain {
        origin: [0., 0., 1.],
        axes: [[0.6, 0.8, 0.], [-0.8, 0.6, 0.], [0., 0., 1.]],
        local: Bounds {
            min: [-4., -0.29, 0.],
            max: [4., 0.29, 0.],
        },
    };
    assert!(matches!(
        stock.classify(strip.enclosure().unwrap(), &mut work()),
        Ok(Class::Unknown(_))
    ));
    assert_eq!(stock.classify_oriented(strip, &mut work()), Ok(Class::Air));
    let mut wider = strip;
    wider.local.max[1] = 0.301;
    assert_ne!(stock.classify_oriented(wider, &mut work()), Ok(Class::Air));
}

#[test]
fn changed_gauge_breaks_the_withdrawal_certificate() {
    let f = cutter(0.45);
    let mut stock = blank([-1.; 3], [1.; 3]);
    let high = [0., 0., 2.];
    let low = [0., 0., 0.];
    stock
        .push(
            line(&f.clone().with_gauge(40.).unwrap(), high, low, true),
            &mut work(),
        )
        .unwrap();
    let check = |mm| {
        travel(
            &stock,
            &line(&f.clone().with_gauge(mm).unwrap(), low, high, false),
            0.,
        )
    };
    assert_eq!(check(40.), Clearance::Retrace);
    assert!(!matches!(
        check(40.01),
        Clearance::Clear | Clearance::Retrace
    ));
}

#[test]
fn axial_return_uses_the_lower_pose_and_matches_the_current_owner() {
    let base = cutter(0.5);
    let f = base.clone().with_domain([1; 32]);
    let mut stock = blank([-2.; 3], [2.; 3]);
    stock
        .push(line(&f, [-1., 0., 0.], [1., 0., 0.], true), &mut work())
        .unwrap();
    let entry = [0., 0., 5.];
    assert_eq!(
        travel(&stock, &line(&f, entry, [0.; 3], false), 0.),
        Clearance::Retrace
    );
    for wrong in [
        line(&base, entry, [0.; 3], false),
        line(&base.with_domain([2; 32]), entry, [0.; 3], false),
        line(&f, entry, [0., 0., -1e-8], false),
        line(&f, entry, [0., 1e-8, 0.], false),
    ] {
        assert!(!matches!(
            travel(&stock, &wrong, 0.),
            Clearance::Clear | Clearance::Retrace
        ));
    }
}

fn landing(stock: &Prefix, s: &Stroke, gap: f64) -> bool {
    stock
        .landing(
            s,
            Policy {
                cutter_gap: gap,
                body_gap: 0.05,
                allow_retrace: false,
            },
            &mut work(),
        )
        .unwrap()
}

#[test]
fn no_new_interior_requires_a_real_closed_floor_cover() {
    let tool = cutter(1.).with_domain([7; 32]);
    let stock = |offset: f64, height: f64, profile: &Profile| {
        let mut prefix = blank([-3.; 3], [3., 3., height]);
        for y in [-offset, offset] {
            let s = line(profile, [-2., y, 0.], [2., y, 0.], true);
            prefix.push(s, &mut work()).unwrap();
        }
        prefix
    };
    let entry = [0., 0., 5.];
    let descent = line(&tool, entry, [0.; 3], false);
    let full = stock(0.75, 2., &tool);
    assert!(landing(&full, &descent, 0.));
    assert!(!matches!(
        travel(&full, &descent, 0.),
        Clearance::Clear | Clearance::Retrace
    ));
    assert!(!landing(&full, &descent, 1e-10));
    for bad in [
        stock(1. + 1e-8, 2., &tool), // hidden strip through the footprint
        stock(1., 2., &tool),        // exact shared tangent
        stock(0.75, 3.2, &tool),     // uncovered roof below entry
        stock(0.75, 2., &cutter(1.).with_domain([5; 32])),
        stock(0.75, 2., &cutter(1.1).with_domain([7; 32])),
        stock(
            0.75,
            2.,
            &Profile::from_slabs(&[cylinder(1., 0., 3.1, Component::Cutter)], 0.)
                .unwrap()
                .with_domain([7; 32]),
        ),
    ] {
        assert!(!landing(&bad, &descent, 0.));
    }
    for bad in [
        line(&tool, entry, [0., 0., 1e-8], false),
        line(&tool, entry, [0., 0., -1e-8], false),
        line(&tool, [0.; 3], entry, false),
        line(&tool, [1e-8, 0., 5.], [0.; 3], false),
        Stroke {
            error: 1e-10,
            ..descent.clone()
        },
        Stroke {
            from: Pose {
                axis: [0., 1e-7, 1.],
                tip: entry,
            },
            ..descent.clone()
        },
    ] {
        assert!(!landing(&full, &bad, 0.));
    }
}

#[test]
fn reversed_floor_and_unswept_body_or_entrance() {
    let test = |z, body: bool| {
        let mut slabs = vec![cylinder(1., 0., 3., Component::Cutter)];
        if body {
            slabs.push(cylinder(2., 3., 5., Component::Holder));
        }
        let f = Profile::from_slabs(&slabs, 0.).unwrap();
        let mut stock = blank([-2.; 3], [2.; 3]);
        let stroke = |tip, end, cutting| Stroke {
            from: Pose {
                tip,
                axis: [-1., 0., 0.],
            },
            end,
            cutting,
            error: 0.,
            profile: f.clone(),
        };
        for y in [-0.65, 0.65] {
            stock
                .push(stroke([z, y, -2.], [z, y, 2.], true), &mut work())
                .unwrap();
        }
        landing(&stock, &stroke([-4., 0., 0.], [z, 0., 0.], false), 0.)
    };
    assert!(test(0., false));
    assert!(test(0., true));
    assert!(test(0.98, false));
    assert!(!test(0.98, true));
    assert!(!test(1.1, true));
}

#[test]
fn oblique_entry_proves_the_exact_plane_and_rejects_an_ulp_of_drift() {
    let axis = [0.6, 0.8, 0.];
    let f = cutter(1.5);
    let stroke = |tip, end, cutting| Stroke {
        from: Pose { tip, axis },
        end,
        cutting,
        error: 0.,
        profile: f.clone(),
    };
    let s = stroke([2.4, 3.2, 0.], [0.; 3], false);
    for (x, expected) in [
        (0.8, true),
        (0.8_f64.next_up(), false),
        (0.8_f64.next_down(), false),
    ] {
        let mut prefix = blank([-1.8; 3], [1.8; 3]);
        for t in [-1., 1.] {
            prefix
                .push(
                    stroke([t * x, -t * 0.6, -3.], [t * x, -t * 0.6, 3.], true),
                    &mut work(),
                )
                .unwrap();
        }
        assert_eq!(landing(&prefix, &s, 0.), expected);
    }
}

#[test]
fn a_radial_return_can_overhang_both_neighboring_sides() {
    use crate::tool::RevolvedTool;
    use serde_json::json;
    let face = |a: [f64; 2], b: [f64; 2], role: &str| {
        json!({
            "kind":"line", "start":{"r":a[0],"z":a[1]},"end":{"r":b[0],"z":b[1]},"role":role
        })
    };
    let profile = json!({"segments":[
        face([0.,0.],[1.,0.],"cutting"),
        face([1.,0.],[1.,1.],"cutting"),
        face([1.,1.],[2.,1.],"non_cutting"),
        face([2.,1.],[0.8,1.],"non_cutting"),
        face([0.8,1.],[0.8,2.],"non_cutting")
    ]});
    let tool = |component: &str| {
        serde_json::from_value::<RevolvedTool>(json!({
            "profile":profile,"components":["cutter",component,"shank","shank","shank"]
        }))
        .unwrap()
    };
    let f = Profile::from_revolved(&tool("cutter")).unwrap();
    let mut stock = blank([-3.; 3], [3.; 3]);
    let stroke = line(&f, [0.; 3], [0.; 3], true);
    stock.push(stroke, &mut work()).unwrap();
    let class = |z| {
        stock
            .classify(Bounds::point([1.8, 0., z]), &mut work())
            .unwrap()
    };
    assert_eq!(class(1.), Class::Unknown(Reason::Contact));
    assert_eq!(class(0.99), Class::Solid);
    assert_eq!(class(1.01), Class::Solid);
    assert!(matches!(
        Profile::from_revolved(&tool("holder")),
        Err(Stop::Invalid)
    ));
}

#[test]
fn horizontal_feed_requires_both_caps_and_whole_strip() {
    // Two level bands enclose the strip between them. At each end
    // tangency is legal only where the exact end pose was also swept.
    let tool = cutter(1.);
    let a = [-2., 0., 0.];
    let b = [2., 0., 0.];
    let from = |offset: f64, join: bool| {
        let mut stock = blank([-4.; 3], [4., 4., 2.]);
        for y in [-offset, offset] {
            stock
                .push(line(&tool, [-2., y, 0.], [2., y, 0.], true), &mut work())
                .unwrap();
        }
        if join {
            for p in [a, b] {
                stock
                    .push(line(&tool, p, [p[0], offset, 0.], true), &mut work())
                    .unwrap();
            }
        }
        stock
    };
    let level = |stock: &Prefix, s: &Stroke, gap: f64| {
        stock
            .level_feed(
                s,
                Policy {
                    cutter_gap: gap,
                    body_gap: 0.,
                    allow_retrace: false,
                },
                &mut work(),
            )
            .unwrap()
    };
    let whole = from(0.5, true);
    let incomplete = from(0.5, false);
    let web = from(1.0001, true);
    for (start, end) in [(a, b), (b, a)] {
        let s = line(&tool, start, end, false);
        assert!(level(&whole, &s, 0.));
        assert!(!level(&whole, &s, 0.001));
        assert!(!level(&incomplete, &s, 0.));
        assert!(!level(&web, &s, 0.));
        assert!(!level(
            &whole,
            &line(&tool, start, [end[0], 0., -1e-8], false),
            0.
        ));
    }
}

#[test]
fn an_axial_landing_proves_the_entrance_from_the_union_not_from_height_samples() {
    let f = cutter(1.);
    let t = |z, roof| {
        let mut stock = blank([-4.; 3], [4., 4., roof]);
        for y in [-0.65, 0.65] {
            stock
                .push(line(&f, [-3., y, 0.], [3., y, 0.], true), &mut work())
                .unwrap();
        }
        landing(&stock, &line(&f, [0., 0., z], [0.; 3], false), 0.)
    };
    assert!(t(1e-10, 2.99));
    assert!(t(1.5, 2.99));
    assert!(t(5., 2.99));
    assert!(!t(0., 2.99));
    assert!(!t(-1e-10, 2.99));
    assert!(!t(5., 3.));
    assert!(!t(5., 3.00001));
}

#[test]
fn landing_intersects_the_closed_footprint_of_the_actual_seed() {
    let f = cutter(3.);
    let a = [13.4810563214913, -11.96928353808349, 4.2];
    let b = [14.125355508888232, -12.301756952563816, 4.2];
    let s = line(&f, [b[0], b[1], 4.7], b, false);
    // Only the upper left corner of the landing disk reaches the blank.
    // Every projected point in the intersection has squared distance
    // from a bounded by 9 + 2(P-b)·(b-a) + |b-a|² < 5.93.
    let d = sub(b, a);
    assert!(9. + 2. * ((12. - b[0]) * d[0] + (-11. - b[1]) * d[1]) + dot(d, d) < 5.93);
    for (x, y, allowed) in [(12., -11., true), (17., -15., false)] {
        let mut stock = blank([-12., y, -1.], [x, 11., 7.]);
        stock.push(line(&f, a, a, true), &mut work()).unwrap();
        assert_eq!(landing(&stock, &s, 0.), allowed);
    }
}

#[test]
fn projected_tangent_and_oblique_stock_are_not_dropped() {
    // Signed coordinate frame: one side cut at y=0 can cover stock up
    // to y<1. At equality the common edge has no strict radial witness.
    let f = cutter(1.);
    let s = line(&f, [0., 0.5, 4.], [0., 0.5, 0.], false);
    for (limit, allowed) in [(0.999, true), (1., false), (1.001, false)] {
        let mut stock = blank([-2.; 3], [2., limit, 2.]);
        stock
            .push(line(&f, [-2., 0., 0.], [2., 0., 0.], true), &mut work())
            .unwrap();
        assert_eq!(landing(&stock, &s, 0.), allowed);
    }
    // Oblique fixture: the remaining billet projects into the narrow
    // center strip of the earlier pass. Increasing only its radius brings
    // an unswept part back into the footprint.
    let axis = [0.6, 0.8, 0.];
    let stroke = |tip, end, cutting| Stroke {
        from: Pose { tip, axis },
        end,
        cutting,
        error: 0.,
        profile: f.clone(),
    };
    let descent = stroke([2.4, 3.2, 0.], [0.; 3], false);
    for (radius, allowed) in [(0.35, true), (2., false)] {
        let mut stock = seed::shape(StockShape::Cylinder {
            start: [-0.6, -0.8, 0.],
            end: [0.6, 0.8, 0.],
            radius,
        })
        .unwrap();
        stock
            .push(stroke([0.4, -0.3, -2.], [0.4, -0.3, 2.], true), &mut work())
            .unwrap();
        assert_eq!(landing(&stock, &descent, 0.), allowed);
    }
}

#[test]
fn strict_columns_preserve_both_caps_gap_and_uncertainty() {
    let f = cutter(1.);
    let target = cutter(0.75);
    let s = line(&target, [0., 0., 4.], [0., 0., 0.5], false);
    let test = |floor, roof, error, margin| {
        let mut prefix = blank([-3.; 3], [3., 3., roof]);
        for y in [-0.4, 0.4] {
            prefix
                .push(
                    Stroke {
                        error,
                        ..line(&f, [-2., y, floor], [2., y, floor], true)
                    },
                    &mut work(),
                )
                .unwrap();
        }
        let policy = Policy {
            cutter_gap: margin,
            body_gap: margin,
            allow_retrace: false,
        };
        prefix.check(&s, policy, &mut work()).unwrap() == Clearance::Clear
    };
    assert!(test(0., 2.95, 0.01, 0.45));
    assert!(!test(0., 2.95, 0., 0.5));
    assert!(!test(0., 3., 0., 0.45));
    assert!(!test(0., 2.95, 0.06, 0.45));
    assert!(!test(0.1, 2.95, 0., 0.45));
}

#[test]
fn an_unresolved_half_never_clears_the_other_or_hides_its_witness() {
    // A seed with an uncertain left half and a small known interior
    // on the right. None of the root or first child centers locate it.
    struct Patch(bool);
    impl Seed for Patch {
        fn bounds(&self) -> Bounds {
            Bounds {
                min: [-4., -1., 0.],
                max: [4., 1., 2.],
            }
        }
        fn classify(&self, b: Bounds, budget: &mut Budget<'_>) -> Result<Class, Stop> {
            budget.charge(1)?;
            let center = [3., 0., 0.5];
            Ok(
                if self.0
                    && (0..3).all(|i| b.min[i] > center[i] - 0.05 && b.max[i] < center[i] + 0.05)
                {
                    Class::Solid
                } else {
                    Class::Unknown(Reason::Boundary)
                },
            )
        }
    }
    let s = line(&cutter(1.), [-4., 0., 0.], [4., 0., 0.], false);
    for patch in [false, true] {
        let stock = Prefix::new(Arc::new(Patch(patch)));
        let mut budget = Budget::new(1000, 1024, &|| false);
        let answer = stock
            .check(
                &s,
                Policy {
                    cutter_gap: 0.,
                    body_gap: 0.,
                    allow_retrace: false,
                },
                &mut budget,
            )
            .unwrap();
        if patch {
            assert_eq!(
                answer,
                Clearance::Contact {
                    component: Component::Cutter,
                    point: [3., 0., 0.5]
                }
            );
        } else {
            assert_eq!(
                answer,
                Clearance::Unknown {
                    component: Component::Cutter,
                    reason: Reason::Boundary
                }
            );
        }
    }
}

#[test]
fn rising_feed_uses_the_actual_slant_and_a_matching_earlier_swath() {
    // Work in coordinates x, transverse (0,.8,-.6), axial (0,.6,.8).
    // The old pass reaches the end of the bar and continues 0.4 beyond.
    // The full possible blank lies at most 2.8 up the spindle.
    let axis = [0., 0.6, 0.8];
    let q = [-9., 19., 34.];
    let profile = cutter(1.);
    let mut prior = line(&profile, [-5., 19., 34.], q, true);
    prior.from.axis = axis;
    let mut lift = line(&profile, q, [-9., 21.4, 37.2], false);
    lift.from.axis = axis;
    // The represented displacement is not exactly axial.
    assert!(!lift.axial_withdrawal(false));
    let policy = Policy {
        cutter_gap: 0.,
        body_gap: 0.,
        allow_retrace: false,
    };
    let mut stock = blank([-8.6, 18., 33.], [-5., 21., 36.]);
    assert!(!stock.withdrawal(&lift, policy, &mut work()).unwrap());
    stock.push(prior.clone(), &mut work()).unwrap();
    assert!(stock.withdrawal(&lift, policy, &mut work()).unwrap());
    assert!(
        !stock
            .withdrawal(
                &lift,
                Policy {
                    cutter_gap: 1e-10,
                    ..policy
                },
                &mut work()
            )
            .unwrap()
    );
    let mut altered = lift.clone();
    altered.profile = profile.clone().with_domain([3; 32]);
    assert!(!stock.withdrawal(&altered, policy, &mut work()).unwrap());
    altered = lift.clone();
    altered.error = 1e-12;
    assert!(!stock.withdrawal(&altered, policy, &mut work()).unwrap());

    // At t=1/4 the new center is at transverse 1, height 1.
    // The point at x=0.5, transverse 1.1, height 1.4 lies inside
    // this cutter and the blank but outside the old radius-one swath.
    altered = lift.clone();
    altered.end = [-9., 24.6, 34.8];
    let p = [-8.5, 20.72, 34.46];
    assert_eq!(
        stock.classify(Bounds::point(p), &mut work()).unwrap(),
        Class::Solid
    );
    assert!(altered.witness_parameter(Component::Cutter, p).is_some());
    assert!(!stock.withdrawal(&altered, policy, &mut work()).unwrap());

    let with_body = Profile::from_slabs(
        &[
            cylinder(1., 0., 3., Component::Cutter),
            cylinder(2., 3., 6., Component::Holder),
        ],
        0.,
    )
    .unwrap();
    let mut body_stock = blank([-8.6, 18., 33.], [-5., 21., 36.]);
    prior.profile = with_body.clone();
    lift.profile = with_body;
    body_stock.push(prior, &mut work()).unwrap();
    assert!(body_stock.withdrawal(&lift, policy, &mut work()).unwrap());
    // The holder approaches the uncut high corner within the new gap.
    assert!(
        !body_stock
            .withdrawal(
                &lift,
                Policy {
                    body_gap: 1.5,
                    ..policy
                },
                &mut work()
            )
            .unwrap()
    );
}

#[test]
fn a_commanded_lift_needs_the_bound_start_pose_and_clear_top() {
    let axis = [0., 0.6, 0.8];
    let q = [-9., 19., 34.];
    let profile = cutter(1.);
    let mut prior = line(&profile, q, q, true);
    prior.from.axis = axis;
    let mut lift = line(&profile, q, [-9., 21.4, 37.2], false);
    lift.from.axis = axis;
    let policy = Policy {
        cutter_gap: 0.,
        body_gap: 0.,
        allow_retrace: false,
    };
    let bounds = |h| blank([-10., 18., 33.], [-8., 21., h]);
    let mut stock = bounds(35.);
    assert!(
        !stock
            .commanded_lift(&lift, 4., policy, &mut work())
            .unwrap()
    );
    stock.push(prior.clone(), &mut work()).unwrap();
    assert!(
        stock
            .commanded_lift(&lift, 4., policy, &mut work())
            .unwrap()
    );
    assert!(
        !stock
            .commanded_lift(&lift, 4.0001, policy, &mut work())
            .unwrap()
    );
    let mut stale = lift.clone();
    stale.end[0] += 0.0001;
    assert!(
        !stock
            .commanded_lift(&stale, 4., policy, &mut work())
            .unwrap()
    );
    stale = lift.clone();
    stale.from.tip[0] = q[0].next_up();
    assert!(
        !stock
            .commanded_lift(&stale, 4., policy, &mut work())
            .unwrap()
    );
    let mut high = bounds(40.);
    high.push(prior, &mut work()).unwrap();
    assert!(!high.commanded_lift(&lift, 4., policy, &mut work()).unwrap());
}

#[test]
fn a_slanted_exit_from_a_cap_depends_on_its_true_direction() {
    // The blank is a unit cylinder around X. At axial height >= 0.5
    // every remaining point has transverse coordinate below 0.867.
    let mut stock = seed::shape(StockShape::Cylinder {
        start: [-2., 0., 0.],
        end: [2., 0., 0.],
        radius: 1.,
    })
    .unwrap();
    let n = [0., 0.6, 0.8];
    let at = |u: f64, h: f64| [0., 0.8 * u + 0.6 * h, -0.6 * u + 0.8 * h];
    let q = at(1.5, 0.5);
    let tool = cutter(1.2);
    let mut pass = line(&tool, q, q, true);
    pass.from.axis = n;
    stock.push(pass, &mut work()).unwrap();
    let mut lift = line(&tool, q, at(1.55, 4.5), false);
    lift.from.axis = n;
    let policy = Policy {
        cutter_gap: 0.,
        body_gap: 0.,
        allow_retrace: false,
    };
    assert!(stock.withdrawal(&lift, policy, &mut work()).unwrap());
    lift.end = at(1.45, 4.5);
    let p = at(0.298, 0.85);
    assert_eq!(
        stock.classify(Bounds::point(p), &mut work()).unwrap(),
        Class::Solid
    );
    assert!(lift.witness_parameter(Component::Cutter, p).is_some());
    assert!(!stock.withdrawal(&lift, policy, &mut work()).unwrap());
}

#[test]
fn an_oblique_descent_must_clear_the_entire_previous_floor() {
    let n = [0., 0.6, 0.8];
    let mut previous = line(&cutter(1.), [-2., 0., 0.], [2., 0., 0.], true);
    previous.from.axis = n;
    let mut travel = line(&cutter(0.5), [0., 0.6, 0.8], [0., 0.0006, 0.0008], false);
    travel.from.axis = n;
    let check = |error, gap| {
        let mut stock = blank([-1.; 3], [1.; 3]);
        let mut old = previous.clone();
        old.error = error;
        stock.push(old, &mut work()).unwrap();
        let budget = &mut Budget::new(32_768, 1 << 20, &|| false);
        stock.check(
            &travel,
            Policy {
                cutter_gap: gap,
                body_gap: gap,
                allow_retrace: false,
            },
            budget,
        )
    };
    assert_eq!(check(0., 0.0005), Ok(Clearance::Clear));
    assert_ne!(check(0., 0.0011), Ok(Clearance::Clear));
    assert_ne!(check(0.0006, 0.0005), Ok(Clearance::Clear));

    // The opposite tilt reaches stock under the old floor, even with
    // identical tip positions and a smaller cutter.
    let mut changed = travel;
    changed.from.axis = [0., -0.6, 0.8];
    let mut stock = blank([-1.; 3], [1.; 3]);
    stock.push(previous, &mut work()).unwrap();
    let point = [0., -0.3, -0.1];
    assert_eq!(
        stock.classify(Bounds::point(point), &mut work()).unwrap(),
        Class::Solid
    );
    assert!(
        changed
            .witness_parameter(Component::Cutter, point)
            .is_some()
    );
    assert_ne!(
        stock.check(
            &changed,
            Policy {
                cutter_gap: 0.,
                body_gap: 0.,
                allow_retrace: false
            },
            &mut work()
        ),
        Ok(Clearance::Clear)
    );
}

#[test]
fn a_lower_swath_still_proves_air_under_a_tangent_inclined_station() {
    let axis = [0., 0.6, 0.8];
    let mut stock = blank([-1.; 3], [1.; 3]);
    let mut prior = line(&cutter(1.), [-2., 0., 0.], [2., 0., 0.], true);
    prior.from.axis = axis;
    let mut descent = line(&cutter(0.5), axis, [0.; 3], false);
    descent.from.axis = axis;
    let policy = Policy {
        cutter_gap: 0.,
        body_gap: 0.,
        allow_retrace: false,
    };
    stock.push(prior.clone(), &mut work()).unwrap();
    assert!(matches!(
        stock.check(&descent, policy, &mut work()),
        Ok(Clearance::Unknown {
            reason: Reason::Boundary,
            ..
        })
    ));
    prior.from.tip[2] = -0.01;
    prior.end[2] = -0.01;
    stock.push(prior, &mut work()).unwrap();
    assert_eq!(
        stock.check(&descent, policy, &mut work()),
        Ok(Clearance::Clear)
    );
}
