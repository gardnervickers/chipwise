//! Independent axial oracle using adaptive barycentric samples of the mesh.

mod locate_support;

use std::f64::consts::{PI, TAU};
use std::io::Read;

use chipwise_contact::{LocateGrid, LocateQuery, Locator};
use chipwise_cutter::{Cutter, CutterShape, Profile, ProfileSegment};
use chipwise_geom::glam::DQuat;
use chipwise_geom::tolerance::{ToleranceBudget, ToleranceStage};
use chipwise_geom::{Bvh, Point3, TriMesh, Unit3, Vec2, Vec3};
use flate2::read::GzDecoder;
use locate_support::{cases, mesh};
use serde::Deserialize;

const REFERENCE_ERROR: f64 = 0.001;
const BISECTION_ERROR: f64 = 0.000_01;
const TARGET_ERROR: f64 = 1e-6;

struct Random(u64);

impl Random {
    fn sample(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1_u64 << 53) as f64
    }

    fn vec(&mut self, radius: f64) -> Vec3 {
        Vec3::new(self.sample(), self.sample(), self.sample()) * (2.0 * radius)
            - Vec3::splat(radius)
    }

    // Uniform in solid angle over the whole sphere.
    fn axis(&mut self) -> Unit3 {
        let z = 2.0 * self.sample() - 1.0;
        let (sin, cos) = (self.sample() * TAU).sin_cos();
        let r = (1.0 - z * z).sqrt();
        Unit3::new(Vec3::new(r * cos, r * sin, z)).unwrap()
    }
}

struct SliceOracle<'a> {
    profile: &'a Profile,
    boundaries: Vec<(f64, f64)>,
}

impl<'a> SliceOracle<'a> {
    fn new(profile: &'a Profile) -> Self {
        let mut heights = vec![profile.z_range().0];
        for segment in profile.segments() {
            // A circular branch can change radial monotonicity only here.
            if let ProfileSegment::Arc {
                start, end, center, ..
            } = *segment
                && start.z < center.z
                && center.z < end.z
            {
                heights.push(center.z);
            }
            heights.push(segment.end().z);
        }
        heights.dedup();
        let boundaries = heights
            .into_iter()
            .map(|z| (z, profile.radius_at(z).unwrap()))
            .collect();
        Self {
            profile,
            boundaries,
        }
    }

    // Bracket the lowest occupied height at radius r with slow scalar
    // bisection. The profile begins inside a filled disc at every z.
    // Between adjacent critical heights a meridian has no radial extrema.
    // A radial shoulder at an endpoint is included by radius_at.
    fn bottom(&self, r: f64) -> Option<(f64, f64)> {
        if r <= self.boundaries[0].1 {
            let low = self.boundaries[0].0;
            return Some((low, low));
        }
        for pair in self.boundaries.windows(2) {
            let [(mut low, _), (mut high, radius)] = [pair[0], pair[1]];
            if r > radius {
                continue;
            }
            while high - low > BISECTION_ERROR {
                let mid = (low + high) * 0.5;
                if self.profile.radius_at(mid).unwrap() >= r {
                    high = mid;
                } else {
                    low = mid;
                }
            }
            return Some((low, high));
        }
        None
    }
}

#[derive(Clone, Copy)]
struct ProjectedTriangle {
    points: [Vec3; 3],
    min: Vec3,
    max: Vec3,
}

struct ProjectedMesh {
    chart: [Vec3; 3],
    triangles: Vec<ProjectedTriangle>,
}

impl ProjectedMesh {
    fn new(mesh: &TriMesh, axis: Unit3) -> Self {
        let (x, y) = axis.any_orthonormal_pair();
        let chart = [x.get(), y.get(), axis.get().normalize()];
        let vertices: Vec<_> = mesh.vertices().iter().map(|&p| project(chart, p)).collect();
        let triangles = mesh
            .triangles()
            .iter()
            .map(|indices| {
                let points @ [a, b, c] = indices.map(|i| vertices[i as usize]);
                ProjectedTriangle {
                    points,
                    min: a.min(b).min(c),
                    max: a.max(b).max(c),
                }
            })
            .collect();
        Self { chart, triangles }
    }

    // Scan the whole mesh independently of the production candidate query.
    fn check(
        &self,
        query: LocateQuery,
        cutter: &Cutter,
        allowance: f64,
        locator: &Locator<'_>,
    ) -> bool {
        let actual = locator.locate(&query).unwrap();
        let profile = cutter.profile().offset(allowance).unwrap();
        let slices = SliceOracle::new(&profile);
        let origin = project(self.chart, query.guide);
        let radius = profile.max_radius();
        // Visiting likely top triangles first improves pruning without
        // changing the global upper bound or the selected answer.
        let mut candidates: Vec<_> = self
            .triangles
            .iter()
            .filter(|triangle| {
                let delta = (triangle.min - origin).max(origin - triangle.max);
                delta.x.max(delta.y) <= radius
            })
            .collect();
        candidates.sort_by(|a, b| b.max.z.total_cmp(&a.max.z));
        let mut sampler = Sampler {
            cutter: &slices,
            placed_t: actual.t,
            best: f64::NEG_INFINITY,
            min_signed_distance: f64::INFINITY,
        };
        for triangle in candidates {
            sampler.sample(triangle.points.map(|point| point - origin));
        }
        let expected_t = sampler.best;
        let context = || {
            format!(
                "shape {:?}, allowance {allowance}, {query:?}",
                cutter.shape()
            )
        };
        assert!(
            expected_t <= query.t_max - REFERENCE_ERROR,
            "reference sweep must start clear: {}",
            context(),
        );
        let expected_contact = expected_t >= query.t_min;
        assert_eq!(actual.touched, expected_contact, "{}", context());
        if expected_contact {
            // Every triangle was sampled to a certified upper bound of
            // expected_t + REFERENCE_ERROR. If raising the placed tip by that
            // difference clears the mesh, that shift also bounds negative
            // signed distance everywhere on the mesh.
            assert!(
                expected_t - TARGET_ERROR <= actual.t
                    && actual.t <= expected_t + REFERENCE_ERROR + TARGET_ERROR,
                "reference sample {expected_t}, actual {actual:?}, {}",
                context(),
            );
            let allowed = ToleranceBudget::finishing().share(ToleranceStage::Contact);
            assert!(expected_t + REFERENCE_ERROR - actual.t <= allowed);
            assert!(sampler.min_signed_distance >= -allowed, "{}", context());
            let relative = project(self.chart, actual.cc_point - actual.tip);
            assert!(
                profile
                    .signed_distance(relative.truncate().length(), relative.z)
                    .unwrap()
                    .abs()
                    <= TARGET_ERROR + 1e-8,
                "reported contact is off the surface: {actual:?}, {}",
                context(),
            );
        } else {
            assert_eq!(actual.t, query.t_min);
        }
        expected_contact
    }

    // A ball end's lower hemisphere reaches each radius before its
    // cylindrical flank. Locate the same first contact by intersecting
    // the moving complete sphere with each triangle independently.
    fn ball_drop(&self, guide: Point3, radius: f64) -> Option<f64> {
        let origin = project(self.chart, guide);
        let radius_squared = radius * radius;
        let roundoff = 16.0 * f64::EPSILON * radius_squared;
        let mut best = None;
        for triangle in &self.triangles {
            let delta = (triangle.min - origin).max(origin - triangle.max);
            let upper_z = triangle.max.z - origin.z;
            if delta.x.max(delta.y) > radius || best.is_some_and(|tip| upper_z <= tip) {
                continue;
            }
            let triangle = triangle.points.map(|point| point - origin);
            let nearest = closest_to_axis(triangle);
            if nearest.truncate().length_squared() > radius_squared + roundoff {
                continue;
            }
            // The distance to a convex triangle is convex along the
            // line. The nearest projected witness is already in the
            // contact interval, so bisection finds its upper endpoint
            // even when the interval is only one tangent point.
            let mut low = nearest.z;
            let mut high = upper_z + radius + 1.0;
            while high - low > TARGET_ERROR / 16.0 {
                let center_z = low.midpoint(high);
                if point_triangle_distance_squared(Vec3::Z * center_z, triangle)
                    <= radius_squared + roundoff
                {
                    low = center_z;
                } else {
                    high = center_z;
                }
            }
            let tip = high - radius;
            best = Some(best.map_or(tip, |old| tip.max(old)));
        }
        best
    }
}

fn project(chart: [Vec3; 3], point: Vec3) -> Vec3 {
    Vec3::new(
        chart[0].dot(point),
        chart[1].dot(point),
        chart[2].dot(point),
    )
}

struct Sampler<'a> {
    cutter: &'a SliceOracle<'a>,
    placed_t: f64,
    best: f64,
    min_signed_distance: f64,
}

impl Sampler<'_> {
    fn sample(&mut self, triangle: [Vec3; 3]) {
        let [a, b, c] = triangle;
        let max_z = a.z.max(b.z).max(c.z);
        if max_z - self.cutter.boundaries[0].0 <= self.best + REFERENCE_ERROR {
            return;
        }
        let nearest = closest_to_axis(triangle);
        let Some((lowest, _)) = self.cutter.bottom(nearest.truncate().length()) else {
            return;
        };
        // Because every axial slice is a filled disc, bottom(r) is
        // nondecreasing. Use the independent nearest-axis and max-Z
        // witnesses to bound every possible point in this subtriangle,
        // including thinner intersections than a uniform lattice can see.
        let upper = max_z - lowest;
        if upper <= self.best + REFERENCE_ERROR {
            return;
        }
        for point in [a, b, c, nearest, (a + b + c) / 3.0] {
            let r = point.truncate().length();
            if let Some((_, highest)) = self.cutter.bottom(r) {
                self.best = self.best.max(point.z - highest);
                let signed = self
                    .cutter
                    .profile
                    .signed_distance(r, point.z - self.placed_t)
                    .unwrap();
                self.min_signed_distance = self.min_signed_distance.min(signed);
            }
        }
        if upper > self.best + REFERENCE_ERROR {
            let ab = a.midpoint(b);
            let bc = b.midpoint(c);
            let ca = c.midpoint(a);
            let mut children = [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]];
            let sorted_z = |points: &[Vec3; 3]| points[0].z.max(points[1].z).max(points[2].z);
            children.sort_by(|a, b| sorted_z(b).total_cmp(&sorted_z(a)));
            for child in children {
                self.sample(child);
            }
        }
    }
}

fn closest_to_axis(points @ [a, b, c]: [Vec3; 3]) -> Vec3 {
    let origin = -a.truncate();
    let ab = (b - a).truncate();
    let ac = (c - a).truncate();
    let area = ab.perp_dot(ac);
    if area != 0.0 {
        let u = origin.perp_dot(ac) / area;
        let v = ab.perp_dot(origin) / area;
        if u >= 0.0 && v >= 0.0 && u + v <= 1.0 {
            return Vec3::new(0.0, 0.0, a.z + u * (b - a).z + v * (c - a).z);
        }
    }
    let mut nearest = points[0];
    for (from, to) in [(a, b), (b, c), (c, a)] {
        let edge = (to - from).truncate();
        let length = edge.length_squared();
        if length > 0.0 {
            let fraction = (-from.truncate().dot(edge) / length).clamp(0.0, 1.0);
            let candidate = from.lerp(to, fraction);
            if candidate.truncate().length_squared() < nearest.truncate().length_squared() {
                nearest = candidate;
            }
        }
    }
    nearest
}

fn point_triangle_distance_squared(point: Vec3, [a, b, c]: [Vec3; 3]) -> f64 {
    let normal = (b - a).cross(c - a);
    let normal_sq = normal.length_squared();
    if normal_sq > 0.0 {
        let along = (point - a).dot(normal) / normal_sq;
        let projection = point - normal * along;
        if [(a, b), (b, c), (c, a)]
            .into_iter()
            .all(|(from, to)| (to - from).cross(projection - from).dot(normal) >= 0.0)
        {
            return along * along * normal_sq;
        }
    }
    [(a, b), (b, c), (c, a)]
        .into_iter()
        .map(|(from, to)| {
            let edge = to - from;
            let length_sq = edge.length_squared();
            let fraction = if length_sq == 0.0 {
                0.0
            } else {
                ((point - from).dot(edge) / length_sq).clamp(0.0, 1.0)
            };
            point.distance_squared(from + fraction * edge)
        })
        .fold(f64::INFINITY, f64::min)
}

fn triangle_soup(random: &mut Random) -> TriMesh {
    let mut triangles = Vec::new();
    let mut vertices = Vec::new();
    for i in 0..12_u32 {
        let center = random.vec(4.0);
        vertices.extend((0..3).map(|_| center + random.vec(1.5)));
        triangles.push([3 * i, 3 * i + 1, 3 * i + 2]);
    }
    mesh(vertices, triangles)
}

fn height_field(random: &mut Random) -> TriMesh {
    let mut triangles = Vec::new();
    let mut vertices = Vec::new();
    const SIDE: u32 = 5;
    for y in 0..SIDE {
        for x in 0..SIDE {
            vertices.push(Vec3::new(
                (f64::from(x) - 2.0) * 1.7,
                (f64::from(y) - 2.0) * 1.7,
                random.sample() * 2.2 - 1.1,
            ));
            if x + 1 < SIDE && y + 1 < SIDE {
                let i = y * SIDE + x;
                triangles.push([i, i + 1, i + SIDE + 1]);
                triangles.push([i, i + SIDE + 1, i + SIDE]);
            }
        }
    }
    mesh(vertices, triangles)
}

fn revolution(radius_z: &[(f64, f64)]) -> TriMesh {
    const SIDE: u32 = 12;
    let mut triangles = Vec::new();
    let mut vertices = Vec::new();
    for (level, &(r, z)) in radius_z.iter().enumerate() {
        for j in 0..SIDE {
            let (sin, cos) = (TAU * f64::from(j) / f64::from(SIDE)).sin_cos();
            vertices.push(Vec3::new(r * cos, r * sin, z));
            if level > 0 {
                let i = level as u32 * SIDE + j;
                let next = level as u32 * SIDE + (j + 1) % SIDE;
                triangles.push([i - SIDE, next - SIDE, next]);
                triangles.push([i - SIDE, next, i]);
            }
        }
    }
    mesh(vertices, triangles)
}

#[test]
fn all_cutters_match_independent_samples_at_seeded_axes_and_rotate_invariantly() {
    let mut random = Random(0x5750_3130_6178_6961);
    let rings: Vec<_> = (0..=6)
        .map(|i| {
            let alpha = PI * f64::from(i) / 6.0;
            (2.75 * alpha.sin(), -2.75 * alpha.cos())
        })
        .collect();
    let cases = cases();
    // Analytic point references check the slice oracle separately from the solver.
    for case in &cases {
        assert!((case.support)(0.0).abs() <= case.tolerance, "{}", case.name);
        let slices = SliceOracle::new(case.cutter.profile());
        for &r in &case.radii {
            if let Some((low, high)) = slices.bottom(r) {
                let height = (case.height)(r);
                assert!(
                    height >= low - 1e-9 && height <= high + 1e-9,
                    "{}",
                    case.name
                );
            }
        }
    }
    let specimens = [
        triangle_soup(&mut random),
        height_field(&mut random),
        revolution(&rings),
        revolution(&[(0.0, -2.5), (2.25, -2.5), (2.25, 2.5), (0.0, 2.5)]),
    ];
    let budget = ToleranceBudget::finishing();
    let mut total_contacts = 0;
    let mut total_queries = 0;
    for specimen in &specimens {
        let bvh = Bvh::new(specimen);
        for i in 0..8 {
            let axis = random.axis();
            // Center probes for every mesh guarantee hits. The offset probes
            // cover near misses, gains at rims, and distant empty lines.
            let guide = random.vec(if i < 4 { 1.5 } else { 6.0 });
            let query = LocateQuery::axial(guide, axis, -30.0, 30.0);
            let projected = ProjectedMesh::new(specimen, axis);
            let rotation = DQuat::from_axis_angle(random.axis().get(), random.sample() * TAU);
            let move_by = random.vec(11.0);
            let rotated = mesh(
                specimen
                    .vertices()
                    .iter()
                    .map(|&p| rotation * p + move_by)
                    .collect(),
                specimen.triangles().to_vec(),
            );
            let rotated_bvh = Bvh::new(&rotated);
            let rotated_query = LocateQuery::axial(
                rotation * guide + move_by,
                Unit3::new(rotation * axis.get()).unwrap(),
                query.t_min,
                query.t_max,
            );
            let allowance = if i % 2 == 0 { 0.0 } else { 0.12 };
            for case in &cases {
                let cutter = &case.cutter;
                let locator = Locator::new(&bvh, cutter, allowance, &budget).unwrap();
                total_contacts += usize::from(projected.check(query, cutter, allowance, &locator));
                total_queries += 1;
                let contact = locator.locate(&query).unwrap();
                let rotated_contact = Locator::new(&rotated_bvh, cutter, allowance, &budget)
                    .unwrap()
                    .locate(&rotated_query)
                    .unwrap();
                assert_eq!(contact.touched, rotated_contact.touched);
                assert!(
                    (contact.t - rotated_contact.t).abs() <= 1e-9,
                    "{} at {query:?}: {contact:?} vs rotated {rotated_contact:?}",
                    case.name,
                );
            }
        }
    }
    assert!(total_contacts > total_queries / 2);
    assert!(total_contacts < total_queries);
    println!("{total_contacts} contacts in {total_queries} seeded locate queries");
}

#[derive(Deserialize)]
struct MoldGrid {
    origin: Point3,
    nx: usize,
    ny: usize,
    step: f64,
}

fn decode<T: serde::de::DeserializeOwned>(gzip: &[u8]) -> T {
    let mut json = Vec::new();
    GzDecoder::new(gzip).read_to_end(&mut json).unwrap();
    serde_json::from_slice(&json).unwrap()
}

#[test]
fn tilted_mold_agrees_with_an_independent_ball_distance_oracle() {
    let specimen: TriMesh = decode(include_bytes!(
        "../../chipwise-geom/tests/fixtures/mesh/mold.json.gz"
    ));
    let grid: MoldGrid = decode(include_bytes!("fixtures/locate/camlib-ball-mold.json.gz"));
    let center = specimen.bounds().center();
    let budget = ToleranceBudget::finishing();
    let bvh = Bvh::new(&specimen);
    let cutter = Cutter::new(CutterShape::Ball { diameter: 6.0 }, 12.0).unwrap();
    let locator = Locator::new(&bvh, &cutter, 0.0, &budget).unwrap();
    let mut random = Random(0x6d6f_6c64_5750_3130);
    for (about, radians) in [
        (Vec3::X, 20.0_f64.to_radians()),
        (Vec3::new(2.0, 3.0, 0.0).normalize(), 45.0_f64.to_radians()),
        (Vec3::X, PI),
    ] {
        let rotation = DQuat::from_axis_angle(about, radians);
        let axis = if radians == PI {
            Unit3::NEG_Z
        } else {
            Unit3::new(rotation * Vec3::Z).unwrap()
        };
        let x = rotation * Vec3::X;
        let y = axis.get().cross(x);
        let guide = center + x * (grid.origin.x - center.x) + y * (grid.origin.y - center.y);
        let projected = ProjectedMesh::new(&specimen, axis);
        let queries = LocateGrid {
            origin: guide,
            axis,
            x_dir: Unit3::new(x).unwrap(),
            nx: grid.nx,
            ny: grid.ny,
            step: grid.step,
            t_min: -110.0,
            t_max: 110.0,
        };
        let contacts: Vec<_> = locator
            .locate_grid(&queries)
            .unwrap()
            .into_iter()
            .map(Result::unwrap)
            .collect();
        for contact in &contacts {
            if contact.touched {
                let relative = project(projected.chart, contact.cc_point - contact.tip);
                let signed = cutter
                    .profile()
                    .signed_distance(relative.truncate().length(), relative.z)
                    .unwrap();
                assert!(signed.abs() <= TARGET_ERROR, "{contact:?}");
                let ball_center = contact.tip + axis.get() * 3.0;
                assert!(
                    bvh.closest_point(ball_center, 3.0 - TARGET_ERROR).is_none(),
                    "ball nose penetrates on the full tilted grid at {contact:?}",
                );
            } else {
                assert_eq!(contact.t, queries.t_min);
            }
        }
        let mut indices: Vec<_> = (0..contacts.len()).collect();
        for i in 0..24 {
            let offset = (random.sample() * (indices.len() - i) as f64) as usize;
            indices.swap(i, i + offset);
        }
        let mut hits = 0;
        let mut max_error: f64 = 0.0;
        for &i in &indices[..24] {
            let planar = Vec2::new((i % grid.nx) as f64, (i / grid.nx) as f64) * grid.step;
            let probe = guide + x * planar.x + y * planar.y;
            let expected = projected.ball_drop(probe, 3.0);
            let actual = contacts[i];
            assert_eq!(expected.is_some(), actual.touched, "{probe:?}, {actual:?}");
            if let Some(tip) = expected {
                hits += 1;
                max_error = max_error.max((actual.t - tip).abs());
                // The oracle steps down only until its upper bracket is
                // within TARGET_ERROR. The tool-tip underestimate thus
                // also limits any penetration depth of the placed ball.
                assert!(
                    (actual.t - tip).abs() <= TARGET_ERROR,
                    "{probe:?}: {actual:?} vs {tip}"
                );
            } else {
                assert_eq!(actual.t, queries.t_min);
            }
        }
        assert!(hits >= 10, "tilt {radians}, {hits} hits");
        println!(
            "mold tilt {:.0}°: {hits}/24 contacts, max |dt| {max_error:.3e} mm",
            radians.to_degrees(),
        );
    }
}
