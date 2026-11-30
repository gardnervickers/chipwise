use std::{fs::File, process::Command, time::Instant};

use chipwise_contact::{LocateGrid, LocateQuery, Locator};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{Bvh, Point3, TriMesh, Unit3, Vec3, glam::DQuat, tolerance::ToleranceBudget};
use flate2::read::GzDecoder;
use rayon::ThreadPoolBuilder;
use serde::Deserialize;

fn mold() -> TriMesh {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../chipwise-geom/tests/fixtures/mesh/mold.json.gz"
    );
    serde_json::from_reader(GzDecoder::new(File::open(path).unwrap())).unwrap()
}

#[derive(Deserialize)]
struct Camlib {
    origin: Point3,
    nx: usize,
    ny: usize,
    step: f64,
    t_min: f64,
    t_max: f64,
    radius: f64,
    tip_z: Vec<Option<f64>>,
}

impl Camlib {
    fn read() -> Self {
        let gzip = include_bytes!("fixtures/locate/camlib-ball-mold.json.gz");
        serde_json::from_reader(GzDecoder::new(gzip.as_slice())).unwrap()
    }

    fn grid(&self) -> LocateGrid {
        LocateGrid {
            origin: self.origin,
            axis: Unit3::Z,
            x_dir: Unit3::X,
            nx: self.nx,
            ny: self.ny,
            step: self.step,
            t_min: self.t_min,
            t_max: self.t_max,
        }
    }

    fn queries(&self) -> Vec<LocateQuery> {
        (0..self.ny)
            .flat_map(|j| {
                (0..self.nx).map(move |i| {
                    LocateQuery::axial(
                        self.origin + Vec3::new(i as f64 * self.step, j as f64 * self.step, 0.0),
                        Unit3::Z,
                        self.t_min,
                        self.t_max,
                    )
                })
            })
            .collect()
    }
}

#[test]
fn camlib_z_up_and_batch_bytes() {
    let reference = Camlib::read();
    let mesh = mold();
    let bvh = Bvh::new(&mesh);
    let cutter = Cutter::new(
        CutterShape::Ball {
            diameter: reference.radius * 2.0,
        },
        12.0,
    )
    .unwrap();
    let locator = Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing()).unwrap();
    let queries = reference.queries();
    let sequential: Vec<_> = queries.iter().map(|query| locator.locate(query)).collect();
    let expected = serde_json::to_vec(&sequential).unwrap();
    for n_threads in [1, 2, 8] {
        let pool = ThreadPoolBuilder::new()
            .num_threads(n_threads)
            .build()
            .unwrap();
        let grid = pool.install(|| locator.locate_grid(&reference.grid()).unwrap());
        assert_eq!(
            serde_json::to_vec(&grid).unwrap(),
            expected,
            "grid on {n_threads} threads"
        );
        let batch = pool.install(|| locator.locate_batch(&queries));
        assert_eq!(
            serde_json::to_vec(&batch).unwrap(),
            expected,
            "batch on {n_threads} threads"
        );
    }
    assert_eq!(sequential.len(), reference.tip_z.len());
    let mut max_dz = 0.0_f64;
    let mut touched = 0;
    for ((actual, expected), query) in sequential.iter().zip(reference.tip_z).zip(queries) {
        let actual = actual.as_ref().unwrap();
        assert_eq!(
            actual.touched,
            expected.is_some(),
            "query {query:?}, got {actual:?}"
        );
        if let Some(z) = expected {
            let dz = (actual.tip.z - z).abs();
            assert!(
                dz <= 1e-5,
                "query {query:?}, predicted {}, camlib {z}, |dz| {dz}",
                actual.tip.z
            );
            max_dz = max_dz.max(dz);
            touched += 1;
        } else {
            assert_eq!(actual.t, query.t_min);
        }
    }
    println!(
        "Camlib Z-up, {} queries, {touched} contacts, {} misses, max |dz| {max_dz:.12e} mm",
        sequential.len(),
        sequential.len() - touched
    );
}

#[test]
#[ignore = "200,000-point release timing on the mold at two orientations"]
fn locate_mold_timing() {
    let mesh = mold();
    let bvh = Bvh::new(&mesh);
    let cutter = Cutter::new(CutterShape::Ball { diameter: 6.0 }, 12.0).unwrap();
    let locator = Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing()).unwrap();
    let pool = ThreadPoolBuilder::new().build().unwrap();
    for tilt in [0.0_f64, 30.0] {
        let rotation = DQuat::from_rotation_x(tilt.to_radians());
        let grid = LocateGrid {
            origin: Vec3::new(0.0, 0.0, 17.5) + rotation * Vec3::new(-60.0, -48.0, 0.0),
            axis: Unit3::new(rotation * Vec3::Z).unwrap(),
            x_dir: Unit3::X,
            nx: 500,
            ny: 400,
            step: 0.24,
            t_min: -60.0,
            t_max: 60.0,
        };
        if let Ok(load) = Command::new("uptime").output() {
            print!("{}° start {}", tilt, String::from_utf8_lossy(&load.stdout));
        }
        let start = Instant::now();
        let results = pool.install(|| locator.locate_grid(&grid).unwrap());
        let elapsed = start.elapsed().as_secs_f64();
        assert_eq!(results.len(), grid.nx * grid.ny);
        let contacts = results
            .iter()
            .filter(|r| r.as_ref().unwrap().touched)
            .count();
        assert!(contacts > 0 && contacts < results.len());
        println!(
            "{tilt}° | {} points | {elapsed:.3} s | {:.0} points/s | {} Rayon threads | {contacts} contacts",
            results.len(),
            results.len() as f64 / elapsed,
            pool.current_num_threads(),
        );
    }
}
