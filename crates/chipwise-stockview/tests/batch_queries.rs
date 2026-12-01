mod support;

use chipwise_contact::DistanceSource;
use chipwise_geom::{Point3, Unit3};
use chipwise_stockview::{CommitOptions, DexelStock, StockBlank, StockView};
use support::*;

#[test]
fn occupancy_and_boundary_batches_preserve_order_and_bits() {
    let min = p(-4.0, -3.0, -2.0);
    let max = p(4.0, 3.0, 2.0);
    let stock = DexelStock::new(StockBlank::Box(bounds(min, max)), settings(0.5)).unwrap();
    let history = path(
        "stock batch timing boundaries",
        "t",
        vec![lines(Unit3::Z, &[p(-3.0, 0.0, 0.0), p(3.0, -0.0, 0.0)])],
    );
    let stock = stock
        .commit(
            &history,
            &table(&[("t", flat(1.0, 4.0))]),
            CommitOptions::default(),
        )
        .unwrap();
    let view: &dyn StockView = &stock;
    let source = view.distance_source().unwrap();
    let mut points = vec![
        min,
        max,
        p(max.x.next_down(), 0.0, 0.0),
        p(max.x.next_up(), -0.0, 0.0),
        p(-3.0, -0.0, 0.0),
        p(3.0, 0.0, 0.0),
        p(-3.0, 1.0, 0.0),
        p(-3.0, 1.0_f64.next_down(), 0.0),
        p(-3.0, 1.0_f64.next_up(), 0.0),
        p(0.0, 0.0, 0.0_f64.next_down()),
        p(f64::NAN, 0.0, 0.0),
        p(0.0, f64::INFINITY, 0.0),
    ];
    let mut seed = 0x4784_8708_772f_e4cb_u64;
    let mut coord = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 56) as f64 * 0.04 - 5.0
    };
    points.extend((points.len()..1000).map(|_| Point3::new(coord(), coord(), coord())));
    for threads in [1, 2, 8] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| {
            for size in [0, 1, 3, 4, 5, 63, 64, 65, 1000] {
                let points = &points[..size];
                let scalar: Vec<_> = points.iter().map(|&point| view.occupied(point)).collect();
                let batched = view.occupied_batch(points);
                assert_eq!(scalar, batched);
                for (scalar, batched) in scalar.into_iter().zip(batched) {
                    if let (Ok(scalar), Ok(batched)) = (scalar, batched) {
                        assert_eq!(
                            scalar.distance_lower_bound_mm.map(f64::to_bits),
                            batched.distance_lower_bound_mm.map(f64::to_bits),
                        );
                    }
                }
                assert_eq!(
                    source.contains_batch(points),
                    points
                        .iter()
                        .map(|&point| source.contains(point))
                        .collect::<Vec<_>>(),
                );
                let boundary_bits = |hit: chipwise_contact::BoundaryPoint| {
                    (hit.point.to_array().map(f64::to_bits), hit.face_id)
                };
                let scalar: Vec<_> = points
                    .iter()
                    .map(|&point| source.nearest_boundary(point).map(boundary_bits))
                    .collect();
                let batched: Vec<_> = source
                    .nearest_boundary_batch(points)
                    .into_iter()
                    .map(|hit| hit.map(boundary_bits))
                    .collect();
                assert_eq!(scalar, batched);
                let end = stock.time_s();
                for time in [
                    -0.0,
                    end * 0.5,
                    end.next_down(),
                    end,
                    end.next_up(),
                    f64::NAN,
                    -1.0,
                ] {
                    assert_eq!(
                        stock.occupied_at_batch(points, time),
                        points
                            .iter()
                            .map(|&point| stock.occupied_at(point, time))
                            .collect::<Vec<_>>(),
                    );
                }
            }
        });
    }
}
