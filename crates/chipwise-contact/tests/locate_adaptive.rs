#[allow(dead_code)]
mod locate_support;

use chipwise_contact::{
    AdaptiveInterval, AdaptiveOptions, AdaptivePath, Guide, GuideAxes, GuideProjection, Locator,
};
use chipwise_cutter::{Cutter, CutterShape, Profile, ProfilePoint, ProfileSegment, SegmentRole};
use chipwise_geom::{
    Bvh, FaceId, FaceInfo, MeshBuildOptions, Polyline3, SurfaceHint, TriMesh, Unit3, Vec2, Vec3,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use rayon::ThreadPoolBuilder;

const FINISH: ToleranceBudget = ToleranceBudget::finishing();

fn mesh(points: Vec<Vec3>, triangles: Vec<[u32; 3]>) -> TriMesh {
    TriMesh::new(
        points,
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

// Extrude the sampled XZ profile along Y and triangulate every strip. The
// contact curve through Y=0 can be checked independently against the profile.
fn strips(profile: &[Vec2]) -> TriMesh {
    let points = profile
        .iter()
        .flat_map(|p| [Vec3::new(p.x, -3.0, p.y), Vec3::new(p.x, 3.0, p.y)])
        .collect();
    let triangles = (0..profile.len() as u32 - 1)
        .flat_map(|i| {
            let a = 2 * i;
            [[a, a + 2, a + 1], [a + 1, a + 2, a + 3]]
        })
        .collect();
    mesh(points, triangles)
}

fn ball(radius: f64) -> Cutter {
    Cutter::new(
        CutterShape::Ball {
            diameter: 2.0 * radius,
        },
        2.0 * radius + 1.0,
    )
    .unwrap()
}

fn path_between(a: Vec3, b: Vec3) -> Polyline3 {
    Polyline3::new(vec![a, b]).unwrap()
}

fn drop_guide(path: &Polyline3) -> Guide<'_> {
    Guide {
        path,
        axes: GuideAxes::Fixed(Unit3::Z),
        projection: GuideProjection::ToolAxis,
        t_min: -4.0,
        t_max: 10.0,
    }
}

fn coarse_options(initial_spacing: f64) -> AdaptiveOptions {
    AdaptiveOptions {
        initial_spacing,
        minimum_step: 0.001,
        max_depth: 24,
    }
}

#[test]
fn adaptive_query_count_includes_a_failed_locate() {
    let part = strips(&[Vec2::new(-2.0, 0.0), Vec2::new(2.0, 0.0)]);
    let bvh = Bvh::new(&part);
    let cutter = ball(0.5);
    let locator = Locator::new(&bvh, &cutter, 0.0, &FINISH).unwrap();
    let path = path_between(Vec3::ZERO, Vec3::X);
    let guide = drop_guide(&path);
    let options = AdaptiveOptions::default();
    let mut queries = 123;
    let solved = locator
        .sample_guide_with_query_count(&guide, &options, &FINISH, &mut queries)
        .unwrap();
    assert_eq!(queries, solved.stats.locate_queries);
    assert!(queries > 1);

    let blocked = Guide {
        t_min: -0.5,
        t_max: -0.25,
        ..guide
    };
    assert!(matches!(
        locator.sample_guide_with_query_count(&blocked, &options, &FINISH, &mut queries),
        Err(chipwise_contact::ContactError::StartInCollision { .. })
    ));
    assert_eq!(queries, 1);
}

/// A caller's stop flag ends sampling at its next check, the first step
/// included, and leaves the guide unchanged when unset.
#[test]
fn a_set_stop_flag_stops_sampling() {
    let part = strips(&[Vec2::new(-2.0, 0.0), Vec2::new(2.0, 0.0)]);
    let bvh = Bvh::new(&part);
    let cutter = ball(0.5);
    let locator = Locator::new(&bvh, &cutter, 0.0, &FINISH).unwrap();
    let path = path_between(Vec3::ZERO, Vec3::X);
    let guide = drop_guide(&path);
    let options = AdaptiveOptions::default();
    let stop = std::sync::atomic::AtomicBool::new(false);
    let free = locator
        .sample_guide_until(&guide, &options, &FINISH, &stop, None)
        .unwrap();
    assert_eq!(
        free,
        locator.sample_guide(&guide, &options, &FINISH).unwrap()
    );
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(matches!(
        locator.sample_guide_until(&guide, &options, &FINISH, &stop, None),
        Err(chipwise_contact::ContactError::Stopped { .. })
    ));
}

#[test]
fn initial_sample_batch_preserves_the_first_error_and_query_count() {
    let part = strips(&[
        Vec2::new(-2.0, 0.0),
        Vec2::new(1.2, 0.0),
        Vec2::new(1.8, 0.2),
        Vec2::new(5.0, 0.2),
    ]);
    let bvh = Bvh::new(&part);
    let cutter = ball(0.125);
    let locator = Locator::new(&bvh, &cutter, 0.0, &FINISH).unwrap();
    let prefix = path_between(Vec3::ZERO, Vec3::X);
    let path = path_between(Vec3::ZERO, Vec3::X * 4.0);
    let guide = Guide {
        t_min: -0.1,
        t_max: 0.1,
        ..drop_guide(&prefix)
    };
    let options = AdaptiveOptions::default();
    let prefix_queries = locator
        .sample_guide(&guide, &options, &FINISH)
        .unwrap()
        .stats
        .locate_queries;
    let expected = locator
        .locate(&chipwise_contact::LocateQuery::axial(
            Vec3::X * 2.0,
            Unit3::Z,
            guide.t_min,
            guide.t_max,
        ))
        .unwrap_err();
    assert!(matches!(
        expected,
        chipwise_contact::ContactError::StartInCollision { .. }
    ));
    for threads in [1, 2, 8] {
        let pool = ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let mut queries = 0;
        let actual = pool
            .install(|| {
                locator.sample_guide_with_query_count(
                    &Guide {
                        path: &path,
                        ..guide
                    },
                    &options,
                    &FINISH,
                    &mut queries,
                )
            })
            .unwrap_err();
        assert_eq!(actual, expected);
        assert_eq!(queries, prefix_queries + 1);
    }
}

fn assert_dense_chord_bound(result: &AdaptivePath, length: f64, tip_at: impl Fn(f64) -> Vec3) {
    assert!(result.samples.len() > 2);
    assert_eq!(result.samples.first().unwrap().s, 0.0);
    assert_eq!(result.samples.last().unwrap().s, length);
    assert_eq!(result.intervals.len() + 1, result.samples.len());
    assert_eq!(result.stats.unresolved_intervals, 0, "{:?}", result.stats);
    let tolerance = FINISH.share(ToleranceStage::Contact);
    assert!(result.stats.max_chord_deviation <= tolerance);
    let mut worst = 0.0_f64;
    for (i, (pair, interval)) in result.samples.windows(2).zip(&result.intervals).enumerate() {
        let [a, b] = pair else { unreachable!() };
        let AdaptiveInterval::Certified { bound_mm } = *interval else {
            panic!("interval {i} between {a:?} and {b:?} is {interval:?}");
        };
        assert!(a.contact.touched && b.contact.touched && a.s < b.s);
        assert!(bound_mm <= tolerance);
        // Also sample tiny output intervals that a single global dense
        // lattice would miss. The global spacing is at most 1/2000 length.
        let steps = ((2000.0 * (b.s - a.s) / length).ceil() as usize).max(4);
        for k in 0..=steps {
            let f = k as f64 / steps as f64;
            let s = a.s + f * (b.s - a.s);
            let chord_tip = a.contact.tip.lerp(b.contact.tip, f);
            let deviation = chord_tip.distance(tip_at(s));
            assert!(
                deviation <= bound_mm + 2e-9,
                "s={s:.8}, chord deviation {deviation:.8}, certified {bound_mm:.8}, interval {i}"
            );
            worst = worst.max(deviation);
        }
    }
    println!(
        "{} samples, dense max chord deviation {worst:.6} mm",
        result.samples.len()
    );
}

#[test]
fn narrow_ridge_between_endpoints_and_midpoint_is_found() {
    let peak_x = 0.637;
    let peak_z = 0.42;
    let profile = [
        Vec2::new(-3.0, 0.0),
        Vec2::new(peak_x - 0.025, 0.0),
        Vec2::new(peak_x, peak_z),
        Vec2::new(peak_x + 0.025, 0.0),
        Vec2::new(7.0, 0.0),
    ];
    let surface = strips(&profile);
    let bvh = Bvh::new(&surface);
    let cutter = ball(0.12);
    let locator = Locator::new(&bvh, &cutter, 0.0, &FINISH).unwrap();
    let path = path_between(Vec3::ZERO, Vec3::X * 4.0);
    for x in [0.0, 2.0, 4.0] {
        let contact = locator
            .locate(&chipwise_contact::LocateQuery::axial(
                x * Vec3::X,
                Unit3::Z,
                -4.0,
                10.0,
            ))
            .unwrap();
        assert!(contact.t.abs() < 1e-12);
    }
    let options = AdaptiveOptions {
        minimum_step: 0.0001,
        ..coarse_options(4.0)
    };
    let result = locator
        .sample_guide(&drop_guide(&path), &options, &FINISH)
        .unwrap();
    let best = result
        .samples
        .iter()
        .filter(|sample| sample.contact.touched)
        .map(|sample| sample.contact.t)
        .fold(f64::NEG_INFINITY, f64::max);
    let tolerance = FINISH.share(ToleranceStage::Contact);
    assert!(
        peak_z - best <= tolerance && best <= peak_z + 1e-12,
        "expected {peak_z} mm within {tolerance} mm, got {best} mm"
    );
    assert_eq!(result.stats.unresolved_intervals, 0, "{:?}", result.stats);
    assert_dense_chord_bound(&result, path.length(), |s| {
        Vec3::new(s, 0.0, independent_ball_height(&profile, s, 0.12))
    });
}

fn independent_ball_height(profile: &[Vec2], x: f64, r: f64) -> f64 {
    let mut best = f64::NEG_INFINITY;
    for segment in profile.windows(2) {
        let a = segment[0];
        let b = segment[1];
        let edge = b - a;
        let nearest_x = ((x - a.x) / edge.x).clamp(0.0, 1.0);
        let nearest = a + nearest_x * edge;
        if (x - nearest.x).abs() > r {
            continue;
        }
        // Distance to a line segment is convex along the vertical cast.
        // The point with minimum horizontal distance brackets the top root.
        let mut inside = nearest.y;
        let mut outside = a.y.max(b.y) + r + 1.0;
        for _ in 0..48 {
            let center = Vec2::new(x, inside.midpoint(outside));
            let fraction = ((center - a).dot(edge) / edge.length_squared()).clamp(0.0, 1.0);
            if center.distance_squared(a + fraction * edge) <= r * r {
                inside = center.y;
            } else {
                outside = center.y;
            }
        }
        best = best.max(inside.midpoint(outside) - r);
    }
    best
}

#[test]
fn tessellated_cylinder_stays_within_the_contact_share_under_dense_sampling() {
    let profile: Vec<_> = (-12..=12)
        .map(|i| {
            let angle = f64::from(i) * 4.0_f64.to_radians();
            5.0 * Vec2::new(angle.sin(), angle.cos())
        })
        .collect();
    let surface = strips(&profile);
    let bvh = Bvh::new(&surface);
    let radius = 0.65;
    let cutter = ball(radius);
    let locator = Locator::new(&bvh, &cutter, 0.0, &FINISH).unwrap();
    let path = path_between(-3.2 * Vec3::X, 3.2 * Vec3::X);
    let result = locator
        .sample_guide(&drop_guide(&path), &coarse_options(6.4), &FINISH)
        .unwrap();
    assert_dense_chord_bound(&result, path.length(), |s| {
        let x = s - 3.2;
        Vec3::new(x, 0.0, independent_ball_height(&profile, x, radius))
    });
}

#[test]
fn contact_and_role_changes_are_bracketed_by_the_minimum_step() {
    let surface = strips(&[Vec2::new(0.0, 0.0), Vec2::new(3.0, 0.0)]);
    let bvh = Bvh::new(&surface);
    let cutter = ball(0.5);
    let locator = Locator::new(&bvh, &cutter, 0.0, &FINISH).unwrap();
    let path = path_between(-2.0 * Vec3::X, 2.0 * Vec3::X);
    let options = coarse_options(4.0);
    let result = locator
        .sample_guide(&drop_guide(&path), &options, &FINISH)
        .unwrap();
    let mut brackets = result
        .samples
        .windows(2)
        .zip(&result.intervals)
        .filter(|(_, interval)| matches!(interval, AdaptiveInterval::Transition));
    let (pair, _) = brackets.next().expect("miss to contact transition");
    assert!(brackets.next().is_none());
    assert!(!pair[0].contact.touched && pair[1].contact.touched);
    assert!(pair[0].s <= 1.5 && pair[1].s >= 1.5);
    assert!(pair[1].s - pair[0].s <= options.minimum_step);

    // An isolated horizontal edge hits a short non-cutting flank band.
    // The endpoints and midpoint all see cutting, and the tip height
    // stays constant, so only a role certificate can expose both seams.
    let edge = mesh(
        vec![-2.0 * Vec3::Y, Vec3::ZERO, 2.0 * Vec3::Y],
        vec![[0, 1, 2]],
    );
    let bvh = Bvh::new(&edge);
    let point = ProfilePoint::new;
    let profile = Profile::new(vec![
        ProfileSegment::Line {
            start: point(0.0, 0.0),
            end: point(1.0, 0.0),
            role: SegmentRole::Cutting,
        },
        ProfileSegment::Line {
            start: point(1.0, 0.0),
            end: point(1.0, 0.82),
            role: SegmentRole::Cutting,
        },
        ProfileSegment::Line {
            start: point(1.0, 0.82),
            end: point(1.0, 0.85),
            role: SegmentRole::NonCutting,
        },
        ProfileSegment::Line {
            start: point(1.0, 0.85),
            end: point(1.0, 3.0),
            role: SegmentRole::Cutting,
        },
    ])
    .unwrap();
    let locator = Locator::from_profile(&bvh, &profile, 0.0, &FINISH).unwrap();
    let path = path_between(-0.2 * Vec3::Z, -1.8 * Vec3::Z);
    let guide = Guide {
        projection: GuideProjection::Fixed(Unit3::X),
        ..drop_guide(&path)
    };
    let result = locator.sample_guide(&guide, &options, &FINISH).unwrap();
    let mut brackets =
        result
            .samples
            .windows(2)
            .zip(&result.intervals)
            .filter_map(|(pair, interval)| {
                matches!(interval, AdaptiveInterval::Transition).then_some(pair)
            });
    for (s, from, to) in [
        (0.62, SegmentRole::Cutting, SegmentRole::NonCutting),
        (0.65, SegmentRole::NonCutting, SegmentRole::Cutting),
    ] {
        let pair = brackets.next().expect("role transition");
        assert!(
            pair[0].s <= s + 1e-12 && pair[1].s >= s - 1e-12,
            "expected seam at {s}, got [{}, {}]",
            pair[0].s,
            pair[1].s
        );
        assert!(pair.iter().all(|sample| sample.contact.touched));
        assert_eq!((pair[0].contact.role, pair[1].contact.role), (from, to));
        assert!(pair[1].s - pair[0].s <= options.minimum_step);
    }
    assert!(brackets.next().is_none());
}

#[test]
fn rotating_axis_tip_chords_match_closed_form_sloped_plane() {
    let slope = 0.35;
    let intercept = 2.0;
    let surface = strips(&[
        Vec2::new(-12.0, intercept - 12.0 * slope),
        Vec2::new(12.0, intercept + 12.0 * slope),
    ]);
    let bvh = Bvh::new(&surface);
    let radius = 0.8;
    let cutter = ball(radius);
    let locator = Locator::new(&bvh, &cutter, 0.0, &FINISH).unwrap();
    let path = path_between(-2.0 * Vec3::X, 2.0 * Vec3::X);
    let angle = 30.0_f64.to_radians();
    let axis_at = |f: f64| Vec3::new((f * angle).sin(), 0.0, (f * angle).cos());
    let axes = [Unit3::Z, Unit3::new(axis_at(1.0)).unwrap()];
    let guide = Guide {
        axes: GuideAxes::PerVertex(&axes),
        ..drop_guide(&path)
    };
    let result = locator
        .sample_guide(&guide, &coarse_options(4.0), &FINISH)
        .unwrap();
    assert!(result.stats.max_orientation_deviation > 0.0);
    assert!(result.stats.max_orientation_deviation <= FINISH.share(ToleranceStage::Orientation));
    assert!(result.samples.len() <= 33, "{:?}", result.stats);
    let n = Vec3::new(-slope, 0.0, 1.0).normalize();
    let normal_offset = n.z * intercept;
    assert_dense_chord_bound(&result, path.length(), |s| {
        let axis = axis_at(s / path.length());
        let g = path.point_at(s);
        let t = (radius + normal_offset - n.dot(g)) / n.dot(axis) - radius;
        g + t * axis
    });
    for sample in &result.samples {
        assert!(
            sample
                .axis
                .get()
                .distance(axis_at(sample.s / path.length()))
                < 1e-12
        );
    }
}

#[test]
fn adaptive_batch_bytes_are_independent_of_rayon_pool_size() {
    let surface = strips(&[
        Vec2::new(-4.0, 0.0),
        Vec2::new(0.25, 1.0),
        Vec2::new(3.0, 0.2),
    ]);
    let bvh = Bvh::new(&surface);
    let cutter = ball(0.5);
    let locator = Locator::new(&bvh, &cutter, 0.0, &FINISH).unwrap();
    let paths: Vec<_> = [-1.0, -0.5, 0.0, 0.5, 1.0]
        .into_iter()
        .map(|y| path_between(Vec3::new(-3.0, y, 0.0), Vec3::new(2.0, y, 0.0)))
        .collect();
    let guides: Vec<_> = paths.iter().map(drop_guide).collect();
    let options = coarse_options(5.0);
    let expected = serde_json::to_vec(
        &guides
            .iter()
            .map(|g| locator.sample_guide(g, &options, &FINISH).unwrap())
            .collect::<Vec<_>>(),
    )
    .unwrap();
    for threads in [1, 2, 8] {
        let pool = ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let result = pool.install(|| locator.sample_guides(&guides, &options, &FINISH));
        let output = result.into_iter().collect::<Result<Vec<_>, _>>().unwrap();
        assert_eq!(serde_json::to_vec(&output).unwrap(), expected);
    }
}

#[test]
fn zero_length_repeated_bad_coordinates_and_depth_limit_have_defined_results() {
    let surface = strips(&[
        Vec2::new(-2.0, 0.0),
        Vec2::new(0.3, 2.0),
        Vec2::new(2.0, 0.0),
    ]);
    let bvh = Bvh::new(&surface);
    let cutter = ball(0.1);
    let locator = Locator::new(&bvh, &cutter, 0.0, &FINISH).unwrap();
    let options = coarse_options(4.0);
    let repeated = path_between(Vec3::ZERO, Vec3::ZERO);
    let result = locator
        .sample_guide(&drop_guide(&repeated), &options, &FINISH)
        .unwrap();
    assert_eq!(result.samples.len(), 1);
    assert_eq!(result.samples[0].s, 0.0);
    assert!(result.intervals.is_empty());
    assert!(Polyline3::new(vec![Vec3::NAN]).is_err());
    assert!(Polyline3::new(vec![Vec3::splat(-1e308), Vec3::splat(1e308)]).is_err());

    let huge = path_between(Vec3::splat(1e150), Vec3::splat(1e150));
    if let Ok(result) = locator.sample_guide(&drop_guide(&huge), &options, &FINISH) {
        assert_eq!(result.samples.len(), 1);
        assert!(!result.samples[0].contact.touched);
    }

    let path = path_between(-Vec3::X, Vec3::X);
    let bad_options = AdaptiveOptions {
        initial_spacing: f64::NAN,
        ..options
    };
    assert!(
        locator
            .sample_guide(&drop_guide(&path), &bad_options, &FINISH)
            .is_err()
    );
    let bad_guide = Guide {
        t_max: f64::NAN,
        ..drop_guide(&path)
    };
    assert!(locator.sample_guide(&bad_guide, &options, &FINISH).is_err());

    let limited = AdaptiveOptions {
        max_depth: 0,
        ..options
    };
    let result = locator
        .sample_guide(&drop_guide(&path), &limited, &FINISH)
        .unwrap();
    assert!(result.stats.unresolved_intervals > 0);
    assert!(
        result
            .intervals
            .iter()
            .any(|i| matches!(i, AdaptiveInterval::Unresolved))
    );
}

#[test]
fn mold_raster_covers_dense_uniform_drop() {
    let bytes = include_bytes!("../../chipwise-geom/tests/fixtures/mesh/mold.json.gz");
    let surface: TriMesh =
        serde_json::from_reader(flate2::read::GzDecoder::new(bytes.as_slice())).unwrap();
    let bvh = Bvh::new(&surface);
    let cutter = ball(3.0);
    let locator = Locator::new(&bvh, &cutter, 0.0, &FINISH).unwrap();
    let paths: Vec<_> = (-4..=4)
        .map(|row| {
            let y = f64::from(row) * 0.5;
            path_between(Vec3::new(-32.0, y, 0.0), Vec3::new(32.0, y, 0.0))
        })
        .collect();
    let guides: Vec<_> = paths
        .iter()
        .map(|path| Guide {
            t_min: -10.0,
            t_max: 45.0,
            ..drop_guide(path)
        })
        .collect();
    let options = coarse_options(4.0);
    let adaptive = locator.sample_guides(&guides, &options, &FINISH);
    let tolerance = FINISH.share(ToleranceStage::Contact);
    let mut worst = 0.0_f64;
    for (guide, result) in guides.iter().zip(adaptive) {
        let result = result.unwrap();
        // The top edge at X=0.005 enters the 3 mm ball's footprint
        // at X=-2.995 and raises the contact height discontinuously.
        // A chord spanning this change cannot inherit either certificate.
        assert_eq!(result.stats.jump_intervals, 1, "{:?}", result.stats);
        assert_eq!(result.stats.unresolved_intervals, 0, "{:?}", result.stats);
        let index = result.jump_intervals[0];
        assert_eq!(result.intervals[index], AdaptiveInterval::Transition);
        let jump = &result.samples[index..=index + 1];
        assert!(jump[0].s <= 29.005 && jump[1].s >= 29.005);
        assert!(jump[1].s - jump[0].s <= options.minimum_step);
        assert!(jump[1].contact.t - jump[0].contact.t > 6.0);
        let parameters = (0..=2560).map(|column| f64::from(column) * 0.025);
        let queries: Vec<_> = parameters
            .clone()
            .map(|s| {
                chipwise_contact::LocateQuery::axial(
                    guide.path.point_at(s),
                    Unit3::Z,
                    guide.t_min,
                    guide.t_max,
                )
            })
            .collect();
        for (s, dense) in parameters.zip(locator.locate_batch(&queries)) {
            let dense = dense.unwrap();
            let i = result
                .samples
                .partition_point(|sample| sample.s <= s)
                .min(result.samples.len() - 1);
            let [a, b] = &result.samples[i - 1..=i] else {
                unreachable!()
            };
            assert!(a.contact.touched && b.contact.touched && dense.touched);
            let f = (s - a.s) / (b.s - a.s);
            let dz = dense.tip.z - a.contact.tip.z * (1.0 - f) - b.contact.tip.z * f;
            assert!(
                dz <= tolerance + 1e-9,
                "dense contact {dense:?} lies {dz} mm above chord {a:?} to {b:?}"
            );
            worst = worst.max(dz);
        }
    }
    println!("Mold raster dense peak above the adaptive chord was {worst:.6} mm");
}

#[test]
fn smooth_contacts_with_oblique_projection_cover_each_cutter_form() {
    use crate::locate_support::cases;
    use chipwise_cutter::BarrelForm;

    let part = strips(&[Vec2::new(-40.0, 0.0), Vec2::new(40.0, 0.0)]);
    let bvh = Bvh::new(&part);
    let path = path_between(-5.0 * Vec3::X, 5.0 * Vec3::X);
    let direction = Unit3::new(Vec3::new(0.3, 0.0, 1.0)).unwrap();
    let guide = Guide {
        projection: GuideProjection::Fixed(direction),
        ..drop_guide(&path)
    };
    let half_turn = 30.0_f64.to_radians();
    let axes = [
        Unit3::Z,
        Unit3::new(Vec3::new(half_turn.sin(), 0.0, half_turn.cos())).unwrap(),
    ];
    let mut cutters: Vec<_> = cases()
        .into_iter()
        .map(|case| (case.name, case.cutter))
        .collect();
    for (name, form) in [
        (
            "barrel taper",
            BarrelForm::Taper {
                tip_diameter: 4.1,
                profile_radius: 120.0,
                corner_radius: 0.65,
                half_angle: 0.35,
            },
        ),
        (
            "barrel lens",
            BarrelForm::Lens {
                diameter: 9.7,
                profile_radius: 29.3,
                corner_radius: 0.5,
            },
        ),
    ] {
        cutters.push((
            name,
            Cutter::new(CutterShape::Barrel { form }, 14.5).unwrap(),
        ));
    }
    for (name, cutter) in cutters {
        let locator = Locator::new(&bvh, &cutter, 0.0, &FINISH).unwrap();
        for axis in [GuideAxes::Fixed(Unit3::Z), GuideAxes::PerVertex(&axes)] {
            let result = locator
                .sample_guide(
                    &Guide {
                        axes: axis,
                        ..guide
                    },
                    &coarse_options(1.0),
                    &FINISH,
                )
                .unwrap();
            assert!(
                result.stats.unresolved_intervals * 100 <= result.intervals.len(),
                "{}: {:?}",
                name,
                result.stats
            );
            assert_eq!(result.stats.transition_intervals, 0, "{name}");
            assert!(result.samples.iter().all(|sample| sample.contact.touched));
        }
    }
}

#[test]
fn oblique_ball_flank_uses_solid_coverage_outside_the_inscribed_sphere() {
    let part = mesh(
        vec![
            Vec3::new(0.0, -15.0, 5.0),
            Vec3::new(0.0, 15.0, 5.0),
            Vec3::new(0.0, 15.0, 6.0),
            Vec3::new(0.0, -15.0, 6.0),
        ],
        vec![[0, 1, 2], [0, 2, 3]],
    );
    let bvh = Bvh::new(&part);
    let cutter = Cutter::new(CutterShape::Ball { diameter: 4.0 }, 10.0).unwrap();
    let locator = Locator::new(&bvh, &cutter, 0.0, &FINISH).unwrap();
    let path = path_between(-5.0 * Vec3::Y, 5.0 * Vec3::Y);
    let direction = Unit3::new(Vec3::new(1.0, 0.0, 0.1)).unwrap();
    let guide = Guide {
        projection: GuideProjection::Fixed(direction),
        ..drop_guide(&path)
    };
    let result = locator
        .sample_guide(&guide, &coarse_options(2.0), &FINISH)
        .unwrap();
    assert_dense_chord_bound(&result, path.length(), |s| {
        s * Vec3::Y - 5.0 * Vec3::Y + 2.0 / direction.get().x * direction.get()
    });
    assert!(
        result
            .samples
            .iter()
            .all(|sample| sample.contact.band_index == Some(1))
    );
    assert!(result.samples.len() <= 20, "{:?}", result.stats);
}

#[test]
fn lower_contact_certificate_stays_inside_the_locate_interval() {
    let points = [(-4.0, 0.19), (0.31, 4.0)]
        .into_iter()
        .flat_map(|(a, b)| {
            [
                Vec3::new(a, -3.0, 0.001),
                Vec3::new(b, -3.0, 0.001),
                Vec3::new(b, 3.0, 0.001),
                Vec3::new(a, 3.0, 0.001),
            ]
        })
        .collect();
    let part = mesh(points, vec![[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]]);
    let bvh = Bvh::new(&part);
    let cutter = ball(1.0);
    let locator = Locator::new(&bvh, &cutter, 0.0, &FINISH).unwrap();
    let path = path_between(-Vec3::X, 2.0 * Vec3::X);
    let guide = Guide {
        t_min: 0.0,
        ..drop_guide(&path)
    };
    let result = locator
        .sample_guide(&guide, &coarse_options(3.0), &FINISH)
        .unwrap();
    let index = result.samples.partition_point(|sample| sample.s <= 1.25) - 1;
    assert!(matches!(
        result.intervals[index],
        AdaptiveInterval::Certified { .. }
    ));
    assert!(!result.samples[index].contact.touched);
    assert_eq!(result.stats.transition_intervals, 2, "{:?}", result.stats);
}

#[test]
fn oblique_flank_role_is_certified_when_the_top_cap_exits_behind_it() {
    let part = mesh(
        vec![
            Vec3::new(0.0, -15.0, 9.9),
            Vec3::new(0.0, 15.0, 9.9),
            Vec3::new(0.0, 15.0, 10.19999),
            Vec3::new(0.0, -15.0, 10.19999),
        ],
        vec![[0, 1, 2], [0, 2, 3]],
    );
    let bvh = Bvh::new(&part);
    let cutter = Cutter::new(CutterShape::Flat { diameter: 4.0 }, 10.0).unwrap();
    let locator = Locator::new(&bvh, &cutter, 0.0, &FINISH).unwrap();
    let path = path_between(-5.0 * Vec3::Y, 5.0 * Vec3::Y);
    let d = Unit3::new(Vec3::new(1.0, 0.0, 0.1)).unwrap();
    let guide = Guide {
        projection: GuideProjection::Fixed(d),
        ..drop_guide(&path)
    };
    let result = locator
        .sample_guide(&guide, &coarse_options(2.0), &FINISH)
        .unwrap();
    assert_eq!(result.stats.unresolved_intervals, 0, "{:?}", result.stats);
    assert_eq!(result.stats.transition_intervals, 0, "{:?}", result.stats);
    assert!(
        result
            .samples
            .iter()
            .all(|sample| sample.contact.role == SegmentRole::Cutting)
    );
}

#[test]
fn approaching_from_above_the_top_cap_certifies_its_shared_flank_rim() {
    let part = mesh(
        vec![
            Vec3::new(-10.0, -20.0, -10.0),
            Vec3::new(10.0, -20.0, 10.0),
            Vec3::new(10.0, 20.0, 10.0),
            Vec3::new(-10.0, 20.0, -10.0),
        ],
        vec![[0, 1, 2], [0, 2, 3]],
    );
    let bvh = Bvh::new(&part);
    let cutter = Cutter::new(CutterShape::Flat { diameter: 4.0 }, 10.0).unwrap();
    let locator = Locator::new(&bvh, &cutter, 0.0, &FINISH).unwrap();
    let path = path_between(-5.0 * Vec3::Y, 5.0 * Vec3::Y);
    let d = Unit3::new(Vec3::new(0.1, 0.0, -1.0)).unwrap();
    let guide = Guide {
        projection: GuideProjection::Fixed(d),
        t_max: 20.0,
        ..drop_guide(&path)
    };
    let result = locator
        .sample_guide(&guide, &coarse_options(2.0), &FINISH)
        .unwrap();
    let t = 12.0 / (d.get().x - d.get().z);
    assert_dense_chord_bound(&result, path.length(), |s| {
        (s - 5.0) * Vec3::Y + t * d.get()
    });
    assert_eq!(result.stats.transition_intervals, 0, "{:?}", result.stats);
    assert!(
        result
            .samples
            .iter()
            .all(|sample| sample.contact.role == SegmentRole::Cutting)
    );
}

#[test]
fn unresolved_grazing_is_counted_separately() {
    let part = mesh(
        vec![
            Vec3::new(-1.0, 2.0, 4.0),
            Vec3::new(1.0, 2.0, 4.0),
            Vec3::new(0.0, 2.0, 6.0),
        ],
        vec![[0, 1, 2]],
    );
    let bvh = Bvh::new(&part);
    let cutter = Cutter::new(CutterShape::Flat { diameter: 4.0 }, 10.0).unwrap();
    let locator = Locator::new(&bvh, &cutter, 0.0, &FINISH).unwrap();
    let path = path_between(Vec3::ZERO, Vec3::Z);
    let guide = Guide {
        projection: GuideProjection::Fixed(Unit3::X),
        ..drop_guide(&path)
    };
    let options = AdaptiveOptions {
        minimum_step: 0.05,
        ..coarse_options(1.0)
    };
    let result = locator.sample_guide(&guide, &options, &FINISH).unwrap();
    assert!(result.stats.grazing_intervals > 0);
    assert_eq!(
        result.stats.grazing_intervals,
        result.stats.unresolved_intervals
    );
    assert!(result.samples.iter().all(|sample| sample.contact.touched));
}

/// A round of this radius along X, its centre this far off the axis along
/// Y, its side tessellated into this many facets around.
fn round(radius: f64, offset: f64, facets: u32) -> TriMesh {
    let around = |i: u32| {
        let (sin, cos) =
            chipwise_trig::sin_cos(std::f64::consts::TAU * f64::from(i) / f64::from(facets));
        (offset + radius * cos, radius * sin)
    };
    let points = [-6.0, 6.0]
        .into_iter()
        .flat_map(|x| {
            (0..facets).map(move |i| {
                let (y, z) = around(i);
                Vec3::new(x, y, z)
            })
        })
        .collect();
    let n = facets;
    let mut triangles = Vec::new();
    for i in 0..n {
        let j = (i + 1) % n;
        triangles.extend([[i, j, n + j], [i, n + j, n + i]]);
    }
    for i in 1..n - 1 {
        triangles.extend([[0, i + 1, i], [n, n + i, n + i + 1]]);
    }
    mesh(points, triangles)
}

/// A flat end mill held radial on a ring around a round, the tool turning
/// with the ring. On a round about the axis its flat bottom holds a ball as
/// wide as itself, so the ring certifies at the ball's pace instead of the
/// minimum step. On a round off the axis the flat meets the surface with
/// its sharp rim, which no enclosed ball reaches; the rim is covered piece
/// by piece of each interval, each piece in its own exact orientation.
#[test]
fn a_flat_bottom_turning_around_a_round_certifies_without_the_minimum_step() {
    for offset in [0.0, 2.0] {
        flat_ring(round(6.0, offset, 192));
    }
}

fn flat_ring(surface: TriMesh) {
    let bvh = Bvh::new(&surface);
    let cutter = Cutter::new(CutterShape::Flat { diameter: 6.0 }, 12.0).unwrap();
    let locator = Locator::new(&bvh, &cutter, 0.0, &FINISH).unwrap();
    let segments = 72;
    let radial = |i: u32| {
        let (sin, cos) =
            chipwise_trig::sin_cos(std::f64::consts::TAU * f64::from(i) / f64::from(segments));
        Vec3::new(0.0, cos, sin)
    };
    let path = Polyline3::new((0..=segments).map(|i| 2.0 * radial(i)).collect()).unwrap();
    let axes: Vec<Unit3> = (0..=segments)
        .map(|i| Unit3::new(radial(i)).unwrap())
        .collect();
    let guide = Guide {
        path: &path,
        axes: GuideAxes::PerVertex(&axes),
        projection: GuideProjection::ToolAxis,
        t_min: 0.0,
        t_max: 14.0,
    };
    let result = locator
        .sample_guide(&guide, &AdaptiveOptions::default(), &FINISH)
        .unwrap();
    // Before, every interval ran to the minimum step: 18,433 samples about
    // the axis and 17,443 off it, none certified.
    assert!(result.samples.len() <= 6_000, "{:?}", result.stats);
    let step = path.length() / f64::from(segments);
    assert_dense_chord_bound(&result, path.length(), |s| {
        let segment = ((s / step).floor() as u32).min(segments - 1);
        let f = s / step - f64::from(segment);
        let [from, to] = [axes[segment as usize], axes[segment as usize + 1]];
        let turn = chipwise_geom::glam::DQuat::from_rotation_arc(from.get(), to.get());
        let axis = chipwise_geom::glam::DQuat::IDENTITY.slerp(turn, f) * from.get();
        let query = chipwise_contact::LocateQuery::axial(
            path.point_at(s),
            Unit3::new(axis).unwrap(),
            0.0,
            14.0,
        );
        locator.locate(&query).unwrap().tip
    });
}

#[test]
fn requested_refinement_shares_certification_limits_and_cancellation() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let part = strips(&[Vec2::new(-2., 0.), Vec2::new(2., 0.)]);
    let bvh = Bvh::new(&part);
    let cutter = ball(0.5);
    let locator = Locator::new(&bvh, &cutter, 0., &FINISH).unwrap();
    let path = path_between(Vec3::ZERO, Vec3::X);
    let guide = drop_guide(&path);
    let options = coarse_options(1.);
    let stop = AtomicBool::new(false);
    let ordinary = locator
        .sample_guide_until(&guide, &options, &FINISH, &stop, None)
        .unwrap();
    let mut calls = 0;
    let same = locator
        .sample_guide_refining_until(&guide, &options, &FINISH, &stop, None, &mut |_| {
            calls += 1;
            false
        })
        .unwrap();
    assert_eq!(ordinary, same);
    assert_eq!(calls, 1);
    let mut queries = 0;
    let finer = locator
        .sample_guide_refining_until(
            &guide,
            &options,
            &FINISH,
            &stop,
            Some(&mut queries),
            &mut |[a, m, b]| {
                assert_eq!(a.s.midpoint(b.s), m.s);
                b.s - a.s > 0.26
            },
        )
        .unwrap();
    assert_eq!(queries, finer.stats.locate_queries);
    assert!(queries > ordinary.stats.locate_queries);
    assert_eq!(finer.intervals.len(), 4);
    assert!(
        finer
            .intervals
            .iter()
            .all(|x| matches!(x, AdaptiveInterval::Certified { .. }))
    );
    for limit in [
        AdaptiveOptions {
            max_depth: 1,
            ..options
        },
        AdaptiveOptions {
            minimum_step: 0.5,
            ..options
        },
    ] {
        let incomplete = locator
            .sample_guide_refining_until(&guide, &limit, &FINISH, &stop, None, &mut |_| true)
            .unwrap();
        assert_eq!(incomplete.stats.unresolved_intervals, 2);
        assert_eq!(incomplete.intervals, [AdaptiveInterval::Unresolved; 2]);
    }
    queries = 0;
    let cancelled = locator.sample_guide_refining_until(
        &guide,
        &options,
        &FINISH,
        &stop,
        Some(&mut queries),
        &mut |_| {
            stop.store(true, Ordering::Relaxed);
            true
        },
    );
    assert!(matches!(
        cancelled,
        Err(chipwise_contact::ContactError::Stopped { .. })
    ));
    assert_eq!(queries, ordinary.stats.locate_queries);
}
