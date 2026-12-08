use std::{f64::consts::TAU, process::Command, time::Instant};

use chipwise_contact::{
    ClearanceScene, ToolPose, gouge_batch,
    level::{
        CylinderLevel, LevelChart, LevelContact, LevelOptions, LevelResult, PlanarLevel,
        build_level_stack, build_level_stack_with_domains,
    },
};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{
    Aabb2, Aabb3, Bvh, Chart, Contour2, FaceId, FaceInfo, MeshBuildOptions, Part, Point2, Point3,
    PointIn, Region2, Seg2, SurfaceHint, TriMesh, Vec3, VecIn,
    glam::DQuat,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use flate2::read::GzDecoder;
use rayon::ThreadPoolBuilder;

const ALLOWANCE: f64 = 0.3;
const FLOOR_Z: f64 = 23.0;
const BALL_RADIUS: f64 = 3.0;
const FLUTE_LENGTH: f64 = 12.0;

fn mold() -> TriMesh {
    let compressed = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../chipwise-geom/tests/fixtures/mesh/mold.json.gz"
    ));
    serde_json::from_reader(GzDecoder::new(compressed.as_slice())).unwrap()
}

fn ball() -> Cutter {
    Cutter::new(
        CutterShape::Ball {
            diameter: 2.0 * BALL_RADIUS,
        },
        FLUTE_LENGTH,
    )
    .unwrap()
}

fn frame(degrees: f64) -> chipwise_geom::Rigid<Chart, Part> {
    chipwise_geom::Rigid::from_rotation_translation(
        DQuat::from_rotation_x(degrees.to_radians()),
        Point3::ZERO,
    )
    .unwrap()
}

fn projected_bounds(mesh: &TriMesh, frame: &chipwise_geom::Rigid<Chart, Part>) -> Aabb3 {
    let transform = frame.inverse();
    Aabb3::from_points(
        mesh.vertices()
            .iter()
            .map(|&point| transform.apply_point(PointIn::new(point)).into_inner()),
    )
}

fn rectangle(bounds: Aabb3) -> Aabb2 {
    let margin = Point2::new(4.23, 4.41);
    Aabb2 {
        min: bounds.min.truncate() - margin,
        max: bounds.max.truncate() + margin,
    }
}

fn check_topology(level: &LevelResult, domain: Aabb2, tol: f64) {
    assert_eq!(level.stats.loop_count, level.loops.len());
    assert!(level.stats.max_chord_deviation <= tol, "{:?}", level.stats);
    let contours: Vec<_> = level
        .loops
        .iter()
        .map(|boundary| {
            assert_eq!(boundary.winding, 0);
            assert!(boundary.chart.len() >= 4);
            assert_eq!(boundary.chart.first(), boundary.chart.last());
            assert_eq!(
                boundary.tips.points().first(),
                boundary.tips.points().last()
            );
            assert_eq!(boundary.tips.points().len(), boundary.chart.len());
            assert_eq!(boundary.axes.len(), boundary.chart.len());
            let segments = boundary
                .chart
                .windows(2)
                .map(|pair| Seg2::Line {
                    from: pair[0],
                    to: pair[1],
                })
                .collect();
            let contour = Contour2::new(segments, true, 0.0).unwrap();
            contour.validate(0.0).unwrap();
            contour
        })
        .collect();
    for (i, (boundary, contour)) in level.loops.iter().zip(&contours).enumerate() {
        let point = contour.segments()[0].from();
        let mut containing: Vec<_> = contours
            .iter()
            .enumerate()
            .filter(|(j, container)| *j != i && container.winding_number(point) != 0)
            .collect();
        containing
            .sort_by(|(_, a), (_, b)| a.signed_area().abs().total_cmp(&b.signed_area().abs()));
        assert_eq!(
            boundary.parent,
            containing.first().map(|(parent, _)| *parent)
        );
        assert_eq!(contour.is_ccw(), containing.len().is_multiple_of(2));
    }
    // Region2 validates inter-ring crossings, in addition to each contour's
    // own simplicity. Compare area without relying on output ring ordering.
    let independent = Region2::from_contours(contours, 0.0).unwrap();
    let blocked = level.blocked.as_ref().unwrap();
    let free = level.free.as_ref().unwrap();
    assert!((independent.area() - blocked.area()).abs() < 1e-7);
    assert!((blocked.area() + free.area() - domain.extent().element_product()).abs() < 1e-6);
}

fn uniform(seed: &mut u64) -> f64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 11) as f64 * (1.0 / (1_u64 << 53) as f64)
}

fn independent_points(domain: Aabb2, seed: &mut u64, count: u64) -> Vec<Point2> {
    // Take a deterministic permutation of 2,304 grid strata, with jitter inside each.
    const STRATA: u64 = 48;
    (0..count)
        .map(|i| {
            let stratum = (i * 991 + 211) % (STRATA * STRATA);
            let x = (stratum % STRATA) as f64 + uniform(seed);
            let y = (stratum / STRATA) as f64 + uniform(seed);
            domain.min + Point2::new(x, y) * domain.extent() / STRATA as f64
        })
        .collect()
}

// Independent distance oracle for a 6 mm ball with a 12 mm flute. Its
// solid is exactly a sphere plus a capped cylinder extending from the
// equator to the flute end. Expanding the union by the given distance is
// equivalent to expanding each of those convex solids independently.
fn ball_within(bvh: &Bvh<'_>, pose: ToolPose, distance: f64) -> bool {
    let axis = pose.axis.get();
    let center = pose.tip + BALL_RADIUS * axis;
    let radius = BALL_RADIUS + distance;
    if bvh.is_inside(center)
        || bvh
            .closest_point(center, radius)
            .is_some_and(|hit| hit.point.distance(center) < radius)
    {
        return true;
    }

    let from = pose.tip + (BALL_RADIUS - distance) * axis;
    let to = pose.tip + (FLUTE_LENGTH + distance) * axis;
    let extent = radius
        * Vec3::new(
            axis.y.hypot(axis.z),
            axis.x.hypot(axis.z),
            axis.x.hypot(axis.y),
        );
    let bounds = Aabb3 {
        min: from.min(to) - extent,
        max: from.max(to) + extent,
    };
    let mut indices = Vec::new();
    bvh.triangles_in_aabb(&bounds.expanded(1e-10), &mut indices)
        .unwrap();
    let frame = ToolPose {
        tip: Point3::ZERO,
        axis: pose.axis,
    }
    .to_tool_frame()
    .unwrap();
    indices.into_iter().any(|index| {
        let triangle = bvh
            .mesh()
            .triangle(index)
            .unwrap()
            .map(|point| frame.apply_vec(VecIn::new(point - pose.tip)).into_inner());
        cylinder_within(triangle, distance)
    })
}

fn closest_projected([a, b, c]: [Point3; 3]) -> Point3 {
    let origin = -a.truncate();
    let ab = (b - a).truncate();
    let ac = (c - a).truncate();
    let determinant = ab.perp_dot(ac);
    if determinant != 0.0 {
        let u = origin.perp_dot(ac) / determinant;
        let v = ab.perp_dot(origin) / determinant;
        if u >= 0.0 && v >= 0.0 && u + v <= 1.0 {
            return Point3::Z * (a.z + u * (b.z - a.z) + v * (c.z - a.z));
        }
    }
    [(a, b), (b, c), (c, a)]
        .into_iter()
        .map(|(start, end)| {
            let edge = (end - start).truncate();
            let square = edge.length_squared();
            let t = if square == 0.0 {
                0.0
            } else {
                (-start.truncate().dot(edge) / square).clamp(0.0, 1.0)
            };
            start.lerp(end, t)
        })
        .min_by(|a, b| {
            a.truncate()
                .length_squared()
                .total_cmp(&b.truncate().length_squared())
        })
        .unwrap()
}

fn cylinder_within(triangle: [Point3; 3], distance: f64) -> bool {
    let outside_z = |z: f64| (BALL_RADIUS - z).max(z - FLUTE_LENGTH).max(0.0);
    let outside_radial = |r: f64| (r - BALL_RADIUS).max(0.0);
    let point_distance = |p: Point3| outside_z(p.z).hypot(outside_radial(p.x.hypot(p.y)));
    let mut stack = vec![(triangle, 0_usize)];
    while let Some((points @ [a, b, c], depth)) = stack.pop() {
        let radial_point = closest_projected(points);
        let axial_bound = (BALL_RADIUS - a.z.max(b.z).max(c.z))
            .max(a.z.min(b.z).min(c.z) - FLUTE_LENGTH)
            .max(0.0);
        // Radial and axial minima need not occur at the same point, so
        // combining them bounds every point in the subtriangle from below.
        let lower = axial_bound.hypot(outside_radial(radial_point.x.hypot(radial_point.y)));
        if lower >= distance + 1e-10 {
            continue;
        }
        if [a, b, c, (a + b + c) / 3.0, radial_point]
            .into_iter()
            .any(|point| point_distance(point) < distance - 1e-10)
        {
            return true;
        }
        assert!(
            depth < 64,
            "independent ball oracle cannot resolve distance {distance} on {points:?}"
        );
        let (start, end, other) = [(a, b, c), (b, c, a), (c, a, b)]
            .into_iter()
            .max_by(|(a, b, _), (c, d, _)| {
                a.distance_squared(*b).total_cmp(&c.distance_squared(*d))
            })
            .unwrap();
        let mid = start.midpoint(end);
        stack.push(([start, mid, other], depth + 1));
        stack.push(([mid, end, other], depth + 1));
    }
    false
}

struct MoldOracle<'a> {
    scene: ClearanceScene<'a>,
    bvh: &'a Bvh<'a>,
    cutter: &'a Cutter,
}

#[derive(Clone, Copy)]
struct CheckSamples {
    chart_points: u64,
    chords_per_loop: usize,
}

impl CheckSamples {
    fn chord_stride(self, loop_points: usize) -> usize {
        (loop_points - 1).div_ceil(self.chords_per_loop).max(1)
    }
}

struct Checks {
    seed: u64,
    max_vertex_error: f64,
    max_midpoint_gouge: f64,
    vertices: usize,
    chart_points: usize,
    blocked_points: usize,
    near_boundary: usize,
    vertex_fallbacks: usize,
    midpoint_fallbacks: usize,
}

impl Checks {
    fn verify(
        &mut self,
        chart: &impl LevelChart,
        level: &LevelResult,
        domain: Aabb2,
        oracle: &MoldOracle<'_>,
        budget: &ToleranceBudget,
        samples: CheckSamples,
        floor: Point2,
    ) {
        let tol = budget.share(ToleranceStage::Contact);
        let mesh_points = |points: &[Point2]| -> Vec<_> {
            points
                .iter()
                .map(|&point| chart.pose(point).unwrap())
                .collect()
        };
        let blocked = level.blocked.as_ref().unwrap();
        let mut points = independent_points(domain, &mut self.seed, samples.chart_points);
        // A probe over the middle of a horizontal cavity bottom (face 8 of
        // the mold). It sees physical penetration at the floor's height and
        // grazing an allowance above it.
        points.push(floor);
        let oracle_tol = tol * 0.125;
        for (point, report) in points.iter().zip(gouge_batch(
            &oracle.scene,
            oracle.cutter,
            &mesh_points(&points),
            oracle_tol,
        )) {
            let report = report.unwrap();
            let clearance = blocked.signed_clearance(*point);
            if clearance.abs() <= level.stats.max_chord_deviation + 1e-6 {
                self.near_boundary += 1;
                continue;
            }
            let want_blocked = report.min_distance < -1e-7
                || (report.lower_bound < -1e-7
                    && ball_within(oracle.bvh, chart.pose(*point).unwrap(), ALLOWANCE - 1e-7));
            assert_eq!(
                clearance > 0.0,
                want_blocked,
                "chart {point:?}, pose {:?}, chart distance {clearance:.6e} mm, {report:?}",
                chart.pose(*point).unwrap(),
            );
            self.chart_points += 1;
            self.blocked_points += usize::from(want_blocked);
        }

        // Build the poses independently from the reported Polyline3, so the
        // test also checks the programmed tip and chart lift are consistent.
        let vertices: Vec<_> = level
            .loops
            .iter()
            .flat_map(|boundary| {
                boundary
                    .chart
                    .iter()
                    .zip(boundary.tips.points().iter().zip(&boundary.axes))
                    .map(|(&chart_point, (&tip, &axis))| {
                        let pose = chart.pose(chart_point).unwrap();
                        assert!(pose.tip.distance(tip) < 1e-10);
                        assert!(pose.axis.get().distance(axis.get()) < 1e-10);
                        ToolPose { tip, axis }
                    })
                    .take(boundary.chart.len() - 1)
                    .step_by(samples.chord_stride(boundary.chart.len()))
            })
            .collect();
        let midpoints: Vec<_> = level
            .loops
            .iter()
            .flat_map(|boundary| {
                boundary
                    .tips
                    .points()
                    .windows(2)
                    .zip(&boundary.axes)
                    .map(|(pair, &axis)| ToolPose {
                        tip: pair[0].midpoint(pair[1]),
                        axis,
                    })
                    .step_by(samples.chord_stride(boundary.chart.len()))
            })
            .collect();
        assert_eq!(vertices.len(), midpoints.len());
        let vertex_reports = gouge_batch(&oracle.scene, oracle.cutter, &vertices, oracle_tol);
        for (pose, report) in vertices.iter().zip(vertex_reports) {
            let report = report.unwrap();
            let direct_bound = (-report.lower_bound).max(report.min_distance);
            if direct_bound > tol {
                // WP-12 bounds can be wide on locally dense tessellation.
                // Check both thresholds independently if the gouge query
                // exhausted its triangle refinement budget.
                assert!(
                    !ball_within(oracle.bvh, *pose, ALLOWANCE - tol)
                        && ball_within(oracle.bvh, *pose, ALLOWANCE + tol),
                    "vertex {pose:?}, {report:?}"
                );
                self.vertex_fallbacks += 1;
            } else {
                self.max_vertex_error = self.max_vertex_error.max(direct_bound);
            }
        }
        // Set the query tolerance to the acceptance threshold so WP-12
        // concentrates refinement on proving the required lower bound.
        let midpoint_reports = gouge_batch(&oracle.scene, oracle.cutter, &midpoints, tol);
        for (pose, report) in midpoints.iter().zip(midpoint_reports) {
            let report = report.unwrap();
            let depth = (-report.lower_bound).max(0.0);
            if depth > tol {
                assert!(
                    !ball_within(oracle.bvh, *pose, ALLOWANCE - tol),
                    "midpoint {pose:?}, {report:?}"
                );
                self.midpoint_fallbacks += 1;
            } else {
                self.max_midpoint_gouge = self.max_midpoint_gouge.max(depth);
            }
        }
        self.vertices += vertices.len();
    }
}

#[test]
fn pocket_floor_height_and_allowance() {
    let mesh = mold();
    let bvh = Bvh::new(&mesh);
    let cutter = ball();
    let budget = ToleranceBudget::finishing();
    let contact = LevelContact::new(&bvh, &cutter, ALLOWANCE, &budget).unwrap();
    let mut oracle = ClearanceScene::new();
    oracle.add_part("mold", &mesh, 0.0, ALLOWANCE).unwrap();

    for (height, expected) in [
        (FLOOR_Z, true),
        (FLOOR_Z + ALLOWANCE - 1e-6, true),
        (FLOOR_Z + ALLOWANCE, false),
        (FLOOR_Z + ALLOWANCE + 1e-6, false),
    ] {
        let chart = PlanarLevel::new(&contact, frame(0.0), height).unwrap();
        let point = Point2::new(30.0, -22.0);
        let pose = chart.pose(point).unwrap();
        let report = chipwise_contact::gouge(&oracle, &cutter, pose, 1e-8).unwrap();
        assert_eq!(
            report.min_distance < -1e-8,
            expected,
            "{pose:?}: {report:?}"
        );
        assert_eq!(chart.blocked(point).unwrap(), expected, "{pose:?}");
    }
}

/// A 36 x 28 x 14 mm block with a 20 x 16 mm pocket 6 mm deep, open at the
/// top: a flat floor, upright walls, sharp inside corners and a top face.
fn pocket_block() -> TriMesh {
    let ring = |min: Point2, max: Point2, z: f64| {
        [
            Point3::new(min.x, min.y, z),
            Point3::new(max.x, min.y, z),
            Point3::new(max.x, max.y, z),
            Point3::new(min.x, max.y, z),
        ]
    };
    let outer = [Point2::new(0.0, -28.0), Point2::new(36.0, 0.0)];
    let inner = [Point2::new(8.0, -22.0), Point2::new(28.0, -6.0)];
    // Bottom, top, pocket lip and pocket floor, four corners each.
    let vertices = [
        ring(outer[0], outer[1], 0.0),
        ring(outer[0], outer[1], 14.0),
        ring(inner[0], inner[1], 14.0),
        ring(inner[0], inner[1], POCKET_FLOOR.z),
    ]
    .concat();
    let [low, top, lip, floor] = [0_u32, 4, 8, 12];
    let mut triangles = Vec::new();
    let mut quad = |[a, b, c, d]: [u32; 4]| triangles.extend([[a, b, c], [a, c, d]]);
    quad([low + 3, low + 2, low + 1, low]);
    quad([floor, floor + 1, floor + 2, floor + 3]);
    for i in 0..4 {
        let j = (i + 1) % 4;
        quad([top + i, top + j, lip + j, lip + i]);
        quad([low + i, low + j, top + j, top + i]);
        quad([floor + j, floor + i, lip + i, lip + j]);
    }
    let face = FaceInfo {
        id: FaceId(0),
        hint: SurfaceHint::Freeform,
    };
    let mesh = TriMesh::new(
        vertices,
        triangles.clone(),
        vec![face.id; triangles.len()],
        vec![face],
        MeshBuildOptions::default(),
    )
    .unwrap();
    assert!(mesh.is_closed());
    mesh
}

/// The middle of the pocket block's floor.
const POCKET_FLOOR: Point3 = Point3::new(18.0, -14.0, 8.0);
/// The middle of the mold's flat cavity bottom.
const MOLD_FLOOR: Point3 = Point3::new(30.0, -22.0, FLOOR_Z);

/// Levels through the pocket block, for the suite: every millimetre from the
/// bottom to above the top with the tool axis upright, the floor and an
/// allowance above it, and three tilted sections, with every output chord
/// checked. The whole mold is the release oracle below.
#[test]
fn pocket_block_levels_match_gouge_and_nesting() {
    let mesh = pocket_block();
    let mut upright: Vec<_> = (0..=17).map(f64::from).collect();
    upright.extend([POCKET_FLOOR.z, POCKET_FLOOR.z + ALLOWANCE]);
    let tilted = projected_bounds(&mesh, &frame(20.0));
    let sections = [0.25, 0.5, 0.75]
        .into_iter()
        .map(|fraction| tilted.min.z + fraction * tilted.extent().z)
        .collect();
    check_levels(
        &mesh,
        POCKET_FLOOR,
        &[(0.0, upright), (20.0, sections)],
        CheckSamples {
            chart_points: 96,
            chords_per_loop: usize::MAX,
        },
    );
}

#[test]
fn mold_levels_match_gouge_in_the_release_suite() {
    check_mold_levels(
        true,
        CheckSamples {
            chart_points: 24,
            chords_per_loop: 32,
        },
    );
}

#[test]
#[ignore = "release oracle over the full mold stack, tilted sections, and every output chord"]
fn mold_levels_match_gouge_and_nesting() {
    check_mold_levels(
        false,
        CheckSamples {
            chart_points: 96,
            chords_per_loop: usize::MAX,
        },
    );
}

fn check_mold_levels(subset: bool, samples: CheckSamples) {
    let mesh = mold();
    let stacks: Vec<_> = [0.0, 20.0]
        .into_iter()
        .map(|tilt| {
            let bounds = projected_bounds(&mesh, &frame(tilt));
            let heights = match (tilt == 0.0, subset) {
                (true, true) => vec![FLOOR_Z, FLOOR_Z + ALLOWANCE, 30.0],
                (true, false) => {
                    let mut heights: Vec<_> = (0..=17).map(|i| f64::from(i * 2)).collect();
                    heights.extend([bounds.max.z, FLOOR_Z, FLOOR_Z + ALLOWANCE]);
                    heights
                }
                (false, true) => vec![bounds.min.z + 0.75 * bounds.extent().z],
                (false, false) => [0.25, 0.5, 0.75]
                    .into_iter()
                    .map(|fraction| bounds.min.z + fraction * bounds.extent().z)
                    .collect(),
            };
            (tilt, heights)
        })
        .collect();
    check_levels(&mesh, MOLD_FLOOR, &stacks, samples);
}

/// Build each stack of levels through the part, given as a tilt of the tool
/// axis in degrees and the tip heights along it, and check every level's
/// topology and its agreement with independent gouge queries. `floor` is the
/// middle of a flat cavity bottom of the part.
fn check_levels(mesh: &TriMesh, floor: Point3, stacks: &[(f64, Vec<f64>)], samples: CheckSamples) {
    let bvh = Bvh::new(mesh);
    let cutter = ball();
    let budget = ToleranceBudget::finishing();
    let tol = budget.share(ToleranceStage::Contact);
    let contact = LevelContact::new(&bvh, &cutter, ALLOWANCE, &budget).unwrap();
    let mut scene = ClearanceScene::new();
    scene.add_part("mold", mesh, 0.0, ALLOWANCE).unwrap();
    let oracle = MoldOracle {
        scene,
        bvh: &bvh,
        cutter: &cutter,
    };
    let options = LevelOptions {
        initial_spacing: 0.8,
        min_feature: 0.4,
    };
    let mut checks = Checks {
        seed: 0xd915_21e0_837f_a97b,
        max_vertex_error: 0.0,
        max_midpoint_gouge: 0.0,
        vertices: 0,
        chart_points: 0,
        blocked_points: 0,
        near_boundary: 0,
        vertex_fallbacks: 0,
        midpoint_fallbacks: 0,
    };
    let mut loops = 0;
    let mut levels = 0;
    let mut failures = 0;
    let mut max_certified = 0.0_f64;
    for (tilt, heights) in stacks {
        let tilt = *tilt;
        let frame = frame(tilt);
        let bounds = projected_bounds(mesh, &frame);
        let domain = rectangle(bounds);
        let charts: Vec<_> = heights
            .iter()
            .map(|&height| PlanarLevel::new(&contact, frame, height).unwrap())
            .collect();
        let outcomes = build_level_stack(&charts, domain, &options, &budget);
        assert_eq!(charts.len(), outcomes.len());
        for ((chart, &height), outcome) in charts.iter().zip(heights).zip(outcomes) {
            let result = match outcome {
                Ok(result) => result,
                Err(error) => {
                    eprintln!("mold {tilt}° at {height} mm: {error}");
                    failures += 1;
                    continue;
                }
            };
            eprintln!(
                "mold {tilt:2}° at {height:8.4} mm | {} loops | {} fibres | {} unresolved",
                result.loops.len(),
                result.stats.fibres_cast,
                result.unresolved.len(),
            );
            if let Some(spot) = result.unresolved.first() {
                eprintln!("first unresolved spot {spot:?}");
                failures += 1;
                continue;
            }
            check_topology(&result, domain, tol);
            checks.verify(
                chart,
                &result,
                domain,
                &oracle,
                &budget,
                samples,
                floor.truncate(),
            );
            if tilt == 0.0 && (height == floor.z || height == floor.z + ALLOWANCE) {
                assert_eq!(
                    chart.blocked(floor.truncate()).unwrap(),
                    height == floor.z,
                    "center of the flat pocket floor, tip height {height} mm",
                );
            }
            loops += result.loops.len();
            levels += 1;
            max_certified = max_certified.max(result.stats.max_chord_deviation);
        }
    }
    println!(
        "{levels} mold levels | {loops} loops | {} stratified checks ({} blocked, {} within the certified band) | {} vertices/chords | WP-12 max vertex |distance| bound {:.6e} mm | WP-12 max midpoint gouge bound {:.6e} mm | {} vertices and {} midpoints certified independently to {tol:.3e} mm | max certified chord deviation {max_certified:.6e} mm",
        checks.chart_points,
        checks.blocked_points,
        checks.near_boundary,
        checks.vertices,
        checks.max_vertex_error,
        checks.max_midpoint_gouge,
        checks.vertex_fallbacks,
        checks.midpoint_fallbacks,
    );
    assert_eq!(failures, 0, "levels with incomplete results");
    assert!(checks.blocked_points > 0 && checks.blocked_points < checks.chart_points);
    assert!(loops > 0 && checks.vertices > 0);
}

fn shaft() -> TriMesh {
    const SIDES: u32 = 48;
    let sections = [
        (-14.0, 6.5),
        (-10.0, 6.5),
        (-10.0, 8.8),
        (-4.0, 8.8),
        (-2.0, 10.5),
        (3.0, 10.5),
        (6.0, 7.6),
        (14.0, 7.6),
    ];
    let mut vertices = Vec::new();
    for (x, radius) in sections {
        for i in 0..SIDES {
            let angle = TAU * f64::from(i) / f64::from(SIDES);
            let radius = radius * (1.0 + 0.045 * (3.0 * angle).cos());
            vertices.push(Vec3::new(x, radius * angle.cos(), radius * angle.sin()));
        }
    }
    let left = vertices.len() as u32;
    let right = left + 1;
    vertices.extend([
        Vec3::new(sections[0].0, 0.0, 0.0),
        Vec3::new(sections[7].0, 0.0, 0.0),
    ]);
    let mut triangles = Vec::new();
    for i in 0..SIDES {
        let next = (i + 1) % SIDES;
        let last = (sections.len() as u32 - 1) * SIDES;
        triangles.extend([[left, next, i], [right, last + i, last + next]]);
        for level in 0..sections.len() as u32 - 1 {
            let a = level * SIDES + i;
            let b = level * SIDES + next;
            triangles.extend([[a, b, b + SIDES], [a, b + SIDES, a + SIDES]]);
        }
    }
    let face = FaceInfo {
        id: FaceId(0),
        hint: SurfaceHint::Freeform,
    };
    let face_of = vec![face.id; triangles.len()];
    let mesh = TriMesh::new(
        vertices,
        triangles,
        face_of,
        vec![face],
        MeshBuildOptions::default(),
    )
    .unwrap();
    assert!(mesh.is_closed());
    mesh
}

fn timing(
    label: &str,
    threads: usize,
    run: impl FnOnce() -> Vec<Result<LevelResult, chipwise_contact::ContactError>>,
) -> (usize, usize) {
    if let Ok(load) = Command::new("uptime").output() {
        print!("{label} start {}", String::from_utf8_lossy(&load.stdout));
    }
    let start = Instant::now();
    let results = run();
    let seconds = start.elapsed().as_secs_f64();
    let mut fibres = 0;
    let mut loops = 0;
    let mut unresolved = 0;
    let mut errors = 0;
    for (i, result) in results.iter().enumerate() {
        match result {
            Ok(result) => {
                fibres += result.stats.fibres_cast;
                loops += result.loops.len();
                unresolved += result.unresolved.len();
                if let Some(first) = result.unresolved.first() {
                    eprintln!("{label} level {i} first unresolved: {first:?}");
                }
            }
            Err(error) => {
                eprintln!("{label} level {i}: {error}");
                errors += 1;
            }
        }
    }
    println!(
        "{label} | {} levels | {seconds:.3} s | {:.2} levels/s | {fibres} fibres | {:.0} fibres/s | {threads} Rayon threads | {loops} loops | {unresolved} unresolved | {errors} errors",
        results.len(),
        results.len() as f64 / seconds,
        fibres as f64 / seconds,
    );
    (errors, unresolved)
}

const TIMING_OPTIONS: LevelOptions = LevelOptions {
    initial_spacing: 1.0,
    min_feature: 2.0,
};

#[test]
#[ignore = "release timing of Z-up and tilted mold stacks"]
fn level_stack_timing_mold() {
    let mesh = mold();
    let bvh = Bvh::new(&mesh);
    let cutter = ball();
    let budget = ToleranceBudget::finishing();
    let contact = LevelContact::new(&bvh, &cutter, ALLOWANCE, &budget).unwrap();
    let pool = ThreadPoolBuilder::new().build().unwrap();
    let threads = pool.current_num_threads();
    let mut errors = 0;
    let mut unresolved = 0;
    for tilt in [0.0, 30.0] {
        let frame = frame(tilt);
        let bounds = projected_bounds(&mesh, &frame);
        let domain = rectangle(bounds);
        let levels: Vec<_> = (bounds.min.z.floor() as i32..=bounds.max.z.ceil() as i32)
            .map(|height| PlanarLevel::new(&contact, frame, f64::from(height)).unwrap())
            .collect();
        let (stack_errors, stack_unresolved) = timing(&format!("mold {tilt}°"), threads, || {
            pool.install(|| build_level_stack(&levels, domain, &TIMING_OPTIONS, &budget))
        });
        errors += stack_errors;
        unresolved += stack_unresolved;
    }
    assert_eq!(errors, 0);
    assert_eq!(unresolved, 0);
}

#[test]
#[ignore = "release timing of a four-radius closed shaft"]
fn level_stack_timing_shaft() {
    let mesh = shaft();
    let bvh = Bvh::new(&mesh);
    let budget = ToleranceBudget::finishing();
    let pool = ThreadPoolBuilder::new().build().unwrap();
    let mut failures = 0;
    for (name, shape) in shaft_cutters() {
        let cutter = Cutter::new(shape, 12.0).unwrap();
        let contact = LevelContact::new(&bvh, &cutter, ALLOWANCE, &budget).unwrap();
        let levels: Vec<_> = [6.8, 8.2, 9.5, 10.8]
            .into_iter()
            .map(|radius| {
                let chart =
                    CylinderLevel::new(&contact, Point3::ZERO, Vec3::X, Vec3::Y, radius).unwrap();
                let domain = Aabb2 {
                    min: Point2::new(-20.0, 0.0),
                    max: Point2::new(20.0, chart.period().unwrap()),
                };
                (chart, domain)
            })
            .collect();
        let (errors, unresolved) = timing(
            &format!("shaft, four radii, {name}"),
            pool.current_num_threads(),
            || pool.install(|| build_level_stack_with_domains(&levels, &TIMING_OPTIONS, &budget)),
        );
        failures += errors + unresolved;
    }
    assert_eq!(failures, 0);
}

fn shaft_cutters() -> [(&'static str, CutterShape); 5] {
    [
        ("ball", CutterShape::Ball { diameter: 6.0 }),
        ("flat", CutterShape::Flat { diameter: 6.0 }),
        (
            "bull",
            CutterShape::Bull {
                diameter: 6.0,
                corner_radius: 0.5,
            },
        ),
        (
            "tapered ball",
            CutterShape::TaperedBall {
                ball_diameter: 2.0,
                half_angle: 0.15,
                length: 12.0,
            },
        ),
        (
            "drill",
            CutterShape::Drill {
                diameter: 5.0,
                point_angle: 2.0,
            },
        ),
    ]
}

#[test]
fn shaft_non_ball_angular_intervals_match_independent_gouge() {
    use chipwise_contact::{GougeTool, level::FibreDirection};
    use chipwise_cutter::{Profile, ProfileSegment, SegmentRole};

    struct Oracle(Profile);
    impl GougeTool for Oracle {
        fn cutting_profile(&self) -> &Profile {
            &self.0
        }
    }

    let mesh = shaft();
    let bvh = Bvh::new(&mesh);
    let budget = ToleranceBudget::finishing();
    let mut scene = ClearanceScene::new();
    scene.add_part("shaft", &mesh, 0.0, 0.0).unwrap();
    // The last coordinate hit a separating-plane failure on the 9.5 mm
    // drill chart near s=12.934 mm despite a positive static clearance.
    let xs = [-12.03, -6.83, 0.17, 9.17, -3.682_378_654_674_989_7];
    for (name, shape) in shaft_cutters().into_iter().skip(1) {
        let cutter = Cutter::new(shape, 12.0).unwrap();
        let offset = cutter.profile().offset(ALLOWANCE).unwrap();
        let cutting = offset
            .segments()
            .iter()
            .map(|segment| match *segment {
                ProfileSegment::Line { start, end, .. } => ProfileSegment::Line {
                    start,
                    end,
                    role: SegmentRole::Cutting,
                },
                ProfileSegment::Arc {
                    start,
                    end,
                    center,
                    ccw,
                    ..
                } => ProfileSegment::Arc {
                    start,
                    end,
                    center,
                    ccw,
                    role: SegmentRole::Cutting,
                },
            })
            .collect();
        let oracle = Oracle(Profile::new(cutting).unwrap());
        let contact = LevelContact::new(&bvh, &cutter, ALLOWANCE, &budget).unwrap();
        let mut checked = [0; 2];
        for radius in [8.2, 9.5] {
            let chart =
                CylinderLevel::new(&contact, Point3::ZERO, Vec3::X, Vec3::Y, radius).unwrap();
            let period = chart.period().unwrap();
            let fibres = chart.fibres(FibreDirection::Y, &xs, [0.0, period]).unwrap();
            for (x, fibre) in xs.into_iter().zip(fibres) {
                assert!(
                    fibre.unresolved.is_empty(),
                    "{name} R={radius} x={x}: {fibre:?}"
                );
                let mut phases: Vec<_> = (0..8)
                    .map(|i| period * (f64::from(i) + 0.3125) / 8.0)
                    .collect();
                if name == "drill" && radius == 9.5 && x == xs[4] {
                    phases.extend([12.933_75, 12.95, 12.98]);
                }
                let poses: Vec<_> = phases
                    .iter()
                    .map(|&s| chart.pose(Point2::new(x, s)).unwrap())
                    .collect();
                for (s, report) in phases
                    .into_iter()
                    .zip(gouge_batch(&scene, &oracle, &poses, 0.001))
                {
                    let report = report.unwrap();
                    let classified = if report.min_distance < -0.001 {
                        Some(true)
                    } else if report.lower_bound > 0.001 {
                        Some(false)
                    } else {
                        None
                    };
                    if let Some(expected) = classified {
                        let actual = fibre.blocked.iter().any(|&[lo, hi]| (lo..=hi).contains(&s));
                        assert_eq!(
                            actual, expected,
                            "{name} R={radius} x={x} s={s}: {report:?}"
                        );
                        checked[usize::from(expected)] += 1;
                    }
                }
            }
        }
        assert!(checked[0] > 0 && checked[1] > 0, "{name}: {checked:?}");
        println!(
            "{name} shaft gouge comparisons: {} clear, {} blocked",
            checked[0], checked[1]
        );
    }
}
