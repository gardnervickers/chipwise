use std::{fs::File, process::Command, time::Instant};

use chipwise_contact::locate::{
    AdaptiveInterval, AdaptiveOptions, Guide, GuideAxes, GuideProjection,
};
use chipwise_contact::{LocateGrid, LocateQuery, Locator};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{
    Bvh, Point3, Polyline3, TriMesh, Unit3, Vec3,
    glam::DQuat,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use flate2::read::GzDecoder;
use rayon::{ThreadPool, ThreadPoolBuilder, prelude::*};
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
        let forced = locator.locate_directional(&query).unwrap();
        assert_eq!(
            forced.touched, actual.touched,
            "forced direction at {query:?}"
        );
        assert!(
            (forced.t - actual.t).abs() <= 1e-9,
            "forced direction at {query:?}: {forced:?}, {actual:?}"
        );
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

fn timing_grid(tilt: f64) -> LocateGrid {
    let rotation = DQuat::from_rotation_x(tilt.to_radians());
    LocateGrid {
        origin: Vec3::new(0.0, 0.0, 17.5) + rotation * Vec3::new(-60.0, -48.0, 0.0),
        axis: Unit3::new(rotation * Vec3::Z).unwrap(),
        x_dir: Unit3::X,
        nx: 500,
        ny: 400,
        step: 0.24,
        t_min: -60.0,
        t_max: 60.0,
    }
}

fn grid_queries(grid: LocateGrid, direction: Unit3) -> Vec<LocateQuery> {
    let axis = grid.axis.get().normalize();
    let x = grid.x_dir.get().normalize();
    let x = (x - axis * x.dot(axis)).normalize();
    let y = axis.cross(x);
    (0..grid.nx * grid.ny)
        .map(|i| LocateQuery {
            guide: grid.origin
                + x * ((i % grid.nx) as f64 * grid.step)
                + y * ((i / grid.nx) as f64 * grid.step),
            axis: grid.axis,
            direction,
            t_min: grid.t_min,
            t_max: grid.t_max,
        })
        .collect()
}

fn ball() -> Cutter {
    Cutter::new(CutterShape::Ball { diameter: 6.0 }, 12.0).unwrap()
}

fn pool() -> ThreadPool {
    ThreadPoolBuilder::new().build().unwrap()
}

fn print_load(label: &str) {
    if let Ok(load) = Command::new("uptime").output() {
        print!("{label} start {}", String::from_utf8_lossy(&load.stdout));
    }
}

#[test]
#[ignore = "200,000-point release timing on the mold at two orientations"]
fn locate_mold_timing() {
    let mesh = mold();
    let bvh = Bvh::new(&mesh);
    let cutter = ball();
    let locator = Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing()).unwrap();
    let pool = pool();
    for tilt in [0.0, 30.0] {
        let grid = timing_grid(tilt);
        print_load(&format!("axial {tilt}°"));
        let start = Instant::now();
        let results = pool.install(|| locator.locate_grid(&grid).unwrap());
        let elapsed = start.elapsed().as_secs_f64();
        assert_eq!(results.len(), grid.nx * grid.ny);
        if let Some(dir) = std::env::var_os("CHIPWISE_LOCATE_SNAPSHOT") {
            for threads in [1, 8] {
                let snapshot_pool = ThreadPoolBuilder::new()
                    .num_threads(threads)
                    .build()
                    .unwrap();
                let snapshot = snapshot_pool.install(|| locator.locate_grid(&grid).unwrap());
                let path = std::path::Path::new(&dir).join(format!("axial-{tilt}-{threads}.json"));
                serde_json::to_writer(
                    std::io::BufWriter::new(File::create(path).unwrap()),
                    &snapshot,
                )
                .unwrap();
            }
        }
        let contacts = results
            .iter()
            .filter(|r| r.as_ref().unwrap().touched)
            .count();
        assert!(contacts > 0 && contacts < results.len());
        println!(
            "axial {tilt}° | {} points | {elapsed:.3} s | {:.0} points/s | {} Rayon threads | {contacts} contacts",
            results.len(),
            results.len() as f64 / elapsed,
            pool.current_num_threads(),
        );
    }
}

#[test]
#[ignore = "compares both directional and axial solvers over two 200,000-point mold grids"]
fn forced_directional_agrees_on_full_axial_grids() {
    let mesh = mold();
    let bvh = Bvh::new(&mesh);
    let cutter = ball();
    let locator = Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing()).unwrap();
    let pool = pool();
    for tilt in [0.0, 30.0] {
        let grid = timing_grid(tilt);
        let queries = grid_queries(grid, grid.axis);
        let axial = pool.install(|| locator.locate_grid(&grid)).unwrap();
        let max_dt = pool.install(|| {
            queries
                .par_iter()
                .zip(axial)
                .map(|(query, axial)| {
                    let axial = axial.unwrap();
                    let directional = locator.locate_directional(query).unwrap();
                    assert_eq!(axial.touched, directional.touched, "{query:?}");
                    let dt = (axial.t - directional.t).abs();
                    assert!(dt <= 1e-9, "{query:?}: {axial:?}, {directional:?}");
                    dt
                })
                .reduce(|| 0.0, f64::max)
        });
        println!(
            "forced direction = axis, {tilt}° tilt, {} points, max |dt| {max_dt:.3e} mm",
            queries.len()
        );
    }
}

#[test]
#[ignore = "200,000-point release timing on a 45-degree projection"]
fn locate_mold_directional_timing() {
    let mesh = mold();
    let bvh = Bvh::new(&mesh);
    let cutter = ball();
    let locator = Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing()).unwrap();
    let pool = pool();
    let direction = Unit3::new(Vec3::new(0.0, 1.0, 1.0)).unwrap();
    let queries = grid_queries(timing_grid(0.0), direction);
    print_load("directional 45°");
    let start = Instant::now();
    let results = pool.install(|| locator.locate_batch(&queries));
    let elapsed = start.elapsed().as_secs_f64();
    let contacts = results
        .iter()
        .filter(|r| r.as_ref().unwrap().touched)
        .count();
    assert!(contacts > 0 && contacts < results.len());
    println!(
        "directional 45° | {} points | {elapsed:.3} s | {:.0} points/s | {} Rayon threads | {contacts} contacts",
        results.len(),
        results.len() as f64 / elapsed,
        pool.current_num_threads(),
    );
}

#[test]
#[ignore = "release timing of both ends of 4,000 push fibres at each of three mold heights"]
fn locate_mold_push_timing() {
    let mesh = mold();
    let bvh = Bvh::new(&mesh);
    let cutter = ball();
    let locator = Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing()).unwrap();
    let pool = pool();
    for z in [8.75, 17.5, 26.25] {
        let guides: Vec<_> = (0..4000)
            .map(|i| Vec3::new(0.0, -44.0 + 88.0 * f64::from(i) / 3999.0, z))
            .collect();
        print_load(&format!("push Z = {z} mm"));
        let start = Instant::now();
        let fibres = pool
            .install(|| locator.locate_push_fibres(&guides, Unit3::Z, Unit3::X, [-65.0, 65.0]))
            .unwrap();
        let elapsed = start.elapsed().as_secs_f64();
        let contacts = fibres
            .iter()
            .flat_map(|fibre| [&fibre.from_min, &fibre.from_max])
            .filter(|result| result.as_ref().unwrap().touched)
            .count();
        assert!(contacts > 0 && contacts <= 2 * fibres.len());
        println!(
            "push Z = {z} mm | {} fibres | {elapsed:.3} s | {:.0} fibres/s | {:.0} queries/s | {} Rayon threads | {contacts} contacts",
            fibres.len(),
            fibres.len() as f64 / elapsed,
            2.0 * fibres.len() as f64 / elapsed,
            pool.current_num_threads(),
        );
    }
}

struct BallPushOracle {
    triangles: Vec<PushTriangle>,
    height: f64,
    y: f64,
}

struct PushTriangle {
    points: [Point3; 3],
    projected: Vec<Point3>,
    x_min: f64,
    x_max: f64,
}

fn clip_z(polygon: &[Point3], z: f64, sign: f64) -> Vec<Point3> {
    let Some(&first) = polygon.last() else {
        return Vec::new();
    };
    let mut result = Vec::new();
    let mut a = first;
    for &b in polygon {
        let a_inside = sign * (a.z - z) >= 0.0;
        let b_inside = sign * (b.z - z) >= 0.0;
        if a_inside != b_inside {
            result.push(a.lerp(b, (z - a.z) / (b.z - a.z)));
        }
        if b_inside {
            result.push(b);
        }
        a = b;
    }
    result
}

fn segment_distance_squared(p: Point3, a: Point3, b: Point3) -> f64 {
    let edge = b - a;
    let delta = p - a;
    let length = edge.length_squared();
    let t = if length == 0.0 {
        0.0
    } else {
        (delta.dot(edge) / length).clamp(0.0, 1.0)
    };
    (delta - t * edge).length_squared()
}

fn sphere_distance_squared(p: Point3, points @ [a, b, c]: [Point3; 3]) -> f64 {
    let cross = (b - a).cross(c - a);
    let square = cross.length_squared();
    if square > 0.0 {
        let height = (p - a).dot(cross);
        let q = p - cross * (height / square);
        if points
            .into_iter()
            .zip([b, c, a])
            .all(|(a, b)| (b - a).cross(q - a).dot(cross) >= 0.0)
        {
            return height * height / square;
        }
    }
    segment_distance_squared(p, a, b)
        .min(segment_distance_squared(p, b, c))
        .min(segment_distance_squared(p, c, a))
}

fn disk_in_projected_polygon(p: Point3, poly: &[Point3], radius: f64) -> bool {
    let mut positive = false;
    let mut negative = false;
    let mut area = 0.0;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        if segment_distance_squared(p, a, b) < radius * radius {
            return true;
        }
        let side = (b - a).cross(p - a).z;
        positive |= side > 0.0;
        negative |= side < 0.0;
        area += (a - poly[0]).cross(b - poly[0]).z;
    }
    area != 0.0 && !(positive && negative)
}

impl BallPushOracle {
    fn new(bvh: &Bvh<'_>, y: f64, height: f64, limits: [f64; 2]) -> Self {
        const RADIUS: f64 = 3.0;
        const TOP: f64 = 12.0;
        let mut indices = Vec::new();
        bvh.triangles_in_aabb(
            &chipwise_geom::Aabb3 {
                min: Vec3::new(limits[0] - RADIUS, y - RADIUS, height),
                max: Vec3::new(limits[1] + RADIUS, y + RADIUS, height + TOP),
            },
            &mut indices,
        )
        .unwrap();
        let triangles = indices
            .into_iter()
            .map(|index| {
                let points @ [a, b, c] = bvh.mesh().triangle(index).unwrap();
                let clipped = clip_z(&points, height + RADIUS, 1.0);
                let projected = clip_z(&clipped, height + TOP, -1.0)
                    .into_iter()
                    .map(|p| p.with_z(0.0))
                    .collect();
                PushTriangle {
                    points,
                    projected,
                    x_min: a.x.min(b.x).min(c.x) - RADIUS,
                    x_max: a.x.max(b.x).max(c.x) + RADIUS,
                }
            })
            .collect();
        Self {
            triangles,
            height,
            y,
        }
    }

    fn occupied(&self, x: f64) -> bool {
        const RADIUS: f64 = 3.0;
        let p = Vec3::new(x, self.y, 0.0);
        let center = p.with_z(self.height + RADIUS);
        self.triangles.iter().any(|tri| {
            (tri.x_min..=tri.x_max).contains(&x)
                && (sphere_distance_squared(center, tri.points) < RADIUS * RADIUS
                    || disk_in_projected_polygon(p, &tri.projected, RADIUS))
        })
    }

    fn first_contact(&self, start: f64, end: f64) -> Option<f64> {
        // Independently bracket penetration using point-to-triangle distance
        // for the ball and the clipped, projected triangle for the cylinder.
        // At these seeded transverse locations the crossings are interior.
        assert!(!self.occupied(start));
        let steps = ((start - end).abs() / 0.025).ceil() as usize;
        let mut clear = start;
        for i in 1..=steps {
            let x = start + (end - start) * i as f64 / steps as f64;
            if self.occupied(x) {
                let mut inside = x;
                for _ in 0..40 {
                    let mid = clear.midpoint(inside);
                    if self.occupied(mid) {
                        inside = mid;
                    } else {
                        clear = mid;
                    }
                }
                return Some(clear.midpoint(inside));
            }
            clear = x;
        }
        None
    }
}

#[test]
fn push_mold_fibre_ends_match_independent_ball_and_cylinder_probes() {
    let mesh = mold();
    let bvh = Bvh::new(&mesh);
    let cutter = ball();
    let budget = ToleranceBudget::finishing();
    let locator = Locator::new(&bvh, &cutter, 0.0, &budget).unwrap();
    let height = 17.5;
    let limits = [-65.0, 65.0];
    let mut seed = 0x5750_3130_6270_7573_u64;
    let guides: Vec<_> = (0..24)
        .map(|i| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let f = (seed >> 11) as f64 / (1_u64 << 53) as f64;
            Vec3::new(0.0, -48.0 + 96.0 * (f + f64::from(i)) / 24.0, height)
        })
        .collect();
    let mut hits = 0;
    let mut maximum_error = 0.0_f64;
    let outcomes = locator
        .locate_push_fibres(&guides, Unit3::Z, Unit3::X, limits)
        .unwrap();
    for (guide, fibre) in guides.into_iter().zip(outcomes) {
        let oracle = BallPushOracle::new(&bvh, guide.y, height, limits);
        let from_min = fibre.from_min.unwrap();
        let from_max = fibre.from_max.unwrap();
        assert_eq!(from_min.touched, from_max.touched, "{guide:?}");
        for (result, [start, end]) in [(from_min, limits), (from_max, [limits[1], limits[0]])] {
            let reference = oracle.first_contact(start, end);
            assert_eq!(result.touched, reference.is_some(), "{guide:?}, {result:?}");
            if let Some(reference) = reference {
                let dt = (result.t - reference).abs();
                maximum_error = maximum_error.max(dt);
                hits += 1;
                assert!(
                    dt <= locator.numerical_tolerance(),
                    "{guide:?}: {result:?} vs {reference}"
                );
            } else {
                assert_eq!(result.t, end);
            }
        }
        if from_min.touched {
            assert!(
                from_min.t <= from_max.t,
                "{guide:?}, {from_min:?}, {from_max:?}"
            );
        }
    }
    assert!(hits > 0 && hits < 48);
    println!("24 seeded mold fibres | {hits} contacts | max |dt| {maximum_error:.3e} mm");
}
fn raster(mesh: &TriMesh) -> Vec<Polyline3> {
    let bounds = mesh.bounds();
    // Quarter-millimetre phase keeps the raster off the exact lateral
    // grazing lines at the 3 mm radius of the ball.
    let margin = Vec3::new(4.0, 4.25, 0.0);
    let min = bounds.min - margin;
    let max = bounds.max + margin;
    let rows = ((max.y - min.y) / 0.5).ceil() as usize + 1;
    (0..rows)
        .map(|i| {
            let y = min.y + i as f64 * 0.5;
            Polyline3::new(vec![Vec3::new(min.x, y, 0.0), Vec3::new(max.x, y, 0.0)]).unwrap()
        })
        .collect()
}

fn raster_guides(paths: &[Polyline3]) -> Vec<Guide<'_>> {
    paths
        .iter()
        .map(|path| Guide {
            path,
            axes: GuideAxes::Fixed(Unit3::Z),
            projection: GuideProjection::ToolAxis,
            t_min: -10.0,
            t_max: 45.0,
        })
        .collect()
}

#[test]
#[ignore = "release timing of a 0.5-mm-stepover raster over the whole mold"]
fn locate_mold_adaptive_timing() {
    let mesh = mold();
    let bvh = Bvh::new(&mesh);
    let cutter = ball();
    let budget = ToleranceBudget::finishing();
    let locator = Locator::new(&bvh, &cutter, 0.0, &budget).unwrap();
    let pool = pool();
    let paths = raster(&mesh);
    let guides = raster_guides(&paths);
    print_load("adaptive raster");
    let start = Instant::now();
    let paths =
        pool.install(|| locator.sample_guides(&guides, &AdaptiveOptions::default(), &budget));
    let elapsed = start.elapsed().as_secs_f64();
    let mut samples = 0;
    let mut queries = 0;
    let mut transitions = 0;
    let mut unresolved = 0;
    let mut jumps = 0;
    let mut grazing = 0;
    for path in paths {
        let path = path.unwrap();
        samples += path.samples.len();
        queries += path.stats.locate_queries;
        transitions += path.stats.transition_intervals - path.stats.jump_intervals;
        unresolved += path.stats.unresolved_intervals;
        jumps += path.stats.jump_intervals;
        grazing += path.stats.grazing_intervals;
    }
    println!(
        "adaptive raster | {} lines | {samples} samples | {queries} queries | {elapsed:.3} s | {:.0} samples/s | {} Rayon threads | {:.3} mm contact share | {transitions} phase transitions | {jumps} jumps | {unresolved} unresolved ({grazing} grazing)",
        guides.len(),
        samples as f64 / elapsed,
        pool.current_num_threads(),
        budget.share(ToleranceStage::Contact),
    );
}

#[test]
#[ignore = "dense 0.04-mm axial samples across the whole mold raster"]
fn adaptive_mold_raster_agrees_with_dense_uniform_drop() {
    let mesh = mold();
    let bvh = Bvh::new(&mesh);
    let cutter = ball();
    let budget = ToleranceBudget::finishing();
    let locator = Locator::new(&bvh, &cutter, 0.0, &budget).unwrap();
    let pool = pool();
    let paths = raster(&mesh);
    let guides = raster_guides(&paths);
    let options = AdaptiveOptions::default();
    let adaptive = pool.install(|| locator.sample_guides(&guides, &options, &budget));
    let share = budget.share(ToleranceStage::Contact);
    let (count, transitions, unresolved, worst) = pool.install(|| {
        (0..guides.len())
            .into_par_iter()
            .map(|i| {
                let actual = adaptive[i].as_ref().unwrap();
                assert_eq!(actual.intervals.len() + 1, actual.samples.len());
                let len = paths[i].length();
                let n = (len / 0.04).ceil() as usize;
                let mut cursor = 0;
                let mut worst = 0.0_f64;
                let mut transition_probes = 0;
                let limits = [guides[i].t_min, guides[i].t_max];
                for j in 0..=n {
                    let s = len * j as f64 / n as f64;
                    while actual.samples[cursor + 1].s < s && cursor + 1 < actual.intervals.len() {
                        cursor += 1;
                    }
                    let a = &actual.samples[cursor];
                    let b = &actual.samples[cursor + 1];
                    let q = LocateQuery::axial(paths[i].point_at(s), Unit3::Z, limits[0], limits[1]);
                    let dense = locator.locate(&q).unwrap();
                    if matches!(actual.intervals[cursor], AdaptiveInterval::Transition) {
                        assert!(b.s - a.s <= options.minimum_step + 1e-12);
                        let phase = |contact: chipwise_contact::LocateContact| {
                            contact.touched.then_some(contact.role)
                        };
                        let jump = actual.jump_intervals.binary_search(&cursor).is_ok();
                        assert_eq!(jump, phase(a.contact) == phase(b.contact));
                        assert!(
                            [phase(a.contact), phase(b.contact)].contains(&phase(dense)),
                            "row {i} at {s} mm: unbracketed phase in {a:?}, {b:?}",
                        );
                        // Consumers link categorical transition brackets
                        // separately from the continuous tip chords.
                        transition_probes += 1;
                        continue;
                    }
                    let tip_z = a.contact.tip.z
                        + (b.contact.tip.z - a.contact.tip.z) * (s - a.s) / (b.s - a.s);
                    let above = dense.tip.z - tip_z;
                    worst = worst.max(above);
                    assert!(
                        above <= share + 1e-9,
                        "row {i} at {s} mm: dense tip is {above:.6} mm above the adaptive chord ({a:?}, {b:?})",
                    );
                }
                (n + 1, transition_probes, actual.stats.unresolved_intervals, worst)
            })
            .reduce(|| (0, 0, 0, 0.0), |a, b| {
                (a.0 + b.0, a.1 + b.1, a.2 + b.2, a.3.max(b.3))
            })
    });
    println!(
        "{count} dense mold probes | {transitions} inside transition brackets | {unresolved} unresolved intervals | max height above chord {worst:.6} mm",
    );
}

#[test]
#[ignore = "alternating optimized scalar and SIMD contact timings"]
fn mold_contact_backend_timing() {
    use chipwise_contact::{
        ClearanceScene, ContactBackend, ObstacleKind, ToolPose, clearance_batch,
    };
    use chipwise_cutter::{Assembly, AssemblyGeometry};

    let mesh = mold();
    let bvh = Bvh::new(&mesh);
    let cutter = ball();
    let assembly = Assembly::new(
        ball(),
        AssemblyGeometry {
            stickout: 20.0,
            shank_diameter: 6.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let [scalar, simd] = [ContactBackend::Scalar, ContactBackend::Simd];
    let locator = |backend| {
        Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing())
            .unwrap()
            .with_backend(backend)
    };
    let locators = [locator(scalar), locator(simd)];
    let scenes = [scalar, simd].map(|backend| {
        let mut scene = ClearanceScene::with_backend(backend);
        scene
            .add_mesh("mold fixture", ObstacleKind::Fixture, &mesh, 0.02)
            .unwrap();
        scene
    });
    let grid = timing_grid(0.0);
    let direction = Unit3::new(Vec3::new(0.0, 1.0, 1.0)).unwrap();
    let tilted = grid_queries(
        LocateGrid {
            nx: 125,
            ny: 100,
            step: 0.96,
            ..grid
        },
        direction,
    );
    let guides: Vec<_> = (0..4000)
        .map(|i| Point3::new(0.0, (i as f64 * 0.021) - 42.0, 26.25))
        .collect();
    let poses: Vec<_> = (0..768)
        .map(|i| ToolPose {
            tip: Point3::new(
                (i % 32) as f64 * 3.0 - 48.0,
                (i / 32) as f64 * 3.0 - 36.0,
                37.0,
            ),
            axis: if i % 4 == 0 { direction } else { Unit3::Z },
        })
        .collect();
    let pool = pool();
    println!(
        "{} Rayon threads, {} SIMD lanes",
        pool.current_num_threads(),
        simd.lanes()
    );
    fn compare<T: serde::Serialize>(name: &str, mut run: impl FnMut(usize) -> T) {
        let expected = serde_json::to_vec(&run(0)).unwrap();
        assert!(expected == serde_json::to_vec(&run(1)).unwrap(), "{name}");
        let mut durations = [[0.0; 5]; 2];
        for trial in 0..5 {
            for backend in [trial % 2, 1 - trial % 2] {
                let started = Instant::now();
                std::hint::black_box(run(backend));
                durations[backend][trial] = started.elapsed().as_secs_f64() * 1000.0;
            }
        }
        for trials in &mut durations {
            trials.sort_by(f64::total_cmp);
        }
        let [scalar, simd] = durations.map(|trials| trials[2]);
        println!(
            "{name}: scalar {scalar:.3} ms, SIMD {simd:.3} ms, {:.3}x",
            scalar / simd
        );
    }
    pool.install(|| {
        compare("axial grid (200000)", |i| {
            locators[i].locate_grid(&grid).unwrap()
        });
        compare("directional (12500)", |i| locators[i].locate_batch(&tilted));
        compare("push (4000)", |i| {
            locators[i]
                .locate_push_fibres(&guides, Unit3::Z, Unit3::X, [-65.0, 65.0])
                .unwrap()
        });
        compare("clearance (768)", |i| {
            clearance_batch(&scenes[i], &assembly, &poses, 0.025)
        });
    });
}
