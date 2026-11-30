#[path = "mesh_queries/winding.rs"]
mod winding;

use chipwise_geom::{Bvh, TriMesh, Unit3, Vec3};
use flate2::read::GzDecoder;
use rayon::ThreadPoolBuilder;
use std::{
    fs::File,
    io::Read,
    time::{Duration, Instant},
};

fn mold() -> TriMesh {
    let fixture = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/mesh/mold.json.gz"
    );
    let mut decoder = GzDecoder::new(File::open(fixture).unwrap());
    let mut json = Vec::new();
    decoder.read_to_end(&mut json).unwrap();
    serde_json::from_slice(&json).unwrap()
}

struct Random(u64);

impl Random {
    fn unit_interval(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn vec(&mut self) -> Vec3 {
        Vec3::new(
            self.unit_interval(),
            self.unit_interval(),
            self.unit_interval(),
        )
    }
}

struct Timings {
    build: Duration,
    closest: Duration,
    signed: Duration,
}

fn run(count: usize, check_winding: bool) -> Timings {
    let mesh = mold();
    let triangle_count = mesh.triangles().len();
    assert!(triangle_count > 1_000);
    assert!(mesh.faces().len() > 5);
    assert_eq!(mesh.bounds().extent(), Vec3::new(110.0, 80.0, 35.0));
    let bounds = mesh.bounds().expanded(5.0);
    let extent = bounds.extent();
    let max_distance = extent.length();
    let mut random = Random(0x6d6f_6c64_5750_3031);
    let mut closest = Vec::with_capacity(count);
    let mut cylinders = Vec::with_capacity(count);
    for _ in 0..count {
        let center = bounds.min + random.vec() * extent;
        closest.push((center, max_distance));
        let axis = loop {
            let direction = random.vec() - Vec3::splat(0.5);
            if direction.length_squared() <= 0.25
                && let Some(axis) = Unit3::new(direction)
            {
                break axis.get();
            }
        };
        let half_length = 5.0 + 10.0 * random.unit_interval();
        let radius = 1.0 + 4.0 * random.unit_interval();
        cylinders.push((
            center - axis * half_length,
            center + axis * half_length,
            radius,
        ));
    }

    let one_thread = ThreadPoolBuilder::new().num_threads(1).build().unwrap();
    one_thread.install(|| {
        let started = Instant::now();
        let bvh = Bvh::new(&mesh);
        let build = started.elapsed();

        let started = Instant::now();
        let hits = bvh.closest_point_batch(&closest);
        let closest_elapsed = started.elapsed();

        let started = Instant::now();
        let signed_distances = bvh.signed_distance_batch(&closest);
        let signed = started.elapsed();

        let started = Instant::now();
        let candidate_sets = bvh.triangles_near_segment_cylinder_batch(&cylinders);
        let cylinder = started.elapsed();

        assert_eq!(hits.len(), count);
        assert_eq!(signed_distances.len(), count);
        assert_eq!(candidate_sets.len(), count);
        assert!(
            hits.iter().zip(&signed_distances).all(|(hit, signed)| {
                hit.as_ref().map(|hit| hit.distance) == signed.map(f64::abs)
            })
        );
        if check_winding {
            winding::assert_matches_exact(
                &bvh,
                closest
                    .iter()
                    .step_by(8)
                    .map(|&(point, _)| point)
                    .chain(winding::surface_probes(&mesh, 6))
                    .chain([Vec3::new(1e5, 2e5, 3e5), Vec3::new(-1e5, 2e5, -3e5)]),
            );
        }
        assert!(hits.iter().all(|hit| {
            hit.as_ref().is_some_and(|hit| {
                (hit.triangle as usize) < triangle_count && hit.distance.is_finite()
            })
        }));
        let (nonempty, sum, max) = candidate_sets
            .iter()
            .map(|result| result.as_ref().unwrap().len())
            .fold((0, 0, 0), |(nonempty, sum, max), size| {
                (nonempty + usize::from(size != 0), sum + size, max.max(size))
            });
        assert!(nonempty > 0 && nonempty < count);
        assert!(max < triangle_count);
        let rate = |time: Duration| count as f64 / time.as_secs_f64();
        let mean = sum as f64 / count as f64;
        println!("Mold, {triangle_count} triangles, one Rayon thread");
        println!("  BVH build {build:.2?}");
        println!(
            "  {count} closest-point queries in {closest_elapsed:.2?} ({:.0}/s)",
            rate(closest_elapsed)
        );
        println!(
            "  {count} signed-distance queries in {signed:.2?} ({:.0}/s)",
            rate(signed)
        );
        println!(
            "  {count} cylinder queries in {cylinder:.2?} ({:.0}/s)",
            rate(cylinder)
        );
        println!("  {nonempty} nonempty candidate sets, mean {mean:.1}, max {max}");
        Timings {
            build,
            closest: closest_elapsed,
            signed,
        }
    })
}

#[test]
fn mold_query_smoke() {
    run(128, true);
}

#[test]
#[ignore = "single-threaded release timing gate"]
fn mold_query_timing() {
    let timings = run(100_000, false);
    if !cfg!(debug_assertions) {
        assert!(
            timings.build < Duration::from_millis(200),
            "BVH build: {:?}",
            timings.build
        );
        assert!(
            timings.closest < Duration::from_secs(2),
            "closest point: {:?}",
            timings.closest
        );
        assert!(
            timings.signed < Duration::from_secs(20),
            "signed distance: {:?}",
            timings.signed
        );
    }
}
