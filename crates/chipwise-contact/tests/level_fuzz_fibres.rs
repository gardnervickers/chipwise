#[path = "../src/clearance/test_support/mod.rs"]
mod clearance_support;

use std::f64::consts::TAU;

use chipwise_contact::{
    ContactError, Fibre, LevelContact, LocateContact, Locator, PushFibre, ToolPose, gouge,
    gouge_batch,
};
use chipwise_cutter::{Cutter, CutterShape, Profile, ProfileSegment, SegmentRole};
use chipwise_geom::{Bvh, Point3, Unit3, Vec3, tolerance::ToleranceBudget};
use clearance_support::{
    mold::{Seed, mold},
    part,
};
use rayon::prelude::*;

const LIMITS: [f64; 2] = [-60.0, 60.0];
const LENGTH: f64 = 12.0;

#[derive(Clone, Copy, Debug)]
struct Cast {
    axis: Unit3,
    direction: Unit3,
    guide: Point3,
}

impl Cast {
    fn new(axis: Vec3, direction: Vec3, guide: Point3) -> Self {
        Self {
            axis: Unit3::new(axis).unwrap(),
            direction: Unit3::new(direction).unwrap(),
            guide,
        }
    }

    fn pose(self, t: f64) -> ToolPose {
        ToolPose {
            tip: self.guide + t * self.direction.get(),
            axis: self.axis,
        }
    }

    fn locate(self, locator: &Locator<'_>) -> PushFibre {
        locator
            .locate_push_fibres(&[self.guide], self.axis, self.direction, LIMITS)
            .unwrap()
            .pop()
            .unwrap()
    }

    fn blocked(self, contact: &LevelContact<'_>) -> Fibre {
        contact
            .blocked_fibres(&[self.guide], self.axis.get(), self.direction.get(), LIMITS)
            .unwrap()
            .pop()
            .unwrap()
    }
}

fn includes(fibre: &Fibre, t: f64) -> bool {
    fibre.blocked.iter().any(|&[lo, hi]| lo <= t && t <= hi)
}

fn drill() -> CutterShape {
    CutterShape::Drill {
        diameter: 5.0,
        point_angle: 2.0,
    }
}

fn tapered_ball() -> CutterShape {
    CutterShape::TaperedBall {
        ball_diameter: 2.0,
        half_angle: 0.15,
        length: LENGTH,
    }
}

fn all_cutting(cutter: &Cutter) -> Cutter {
    let segments = cutter
        .profile()
        .segments()
        .iter()
        .map(|&segment| {
            let role = SegmentRole::Cutting;
            match segment {
                ProfileSegment::Line { start, end, .. } => {
                    ProfileSegment::Line { start, end, role }
                }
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
            }
        })
        .collect();
    Cutter::new(
        CutterShape::Generic(Profile::new(segments).unwrap()),
        LENGTH,
    )
    .unwrap()
}

#[test]
fn oblique_taper_and_point_keep_their_penetrating_spans() {
    let mesh = mold();
    let bvh = Bvh::new(&mesh);
    let scene = part(&mesh, 0.0);
    let budget = ToleranceBudget::finishing();
    for (shape, cast, samples) in [
        (
            tapered_ball(),
            Cast::new(
                Vec3::new(0.8803419603114162, 0.05638113063313529, -0.4709768582675611),
                Vec3::new(
                    -0.07341800745506796,
                    -0.964749174760455,
                    -0.2527228244151066,
                ),
                Point3::new(-1.7622133257360915, 2.722410741137992, 31.737912862085327),
            ),
            [46.45993, 47.2278],
        ),
        (
            drill(),
            Cast::new(
                Vec3::new(0.17492668929480612, 0.33368351853810935, 0.926313101941447),
                Vec3::new(
                    0.9836904356949473,
                    -0.019213805097619486,
                    -0.17884058939725006,
                ),
                Point3::new(-22.202717541219968, -33.4069298635184, 23.21606671452011),
            ),
            [-8.680, -7.774],
        ),
    ] {
        let cutter = Cutter::new(shape, LENGTH).unwrap();
        let locator = Locator::new(&bvh, &cutter, 0.0, &budget).unwrap();
        let contact = LevelContact::new(&bvh, &cutter, 0.0, &budget).unwrap();
        let expected = cast.locate(&locator);
        let actual = cast.blocked(&contact);
        let tol = contact.numerical_tolerance();
        assert!(actual.unresolved.is_empty(), "{cast:?} {actual:?}");
        let extrema = [
            actual.blocked.first().unwrap()[0],
            actual.blocked.last().unwrap()[1],
        ];
        for (side, (extremum, hit)) in extrema
            .into_iter()
            .zip([&expected.from_min, &expected.from_max])
            .enumerate()
        {
            let buried =
                extremum == LIMITS[side] && hit.as_ref().is_ok_and(|hit| hit.t != LIMITS[side]);
            if buried {
                let report = gouge(&scene, &cutter, cast.pose(extremum), 1e-4).unwrap();
                assert!(
                    report.buried && report.min_distance < -tol,
                    "{cast:?}, {report:?}"
                );
            } else {
                check_endpoint(hit, Some(extremum), side, tol, cast);
            }
        }
        for t in samples {
            let pose = cast.pose(t);
            let distance = gouge(&scene, &cutter, pose, 1e-4).unwrap().min_distance;
            assert!(distance < -0.1, "{cast:?}, t={t}, gouge={distance}");
            assert!(
                includes(&actual, t),
                "{cast:?}, t={t}, gouge={distance}, {actual:?}"
            );
            assert!(
                contact.blocked_at(pose).unwrap(),
                "{cast:?}, t={t}, gouge={distance}"
            );
        }
        println!(
            "{:?}: [{:.9}, {:.9}]",
            cutter.shape(),
            extrema[0],
            extrema[1]
        );
    }
}

fn check_endpoint(
    locate: &Result<LocateContact, ContactError>,
    actual: Option<f64>,
    side: usize,
    tolerance: f64,
    cast: Cast,
) -> Option<f64> {
    match locate {
        Ok(hit) if hit.touched => {
            let endpoint = actual.unwrap_or_else(|| panic!("{cast:?}, side {side}, {hit:?}"));
            let delta = (endpoint - hit.t).abs();
            assert!(
                delta <= tolerance,
                "{cast:?}, side {side}, {endpoint} vs {hit:?}, error {delta}"
            );
            Some(delta)
        }
        Ok(_) => {
            assert!(
                actual.is_none(),
                "{cast:?}, side {side}, found {actual:?} where locate missed"
            );
            None
        }
        Err(ContactError::StartInCollision { .. }) => {
            assert_eq!(actual, Some(LIMITS[side]), "{cast:?}, side {side}");
            None
        }
        Err(error) => panic!("{cast:?}, side {side}: {error}"),
    }
}

/// A few seeded fibres through the mold for each cutter, for the suite.
#[test]
fn a_few_seeded_mold_transverse_fibres_match_locate_and_gouge() {
    check_transverse_fibres(20, [400, 380, 130]);
}

#[test]
#[ignore = "release oracle: 320 seeded fibres through the mold for each of 8 cutters and 2 allowances"]
fn seeded_mold_transverse_fibres_match_locate_and_gouge() {
    check_transverse_fibres(320, [4_001, 5_000, 500]);
}

/// Cast this many seeded transverse fibres through the mold for each cutter
/// shape and allowance, and compare the blocked spans with independent
/// locates and gouge queries. `least` is how many located ends, resolved
/// gouge points and penetrating points the run must have checked.
fn check_transverse_fibres(casts: usize, least: [usize; 3]) {
    let mesh = mold();
    let bvh = Bvh::new(&mesh);
    let budget = ToleranceBudget::finishing();
    let mut rng = Seed(0x93A9_5CFE_F31E_011B);
    let bounds = mesh.bounds();
    let cast_samples: Vec<_> = (0..casts)
        .map(|_| {
            let z = 2.0 * rng.uniform() - 1.0;
            let azimuth = TAU * rng.uniform();
            let radius = (1.0 - z * z).sqrt();
            let axis = Vec3::new(radius * azimuth.cos(), radius * azimuth.sin(), z);
            let reference = if axis.x.abs() < 0.75 {
                Vec3::X
            } else {
                Vec3::Y
            };
            let side = axis.cross(reference).normalize();
            let angle = TAU * rng.uniform();
            let direction = side * angle.cos() + axis.cross(side) * angle.sin();
            let guide = Point3::from_array(std::array::from_fn(|i| {
                (bounds.min[i] - 3.0) + (bounds.max[i] - bounds.min[i] + 6.0) * rng.uniform()
            }));
            let t = LIMITS[0] + (LIMITS[1] - LIMITS[0]) * rng.uniform();
            (Cast::new(axis, direction, guide), t)
        })
        .collect();
    let mut checked_ends = 0;
    let mut checked_gouge = 0;
    let mut checked_penetrating = 0;
    let mut ambiguous_gouge = 0;
    let mut max_error = 0.0_f64;
    for allowance in [0.0, 0.3] {
        let scene = part(&mesh, allowance);
        for shape in [
            CutterShape::Flat { diameter: 6.0 },
            CutterShape::Ball { diameter: 6.0 },
            CutterShape::Bull {
                diameter: 6.0,
                corner_radius: 0.7,
            },
            drill(),
            tapered_ball(),
            CutterShape::TaperedFlat {
                tip_diameter: 2.0,
                half_angle: 0.18,
                length: LENGTH,
            },
            CutterShape::Lollipop {
                diameter: 6.0,
                neck_diameter: 3.0,
            },
            CutterShape::TSlot {
                diameter: 8.0,
                width: 2.5,
                neck_diameter: 4.0,
            },
        ] {
            let cutter = Cutter::new(shape.clone(), LENGTH).unwrap();
            let oracle = all_cutting(&cutter);
            let locator = Locator::new(&bvh, &cutter, allowance, &budget).unwrap();
            let contact = LevelContact::new(&bvh, &cutter, allowance, &budget).unwrap();
            let tolerance = contact.numerical_tolerance();
            let runs: Vec<_> = cast_samples
                .par_iter()
                .map(|&(cast, t)| (cast, t, cast.locate(&locator), cast.blocked(&contact)))
                .collect();

            let mut requests = Vec::new();
            for (i, (cast, t, expected, actual)) in runs.iter().enumerate() {
                assert!(
                    actual.unresolved.is_empty(),
                    "{shape:?}, allowance {allowance}, {cast:?}, {actual:?}"
                );
                requests.push((i, *t, false));
                let extrema = [
                    actual.blocked.first().map(|span| span[0]),
                    actual.blocked.last().map(|span| span[1]),
                ];
                for (side, (extremum, hit)) in extrema
                    .into_iter()
                    .zip([&expected.from_min, &expected.from_max])
                    .enumerate()
                {
                    if extremum == Some(LIMITS[side])
                        && hit.as_ref().is_ok_and(|hit| {
                            !hit.touched || (hit.t - LIMITS[side]).abs() > tolerance
                        })
                    {
                        // Locate can see an interior surface after starting in material.
                        // Require an independent burial witness at the clipped end.
                        requests.push((i, LIMITS[side], true));
                    } else if let Some(error) =
                        check_endpoint(hit, extremum, side, tolerance, *cast)
                    {
                        max_error = max_error.max(error);
                        checked_ends += 1;
                    }
                    // Also sample near some reported contacts. An exterior
                    // bound discrepancy then cannot hide behind the phase of
                    // uniform sampling along the full 120 mm fibre.
                    if i % 8 == 0
                        && let Ok(hit) = hit
                        && hit.touched
                    {
                        let inward = if side == 0 { 0.15 } else { -0.15 };
                        for offset in [inward, -inward] {
                            let t = hit.t + offset;
                            if t > LIMITS[0] && t < LIMITS[1] {
                                requests.push((i, t, false));
                            }
                        }
                    }
                }
            }
            let poses: Vec<_> = requests
                .iter()
                .map(|&(i, t, _)| runs[i].0.pose(t))
                .collect();
            let reports = gouge_batch(&scene, &oracle, &poses, 1e-4);
            for (((i, t, clipped_end), pose), report) in
                requests.into_iter().zip(poses).zip(reports)
            {
                let (cast, _, _, actual) = &runs[i];
                let report = report.unwrap();
                if clipped_end {
                    assert!(
                        report.buried && report.min_distance < -tolerance,
                        "{shape:?}, allowance {allowance}, {cast:?}, t={t}, {report:?}"
                    );
                } else if report.min_distance < -tolerance || report.lower_bound > tolerance {
                    let blocked = report.min_distance < -tolerance;
                    assert_eq!(
                        includes(actual, t),
                        blocked,
                        "{shape:?}, allowance {allowance}, {cast:?}, t={t}, {report:?}, {actual:?}"
                    );
                    assert_eq!(
                        contact.blocked_at(pose).unwrap(),
                        blocked,
                        "{shape:?}, allowance {allowance}, {cast:?}, t={t}, {report:?}"
                    );
                    checked_gouge += 1;
                    checked_penetrating += usize::from(blocked);
                } else {
                    ambiguous_gouge += 1;
                }
            }
        }
    }
    assert!(
        checked_ends >= least[0],
        "{checked_ends} independently located ends"
    );
    assert!(
        checked_gouge >= least[1] && checked_penetrating >= least[2],
        "{checked_gouge} resolved gouge points ({checked_penetrating} penetrating)"
    );
    println!(
        "{} seeded mould fibre queries, {checked_ends} exterior endpoints, max |dt| {max_error:.3e} mm, {checked_gouge} certified gouge points ({checked_penetrating} penetrating), {ambiguous_gouge} ambiguous oracle brackets",
        casts * 8 * 2
    );
}
