//! Release benchmark and opt-in work counters. Timings use separate runs
//! with the counters off to avoid charging instrumentation to each triangle.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    f64::consts::FRAC_PI_4,
    hint::black_box,
    time::{Duration, Instant},
};

use chipwise_geom::{Bvh, Point3, Unit3, Vec3};

use crate::{
    ClearanceScene, LinearMove, MeshSource, ObstacleKind, SweepOptions, ToolPose, clearance,
    clearance_batch, gouge, swept_clearance, swept_clearance_batch,
};

use super::{
    narrow::{Precision, TriangleWork},
    solid::Solid,
    test_support::{LegacyMesh, long_tool, mold::mold, tessellated_boss, tilted_axis},
};

#[path = "../../tests/clearance_link_timing/replay.rs"]
mod link_timing;

#[derive(Default)]
pub(super) struct Stats {
    pub poses: usize,
    pub axial_prunes: usize,
    pub support_hits: usize,
    pub support_queries: usize,
    pub support: Duration,
    pub triangles: usize,
    pub cells: usize,
    pub nearest_calls: usize,
    pub inside_calls: usize,
    pub candidates: Duration,
    pub narrow: Duration,
    pub nearest: Duration,
    pub inside: Duration,
    pub outside: Duration,
    precision: BTreeMap<(u64, u64, bool), usize>,
    features: BTreeMap<String, Work>,
}

#[derive(Default, Debug)]
struct Work {
    triangles: usize,
    cells: usize,
    max_cells: usize,
    max_depth: u8,
    deep: usize,
    exhausted: usize,
    limited: usize,
}

impl Stats {
    pub(super) fn record_triangle(&mut self, solid: &Solid, work: TriangleWork, exhausted: bool) {
        self.cells += work.cells;
        let label = solid.profile_label(work.best.map(|best| best.tool));
        let group = self.features.entry(label).or_default();
        group.triangles += 1;
        group.cells += work.cells;
        group.max_cells = group.max_cells.max(work.cells);
        group.max_depth = group.max_depth.max(work.depth);
        group.deep += usize::from(work.depth >= 8);
        group.exhausted += usize::from(exhausted);
        group.limited += usize::from(work.limited);
    }
}

thread_local! {
    static STATS: RefCell<Option<Stats>> = const { RefCell::new(None) };
}

pub(super) fn clock() -> Option<Instant> {
    STATS.with(|stats| stats.borrow().as_ref().map(|_| Instant::now()))
}

pub(super) fn record(start: Option<Instant>, update: impl FnOnce(&mut Stats, Duration)) {
    if let Some(start) = start {
        count(|data| update(data, start.elapsed()));
    }
}

fn count(update: impl FnOnce(&mut Stats)) {
    STATS.with(|stats| {
        if let Some(data) = stats.borrow_mut().as_mut() {
            update(data);
        }
    });
}

pub(super) fn count_precision(precision: Precision) {
    count(|data| {
        *data
            .precision
            .entry((
                precision.tolerance.to_bits(),
                precision.cutoff.to_bits(),
                precision.motion,
            ))
            .or_default() += 1;
    });
}

pub(super) fn count_pose() {
    count(|data| data.poses += 1);
}

pub(super) fn count_support_hit() {
    count(|data| data.support_hits += 1);
}

pub(super) fn count_axial_prune() {
    count(|data| data.axial_prunes += 1);
}

pub(super) fn profile<T>(run: impl FnOnce() -> T) -> (Stats, T) {
    STATS.replace(Some(Stats::default()));
    let evaluations = run();
    (STATS.replace(None).unwrap(), evaluations)
}

fn median(mut run: impl FnMut(), count: usize) -> Duration {
    run();
    let mut samples = [Duration::ZERO; 5];
    for elapsed in &mut samples {
        let start = Instant::now();
        run();
        *elapsed = start.elapsed() / count as u32;
    }
    samples.sort_unstable();
    samples[samples.len() / 2]
}

fn measure(label: &str, run: impl Fn() -> usize) {
    let elapsed = median(
        || {
            black_box(run());
        },
        1,
    );
    let (stats, evaluations) = profile(run);
    let us = |elapsed: Duration| elapsed.as_secs_f64() * 1e6;
    println!(
        "{label:26} {:>9.1} us {:>7} tris {:>7} cells {:>5} evals | gather {:>8.1} narrow {:>8.1} nearest {}x/{:>7.1} inside {}x/{:>7.1} outside {:>7.1} us",
        us(elapsed),
        stats.triangles,
        stats.cells,
        evaluations,
        us(stats.candidates.saturating_sub(stats.narrow)),
        us(stats.narrow),
        stats.nearest_calls,
        us(stats.nearest),
        stats.inside_calls,
        us(stats.inside),
        us(stats.outside),
    );
}

fn mold_tip(mesh: &chipwise_geom::TriMesh) -> Point3 {
    Bvh::new(mesh)
        .ray_cast(Point3::new(-25.0, 0.0, 36.0), Unit3::NEG_Z, 36.0)
        .unwrap()
        .point
        + Vec3::Z * 3.5
}

#[test]
fn tilted_mold_chord_keeps_candidate_count_local() {
    let mesh = mold();
    let tip = mold_tip(&mesh);
    let tool = long_tool();
    let scene = benchmark_scene(&mesh, ObstacleKind::Fixture, false);
    let count = |degrees: f64| {
        let start = ToolPose {
            tip,
            axis: tilted_axis(degrees.to_radians(), 3.0 * FRAC_PI_4),
        };
        let end = ToolPose {
            tip: tip - Vec3::X,
            ..start
        };
        let path = LinearMove::new(start, end, &tool).unwrap();
        profile(|| {
            swept_clearance(&scene, &tool, &path, SweepOptions::default())
                .unwrap()
                .evaluations
        })
        .0
        .triangles
    };
    let upright = count(0.0);
    assert!(upright > 0);
    for tilt in [30.0, 45.0, 60.0] {
        let tilted = count(tilt);
        assert!(
            tilted <= 3 * upright,
            "{tilt}° chord visited {tilted} triangles versus {upright} upright"
        );
    }
}

fn benchmark_scene(
    mesh: &chipwise_geom::TriMesh,
    kind: ObstacleKind,
    legacy: bool,
) -> ClearanceScene<'_> {
    let mut scene = ClearanceScene::new();
    let source = MeshSource::new(mesh);
    if legacy {
        scene.add_source("mesh", kind, LegacyMesh(source), 0.0, 0.0)
    } else {
        scene.add_source("mesh", kind, source, 0.0, 0.0)
    }
    .unwrap();
    scene
}

fn benchmark(legacy: bool) {
    let mesh = mold();
    let tip = mold_tip(&mesh);
    let tool = long_tool();
    let scene = benchmark_scene(&mesh, ObstacleKind::Part, legacy);
    let fixture = benchmark_scene(&mesh, ObstacleKind::Fixture, legacy);
    let options = SweepOptions::default();
    let mut poses = Vec::new();
    let mut moves = Vec::new();
    for degrees in [0.0_f64, 30.0, 60.0, 90.0] {
        let pose = ToolPose {
            tip,
            axis: tilted_axis(degrees.to_radians(), 3.0 * FRAC_PI_4),
        };
        measure(&format!("mold clearance {degrees}°"), || {
            black_box(clearance(&fixture, &tool, pose, options.tolerance).unwrap());
            1
        });
        measure(&format!("mold gouge {degrees}°"), || {
            black_box(gouge(&scene, &tool, pose, options.tolerance).unwrap());
            1
        });
        for length in [1.0, 20.0] {
            let end = ToolPose {
                tip: tip - Vec3::X * length,
                ..pose
            };
            let curve = LinearMove::new(pose, end, &tool).unwrap();
            measure(&format!("mold sweep {length} mm {degrees}°"), || {
                swept_clearance(&fixture, &tool, &curve, options)
                    .unwrap()
                    .evaluations
            });
            if length == 1.0 {
                moves.push(curve);
            }
        }
        poses.push(pose);
    }

    let mesh = tessellated_boss(512, 32);
    let scene = benchmark_scene(&mesh, ObstacleKind::Part, legacy);
    for degrees in [0.0_f64, 60.0] {
        let pose = ToolPose {
            tip: Point3::new(1.7, 0.3, 1.0),
            axis: tilted_axis(degrees.to_radians(), 3.0 * FRAC_PI_4),
        };
        measure(&format!("boss gouge {degrees}°"), || {
            black_box(gouge(&scene, &tool, pose, options.tolerance).unwrap());
            1
        });
    }

    for threads in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let poses = poses.repeat(4);
        let moves = moves.repeat(4);
        let pose_time = median(
            || {
                assert!(black_box(pool.install(|| {
                    clearance_batch(&fixture, &tool, &poses, options.tolerance)
                        .into_iter()
                        .all(|result| result.is_ok())
                })));
            },
            poses.len(),
        );
        let move_time = median(
            || {
                assert!(black_box(pool.install(|| {
                    swept_clearance_batch(&fixture, &tool, &moves, options)
                        .into_iter()
                        .all(|result| result.is_ok())
                })));
            },
            moves.len(),
        );
        println!(
            "{threads} threads batch: {:.0} poses/s, {:.0} sweeps/s",
            1.0 / pose_time.as_secs_f64(),
            1.0 / move_time.as_secs_f64(),
        );
    }
}

#[test]
#[ignore = "release benchmark with no timing gate"]
fn clearance_pruning_benchmark() {
    println!("oriented mesh");
    benchmark(false);
    println!("legacy AABB mesh");
    benchmark(true);
}

#[test]
#[ignore = "release replay with separate work counting and timing passes"]
fn clearance_link_timing_work() {
    let mesh = mold();
    let source = MeshSource::new(&mesh);
    let placed = super::solid::PlacedTool::new(ToolPose {
        tip: Point3::ZERO,
        axis: tilted_axis(0.5, 0.75),
    });
    let cold = median(
        || {
            let cache = super::axial::AxialCache::default();
            black_box(cache.get(&source, &placed).unwrap());
        },
        1,
    );
    println!(
        "mold axial support cold setup: {:.3} ms",
        cold.as_secs_f64() * 1e3
    );
    link_timing::benchmark(|count, run| {
        let collect = || {
            let mut evaluations = Vec::with_capacity(count);
            run(&mut |value| evaluations.push(value));
            evaluations
        };
        let (stats, evaluations) = profile(collect);
        let reference = super::narrow::without_triangle_support(collect);
        for (i, (new, old)) in evaluations.iter().zip(reference).enumerate() {
            assert!(
                new <= &old,
                "query {i} used {new} evaluations vs {old} before"
            );
        }
        let n = count as f64;
        let average = |total| total as f64 / n;
        let ms = |elapsed: Duration| elapsed.as_secs_f64() * 1e3 / n;
        if stats.poses != evaluations.into_iter().sum::<usize>() {
            print!(" ({:.2} measured poses/q)", average(stats.poses));
        }
        print!(
            " | {:.1} tris/q {:.1} cells/q | ms/q gather {:.4} narrow {:.4} nearest {:.2}x/{:.4} inside {:.2}x/{:.4} outside {:.4} | axial prunes {:.2}/q, support {:.2} hits + {:.2} queries/q in {:.4} ms/q",
            average(stats.triangles),
            average(stats.cells),
            ms(stats.candidates.saturating_sub(stats.narrow)),
            ms(stats.narrow),
            average(stats.nearest_calls),
            ms(stats.nearest),
            average(stats.inside_calls),
            ms(stats.inside),
            ms(stats.outside),
            average(stats.axial_prunes),
            average(stats.support_hits),
            average(stats.support_queries),
            ms(stats.support),
        );
        for ((tol, cutoff, motion), scans) in stats.precision {
            let tol = f64::from_bits(tol);
            let cutoff = f64::from_bits(cutoff);
            print!(
                "\n  precision {tol:.6} mm, cutoff {cutoff:.6} mm, motion {motion}, {scans} scans"
            );
        }
        for (feature, work) in stats.features {
            let cells_per_triangle = work.cells as f64 / work.triangles as f64;
            print!("\n  {feature}: {cells_per_triangle:.1} cells/triangle {work:?}");
        }
    });
}
