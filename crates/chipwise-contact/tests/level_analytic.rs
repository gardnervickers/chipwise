//! Independent analytic and pose-query oracles for WP-11 levels.

#[path = "../src/clearance/test_support/mod.rs"]
mod clearance_support;

use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI, TAU};

use chipwise_contact::level::{
    CylinderLevel, FibreDirection, LevelChart, LevelContact, LevelLoop, LevelOptions, LevelResult,
    PlanarLevel, build_level,
};
use chipwise_contact::{gouge, gouge_batch};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::glam::DQuat;
use chipwise_geom::plane2d::Containment;
use chipwise_geom::tolerance::{ToleranceBudget, ToleranceStage};
use chipwise_geom::{
    Aabb2, Bvh, Chart, FaceId, FaceInfo, MeshBuildOptions, Part, Point2, Point3, Rigid,
    SurfaceHint, TriMesh, Vec3,
};
use clearance_support::{box_mesh, part};
use rayon::prelude::*;

const BUDGET: ToleranceBudget = ToleranceBudget::finishing();
const OPTIONS: LevelOptions = LevelOptions {
    initial_spacing: 0.55,
    min_feature: 0.50,
};

fn indexed(points: Vec<Point3>, triangles: Vec<[u32; 3]>) -> TriMesh {
    let face = FaceId(0);
    let tags = vec![face; triangles.len()];
    let mesh = TriMesh::new(
        points,
        triangles,
        tags,
        vec![FaceInfo {
            id: face,
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap();
    assert!(mesh.is_closed());
    mesh
}

fn cone(apex: f64, slope: f64, n: u32) -> TriMesh {
    let mut points: Vec<_> = (0..n)
        .map(|i| {
            let (sin, cos) = (TAU * f64::from(i) / f64::from(n)).sin_cos();
            apex * slope * Point3::new(cos, sin, 0.0)
        })
        .collect();
    points.extend([Point3::Z * apex, Point3::ZERO]);
    let triangles = (0..n)
        .flat_map(|i| {
            let next = (i + 1) % n;
            [[i, next, n], [next, i, n + 1]]
        })
        .collect();
    indexed(points, triangles)
}

fn sphere(center: Point3, radius: f64, n: u32) -> TriMesh {
    let latitudes = n / 2;
    let mut points = vec![center - radius * Point3::Z];
    for j in 1..latitudes {
        let phi = PI * f64::from(j) / f64::from(latitudes) - FRAC_PI_2;
        let (sin_phi, cos_phi) = phi.sin_cos();
        for i in 0..n {
            let (sin, cos) = (TAU * f64::from(i) / f64::from(n)).sin_cos();
            points.push(center + radius * Point3::new(cos * cos_phi, sin * cos_phi, sin_phi));
        }
    }
    let north = points.len() as u32;
    points.push(center + radius * Point3::Z);
    let ring = |j: u32, i: u32| 1 + (j - 1) * n + i % n;
    let mut triangles = Vec::new();
    for i in 0..n {
        triangles.push([0, ring(1, i + 1), ring(1, i)]);
        for j in 1..latitudes - 1 {
            let [a, b, c, d] = [
                ring(j, i),
                ring(j, i + 1),
                ring(j + 1, i + 1),
                ring(j + 1, i),
            ];
            triangles.extend([[a, b, c], [a, c, d]]);
        }
        triangles.push([ring(latitudes - 1, i), ring(latitudes - 1, i + 1), north]);
    }
    indexed(points, triangles)
}

fn radial_pin(n: u32) -> TriMesh {
    let mut points = Vec::new();
    for y in [1.0, 4.25] {
        for i in 0..n {
            let (sin, cos) = (TAU * f64::from(i) / f64::from(n)).sin_cos();
            // The radial basis X/-Z has outward normal +Y.
            points.push(Point3::new(0.8 * cos, y, -0.8 * sin));
        }
    }
    points.extend([Point3::Y, 4.25 * Point3::Y]);
    let mut triangles = Vec::new();
    for i in 0..n {
        let j = (i + 1) % n;
        triangles.extend([
            [i, j, j + n],
            [i, j + n, i + n],
            [j, i, 2 * n],
            [i + n, j + n, 2 * n + 1],
        ]);
    }
    indexed(points, triangles)
}

#[derive(Clone, Copy, Debug)]
enum Shape {
    Flat,
    Ball,
    Bull,
    Drill,
}

impl Shape {
    fn cutter(self) -> Cutter {
        let shape = match self {
            Self::Flat => CutterShape::Flat { diameter: 2.0 },
            Self::Ball => CutterShape::Ball { diameter: 2.0 },
            Self::Bull => CutterShape::Bull {
                diameter: 2.0,
                corner_radius: 0.25,
            },
            Self::Drill => CutterShape::Drill {
                diameter: 2.0,
                point_angle: FRAC_PI_2,
            },
        };
        Cutter::new(shape, 2.7).unwrap()
    }

    fn cone_radius(self, base_at_tip: f64, slope: f64) -> f64 {
        // Maximize cutter radius(z) - slope*z. On a circular corner the
        // supporting unit normal is (1,-slope) / hypot(1,slope). The drill
        // flank has slope 1 until its outside radius, and 0 after it.
        let circle_support = slope.hypot(1.0) - slope;
        base_at_tip
            + match self {
                Self::Flat => 1.0,
                Self::Ball => circle_support,
                Self::Bull => 0.75 + 0.25 * circle_support,
                Self::Drill => 1.0 - slope,
            }
    }

    fn sphere_radius(self, part_radius: f64, height: f64) -> f64 {
        match self {
            Self::Flat => (part_radius.powi(2) - height.powi(2)).sqrt() + 1.0,
            // A plane through both axes gives a circle-to-circle tangent.
            Self::Ball => ((part_radius + 1.0).powi(2) - (height + 1.0).powi(2)).sqrt(),
            Self::Bull => 0.75 + ((part_radius + 0.25).powi(2) - (height + 0.25).powi(2)).sqrt(),
            Self::Drill => {
                // At the stationary point, the part radius and height are
                // equal. Clip to the drill tip/rim; its shank never wins.
                let z = (part_radius * FRAC_1_SQRT_2 - height).clamp(0.0, 1.0);
                (part_radius.powi(2) - (height + z).powi(2)).sqrt() + z
            }
        }
    }
}

fn square(half_width: f64) -> Aabb2 {
    Aabb2 {
        min: Point2::splat(-half_width),
        max: Point2::splat(half_width),
    }
}

fn strip(half_width: f64, period: f64) -> Aabb2 {
    Aabb2 {
        min: Point2::new(-half_width, 0.0),
        max: Point2::new(half_width, period),
    }
}

#[track_caller]
fn level(chart: &impl LevelChart, domain: Aabb2) -> LevelResult {
    let result = build_level(chart, domain, &OPTIONS, &BUDGET).unwrap();
    assert_eq!(result.stats.loop_count, result.loops.len());
    assert!(
        result.stats.max_chord_deviation <= BUDGET.share(ToleranceStage::Contact),
        "{:?}",
        result.stats
    );
    assert!(
        result.unresolved.is_empty(),
        "{} unresolved spots; first: {:?}",
        result.unresolved.len(),
        result.unresolved.first(),
    );
    result
}

fn signed_area(points: &[Point2]) -> f64 {
    points.windows(2).map(|p| p[0].perp_dot(p[1])).sum::<f64>() * 0.5
}

fn check_lift(chart: &impl LevelChart, boundary: &LevelLoop, period: f64) {
    let start = boundary.chart[0];
    let end = *boundary.chart.last().unwrap();
    let offset = Point2::Y * f64::from(boundary.winding) * period;
    assert_eq!(start + offset, end);
    assert_eq!(boundary.tips.points().len(), boundary.chart.len());
    assert_eq!(boundary.axes.len(), boundary.chart.len());
    for ((xy, tip), axis) in boundary
        .chart
        .iter()
        .zip(boundary.tips.points())
        .zip(&boundary.axes)
    {
        let pose = chart.pose(*xy).unwrap();
        assert!(pose.tip.distance(*tip) <= 1e-11);
        assert!(pose.axis.get().distance(axis.get()) <= 1e-11);
    }
    assert_eq!(
        boundary.tips.points().first(),
        boundary.tips.points().last()
    );
    assert_eq!(boundary.axes.first(), boundary.axes.last());
}

fn radial_error(points: &[Point2], expected: f64) -> f64 {
    points
        .windows(2)
        .flat_map(|p| [p[0], p[0].lerp(p[1], 0.5)])
        .map(|p| (p.length() - expected).abs())
        .fold(0.0, f64::max)
}

fn distance_to_segment(p: Point2, start: Point2, end: Point2) -> f64 {
    let delta = end - start;
    let t = (p - start).dot(delta) / delta.length_squared();
    p.distance(start + t.clamp(0.0, 1.0) * delta)
}

fn rotation_error(original: &[Point2], tilted: &[Point2]) -> f64 {
    let max_deviation = |source: &[Point2], target: &[Point2]| {
        let polar_angle = |p: Point2| p.y.atan2(p.x);
        // All four cutters and both parts in this test are convex. Sorting
        // by azimuth lets each comparison look up the bracketing chord.
        let mut ordered: Vec<_> = target[..target.len() - 1]
            .iter()
            .map(|&p| (polar_angle(p), p))
            .collect();
        ordered.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        source
            .iter()
            .map(|&p| {
                let next = ordered.partition_point(|v| v.0 < polar_angle(p));
                let len = ordered.len();
                distance_to_segment(p, ordered[(next + len - 1) % len].1, ordered[next % len].1)
            })
            .fold(0.0, f64::max)
    };
    max_deviation(original, tilted).max(max_deviation(tilted, original))
}

#[test]
fn tilted_cone_and_sphere_match_independent_cutter_radii() {
    let tilted = DQuat::from_axis_angle(Vec3::new(1.0, 2.0, -0.4).normalize(), 35_f64.to_radians());
    let translation = Point3::new(1.7, -2.2, 2.6);
    let tessellation = 128;
    let slope = (PI / 6.0).tan();
    let apex = 10.0;
    let part_radius = 6.0;
    let cone = cone(apex, slope, tessellation);
    let sphere = sphere(Point3::ZERO, part_radius, tessellation);
    let mut maximum_error = [0.0_f64; 2];
    let mut maximum_rotation_error = 0.0_f64;

    for (index, mesh) in [&cone, &sphere].into_iter().enumerate() {
        let untilted_bvh = Bvh::new(mesh);
        let rotated_part: Rigid<Part, Part> =
            Rigid::from_rotation_translation(tilted, translation).unwrap();
        let rotated_mesh = mesh.transformed(&rotated_part).unwrap();
        let tilted_bvh = Bvh::new(&rotated_mesh);
        for shape in [Shape::Flat, Shape::Ball, Shape::Bull, Shape::Drill] {
            let cutter = shape.cutter();
            let untilted_contact = LevelContact::new(&untilted_bvh, &cutter, 0.0, &BUDGET).unwrap();
            let tilted_contact = LevelContact::new(&tilted_bvh, &cutter, 0.0, &BUDGET).unwrap();
            for height in [1.75, 3.8, 4.8] {
                let (expected, inner) = if index == 0 {
                    let base = (apex - height) * slope;
                    (
                        shape.cone_radius(base, slope),
                        shape.cone_radius(base * (PI / f64::from(tessellation)).cos(), slope),
                    )
                } else {
                    // Every unit direction is at most one angular grid step
                    // from a vertex, so the convex mesh contains this sphere.
                    let inner_radius = part_radius * (TAU / f64::from(tessellation)).cos();
                    (
                        shape.sphere_radius(part_radius, height),
                        shape.sphere_radius(inner_radius, height),
                    )
                };
                let cuts = [
                    (&untilted_contact, DQuat::IDENTITY, Vec3::ZERO),
                    (&tilted_contact, tilted, translation),
                ]
                .map(|(contact, rotation, translation)| {
                    let frame =
                        Rigid::<Chart, Part>::from_rotation_translation(rotation, translation)
                            .unwrap();
                    let chart = PlanarLevel::new(contact, frame, height).unwrap();
                    let result = level(&chart, square(8.0));
                    assert_eq!(result.loops.len(), 1, "{index} {shape:?} h={height}");
                    let blocked = result.blocked.as_ref().unwrap();
                    let free = result.free.as_ref().unwrap();
                    assert_eq!(blocked.contains(Point2::ZERO, 0.0), Containment::Inside);
                    assert_eq!(free.contains(Point2::ZERO, 0.0), Containment::Outside);
                    assert_eq!(free.contains(Point2::splat(7.5), 0.0), Containment::Inside);
                    assert!((blocked.area() + free.area() - 256.0).abs() < 1e-8);
                    let boundary = &result.loops[0];
                    assert_eq!(boundary.winding, 0);
                    assert_eq!(boundary.parent, None);
                    assert!(signed_area(&boundary.chart) > 0.0);
                    check_lift(&chart, boundary, 0.0);
                    let error = radial_error(&boundary.chart, expected);
                    maximum_error[index] = maximum_error[index].max(error);
                    let tolerance = expected - inner + BUDGET.share(ToleranceStage::Contact);
                    assert!(
                        error <= tolerance,
                        "{index} {shape:?} h={height} radial error {error:e} > {tolerance:e}"
                    );
                    result
                });

                let error = rotation_error(&cuts[0].loops[0].chart, &cuts[1].loops[0].chart);
                maximum_rotation_error = maximum_rotation_error.max(error);
                assert!(
                    error <= expected * 1e-9,
                    "{index} {shape:?} h={height} chart rotation error {error:e}"
                );
            }
        }
        let part_name = ["cone", "sphere"][index];
        println!(
            "Maximum {part_name} radial error {:.9e} mm and running rotation discrepancy {:.9e} mm",
            maximum_error[index], maximum_rotation_error
        );
    }
}

fn lifted_queries(p: Point2, anchor: f64, period: Option<f64>) -> impl Iterator<Item = Point2> {
    let turn = period.map_or(0.0, |period| ((anchor - p.y) / period).round());
    [-1.0, 0.0, 1.0]
        .into_iter()
        .filter(move |&offset| period.is_some() || offset == 0.0)
        .map(move |offset| p.with_y(p.y + (turn + offset) * period.unwrap_or(0.0)))
}

fn sample_grid(domain: Aabb2, counts: [usize; 2]) -> Vec<Point2> {
    (0..counts[0] * counts[1])
        .map(|index| {
            let [i, j] = [index % counts[0], index / counts[0]];
            let uv = Point2::new(
                (i as f64 + 0.431) / counts[0] as f64,
                (j as f64 + 0.193) / counts[1] as f64,
            );
            domain.min + domain.extent() * uv
        })
        .collect()
}

fn sampled_clearance(
    mesh: &TriMesh,
    cutter: &Cutter,
    chart: &impl LevelChart,
    result: &LevelResult,
    domain: Aabb2,
    counts: [usize; 2],
) {
    let scene = part(mesh, 0.0);
    let points = sample_grid(domain, counts);
    let poses: Vec<_> = points.iter().map(|&p| chart.pose(p).unwrap()).collect();
    let reports = gouge_batch(&scene, cutter, &poses, 0.01);
    let precision = 1e-6;
    let distances: Vec<_> = poses
        .into_par_iter()
        .zip(reports)
        .map(|(pose, report)| {
            let report = report.unwrap();
            // Either bound certifies its side of zero. Sharpen the query only
            // when its signed-distance bracket still spans zero.
            if report.lower_bound < 0.0 && report.min_distance >= 0.0 {
                gouge(&scene, cutter, pose, precision).unwrap().min_distance
            } else {
                report.min_distance
            }
        })
        .collect();
    check_classification(result, chart.period(), &points, &distances, precision);
}

fn check_classification(
    result: &LevelResult,
    period: Option<f64>,
    points: &[Point2],
    distances: &[f64],
    precision: f64,
) {
    let discrepancies: Vec<_> = points
        .par_iter()
        .zip(distances)
        .filter_map(|(&p, &distance)| {
            let predicted = result.loops.iter().any(|boundary| {
                lifted_queries(p, boundary.chart[0].y, period).any(|p| {
                    boundary
                        .chart
                        .windows(2)
                        .filter(|segment| {
                            let [a, b] = [segment[0], segment[1]];
                            (a.y > p.y) != (b.y > p.y)
                                && p.x < a.x + (b.x - a.x) * (p.y - a.y) / (b.y - a.y)
                        })
                        .count()
                        % 2
                        != 0
                })
            });
            if predicted == (distance < 0.0) || distance.abs() <= precision {
                return None;
            }
            let nearest = result
                .loops
                .iter()
                .map(|boundary| {
                    lifted_queries(p, boundary.chart[0].y, period)
                        .flat_map(|p| {
                            boundary
                                .chart
                                .windows(2)
                                .map(move |q| distance_to_segment(p, q[0], q[1]))
                        })
                        .fold(f64::INFINITY, f64::min)
                })
                .fold(f64::INFINITY, f64::min);
            Some((p, distance, nearest))
        })
        .collect();
    let max = discrepancies.iter().map(|item| item.2).fold(0.0, f64::max);
    assert!(
        max <= result.stats.max_chord_deviation + precision,
        "distance to disagreeing boundary {max:e} mm; {:?}",
        discrepancies.iter().max_by(|a, b| a.2.total_cmp(&b.2))
    );
    println!(
        "{} clearance probes, {} discrepancies within {:.9e} mm of the loop",
        points.len(),
        discrepancies.len(),
        max
    );
}

#[test]
fn lollipop_level_uses_the_upper_side_of_the_head() {
    let mesh = sphere(Point3::Z * 1.92, 0.75, 48);
    let bvh = Bvh::new(&mesh);
    let cutter = Cutter::new(
        CutterShape::Lollipop {
            diameter: 1.8,
            neck_diameter: 0.4,
        },
        2.6,
    )
    .unwrap();
    let contact = LevelContact::new(&bvh, &cutter, 0.0, &BUDGET).unwrap();
    let frame =
        Rigid::<Chart, Part>::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap();
    let chart = PlanarLevel::new(&contact, frame, 0.0).unwrap();
    let domain = square(2.2);
    let result = level(&chart, domain);
    assert_eq!(result.loops.len(), 1);

    // The entire part is above the head equator (z=.9). At x=1.15,
    // the part is also outside the maximum reach of the neck (.95).
    let pose = chart.pose(Point2::new(1.15, 0.0)).unwrap();
    let scene = part(&mesh, 0.0);
    let witness = gouge(&scene, &cutter, pose, 1e-6).unwrap();
    assert!(witness.min_distance < -0.02, "{witness:?}");
    assert!(witness.witness_tool_point.unwrap().z > 0.9);
    let expected = (1.65_f64.powi(2) - 1.02_f64.powi(2)).sqrt();
    let error = radial_error(&result.loops[0].chart, expected);
    assert!(error <= 0.012, "lollipop radial error {error:e}");
    println!("Lollipop upper-head maximum radial error {error:.9e} mm");
    sampled_clearance(&mesh, &cutter, &chart, &result, domain, [41, 43]);
}

#[test]
fn ball_on_rotary_sphere_has_two_opposed_winding_loops() {
    let part_radius = 4.0;
    let level_radius = 3.2;
    let cutter_radius = 0.7;
    let tessellation = 128;
    let mesh = sphere(Point3::ZERO, part_radius, tessellation);
    let bvh = Bvh::new(&mesh);
    let cutter = Cutter::new(
        CutterShape::Ball {
            diameter: 2.0 * cutter_radius,
        },
        1.7,
    )
    .unwrap();
    let contact = LevelContact::new(&bvh, &cutter, 0.0, &BUDGET).unwrap();
    let chart = CylinderLevel::new(&contact, Point3::ZERO, Vec3::X, Vec3::Y, level_radius).unwrap();
    let period = chart.period().unwrap();
    let quarter = chart.pose(Point2::new(1.0, period / 4.0)).unwrap();
    assert!(quarter.tip.distance(Vec3::X + level_radius * Vec3::Z) <= 1e-12);
    assert!(quarter.axis.get().distance(Vec3::Z) <= 1e-12);
    let result = level(&chart, strip(4.0, period));
    assert_eq!(result.loops.len(), 2);
    assert_eq!(
        result
            .loops
            .iter()
            .map(|boundary| boundary.winding)
            .sum::<i32>(),
        0
    );
    let extent = |part_radius: f64| {
        ((part_radius + cutter_radius).powi(2) - (level_radius + cutter_radius).powi(2)).sqrt()
    };
    let expected = extent(part_radius);
    let inside = extent(part_radius * (TAU / f64::from(tessellation)).cos());
    let tolerance = expected - inside + BUDGET.share(ToleranceStage::Contact);
    let mut error = 0.0_f64;
    for boundary in &result.loops {
        assert_eq!(boundary.winding.abs(), 1);
        assert_eq!(boundary.parent, None);
        check_lift(&chart, boundary, period);
        let signed = expected * f64::from(boundary.winding);
        for points in boundary.chart.windows(2) {
            for x in [points[0].x, points[0].x.midpoint(points[1].x)] {
                error = error.max((x - signed).abs());
            }
        }
    }
    assert!(
        error <= tolerance,
        "cylindrical sphere error {error:e} > {tolerance:e}"
    );
    println!("Cylindrical sphere maximum axial error {error:.9e} mm");
}

#[test]
fn real_cylinder_fibres_and_seam_loop_have_identical_bytes_at_1_2_8_threads() {
    let mesh = radial_pin(24);
    let bvh = Bvh::new(&mesh);
    let cutter = Cutter::new(CutterShape::Ball { diameter: 1.1 }, 1.5).unwrap();
    let bytes = [1, 2, 8].map(|threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                let contact = LevelContact::new(&bvh, &cutter, 0.0, &BUDGET).unwrap();
                let chart =
                    CylinderLevel::new(&contact, Point3::ZERO, Vec3::X, Vec3::Y, 4.0).unwrap();
                let period = chart.period().unwrap();
                let domain = strip(3.1, period);
                let axial = chart
                    .fibres(FibreDirection::X, &[0.0, 0.3, period - 0.2], [-3.1, 3.1])
                    .unwrap();
                let circumferential = chart
                    .fibres(FibreDirection::Y, &[-0.1, 0.5, 1.1, 1.6], [0.0, period])
                    .unwrap();
                for fibres in [&axial, &circumferential] {
                    assert!(fibres.iter().any(|fibre| !fibre.blocked.is_empty()));
                    assert!(fibres.iter().all(|fibre| fibre.unresolved.is_empty()));
                }
                let result = level(&chart, domain);
                assert_eq!(result.loops.len(), 1);
                assert_eq!(result.loops[0].winding, 0);
                let bounds = Aabb2::from_points(&result.loops[0].chart);
                let seam = (bounds.center().y / period).round() * period;
                assert!(bounds.min.y < seam && bounds.max.y > seam, "{bounds:?}");
                serde_json::to_vec(&(axial, circumferential, result)).unwrap()
            })
    });
    assert_eq!(bytes[0], bytes[1]);
    assert_eq!(bytes[0], bytes[2]);
    println!(
        "{} real-cylinder fibre and loop bytes match at 1, 2, and 8 threads",
        bytes[0].len()
    );
}

#[test]
fn rotary_pin_is_one_contractible_loop_across_the_seam() {
    // The radial pin crosses the programmed radius of 4 mm while remaining
    // inside the nose centre plane at 4.55 mm at the contact orientations.
    let mesh = radial_pin(64);
    let bvh = Bvh::new(&mesh);
    let cutter = Cutter::new(CutterShape::Ball { diameter: 1.1 }, 1.5).unwrap();
    let contact = LevelContact::new(&bvh, &cutter, 0.0, &BUDGET).unwrap();
    let chart = CylinderLevel::new(&contact, Point3::ZERO, Vec3::X, Vec3::Y, 4.0).unwrap();
    let period = chart.period().unwrap();
    let domain = strip(3.1, period);
    let result = level(&chart, domain);
    assert_eq!(result.loops.len(), 1);
    let boundary = &result.loops[0];
    assert_eq!(boundary.winding, 0);
    assert_eq!(boundary.parent, None);
    let bounds = Aabb2::from_points(&boundary.chart);
    let seam = (bounds.center().y / period).round() * period;
    assert!(bounds.min.y < seam && bounds.max.y > seam, "{bounds:?}");
    assert!(signed_area(&boundary.chart) > 0.0);
    check_lift(&chart, boundary, period);
    // Every triangle is below the nose centre plane even after rotation,
    // so subtracting the ball radius from its centre-to-triangle distance
    // gives this pose's exact minimum signed gouge distance.
    const BALL_RADIUS: f64 = 0.55;
    assert!(
        mesh.vertices()
            .iter()
            .all(|p| p.y.hypot(p.z) < 4.0 + BALL_RADIUS)
    );
    let triangles: Vec<_> = mesh
        .triangles()
        .iter()
        .map(|ids| ids.map(|i| mesh.vertices()[i as usize]))
        .collect();
    let signed_distance = |point| {
        let pose = chart.pose(point).unwrap();
        let center = pose.tip + BALL_RADIUS * pose.axis.get();
        triangles
            .iter()
            .copied()
            .map(|tri| distance_to_triangle(center, tri))
            .fold(f64::INFINITY, f64::min)
            - BALL_RADIUS
    };
    let points = sample_grid(domain, [101, 179]);
    let distances: Vec<_> = points.par_iter().map(|&p| signed_distance(p)).collect();
    check_classification(&result, Some(period), &points, &distances, 1e-10);

    let scene = part(&mesh, 0.0);
    for point in [Point2::ZERO, Point2::new(0.9, 0.3), Point2::new(1.5, 0.0)] {
        let report = gouge(&scene, &cutter, chart.pose(point).unwrap(), 1e-4).unwrap();
        assert_eq!(report.min_distance < 0.0, signed_distance(point) < 0.0);
    }
}

fn distance_to_triangle(point: Point3, tri: [Point3; 3]) -> f64 {
    let [a, b, c] = tri;
    let n = (b - a).cross(c - a).normalize();
    let height = (point - a).dot(n);
    let projection = point - height * n;
    let edges = [(a, b), (b, c), (c, a)];
    if edges
        .iter()
        .all(|&(start, end)| (end - start).cross(projection - start).dot(n) >= 0.0)
    {
        return height.abs();
    }
    edges
        .into_iter()
        .map(|(start, end)| {
            let d = end - start;
            let t = (point - start).dot(d) / d.length_squared();
            point.distance(start + t.clamp(0.0, 1.0) * d)
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn flat_cutter_on_square_bar_leaves_four_rotary_islands() {
    let mesh = box_mesh(Point3::new(-3.0, -2.0, -2.0), Point3::new(3.0, 2.0, 2.0));
    let bvh = Bvh::new(&mesh);
    let cutter = Cutter::new(CutterShape::Flat { diameter: 1.4 }, 1.7).unwrap();
    let contact = LevelContact::new(&bvh, &cutter, 0.0, &BUDGET).unwrap();
    let chart = CylinderLevel::new(&contact, Point3::ZERO, Vec3::X, Vec3::Y, 2.4).unwrap();
    let period = chart.period().unwrap();
    let domain = strip(4.7, period);
    let result = level(&chart, domain);
    assert_eq!(result.loops.len(), 4);
    for boundary in &result.loops {
        assert_eq!(boundary.winding, 0);
        assert_eq!(boundary.parent, None);
        assert!(signed_area(&boundary.chart) > 0.0);
        check_lift(&chart, boundary, period);
    }
    sampled_clearance(&mesh, &cutter, &chart, &result, domain, [131, 181]);
}
