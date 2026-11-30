#[allow(dead_code)]
mod locate_support;

use std::f64::consts::TAU;

use chipwise_contact::{ContactError, ContactFeature, LocateQuery, Locator};
use chipwise_cutter::{
    BarrelForm, Cutter, CutterShape, Profile, ProfilePoint, ProfileSegment, SegmentRole,
};
use chipwise_geom::glam::DQuat;
use chipwise_geom::tolerance::ToleranceBudget;
use chipwise_geom::{Bvh, TriMesh, Unit3, Vec3};
use locate_support::{cases, mesh};
use rayon::prelude::*;

// Optimize the dot product in the cutter meridian: endpoints of line
// segments, and the radius parallel to the covector on a circular arc.
fn support(profile: &Profile, n: Vec3) -> Vec3 {
    let radial = n.with_z(0.0);
    let x = radial.try_normalize().unwrap_or(Vec3::X);
    let mut best = (f64::NEG_INFINITY, Vec3::ZERO);
    for &segment in profile.segments() {
        let mut submit = |point: ProfilePoint| {
            let q = point.r * x + point.z * Vec3::Z;
            let score = q.dot(n);
            if score > best.0 {
                best = (score, q);
            }
        };
        let a = segment.start();
        let b = segment.end();
        submit(a);
        submit(b);
        if let ProfileSegment::Arc { center, ccw, .. } = segment {
            let angle = |p: ProfilePoint| (p.z - center.z).atan2(p.r - center.r);
            let radius = (a.r - center.r).hypot(a.z - center.z);
            let start = angle(a);
            let end = angle(b);
            let extremum = n.z.atan2(radial.length());
            let direction = if ccw { 1.0 } else { -1.0 };
            let arc_delta = |theta: f64| (direction * (theta - start)).rem_euclid(TAU);
            if arc_delta(extremum) < arc_delta(end) {
                submit(ProfilePoint::new(
                    center.r + radius * extremum.cos(),
                    center.z + radius * extremum.sin(),
                ));
            }
        }
    }
    best.1
}

#[test]
fn every_cutter_matches_directional_support_at_vertices_edges_and_facets() {
    let mut directions = vec![
        Vec3::NEG_Z,
        Vec3::new(0.62, -0.20, 0.75).normalize(),
        Vec3::new(-0.36, -0.83, -0.42).normalize(),
    ];
    for angle in [0.0_f64, 0.73, 2.51, 4.32] {
        directions.push(Vec3::new(angle.cos(), angle.sin(), 0.0));
    }
    let budget = ToleranceBudget::finishing();
    let mut feature_errors = Vec::new();
    for case in cases() {
        for &d in &directions {
            let n = if d == Vec3::NEG_Z {
                Vec3::new(0.47, 0.0, 1.0).normalize()
            } else {
                (-d + 0.237 * Vec3::Z).normalize()
            };
            assert!(n.dot(d) < 0.0);
            let tangent = n.cross(Vec3::Z).normalize();
            let bitangent = n.cross(tangent);
            let t = 1.375;
            let witness = support(case.cutter.profile(), n) + t * d;
            // Every point of each fixture lies on or beyond the support
            // plane. The same unique tool support touches three mesh features.
            for (feature, offsets) in [
                (
                    ContactFeature::Vertex(0),
                    [Vec3::ZERO, n + tangent + bitangent, n - tangent + bitangent],
                ),
                (
                    ContactFeature::Edge([0, 1]),
                    [-2.0 * tangent, 2.0 * tangent, n + bitangent],
                ),
                (
                    ContactFeature::Facet,
                    [
                        2.0 * tangent + bitangent,
                        -2.0 * tangent + bitangent,
                        -2.0 * bitangent,
                    ],
                ),
            ] {
                let specimen = mesh(offsets.map(|v| witness + v).to_vec(), vec![[0, 1, 2]]);
                let bvh = Bvh::new(&specimen);
                let locator = Locator::new(&bvh, &case.cutter, 0.0, &budget).unwrap();
                let query = LocateQuery::new(Vec3::ZERO, Vec3::Z, d, -16.0, 16.0).unwrap();
                let hit = locator.locate(&query).unwrap();
                let context = || format!("{} d={d:?} {feature:?}, got {hit:?}", case.name);
                assert!(hit.touched, "{}", context());
                assert!(
                    (hit.t - t).abs() <= locator.numerical_tolerance(),
                    "{}",
                    context()
                );
                if hit.feature != feature {
                    feature_errors.push(context());
                }
                assert!(hit.cc_point.distance(witness) <= 1e-5, "{}", context());
            }
        }
    }
    assert!(feature_errors.is_empty(), "{:#?}", feature_errors);
}

#[test]
fn horizontal_ball_flat_and_bull_at_a_wall_edge_and_point() {
    let budget = ToleranceBudget::finishing();
    for (shape, z, expected_r) in [
        (CutterShape::Ball { diameter: 6.0 }, 0.6, 1.8),
        (CutterShape::Flat { diameter: 6.0 }, 0.6, 3.0),
        (
            CutterShape::Bull {
                diameter: 6.0,
                corner_radius: 1.0,
            },
            0.6,
            2.0 + 0.84_f64.sqrt(),
        ),
    ] {
        let cutter = Cutter::new(shape, 7.0).unwrap();
        // Ball and bull first touch the highest point of these low test
        // obstacles because their radius increases over the given Z range.
        for (feature, points) in [
            (
                ContactFeature::Vertex(0),
                [
                    Vec3::new(0., 0., z),
                    Vec3::new(-1., -1., z - 0.1),
                    Vec3::new(-1., 1., z - 0.1),
                ],
            ),
            (
                ContactFeature::Edge([0, 1]),
                [
                    Vec3::new(0., -2., z),
                    Vec3::new(0., 2., z),
                    Vec3::new(-1., 0., z - 0.1),
                ],
            ),
            (
                ContactFeature::Edge([0, 1]),
                [
                    Vec3::new(0., -2., z),
                    Vec3::new(0., 2., z),
                    Vec3::new(0., 0., z - 0.1),
                ],
            ),
        ] {
            let specimen = mesh(points.to_vec(), vec![[0, 1, 2]]);
            let bvh = Bvh::new(&specimen);
            let locator = Locator::new(&bvh, &cutter, 0.0, &budget).unwrap();
            let query = LocateQuery::new(Vec3::ZERO, Vec3::Z, Vec3::X, -10.0, 10.0).unwrap();
            let hit = locator.locate(&query).unwrap();
            assert!(
                hit.touched && (hit.t - expected_r).abs() <= 1e-9,
                "{hit:?}, radius {expected_r}"
            );
            if !matches!(cutter.shape(), CutterShape::Flat { .. }) {
                assert_eq!(hit.feature, feature, "{hit:?}");
            }
        }
    }
}

#[test]
fn horizontal_push_against_tall_facets_and_vertical_edges() {
    let budget = ToleranceBudget::finishing();
    for shape in [
        CutterShape::Flat { diameter: 6.0 },
        CutterShape::Ball { diameter: 6.0 },
        CutterShape::Bull {
            diameter: 6.0,
            corner_radius: 1.0,
        },
    ] {
        let cutter = Cutter::new(shape, 7.0).unwrap();
        for azimuth in [0.0_f64, 0.73, 2.51, 4.32] {
            let (sin, cos) = azimuth.sin_cos();
            let d = Vec3::new(cos, sin, 0.0);
            let side = Vec3::Z.cross(d);
            for (points, feature) in [
                // All plane tangencies are inside this one triangle.
                (
                    [
                        -40.0 * side - 20.0 * Vec3::Z,
                        40.0 * side - 20.0 * Vec3::Z,
                        50.0 * Vec3::Z,
                    ],
                    ContactFeature::Facet,
                ),
                // The third point is behind the vertical leading edge.
                (
                    [
                        -20.0 * Vec3::Z,
                        20.0 * Vec3::Z,
                        -10.0 * d + 8.0 * side + 3.0 * Vec3::Z,
                    ],
                    ContactFeature::Edge([0, 1]),
                ),
            ] {
                let wall = mesh(points.to_vec(), vec![[0, 1, 2]]);
                let bvh = Bvh::new(&wall);
                let locator = Locator::new(&bvh, &cutter, 0.0, &budget).unwrap();
                let fibre = locator
                    .locate_push_fibres(
                        &[Vec3::ZERO],
                        Unit3::Z,
                        Unit3::new(d).unwrap(),
                        [-20.0, 20.0],
                    )
                    .unwrap()
                    .pop()
                    .unwrap();
                let hit = fibre.from_max.unwrap();
                let context =
                    || format!("{:?} {azimuth} rad, {feature:?}: {hit:?}", cutter.shape());
                assert!(hit.touched && (hit.t - 3.0).abs() <= 1e-9, "{}", context());
                assert_eq!(hit.feature, feature, "{}", context());
                assert!(hit.cc_point.dot(d).abs() <= 1e-9, "{}", context());
                if feature == ContactFeature::Facet {
                    let reverse = fibre.from_min.unwrap();
                    assert!(
                        reverse.touched && (reverse.t + 3.0).abs() <= 1e-9,
                        "{reverse:?}"
                    );
                    assert_eq!(reverse.feature, ContactFeature::Facet);
                }
            }
        }
    }
}

#[test]
fn undercut_heads_access_wall_and_ceiling_with_upper_surfaces() {
    let budget = ToleranceBudget::finishing();
    for (shape, wall_low, wall_radius, top_at_r2) in [
        (
            CutterShape::Lollipop {
                diameter: 6.0,
                neck_diameter: 2.0,
            },
            4.8,
            2.4,
            3.0 + 5.0_f64.sqrt(),
        ),
        (
            CutterShape::Dovetail {
                diameter: 6.0,
                neck_diameter: 2.0,
                half_angle: std::f64::consts::FRAC_PI_4,
                height: 2.0,
            },
            0.8,
            2.2,
            1.0,
        ),
        (
            CutterShape::TSlot {
                diameter: 6.0,
                width: 1.5,
                neck_diameter: 2.0,
            },
            1.5,
            3.0,
            1.5,
        ),
    ] {
        let cutter = Cutter::new(shape, 7.0).unwrap();
        let wall = mesh(
            vec![
                Vec3::new(0., -3., wall_low),
                Vec3::new(0., 3., wall_low),
                Vec3::new(0., 0., wall_low + 2.),
            ],
            vec![[0, 1, 2]],
        );
        let bvh = Bvh::new(&wall);
        let locator = Locator::new(&bvh, &cutter, 0.0, &budget).unwrap();
        let query = LocateQuery::new(Vec3::ZERO, Vec3::Z, Vec3::X, -10., 10.).unwrap();
        let hit = locator.locate(&query).unwrap();
        assert!(
            hit.touched && (hit.t - wall_radius).abs() <= 1e-9,
            "{:?}: {hit:?}",
            cutter.shape()
        );
        assert_eq!(hit.role, SegmentRole::Cutting);
        assert!((hit.cc_point.z - wall_low).abs() <= 1e-9);

        // The ceiling begins at r=2, so the neck and implicit top cap can
        // pass the edge. Upward projection first touches the upper head.
        let ceiling = mesh(
            vec![
                Vec3::new(2., -3., 10.),
                Vec3::new(2., 3., 10.),
                Vec3::new(6., 0., 10.),
            ],
            vec![[0, 1, 2]],
        );
        let bvh = Bvh::new(&ceiling);
        let locator = Locator::new(&bvh, &cutter, 0.0, &budget).unwrap();
        let query = LocateQuery::new(Vec3::ZERO, Vec3::Z, Vec3::NEG_Z, -20., 20.).unwrap();
        let hit = locator.locate(&query).unwrap();
        assert!(
            hit.touched && (hit.t - (top_at_r2 - 10.0)).abs() <= 1e-9,
            "{:?}: {hit:?}",
            cutter.shape()
        );
        assert_eq!(hit.role, SegmentRole::Cutting);
    }
}

#[test]
fn directional_start_boundary_penetration_and_bounded_miss() {
    let budget = ToleranceBudget::finishing();
    let cutter = Cutter::new(CutterShape::Flat { diameter: 4.0 }, 7.0).unwrap();
    let wall = mesh(
        vec![
            Vec3::new(0., -5., 1.),
            Vec3::new(0., 5., 1.),
            Vec3::new(0., 0., 6.),
        ],
        vec![[0, 1, 2]],
    );
    let bvh = Bvh::new(&wall);
    let locator = Locator::new(&bvh, &cutter, 0.0, &budget).unwrap();
    let query = |low, high| LocateQuery::new(Vec3::ZERO, Vec3::Z, Vec3::X, low, high).unwrap();
    let grazing = locator.locate(&query(-10.0, 2.0)).unwrap();
    assert!(grazing.touched);
    assert_eq!(grazing.t, 2.0);
    assert!(matches!(
        locator.locate(&query(-10.0, 1.9)),
        Err(ContactError::StartInCollision { triangle: 0, .. })
    ));
    let miss = locator.locate(&query(2.1, 10.0)).unwrap();
    assert!(!miss.touched);
    assert_eq!(miss.t, 2.1);
    assert!(locator.locate(&query(2.0, 2.0)).unwrap().touched);
}

#[test]
fn continuous_radial_grazing_and_implicit_top_contact() {
    let budget = ToleranceBudget::finishing();
    let cutter = Cutter::new(CutterShape::Ball { diameter: 6.0 }, 7.0).unwrap();
    let wall = mesh(
        vec![
            Vec3::new(4.0, 3.0, 5.0),
            Vec3::new(-4.0, 3.0, 4.0),
            Vec3::new(-4.0, 3.0, 6.0),
        ],
        vec![[0, 1, 2]],
    );
    let bvh = Bvh::new(&wall);
    let locator = Locator::new(&bvh, &cutter, 0.0, &budget).unwrap();
    for (start, expected) in [(10.0, 4.0), (4.0, 4.0), (3.0, 3.0)] {
        let query = LocateQuery::new(Vec3::ZERO, Vec3::Z, Vec3::X, -10.0, start).unwrap();
        let hit = locator.locate(&query).unwrap();
        assert!(hit.touched && (hit.t - expected).abs() <= 1e-9, "{hit:?}");
    }

    let ceiling = mesh(
        vec![
            Vec3::new(0.0, -1.0, 10.0),
            Vec3::new(1.0, 1.0, 10.0),
            Vec3::new(-1.0, 1.0, 10.0),
        ],
        vec![[0, 1, 2]],
    );
    let bvh = Bvh::new(&ceiling);
    let locator = Locator::new(&bvh, &cutter, 0.0, &budget).unwrap();
    let query = LocateQuery::new(Vec3::ZERO, Vec3::Z, Vec3::NEG_Z, -10.0, 10.0).unwrap();
    let hit = locator.locate(&query).unwrap();
    assert!(hit.touched && (hit.t + 3.0).abs() <= 1e-9, "{hit:?}");
    assert_eq!(hit.role, SegmentRole::NonCutting);
    assert_eq!(hit.band_index, None);
}

struct Random(u64);

impl Random {
    fn sample(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1_u64 << 53) as f64
    }

    fn range(&mut self, min: f64, max: f64) -> f64 {
        min + (max - min) * self.sample()
    }

    fn vector(&mut self, span: f64) -> Vec3 {
        Vec3::new(
            self.range(-span, span),
            self.range(-span, span),
            self.range(-span, span),
        )
    }

    fn axis(&mut self) -> Unit3 {
        loop {
            let v = self.vector(1.0);
            if v.length() < 1.0 && v.length() > 0.1 {
                return Unit3::new(v).unwrap();
            }
        }
    }

    fn from_seed(seed: u64, multiplier: u64) -> Self {
        let mut rng = Self(seed.wrapping_mul(multiplier) | 1);
        for _ in 0..20 {
            rng.sample();
        }
        rng
    }

    fn direction(&mut self) -> Vec3 {
        let z = 2.0 * self.sample() - 1.0;
        let r = (1.0 - z * z).sqrt();
        let (sin, cos) = (TAU * self.sample()).sin_cos();
        Vec3::new(r * cos, r * sin, z)
    }
}

const REFERENCE_ERROR: f64 = 0.001;

struct Reference<'a> {
    profile: &'a Profile,
    direction: Vec3,
    sample: f64,
    unresolved: f64,
}

impl Reference<'_> {
    // The profile's Euclidean signed distance is 1-Lipschitz. For any t
    // in the interval and point in the triangle, the signed distance is
    // bounded below by the sampled distance minus the centroid radius
    // and half travel. Subdivide the larger contributor to that bound.
    fn search(&mut self, points: [Vec3; 3], low: f64, high: f64) {
        if low > high || high <= self.sample + REFERENCE_ERROR {
            return;
        }
        let [a, b, c] = points;
        let mid = low.midpoint(high);
        let centroid = (a + b + c) / 3.0;
        let obstacle_radius = centroid
            .distance(a)
            .max(centroid.distance(b))
            .max(centroid.distance(c));
        let travel = (high - low) * 0.5;
        let p = centroid - mid * self.direction;
        let distance = self.profile.signed_distance(p.x.hypot(p.y), p.z).unwrap();
        if distance > obstacle_radius + travel + 1e-12 {
            return;
        }
        if distance <= 0.0 {
            self.sample = self.sample.max(mid);
        }
        if obstacle_radius + travel < REFERENCE_ERROR / 32.0 {
            self.unresolved = self.unresolved.max(high);
            return;
        }
        if travel > obstacle_radius {
            self.search(points, mid, high);
            self.search(points, low, mid);
        } else {
            let (a, b, c) = if b.distance_squared(c) > a.distance_squared(b)
                && b.distance_squared(c) >= c.distance_squared(a)
            {
                (b, c, a)
            } else if c.distance_squared(a) > a.distance_squared(b) {
                (c, a, b)
            } else {
                (a, b, c)
            };
            let m = a.midpoint(b);
            self.search([a, m, c], low, high);
            self.search([m, b, c], low, high);
        }
    }
}

fn reference(mesh: &TriMesh, profile: &Profile, query: &LocateQuery) -> Option<[f64; 2]> {
    let (x, y) = query.axis.any_orthonormal_pair();
    let project = |p: Vec3| Vec3::new(p.dot(x.get()), p.dot(y.get()), p.dot(query.axis.get()));
    let d = project(query.direction.get()).normalize();
    let tip_bound = [support(profile, -d).dot(d), support(profile, d).dot(d)];
    let mut ref_search = Reference {
        profile,
        direction: d,
        sample: f64::NEG_INFINITY,
        unresolved: f64::NEG_INFINITY,
    };
    for ids in mesh.triangles() {
        let points = ids.map(|i| project(mesh.vertices()[i as usize] - query.guide));
        let [a, b, c] = points.map(|p| p.dot(d));
        let high = query.t_max.min(a.max(b).max(c) - tip_bound[0] + 1e-12);
        let low = query.t_min.max(a.min(b).min(c) - tip_bound[1] - 1e-12);
        ref_search.search(points, low, high);
    }
    if ref_search.sample.is_finite() {
        let upper = (ref_search.sample + REFERENCE_ERROR).max(ref_search.unresolved);
        Some([ref_search.sample, upper])
    } else {
        assert!(
            !ref_search.unresolved.is_finite(),
            "reference could not classify a near-grazing query: {query:?}"
        );
        None
    }
}

fn sampled_penetration(mesh: &TriMesh, profile: &Profile, query: &LocateQuery, t: f64) -> f64 {
    let z_axis = query.axis.get();
    let direction = query.direction.get();
    let mut smallest = 0.0_f64;
    for along in [
        t,
        t + 1e-6,
        t + 0.01,
        t + 0.1,
        t.midpoint(query.t_max),
        query.t_max,
    ] {
        let tip = query.guide + along.min(query.t_max) * direction;
        for ids in mesh.triangles() {
            let [a, b, c] = ids.map(|i| mesh.vertices()[i as usize] - tip);
            const STEPS: u32 = 12;
            for i in 0..=STEPS {
                for j in 0..=STEPS - i {
                    let point =
                        a + ((b - a) * f64::from(i) + (c - a) * f64::from(j)) / f64::from(STEPS);
                    let height = point.dot(z_axis);
                    let radius = (point - height * z_axis).length();
                    smallest = smallest.min(profile.signed_distance(radius, height).unwrap());
                }
            }
        }
    }
    smallest
}

#[test]
fn seeded_independent_directions_agree_with_distance_oracle_and_rotate() {
    let budget = ToleranceBudget::finishing();
    let mut rng = Random(0x4655_4c4c_5350_4845);
    let mut counts = [0; 2];
    for scene in 0..3 {
        let mut triangles = Vec::new();
        let mut points = Vec::new();
        for i in 0..5_u32 {
            let center = rng.vector(3.0);
            for _ in 0..3 {
                points.push(center + rng.vector(1.5));
            }
            triangles.push([3 * i, 3 * i + 1, 3 * i + 2]);
        }
        let original = mesh(points, triangles.clone());
        let bvh = Bvh::new(&original);
        for query_index in 0..8 {
            let u = rng.direction();
            let d = match query_index {
                0 => (u + 1e-7 * rng.direction()).normalize(),
                1 => (-u + 1e-7 * rng.direction()).normalize(),
                _ => rng.direction(),
            };
            let guide = if query_index == 7 {
                // Far enough from the entire line that every cutter misses.
                d.cross(rng.direction()).normalize() * 24.0
            } else {
                rng.vector(if query_index < 6 { 0.75 } else { 7.0 })
            };
            let query = LocateQuery::new(guide, u, d, -22.0, 22.0).unwrap();
            let rotation = DQuat::from_axis_angle(rng.direction(), rng.sample() * TAU);
            let translation = rng.vector(10.0);
            let rotated = mesh(
                original
                    .vertices()
                    .iter()
                    .map(|&p| rotation * p + translation)
                    .collect(),
                triangles.clone(),
            );
            let rotated_bvh = Bvh::new(&rotated);
            let rotated_query = LocateQuery::new(
                rotation * guide + translation,
                rotation * u,
                rotation * d,
                -22.0,
                22.0,
            )
            .unwrap();
            let allowance = if (scene + query_index) % 2 == 0 {
                0.0
            } else {
                0.17
            };
            for case in cases() {
                let locator = Locator::new(&bvh, &case.cutter, allowance, &budget).unwrap();
                let actual = locator.locate(&query).unwrap();
                let profile = case.cutter.profile().offset(allowance).unwrap();
                let expected = reference(&original, &profile, &query);
                let context = || {
                    format!(
                        "{} at {query:?}, got {actual:?}, reference {expected:?}",
                        case.name
                    )
                };
                assert_eq!(actual.touched, expected.is_some(), "{}", context());
                counts[usize::from(actual.touched)] += 1;
                if let Some([low, high]) = expected {
                    let tol = locator.numerical_tolerance();
                    assert!(
                        actual.t >= low - tol && actual.t <= high + tol,
                        "{}",
                        context()
                    );
                    assert!(high - actual.t <= REFERENCE_ERROR + tol, "{}", context());
                    let p = actual.cc_point - actual.tip;
                    let z = p.dot(query.axis.get());
                    let r = (p - z * query.axis.get()).length();
                    // The witness must be on the true profile, independently
                    // of the interval on the translation parameter.
                    assert!(
                        profile.signed_distance(r, z).unwrap().abs() <= tol,
                        "{}",
                        context()
                    );
                    let penetration = sampled_penetration(&original, &profile, &query, actual.t);
                    assert!(
                        penetration >= -tol,
                        "sampled penetration {penetration} mm, {}",
                        context()
                    );
                } else {
                    assert_eq!(actual.t, query.t_min);
                }
                let result = Locator::new(&rotated_bvh, &case.cutter, allowance, &budget)
                    .unwrap()
                    .locate(&rotated_query)
                    .unwrap();
                assert_eq!(actual.touched, result.touched, "{}", context());
                assert!(
                    (actual.t - result.t).abs() <= 1e-9,
                    "{}; rotated {result:?}",
                    context()
                );
            }
        }
    }
    assert!(counts[0] > 12 && counts[1] > 144, "{counts:?}");
}

#[test]
fn directional_batch_and_push_fibres_are_byte_stable() {
    use rayon::ThreadPoolBuilder;

    let wall = mesh(
        vec![
            Vec3::new(0.0, -8.0, -4.0),
            Vec3::new(0.0, 8.0, -4.0),
            Vec3::new(0.0, 0.0, 12.0),
        ],
        vec![[0, 1, 2]],
    );
    let bvh = Bvh::new(&wall);
    let cutter = Cutter::new(
        CutterShape::Bull {
            diameter: 6.0,
            corner_radius: 1.0,
        },
        7.0,
    )
    .unwrap();
    let locator = Locator::new(&bvh, &cutter, 0.1, &ToleranceBudget::finishing()).unwrap();
    let guides: Vec<_> = (0..128)
        .map(|i| Vec3::new(0.0, f64::from(i) * 0.2 - 12.0, 0.0))
        .collect();
    let queries: Vec<_> = guides
        .iter()
        .map(|&guide| {
            LocateQuery::new(guide, Vec3::Z, Vec3::new(1.0, 0.1, 0.25), -9.0, 9.0).unwrap()
        })
        .collect();
    let run = |threads| {
        ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                let batch = locator.locate_batch(&queries);
                for (query, cached) in queries.iter().zip(&batch) {
                    let single = locator.locate(query).unwrap();
                    let cached = cached.as_ref().unwrap();
                    assert_eq!(cached.touched, single.touched);
                    assert_eq!(cached.role, single.role);
                    assert!((cached.t - single.t).abs() <= 1e-10);
                }
                let fibres = locator
                    .locate_push_fibres(&guides, Unit3::Z, Unit3::X, [-9.0, 9.0])
                    .unwrap();
                serde_json::to_vec(&(batch, fibres)).unwrap()
            })
    };
    let serial = run(1);
    assert_eq!(serial, run(2));
    assert_eq!(serial, run(8));
    assert!(matches!(
        locator.locate_push_fibres(&guides, Unit3::Z, Unit3::Z, [-9.0, 9.0]),
        Err(ContactError::InvalidPushDirection { .. })
    ));
}

const REVIEW_MULTIPLIER: u64 = 0x9E37_79B9_7F4A_7C15;
const REVIEW_REGRESSIONS: [u64; 34] = [
    74, 110, 268, 394, 504, 555, 794, 897, 921, 971, 1015, 1060, 1067, 1162, 1223, 1428, 1490,
    1690, 2113, 2335, 2479, 2734, 2898, 2926, 2989, 3049, 3103, 3187, 3461, 3478, 3483, 3678, 3805,
    3919,
];

fn random_shape(rng: &mut Random, kind: u32, diameter: f64) -> CutterShape {
    use CutterShape::*;

    match kind {
        0 => Flat { diameter },
        1 => Ball { diameter },
        2 => Bull {
            diameter,
            corner_radius: diameter * rng.range(0.01, 0.49),
        },
        3 => Drill {
            diameter,
            point_angle: rng.range(0.3, 3.0),
        },
        4 => Chamfer {
            diameter,
            tip_diameter: diameter * rng.range(0.0, 0.9),
            half_angle: rng.range(0.1, 1.4),
        },
        5 => TaperedFlat {
            tip_diameter: diameter,
            half_angle: rng.range(0.01, 0.6),
            length: 15.0,
        },
        6 => TaperedBall {
            ball_diameter: diameter,
            half_angle: rng.range(0.01, 0.6),
            length: 15.0,
        },
        7 => Lollipop {
            diameter,
            neck_diameter: diameter * rng.range(0.1, 0.9),
        },
        8 => Barrel {
            form: BarrelForm::Tangent {
                diameter,
                profile_radius: diameter * rng.range(1.0, 20.0),
                corner_radius: diameter * rng.range(0.0, 0.2),
                crown_height: rng.range(1.0, 8.0),
            },
        },
        9 => Barrel {
            form: BarrelForm::Taper {
                tip_diameter: diameter,
                profile_radius: diameter * rng.range(2.0, 30.0),
                corner_radius: diameter * rng.range(0.0, 0.2),
                half_angle: rng.range(0.05, 0.6),
            },
        },
        10 => Barrel {
            form: BarrelForm::Lens {
                diameter,
                profile_radius: diameter * rng.range(0.6, 5.0),
                corner_radius: diameter * rng.range(0.0, 0.1),
            },
        },
        11 => Dovetail {
            diameter,
            neck_diameter: diameter * 0.4,
            half_angle: rng.range(0.1, 0.8),
            height: diameter * 0.1,
        },
        12 => TSlot {
            diameter,
            width: rng.range(0.3, 3.0),
            neck_diameter: diameter * rng.range(0.1, 0.9),
        },
        _ => {
            let scale = diameter / 6.0;
            let p = |r, z| ProfilePoint::new(r * scale, z * scale);
            let bottom = p(0.5, 0.0);
            let knee = p(1.3, 1.6);
            Generic(
                Profile::new(vec![
                    ProfileSegment::Line {
                        start: p(0.0, 0.0),
                        end: bottom,
                        role: SegmentRole::Cutting,
                    },
                    ProfileSegment::Arc {
                        start: bottom,
                        end: knee,
                        center: p(2.5, 0.0),
                        ccw: false,
                        role: SegmentRole::Cutting,
                    },
                    ProfileSegment::Line {
                        start: knee,
                        end: p(1.3, rng.range(4.0, 12.0)),
                        role: SegmentRole::NonCutting,
                    },
                ])
                .unwrap(),
            )
        }
    }
}

fn review_cutter(rng: &mut Random) -> Option<Cutter> {
    if rng.sample() < 0.1 {
        let fixed = cases();
        let index = (rng.sample() * fixed.len() as f64) as usize;
        return Some(fixed[index].cutter.clone());
    }
    let diameter = rng.range(0.5, 12.0);
    let kind = (rng.sample() * 13.0) as u32;
    Cutter::new(random_shape(rng, kind, diameter), 14.5).ok()
}

fn soup(rng: &mut Random) -> (TriMesh, Vec3) {
    let scale = [0.02, 0.5, 3.0, 20.0][(rng.sample() * 4.0) as usize];
    let offset = if rng.sample() < 0.2 {
        rng.vector(5000.0)
    } else {
        Vec3::ZERO
    };
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for i in 0..8_u32 {
        let center = rng.vector(5.0);
        let alignment = rng.sample();
        for _ in 0..3 {
            let mut p = center + rng.vector(scale);
            if alignment < 0.15 {
                p.z = center.z;
            } else if alignment < 0.3 {
                p.x = center.x;
            }
            vertices.push(offset + p);
        }
        triangles.push([3 * i, 3 * i + 1, 3 * i + 2]);
    }
    (mesh(vertices, triangles), offset)
}

fn mesh_samples(mesh: &TriMesh, steps: u32) -> Vec<Vec3> {
    let mut samples = Vec::new();
    for triangle in mesh.triangles() {
        let [a, b, c] = triangle.map(|i| mesh.vertices()[i as usize]);
        for i in 0..=steps {
            for j in 0..=steps - i {
                let u = f64::from(i) / f64::from(steps);
                let v = f64::from(j) / f64::from(steps);
                samples.push(a + (b - a) * u + (c - a) * v);
            }
        }
    }
    samples
}

fn verify_cast(
    cutter: &Cutter,
    bvh: &Bvh<'_>,
    samples: &[Vec3],
    query: LocateQuery,
    allowance: f64,
    travel_steps: u32,
) -> Result<usize, String> {
    let locator = Locator::new(bvh, cutter, allowance, &ToleranceBudget::finishing())
        .map_err(|error| error.to_string())?;
    let hit = match locator.locate(&query) {
        Ok(hit) => hit,
        Err(ContactError::StartInCollision { .. }) => return Ok(2),
        Err(error) => return Err(error.to_string()),
    };
    let profile = cutter.profile().offset(allowance).unwrap();
    let axis = query.axis.get().normalize();
    let direction = query.direction.get().normalize();
    let profile_coords = |point: Vec3, t: f64| {
        let relative = point - (query.guide + t * direction);
        let z = relative.dot(axis);
        ((relative - z * axis).length_squared(), z)
    };
    let eps = locator.numerical_tolerance() + 1e-8;
    if hit.touched {
        let (r2, z) = profile_coords(hit.cc_point, hit.t);
        let error = profile.signed_distance(r2.sqrt(), z).unwrap().abs();
        let mesh_error = bvh.closest_point(hit.cc_point, 1e9).unwrap().distance;
        if error > eps || mesh_error > 1e-8 {
            return Err(format!(
                "witness error {error} mm, mesh distance {mesh_error} mm, {hit:?}"
            ));
        }
    }
    let (z_min, z_max) = profile.z_range();
    let r2_max = profile.max_radius().powi(2);
    let remaining = query.t_max - hit.t;
    let travel = [0.0, 0.001, 0.01, 0.1]
        .into_iter()
        .chain((1..=travel_steps).map(|i| remaining * f64::from(i) / f64::from(travel_steps)));
    for delta in travel.filter(|&delta| delta <= remaining) {
        for &point in samples {
            let (r2, z) = profile_coords(point, hit.t + delta);
            if z > z_min && z < z_max && r2 < r2_max {
                let distance = profile.signed_distance(r2.sqrt(), z).unwrap();
                if distance < -eps {
                    return Err(format!(
                        "signed distance {distance} mm at +{delta} mm, {hit:?}"
                    ));
                }
            }
        }
    }
    Ok(usize::from(hit.touched))
}

#[test]
fn reviewer_directional_regressions() {
    // Keep the generator sequence stable so each number identifies the
    // actual mesh, tool parameters, allowance, and cast from the review.
    let failures: Vec<_> = REVIEW_REGRESSIONS
        .par_iter()
        .flat_map_iter(|&seed| {
            let mut rng = Random::from_seed(seed, REVIEW_MULTIPLIER);
            let (mesh, offset) = soup(&mut rng);
            let bvh = Bvh::new(&mesh);
            let samples = mesh_samples(&mesh, 36);
            let mut failures = Vec::new();
            for _ in 0..4 {
                let Some(cutter) = review_cutter(&mut rng) else {
                    continue;
                };
                let allowance = if rng.sample() < 0.5 {
                    0.0
                } else {
                    rng.range(0.0, 1.0)
                };
                let axis = match (rng.sample() * 6.0) as u32 {
                    0 => Unit3::Z,
                    1 => Unit3::NEG_Z,
                    _ => rng.axis(),
                };
                let u = axis.get().normalize();
                let d = match (rng.sample() * 7.0) as u32 {
                    0 => Unit3::new(u + rng.vector(1e-6)).unwrap(),
                    1 => Unit3::new(-u + rng.vector(1e-5)).unwrap(),
                    2 => Unit3::new(-u).unwrap(),
                    3 => Unit3::new(u.cross(rng.axis().get())).unwrap(),
                    4 => Unit3::new(u.cross(rng.axis().get()).normalize() + rng.vector(1e-7))
                        .unwrap(),
                    _ => rng.axis(),
                };
                let hi = [80.0, 80.0, 10.0, 3.0][(rng.sample() * 4.0) as usize];
                let guide = offset + rng.vector(6.0) - u * rng.range(0.0, 10.0);
                let query = LocateQuery {
                    direction: d,
                    ..LocateQuery::axial(guide, axis, -80.0, hi)
                };
                if let Err(error) = verify_cast(&cutter, &bvh, &samples, query, allowance, 40) {
                    failures.push(format!(
                        "seed {seed}, {:?}, allowance {allowance}, {query:?}: {error}",
                        cutter.shape()
                    ));
                }
            }
            failures
        })
        .collect();
    assert!(
        failures.is_empty(),
        "{}",
        failures.join(
            "
"
        )
    );
}

#[test]
fn all_shape_random_parameter_directional_fuzz() {
    let cases: Vec<_> = (1..=224_u64)
        .into_par_iter()
        .map(|seed| {
            let mut rng = Random::from_seed(seed, 0xD134_2543_DE82_EF95);
            let (mesh, offset) = soup(&mut rng);
            let bvh = Bvh::new(&mesh);
            let samples = mesh_samples(&mesh, 16);
            let mut counts = [0; 3];
            let mut errors = Vec::new();
            for j in 0..4 {
                let kind = ((seed * 4 + j) % 14) as u32;
                let cutter = (0..128)
                    .find_map(|_| {
                        let diameter = rng.range(0.5, 12.0);
                        let shape = if kind == 11 {
                            let neck_diameter = diameter * rng.range(0.2, 0.85);
                            let half_angle = rng.range(0.27, 0.8);
                            CutterShape::Dovetail {
                                diameter,
                                neck_diameter,
                                half_angle,
                                height: (diameter - neck_diameter) / (2.0 * half_angle.tan()),
                            }
                        } else {
                            random_shape(&mut rng, kind, diameter)
                        };
                        Cutter::new(shape, 14.5).ok()
                    })
                    .unwrap_or_else(|| panic!("seed {seed}, kind {kind} produced no valid cutter"));
                let allowance = if j % 2 == 0 { 0.0 } else { rng.range(0.0, 0.8) };
                let axis = rng.axis();
                let u = axis.get();
                let transverse = u.cross(rng.axis().get()).normalize();
                let epsilon = 10.0_f64.powf(rng.range(-9.0, -6.0));
                let sign = if rng.sample() < 0.5 { -1.0 } else { 1.0 };
                let direction = match (seed + j) % 7 {
                    0 => transverse + sign * epsilon * u,
                    1 => transverse,
                    2 => u + epsilon * transverse,
                    3 => -u + epsilon * transverse,
                    4 => -u,
                    _ => rng.direction(),
                };
                let hi = [80.0, 80.0, 10.0, 3.0][j as usize];
                let guide = offset + rng.vector(6.0) - u * rng.range(0.0, 10.0);
                let query = LocateQuery::new(guide, u, direction, -80.0, hi).unwrap();
                match verify_cast(&cutter, &bvh, &samples, query, allowance, 24) {
                    Ok(phase) => counts[phase] += 1,
                    Err(error) => errors.push(format!(
                        "seed {seed}, draw {j}, {:?}, allowance {allowance}, {query:?}: {error}",
                        cutter.shape()
                    )),
                }
            }
            (counts, errors)
        })
        .collect();
    let counts = cases
        .iter()
        .map(|case| case.0)
        .fold([0; 3], |a, b| [a[0] + b[0], a[1] + b[1], a[2] + b[2]]);
    let failures: Vec<_> = cases.into_iter().flat_map(|case| case.1).collect();
    assert!(
        failures.is_empty(),
        "{}",
        failures.join(
            "
"
        )
    );
    assert!(counts.into_iter().all(|count| count > 50), "{counts:?}");
    println!("896 parametrized casts (misses, touches, start collisions): {counts:?}");
}

#[test]
fn nearly_axial_inner_arc_rim_at_a_large_part_offset() {
    // Two nearby samples from the rotating-axis guide probe. The inner
    // taper and adjoining radius meet at a shared rim. World-coordinate
    // broad-phase padding would give an unnecessarily loose travel bound.
    let mut rng = Random::from_seed(237, 0xA076_1D64_78BD_642F);
    let (mesh, _) = soup(&mut rng);
    let cutter = review_cutter(&mut rng).unwrap();
    assert!(matches!(cutter.shape(), CutterShape::Generic(_)));
    let bvh = Bvh::new(&mesh);
    let samples = mesh_samples(&mesh, 12);
    let direction = Vec3::new(
        -0.5227064578908562,
        -0.33798044641353153,
        -0.7826539316462319,
    );
    for (guide, axis) in [
        (
            Vec3::new(-3861.6026370249683, -636.5619619608732, -3780.7988162155493),
            Vec3::new(
                -0.5080733640352504,
                -0.3468936392521562,
                -0.7883693676217379,
            ),
        ),
        (
            Vec3::new(-3861.6037525426254, -636.5627103290727, -3780.798368187255),
            Vec3::new(
                -0.5080693209601366,
                -0.3468960725141972,
                -0.7883709025410125,
            ),
        ),
    ] {
        let query = LocateQuery::new(guide, axis, direction, -90.0, 90.0).unwrap();
        assert_eq!(
            verify_cast(&cutter, &bvh, &samples, query, 0.0, 12).unwrap(),
            1
        );
    }
}
