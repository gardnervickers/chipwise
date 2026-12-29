use super::*;
use crate::{
    parallel::{CuttingDirection, ParallelFinish},
    waterline::Waterline,
};
use chipwise_camcore::{
    chart::PlaneChart,
    pattern::{Pass, Pattern},
    pipeline::CancellationToken,
};
use chipwise_cutter::Cutter;
use chipwise_geom::{
    Aabb2, Bvh, Chart, FaceId, FaceInfo, MeshBuildOptions, Part, Rigid, tolerance::ToleranceBudget,
};
use chipwise_toolpath::OpId;

fn sheet(frame: Rigid<Chart, Part>, height: impl Fn(f64) -> f64) -> TriMesh {
    sampled_sheet(frame, (0..=100).map(|i| f64::from(i) * 0.1 - 5.0), height)
}

fn sampled_sheet(
    frame: Rigid<Chart, Part>,
    stations: impl IntoIterator<Item = f64>,
    height: impl Fn(f64) -> f64,
) -> TriMesh {
    let mut points = Vec::new();
    let mut triangles = Vec::new();
    for (i, y) in stations.into_iter().enumerate() {
        for x in [-5.0, 5.0] {
            points.push(
                frame
                    .apply_point(PointIn::new(Point3::new(x, y, height(y))))
                    .into_inner(),
            );
        }
        if i > 0 {
            let j = 2 * i as u32;
            triangles.extend([[j - 2, j - 1, j], [j, j - 1, j + 1]]);
        }
    }
    let face = FaceId(42);
    TriMesh::new(
        points,
        triangles.clone(),
        vec![face; triangles.len()],
        vec![FaceInfo {
            id: face,
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap()
}

fn chart(x: Unit3, y: Unit3) -> (Rigid<Chart, Part>, PlaneChart) {
    let frame = Rigid::from_axes(Point3::new(17.0, -4.0, 23.0), x, y, 1e-12).unwrap();
    (
        frame,
        PlaneChart::new(frame)
            .with_domain(Aabb2 {
                min: Point2::splat(-3.0),
                max: Point2::splat(3.0),
            })
            .unwrap(),
    )
}

fn using<T>(chart: &PlaneChart, run: impl FnOnce(&PatternCtx<'_>) -> T) -> T {
    run(&PatternCtx {
        op: &OpId("crest".into()),
        chart,
        region: None,
        cutter: &Cutter::new(CutterShape::Ball { diameter: 6.0 }, 8.0).unwrap(),
        tolerance: &ToleranceBudget::finishing().scaled_to(0.002).unwrap(),
        stock: None,
        depth: -5.0,
        cancellation: &CancellationToken::default(),
    })
}

fn raster(stepover: f64) -> ParallelFinish {
    ParallelFinish {
        angle: 0.0,
        stepover,
        direction: CuttingDirection::Zigzag,
    }
}

fn stations(rows: Vec<Pass>) -> Vec<f64> {
    rows.into_iter()
        .enumerate()
        .map(|(i, row)| {
            let Pass::Chart { path, .. } = row else {
                panic!("expected chart row")
            };
            let seg = &path.segments[0];
            assert_eq!(seg.from().x < seg.to().x, i % 2 == 0);
            seg.from().y
        })
        .collect()
}

#[test]
fn planar_slope_projects_the_same_crest_into_rows_and_levels_at_a_locked_index() {
    // 3:4 rise. One surface pitch projects to 4/5 across the rows and 3/5
    // along the level axis. A rise along the feed costs no cross-feed spacing.
    let pitch = 2.0 * (0.008_f64 * (6.0 - 0.008)).sqrt();
    for (x, y) in [(Unit3::X, Unit3::Y), (Unit3::Z, Unit3::X)] {
        let (frame, chart) = chart(x, y);
        let mesh = sheet(frame, |y| 0.75 * y);
        using(&chart, |ctx| {
            let mut pattern = raster(1.0);
            let rows = stations(
                pattern
                    .with_crest(&mesh, 0.12, 0.010)
                    .generate(ctx)
                    .unwrap(),
            );
            assert_eq!(rows.len(), (6.0 / (pitch * 0.8)).ceil() as usize);
            pattern.angle = std::f64::consts::FRAC_PI_2;
            let count = pattern
                .with_crest(&mesh, 0.12, 0.010)
                .generate(ctx)
                .unwrap()
                .len();
            assert_eq!(count, (6.0 / pitch).ceil() as usize);
            let goal = Crest {
                mesh: &mesh,
                allowance_mm: 0.12,
                target_mm: 0.010,
            };
            let levels = goal
                .schedule(
                    ctx,
                    None,
                    Family::Levels {
                        flat_triangles: BTreeSet::new(),
                    },
                    [-2.0, 2.0],
                    1.0,
                )
                .unwrap();
            assert_eq!(levels.len(), (4.0 / (pitch * 0.6)).ceil() as usize);
            let levels = goal
                .schedule(
                    ctx,
                    None,
                    Family::Levels {
                        flat_triangles: BTreeSet::new(),
                    },
                    [-2.0, 2.0],
                    0.13,
                )
                .unwrap();
            assert!(levels.windows(2).all(|w| w[1] - w[0] <= 0.13 + 1e-12));
        });
    }
}

#[test]
fn opposite_curvatures_change_the_raster_pitch_even_at_equal_slope() {
    let (frame, chart) = chart(Unit3::X, Unit3::Y);
    let mesh = sheet(frame, |y| 0.009 * y * y * y - 0.135 * y);
    using(&chart, |ctx| {
        let pattern = raster(1.0);
        let fixed = stations(pattern.generate(ctx).unwrap());
        assert_eq!(fixed, vec![-2.5, -1.5, -0.5, 0.5, 1.5, 2.5]);
        let rows = stations(pattern.with_crest(&mesh, 0.0, 0.010).generate(ctx).unwrap());
        let intervals = rows.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>();
        assert!(
            intervals[0] > 1.15 * intervals[intervals.len() - 1],
            "{intervals:?}"
        );
        let limited = stations(
            raster(0.18)
                .with_crest(&mesh, 0.0, 0.010)
                .generate(ctx)
                .unwrap(),
        );
        assert!(limited.windows(2).all(|w| w[1] - w[0] <= 0.18 + 1e-12));
        assert_eq!(fixed, stations(pattern.generate(ctx).unwrap()));
    });
}

#[test]
fn control_refuses_unresolvable_targets_conflicting_modes_and_non_ball_tools() {
    let (frame, chart) = chart(Unit3::X, Unit3::Y);
    let mesh = sheet(frame, |_| 0.0);
    using(&chart, |ctx| {
        let finish = raster(1.0);
        let error = finish
            .with_crest(&mesh, 0.0, 0.002)
            .generate(ctx)
            .unwrap_err();
        assert_eq!(error.kind, PlanErrorKind::ToleranceNotAchievable);
        assert!(error.message.contains("0.002"));
        for target in [0.0, -0.01, f64::NAN, 3.0] {
            assert_eq!(
                finish
                    .with_crest(&mesh, 0.0, target)
                    .generate(ctx)
                    .unwrap_err()
                    .kind,
                PlanErrorKind::InvalidInput
            );
        }
        let flat = Cutter::new(CutterShape::Flat { diameter: 6.0 }, 8.0).unwrap();
        let flat_ctx = PatternCtx {
            cutter: &flat,
            ..*ctx
        };
        assert!(finish.generate(&flat_ctx).is_ok());
        assert!(
            finish
                .with_crest(&mesh, 0.0, 0.01)
                .generate(&flat_ctx)
                .is_err()
        );
        let waterline = Waterline {
            part: &Bvh::new(&mesh),
            allowance: 0.0,
            stepdown: 1.0,
            detect_flats: false,
            flat_angle_tolerance: 0.01,
            stepover: 1.0,
            max_scallop: Some(0.01),
        };
        let result = waterline
            .fixed(Unit3::Z, 120.0)
            .with_crest(0.01)
            .generate(ctx);
        assert_eq!(result.unwrap_err().kind, PlanErrorKind::InvalidInput);
    });
}

#[test]
fn boundary_only_and_a_tilted_tool_cannot_stand_in_for_spaced_indexed_cuts() {
    use chipwise_camcore::{
        axis::Fixed,
        pipeline::{CollisionResponse, MoveFeeds},
    };
    use chipwise_geom::plane2d::Region2;
    use chipwise_toolpath::ToolId;

    let (frame, chart) = chart(Unit3::Z, Unit3::X);
    let mesh = sheet(frame, |_| 0.0);
    let region = Region2::rectangle(Point2::ZERO, Point2::splat(2.0)).unwrap();
    let contours = std::slice::from_ref(&region.components()[0].outer);
    using(&chart, |ctx| {
        let pattern = raster(1.0);
        let adaptive = pattern.with_crest(&mesh, 0.0, 0.010);
        assert_eq!(pattern.generate_on(ctx, contours).unwrap().len(), 1);
        assert!(
            adaptive
                .generate_on(ctx, contours)
                .unwrap_err()
                .message
                .contains("On")
        );
        let waterline = Waterline {
            part: &Bvh::new(&mesh),
            allowance: 0.0,
            stepdown: 1.0,
            detect_flats: true,
            flat_angle_tolerance: 0.01,
            stepover: 1.0,
            max_scallop: None,
        };
        assert_eq!(
            waterline
                .fixed(Unit3::Y, 120.0)
                .generate_on(ctx, contours)
                .unwrap()
                .len(),
            1
        );
        assert!(
            waterline
                .fixed(Unit3::Y, 120.0)
                .with_crest(0.01)
                .generate_on(ctx, contours)
                .is_err()
        );
        let mut job = OpInput {
            op: ctx.op.clone(),
            tool: ToolId("ball".into()),
            chart: ctx.chart,
            region: None,
            pattern: &adaptive,
            policy: &Fixed(Unit3::Y),
            projection: Projection::ToolAxis,
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            allowance: 0.0,
            depth: 0.0,
            feeds: MoveFeeds {
                cut: 100.0,
                lead: 100.0,
                plunge: 50.0,
                ramp: 50.0,
                link: 100.0,
                retract: 100.0,
                rapid: None,
            },
            clearance_margin: 1.0,
            parameters: Default::default(),
        };
        check_job(ctx, &job, 0.0).unwrap();
        assert!(check_job(ctx, &job, 0.2).is_err());
        job.policy = &Fixed(Unit3::Z);
        assert!(check_job(ctx, &job, 0.0).is_err());
    });
}

#[test]
fn levels_cover_the_physical_shallow_band_at_a_turn_and_leave_cleanup_flats_alone() {
    let (frame, chart) = chart(Unit3::Z, Unit3::X);
    let mesh = sampled_sheet(frame, [-3., -1., 1., 3.], |y| {
        0.008 * y + 0.25 * (y.abs() - 1.).max(0.)
    });
    using(&chart, |ctx| {
        let goal = Crest {
            mesh: &mesh,
            allowance_mm: 0.01,
            target_mm: 0.010,
        };
        // The two sloped neighbors tilt the estimated vertex normals, moving
        // both smooth offsets below the middle facet's true tip-height band.
        let sine = 0.008 / 1.000064_f64.sqrt();
        let center = 3.01 / 1.000064_f64.sqrt() - 3.;
        let pitch = sine * goal.flat_pitch(ctx).unwrap();
        let levels = goal
            .schedule(
                ctx,
                None,
                Family::Levels {
                    flat_triangles: BTreeSet::new(),
                },
                [-0.1, 0.2],
                1.,
            )
            .unwrap();
        let band: Vec<_> = levels
            .into_iter()
            .filter(|z| (z - center).abs() < 0.008)
            .collect();
        assert!(band.len() >= 4, "{band:?}");
        assert!(
            band.windows(2)
                .all(|pair| pair[1] - pair[0] <= pitch + 1e-10)
        );

        let flat = sheet(frame, |y| 1e-10 * y);
        let goal = Crest {
            mesh: &flat,
            ..goal
        };
        let family = || Family::Levels {
            flat_triangles: (0..flat.triangles().len() as u32).collect(),
        };
        let levels = goal
            .schedule(ctx, None, family(), [-0.1, 0.1], 0.1)
            .unwrap();
        assert_eq!(levels.len(), 2);
        assert!(
            goal.schedule(ctx, None, family(), [-0.1, 0.1], 1e-8)
                .is_err()
        );
    });
}
