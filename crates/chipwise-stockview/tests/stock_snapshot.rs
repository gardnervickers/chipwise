//! What the application asks of the stock it keeps for a job, on the dexel
//! model and on the exact blank: identity, size, extents and commits through
//! [StockSnapshot].

mod support;

use std::{collections::BTreeSet, sync::Arc};

use chipwise_geom::{Aabb3, Curve3, Point3, Unit3, Vec3, tolerance::ToleranceBudget};
use chipwise_stockview::{
    AnalyticStock, CommitOptions, DexelStock, StockBlank, StockContact, StockError, StockHandoff,
    StockSnapshot, StockView, ToolTable, Toolpath, lowered,
};
use chipwise_toolpath::{Feed, Move, MoveKind, Span};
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

/// A ramped pocket, its legs at `rate` mm/min, ending with a rapid into
/// the stock: the legs of a prepared audit.
fn ramped_legs(rate: f64) -> Vec<Move> {
    let helix = |from: Point3, to: Point3| Move {
        curve: Curve3::helix(from, to, p(10.0, 10.0, from.z), Unit3::Z, 0, 1e-9).unwrap(),
        kind: MoveKind::Ramp,
        feed: Feed::PerMinute(rate),
        tag: Default::default(),
    };
    let rapid = |from, to| Move {
        feed: Feed::Rapid,
        ..movement(from, to, MoveKind::Rapid, rate)
    };
    let floor = [
        p(12.0, 10.0, 7.0),
        p(14.0, 10.0, 7.0),
        p(14.0, 14.0, 7.0),
        p(6.0, 14.0, 7.0),
        p(6.0, 6.0, 7.0),
        p(14.0, 6.0, 7.0),
    ];
    let mut legs = vec![
        rapid(p(12.0, 10.0, 13.0), p(12.0, 10.0, 10.5)),
        helix(p(12.0, 10.0, 10.5), p(12.0, 10.0, 8.5)),
        helix(p(12.0, 10.0, 8.5), p(12.0, 10.0, 7.0)),
    ];
    legs.extend(
        floor
            .windows(2)
            .map(|pair| movement(pair[0], pair[1], MoveKind::Cut, rate)),
    );
    legs.extend([
        rapid(p(14.0, 6.0, 7.0), p(14.0, 6.0, 13.0)),
        rapid(p(14.0, 6.0, 13.0), p(3.0, 3.0, 13.0)),
        rapid(p(3.0, 3.0, 13.0), p(3.0, 3.0, 8.0)),
        movement(p(3.0, 3.0, 8.0), p(3.0, 17.0, 8.0), MoveKind::Cut, rate),
    ]);
    legs
}

/// An audit commits a path a run of legs at a time, at the path's own
/// feeds. Its last stock, handed on, gives the commit of the whole path at
/// other feeds the snapshot a fresh commit gives: material, ray histories,
/// record, contacts, history and clock. Stock cut by other motion, by
/// another tool or budget, or from another blank of the same size, is swept
/// instead, to the same result. Shown on a box and on a round bar.
#[test]
fn an_audited_stock_is_taken_only_for_the_path_it_cut() {
    let size = bounds(Point3::ZERO, p(20.0, 20.0, 10.0));
    let bar = StockBlank::Cylinder {
        start: p(10.0, 10.0, 0.0),
        end: p(10.0, 10.0, 10.0),
        radius: 10.0,
    };
    let tools = table(&[("flat", flat(3.0, 8.0))]);
    let options = CommitOptions::default();
    let whole = |legs: Vec<Move>| {
        path(
            "pocket",
            "flat",
            vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: legs,
            }],
        )
    };
    // `legs` committed to `base` in runs of the given lengths.
    let audit = |base: &DexelStock,
                 legs: &[Move],
                 runs: &[usize],
                 tools: &ToolTable,
                 options: CommitOptions| {
        let mut stock: Arc<dyn StockView> = Arc::new(base.clone());
        let mut rest = legs;
        for &run in runs {
            let (head, tail) = rest.split_at(run);
            stock = stock
                .commit_prepared(&whole(head.to_vec()), tools, options)
                .unwrap();
            rest = tail;
        }
        stock.handoff().unwrap()
    };
    let points: Vec<Point3> = (0..=20)
        .flat_map(|i| {
            (0..=10).map(move |k| p(3.0 + 0.6 * f64::from(i), 3.0, 6.5 + 0.2 * f64::from(k)))
        })
        .chain((0..=20).map(|i| p(10.0 + 0.2 * f64::from(i), 10.0, 8.0)))
        .collect();
    for blank in [StockBlank::Box(size), bar] {
        let base = DexelStock::new(blank, settings(0.25)).unwrap();
        let committed = whole(ramped_legs(1000.0));
        let (fresh, contacts) = base
            .commit_with_contacts(&committed, &tools, options)
            .unwrap();
        assert!(!contacts.is_empty(), "{blank:?}");
        let same = |(taken, taken_contacts): &(DexelStock, Vec<StockContact>), label: &str| {
            let label = format!("{blank:?} {label}");
            assert_eq!(
                format!("{taken_contacts:?}"),
                format!("{contacts:?}"),
                "{label}"
            );
            assert_eq!(
                format!("{:?}", taken.history()),
                format!("{:?}", fresh.history()),
                "{label}"
            );
            assert_eq!(
                taken.time_s().to_bits(),
                fresh.time_s().to_bits(),
                "{label}"
            );
            assert_eq!(
                taken.remaining_mm3().to_bits(),
                fresh.remaining_mm3().to_bits(),
                "{label}"
            );
            assert_eq!(
                taken.material_fingerprint(),
                fresh.material_fingerprint(),
                "{label}"
            );
            assert_eq!(
                taken.cutting_fingerprint(),
                fresh.cutting_fingerprint(),
                "{label}"
            );
            let [start, end] = fresh.last_commit().unwrap().time_s;
            for step in 0..=16 {
                let time = start + (end - start) * f64::from(step) / 16.0;
                assert_eq!(
                    format!("{:?}", taken.occupied_at_batch(&points, time)),
                    format!("{:?}", fresh.occupied_at_batch(&points, time)),
                    "{label} at {time}"
                );
            }
        };
        let commit = |handoff: StockHandoff| {
            let (next, contacts, taken) = base
                .commit_with_contacts_from(&committed, &tools, options, None, &handoff)
                .unwrap();
            (taken, (next, contacts))
        };

        let legs = ramped_legs(600.0);
        let (all, result) = commit(audit(&base, &legs, &[12], &tools, options));
        same(&result, "whole");
        for runs in [&[1; 12][..], &[3, 5, 1, 3], &[1, 2, 9]] {
            let (taken, result) = commit(audit(&base, &legs, runs, &tools, options));
            assert_eq!(taken, all, "{blank:?} runs {runs:?}");
            same(&result, &format!("runs {runs:?}"));
        }
        // An audit of the first legs leaves the rest to sweep. The first
        // leg alone is a rapid in the air above the stock: no sweep of it
        // is taken, and the commit sweeps every leg.
        let (taken, result) = commit(audit(&base, &legs, &[1], &tools, options));
        assert_eq!(taken, 0, "{blank:?} air");
        same(&result, "air");
        for first in [2, 3, 11] {
            let (taken, result) = commit(audit(&base, &legs, &[first], &tools, options));
            assert!(taken > 0 && taken < all, "{blank:?} {first} legs");
            same(&result, &format!("{first} legs"));
        }

        let mut moved = legs.clone();
        moved[4] = movement(
            p(14.0, 10.0, 7.0),
            p(14.0, 14.01, 7.0),
            MoveKind::Cut,
            600.0,
        );
        moved[5] = movement(p(14.0, 14.01, 7.0), p(6.0, 14.0, 7.0), MoveKind::Cut, 600.0);
        let mut gap = legs.clone();
        gap.remove(8);
        let mut longer = legs.clone();
        longer.push(movement(
            p(3.0, 17.0, 8.0),
            p(17.0, 17.0, 8.0),
            MoveKind::Cut,
            600.0,
        ));
        let other = DexelStock::new(blank, settings(0.25)).unwrap();
        let shape = DexelStock::new(
            if matches!(blank, StockBlank::Box(_)) {
                bar
            } else {
                StockBlank::Box(size)
            },
            settings(0.25),
        )
        .unwrap();
        let sibling = base
            .commit(&whole(legs[11..].to_vec()), &tools, options)
            .unwrap();
        let finer = CommitOptions {
            budget: ToleranceBudget::roughing()
                .scaled_to(ToleranceBudget::roughing().total() / 4.0)
                .unwrap(),
            ..options
        };
        let wider = table(&[("flat", flat(3.1, 8.0))]);
        let refused = [
            ("moved", audit(&base, &moved, &[12], &tools, options)),
            ("gap", audit(&base, &gap, &[8, 3], &tools, options)),
            ("blank", audit(&other, &legs, &[12], &tools, options)),
            ("shape", audit(&shape, &legs, &[12], &tools, options)),
            ("sibling", audit(&sibling, &legs, &[12], &tools, options)),
            ("budget", audit(&base, &legs, &[12], &tools, finer)),
            ("tool", audit(&base, &legs, &[12], &wider, options)),
            ("extra", audit(&base, &longer, &[13], &tools, options)),
        ];
        for (label, handoff) in refused {
            let (taken, result) = commit(handoff);
            assert_eq!(taken, 0, "{blank:?} {label}");
            same(&result, label);
        }
    }
}
