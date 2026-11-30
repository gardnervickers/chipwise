use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, FRAC_PI_6, PI};

use chipwise_cutter::{
    Band, BandSurface, BarrelForm, Cutter, CutterError, CutterShape, Profile, ProfilePoint,
    ProfileSegment, SegmentRole,
};
use chipwise_geom::tolerance::{ToleranceBudget, ToleranceStage};

use BandSurface::{Cone, Cylinder, Disc, Sphere, Torus};
use SegmentRole::{Cutting, NonCutting};

struct ShapeCase {
    shape: CutterShape,
    flute: f64,
    max_radius: f64,
    surfaces: Vec<BandSurface>,
}

fn cases() -> Vec<ShapeCase> {
    let tangent_ball_radius = 3.0_f64.sqrt();
    let slope = 1.0 / tangent_ball_radius;
    let generic = Profile::new(vec![
        ProfileSegment::Line {
            start: ProfilePoint::new(0.0, 0.0),
            end: ProfilePoint::new(1.0, 1.0),
            role: Cutting,
        },
        ProfileSegment::Line {
            start: ProfilePoint::new(1.0, 1.0),
            end: ProfilePoint::new(2.0, 3.0),
            role: NonCutting,
        },
    ])
    .unwrap();
    vec![
        ShapeCase {
            shape: CutterShape::Flat { diameter: 6.0 },
            flute: 9.0,
            max_radius: 3.0,
            surfaces: vec![disc(0.0, 0.0, 3.0), cylinder(0.0, 9.0, 3.0)],
        },
        ShapeCase {
            shape: CutterShape::Ball { diameter: 6.0 },
            flute: 9.0,
            max_radius: 3.0,
            surfaces: vec![sphere(0.0, 3.0, 3.0, 3.0), cylinder(3.0, 9.0, 3.0)],
        },
        ShapeCase {
            shape: CutterShape::Bull {
                diameter: 8.0,
                corner_radius: 1.0,
            },
            flute: 9.0,
            max_radius: 4.0,
            surfaces: vec![
                disc(0.0, 0.0, 3.0),
                torus(0.0, 1.0, 3.0, 1.0, 1.0),
                cylinder(1.0, 9.0, 4.0),
            ],
        },
        ShapeCase {
            shape: CutterShape::Drill {
                diameter: 6.0,
                point_angle: FRAC_PI_2,
            },
            flute: 9.0,
            max_radius: 3.0,
            surfaces: vec![cone(0.0, 3.0, 0.0, 3.0), cylinder(3.0, 9.0, 3.0)],
        },
        ShapeCase {
            shape: CutterShape::Chamfer {
                diameter: 8.0,
                tip_diameter: 2.0,
                half_angle: FRAC_PI_4,
            },
            flute: 9.0,
            max_radius: 4.0,
            surfaces: vec![
                disc(0.0, 0.0, 1.0),
                cone(0.0, 3.0, 1.0, 4.0),
                cylinder(3.0, 9.0, 4.0),
            ],
        },
        ShapeCase {
            shape: CutterShape::TaperedFlat {
                tip_diameter: 2.0,
                half_angle: 0.5_f64.atan(),
                length: 6.0,
            },
            flute: 3.0,
            max_radius: 4.0,
            surfaces: vec![
                disc(0.0, 0.0, 1.0),
                cone(0.0, 3.0, 1.0, 2.5),
                cone(3.0, 6.0, 2.5, 4.0),
            ],
        },
        ShapeCase {
            shape: CutterShape::TaperedBall {
                ball_diameter: 4.0,
                half_angle: FRAC_PI_6,
                length: 5.0,
            },
            flute: 4.0,
            max_radius: tangent_ball_radius + 4.0 * slope,
            surfaces: vec![
                sphere(0.0, 1.0, 2.0, 2.0),
                cone(
                    1.0,
                    4.0,
                    tangent_ball_radius,
                    tangent_ball_radius + 3.0 * slope,
                ),
                cone(
                    4.0,
                    5.0,
                    tangent_ball_radius + 3.0 * slope,
                    tangent_ball_radius + 4.0 * slope,
                ),
            ],
        },
        ShapeCase {
            shape: CutterShape::TaperedBall {
                ball_diameter: 4.0,
                half_angle: FRAC_PI_6,
                length: 5.0,
            },
            flute: 0.25,
            max_radius: tangent_ball_radius + 4.0 * slope,
            surfaces: vec![
                sphere(0.0, 0.25, 2.0, 2.0),
                sphere(0.25, 1.0, 2.0, 2.0),
                cone(
                    1.0,
                    5.0,
                    tangent_ball_radius,
                    tangent_ball_radius + 4.0 * slope,
                ),
            ],
        },
        ShapeCase {
            shape: CutterShape::Lollipop {
                diameter: 10.0,
                neck_diameter: 6.0,
            },
            flute: 11.0,
            max_radius: 5.0,
            surfaces: vec![sphere(0.0, 9.0, 5.0, 5.0), cylinder(9.0, 11.0, 3.0)],
        },
        ShapeCase {
            shape: CutterShape::Barrel {
                form: BarrelForm::Tangent {
                    diameter: 6.0,
                    profile_radius: 5.0,
                    corner_radius: 1.0,
                    crown_height: 3.4,
                },
            },
            flute: 6.4,
            max_radius: 3.0,
            surfaces: vec![
                disc(0.0, 0.0, 1.2),
                torus(0.0, 0.4, 1.2, 1.0, 1.0),
                torus(0.4, 6.4, -2.0, 3.4, 5.0),
            ],
        },
        ShapeCase {
            shape: CutterShape::Barrel {
                form: BarrelForm::Taper {
                    tip_diameter: 3.0,
                    profile_radius: 10.0,
                    corner_radius: 1.0,
                    half_angle: 0.75_f64.atan(),
                },
            },
            flute: 2.2,
            max_radius: 4.1,
            surfaces: vec![
                disc(0.0, 0.0, 1.5),
                torus(0.0, 0.2, 1.5, 1.0, 1.0),
                torus(0.2, 2.2, -3.9, 8.2, 10.0),
            ],
        },
        ShapeCase {
            shape: CutterShape::Barrel {
                form: BarrelForm::Lens {
                    diameter: 6.8,
                    profile_radius: 5.0,
                    corner_radius: 1.0,
                },
            },
            flute: 7.0,
            max_radius: 3.4,
            surfaces: vec![
                sphere(0.0, 1.0, 5.0, 5.0),
                torus(1.0, 1.8, 2.4, 1.8, 1.0),
                cylinder(1.8, 7.0, 3.4),
            ],
        },
        ShapeCase {
            shape: CutterShape::Dovetail {
                diameter: 10.0,
                neck_diameter: 4.0,
                half_angle: FRAC_PI_4,
                height: 3.0,
            },
            flute: 5.0,
            max_radius: 5.0,
            surfaces: vec![
                disc(0.0, 0.0, 5.0),
                cone(0.0, 3.0, 5.0, 2.0),
                cylinder(3.0, 5.0, 2.0),
            ],
        },
        ShapeCase {
            shape: CutterShape::TSlot {
                diameter: 10.0,
                width: 2.0,
                neck_diameter: 4.0,
            },
            flute: 5.0,
            max_radius: 5.0,
            surfaces: vec![
                disc(0.0, 0.0, 5.0),
                cylinder(0.0, 2.0, 5.0),
                disc(2.0, 2.0, 5.0),
                cylinder(2.0, 5.0, 2.0),
            ],
        },
        ShapeCase {
            shape: CutterShape::Generic(generic),
            flute: 1.0,
            max_radius: 2.0,
            surfaces: vec![cone(0.0, 1.0, 0.0, 1.0), cone(1.0, 3.0, 1.0, 2.0)],
        },
    ]
}

#[test]
fn named_shapes_match_analytic_bands_radius_and_volume() {
    for ShapeCase {
        shape,
        flute,
        max_radius,
        surfaces,
    } in cases()
    {
        let profile = build(&shape, flute);
        let bands = profile.bands();
        assert_eq!(bands.len(), surfaces.len(), "{shape:?}");
        for (band, expected) in bands.iter().zip(&surfaces) {
            assert_band(&shape, band, *expected);
        }

        let top = axial_range(*surfaces.last().unwrap()).1;
        close(profile.z_range().0, 0.0, &shape);
        close(profile.z_range().1, top, &shape);
        close(profile.max_radius(), max_radius, &shape);
        close(
            profile.volume(),
            surfaces.iter().copied().map(volume).sum(),
            &shape,
        );
        for step in 0..=4_096 {
            let upper = profile.z_range().1;
            let z = upper * f64::from(step) / 4_096.0;
            let expected = surfaces
                .iter()
                .copied()
                .filter(|surface| {
                    let (low, high) = axial_range(*surface);
                    low - 1e-12 <= z && z <= high + 1e-12
                })
                .map(|surface| radius(surface, z))
                .fold(0.0, f64::max);
            close(profile.radius_at(z).unwrap(), expected, &shape);
        }
        assert_eq!(profile.radius_at(-1e-10), None, "{shape:?}");
        assert_eq!(
            profile.radius_at(profile.z_range().1 + 1e-10),
            None,
            "{shape:?}"
        );
        if matches!(shape, CutterShape::TSlot { .. }) {
            assert_eq!(profile.radius_at(2.0), Some(5.0));
            assert_eq!(profile.radius_at(2.0 + 1e-10), Some(2.0));
        }
    }
}

#[test]
fn curved_forms_obey_the_tessellation_budget() {
    let budget = ToleranceBudget::finishing();
    let tolerance = budget.share(ToleranceStage::Tessellation);
    for ShapeCase {
        shape,
        flute,
        surfaces,
        ..
    } in cases()
    {
        if !surfaces
            .iter()
            .any(|s| matches!(s, Sphere { .. } | Torus { .. }))
        {
            continue;
        }
        let profile = build(&shape, flute);
        let (points, usage) = profile.to_polyline_with_budget(&budget).unwrap();
        assert!(usage.used(ToleranceStage::Tessellation) <= tolerance);
        for (band, surface) in profile.bands().iter().zip(surfaces) {
            if !matches!(surface, Sphere { .. } | Torus { .. }) {
                continue;
            }
            let (low, high) = axial_range(band.surface);
            for pair in points
                .windows(2)
                .filter(|pair| pair[0].z >= low && pair[1].z <= high && pair[0].z < pair[1].z)
            {
                for step in 1..16 {
                    let z = pair[0].z + (pair[1].z - pair[0].z) * f64::from(step) / 16.0;
                    let p = ProfilePoint::new(radius(surface, z), z);
                    let deviation = chord_distance(p, pair[0], pair[1]);
                    assert!(
                        deviation <= tolerance + 1e-12,
                        "{shape:?}: {deviation} at {z}"
                    );
                }
            }
        }
    }
}

#[test]
fn all_named_shape_bounds_cover_seeded_samples() {
    let mut state = 0x7832_5783_3932_baf4_u64;
    for ShapeCase {
        shape,
        flute,
        surfaces,
        ..
    } in cases()
    {
        let profile = build(&shape, flute);
        let all_bands = profile.bounding_cylinders();
        let (low, high) = profile.z_range();
        for (band, surface) in all_bands.into_iter().zip(surfaces) {
            for _ in 0..500 {
                let z = band.z_low + (band.z_high - band.z_low) * random_fraction(&mut state);
                assert!(
                    radius(surface, z) <= band.r_max + 1e-9,
                    "{shape:?}: {band:?}, z={z}"
                );
                let z_first = low + (high - low) * random_fraction(&mut state);
                let z_last = low + (high - low) * random_fraction(&mut state);
                let range = (z_first.min(z_last), z_first.max(z_last));
                let bounds = profile.bounding_cylinder(range.0, range.1).unwrap();
                let z_middle = range.0 + (range.1 - range.0) * random_fraction(&mut state);
                assert!(profile.radius_at(z_middle).unwrap() <= bounds.r_max + 1e-9);
            }
        }
    }
}

#[test]
fn offsets_match_source_distance_and_containment_for_all_shapes() {
    let undercut = {
        let point = ProfilePoint::new;
        let line = |start, end, role| ProfileSegment::Line { start, end, role };
        Profile::new(vec![
            line(point(0.0, 0.0), point(5.0, 0.0), Cutting),
            line(point(5.0, 0.0), point(5.0, 2.0), Cutting),
            line(point(5.0, 2.0), point(1.0, 2.0), Cutting),
            line(point(1.0, 2.0), point(1.0, 4.0), NonCutting),
            ProfileSegment::Arc {
                start: point(1.0, 4.0),
                end: point(3.0, 6.0),
                center: point(3.0, 4.0),
                ccw: false,
                role: NonCutting,
            },
        ])
        .unwrap()
    };
    let shapes = cases()
        .into_iter()
        .map(|case| (case.shape, case.flute))
        .chain([(CutterShape::Generic(undercut), 2.0)]);
    let mut state = 0x739a_371a_e30d_9025;
    for (shape, flute) in shapes {
        let profile = build(&shape, flute);
        let reflected = profile.inverted();
        for (inverted, source) in [(false, &profile), (true, &reflected)] {
            for allowance in [0.05, 0.5, 1.5, 4.0] {
                let case = || format!("{shape:?}, inverted={inverted}, allowance={allowance}");
                let offset = source
                    .offset(allowance)
                    .unwrap_or_else(|error| panic!("{}: {error:?}", case()));
                let (z_low, z_high) = source.z_range();
                let r_high = source.max_radius() + allowance + 1.0;
                let check = |r: f64, z: f64| {
                    let exterior = source.signed_distance(r, z).unwrap() - allowance;
                    assert_eq!(
                        offset.contains(r, z),
                        exterior <= 0.0,
                        "{} at (r={r:.12}, z={z:.12}): expected signed clearance {exterior:.12}",
                        case()
                    );
                    if exterior > 0.0 {
                        let distance = offset.signed_distance(r, z).unwrap();
                        assert!(
                            (distance - exterior).abs() <= 1e-9,
                            "{} at (r={r:.12}, z={z:.12}): got {distance:.12}, expected {exterior:.12}",
                            case()
                        );
                    }
                };

                let padding = allowance + 1.0;
                for _ in 0..4096 {
                    check(
                        r_high * random_fraction(&mut state),
                        (z_high - z_low + 2.0 * padding) * random_fraction(&mut state) + z_low
                            - padding,
                    );
                }

                // Find the radial threshold from the source distance alone.
                // Probe both sides to cover the thin bands that broad samples miss.
                for _ in 0..128 {
                    let z = (z_high - z_low + 2.0 * allowance) * random_fraction(&mut state)
                        + z_low
                        - allowance;
                    let (mut lo, mut hi) = (0.0_f64, r_high);
                    for _ in 0..40 {
                        let r = lo.midpoint(hi);
                        if source.signed_distance(r, z).unwrap() <= allowance {
                            lo = r;
                        } else {
                            hi = r;
                        }
                    }
                    check((lo - 1e-7).max(0.0), z);
                    check(hi + 1e-7, z);
                }
            }
        }
    }
}

#[test]
fn segment_roles_define_cutting_range_independently_of_envelope_length() {
    for ShapeCase { shape, flute, .. } in cases() {
        let end = match shape {
            CutterShape::Lollipop { .. } => 9.0,
            CutterShape::Dovetail { .. } => 3.0,
            CutterShape::TSlot { .. } => 2.0,
            _ => flute,
        };
        let profile = build(&shape, flute);
        let (start, end_actual) = profile.cutting_z_range().unwrap();
        close(start, 0.0, &shape);
        close(end_actual, end, &shape);
        for band in profile.bands() {
            let (low, high) = axial_range(band.surface);
            assert_eq!(
                band.role,
                if low >= end && high > end {
                    NonCutting
                } else {
                    Cutting
                },
                "{shape:?} at {low}..{high}"
            );
        }
    }
}

#[test]
fn cutter_and_shape_serialization_preserve_geometry_and_validate_input() {
    for ShapeCase { shape, flute, .. } in cases() {
        let json = serde_json::to_string(&shape).unwrap();
        assert_eq!(serde_json::from_str::<CutterShape>(&json).unwrap(), shape);
        let cutter = Cutter::new(shape, flute).unwrap();
        let json = serde_json::to_string(&cutter).unwrap();
        assert_eq!(serde_json::from_str::<Cutter>(&json).unwrap(), cutter);
    }
    assert!(
        serde_json::from_str::<Cutter>(
            r#"{"shape":{"kind":"ball","geometry":{"diameter":6.0}},"flute_length":2}"#
        )
        .is_err()
    );
}

#[test]
fn invalid_dimensions_name_the_machinist_input() {
    let invalid_cases = [
        (CutterShape::Flat { diameter: 0.0 }, 1.0, "diameter"),
        (CutterShape::Ball { diameter: f64::NAN }, 2.0, "diameter"),
        (CutterShape::Ball { diameter: 6.0 }, 2.0, "flute_length"),
        (
            CutterShape::Bull {
                diameter: 6.0,
                corner_radius: 4.0,
            },
            8.0,
            "corner_radius",
        ),
        (
            CutterShape::Drill {
                diameter: 6.0,
                point_angle: PI + 0.01,
            },
            8.0,
            "point_angle",
        ),
        (
            CutterShape::Chamfer {
                diameter: 6.0,
                tip_diameter: 7.0,
                half_angle: FRAC_PI_4,
            },
            8.0,
            "tip_diameter",
        ),
        (
            CutterShape::TaperedFlat {
                tip_diameter: 2.0,
                half_angle: FRAC_PI_2,
                length: 8.0,
            },
            8.0,
            "half_angle",
        ),
        (
            CutterShape::TaperedBall {
                ball_diameter: 6.0,
                half_angle: FRAC_PI_6,
                length: 1.0,
            },
            0.5,
            "length",
        ),
        (
            CutterShape::Lollipop {
                diameter: 6.0,
                neck_diameter: 6.0,
            },
            8.0,
            "neck_diameter",
        ),
        (
            CutterShape::Dovetail {
                diameter: 8.0,
                neck_diameter: 4.0,
                half_angle: FRAC_PI_4,
                height: 3.0,
            },
            8.0,
            "height",
        ),
        (
            CutterShape::TSlot {
                diameter: 8.0,
                neck_diameter: 4.0,
                width: -3.0,
            },
            8.0,
            "width",
        ),
        (
            CutterShape::Barrel {
                form: BarrelForm::Tangent {
                    diameter: 6.0,
                    profile_radius: 5.0,
                    corner_radius: 1.0,
                    crown_height: 6.0,
                },
            },
            7.0,
            "crown_height",
        ),
        (
            CutterShape::Barrel {
                form: BarrelForm::Taper {
                    tip_diameter: 3.0,
                    profile_radius: 2.0,
                    corner_radius: 0.0,
                    half_angle: FRAC_PI_6,
                },
            },
            2.0,
            "flute_length",
        ),
        (
            CutterShape::Barrel {
                form: BarrelForm::Lens {
                    diameter: 6.0,
                    profile_radius: 2.0,
                    corner_radius: 1.0,
                },
            },
            7.0,
            "profile_radius",
        ),
    ];
    for (shape, flute, expected_field) in invalid_cases {
        let result = Cutter::new(shape, flute);
        assert!(
            matches!(result, Err(CutterError::InvalidDimension { field, .. }) if field == expected_field)
        );
    }
}

#[test]
fn limiting_shapes_reduce_to_their_simpler_forms() {
    let flat = build(&CutterShape::Flat { diameter: 6.0 }, 8.0);
    let ball = build(&CutterShape::Ball { diameter: 6.0 }, 8.0);
    assert_eq!(
        build(
            &CutterShape::Bull {
                diameter: 6.0,
                corner_radius: 0.0
            },
            8.0
        ),
        flat
    );
    assert_eq!(
        build(
            &CutterShape::Drill {
                diameter: 6.0,
                point_angle: PI
            },
            8.0
        ),
        flat
    );
    assert_eq!(
        build(
            &CutterShape::Bull {
                diameter: 6.0,
                corner_radius: 3.0
            },
            8.0
        ),
        ball
    );
    assert_eq!(
        build(
            &CutterShape::TaperedBall {
                ball_diameter: 6.0,
                half_angle: 0.0,
                length: 8.0
            },
            8.0
        ),
        ball
    );
    assert_eq!(
        build(
            &CutterShape::Barrel {
                form: BarrelForm::Lens {
                    diameter: 6.0,
                    profile_radius: 3.0,
                    corner_radius: 0.5
                },
            },
            8.0
        ),
        ball
    );
}

fn build(shape: &CutterShape, flute_length: f64) -> Profile {
    shape
        .profile(flute_length)
        .unwrap_or_else(|error| panic!("{shape:?}: {error}"))
}

fn disc(z: f64, r_inner: f64, r_outer: f64) -> BandSurface {
    Disc {
        z,
        r_inner,
        r_outer,
    }
}

fn cylinder(z_low: f64, z_high: f64, r: f64) -> BandSurface {
    Cylinder { z_low, z_high, r }
}

fn cone(z_low: f64, z_high: f64, r_low: f64, r_high: f64) -> BandSurface {
    Cone {
        z_low,
        z_high,
        r_low,
        r_high,
    }
}

fn sphere(z_low: f64, z_high: f64, center_z: f64, radius: f64) -> BandSurface {
    Sphere {
        center_z,
        radius,
        z_low,
        z_high,
    }
}

fn torus(z_low: f64, z_high: f64, center_r: f64, center_z: f64, radius: f64) -> BandSurface {
    Torus {
        center_r,
        center_z,
        radius,
        z_low,
        z_high,
        outer: true,
    }
}

fn axial_range(surface: BandSurface) -> (f64, f64) {
    match surface {
        Disc { z, .. } => (z, z),
        Cylinder { z_low, z_high, .. }
        | Cone { z_low, z_high, .. }
        | Sphere { z_low, z_high, .. }
        | Torus { z_low, z_high, .. } => (z_low, z_high),
    }
}

fn radius(surface: BandSurface, z: f64) -> f64 {
    match surface {
        Disc { r_outer, .. } => r_outer,
        Cylinder { r, .. } => r,
        Cone {
            z_low,
            z_high,
            r_low,
            r_high,
        } => r_low + (r_high - r_low) * (z - z_low) / (z_high - z_low),
        Sphere {
            center_z, radius, ..
        } => (radius.powi(2) - (z - center_z).powi(2)).max(0.0).sqrt(),
        Torus {
            center_r,
            center_z,
            radius,
            ..
        } => center_r + (radius.powi(2) - (z - center_z).powi(2)).max(0.0).sqrt(),
    }
}

fn volume(surface: BandSurface) -> f64 {
    let (low, high) = axial_range(surface);
    match surface {
        Disc { .. } => 0.0,
        Cylinder { r, .. } => PI * (high - low) * r * r,
        Cone { r_low, r_high, .. } => {
            PI * (high - low) * (r_low * r_low + r_low * r_high + r_high * r_high) / 3.0
        }
        Sphere {
            center_z, radius, ..
        } => {
            let integral = |z: f64| radius * radius * z - z.powi(3) / 3.0;
            PI * (integral(high - center_z) - integral(low - center_z))
        }
        Torus {
            center_r,
            center_z,
            radius,
            ..
        } => {
            let integral = |z: f64| {
                let chord = (radius * radius - z * z).max(0.0).sqrt();
                (center_r * center_r + radius * radius) * z - z.powi(3) / 3.0
                    + center_r
                        * (z * chord + radius * radius * (z / radius).clamp(-1.0, 1.0).asin())
            };
            PI * (integral(high - center_z) - integral(low - center_z))
        }
    }
}

fn assert_band(shape: &CutterShape, band: &Band, expected: BandSurface) {
    assert_eq!(
        std::mem::discriminant(&band.surface),
        std::mem::discriminant(&expected),
        "{shape:?}"
    );
    let (low, high) = axial_range(expected);
    let (actual_low, actual_high) = axial_range(band.surface);
    close(actual_low, low, shape);
    close(actual_high, high, shape);
    match (band.surface, expected) {
        (
            Disc {
                r_inner: actual, ..
            },
            Disc { r_inner, .. },
        ) => close(actual, r_inner, shape),
        (
            Sphere {
                center_z: z,
                radius: r,
                ..
            },
            Sphere {
                center_z, radius, ..
            },
        ) => {
            close(z, center_z, shape);
            close(r, radius, shape);
        }
        (
            Torus {
                center_r: x,
                center_z: z,
                radius: r,
                outer,
                ..
            },
            Torus {
                center_r,
                center_z,
                radius,
                ..
            },
        ) => {
            assert!(outer, "{shape:?}");
            close(x, center_r, shape);
            close(z, center_z, shape);
            close(r, radius, shape);
        }
        _ => {}
    }
    close(radius(band.surface, low), radius(expected, low), shape);
    close(radius(band.surface, high), radius(expected, high), shape);
}

fn chord_distance(point: ProfilePoint, a: ProfilePoint, b: ProfilePoint) -> f64 {
    let (dr, dz) = (b.r - a.r, b.z - a.z);
    let (tr, tz) = (point.r - a.r, point.z - a.z);
    let t = ((tr * dr + tz * dz) / (dr * dr + dz * dz)).clamp(0.0, 1.0);
    (tr - t * dr).hypot(tz - t * dz)
}

fn close(actual: f64, expected: f64, shape: &CutterShape) {
    assert!(
        (actual - expected).abs() <= 1e-9,
        "{shape:?}: got {actual:.15}, expected {expected:.15}"
    );
}

fn random_fraction(state: &mut u64) -> f64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1);
    (*state >> 11) as f64 / (1_u64 << 53) as f64
}
