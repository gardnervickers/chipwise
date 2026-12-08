//! Seeded full-envelope planar classification against independent gouge bounds.

#[path = "../src/clearance/test_support/mod.rs"]
mod clearance_support;

use std::f64::consts::TAU;

use chipwise_contact::level::{
    LevelChart, LevelContact, LevelLoop, LevelOptions, PlanarLevel, build_level,
};
use chipwise_contact::{GougeReport, gouge, gouge_batch};
use chipwise_cutter::{Cutter, CutterShape, Profile, ProfileSegment, SegmentRole};
use chipwise_geom::{
    Aabb2, Aabb3, Bvh, Chart, Part, Point2, Point3, PointIn, Rigid, Vec3,
    glam::DQuat,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use clearance_support::mold::{Seed, mold};

const BUDGET: ToleranceBudget = ToleranceBudget::finishing();
const SIGN_GUARD: f64 = 1e-7;

fn fully_cutting(shape: CutterShape) -> Cutter {
    const LENGTH: f64 = 12.0;
    let cutter = Cutter::new(shape, LENGTH).unwrap();
    let role = SegmentRole::Cutting;
    let segments = cutter
        .profile()
        .segments()
        .iter()
        .map(|&segment| match segment {
            ProfileSegment::Line { start, end, .. } => ProfileSegment::Line { start, end, role },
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
                role,
            },
        })
        .collect();
    Cutter::new(
        CutterShape::Generic(Profile::new(segments).unwrap()),
        LENGTH,
    )
    .unwrap()
}

fn random_frame(seed: &mut Seed) -> (Rigid<Chart, Part>, Vec3, f64) {
    let z = 2.0 * seed.uniform() - 1.0;
    let r = (1.0 - z * z).sqrt();
    let (sin, cos) = (TAU * seed.uniform()).sin_cos();
    let axis = Vec3::new(r * cos, r * sin, z);
    let roll = TAU * seed.uniform();
    let rotation = DQuat::from_rotation_arc(Vec3::Z, axis) * DQuat::from_rotation_z(roll);
    let frame = Rigid::from_rotation_translation(rotation, Point3::ZERO).unwrap();
    (frame, axis, roll)
}

fn loop_blocked(loops: &[LevelLoop], p: Point2) -> bool {
    let crossings = loops
        .iter()
        .flat_map(|boundary| boundary.chart.windows(2))
        .filter(|edge| {
            let [a, b] = [edge[0], edge[1]];
            (a.y > p.y) != (b.y > p.y) && (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x > p.x
        })
        .count();
    !crossings.is_multiple_of(2)
}

fn displaced_points(loops: &[LevelLoop], domain: Aabb2, seed: &mut Seed) -> Vec<Point2> {
    let segments: Vec<_> = loops
        .iter()
        .flat_map(|boundary| boundary.chart.windows(2))
        .collect();
    assert!(!segments.is_empty());
    (0..20)
        .flat_map(|i| {
            let edge = segments[(segments.len() as f64 * seed.uniform()) as usize];
            let middle = edge[0].lerp(edge[1], 0.15 + 0.7 * seed.uniform());
            let delta = edge[1] - edge[0];
            let normal = Point2::new(-delta.y, delta.x).normalize();
            let distance = match i {
                0 => 3e-5,
                1 => 1.0,
                _ => (3e-5_f64).powf(seed.uniform()),
            };
            [middle + normal * distance, middle - normal * distance]
        })
        .filter(|&p| p.cmpge(domain.min).all() && p.cmple(domain.max).all())
        .collect()
}

fn sign(report: &GougeReport) -> Option<bool> {
    if report.min_distance < -SIGN_GUARD {
        Some(true)
    } else if report.lower_bound >= -SIGN_GUARD {
        Some(false)
    } else {
        None
    }
}

/// One random plane through the mold for each allowance, for the suite.
#[test]
fn a_few_random_mold_planes_match_gouge_outside_the_certified_band() {
    check_random_mold_planes(1, [40, 25, 30]);
}

#[test]
#[ignore = "release oracle: 16 random planes through the mold, one for each of 8 cutters and 2 allowances"]
fn random_mold_planes_match_gouge_outside_the_certified_band() {
    check_random_mold_planes(8, [120, 120, 200]);
}

/// Build the blocked region on a random plane through the mold for the first
/// `cutters` of a shuffled list of eight cutter shapes, at each of two
/// allowances, and compare probes outside the certified band with gouge
/// queries. `least` is how many free, blocked and loop-displaced probes the
/// run must have classified.
fn check_random_mold_planes(cutters: usize, least: [usize; 3]) {
    let mesh = mold();
    let bvh = Bvh::new(&mesh);
    let shapes = [
        CutterShape::TSlot {
            diameter: 8.0,
            width: 2.5,
            neck_diameter: 4.0,
        },
        CutterShape::TaperedBall {
            ball_diameter: 2.0,
            half_angle: 0.15,
            length: 12.0,
        },
        CutterShape::TaperedFlat {
            tip_diameter: 2.0,
            half_angle: 0.12,
            length: 12.0,
        },
        CutterShape::Drill {
            diameter: 5.0,
            point_angle: 2.0,
        },
        CutterShape::Lollipop {
            diameter: 6.0,
            neck_diameter: 3.0,
        },
        CutterShape::Flat { diameter: 6.0 },
        CutterShape::Ball { diameter: 6.0 },
        CutterShape::Bull {
            diameter: 6.0,
            corner_radius: 0.7,
        },
    ];
    let options = LevelOptions {
        initial_spacing: 0.8,
        min_feature: 0.8,
    };
    let mut shape_order = std::array::from_fn::<_, 8, _>(|i| i);
    let mut inputs = Seed(0x34be_d16d_c4db_4181);
    let mut sampling = Seed(0x3058_4e41_ff5f_8d5f);
    let mut free_probes = 0;
    let mut blocked_probes = 0;
    let mut in_band_probes = 0;
    let mut displaced_probes = 0;
    let mut max_fibres = 0;
    for allowance in [0.0, 0.3] {
        let scene = clearance_support::part(&mesh, allowance);
        for i in (1..shape_order.len()).rev() {
            let j = ((i + 1) as f64 * inputs.uniform()) as usize;
            shape_order.swap(i, j);
        }
        for index in shape_order.into_iter().take(cutters) {
            let shape = &shapes[index];
            let cutter = fully_cutting(shape.clone());
            let (frame, axis, roll) = random_frame(&mut inputs);
            let inverse = frame.inverse();
            let bounds = Aabb3::from_points(
                mesh.vertices()
                    .iter()
                    .map(|&vertex| inverse.apply_point(PointIn::new(vertex)).into_inner()),
            );
            let h = bounds.min.z + (0.15 + 0.7 * inputs.uniform()) * bounds.extent().z;
            let domain = Aabb2 {
                min: bounds.min.truncate() - 5.31,
                max: bounds.max.truncate() + 5.79,
            };
            let label =
                format!("{shape:?}, allowance {allowance}, axis {axis:?}, roll {roll}, h {h}");
            let contact = LevelContact::new(&bvh, &cutter, allowance, &BUDGET).unwrap();
            let chart = PlanarLevel::new(&contact, frame, h).unwrap();
            let result = build_level(&chart, domain, &options, &BUDGET)
                .unwrap_or_else(|error| panic!("{label}: {error}"));
            assert!(
                result.unresolved.is_empty(),
                "{label}: {} unresolved, {} fibres, first {:?}",
                result.unresolved.len(),
                result.stats.fibres_cast,
                result.unresolved.first()
            );
            let band = result.stats.max_chord_deviation;
            assert!(
                band <= BUDGET.share(ToleranceStage::Contact),
                "{label}: {band}"
            );
            max_fibres = max_fibres.max(result.stats.fibres_cast);
            let region = result.blocked.as_ref().unwrap();
            let mut points = displaced_points(&result.loops, domain, &mut sampling);
            let displaced = points.len();
            points.extend((0..24).map(|_| {
                domain.min + domain.extent() * Point2::new(sampling.uniform(), sampling.uniform())
            }));
            let mut queries = Vec::new();
            for (i, point) in points.into_iter().enumerate() {
                let clearance = region.signed_clearance(point);
                if clearance.abs() <= band + SIGN_GUARD {
                    in_band_probes += 1;
                } else {
                    queries.push((point, clearance, i < displaced));
                }
            }
            let poses: Vec<_> = queries
                .iter()
                .map(|&(point, _, _)| chart.pose(point).unwrap())
                .collect();
            let reports = gouge_batch(&scene, &cutter, &poses, 0.0002);
            for (((point, clearance, is_displaced), pose), report) in
                queries.into_iter().zip(poses).zip(reports)
            {
                let mut report = report.unwrap();
                if sign(&report).is_none() {
                    report = gouge(&scene, &cutter, pose, 0.000002).unwrap();
                }
                let blocked = sign(&report).unwrap_or_else(|| {
                    panic!(
                        "{label}: gouge bound is inconclusive outside the certified band at {point:?}, {report:?}"
                    )
                });
                let inside = loop_blocked(&result.loops, point);
                assert_eq!(inside, clearance > 0.0, "{label}: {point:?}");
                assert_eq!(
                    inside, blocked,
                    "{label}: {point:?}, signed chart clearance {clearance:.6e}, certified band {band:.6e}, gouge [{:.6e}, {:.6e}]",
                    report.lower_bound, report.min_distance,
                );
                if blocked {
                    blocked_probes += 1;
                } else {
                    free_probes += 1;
                }
                displaced_probes += usize::from(is_displaced);
            }
        }
    }
    assert!(
        free_probes >= least[0] && blocked_probes >= least[1] && displaced_probes >= least[2],
        "free {free_probes}, blocked {blocked_probes}, displaced {displaced_probes}"
    );
    println!(
        "{} random mold planes, {} classified ({free_probes} free, {blocked_probes} blocked, {displaced_probes} displaced from loops), {in_band_probes} in certified band, maximum {max_fibres} fibres",
        2 * cutters,
        free_probes + blocked_probes,
    );
}
