mod support;

use chipwise_geom::Point3;
use chipwise_stockview::{AnalyticStock, DexelStock, StockBlank, conformance};
use std::sync::Arc;
use support::*;

fn blank() -> StockBlank {
    StockBlank::Box(bounds(Point3::ZERO, p(24.0, 16.0, 10.0)))
}

#[test]
fn dexel_stock_conforms() {
    let StockBlank::Box(bounds) = blank() else {
        unreachable!()
    };
    for pitch in [0.25, 0.14] {
        let stock = DexelStock::new(blank(), settings(pitch)).unwrap();
        let report = conformance::check(Arc::new(stock), bounds);
        assert_eq!(report.violations, Vec::<String>::new());
        assert_eq!(report.commit_error, None);
        assert!(report.known_clear > 50, "{report:?}");
        assert!(report.resolve_rate() > 0.9, "{report:?}");
    }
}

/// The built-in model as an application keeps it: with fingerprints,
/// extents, a centre of volume and shared allocations, all of them checked.
#[test]
fn dexel_stock_conforms_as_a_snapshot() {
    let StockBlank::Box(bounds) = blank() else {
        unreachable!()
    };
    let stock = Arc::new(DexelStock::new(blank(), settings(0.25)).unwrap());
    assert!(stock.material_fingerprint().len() == 32 && stock.material_extents().is_some());
    let report = conformance::check_snapshot(stock, bounds);
    assert_eq!(report.violations, Vec::<String>::new());
    assert_eq!(report.commit_error, None);
}

#[test]
fn analytic_blank_conforms_and_cannot_be_cut() {
    let StockBlank::Box(bounds) = blank() else {
        unreachable!()
    };
    let stock = AnalyticStock::new(blank(), 0.01).unwrap();
    let report = conformance::check_snapshot(Arc::new(stock), bounds);
    assert_eq!(report.violations, Vec::<String>::new());
    assert!(report.commit_error.is_some());
}
