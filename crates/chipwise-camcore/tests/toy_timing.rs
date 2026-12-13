use std::{
    env,
    io::Read,
    process::Command,
    sync::Mutex,
    time::{Duration, Instant},
};

use chipwise_camcore::{
    axis::{Admissible, ChartNormal},
    chart::PlaneChart,
    pattern::{LineDirection, ParallelLines},
    pipeline::{
        CollisionResponse, DirectRetractLinker, MoveFeeds, OpInput, PlanEnv, ProgressSink, Stage,
        plan,
    },
};
use chipwise_contact::{
    BoundaryPoint, BoundaryTriangle, ClearanceScene, ContactError, DistanceSource, LinearMove,
    LocateQuery, Locator, MeshSource, ObstacleKind, SweepOptions, SweepStatus, ToolPose,
    swept_clearance,
};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{
    Aabb2, Aabb3, Bvh, Chart, FaceId, FaceInfo, MeshBuildOptions, Part, Point2, Point3, Rigid,
    SurfaceHint, TriMesh, Unit3, Vec3,
    glam::DQuat,
    plane2d::Region2,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use chipwise_toolpath::{OpId, Span, ToolId};
use flate2::read::GzDecoder;
use rayon::ThreadPoolBuilder;

fn coupon() -> TriMesh {
    let face = FaceId(0);
    TriMesh::new(
        vec![
            Point3::ZERO,
            Point3::new(20.0, 0.0, 0.0),
            Point3::new(20.0, 12.0, 0.0),
            Point3::new(0.0, 12.0, 0.0),
        ],
        vec![[0, 1, 2], [0, 2, 3]],
        vec![face; 2],
        vec![FaceInfo {
            id: face,
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap()
}

fn mold() -> TriMesh {
    let mut json = Vec::new();
    GzDecoder::new(
        include_bytes!("../../chipwise-geom/tests/fixtures/mesh/mold.json.gz").as_slice(),
    )
    .read_to_end(&mut json)
    .unwrap();
    serde_json::from_slice(&json).unwrap()
}

#[test]
#[ignore = "reports raster planning times on the coupon and a mold window"]
fn raster_timing() {
    let mold_window = Aabb2::from_points([Point2::new(35.0, 23.0), Point2::new(41.0, 29.0)]);
    time_rasters(
        [
            ("coupon", coupon(), None),
            ("mold window", mold(), Some(mold_window)),
        ],
        &[1, 14],
    );
}

#[test]
#[ignore = "reports raster planning times over the full mold bounds"]
fn whole_mold_raster_timing() {
    time_rasters([("mold", mold(), None)], &[14]);
}

#[test]
#[ignore = "reports raster planning times for a selected square on the mold"]
fn mold_window_raster_timing() {
    let side = env::var("CHIPWISE_MOLD_WINDOW_MM").map_or(6.0, |text| text.parse().unwrap());
    let mesh = mold();
    let bounds = mesh.bounds();
    let part_min = bounds.min.truncate();
    let part_max = bounds.max.truncate();
    let extent = Point2::splat(side);
    assert!(side > 0.0 && extent.cmple(part_max - part_min).all());
    let center = Point2::new(38.0, 26.0);
    let from = (center - extent * 0.5).clamp(part_min, part_max - extent);
    let window = Aabb2::from_points([from, from + extent]);
    println!(
        "mold window: {side} × {side} mm, {from} to {}",
        from + extent
    );
    time_rasters([("mold window", mesh, Some(window))], &[14]);
}

#[derive(Default)]
struct TimingProgress(Mutex<Option<(Stage, Instant)>>);

impl ProgressSink for TimingProgress {
    fn report(&self, fraction: f64, stage: Stage) {
        let now = Instant::now();
        let mut active = self.0.lock().unwrap();
        if let Some((previous, started)) = active.take() {
            println!("  {previous:?} completed in {:.3?}", now - started);
        }
        if fraction < 1.0 {
            println!("  entering {stage:?}");
            *active = Some((stage, now));
        }
    }
}

fn timing_assembly() -> Assembly {
    Assembly::new(
        Cutter::new(CutterShape::Ball { diameter: 6.0 }, 40.0).unwrap(),
        AssemblyGeometry {
            stickout: 45.0,
            shank_diameter: 6.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

fn fits() -> [(&'static str, &'static str, DQuat); 2] {
    [
        ("up", "unrotated", DQuat::IDENTITY),
        (
            "tilted",
            "tilted 30 degrees",
            DQuat::from_axis_angle(Vec3::new(1.0, 2.0, -0.5).normalize(), 30_f64.to_radians()),
        ),
    ]
}

fn time_rasters(
    fixtures: impl IntoIterator<Item = (&'static str, TriMesh, Option<Aabb2>)>,
    default_workers: &[usize],
) {
    let assembly = timing_assembly();
    let workers = env::var("CHIPWISE_TIMING_WORKERS")
        .ok()
        .map(|text| text.parse::<usize>().unwrap());
    let orientation = env::var("CHIPWISE_TIMING_ORIENTATION").ok();
    assert!(
        orientation
            .as_deref()
            .is_none_or(|name| matches!(name, "up" | "tilted"))
    );
    let threads = workers
        .as_ref()
        .map_or(default_workers, std::slice::from_ref);
    for (name, original, window) in fixtures {
        let bounds = original.bounds();
        let window = window
            .unwrap_or_else(|| Aabb2::from_points([bounds.min.truncate(), bounds.max.truncate()]));
        let region = Region2::rectangle(window.min, window.max).unwrap();
        for (tag, orientation_name, rotation) in fits() {
            if orientation
                .as_deref()
                .is_some_and(|selected| selected != tag)
            {
                continue;
            }
            let chart = PlaneChart::new(
                Rigid::<Chart, Part>::from_rotation_translation(rotation, Vec3::ZERO).unwrap(),
            );
            let mesh = original
                .transformed(
                    &Rigid::<Part, Part>::from_rotation_translation(rotation, Vec3::ZERO).unwrap(),
                )
                .unwrap();
            let bvh = Bvh::new(&mesh);
            let mut scene = ClearanceScene::new();
            scene.add_part(name, &mesh, 0.0, 0.0).unwrap();
            let pattern = ParallelLines {
                angle: 0.0,
                stepover: 0.5,
                direction: LineDirection::Zigzag,
                extend: 0.0,
            };
            let job = OpInput {
                op: OpId(name.into()),
                tool: ToolId("ball-6".into()),
                chart: &chart,
                region: Some(&region),
                pattern: &pattern,
                policy: &ChartNormal,
                projection: chipwise_camcore::pipeline::Projection::ToolAxis,
                fit_located_arcs: false,
                collision_response: CollisionResponse::Trim,
                allowance: 0.0,
                depth: bounds.min.z - 0.5,
                clearance_margin: 3.0,
                feeds: MoveFeeds {
                    cut: 500.0,
                    lead: 300.0,
                    plunge: 100.0,
                    ramp: 200.0,
                    link: 500.0,
                    retract: 500.0,
                    rapid: None,
                },
                parameters: Default::default(),
            };
            for &count in threads {
                let pool = ThreadPoolBuilder::new().num_threads(count).build().unwrap();
                if let Ok(load) = Command::new("uptime").output() {
                    print!("{}", String::from_utf8_lossy(&load.stdout));
                }
                let progress = TimingProgress::default();
                let env = &mut PlanEnv {
                    pose_obstacles: None,
                    part: &mesh,
                    part_bvh: &bvh,
                    scene: &scene,
                    assembly: &assembly,
                    admissible: &Admissible::All,
                    tolerance: ToleranceBudget::finishing(),
                    stock: None,
                    cancellation: Default::default(),
                    progress: Some(&progress),
                };
                println!("{name} | {orientation_name} | {count} threads | starting raster");
                let started = Instant::now();
                let result = pool.install(|| plan(&job, env, &DirectRetractLinker));
                let result = result.map(|linked| linked.path);
                let elapsed = started.elapsed();
                match result {
                    Ok(path) => {
                        let motions: usize = path
                            .spans
                            .iter()
                            .map(|span| match span {
                                Span::ConstantAxis { moves, .. } => moves.len(),
                                Span::Simultaneous { samples, .. } => {
                                    samples.len().saturating_sub(1)
                                }
                                Span::Reposition { .. } => 1,
                                _ => 0,
                            })
                            .sum();
                        println!(
                            "{name} | {orientation_name} | {count} threads | {elapsed:.3?} | {} motions",
                            motions
                        );
                    }
                    Err(error) => println!(
                        "{name} | {orientation_name} | {count} threads | {elapsed:.3?} | {error}"
                    ),
                }
            }
        }
    }
}

#[derive(Default, Debug)]
struct SweepBreakdown {
    candidate_queries: usize,
    candidates: usize,
    candidate_lookup: Duration,
    triangle_callback: Duration,
    nearest_boundary: Duration,
    contains: Duration,
    outside_radius: Duration,
}

struct MeasuredMesh<'a> {
    source: MeshSource<'a>,
    stats: &'a Mutex<SweepBreakdown>,
}

impl DistanceSource for MeasuredMesh<'_> {
    fn bounds(&self) -> Option<Aabb3> {
        self.source.bounds()
    }

    fn nearest_boundary(&self, point: Point3) -> Option<BoundaryPoint> {
        let now = Instant::now();
        let nearest = self.source.nearest_boundary(point);
        self.stats.lock().unwrap().nearest_boundary += now.elapsed();
        nearest
    }

    fn boundary_candidates(
        &self,
        bounds: &Aabb3,
        visit: &mut dyn FnMut(BoundaryTriangle),
    ) -> Result<(), ContactError> {
        let now = Instant::now();
        let mut candidates = 0;
        let mut callback = Duration::ZERO;
        let result = self.source.boundary_candidates(bounds, &mut |triangle| {
            candidates += 1;
            let begin = Instant::now();
            visit(triangle);
            callback += begin.elapsed();
        });
        let total = now.elapsed();
        let mut stats = self.stats.lock().unwrap();
        stats.candidate_queries += 1;
        stats.candidates += candidates;
        stats.candidate_lookup += total.saturating_sub(callback);
        stats.triangle_callback += callback;
        result
    }

    fn contains(&self, point: Point3) -> bool {
        let now = Instant::now();
        let contains = self.source.contains(point);
        self.stats.lock().unwrap().contains += now.elapsed();
        contains
    }

    fn signed_distance_is_lipschitz(&self) -> bool {
        self.source.signed_distance_is_lipschitz()
    }

    fn outside_radius(&self, point: Point3, distance: f64) -> f64 {
        let now = Instant::now();
        let radius = self.source.outside_radius(point, distance);
        self.stats.lock().unwrap().outside_radius += now.elapsed();
        radius
    }
}

#[test]
#[ignore = "profiles WP-12 sweeps on located chords of the mold"]
fn sample_mold_swept_clearance() {
    let original = mold();
    let tool = timing_assembly();
    let budget = ToleranceBudget::finishing();
    let options = SweepOptions {
        tolerance: budget.share(ToleranceStage::Contact),
        ..SweepOptions::default()
    };
    let profile_points = [
        (35.0, 23.0),
        (36.0, 24.0),
        (37.0, 25.0),
        (38.0, 26.0),
        (39.0, 27.0),
        (40.0, 28.0),
    ];

    let reference_bvh = Bvh::new(&original);
    let locator = Locator::new(&reference_bvh, tool.cutter(), 0.0, &budget).unwrap();
    let tip_pairs = profile_points.map(|(x, y)| {
        [x, x + 1.0].map(|x| {
            let guide = Vec3::new(x, y, -0.5);
            let sample = locator
                .locate(&LocateQuery::axial(guide, Unit3::Z, 0.0, 39.0))
                .unwrap();
            assert!(sample.touched, "missing contact at {x}, {y}");
            sample.tip
        })
    });

    for (_, orientation, rotation) in fits() {
        let frame = Rigid::<Part, Part>::from_rotation_translation(rotation, Vec3::ZERO).unwrap();
        let mesh = original.transformed(&frame).unwrap();
        let axis = Unit3::new(rotation * Vec3::Z).unwrap();
        let mut scene = ClearanceScene::new();
        scene.add_part("mold", &mesh, 0.0, 0.0).unwrap();
        let stats = Mutex::new(SweepBreakdown::default());
        let source = MeasuredMesh {
            source: MeshSource::new(&mesh),
            stats: &stats,
        };
        let is_closed = source.signed_distance_is_lipschitz();
        let mut counted = ClearanceScene::new();
        counted
            .add_source("mold", ObstacleKind::Part, source, 0.0, 0.0)
            .unwrap();

        let moves = tip_pairs.map(|tips| {
            let [start, end] = tips.map(|tip| ToolPose {
                tip: rotation * tip,
                axis,
            });
            LinearMove::new(start, end, &tool).unwrap()
        });
        let mut times = Vec::new();
        for (i, motion) in moves.iter().enumerate() {
            let start = Instant::now();
            let report = swept_clearance(&scene, &tool, motion, options).unwrap();
            let elapsed = start.elapsed();
            times.push(elapsed);
            assert!(matches!(report.status, SweepStatus::Clear));
            let measured = swept_clearance(&counted, &tool, motion, options).unwrap();
            assert_eq!(report, measured);
            let detail = std::mem::take(&mut *stats.lock().unwrap());
            println!(
                "{orientation} sample {i}: {elapsed:.3?}, {} evaluations, margin {:.3} mm, {detail:?}",
                report.evaluations, report.min_sampled
            );
        }
        times.sort_unstable();
        let middle = times.len() / 2;
        let median = (times[middle - 1] + times[middle]) / 2;
        println!(
            "{orientation}: {median:.3?} median of {} chords, closed={is_closed}",
            times.len()
        );
    }
}
