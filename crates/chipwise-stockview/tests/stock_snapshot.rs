//! What the application asks of the stock it keeps for a job, on the dexel
//! model and on the exact blank: identity, size, extents and commits through
//! [StockSnapshot].

mod support;

use std::{collections::BTreeSet, sync::Arc};

use chipwise_geom::{Aabb3, Point3, Unit3, Vec3};
use chipwise_stockview::{
    AnalyticStock, CommitOptions, DexelStock, StockBlank, StockError, StockSnapshot, StockView,
    ToolTable, Toolpath, lowered,
};
use chipwise_toolpath::{MoveKind, Span};
use support::*;

const PITCH: f64 = 0.14;

fn blank() -> Arc<dyn StockSnapshot> {
    Arc::new(
        DexelStock::new(
            StockBlank::Box(bounds(Point3::ZERO, p(20.0, 20.0, 10.0))),
            settings(PITCH),
        )
        .unwrap(),
    )
}

/// A 12 mm square pocket, 3 mm deep, in the middle of the top.
fn pocket() -> (Toolpath, ToolTable) {
    let rows = raster(
        p(7.0, 7.0, 7.0),
        Vec3::new(6.0, 0.0, 0.0),
        Vec3::new(0.0, 6.0, 0.0),
        7,
    );
    (
        path("pocket", "flat", vec![lines(Unit3::Z, &rows)]),
        table(&[("flat", flat(3.0, 8.0))]),
    )
}

fn cut(stock: &dyn StockSnapshot) -> Arc<dyn StockSnapshot> {
    let (path, tools) = pocket();
    let (next, contacts) = stock
        .commit_with_contacts(&path, &tools, CommitOptions::default())
        .unwrap();
    assert!(contacts.is_empty(), "{contacts:?}");
    next
}

#[test]
fn a_fingerprint_names_the_material_and_nothing_else() {
    let (first, second) = (blank(), blank());
    assert!(first.material_fingerprint().is_some());
    assert_eq!(first.material_fingerprint(), second.material_fingerprint());
    // The same cut on the same blank is the same material.
    let (cut_first, cut_second) = (cut(first.as_ref()), cut(second.as_ref()));
    assert_eq!(
        cut_first.material_fingerprint(),
        cut_second.material_fingerprint()
    );
    assert_ne!(
        first.material_fingerprint(),
        cut_first.material_fingerprint()
    );
    // A view with fresh caches is the same material.
    assert_eq!(
        cut_first.fresh_view().material_fingerprint(),
        cut_first.material_fingerprint()
    );
    // Cutting leaves a history the blank does not have.
    assert_ne!(first.cutting_fingerprint(), cut_first.cutting_fingerprint());
}

#[test]
fn extents_follow_the_material_and_a_clip() {
    let stock = cut(blank().as_ref());
    let whole = bounds(Point3::ZERO, p(20.0, 20.0, 10.0));
    assert_eq!(stock.extents(None), Some(whole));
    // Under the pocket's floor the block is whole.
    let under = bounds(p(7.0, 7.0, 0.0), p(13.0, 13.0, 6.0));
    assert_eq!(stock.extents(Some(under)), Some(under));
    // Inside the pocket there is nothing.
    let inside = bounds(p(7.0, 7.0, 8.0), p(13.0, 13.0, 10.0));
    assert_eq!(stock.extents(Some(inside)), None);
    // No material lies outside the extents by more than the sampling error.
    let Aabb3 { min, max } = stock.extents(None).unwrap();
    let error = stock.sampling_error();
    for corner in [
        p(-0.5, -0.5, -0.5),
        p(20.5, 20.5, 10.5),
        p(10.0, 10.0, 10.5),
    ] {
        assert!(!stock.occupied(corner).unwrap().inside);
        assert!((0..3).any(
            |axis| corner.to_array()[axis] < min.to_array()[axis] - error
                || corner.to_array()[axis] > max.to_array()[axis] + error
        ));
    }
    // The pocket takes material from above the centre: the centre of
    // volume moves down from Z5.
    let centre = stock.center_of_volume().unwrap();
    assert!(centre.z < 5.0 && centre.z > 4.0, "{centre:?}");
    assert!((centre.x - 10.0).abs() < 0.05 && (centre.y - 10.0).abs() < 0.05);
}

#[test]
fn views_of_one_snapshot_share_their_allocations_and_caches() {
    let stock = cut(blank().as_ref());
    assert!(stock.estimated_bytes() > 0);
    let addresses = |stock: &dyn StockSnapshot| {
        let mut seen = BTreeSet::new();
        stock.visit_allocations(&mut |address, bytes| {
            assert!(bytes > 0);
            seen.insert(address)
        });
        seen
    };
    let own = addresses(stock.as_ref());
    assert!(!own.is_empty());
    // A fresh view owns nothing the snapshot does not already own.
    let view = stock.fresh_view();
    assert_eq!(addresses(view.as_ref()), own);
    assert!(view.with_caches_from(stock.as_ref()).is_some());
    // Another snapshot's caches do not apply.
    assert!(view.with_caches_from(blank().as_ref()).is_none());
}

#[test]
fn a_snapshot_is_a_stock_view_for_whoever_plans_on_it() {
    let stock = cut(blank().as_ref());
    let view: Arc<dyn StockView> = stock.clone();
    assert!(!view.occupied(p(10.0, 10.0, 9.0)).unwrap().inside);
    assert!(view.occupied(p(10.0, 10.0, 5.0)).unwrap().inside);
    assert!(DexelStock::behind(stock.as_ref()).is_some());
}

/// An outside model lowers a toolpath with [lowered] and places its own
/// collisions with [chipwise_stockview::Lowered::contacts]. The built-in
/// model's collisions, placed that way, are the contacts it reports itself.
#[test]
fn contacts_placed_on_a_lowered_path_are_the_built_in_models_own() {
    let stock = blank();
    let tools = table(&[("flat", flat(3.0, 8.0))]);
    // A slot cut into the block from outside, then a rapid on through it.
    let crash = path(
        "crash",
        "flat",
        vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves: vec![
                movement(p(-5.0, 10.0, 8.0), p(5.0, 10.0, 8.0), MoveKind::Cut, 600.0),
                movement(
                    p(5.0, 10.0, 8.0),
                    p(15.0, 10.0, 8.0),
                    MoveKind::Rapid,
                    5000.0,
                ),
            ],
        }],
    );
    let (next, contacts) = stock
        .commit_with_contacts(&crash, &tools, CommitOptions::default())
        .unwrap();
    assert_eq!(contacts.len(), 1, "{contacts:?}");
    assert_eq!((contacts[0].span, contacts[0].item), (0, 1));
    assert_eq!(contacts[0].kind, MoveKind::Rapid);

    let record = next.last_commit().unwrap();
    let reach = tools.get(&id("flat")).unwrap().reach();
    let lowered = lowered(&crash, CommitOptions::default(), 0.0, None, reach).unwrap();
    let placed = lowered.contacts(&record.collisions);
    assert_eq!(format!("{placed:?}"), format!("{contacts:?}"));
}

#[test]
fn the_exact_blank_measures_itself_and_cannot_be_cut() {
    let block = bounds(Point3::ZERO, p(20.0, 20.0, 10.0));
    let stock: Arc<dyn StockSnapshot> =
        Arc::new(AnalyticStock::new(StockBlank::Box(block), 0.01).unwrap());
    // No promise of identity, so no cache reuses it.
    assert_eq!(stock.material_fingerprint(), None);
    assert_eq!(stock.cutting_fingerprint(), None);
    // It shares nothing: a cache charges its size.
    assert!(stock.estimated_bytes() > 0);
    stock.visit_allocations(&mut |_, _| panic!("the exact blank owns no shared allocation"));

    assert_eq!(stock.extents(None), Some(block));
    let upper = stock
        .extents(Some(bounds(p(-5.0, 5.0, 6.0), p(50.0, 50.0, 50.0))))
        .unwrap();
    assert_eq!(
        (upper.min, upper.max),
        (p(0.0, 5.0, 6.0), p(20.0, 20.0, 10.0))
    );
    let beside = bounds(p(30.0, 0.0, 0.0), p(40.0, 20.0, 10.0));
    assert_eq!(stock.extents(Some(beside)), None);
    assert_eq!(stock.center_of_volume(), Some(p(10.0, 10.0, 5.0)));

    let bar = StockBlank::Cylinder {
        start: Point3::ZERO,
        end: p(40.0, 0.0, 0.0),
        radius: 5.0,
    };
    let bar = AnalyticStock::new(bar, 0.01).unwrap();
    assert_eq!(
        bar.extents(None),
        Some(bounds(p(0.0, -5.0, -5.0), p(40.0, 5.0, 5.0)))
    );
    // The box of a clipped cylinder is not the clip of its box.
    assert_eq!(bar.extents(Some(block)), None);
    assert_eq!(bar.center_of_volume(), Some(p(20.0, 0.0, 0.0)));

    let (path, tools) = pocket();
    assert!(matches!(
        stock.commit_with_contacts(&path, &tools, CommitOptions::default()),
        Err(StockError::AnalyticCommit)
    ));
    assert!(DexelStock::behind(stock.as_ref()).is_none());
    assert!(DexelStock::behind(stock.fresh_view().as_ref()).is_none());
}
