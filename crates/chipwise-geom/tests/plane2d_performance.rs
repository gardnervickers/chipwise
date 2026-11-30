use chipwise_geom::Point2;
use chipwise_geom::plane2d::{BooleanOp, OffsetOptions, Region2};
use std::time::{Duration, Instant};

fn perforated_plate() -> Region2 {
    let plate = Region2::rectangle(Point2::ZERO, Point2::new(200.0, 100.0)).unwrap();
    let mut rings = vec![plate.components()[0].outer.clone()];
    for i in 0..8 {
        for j in 0..4 {
            let center = Point2::new(12.0 + 25.0 * f64::from(i), 12.0 + 25.0 * f64::from(j));
            rings.push(
                Region2::circle(center, 6.0).unwrap().components()[0]
                    .outer
                    .clone(),
            );
        }
    }
    Region2::from_contours(rings, 1e-5).unwrap()
}

#[test]
#[ignore = "release performance regression"]
fn perforated_plate_chord_fallback_offset() {
    let plate = perforated_plate();
    let crop = Region2::circle(Point2::new(52.0, 20.0), 40.0).unwrap();
    let options = OffsetOptions::default();
    let start = Instant::now();
    let intersection = plate
        .boolean(&crop, BooleanOp::Intersection, options)
        .unwrap();
    let segments = intersection
        .region
        .components()
        .iter()
        .flat_map(|c| std::iter::once(&c.outer).chain(&c.holes))
        .map(|ring| ring.segments().len())
        .sum::<usize>();
    eprintln!("intersection: {segments} segments in {:?}", start.elapsed());
    assert!(segments > 25_000);
    let start = Instant::now();
    let offset = intersection.region.offset(-1.0, options).unwrap();
    let elapsed = start.elapsed();
    eprintln!(
        "erosion: {:?}, area {:.12}, {:?}",
        elapsed,
        offset.region.area(),
        offset.approximation
    );
    assert!(offset.region.area() < intersection.region.area());
    assert!(
        elapsed < Duration::from_secs(3),
        "plate erosion took {elapsed:?}"
    );
}

fn small_region(center: Point2, size: f64, hole: Point2, radius: f64, round: bool) -> Region2 {
    let outer = if round {
        Region2::circle(center, size).unwrap()
    } else {
        let extent = Point2::new(size, 0.8 * size);
        Region2::rectangle(center - extent, center + extent).unwrap()
    };
    let inner = Region2::circle(center + hole, radius).unwrap();
    Region2::from_contours(
        vec![
            outer.components()[0].outer.clone(),
            inner.components()[0].outer.clone(),
        ],
        1e-5,
    )
    .unwrap()
}

#[test]
#[ignore = "release performance regression"]
fn small_mixed_booleans_with_holes() {
    let mut random = 0xdb35_7210_u64;
    let mut scalar = || {
        random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
        f64::from((random >> 32) as u32) / f64::from(u32::MAX)
    };
    let mut worst = Duration::ZERO;
    for i in 0..32 {
        let hole_a = Point2::new(scalar() - 0.5, scalar() - 0.5);
        let hole_b = Point2::new(scalar() - 0.5, scalar() - 0.5);
        let a = small_region(Point2::ZERO, 4.0, hole_a, 1.0 + scalar(), i % 2 == 0);
        let b = small_region(
            Point2::new(2.0 * scalar() + 0.25, 2.0 * scalar() + 0.25),
            3.0 + 2.0 * scalar(),
            hole_b,
            1.0 + scalar(),
            i % 3 == 0,
        );
        for operation in [
            BooleanOp::Union,
            BooleanOp::Intersection,
            BooleanOp::Difference,
            BooleanOp::Xor,
        ] {
            let start = Instant::now();
            let output = a.boolean(&b, operation, OffsetOptions::default()).unwrap();
            let elapsed = start.elapsed();
            if elapsed > worst {
                worst = elapsed;
                eprintln!("small Boolean {i} {operation:?}: {elapsed:?}");
            }
            assert!(output.region.area().is_finite());
        }
    }
    assert!(
        worst < Duration::from_millis(200),
        "slowest small Boolean took {worst:?}"
    );
}
