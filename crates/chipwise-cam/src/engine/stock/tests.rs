use super::*;

/// The built-in model behind a snapshot, for tests that read what only it
/// keeps.
pub(crate) fn dexel(stock: &Arc<dyn StockSnapshot>) -> &DexelStock {
    DexelStock::behind(stock.as_ref()).expect("the built-in stock model")
}

#[test]
fn lazy_boundary_buffers_yield_without_changing_active_queries() {
    use chipwise_contact::DistanceSource;
    let bounds = Bounds {
        min: [0.; 3],
        max: [4.; 3],
    };
    let blank = StockBlank::Box(Aabb3 {
        min: Point3::ZERO,
        max: Point3::splat(4.),
    });
    let native = DexelStock::new(
        blank,
        DexelSettings {
            spacing: Some(0.5),
            finish_tolerance: 0.01,
        },
    )
    .unwrap();
    let mut stock = JobStock::with_test_stock(bounds, 0.01, native);
    let live = stock.query_view().unwrap();
    let weak = Arc::downgrade(stock.committed.as_ref().unwrap().view.get().unwrap());
    let point = Point3::new(1., 2., 0.);
    let committed = stock.committed.as_mut().unwrap();
    committed.trim_view(&mut 0);
    assert!(weak.upgrade().is_some());
    let hit = live
        .distance_source()
        .unwrap()
        .nearest_boundary(point)
        .unwrap()
        .point;
    let bytes = dexel(&live).boundary_buffer_bytes();
    assert!(bytes > 0);
    let mut spare = bytes;
    committed.trim_view(&mut spare);
    assert_eq!(spare, 0);
    assert!(weak.upgrade().is_some());
    committed.trim_view(&mut (bytes - 1));
    assert!(weak.upgrade().is_none());
    let retry = stock.query_view().unwrap();
    assert_eq!(dexel(&retry).boundary_buffer_bytes(), 0);
    assert_eq!(
        live.distance_source()
            .unwrap()
            .nearest_boundary(point)
            .unwrap()
            .point,
        hit
    );
    assert_eq!(
        retry
            .distance_source()
            .unwrap()
            .nearest_boundary(point)
            .unwrap()
            .point,
        hit
    );
}
