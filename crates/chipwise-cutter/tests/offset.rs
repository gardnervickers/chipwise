use chipwise_cutter::{CutterError, Profile, ProfilePoint, ProfileSegment, SegmentRole};

const CUTTING: SegmentRole = SegmentRole::Cutting;
const CLEARANCE: SegmentRole = SegmentRole::NonCutting;

fn p(r: f64, z: f64) -> ProfilePoint {
    ProfilePoint::new(r, z)
}

fn line(start: ProfilePoint, end: ProfilePoint, role: SegmentRole) -> ProfileSegment {
    ProfileSegment::Line { start, end, role }
}

fn arc(start: ProfilePoint, end: ProfilePoint, center: ProfilePoint, ccw: bool) -> ProfileSegment {
    ProfileSegment::Arc {
        start,
        end,
        center,
        ccw,
        role: CUTTING,
    }
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-9,
        "expected {expected:.13}, got {actual:.13}"
    );
}

fn compare_radii(profile: &Profile, low: f64, high: f64, expected: impl Fn(f64) -> f64) {
    for i in 0..=1024 {
        let z = if i == 1024 {
            high
        } else {
            low + (high - low) * (f64::from(i) / 1024.0)
        };
        close(profile.radius_at(z).unwrap(), expected(z));
    }
}

fn flat(radius: f64, length: f64) -> Profile {
    Profile::new(vec![
        line(p(0.0, 0.0), p(radius, 0.0), CUTTING),
        line(p(radius, 0.0), p(radius, length), CUTTING),
    ])
    .unwrap()
}

fn ball(radius: f64, length: f64) -> Profile {
    Profile::new(vec![
        arc(p(0.0, 0.0), p(radius, radius), p(0.0, radius), true),
        line(p(radius, radius), p(radius, length), CUTTING),
    ])
    .unwrap()
}

fn bull(radius: f64, corner: f64, length: f64) -> Profile {
    let flat_radius = radius - corner;
    Profile::new(vec![
        line(p(0.0, 0.0), p(flat_radius, 0.0), CUTTING),
        arc(
            p(flat_radius, 0.0),
            p(radius, corner),
            p(flat_radius, corner),
            true,
        ),
        line(p(radius, corner), p(radius, length), CUTTING),
    ])
    .unwrap()
}

#[test]
fn flat_ball_and_bull_offsets_match_their_enlarged_translated_noses() {
    let r = 4.0;
    let c = 1.25;
    let d = 0.5;
    let length = 12.0;
    for (source, enlarged) in [
        (flat(r, length), bull(r + d, d, length + d)),
        (ball(r, length), ball(r + d, length + d)),
        (bull(r, c, length), bull(r + d, c + d, length + d)),
    ] {
        let offset = source.offset(d).unwrap();
        assert_eq!(offset.z_range(), (-d, length + d));
        compare_radii(&offset, -d, length, |z| enlarged.radius_at(z + d).unwrap());
        compare_radii(&offset, length, length + d, |z| {
            r + (d * d - (z - length).powi(2)).sqrt()
        });
    }
}

#[test]
fn chamfer_offset_matches_the_tip_round_and_parallel_cone() {
    let (tip, shoulder, height, top) = (1.0_f64, 3.0_f64, 4.0_f64, 8.0_f64);
    let d = 0.375;
    let source = Profile::new(vec![
        line(p(0.0, 0.0), p(tip, 0.0), CUTTING),
        line(p(tip, 0.0), p(shoulder, height), CUTTING),
        line(p(shoulder, height), p(shoulder, top), CLEARANCE),
    ])
    .unwrap();
    let result = source.offset(d).unwrap();
    let slope = (shoulder - tip) / height;
    let half_angle = slope.atan();
    let axial_shift = d * half_angle.sin();
    compare_radii(&result, -d, -axial_shift, |z| tip + (d * d - z * z).sqrt());
    compare_radii(&result, -axial_shift, height - axial_shift, |z| {
        tip + slope * z + d * (1.0 + slope * slope).sqrt()
    });
    compare_radii(&result, height - axial_shift, height, |z| {
        shoulder + (d * d - (z - height).powi(2)).sqrt()
    });
    compare_radii(&result, height, top, |_| shoulder + d);
    assert!(result.segments().iter().any(|segment| {
        matches!(segment, ProfileSegment::Arc { center, role, .. } if *center == p(shoulder, height) && *role == CLEARANCE)
    }));
}

#[test]
fn shifted_flange_shoulder_keeps_its_radius_at_the_step() {
    let source = Profile::new(vec![
        line(p(0.0, 0.0), p(5.0, 0.0), CUTTING),
        line(p(5.0, 0.0), p(5.0, 2.0), CUTTING),
        line(p(5.0, 2.0), p(4.0, 2.0), CUTTING),
        line(p(4.0, 2.0), p(2.0, 2.0), CLEARANCE),
        line(p(2.0, 2.0), p(2.0, 8.0), CLEARANCE),
    ])
    .unwrap();
    let result = source.offset(1.0).unwrap();
    compare_radii(&result, 0.0, 2.0, |_| 6.0);
    compare_radii(&result, 2.0, 3.0, |z| {
        5.0 + (1.0 - (z - 2.0).powi(2)).sqrt()
    });
    compare_radii(&result, 3.001, 8.0, |_| 3.0);
    assert!(result.segments().iter().any(|segment| {
        matches!(segment, ProfileSegment::Line { start, end, role }
            if *start == p(5.0, 3.0) && *end == p(4.0, 3.0) && *role == CUTTING)
    }));
    assert!(result.segments().iter().any(|segment| {
        matches!(segment, ProfileSegment::Line { start, end, role }
            if *start == p(4.0, 3.0) && *end == p(3.0, 3.0) && *role == CLEARANCE)
    }));
}

#[test]
fn inner_arc_contracts_then_disappears_when_ball_exceeds_its_radius() {
    let source = Profile::new(vec![
        line(p(0.0, 0.0), p(5.0, 0.0), CUTTING),
        arc(p(5.0, 0.0), p(3.0, 2.0), p(5.0, 2.0), false),
        line(p(3.0, 2.0), p(3.0, 8.0), CLEARANCE),
    ])
    .unwrap();

    let narrow = source.offset(0.5).unwrap();
    compare_radii(&narrow, 0.5, 2.0, |z| {
        5.0 - (2.25 - (z - 2.0).powi(2)).sqrt()
    });
    let exact = source.offset(2.0).unwrap();
    close(exact.radius_at(2.0).unwrap(), 5.0);
    let wide = source.offset(3.0).unwrap();
    let crossing = 8.0_f64.sqrt();
    compare_radii(&wide, -3.0, crossing, |z| 5.0 + (9.0 - z * z).sqrt());
    compare_radii(&wide, crossing, 8.0, |_| 6.0);
    assert!(
        !wide
            .segments()
            .iter()
            .any(|segment| matches!(segment, ProfileSegment::Arc { ccw: false, .. }))
    );
}

#[test]
fn smooth_off_axis_arc_joins_stay_smooth_after_offset_and_reflection() {
    for (base_r, first_radius, second_radius, cos, sin) in [
        (0.8, 5.0, 1.0, 3.0 / 5.0, 4.0 / 5.0),
        (3.7, 11.0, 1.4, 5.0 / 13.0, 12.0 / 13.0),
        (6.1, 3.5, 8.0, 12.0 / 13.0, 5.0 / 13.0),
    ] {
        let center_a = p(base_r, first_radius);
        let center_b = p(
            base_r + (first_radius - second_radius) * cos,
            first_radius - (first_radius - second_radius) * sin,
        );
        let join = p(base_r + first_radius * cos, first_radius * (1.0 - sin));
        let end = p(center_b.r + second_radius, center_b.z);
        let source = Profile::new(vec![
            line(p(0.0, 0.0), p(base_r, 0.0), CUTTING),
            arc(p(base_r, 0.0), join, center_a, true),
            arc(join, end, center_b, true),
            line(end, p(end.r, end.z + 3.0), CUTTING),
        ])
        .unwrap();
        for allowance in [0.05, 0.5, 1.5, 4.0] {
            let offset = source.offset(allowance).unwrap();
            let reflected_offset = source.inverted().offset(allowance).unwrap();
            let join_z = join.z - allowance * sin;
            let expected = |z: f64| {
                let (center, radius) = if z <= join_z {
                    (center_a, first_radius + allowance)
                } else {
                    (center_b, second_radius + allowance)
                };
                center.r + (radius * radius - (z - center.z).powi(2)).max(0.0).sqrt()
            };
            compare_radii(&offset, -allowance, end.z, expected);
            compare_radii(&reflected_offset, -end.z, allowance, |z| expected(-z));
            for (profile, vertex) in [(&offset, join), (&reflected_offset, p(join.r, -join.z))] {
                assert!(
                    !profile.segments().iter().any(|segment| {
                        matches!(segment, ProfileSegment::Arc { center, .. } if *center == vertex)
                    }),
                    "unexpected vertex round at smooth join {vertex:?} with allowance {allowance}"
                );
            }
        }
    }
}

#[test]
fn a_sub_nanometre_axial_roundover_at_a_real_corner_is_preserved() {
    let join = p(4.0, 2.0);
    let source = Profile::new(vec![
        line(p(0.0, 0.0), p(3.98, 0.0), CUTTING),
        line(p(3.98, 0.0), join, CUTTING),
        line(join, p(4.0, 4.0), CUTTING),
    ])
    .unwrap();
    let allowance = 5e-8_f64;
    let span = allowance * 0.01 / 1.0_f64.hypot(0.01);
    for (profile, center) in [
        (source.offset(allowance).unwrap(), join),
        (
            source.inverted().offset(allowance).unwrap(),
            p(join.r, -join.z),
        ),
    ] {
        let roundover = profile
            .segments()
            .iter()
            .find(|segment| {
                matches!(segment, ProfileSegment::Arc { center: actual, .. } if *actual == center)
            })
            .expect("the convex corner must retain its circular offset");
        let width = roundover.end().z - roundover.start().z;
        assert!((width - span).abs() <= 1e-15);
        let z = roundover.start().z.midpoint(roundover.end().z);
        let expected = center.r + (allowance * allowance - (z - center.z).powi(2)).sqrt();
        assert!((profile.radius_at(z).unwrap() - expected).abs() <= 1e-14);
    }
}

#[test]
fn offset_rejects_bad_allowances_and_preserves_identity_at_zero() {
    let source = flat(3.0, 8.0);
    for allowance in [-1.0, f64::NAN, f64::INFINITY] {
        assert!(matches!(
            source.offset(allowance),
            Err(CutterError::InvalidAllowance { .. })
        ));
    }
    assert_eq!(source.offset(0.0).unwrap(), source);
}
