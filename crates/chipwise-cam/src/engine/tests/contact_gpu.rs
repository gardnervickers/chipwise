use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use chipwise_contact::{
    CandidateCull, ContactBackend, ContactError, LocateContact, LocateGrid, LocateQuery, Locator,
    RadialMatch, RadialPacket, ScalarCull, SimdCull,
};
use chipwise_contact_gpu::{CullStats, GpuCull, InitError};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{Bvh, TriMesh, Unit3, Vec2, Vec3, tolerance::ToleranceBudget};
use rayon::{ThreadPool, ThreadPoolBuilder};

use super::super::{NextRegistry, environment::mesh_from_step};
use crate::{Job, Planner, analyse_step};

const PARTS: [(&str, &[u8]); 3] = [
    (
        "mold",
        include_bytes!("../../../../../cam/samples/mold.step"),
    ),
    (
        "bracket",
        include_bytes!("../../../../../cam/samples/bracket.step"),
    ),
    (
        "manifold",
        include_bytes!("../../../../../cam/samples/manifold.step"),
    ),
];
const LOCATOR_THRESHOLDS: [usize; 5] = [0, 1_024, 8_192, 65_536, 1_048_576];
const TRIALS: usize = 3;

fn mesh(step: &[u8]) -> TriMesh {
    mesh_from_step(&analyse_step(step).unwrap(), false).unwrap()
}

fn pool(workers: usize) -> ThreadPool {
    ThreadPoolBuilder::new()
        .num_threads(workers)
        .build()
        .unwrap()
}

fn gpu(name: &str, min_pairs: usize) -> Option<GpuCull> {
    match GpuCull::try_new(min_pairs) {
        Ok(gpu) => {
            let adapter = gpu.adapter_info().unwrap();
            println!(
                "{name}: GPU adapter {:?} ({:?})",
                adapter.device_type, adapter.backend
            );
            Some(gpu)
        }
        Err(error @ InitError::NoAdapter(_)) => {
            println!("{name}: skipping GPU runs: {error}");
            None
        }
        Err(error) => panic!("{name}: {error}"),
    }
}

fn threshold() -> usize {
    std::env::var("CHIPWISE_CONTACT_GPU_MIN_PAIRS").map_or(0, |value| value.parse().unwrap())
}

fn ball() -> Cutter {
    Cutter::new(CutterShape::Ball { diameter: 6.0 }, 12.0).unwrap()
}

fn grid(mesh: &TriMesh, step: f64) -> LocateGrid {
    let bounds = mesh.bounds();
    let min = bounds.min - Vec3::new(4.0, 4.25, 0.0);
    let max = bounds.max + Vec3::new(4.0, 4.25, 0.0);
    LocateGrid {
        origin: min.with_z(0.0),
        axis: Unit3::Z,
        x_dir: Unit3::X,
        nx: ((max.x - min.x) / step).ceil() as usize + 1,
        ny: ((max.y - min.y) / step).ceil() as usize + 1,
        step,
        t_min: min.z - 15.0,
        t_max: max.z + 15.0,
    }
}

fn guides(grid: &LocateGrid) -> impl Iterator<Item = Vec3> + '_ {
    let x = grid.x_dir.get();
    let y = grid.axis.get().cross(x);
    (0..grid.nx * grid.ny).map(move |i| {
        grid.origin
            + x * ((i % grid.nx) as f64 * grid.step)
            + y * ((i / grid.nx) as f64 * grid.step)
    })
}

fn locator<'a>(bvh: &'a Bvh<'a>, cutter: &Cutter, backend: ContactBackend) -> Locator<'a> {
    Locator::new(bvh, cutter, 0.0, &ToleranceBudget::finishing())
        .unwrap()
        .with_backend(backend)
}

fn contact_bits(contact: &LocateContact) -> Vec<u64> {
    [contact.t.to_bits()]
        .into_iter()
        .chain(contact.tip.to_array().map(f64::to_bits))
        .chain(contact.cc_point.to_array().map(f64::to_bits))
        .chain(
            contact
                .cc_normal
                .into_iter()
                .chain(contact.tool_normal)
                .flat_map(|normal| normal.get().to_array().map(f64::to_bits)),
        )
        .collect()
}

fn assert_outputs(
    a: &[Result<LocateContact, ContactError>],
    b: &[Result<LocateContact, ContactError>],
) {
    let expected = serde_json::to_vec(a).unwrap();
    assert!(
        expected == serde_json::to_vec(b).unwrap(),
        "serialized locate results differ"
    );
    assert_eq!(a.len(), b.len());
    for (a, b) in a.iter().zip(b) {
        if let (Ok(a), Ok(b)) = (a, b) {
            assert_eq!(contact_bits(a), contact_bits(b));
        }
    }
}

#[test]
fn locator_device_bit_equivalence() {
    let gpu = gpu("mold, bracket, manifold", 0);
    for (name, step) in PARTS {
        let mesh = mesh(step);
        let bvh = Bvh::new(&mesh);
        let cutter = ball();
        let [scalar, simd] =
            [ContactBackend::Scalar, ContactBackend::Simd].map(|mode| locator(&bvh, &cutter, mode));
        let device = gpu
            .as_ref()
            .map(|gpu| locator(&bvh, &cutter, ContactBackend::Simd).with_candidate_culler(gpu));
        let base = grid(&mesh, 0.43);
        let tilted = Unit3::new(Vec3::new(0.0, -0.15, 1.0)).unwrap();
        println!("{name}: {} triangles", mesh.triangles().len());
        for axis in [Unit3::Z, tilted] {
            let grid = LocateGrid {
                origin: (mesh.bounds().min + mesh.bounds().max).with_z(0.0) * 0.5
                    - Vec3::new(6.0, 4.0, 0.0),
                nx: 29,
                ny: 21,
                axis,
                ..base
            };
            let queries: Vec<_> = guides(&grid)
                .map(|guide| LocateQuery::axial(guide, axis, grid.t_min, grid.t_max))
                .collect();
            let mut oblique = queries.clone();
            for query in &mut oblique {
                query.direction = Unit3::new(Vec3::new(0.0, 0.35, 1.0)).unwrap();
            }
            let expected = pool(1).install(|| {
                (
                    scalar.locate_grid(&grid).unwrap(),
                    scalar.locate_batch(&queries),
                    scalar.locate_batch(&oblique),
                )
            });
            for workers in [1, 8] {
                let installed = pool(workers);
                let before = gpu.as_ref().map(GpuCull::stats);
                let probe = MeasuredSimd::default();
                let instrumented =
                    locator(&bvh, &cutter, ContactBackend::Simd).with_candidate_culler(&probe);
                installed.install(|| {
                    let backends = [&simd, &instrumented]
                        .into_iter()
                        .chain(device.iter().cycle().take(3));
                    for locator in backends {
                        assert_outputs(&expected.0, &locator.locate_grid(&grid).unwrap());
                        assert_outputs(&expected.1, &locator.locate_batch(&queries));
                        assert_outputs(&expected.2, &locator.locate_batch(&oblique));
                        let single: Vec<_> = queries.iter().map(|q| locator.locate(q)).collect();
                        assert_outputs(&expected.1, &single);
                    }
                });
                assert!(
                    probe.0.into_inner().unwrap().pairs != 0,
                    "{name}, {axis:?}, {workers} workers: no nonempty radial input"
                );
                if let Some((gpu, before)) = gpu.as_ref().zip(before) {
                    let after = gpu.stats();
                    assert!(
                        after.gpu_packets > before.gpu_packets,
                        "{name}, {axis:?}, {workers} workers: culler did not dispatch"
                    );
                    assert_eq!(after.fallbacks - before.fallbacks, after.busy - before.busy);
                }
            }
        }
    }
}

fn median(times: &mut [f64]) -> f64 {
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

fn print_stats(label: &str, stats: &CullStats) {
    let histogram: Vec<_> = stats
        .pair_histogram
        .iter()
        .copied()
        .enumerate()
        .filter(|&(_, n)| n > 0)
        .collect();
    println!(
        "{label}: {} packets ({} empty), {} pairs, max {} pairs, log2 histogram {histogram:?}, {} matches, {} GPU, {} SIMD fallback ({} threshold, {} busy, {} unavailable, {} limits, {} readback errors, {} timeouts); worker sums upload {:?}, submit {:?}, wait/map/decode {:?}, SIMD {:?}",
        stats.packets,
        stats.empty_packets,
        stats.pairs,
        stats.max_pairs,
        stats.matches,
        stats.gpu_packets,
        stats.fallbacks,
        stats.below_threshold,
        stats.busy,
        stats.unavailable,
        stats.limits,
        stats.readback_errors,
        stats.timeouts,
        stats.upload,
        stats.dispatch,
        stats.readback,
        stats.simd,
    );
}

#[derive(Default)]
struct MeasuredSimd(Mutex<CullStats>);

impl CandidateCull for MeasuredSimd {
    fn radial_candidates(&self, packet: RadialPacket<'_>, matches: &mut Vec<RadialMatch>) {
        let pairs = packet.centers.len() * packet.reach_squared.len();
        let started = Instant::now();
        SimdCull.radial_candidates(packet, matches);
        let elapsed = started.elapsed();
        let mut stats = self.0.lock().unwrap();
        stats.packets += 1;
        if pairs == 0 {
            stats.empty_packets += 1;
        } else {
            stats.max_pairs = stats.max_pairs.max(pairs);
            stats.pair_histogram[pairs.ilog2() as usize] += 1;
        }
        stats.pairs += pairs as u64;
        stats.matches += matches.len() as u64;
        stats.simd += elapsed;
    }
}

#[test]
#[ignore = "alternating optimized sample locator timings with warm devices"]
fn mold_locator_gpu_timing() {
    for (name, step) in PARTS {
        time_locator(name, step);
    }
}

fn time_locator(name: &str, step: &[u8]) {
    let mesh = mesh(step);
    let grid = grid(&mesh, 0.24);
    let bvh = Bvh::new(&mesh);
    let cutter = ball();
    println!(
        "{name}: {} triangles, {} grid queries",
        mesh.triangles().len(),
        grid.nx * grid.ny
    );
    let mut expected = None;
    for workers in [1, 8] {
        let pool = pool(workers);
        let run = |locator: &Locator<'_>| pool.install(|| locator.locate_grid(&grid).unwrap());
        let probe = MeasuredSimd::default();
        let started = Instant::now();
        let measured =
            run(&locator(&bvh, &cutter, ContactBackend::Simd).with_candidate_culler(&probe));
        let elapsed = started.elapsed();
        let stats = probe.0.into_inner().unwrap();
        println!(
            "{name}: {workers} workers, wrapped grid {:.3} ms wall, radial SIMD {:.3} ms worker time",
            elapsed.as_secs_f64() * 1e3,
            stats.simd.as_secs_f64() * 1e3,
        );
        print_stats(
            &format!("{name}: {workers} workers, wrapped SIMD grid"),
            &stats,
        );
        let expected = expected.get_or_insert_with(|| measured.clone());
        assert_outputs(expected, &measured);

        let mut cullers = Vec::new();
        if let Some(first) = gpu(name, LOCATOR_THRESHOLDS[0]) {
            cullers.push(first);
            for min_pairs in LOCATOR_THRESHOLDS.into_iter().skip(1) {
                cullers.push(GpuCull::try_new(min_pairs).unwrap());
            }
        }
        let mut locators = Vec::from(
            [ContactBackend::Scalar, ContactBackend::Simd].map(|mode| locator(&bvh, &cutter, mode)),
        );
        for gpu in &cullers {
            let device = locator(&bvh, &cutter, ContactBackend::Simd).with_candidate_culler(gpu);
            assert_outputs(expected, &run(&device));
            locators.push(device);
        }
        let mut times = [[0.0; LOCATOR_THRESHOLDS.len() + 2]; TRIALS];
        let variants = locators.len();
        for (trial, sample) in times.iter_mut().enumerate() {
            for variant in (0..variants).map(|i| (trial + i) % variants) {
                let started = Instant::now();
                let output = run(&locators[variant]);
                sample[variant] = started.elapsed().as_secs_f64() * 1e3;
                assert_outputs(expected, &output);
            }
        }
        let median_ms = |i: usize| median(&mut times.map(|sample| sample[i]));
        println!(
            "{name}: {workers} workers, scalar {:.3} ms, SIMD {:.3} ms",
            median_ms(0),
            median_ms(1),
        );
        for (i, (min_pairs, gpu)) in LOCATOR_THRESHOLDS.into_iter().zip(&cullers).enumerate() {
            println!(
                "{name}: {workers} workers, GPU threshold {min_pairs}, warm grid {:.3} ms",
                median_ms(i + 2),
            );
            print_stats(
                &format!("{name}: {workers} workers, GPU threshold {min_pairs}, including warmup"),
                &gpu.stats(),
            );
        }
    }
}

struct FlatBounds {
    min: [Vec<f64>; 2],
    max: [Vec<f64>; 2],
    reach_squared: Vec<f64>,
}

impl FlatBounds {
    fn new(mesh: &TriMesh) -> Self {
        let mut min = [Vec::new(), Vec::new()];
        let mut max = [Vec::new(), Vec::new()];
        for triangle in mesh.triangles() {
            let [a, b, c] = triangle.map(|id| mesh.vertices()[id as usize].truncate());
            let lo = a.min(b).min(c);
            let hi = a.max(b).max(c);
            for axis in 0..2 {
                min[axis].push(lo[axis]);
                max[axis].push(hi[axis]);
            }
        }
        Self {
            min,
            max,
            reach_squared: vec![9.0; mesh.triangles().len()],
        }
    }

    fn packet<'a>(&'a self, centers: &'a [[f64; 2]]) -> RadialPacket<'a> {
        RadialPacket {
            centers,
            min: self.min.each_ref().map(Vec::as_slice),
            max: self.max.each_ref().map(Vec::as_slice),
            reach_squared: &self.reach_squared,
        }
    }

    fn refine(&self, centers: &[[f64; 2]], matches: &mut Vec<RadialMatch>) {
        matches.retain_mut(|hit| {
            let i = hit.candidate as usize;
            let center = Vec2::from_array(centers[hit.query as usize]);
            let min = Vec2::new(self.min[0][i], self.min[1][i]);
            let max = Vec2::new(self.max[0][i], self.max[1][i]);
            hit.distance_squared = (center - center.clamp(min, max)).length_squared();
            hit.distance_squared <= self.reach_squared[i]
        });
    }
}

#[test]
#[ignore = "flat sample radial crossover including input upload, readback and exact CPU recheck"]
fn mold_flat_gpu_crossover() {
    let min_pairs = threshold();
    for (name, step) in PARTS {
        time_flat_crossover(name, step, min_pairs);
    }
}

fn time_flat_crossover(name: &str, step: &[u8], min_pairs: usize) {
    let gpu = gpu(name, min_pairs);
    let mesh = mesh(step);
    let grid = grid(&mesh, 2.0);
    let all_centers: Vec<_> = guides(&grid).map(|g| g.truncate().to_array()).collect();
    let bounds = FlatBounds::new(&mesh);
    let mut crossover = None;
    println!(
        "{name}: {} triangles, {} grid queries, GPU threshold {min_pairs}",
        mesh.triangles().len(),
        all_centers.len()
    );

    for count in [1, 8, 32, 128, 512, all_centers.len()] {
        let centers: Vec<_> = (0..count)
            .map(|i| all_centers[i * all_centers.len() / count])
            .collect();
        let pairs = centers.len() * bounds.reach_squared.len();
        let mut out = [Vec::new(), Vec::new(), Vec::new()];
        let mut times = [[0.0; 3]; TRIALS];
        let variants = if gpu.is_some() { 3 } else { 2 };
        let run = |variant, matches: &mut Vec<RadialMatch>| match variant {
            0 => ScalarCull.radial_candidates(bounds.packet(&centers), matches),
            1 => SimdCull.radial_candidates(bounds.packet(&centers), matches),
            _ => {
                gpu.as_ref()
                    .unwrap()
                    .radial_candidates(bounds.packet(&centers), matches);
                bounds.refine(&centers, matches);
            }
        };
        for (variant, matches) in out[..variants].iter_mut().enumerate() {
            run(variant, matches);
        }
        let before = gpu.as_ref().map(GpuCull::stats);
        for (trial, sample) in times.iter_mut().enumerate() {
            for variant in (0..variants).map(|i| (trial + i) % variants) {
                let started = Instant::now();
                run(variant, &mut out[variant]);
                sample[variant] = started.elapsed().as_secs_f64() * 1e3;
            }
            for matches in &out[1..variants] {
                assert_eq!(out[0].len(), matches.len());
                for (a, b) in out[0].iter().zip(matches) {
                    assert_eq!((a.query, a.candidate), (b.query, b.candidate));
                    assert_eq!(a.distance_squared.to_bits(), b.distance_squared.to_bits());
                }
            }
        }
        let [scalar, simd, gpu_ms] =
            std::array::from_fn(|i| median(&mut times.map(|sample| sample[i])));
        println!(
            "{name}: {count} queries, {pairs} pairs: scalar {scalar:.3} ms, SIMD {simd:.3} ms"
        );
        if let Some((gpu, before)) = gpu.as_ref().zip(before) {
            let after = gpu.stats();
            let dispatched = after.gpu_packets - before.gpu_packets;
            let fallbacks = after.fallbacks - before.fallbacks;
            println!(
                "{name}: {count} queries, GPU {gpu_ms:.3} ms with exact CPU recheck, {dispatched} dispatched, {fallbacks} fallback; worker sums upload {:?}, submit {:?}, wait/map/decode {:?}",
                after.upload - before.upload,
                after.dispatch - before.dispatch,
                after.readback - before.readback,
            );
            if dispatched == TRIALS as u64 && gpu_ms < simd {
                crossover.get_or_insert(pairs);
            }
        }
    }
    if gpu.is_some() {
        println!("{name}: first measured GPU win in tested sizes: {crossover:?} pairs");
    }
}

#[test]
#[ignore = "repeated cold sample planning for an external profiler"]
fn planner_profile_loop() {
    let name = std::env::var("CHIPWISE_PROFILE_PART").unwrap_or_else(|_| "mold".into());
    let step = PARTS
        .iter()
        .find(|(part, _)| *part == name)
        .unwrap_or_else(|| panic!("CHIPWISE_PROFILE_PART must be mold, bracket or manifold"));
    let seconds = std::env::var("CHIPWISE_PROFILE_SECONDS").map_or(20, |value| {
        value
            .parse()
            .expect("CHIPWISE_PROFILE_SECONDS must be an integer")
    });
    assert!(seconds > 0, "CHIPWISE_PROFILE_SECONDS must be positive");
    let duration = Duration::from_secs(seconds);

    // Match the workload in stock_timing::sample_contact_backend_timing.
    let part = analyse_step(step.1).unwrap();
    let mut job = Planner::default()
        .plan_preview_with_registry(&part, Job::default(), &NextRegistry::default())
        .unwrap()
        .job;
    for operation in &mut job.operations {
        operation.enabled &= matches!(
            operation.kind.as_str(),
            "parallel_finish" | "waterline_finish" | "outside_profile" | "facing"
        );
    }
    println!("profile start");
    let start = Instant::now();
    loop {
        Planner::default().plan_preview(&part, job.clone()).unwrap();
        if start.elapsed() >= duration {
            break;
        }
    }
}
