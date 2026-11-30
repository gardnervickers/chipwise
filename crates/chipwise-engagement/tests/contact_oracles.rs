//! Independent contact oracles in millimetres. Each path has a closed-form
//! reference, a finer independent geometric construction, or a replay invariant.
use chipwise_engagement::{
    Bounds, Engagement, EngagementModel, Motion, Move, Point, Settings, Shape, Status, Tool,
};
use std::f64::consts::{PI, TAU};

const FLAT: Tool = Tool {
    radius: 4.,
    flute_length: 8.,
    shape: Shape::Flat,
};
const BALL: Tool = Tool {
    shape: Shape::Ball,
    ..FLAT
};
const BILLET: Bounds = Bounds {
    min: [-40., -40., -8.],
    max: [40., 40., 0.],
};

fn chord(from: Point, to: Point, tool: Tool) -> Move {
    Move {
        from,
        to,
        tool: Some(tool),
        dir: 1,
        rapid: false,
    }
}
fn pass(y: f64, z: f64, tool: Tool) -> Move {
    chord([-15., y, z], [15., y, z], tool)
}
fn slot(y: f64) -> Move {
    pass(y, -2., FLAT)
}
fn program(moves: impl Into<Vec<Move>>) -> EngagementModel {
    EngagementModel::new(vec![BILLET], moves.into(), Settings::default()).unwrap()
}
fn with_stock(stock: Vec<Bounds>, moves: &[Move]) -> EngagementModel {
    EngagementModel::new(stock, moves.to_vec(), Settings::default()).unwrap()
}
#[track_caller]
fn known(model: &EngagementModel, index: usize, fraction: f64) -> Engagement {
    let e = model.sample(index, fraction).unwrap();
    assert_eq!(e.status, Status::Ok, "sample {index}/{fraction}: {e:?}");
    for value in [
        e.angle_deg,
        e.axial_depth_mm,
        e.end_contact_fraction,
        e.swept_area_mm2,
    ] {
        assert!(
            value.is_some_and(f64::is_finite),
            "invalid sample {index}/{fraction}: {e:?}"
        );
    }
    assert!(
        e.contact_arcs_deg
            .iter()
            .all(|[a, b]| a.is_finite() && b.is_finite() && a < b)
    );
    e
}
#[track_caller]
fn close(value: impl Into<Option<f64>>, expected: f64, tolerance: f64) {
    let actual = value.into().expect("missing geometric measure");
    assert!(
        actual.is_finite() && (actual - expected).abs() <= tolerance,
        "expected {expected} ± {tolerance}, measured {actual}"
    );
}
#[track_caller]
fn air(e: Engagement) {
    for x in [
        e.angle_deg,
        e.axial_depth_mm,
        e.end_contact_fraction,
        e.swept_area_mm2,
    ] {
        assert_eq!(
            x.unwrap().to_bits(),
            0.0_f64.to_bits(),
            "expected positive zero: {e:?}"
        );
    }
    assert!(e.contact_arcs_deg.is_empty());
}

#[test]
fn straight_side_milling_from_skim_to_full_slot() {
    for step in [0., 0.1, 1., 2., 4., 6., 7.75, 8.] {
        for side in [-1., 1.] {
            let e = known(&program([slot(0.), slot(side * step)]), 1, 0.5);
            close(
                e.angle_deg,
                (1. - step / FLAT.radius).acos().to_degrees(),
                2.1,
            );
            close(e.axial_depth_mm, if step == 0. { 0. } else { 2. }, 0.005);
            close(e.end_contact_fraction, 0., 0.);
            close(e.swept_area_mm2, 2. * step, 0.16); // ae × ap
            if step == 2. {
                let target = if side > 0. { [30., 90.] } else { [-90., -30.] };
                assert_eq!(e.contact_arcs_deg.len(), 1);
                close(e.contact_arcs_deg[0][0], target[0], 2.1);
                close(e.contact_arcs_deg[0][1], target[1], 2.1);
            }
        }
    }
}

#[test]
fn right_angle_raster_link_progressively_exposes_its_second_side() {
    // Inside the turn the cleared wall is at y=R. Outside the turn the
    // earlier endpoint disk touches only the trailing half of the new cut.
    let model = program([
        chord([-15., 0., -2.], [0., 0., -2.], FLAT),
        chord([0., 0., -2.], [0., 8., -2.], FLAT),
    ]);
    for advance in [0.25, 1., 2., 3.75, 5.] {
        let angle = 90. + (1. - advance / FLAT.radius).max(0.).acos().to_degrees();
        close(known(&model, 1, advance / 8.).angle_deg, angle, 2.1);
    }
}

#[test]
fn interrupted_stock_has_disconnected_angular_and_axial_contact() {
    // The two islands outside |y|=R/2 intercept two 60° lobes. Their
    // material columns contain a 0.5 mm layer and a separate 1 mm layer.
    let mut boxes = vec![];
    for (lo, hi) in [(-2., -1.5), (-1., 0.)] {
        boxes.push(Bounds {
            min: [-20., -10., lo],
            max: [20., -2., hi],
        });
        boxes.push(Bounds {
            min: [-20., 2., lo],
            max: [20., 10., hi],
        });
    }
    let e = known(&with_stock(boxes, &[slot(0.)]), 0, 0.5);
    close(e.angle_deg, 120., 3.);
    assert_eq!(e.contact_arcs_deg.len(), 2);
    close(e.axial_depth_mm, 1.5, 0.005);
}

#[test]
fn overlapping_stock_boxes_and_vertically_distinct_sides_are_counted_once() {
    let left = Bounds {
        min: [-20., -10., -2.],
        max: [20., 0., -1.],
    };
    let right = Bounds {
        min: [-20., 0., -1.],
        max: [20., 10., 0.],
    };
    let e = known(&with_stock(vec![left, right, left], &[slot(0.)]), 0, 0.5);
    close(e.angle_deg, 180., 2.);
    close(e.axial_depth_mm, 1., 0.005);
}

#[test]
fn air_reverse_recut_and_deeper_overlap_use_only_earlier_stock_removals() {
    let first = slot(0.);
    let deeper = pass(0., -2.4, FLAT);
    let model = program([
        first,
        chord(first.to, first.from, FLAT),
        deeper,
        pass(0., 1., FLAT),
        deeper,
    ]);
    air(known(&model, 1, 0.5));
    let e = known(&model, 2, 0.5);
    close(e.angle_deg, 180., 2.);
    close(e.axial_depth_mm, 0.4, 0.005);
    air(known(&model, 3, 0.5));
    air(known(&model, 4, 0.5));
    close(known(&model, 0, 0.5).axial_depth_mm, 2., 0.005); // Seek backward.
}

#[test]
fn plunging_into_a_pilot_removes_only_the_remaining_annulus() {
    let pilot = Tool { radius: 2., ..FLAT };
    let model = program([
        chord([0., 0., 1.], [0., 0., -6.], pilot),
        chord([0., 0., 1.], [0., 0., -5.], FLAT),
        chord([0., 0., -5.], [0., 0., 1.], FLAT),
    ]);
    let e = known(&model, 1, 0.5);
    assert_eq!(e.motion, Motion::Plunge);
    close(e.angle_deg, 0., 0.);
    close(e.axial_depth_mm, 0., 0.);
    close(
        e.end_contact_fraction,
        1. - (pilot.radius / FLAT.radius).powi(2),
        0.025,
    );
    close(
        e.swept_area_mm2,
        PI * (FLAT.radius.powi(2) - pilot.radius.powi(2)),
        0.1,
    );
    let retract = known(&model, 2, 0.5);
    assert_eq!(retract.motion, Motion::Retract);
    air(retract);
}

#[test]
fn plunging_noses_have_known_projected_radius_and_engaged_height() {
    let bull = Tool {
        shape: Shape::Bull { corner_radius: 1. },
        ..FLAT
    };
    let cone = Tool {
        shape: Shape::Cone {
            slope: 0.5,
            tip_radius: 0.,
        },
        ..FLAT
    };
    for (tool, immersion, projected_radius, depth, angle) in [
        (FLAT, 1., 4., 0., 0.),
        (BALL, 1., 7.0_f64.sqrt(), 1., 360.),
        (bull, 0.5, 3. + 0.75_f64.sqrt(), 0.5, 360.),
        (cone, 1., 2., 1., 360.),
    ] {
        let m = chord([0., 0., 1.], [0., 0., -2. * immersion - 1.], tool);
        let e = known(&program([m]), 0, 0.5);
        close(e.angle_deg, angle, 2.);
        close(e.axial_depth_mm, depth, 0.065);
        close(
            e.end_contact_fraction,
            (projected_radius / tool.radius).powi(2),
            0.03,
        );
    }
}

#[test]
fn shallow_horizontal_ball_pass_engages_half_the_projected_spherical_cap() {
    let e = known(&program([pass(0., -1., BALL)]), 0, 0.5);
    // One mm of immersion gives rho² = 2Rd − d² = 7; the leading half advances.
    close(e.angle_deg, 180., 2.);
    close(e.axial_depth_mm, 1., 0.065);
    close(e.end_contact_fraction, 0.5 * 7. / 16., 0.025);
    // The cross-section normal to feed is a circular segment.
    close(
        e.swept_area_mm2,
        16. * 0.75_f64.acos() - 3. * 7.0_f64.sqrt(),
        0.03,
    );
}

#[test]
fn flat_drill_cuts_area_outside_the_contour_of_the_ball_cut_floor() {
    let pilot = Tool { radius: 2., ..FLAT };
    let model = program([
        chord([0., 0., 1.], [0., 0., -2.], BALL),
        chord([0., 0., -0.75], [0., 0., -2.75], pilot),
    ]);
    // At 0.25 mm above the deepest point of the ball cut, rho² = 2R×0.25 − 0.25².
    let clear_radius_sq = 2. * BALL.radius * 0.25 - 0.25_f64.powi(2);
    close(
        known(&model, 1, 0.5).end_contact_fraction,
        1. - clear_radius_sq / pilot.radius.powi(2),
        0.03,
    );
}

#[test]
fn opposite_setup_and_breakout_respect_the_remaining_web_and_blank_bottom() {
    let opposite = Move {
        dir: -1,
        ..pass(0., -4., FLAT)
    };
    let model = program([
        pass(0., -5., FLAT),
        opposite,
        pass(
            12.,
            -9.,
            Tool {
                flute_length: 12.,
                ..FLAT
            },
        ),
    ]);
    close(known(&model, 1, 0.5).axial_depth_mm, 3., 0.005);
    close(known(&model, 2, 0.5).axial_depth_mm, 8., 0.005);
}

#[test]
fn buried_short_flute_leaves_stock_above_and_below_its_sweep() {
    let short = Tool {
        flute_length: 1.5,
        ..FLAT
    };
    let model = program([pass(0., -4., short), pass(0., -6., FLAT)]);
    close(known(&model, 0, 0.5).axial_depth_mm, 1.5, 0.005);
    close(known(&model, 1, 0.5).axial_depth_mm, 4.5, 0.005);
}

fn orbit(x: f64, z: f64, pitch: f64, radius: f64, n: usize, tool: Tool) -> Vec<Move> {
    let point = |i: usize| {
        let phase = (i as f64 - 0.5) * TAU / n as f64 - PI;
        [
            x + radius * phase.cos(),
            radius * phase.sin(),
            z - pitch * i as f64 / n as f64,
        ]
    };
    (0..n)
        .map(|i| chord(point(i), point(i + 1), tool))
        .collect()
}

#[test]
fn translated_roughing_loop_cuts_the_outer_lobe_of_the_previous_annulus() {
    let tool = Tool { radius: 3., ..FLAT };
    let (n, radius, advance) = (96, 8., 2.);
    let mut moves = orbit(0., -2., 0., radius, n, tool);
    let next = orbit(advance, -2., 0., radius, n, tool);
    moves.push(chord(moves.last().unwrap().to, next[0].from, tool));
    moves.extend(next);
    // On the rightmost chord the feed is +Y. Fresh points lie beyond the outer
    // circle of the first orbit. The polygon sagitta is less than 0.005 mm.
    let center = radius * (PI / n as f64).cos() + advance;
    let angle = (((radius + tool.radius).powi(2) - center.powi(2) - tool.radius.powi(2))
        / (2. * center * tool.radius))
        .acos()
        .to_degrees();
    let e = known(&program(moves), n + 1 + n / 2, 0.5);
    close(e.angle_deg, angle, 2.5);
    close(e.axial_depth_mm, 2., 0.005);
}

#[test]
fn second_helical_lap_cuts_a_pitch_from_the_annulus() {
    let tool = Tool { radius: 2., ..FLAT };
    let (n, pitch, radius) = (72, 0.6, 8.);
    let mut moves = orbit(0., -0.5, pitch, radius, n, tool);
    moves.extend(orbit(0., -0.5 - pitch, pitch, radius, n, tool));
    let e = known(&program(moves), n + n / 2, 0.5);
    assert_eq!(e.motion, Motion::Ramp);
    close(e.angle_deg, 180., 2.1);
    close(e.end_contact_fraction, 1., 0.025);
    // A steady continuous helix lowers the annulus by one pitch per turn.
    // Rotational symmetry makes the removal per tip travel constant.
    let area = 4. * PI * radius * tool.radius * pitch / (TAU * radius).hypot(pitch);
    close(e.swept_area_mm2, area, 0.05);
    // At the outside of a turn the previous cutter departed almost immediately.
    assert!((pitch - 0.06..=pitch + 0.002).contains(&e.axial_depth_mm.unwrap()));
}

#[test]
fn rapid_stock_overlap_leaves_full_width_material_for_the_feed() {
    let feed = slot(0.);
    let model = program([
        Move {
            rapid: true,
            ..feed
        },
        feed,
    ]);
    let rapid = known(&model, 0, 0.5);
    assert!(rapid.rapid);
    assert_eq!(rapid.rapid_contact, Some(true));
    close(rapid.swept_area_mm2, 0., 0.);
    close(rapid.angle_deg, 180., 2.);
    let e = known(&model, 1, 0.5);
    assert!(!e.rapid);
    close(e.angle_deg, 180., 2.);
    close(e.axial_depth_mm, 2., 0.005);
}

#[test]
fn entry_into_and_departure_from_a_stock_edge_give_complementary_arcs() {
    let m = chord([-6., 0., -2.], [6., 0., -2.], FLAT);
    let left = with_stock(
        vec![Bounds {
            min: [0., -15., -8.],
            max: [20., 15., 0.],
        }],
        &[m],
    );
    let right = with_stock(
        vec![Bounds {
            min: [-20., -15., -8.],
            max: [0., 15., 0.],
        }],
        &[m],
    );
    for offset in [0.5, 2., 3.75] {
        let fraction = (6. - offset) / 12.;
        let entry = 2. * (offset / FLAT.radius).acos().to_degrees();
        close(known(&left, 0, fraction).angle_deg, entry, 2.1);
        close(known(&right, 0, fraction).angle_deg, 180. - entry, 2.1);
    }
    air(known(&left, 0, 0.05));
    air(known(&right, 0, 0.95));
}

#[test]
fn descending_conical_ramp_engages_240_degrees_of_its_nose() {
    let taper = 0.5;
    let tool = Tool {
        shape: Shape::Cone {
            slope: taper,
            tip_radius: 0.,
        },
        ..FLAT
    };
    let e = known(
        &program([chord([-4., 0., 0.], [4., 0., -2.], tool)]),
        0,
        0.5,
    );
    // Contact when k*vx*cos(theta)>vz, here cos(theta)>−1/2.
    // The radius at the stock surface is 2 mm.
    close(e.angle_deg, 240., 2.1);
    close(
        e.end_contact_fraction,
        (240. / 360.) * (2.0_f64 / 4.).powi(2),
        0.025,
    );
    close(e.axial_depth_mm, 1., 0.065);
    // Integrate the normal flux over this angular sector of the cone.
    let (slope, alpha, wet_radius) = (-0.25_f64, TAU / 3., 2.0_f64);
    let flux = wet_radius.powi(2) * (taper * alpha.sin() - slope * alpha) / 1.0_f64.hypot(slope);
    close(e.swept_area_mm2, flux, 0.012);
}

#[test]
fn ascending_ball_ramp_engages_only_the_steep_forward_part_of_the_nose() {
    let e = known(
        &program([chord([-2., 0., -2.], [2., 0., 0.], BALL)]),
        0,
        0.5,
    );
    let (slope, r, d) = (0.5_f64, BALL.radius, 1.);
    // Upper immersed ring radius rho=sqrt(2Rd−d²); vx*rho*cos(theta)>vz*(R−d).
    let arc = 2.
        * (slope * (r - d) / (2. * r * d - d * d).sqrt())
            .acos()
            .to_degrees();
    close(e.angle_deg, arc, 4.);
    // At the centerline, contact begins where the sphere slope equals the feed slope.
    let first_height = r * (1. - 1. / 1.0_f64.hypot(slope));
    close(e.axial_depth_mm, d - first_height, 0.065);
}

#[test]
fn thin_facing_skim_is_detected_and_the_exact_repeat_is_air() {
    let stock = Bounds {
        min: [-20., -20., -4.],
        max: [20., 20., 0.],
    };
    let m = pass(0., -0.0075, FLAT);
    let model = with_stock(vec![stock], &[m, m]);
    let e = known(&model, 0, 0.5);
    close(e.angle_deg, 180., 2.);
    close(e.axial_depth_mm, 0.0075, 1e-5);
    air(known(&model, 1, 0.5));
}

#[test]
fn drifting_trochoid_sheds_and_regains_engagement_on_its_second_revolution() {
    let (n, orbit, drift) = (120, 8., 2. / TAU);
    let tool = Tool { radius: 3., ..FLAT };
    let at = |t: f64| [drift * t + orbit * t.cos(), orbit * t.sin(), -2.];
    let moves: Vec<_> = (0..2 * n)
        .map(|i| {
            chord(
                at(TAU * i as f64 / n as f64),
                at(TAU * (i + 1) as f64 / n as f64),
                tool,
            )
        })
        .collect();
    let model = program(moves);
    // Independent planar reference: stamp disks on the smooth trochoid at
    // 0.002 rad (~0.016 mm) steps, then count fresh perimeter points on the
    // forward semicircle. The engine receives the coarser 3° chord path.
    for index in [n, n + 15, n + 30, n + 60, n + 90, n + 110] {
        let t = TAU * (index as f64 + 0.5) / n as f64;
        let [x, y, _] = at(t);
        let heading = (orbit * t.cos()).atan2(drift - orbit * t.sin());
        let mut centers = vec![];
        let mut s = 0.;
        while s < t {
            let [px, py, _] = at(s);
            if (px - x).hypot(py - y) < 2. * tool.radius {
                centers.push([px, py]);
            }
            s += 0.002;
        }
        let mut fresh_degrees = 0.;
        for sector in 0..720 {
            let angle = heading + (-89.875 + 0.25 * sector as f64).to_radians();
            let px = x + tool.radius * angle.cos();
            let py = y + tool.radius * angle.sin();
            let cleared = centers
                .iter()
                .any(|[cx, cy]| (px - cx).powi(2) + (py - cy).powi(2) <= tool.radius.powi(2));
            if !cleared {
                fresh_degrees += 0.25;
            }
        }
        close(known(&model, index, 0.5).angle_deg, fresh_degrees, 3.);
    }
}

#[test]
fn truncated_chamfer_tip_adds_the_flat_land_on_a_plunge() {
    let tool = Tool {
        shape: Shape::Cone {
            slope: 1.,
            tip_radius: 1.,
        },
        ..FLAT
    };
    let e = known(&program([chord([0., 0., 1.], [0., 0., -2.], tool)]), 0, 0.5);
    // At 0.5 mm immersion, radius = 1 mm land + 0.5 mm taper.
    close(e.end_contact_fraction, (1.5 / tool.radius).powi(2), 0.025);
    close(e.axial_depth_mm, 0.5, 0.065);
}

#[test]
fn stationary_pose_preserves_material_for_the_following_cut() {
    let point = [0., 0., -2.];
    let model = program([chord(point, point, FLAT), slot(0.)]);
    let e = known(&model, 0, 0.5);
    assert_eq!(e.motion, Motion::Stationary);
    air(e);
    // At x=−2 the advancing front spans the stationary footprint.
    close(known(&model, 1, 13. / 30.).angle_deg, 180., 2.1);
}

#[test]
fn unknown_tool_taints_only_its_possible_sweep() {
    let model = program([
        pass(
            0.,
            -2.,
            Tool {
                shape: Shape::Unsupported,
                ..FLAT
            },
        ),
        slot(0.),
        slot(15.),
    ]);
    for (index, status) in [(0, Status::Unsupported), (1, Status::Uncertain)] {
        let e = model.sample(index, 0.5).unwrap();
        assert_eq!(e.status, status);
        assert!(e.angle_deg.is_none() && e.axial_depth_mm.is_none());
        assert!(e.end_contact_fraction.is_none() && e.swept_area_mm2.is_none());
        assert!(e.contact_arcs_deg.is_empty());
    }
    close(known(&model, 2, 0.5).angle_deg, 180., 2.);
}

#[test]
fn face_quadrature_converges_to_the_lens_area_left_by_an_offset_pilot() {
    let pilot = Tool { radius: 2., ..FLAT };
    let (d, r1, r2) = (3.2, FLAT.radius, pilot.radius);
    let moves = [
        chord([d, 0., 1.], [d, 0., -4.], pilot),
        chord([0., 0., 0.], [0., 0., -4.], FLAT),
    ];
    // Two intersecting disk sectors define the lens inside the larger face.
    let a = ((d * d + r1 * r1 - r2 * r2) / (2. * d * r1)).acos();
    let b = ((d * d + r2 * r2 - r1 * r1) / (2. * d * r2)).acos();
    let lens = r1 * r1 * a + r2 * r2 * b - d * r1 * a.sin();
    let area = PI * r1 * r1 - lens;
    let run = |angular_step_deg, profile_bands| {
        let model = EngagementModel::new(
            vec![BILLET],
            moves.to_vec(),
            Settings {
                angular_step_deg,
                profile_bands,
            },
        )
        .unwrap();
        known(&model, 1, 0.5)
    };
    let (coarse, medium, fine) = (run(20., 3), run(2., 32), run(0.5, 128));
    let err = |e: &Engagement| (e.swept_area_mm2.unwrap() - area).abs();
    assert!(err(&fine) < err(&medium) && err(&medium) < err(&coarse));
    close(fine.swept_area_mm2, area, 0.015);
    close(fine.end_contact_fraction, area / (PI * r1 * r1), 0.0003);
}

fn portion(m: Move, lo: f64, hi: f64) -> Move {
    let at = |f: f64| std::array::from_fn(|i| m.from[i] + f * (m.to[i] - m.from[i]));
    Move {
        from: at(lo),
        to: at(hi),
        ..m
    }
}

#[test]
fn splitting_a_shaped_ramp_and_mixed_tool_recut_preserves_contact_at_equal_poses() {
    let bull = Tool {
        shape: Shape::Bull {
            corner_radius: 1.25,
        },
        ..FLAT
    };
    let lead = chord([-8., 0., -1.], [8., 0., -4.], bull);
    let cut = chord([0., -4., -1.75], [0., 4., -3.25], BALL);
    let model = program([lead, cut]);
    let split = program([
        portion(lead, 0., 0.15),
        portion(lead, 0.15, 0.72),
        portion(lead, 0.72, 1.),
        portion(cut, 0., 0.27),
        portion(cut, 0.27, 1.),
    ]);
    for f in [0.4, 0.55, 0.7, 0.84] {
        let whole = known(&model, 1, f);
        let part = known(&split, 4, (f - 0.27) / (1. - 0.27));
        assert_eq!(part.contact_arcs_deg, whole.contact_arcs_deg);
        for (actual, reference) in [
            (part.angle_deg, whole.angle_deg),
            (part.axial_depth_mm, whole.axial_depth_mm),
            (part.end_contact_fraction, whole.end_contact_fraction),
            (part.swept_area_mm2, whole.swept_area_mm2),
        ] {
            close(actual, reference.unwrap(), 1e-8);
        }
    }
    let partial = known(&model, 1, 0.7);
    assert!(partial.swept_area_mm2.unwrap() > 0. && partial.end_contact_fraction.unwrap() > 0.);
}

#[test]
fn moving_pose_at_a_collinear_split_matches_the_unsplit_pose() {
    let cut = slot(0.);
    for prior in [vec![], vec![cut]] {
        let i = prior.len();
        let mut whole = prior.clone();
        whole.push(cut);
        let e = known(&program(whole), i, 0.5);
        let mut split = prior;
        split.extend([portion(cut, 0., 0.5), portion(cut, 0.5, 1.)]);
        let model = program(split);
        for split in [known(&model, i + 1, 0.), known(&model, i, 1.)] {
            assert_eq!(split.contact_arcs_deg, e.contact_arcs_deg);
            close(split.angle_deg, if i == 0 { 180. } else { 0. }, 1e-9);
            close(split.swept_area_mm2, e.swept_area_mm2.unwrap(), 1e-8);
        }
    }
}
