use std::f64::consts::{FRAC_PI_2, PI};

use chipwise_cutter::{
    Band, BandSurface, CutterError, CutterShape, Profile, ProfilePoint as P, ProfileSegment,
    SegmentRole,
};
use chipwise_geom::tolerance::{ToleranceBudget, ToleranceStage};

const CUT: SegmentRole = SegmentRole::Cutting;
const BODY: SegmentRole = SegmentRole::NonCutting;

fn line(a: (f64, f64), b: (f64, f64), role: SegmentRole) -> ProfileSegment {
    ProfileSegment::Line {
        start: P::new(a.0, a.1),
        end: P::new(b.0, b.1),
        role,
    }
}

fn arc(a: (f64, f64), b: (f64, f64), center: (f64, f64), ccw: bool) -> ProfileSegment {
    ProfileSegment::Arc {
        start: P::new(a.0, a.1),
        end: P::new(b.0, b.1),
        center: P::new(center.0, center.1),
        ccw,
        role: CUT,
    }
}

fn near(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
}

fn seeded() -> impl Iterator<Item = (f64, f64)> {
    let mut seed = 0x59f3_0ca9_ba41_9081_u64;
    let mut sample = move || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 11) as f64 / (1_u64 << 53) as f64
    };
    std::iter::from_fn(move || Some((sample(), sample())))
}

#[test]
fn construction_and_serde_enforce_profile_invariants() {
    let base = line((0.0, 0.0), (2.0, 0.0), CUT);
    for (segments, expected) in [
        (vec![], CutterError::EmptyProfile),
        (
            vec![line((1.0, 0.0), (2.0, 1.0), CUT)],
            CutterError::OffAxisStart { radius: 1.0 },
        ),
        (
            vec![base, line((2.1, 0.0), (2.0, 1.0), CUT)],
            CutterError::Gap { segment: 1 },
        ),
        (
            vec![line((0.0, 0.0), (-2.0, 1.0), CUT)],
            CutterError::NegativeRadius { segment: 0 },
        ),
        (
            vec![base, line((2.0, 0.0), (2.0, -1.0), CUT)],
            CutterError::DecreasingZ { segment: 1 },
        ),
        (
            vec![base, arc((2.0, 0.0), (3.0, 2.0), (2.0, 1.0), true)],
            CutterError::InvalidArcRadius { segment: 1 },
        ),
        (
            vec![line((0.0, 0.0), (f64::NAN, 1.0), CUT)],
            CutterError::NonFiniteCoordinate {
                segment: 0,
                field: "end.r".into(),
            },
        ),
        (
            vec![arc((0.0, 0.0), (1.0, 1.0), (0.0, 1.0), false)],
            CutterError::DecreasingZ { segment: 0 },
        ),
    ] {
        assert_eq!(Profile::new(segments), Err(expected));
    }
    let start = (0.5, 0.0);
    let concave = arc(start, (0.5, 2.0), (0.5, 1.0), false);
    assert_eq!(
        Profile::new(vec![line((0.0, 0.0), start, CUT), concave]),
        Err(CutterError::NegativeRadius { segment: 1 })
    );
    let profile = Profile::new(vec![base, line((2.0 + 0.3e-9, 0.0), (2.0, 1.0), BODY)]).unwrap();
    assert_eq!(profile.segments()[0].end(), profile.segments()[1].start());
    let json = serde_json::to_value(&profile).unwrap();
    assert_eq!(
        serde_json::from_value::<Profile>(json.clone()).unwrap(),
        profile
    );
    let mut malformed = json;
    malformed["segments"][1]["start"]["r"] = serde_json::json!(2.5);
    assert!(serde_json::from_value::<Profile>(malformed).is_err());
}

#[test]
fn signed_distance_matches_sphere_cylinder_and_drill() {
    let sphere = Profile::new(vec![arc((0.0, 0.0), (0.0, 6.0), (0.0, 3.0), true)]).unwrap();
    let flat = CutterShape::Flat { diameter: 6.0 }.profile(5.0).unwrap();
    let near_tip = 1e-18;
    let expected = (near_tip * (6.0_f64 - near_tip)).sqrt();
    assert!((sphere.radius_at(near_tip).unwrap() - expected).abs() < 1e-23);
    let drill = CutterShape::Drill {
        diameter: 6.0,
        point_angle: FRAC_PI_2,
    }
    .profile(3.0 + 1e-14)
    .unwrap();
    near(sphere.volume(), 36.0 * PI);
    for (a, b) in seeded().take(2048) {
        let r = a * 8.0;
        let z = b * 13.0 - 4.0;
        let radial = r - 3.0;
        let axial = (z - 2.5).abs() - 2.5;
        let cylinder = radial.max(0.0).hypot(axial.max(0.0)) + radial.max(axial).min(0.0);

        // The revolved cone has an inclined generatrix and a radius-3 top disc.
        let projection = (r + z).clamp(0.0, 6.0) / 2.0;
        let side = (r - projection).hypot(z - projection);
        let cap = (r - 3.0).max(0.0).hypot(z - 3.0);
        let cone_sign = if (0.0..=3.0).contains(&z) && r <= z {
            -1.0
        } else {
            1.0
        };
        for (profile, reference) in [
            (&sphere, r.hypot(z - 3.0) - 3.0),
            (&flat, cylinder),
            (&drill, side.min(cap) * cone_sign),
        ] {
            let distance = profile.signed_distance(r, z).unwrap();
            near(distance, reference);
            assert_eq!(profile.contains(r, z), distance <= 0.0);
        }
    }
    assert!(matches!(
        sphere.signed_distance(-1.0, 3.0),
        Err(CutterError::InvalidDimension { field, .. }) if field == "r"
    ));
}

#[test]
fn ball_nose_and_cylindrical_flute_match_analytic_distance_and_contains() {
    let (radius, length) = (5.0, 12.0);
    let ball = CutterShape::Ball {
        diameter: 2.0 * radius,
    }
    .profile(length)
    .unwrap();
    let boundary_and_axis = [
        (0.0, 0.0),
        (0.0, radius),
        (radius, radius),
        (0.0, length),
        (radius, length),
        (radius, radius + 1.0),
        (radius + 1.0, length + 1.0),
    ];
    let samples = seeded().take(2048).map(|(a, b)| (a * 8.0, b * 20.0 - 4.0));
    for (r, z) in boundary_and_axis.into_iter().chain(samples) {
        let expected_distance = if z < radius {
            r.hypot(z - radius) - radius
        } else {
            let radial = r - radius;
            let axial = z - length;
            radial.max(0.0).hypot(axial.max(0.0)) + radial.max(axial).min(0.0)
        };
        let expected_contains = (0.0..=length).contains(&z)
            && if z < radius {
                r * r <= z * (2.0 * radius - z)
            } else {
                r <= radius
            };
        near(ball.signed_distance(r, z).unwrap(), expected_distance);
        assert_eq!(ball.contains(r, z), expected_contains, "(r={r}, z={z})");
    }
}

fn undercut() -> Profile {
    Profile::new(vec![
        line((0.0, 0.0), (5.0, 0.0), CUT),
        line((5.0, 0.0), (5.0, 2.0), CUT),
        line((5.0, 2.0), (1.0, 2.0), CUT),
        line((1.0, 2.0), (1.0, 4.0), BODY),
        arc((1.0, 4.0), (3.0, 6.0), (3.0, 4.0), false),
    ])
    .unwrap()
}

#[test]
fn generic_undercut_has_lipschitz_distance_and_exact_inversion() {
    let profile = undercut();
    let inverted = profile.inverted();
    assert_eq!(profile.cutting_z_range(), Some((0.0, 6.0)));
    assert_eq!(inverted.z_range(), (-6.0, 0.0));
    assert_eq!(inverted.inverted(), profile);
    assert_eq!(profile.radius_interval_at(2.0), Some((0.0, 5.0)));
    assert_eq!(profile.radius_at(2.001), Some(1.0));
    assert_eq!(profile.bounding_cylinder(2.0, 4.0).unwrap().r_max, 5.0);
    assert_eq!(profile.bounding_cylinder(2.001, 4.0).unwrap().r_max, 1.0);
    assert_eq!(profile.bounding_cylinder(7.0, 9.0), None);
    assert!(matches!(
        profile.bands()[4],
        Band {
            surface: BandSurface::Torus { outer: false, .. },
            role: CUT,
        }
    ));
    let mut previous = (0.0, 0.0, 0.0);
    for (a, b) in seeded().take(2048) {
        let r = a * 8.0;
        let z = b * 8.0 - 1.0;
        let distance = profile.signed_distance(r, z).unwrap();
        let reflected = inverted.signed_distance(r, -z).unwrap();
        near(reflected, distance);
        if let Some(radius) = profile.radius_at(z) {
            near(inverted.radius_at(-z).unwrap(), radius);
        } else {
            assert_eq!(inverted.radius_at(-z), None);
        }
        let span = (r - previous.0).hypot(z - previous.1);
        assert!((distance - previous.2).abs() <= span + 1e-9);
        previous = (r, z, distance);
    }
    let json = serde_json::to_string(&inverted).unwrap();
    assert_eq!(
        serde_json::from_str::<Profile>(&json).unwrap().inverted(),
        profile
    );
}

#[test]
fn doubled_back_shoulder_uses_the_geometric_boundary_for_distance() {
    let profile = Profile::new(vec![
        line((0.0, 0.0), (4.0, 0.0), CUT),
        line((4.0, 0.0), (4.0, 4.0), CUT),
        line((4.0, 4.0), (1.0, 4.0), CUT),
        line((1.0, 4.0), (4.0, 4.0), BODY),
        line((4.0, 4.0), (4.0, 8.0), BODY),
    ])
    .unwrap();
    near(profile.signed_distance(2.0, 4.0).unwrap(), -2.0);
}

#[test]
fn tolerance_budget_records_arc_sagitta() {
    let profile = undercut();
    let budget = ToleranceBudget::finishing();
    let (points, usage) = profile.to_polyline_with_budget(&budget).unwrap();
    let tolerance = budget.share(ToleranceStage::Tessellation);
    assert_eq!(points, profile.to_polyline(tolerance).unwrap());
    assert!(usage.used(ToleranceStage::Tessellation) > 0.0);
    usage.check(&budget).unwrap();
    assert!(matches!(
        profile.to_polyline(0.0),
        Err(CutterError::InvalidTolerance { .. })
    ));
    assert!(matches!(
        profile.to_polyline(f64::NAN),
        Err(CutterError::InvalidTolerance { .. })
    ));
}
