#[path = "../src/clearance/test_support/mod.rs"]
mod clearance_support;

use std::f64::consts::TAU;

use chipwise_contact::{
    ContactError, Locator, ToolPose, gouge, gouge_batch,
    level::{
        CylinderLevel, Fibre, FibreDirection, LevelChart, LevelContact, LevelOptions, PlanarLevel,
        build_level, build_level_stack_with_domains,
    },
};
use chipwise_cutter::{Cutter, CutterShape, Profile, ProfilePoint, ProfileSegment, SegmentRole};
use chipwise_geom::{
    Aabb2, Bvh, Chart, FaceId, FaceInfo, MeshBuildOptions, Part, Point2, Point3, Rigid,
    SurfaceHint, TriMesh, Unit3, Vec3,
    glam::DQuat,
    plane2d::Containment,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use clearance_support::{box_mesh, mold::Seed, part};
use rayon::ThreadPoolBuilder;

fn mesh(vertices: Vec<Point3>, triangles: Vec<[u32; 3]>) -> TriMesh {
    TriMesh::new(
        vertices,
        triangles.clone(),
        vec![FaceId(0); triangles.len()],
        vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap()
}

fn boxes(bounds: &[(Point3, Point3)]) -> TriMesh {
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for &(min, max) in bounds {
        let cube = box_mesh(min, max);
        let base = vertices.len() as u32;
        vertices.extend_from_slice(cube.vertices());
        triangles.extend(cube.triangles().iter().map(|tri| tri.map(|i| i + base)));
    }
    mesh(vertices, triangles)
}

fn seamed(cube: &TriMesh) -> TriMesh {
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for i in 0..cube.triangles().len() {
        let triangle = cube.triangle(i as u32).unwrap();
        let middle = triangle.iter().copied().sum::<Point3>() / 3.0;
        let base = vertices.len() as u32;
        // Every triangle has independent vertices and a gap along every edge.
        vertices.extend(triangle.map(|p| p.lerp(middle, 0.0001)));
        triangles.push([base, base + 1, base + 2]);
    }
    mesh(vertices, triangles)
}

fn flat(diameter: f64, length: f64) -> Cutter {
    Cutter::new(CutterShape::Flat { diameter }, length).unwrap()
}

fn frame() -> Rigid<Chart, Part> {
    Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap()
}

#[test]
fn separate_bosses_and_burial_with_and_without_seams() {
    let twin = boxes(&[
        (Point3::new(-8.0, -3.0, -1.0), Point3::new(-4.0, 3.0, 4.0)),
        (Point3::new(4.0, -3.0, -1.0), Point3::new(8.0, 3.0, 4.0)),
    ]);
    let cutter = flat(2.0, 2.0);
    let budget = ToleranceBudget::finishing();
    let bvh = Bvh::new(&twin);
    let contact = LevelContact::new(&bvh, &cutter, 0.0, &budget).unwrap();
    let result = contact
        .blocked_fibres(&[Point3::ZERO], Vec3::Z, Vec3::X, [-12.0, 12.0])
        .unwrap();
    let fibre = &result[0];
    assert!(fibre.unresolved.is_empty(), "{fibre:?}");
    assert_eq!(fibre.blocked.len(), 2, "{fibre:?}");
    for (actual, expected) in fibre.blocked.iter().zip([[-9.0, -3.0], [3.0, 9.0]]) {
        for (a, b) in actual.iter().zip(expected) {
            assert!((a - b).abs() <= 1e-6, "{fibre:?}");
        }
    }

    let solid = box_mesh(Point3::splat(-10.0), Point3::splat(10.0));
    let with_gaps = seamed(&solid);
    assert!(solid.is_closed());
    assert!(!with_gaps.is_closed());
    for workpiece in [&solid, &with_gaps] {
        let bvh = Bvh::new(workpiece);
        let locator = Locator::new(&bvh, &cutter, 0.0, &budget).unwrap();
        let surface = locator
            .locate_push_fibres(&[Point3::ZERO], Unit3::Z, Unit3::X, [-2.0, 2.0])
            .unwrap();
        assert!(!surface[0].from_min.as_ref().unwrap().touched);
        assert!(!surface[0].from_max.as_ref().unwrap().touched);
        let contact = LevelContact::new(&bvh, &cutter, 0.0, &budget).unwrap();
        let material = contact
            .blocked_fibres(&[Point3::ZERO], Vec3::Z, Vec3::X, [-2.0, 2.0])
            .unwrap();
        assert!(material[0].unresolved.is_empty(), "{material:?}");
        assert_eq!(material[0].blocked, vec![[-2.0, 2.0]]);
    }
}

#[test]
fn flat_floor_grazing_is_free_with_and_without_allowance() {
    let floor = box_mesh(Point3::new(-5.0, -5.0, -2.0), Point3::new(5.0, 5.0, 0.0));
    let bvh = Bvh::new(&floor);
    let cutter = flat(2.0, 2.0);
    // Keep the numerical threshold below the 1e-6 mm perturbation.
    let budget = ToleranceBudget::finishing().scaled_to(1e-6).unwrap();
    for allowance in [0.0, 0.3] {
        let contact = LevelContact::new(&bvh, &cutter, allowance, &budget).unwrap();
        let guides = [-1e-6, 0.0, 1e-6].map(|dz| Point3::Z * (allowance + dz));
        let result = contact
            .blocked_fibres(&guides, Vec3::Z, Vec3::X, [-2.0, 2.0])
            .unwrap();
        for (guide, expected) in guides.into_iter().zip([true, false, false]) {
            let pose = ToolPose {
                tip: guide,
                axis: Unit3::Z,
            };
            assert_eq!(contact.blocked_at(pose).unwrap(), expected, "{pose:?}");
        }
        assert!(
            result.iter().all(|fibre| fibre.unresolved.is_empty()),
            "{result:?}"
        );
        assert_eq!(result[0].blocked, vec![[-2.0, 2.0]], "{result:?}");
        assert!(
            result[1].blocked.is_empty() && result[2].blocked.is_empty(),
            "{result:?}"
        );
    }
}

#[test]
fn a_fibre_parallel_to_a_grazed_wall_stays_clear() {
    let stock = box_mesh(Point3::splat(-5.0), Point3::splat(5.0));
    let bvh = Bvh::new(&stock);
    let cutter = flat(2.0, 2.0);
    let budget = ToleranceBudget::finishing().scaled_to(1e-6).unwrap();
    let contact = LevelContact::new(&bvh, &cutter, 0.0, &budget).unwrap();
    let guides = [-1e-6, 0.0, 1e-6].map(|dy| Point3::Y * (6.0 + dy));
    let result = contact
        .blocked_fibres(&guides, Vec3::Z, Vec3::X, [-2.0, 2.0])
        .unwrap();
    assert!(
        result.iter().all(|fibre| fibre.unresolved.is_empty()),
        "{result:?}"
    );
    assert_eq!(result[0].blocked, vec![[-2.0, 2.0]], "{result:?}");
    assert!(
        result[1].blocked.is_empty() && result[2].blocked.is_empty(),
        "{result:?}"
    );
}

#[test]
fn a_triangle_in_a_shoulder_plane_penetrates_only_the_throat() {
    let cutter = Cutter::new(
        CutterShape::TSlot {
            diameter: 8.0,
            width: 2.5,
            neck_diameter: 4.0,
        },
        12.0,
    )
    .unwrap();
    let budget = ToleranceBudget::finishing();
    for lateral in [1.5, 3.0] {
        let plate = mesh(
            vec![
                Point3::new(-1.0, lateral, 2.5),
                Point3::new(1.0, lateral, 2.5),
                Point3::new(0.0, lateral + 0.1, 2.5),
            ],
            vec![[0, 1, 2]],
        );
        let bvh = Bvh::new(&plate);
        let contact = LevelContact::new(&bvh, &cutter, 0.0, &budget).unwrap();
        for (height, expected) in [(-1e-6, lateral < 2.0), (0.0, lateral < 2.0), (1e-6, true)] {
            let tip = Point3::Z * height;
            let fibres = contact
                .blocked_fibres(&[tip], Vec3::Z, Vec3::X, [-10.0, 10.0])
                .unwrap();
            assert!(
                fibres[0].unresolved.is_empty(),
                "{height}, {lateral}, {fibres:?}"
            );
            assert_eq!(
                !fibres[0].blocked.is_empty(),
                expected,
                "{height}, {lateral}"
            );
            assert_eq!(
                contact
                    .blocked_at(ToolPose {
                        tip,
                        axis: Unit3::Z
                    })
                    .unwrap(),
                expected
            );
        }
    }
}

#[test]
fn one_triangle_and_concave_meridian_yield_two_intervals() {
    let p = ProfilePoint::new;
    let role = SegmentRole::Cutting;
    let profile = Profile::new(vec![
        ProfileSegment::Line {
            start: p(0.0, 0.0),
            end: p(2.0, 0.0),
            role,
        },
        ProfileSegment::Arc {
            start: p(2.0, 0.0),
            end: p(2.0, 4.0),
            center: p(3.5, 2.0),
            ccw: false,
            role,
        },
    ])
    .unwrap();
    let workpiece = mesh(
        vec![
            Point3::new(-6.0, 1.3, 0.0),
            Point3::new(6.0, 1.3, 4.0),
            Point3::new(0.05, 1.3, 2.0),
        ],
        vec![[0, 1, 2]],
    );
    let bvh = Bvh::new(&workpiece);
    let budget = ToleranceBudget::finishing();
    let contact = LevelContact::from_profile(&bvh, &profile, 0.0, &budget).unwrap();
    let result = contact
        .blocked_fibres(&[Point3::ZERO], Vec3::Z, Vec3::X, [-10.0, 10.0])
        .unwrap();
    let fibre = &result[0];
    assert!(fibre.unresolved.is_empty(), "{fibre:?}");
    assert_eq!(fibre.blocked.len(), 2, "{fibre:?}");

    // At each height the triangle's cross-section is [x, x + width]
    // at y = 1.3. The tool disc contributes one independent aperture
    // in fibre t. The two height ranges are separated by r(z) <= 1.3.
    let mut reference = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
    for sample in 0..=40_000 {
        let h = -2.0 + f64::from(sample) / 10_000.0;
        let radius = 3.5 - (6.25 - h * h).sqrt();
        if radius <= 1.3 {
            continue;
        }
        let aperture = (radius * radius - 1.3_f64.powi(2)).sqrt();
        let x = 3.0 * h;
        let width = 0.05 * (1.0 - 0.5 * h.abs());
        let interval = &mut reference[usize::from(h > 0.0)];
        interval[0] = interval[0].min(x - aperture);
        interval[1] = interval[1].max(x + width + aperture);
    }
    let mut max_error = 0.0_f64;
    for (&actual, expected) in fibre.blocked.iter().zip(reference) {
        assert!(
            actual[0] <= expected[0] + 1e-9 && actual[1] >= expected[1] - 1e-9,
            "{fibre:?}, sampled bounds {reference:?}"
        );
        for (a, b) in actual.into_iter().zip(expected) {
            let error = (a - b).abs();
            max_error = max_error.max(error);
            assert!(
                error <= 2.0 * contact.numerical_tolerance(),
                "{fibre:?}, reference {reference:?}"
            );
        }
    }
    println!("concave meridian, 2 intervals, max sampled |dt| {max_error:.3e} mm");
}

#[test]
fn mold_fibre_ends_match_locate_and_seeded_gouge_bisection() {
    let mesh = clearance_support::mold::mold();
    let bvh = Bvh::new(&mesh);
    let allowance = 0.3;
    let scene = part(&mesh, allowance);
    let cutter = Cutter::new(CutterShape::Ball { diameter: 6.0 }, 12.0).unwrap();
    let budget = ToleranceBudget::finishing();
    let locator = Locator::new(&bvh, &cutter, allowance, &budget).unwrap();
    let contact = LevelContact::new(&bvh, &cutter, allowance, &budget).unwrap();
    let tol = locator.numerical_tolerance();
    let limits = [-65.0, 65.0];
    let mut seed = Seed(0x5750_3131_6669_6272);
    let guides: Vec<_> = (0..8)
        .map(|i| {
            let y = -39.0 + 78.0 * (i as f64 + seed.uniform()) / 8.0;
            let z = [17.5, 27.75, 30.25, 32.5][i % 4];
            Point3::new(0.0, y, z)
        })
        .collect();
    let expected = locator
        .locate_push_fibres(&guides, Unit3::Z, Unit3::X, limits)
        .unwrap();
    let actual = contact
        .blocked_fibres(&guides, Vec3::Z, Vec3::X, limits)
        .unwrap();
    let mut max_locate_error = 0.0_f64;
    let mut max_gouge_error = 0.0_f64;
    let mut transitions = 0;
    let contains = |ranges: &[[f64; 2]], t| ranges.iter().any(|&[lo, hi]| lo < t && t < hi);
    for ((guide, fibre), expected) in guides.into_iter().zip(actual).zip(expected) {
        assert!(fibre.unresolved.is_empty(), "{guide:?}: {fibre:?}");
        let lo = expected.from_min.unwrap();
        let hi = expected.from_max.unwrap();
        assert_eq!(lo.touched, !fibre.blocked.is_empty(), "{guide:?}");
        assert_eq!(hi.touched, lo.touched, "{guide:?}");
        let clearance = |t| ToolPose {
            tip: guide + t * Vec3::X,
            axis: Unit3::Z,
        };
        if let (Some(first), Some(last)) = (fibre.blocked.first(), fibre.blocked.last()) {
            for (actual, expected) in [(first[0], lo.t), (last[1], hi.t)] {
                let error = (actual - expected).abs();
                max_locate_error = max_locate_error.max(error);
                assert!(error <= tol, "{guide:?}: {actual} vs locate {expected}");
            }
        }
        // This scan has its own sample phase and brackets. It can miss runs
        // shorter than the sample spacing, so every detected transition is
        // checked in addition to the classification of all scan points.
        let samples: Vec<_> = (0..=130)
            .map(|i| limits[0] + f64::from(i) * (limits[1] - limits[0]) / 130.0)
            .collect();
        let poses: Vec<_> = samples.iter().copied().map(clearance).collect();
        let reports = gouge_batch(&scene, &cutter, &poses, tol / 4.0);
        let signs: Vec<_> = reports
            .into_iter()
            .zip(&samples)
            .map(|(report, &t)| {
                let distance = report.unwrap().min_distance;
                if distance.abs() > tol {
                    assert_eq!(
                        contains(&fibre.blocked, t),
                        distance < 0.0,
                        "{guide:?}, t {t}, distance {distance}: {fibre:?}"
                    );
                }
                distance < 0.0
            })
            .collect();
        for (pair, signs) in samples.windows(2).zip(signs.windows(2)) {
            if signs[0] == signs[1] {
                continue;
            }
            let (mut lo, mut hi) = (pair[0], pair[1]);
            for _ in 0..25 {
                let mid = lo.midpoint(hi);
                let report = gouge(&scene, &cutter, clearance(mid), tol / 4.0).unwrap();
                if (report.min_distance < 0.0) == signs[0] {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            let root = lo.midpoint(hi);
            let error = fibre
                .blocked
                .iter()
                .map(|interval| (interval[usize::from(signs[0])] - root).abs())
                .fold(f64::INFINITY, f64::min);
            let boundary_distance = fibre
                .blocked
                .iter()
                .map(|interval| interval[usize::from(signs[0])])
                .min_by(|a, b| (a - root).abs().total_cmp(&(b - root).abs()))
                .map(|t| {
                    gouge(&scene, &cutter, clearance(t), tol / 4.0)
                        .unwrap()
                        .min_distance
                });
            assert!(
                error <= 2.0 * tol && boundary_distance.is_some_and(|d| d >= -tol),
                "{guide:?}: gouge root {root:.9}, error {error:.3e}, distance {boundary_distance:?}: {fibre:?}"
            );
            transitions += 1;
            max_gouge_error = max_gouge_error.max(error);
        }
    }
    assert!(transitions >= 12, "{transitions} gouge transitions");
    println!(
        "{transitions} independent mold gouge crossings, max locate |dt| {max_locate_error:.3e} mm, max gouge |dt| {max_gouge_error:.3e} mm"
    );
}

#[test]
fn fibre_inputs_and_empty_mesh() {
    let empty = mesh(Vec::new(), Vec::new());
    let bvh = Bvh::new(&empty);
    let budget = ToleranceBudget::finishing();
    let cutter = flat(2.0, 2.0);
    let contact = LevelContact::new(&bvh, &cutter, 0.0, &budget).unwrap();
    let limits = [-2.0, 2.0];
    let guides = [Point3::ZERO];
    let cast = |axis, direction| contact.blocked_fibres(&guides, axis, direction, limits);
    for bad in [Vec3::NAN, Vec3::splat(f64::INFINITY)] {
        for result in [
            cast(bad, Vec3::X),
            cast(Vec3::Z, bad),
            contact.blocked_fibres(&[bad], Vec3::Z, Vec3::X, limits),
        ] {
            assert!(matches!(result, Err(ContactError::NonFinite { .. })));
        }
    }
    assert!(matches!(
        cast(Vec3::ZERO, Vec3::X),
        Err(ContactError::ZeroDirection { .. })
    ));
    assert!(matches!(
        cast(Vec3::Z, Vec3::ZERO),
        Err(ContactError::ZeroDirection { .. })
    ));
    assert!(matches!(
        cast(Vec3::Z, Vec3::Z),
        Err(ContactError::InvalidPushDirection { .. })
    ));
    assert!(matches!(
        contact.blocked_fibres(&guides, Vec3::Z, Vec3::X, [2.0, -2.0]),
        Err(ContactError::InvalidInterval { .. })
    ));
    for bad in [f64::NAN, f64::INFINITY] {
        assert!(matches!(
            contact.blocked_fibres(&guides, Vec3::Z, Vec3::X, [-2.0, bad]),
            Err(ContactError::NonFinite { .. })
        ));
    }
    let result = cast(Vec3::Z, Vec3::X).unwrap();
    assert_eq!(result.len(), 1);
    assert!(result[0].blocked.is_empty() && result[0].unresolved.is_empty());
}

#[test]
fn empty_air_and_buried_levels_and_invalid_chart_inputs() {
    let stock = box_mesh(Point3::splat(-10.0), Point3::splat(10.0));
    let empty = mesh(Vec::new(), Vec::new());
    let budget = ToleranceBudget::finishing();
    let cutter = flat(2.0, 2.0);
    let domain = Aabb2 {
        min: Point2::splat(-2.0),
        max: Point2::splat(2.0),
    };
    let options = LevelOptions {
        initial_spacing: 1.0,
        min_feature: 1.0,
    };
    for (workpiece, height, buried) in [
        (&empty, 0.0, false),
        (&stock, 12.0, false),
        (&stock, 0.0, true),
    ] {
        let bvh = Bvh::new(workpiece);
        let contact = LevelContact::new(&bvh, &cutter, 0.0, &budget).unwrap();
        let chart = PlanarLevel::new(&contact, frame(), height).unwrap();
        assert_eq!(chart.blocked(Point2::ZERO).unwrap(), buried);
        let level = build_level(&chart, domain, &options, &budget).unwrap();
        assert!(level.unresolved.is_empty(), "{:?}", level.unresolved);
        let blocked = level.blocked.unwrap();
        let free = level.free.unwrap();
        let blocked_area = if buried { 16.0 } else { 0.0 };
        let free_area = 16.0 - blocked_area;
        assert!((blocked.area() - blocked_area).abs() < 1e-12);
        assert!((free.area() - free_area).abs() < 1e-12);
        if !buried {
            assert!(level.loops.is_empty());
        }

        for radius in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(CylinderLevel::new(&contact, Point3::ZERO, Vec3::X, Vec3::Z, radius).is_err());
        }
        for axis in [Vec3::ZERO, Vec3::Z, Vec3::NAN] {
            assert!(CylinderLevel::new(&contact, Point3::ZERO, axis, Vec3::Z, 2.0).is_err());
        }
        assert!(PlanarLevel::new(&contact, frame(), f64::INFINITY).is_err());
        assert!(chart.blocked(Point2::NAN).is_err());
        for options in [
            LevelOptions {
                initial_spacing: f64::NAN,
                ..options
            },
            LevelOptions {
                min_feature: 0.0,
                ..options
            },
        ] {
            assert!(matches!(
                build_level(&chart, domain, &options, &budget),
                Err(ContactError::InvalidGrid { .. })
            ));
        }
    }
}

#[test]
fn minimum_feature_finds_small_off_grid_boss_and_results_are_thread_stable() {
    let center = Point2::new(0.071, -0.047);
    let boss = box_mesh(
        (center - Point2::splat(0.010)).extend(-0.01),
        (center + Point2::splat(0.010)).extend(0.04),
    );
    let bvh = Bvh::new(&boss);
    let cutter = flat(0.012, 0.02);
    let budget = ToleranceBudget::finishing();
    let contact = LevelContact::new(&bvh, &cutter, 0.0, &budget).unwrap();
    let chart = PlanarLevel::new(&contact, frame(), 0.0).unwrap();
    let domain = Aabb2 {
        min: Point2::splat(-0.20),
        max: Point2::splat(0.20),
    };
    let options = LevelOptions {
        initial_spacing: 0.20,
        min_feature: 0.025,
    };
    let guides: Vec<_> = (0..195)
        .map(|i| Vec3::Y * (-0.25 + f64::from(i) / 400.0))
        .collect();
    let mut previous = None;
    for threads in [1, 2, 8] {
        let pool = ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let (fibres, level) = pool.install(|| {
            (
                contact
                    .blocked_fibres(&guides, Vec3::Z, Vec3::X, [-0.2, 0.2])
                    .unwrap(),
                build_level(&chart, domain, &options, &budget).unwrap(),
            )
        });
        assert!(level.unresolved.is_empty(), "{:?}", level.unresolved);
        assert_eq!(level.loops.len(), 1);
        assert_eq!(
            level.blocked.as_ref().unwrap().contains(center, 0.0),
            Containment::Inside
        );
        let bytes = serde_json::to_vec(&(fibres, level)).unwrap();
        if let Some(expected) = &previous {
            assert_eq!(&bytes, expected, "{threads} threads");
        }
        previous = Some(bytes);
    }
}

struct AnnularChart {
    center: Point2,
}

impl LevelChart for AnnularChart {
    fn period(&self) -> Option<f64> {
        None
    }

    fn pose(&self, point: Point2) -> Result<ToolPose, ContactError> {
        Ok(ToolPose {
            tip: point.extend(0.0),
            axis: Unit3::Z,
        })
    }

    fn fibres(
        &self,
        direction: FibreDirection,
        fixed: &[f64],
        limits: [f64; 2],
    ) -> Result<Vec<Fibre>, ContactError> {
        let (origin, center) = match direction {
            FibreDirection::X => (self.center.x, self.center.y),
            FibreDirection::Y => (self.center.y, self.center.x),
        };
        Ok(fixed
            .iter()
            .map(|&position| {
                let offset = position - center;
                let half_chord = |r: f64| {
                    let square = r * r - offset * offset;
                    (square > 0.0).then(|| square.sqrt())
                };
                let mut blocked = Vec::new();
                let mut push = |lo: f64, hi: f64| {
                    let lo = (origin + lo).max(limits[0]);
                    let hi = (origin + hi).min(limits[1]);
                    if lo < hi {
                        blocked.push([lo, hi]);
                    }
                };
                if let Some(outer) = half_chord(3.0) {
                    if let Some(hole) = half_chord(2.0) {
                        push(-outer, -hole);
                        if let Some(island) = half_chord(1.0) {
                            push(-island, island);
                        }
                        push(hole, outer);
                    } else {
                        push(-outer, outer);
                    }
                }
                Fibre {
                    blocked,
                    unresolved: Vec::new(),
                }
            })
            .collect())
    }

    fn blocked(&self, point: Point2) -> Result<bool, ContactError> {
        let r = point.distance(self.center);
        Ok(r < 1.0 || (r > 2.0 && r < 3.0))
    }

    fn cell_status(&self, bounds: Aabb2) -> Result<Option<bool>, ContactError> {
        let near = self
            .center
            .distance_squared(self.center.clamp(bounds.min, bounds.max));
        let far = (bounds.min - self.center)
            .abs()
            .max((bounds.max - self.center).abs())
            .length_squared();
        Ok(if far < 1.0 || (near > 4.0 && far < 9.0) {
            Some(true)
        } else if near >= 9.0 || (near >= 1.0 && far <= 4.0) {
            Some(false)
        } else {
            None
        })
    }
}

#[test]
fn generic_chart_builds_explicit_three_depth_nesting() {
    let chart = AnnularChart {
        center: Point2::new(0.17, 0.13),
    };
    let budget = ToleranceBudget::finishing();
    let domain = Aabb2 {
        min: Point2::new(-4.2, -4.1),
        max: Point2::new(4.4, 4.3),
    };
    let options = LevelOptions {
        initial_spacing: 0.45,
        min_feature: 0.8,
    };
    let level = build_level(&chart, domain, &options, &budget).unwrap();
    assert!(level.unresolved.is_empty(), "{:?}", level.unresolved);
    assert_eq!(level.stats.loop_count, 3);
    assert_eq!(level.loops.len(), 3);
    let areas: Vec<_> = level
        .loops
        .iter()
        .map(|path| {
            assert_eq!(path.winding, 0);
            assert_eq!(path.chart.first(), path.chart.last());
            assert_eq!(path.tips.points().first(), path.tips.points().last());
            assert_eq!(path.tips.points().len(), path.axes.len());
            path.chart
                .windows(2)
                .map(|edge| edge[0].perp_dot(edge[1]))
                .sum::<f64>()
                / 2.0
        })
        .collect();
    let mut order = [0, 1, 2];
    order.sort_by(|&a, &b| areas[b].abs().total_cmp(&areas[a].abs()));
    let [outer, hole, island] = order;
    assert!(areas[outer] > 0.0 && areas[hole] < 0.0 && areas[island] > 0.0);
    assert_eq!(level.loops[outer].parent, None);
    assert_eq!(level.loops[hole].parent, Some(outer));
    assert_eq!(level.loops[island].parent, Some(hole));
    let contact_bound = level.stats.max_chord_deviation;
    assert!(contact_bound <= budget.share(ToleranceStage::Contact));
    for (index, radius) in [(outer, 3.0), (hole, 2.0), (island, 1.0)] {
        for edge in level.loops[index].chart.windows(2) {
            let radial_error = (edge[0].midpoint(edge[1]).distance(chart.center) - radius).abs();
            assert!(radial_error <= contact_bound + 1e-12);
        }
    }
    let blocked = level.blocked.unwrap();
    let free = level.free.unwrap();
    for (distance, expected) in [
        (0.5, Containment::Inside),
        (1.5, Containment::Outside),
        (2.5, Containment::Inside),
        (3.5, Containment::Outside),
    ] {
        let point = chart.center + Point2::X * distance;
        assert_eq!(blocked.contains(point, 0.0), expected);
        assert_ne!(free.contains(point, 0.0), expected);
    }
}

struct WindingChart(f64);

impl LevelChart for WindingChart {
    fn period(&self) -> Option<f64> {
        Some(TAU * self.0)
    }

    fn pose(&self, point: Point2) -> Result<ToolPose, ContactError> {
        let angle = point.y.rem_euclid(TAU * self.0) / self.0;
        let (sine, cosine) = angle.sin_cos();
        let radial = Point3::new(0.0, cosine, sine);
        Ok(ToolPose {
            tip: point.x * Point3::X + self.0 * radial,
            axis: Unit3::new(radial).unwrap(),
        })
    }

    fn lift_chord_deviation(&self, from: Point2, to: Point2) -> f64 {
        (to.y - from.y).powi(2) / (8.0 * self.0)
    }

    fn fibres(
        &self,
        direction: FibreDirection,
        fixed: &[f64],
        limits: [f64; 2],
    ) -> Result<Vec<Fibre>, ContactError> {
        fixed
            .iter()
            .map(|&coordinate| {
                let [lo, hi] = match direction {
                    FibreDirection::X => [limits[0].max(-0.45), limits[1].min(0.65)],
                    FibreDirection::Y if self.blocked(Point2::new(coordinate, 0.0))? => limits,
                    FibreDirection::Y => return Ok(Fibre::default()),
                };
                Ok(Fibre {
                    blocked: (lo < hi).then_some([lo, hi]).into_iter().collect(),
                    unresolved: Vec::new(),
                })
            })
            .collect()
    }

    fn blocked(&self, point: Point2) -> Result<bool, ContactError> {
        Ok(-0.45 < point.x && point.x < 0.65)
    }
}

#[test]
fn periodic_level_stack_is_thread_stable() {
    let budget = ToleranceBudget::finishing();
    let options = LevelOptions {
        initial_spacing: 0.65,
        min_feature: 1.0,
    };
    let levels = [1.5, 2.0].map(|radius| {
        (
            WindingChart(radius),
            Aabb2 {
                min: Point2::new(-2.0, 0.31),
                max: Point2::new(2.0, 0.31 + TAU * radius),
            },
        )
    });
    let mut previous = None;
    for threads in [1, 2, 8] {
        let pool = ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let results = pool.install(|| build_level_stack_with_domains(&levels, &options, &budget));
        for (result, (chart, _)) in results.iter().zip(&levels) {
            let level = result.as_ref().unwrap();
            assert!(level.unresolved.is_empty(), "{:?}", level.unresolved);
            let mut turns: Vec<_> = level.loops.iter().map(|path| path.winding).collect();
            turns.sort_unstable();
            assert_eq!(turns, [-1, 1]);
            for path in &level.loops {
                let first = path.chart.first().unwrap();
                let last = path.chart.last().unwrap();
                assert_eq!(
                    last.y,
                    first.y + f64::from(path.winding) * chart.period().unwrap()
                );
                assert_eq!(path.tips.points().first(), path.tips.points().last());
                assert_eq!(path.axes.first(), path.axes.last());
                for chord in path.tips.points().windows(2) {
                    let mid = chord[0].midpoint(chord[1]);
                    let sagitta = (mid.y.hypot(mid.z) - chart.0).abs();
                    assert!(sagitta <= budget.share(ToleranceStage::Contact));
                }
            }
        }
        let bytes = serde_json::to_vec(&results).unwrap();
        if let Some(expected) = &previous {
            assert_eq!(&bytes, expected, "{threads} threads");
        }
        previous = Some(bytes);
    }
}

#[test]
fn stopped_planar_casts_never_return_a_partial_level() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let mesh = box_mesh(Point3::splat(-1.0), Point3::splat(1.0));
    let bvh = Bvh::new(&mesh);
    let cutter = Cutter::new(CutterShape::Ball { diameter: 1.0 }, 4.0).unwrap();
    let budget = ToleranceBudget::finishing();
    let contact = LevelContact::new(&bvh, &cutter, 0.0, &budget).unwrap();
    let stop = AtomicBool::new(false);
    let make = || PlanarLevel::new(&contact, frame(), 0.5).unwrap();
    let level = make().with_stop(&stop);
    let cast =
        |level: &PlanarLevel<'_, '_>| level.fibres(FibreDirection::X, &[0.0, 0.5], [-2.0, 2.0]);
    let before = cast(&level).unwrap();
    assert!(!before[0].blocked.is_empty());
    stop.store(true, Ordering::Relaxed);
    assert!(matches!(cast(&level), Err(ContactError::Stopped { .. })));
    assert!(matches!(
        level.linear_fibre(Point2::ZERO, Point2::X),
        Err(ContactError::Stopped { .. })
    ));
    let bounds = Aabb2::from_points([Point2::splat(-2.0), Point2::splat(2.0)]);
    assert!(matches!(
        build_level(&level, bounds, &LevelOptions::default(), &budget),
        Err(ContactError::Stopped { .. })
    ));
    assert_eq!(cast(&make()).unwrap(), before);
}

#[test]
fn tilted_ball_packet_covers_the_next_guide_and_the_upper_flank() {
    let tool = Cutter::new(CutterShape::Ball { diameter: 2.0 }, 5.0).unwrap();
    let budget = ToleranceBudget::finishing();
    for tilt in [0.0, 0.68] {
        let turn = DQuat::from_rotation_x(tilt);
        let world = |p| Vec3::new(127.0, -61.0, 930.0) + turn * p;
        // The first small ledge lies below the equator. The second can
        // only touch the cylindrical part of the tool above the sphere.
        let local = boxes(&[
            (Point3::new(-0.1, -0.2, -0.1), Point3::new(0.1, 0.0, 0.0)),
            (Point3::new(3.0, -0.2, 3.0), Point3::new(3.2, 0.0, 3.1)),
        ]);
        let work = mesh(
            local.vertices().iter().copied().map(world).collect(),
            local.triangles().to_vec(),
        );
        let bvh = Bvh::new(&work);
        let contact = LevelContact::new(&bvh, &tool, 0.0, &budget).unwrap();
        let guides = [0.35, 0.10].map(|y| world(Point3::new(0.0, y, -0.01)));
        let cast = |guides: &[Point3]| {
            contact
                .blocked_fibres(guides, turn * Vec3::Z, Vec3::X, [-1.0, 5.0])
                .unwrap()
        };
        let together = cast(&guides);
        assert_eq!(together[0].blocked.len(), 1);
        assert_eq!(together[1].blocked.len(), 2);
        for (&guide, fibre) in guides.iter().zip(&together) {
            assert_eq!(cast(&[guide]), [fibre.clone()]);
            assert!(fibre.unresolved.is_empty());
        }
        let near = 0.1 + (1.0 - 0.99_f64.powi(2) - 0.1_f64.powi(2)).sqrt();
        let flank = (1.0 - 0.1_f64.powi(2)).sqrt();
        for (actual, expected) in together[1]
            .blocked
            .iter()
            .zip([[-near, near], [3.0 - flank, 3.2 + flank]])
        {
            for (a, b) in actual.iter().zip(expected) {
                assert!((a - b).abs() < contact.numerical_tolerance(), "{actual:?}");
            }
        }
    }
}
