use std::time::Instant;

use chipwise_contact::{
    ToolPose,
    level::{LevelContact, LevelOptions, PlanarLevel, build_level},
};
use chipwise_cutter::{Cutter, CutterShape, Profile, ProfileSegment, SegmentRole};
use chipwise_geom::{
    Aabb2, Aabb3, Bvh, Chart, FaceId, FaceInfo, MeshBuildOptions, Part, Point2, Point3, Rigid,
    SurfaceHint, TriMesh, Unit3, Vec3, glam::DQuat, tolerance::ToleranceBudget,
};
use flate2::read::GzDecoder;

fn all_cutting(shape: CutterShape) -> Cutter {
    let cutter = Cutter::new(shape, 12.0).unwrap();
    let segments = cutter
        .profile()
        .segments()
        .iter()
        .map(|&segment| match segment {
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
    Cutter::new(CutterShape::Generic(Profile::new(segments).unwrap()), 12.0).unwrap()
}

#[test]
fn slot_head_penetrates_when_both_extrema_are_on_the_upper_shoulder() {
    // In the YZ projection the triangle stays on one side of the tool
    // axis. At Z = 0 it misses the head; at Z = 2.5 its full width lies
    // on the shoulder. Penetration occurs just below the shoulder
    // although the extrema and their midpoint are on the tool boundary.
    let mesh = TriMesh::new(
        vec![
            Point3::new(0.0, 5.8, -1.0),
            Point3::new(-10.0, 2.6, 3.0),
            Point3::new(10.0, 2.6, 3.0),
        ],
        vec![[0, 1, 2]],
        vec![FaceId(0)],
        vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap();
    let bvh = Bvh::new(&mesh);
    let budget = ToleranceBudget::finishing();
    let cutter = all_cutting(CutterShape::TSlot {
        diameter: 8.0,
        width: 2.5,
        neck_diameter: 4.0,
    });
    let contact = LevelContact::new(&bvh, &cutter, 0.0, &budget).unwrap();
    let fibres = contact
        .blocked_fibres(&[Point3::ZERO], Vec3::Z, Vec3::X, [-20.0, 20.0])
        .unwrap();
    let [interval] = fibres[0].blocked.as_slice() else {
        panic!("Expected one interval, got {fibres:?}");
    };
    let cap_support = 8.75 + 7.0_f64.sqrt();
    assert!(fibres[0].unresolved.is_empty());
    assert!((interval[0] + cap_support).abs() <= contact.numerical_tolerance());
    assert!((interval[1] - cap_support).abs() <= contact.numerical_tolerance());
    assert!(
        contact
            .blocked_at(ToolPose {
                tip: Point3::ZERO,
                axis: Unit3::Z,
            })
            .unwrap()
    );
}

/// The four cases that resolve quickest, one or two on each tool axis, for
/// the suite.
#[test]
fn a_spread_of_tilted_mold_slot_and_tapered_ball_weaves_resolves_locally() {
    check_mold_weaves(&[0, 1, 2, 6]);
}

#[test]
#[ignore = "release oracle: all seven tilted T-slot and tapered ball weaves on the mold"]
fn tilted_mold_slot_and_tapered_ball_weaves_resolve_locally() {
    check_mold_weaves(&[0, 1, 2, 3, 4, 5, 6]);
}

/// Build the named levels through the mold, each at a tilt and height where
/// the level's boundary once wove through itself, and require every one to
/// resolve to closed loops with a bounded number of fibres.
fn check_mold_weaves(only: &[usize]) {
    let compressed = include_bytes!("../../chipwise-geom/tests/fixtures/mesh/mold.json.gz");
    let mesh: TriMesh = serde_json::from_reader(GzDecoder::new(compressed.as_slice())).unwrap();
    let bvh = Bvh::new(&mesh);
    let budget = ToleranceBudget::finishing();
    let tslot = all_cutting(CutterShape::TSlot {
        diameter: 8.0,
        width: 2.5,
        neck_diameter: 4.0,
    });
    let tapered = all_cutting(CutterShape::TaperedBall {
        ball_diameter: 2.0,
        half_angle: 0.15,
        length: 12.0,
    });
    let first_slot_axis = Vec3::new(0.2864490767418643, 0.24732550700409234, -0.925622504058162);
    let second_slot_axis = Vec3::new(
        -0.6001589300533772,
        -0.04425568471687424,
        0.7986555534443032,
    );
    let tapered_axis = Vec3::new(0.4334365862214855, -0.899573371241946, 0.0538560625841189);
    let cases = [
        (
            &tslot,
            first_slot_axis,
            -8.3228,
            0.0,
            LevelOptions::default(),
        ),
        (
            &tslot,
            first_slot_axis,
            2.7769,
            0.65,
            LevelOptions::default(),
        ),
        (
            &tslot,
            second_slot_axis,
            -29.3509,
            1.2,
            LevelOptions {
                initial_spacing: 0.5,
                min_feature: 0.5,
            },
        ),
        (
            &tslot,
            second_slot_axis,
            -0.5448,
            2.4,
            LevelOptions {
                initial_spacing: 0.5,
                min_feature: 0.5,
            },
        ),
        (
            &tapered,
            tapered_axis,
            -20.4231,
            0.3,
            LevelOptions {
                initial_spacing: 0.5,
                min_feature: 0.5,
            },
        ),
        (
            &tapered,
            tapered_axis,
            -34.4525,
            1.4,
            LevelOptions {
                initial_spacing: 0.5,
                min_feature: 0.5,
            },
        ),
        (
            &tapered,
            tapered_axis,
            -47.1026,
            2.5,
            LevelOptions {
                initial_spacing: 0.5,
                min_feature: 0.5,
            },
        ),
    ];
    let mut failed = 0;
    for (case, (cutter, axis, height, roll, options)) in cases
        .into_iter()
        .enumerate()
        .filter(|(case, _)| only.contains(case))
    {
        let rotation =
            DQuat::from_rotation_arc(Vec3::Z, axis.normalize()) * DQuat::from_rotation_z(roll);
        let frame =
            Rigid::<Chart, Part>::from_rotation_translation(rotation, Point3::ZERO).unwrap();
        let bounds = Aabb3::from_points(
            mesh.vertices()
                .iter()
                .map(|&point| rotation.conjugate() * point),
        );
        let domain = Aabb2 {
            min: bounds.min.truncate() - Point2::splat(5.0),
            max: bounds.max.truncate() + Point2::splat(5.0),
        };
        let contact = LevelContact::new(&bvh, cutter, 0.0, &budget).unwrap();
        let chart = PlanarLevel::new(&contact, frame, height).unwrap();
        let start = Instant::now();
        let result = build_level(&chart, domain, &options, &budget).unwrap();
        eprintln!(
            "case {case}, height {height}: {} loops, {} unresolved, {} fibres in {:.3}s",
            result.loops.len(),
            result.unresolved.len(),
            result.stats.fibres_cast,
            start.elapsed().as_secs_f64()
        );
        if !result.unresolved.is_empty() {
            eprintln!("{:?}", &result.unresolved[..result.unresolved.len().min(5)]);
            failed += 1;
        }
        assert!(!result.loops.is_empty(), "case {case}");
        assert!(result.stats.fibres_cast < 30_000, "case {case}");
    }
    assert_eq!(failed, 0);
}

#[test]
fn an_unresolved_fibre_does_not_discard_a_disjoint_closed_loop() {
    use chipwise_contact::{
        ContactError,
        level::{Fibre, FibreDirection, LevelChart},
    };

    struct TwoDiscs;
    impl LevelChart for TwoDiscs {
        fn pose(&self, point: Point2) -> Result<ToolPose, ContactError> {
            Ok(ToolPose {
                tip: point.extend(0.0),
                axis: Unit3::Z,
            })
        }

        fn blocked(&self, point: Point2) -> Result<bool, ContactError> {
            Ok([-3.0, 3.0]
                .into_iter()
                .any(|x| point.distance_squared(Point2::new(x, 0.0)) < 1.0))
        }

        fn fibres(
            &self,
            direction: FibreDirection,
            fixed: &[f64],
            [lo, hi]: [f64; 2],
        ) -> Result<Vec<Fibre>, ContactError> {
            Ok(fixed
                .iter()
                .map(|&f| {
                    let mut fibre = Fibre::default();
                    for x in [-3.0, 3.0] {
                        let (across, along) = match direction {
                            FibreDirection::X => (f, x),
                            FibreDirection::Y => (f - x, 0.0),
                        };
                        if across.abs() >= 1.0 {
                            continue;
                        }
                        let half = (1.0 - across * across).sqrt();
                        let range = [lo.max(along - half), hi.min(along + half)];
                        if range[0] < range[1] {
                            if direction == FibreDirection::X
                                && (-0.3..-0.2).contains(&f)
                                && x < 0.0
                            {
                                fibre.unresolved.push(range);
                            } else {
                                fibre.blocked.push(range);
                            }
                        }
                    }
                    fibre
                })
                .collect())
        }
    }

    let domain = Aabb2 {
        min: Point2::new(-5.0, -2.0),
        max: Point2::new(5.0, 2.0),
    };
    let level = build_level(
        &TwoDiscs,
        domain,
        &LevelOptions::default(),
        &ToleranceBudget::finishing(),
    )
    .unwrap();
    assert!(!level.unresolved.is_empty());
    assert!(level.blocked.is_none() && level.free.is_none());
    assert!(
        level.unresolved.iter().all(|spot| spot.bounds.max.x < 0.0),
        "{:?}",
        level.unresolved
    );
    assert!(level.loops.iter().any(|path| {
        path.chart.first() == path.chart.last() && path.chart.iter().all(|point| point.x > 0.0)
    }));
    assert!(level.stats.fibres_cast < 20_000);
}
