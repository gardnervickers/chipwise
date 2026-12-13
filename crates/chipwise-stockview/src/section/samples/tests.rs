use super::*;
use crate::{CommitOptions, DexelStock, StockBlank, StockView, fixtures::*};
use chipwise_geom::{Unit3, Vec3};

fn blank() -> DexelStock {
    DexelStock::new(
        StockBlank::Box(bounds(p(0., 0., 0.), p(20., 20., 10.))),
        settings(0.25),
    )
    .unwrap()
}

fn slot(stock: &DexelStock, y: f64, z: f64) -> DexelStock {
    let op = path(
        "slot",
        "flat",
        vec![lines(Unit3::Z, &[p(4., y, z), p(16., y, z)])],
    );
    stock
        .commit(
            &op,
            &table(&[("flat", flat(2., 8.))]),
            CommitOptions::default(),
        )
        .unwrap()
}

#[test]
fn incompatible_histories_share_dense_candidates_and_keep_distinct_answers() {
    let first = slot(&blank(), 4., 8.);
    let skim = slot(&first, 10., 10.);
    assert_eq!(first.material_fingerprint(), skim.material_fingerprint());
    assert_ne!(first.cutting_fingerprint(), skim.cutting_fingerprint());
    let store = SectionStore::new(128 * 1024).unwrap();
    let read = |stock: &DexelStock| {
        stock
            .clone()
            .with_section_store(&store)
            .section_near(&xy(10.), None, 0.1, 0.5)
            .unwrap()
    };
    let fresh = |stock: &DexelStock| stock.section_near(&xy(10.), None, 0.1, 0.5).unwrap();
    let a = fresh(&first);
    let b = fresh(&skim);
    assert_ne!(a, b);
    assert_eq!(read(&first), a);
    std::thread::scope(|s| {
        s.spawn(|| assert_eq!(read(&first), a));
        s.spawn(|| assert_eq!(read(&skim), b));
    });
    assert_eq!(store.stats().hits, 2);
    assert_eq!(store.stats().entries, 1);
}

#[test]
fn material_and_sample_coordinates_decide_above_hits() {
    let one = slot(&blank(), 4., 8.);
    let two = slot(&one, 12., 6.);
    let other = slot(&slot(&blank(), 12., 6.), 4., 8.);
    assert_eq!(two.material_fingerprint(), other.material_fingerprint());
    let store = SectionStore::new(128 * 1024).unwrap();
    let read = |stock: &DexelStock, frame: PlaneFrame, clip, pitch| {
        let reference = stock
            .fresh_query_view()
            .section_above(&frame, clip, pitch)
            .unwrap();
        let actual = stock
            .clone()
            .with_section_store(&store)
            .section_above(&frame, clip, pitch)
            .unwrap();
        assert_eq!(reference, actual);
        actual
    };
    assert_ne!(
        read(&one, xy(9.), None, 0.25),
        read(&two, xy(9.), None, 0.25)
    );
    read(&other, xy(9.), None, 0.25);
    read(&two, xy(9.), Some(rect(q(1., 1.), q(15., 15.))), 0.25);
    read(&two, xy(9.), None, 0.2);
    let tilted = plane(p(0., 0., 9.), Unit3::X, axis(Vec3::new(0., 1., 0.1)));
    read(&two, tilted, None, 0.25);
    assert_eq!(store.stats().hits, 1);
    read(&other, tilted, None, 0.25);
    assert_eq!(store.stats().hits, 2);
}

#[test]
fn packing_and_eviction_respect_the_entire_budget() {
    assert!(SectionStore::new(0).is_none());
    let budget = 16384;
    let store = SectionStore::new(budget).unwrap();
    let key = |id: u8| Key {
        material: [id; 32],
        frame: xy(0.),
        grid: Grid2::new(rect(q(0., 0.), q(10., 10.)), [163, 249]).unwrap(),
        band: Some(0.5),
    };
    let original: Vec<_> = (0..key(0).len()).map(|i| i % 3 == 2).collect();
    let base = store.stats().bytes;
    store.insert(key(0), &original);
    assert_eq!(
        store.stats().bytes,
        base + PAYLOAD_BYTES + original.len().div_ceil(64) * 8
    );
    assert_eq!(store.get(&key(0)).unwrap(), original);
    let mut other = key(0);
    other.band = Some(0.1);
    assert!(store.get(&other).is_none());
    for id in 1..10 {
        store.insert(key(id), &original);
        assert!(store.stats().bytes <= budget);
    }
    assert!(store.stats().evictions > 0);
    assert!(store.get(&key(0)).is_none());
    assert_eq!(store.get(&key(9)).unwrap(), original);
    assert!(!store.fits(budget * 8));
}

#[test]
fn loop_storage_charges_every_point_and_does_not_cross_owners() {
    let budget = 16384;
    let a = SectionStore::new(budget).unwrap();
    let b = SectionStore::new(budget).unwrap();
    let key = Key {
        material: [1; 32],
        frame: xy(0.),
        grid: Grid2::new(rect(q(0., 0.), q(10., 10.)), [163, 249]).unwrap(),
        band: None,
    };
    let base = a.stats().bytes;
    a.insert_above(key, &[vec![q(1., 1.); budget / size_of::<Point2>()]]);
    assert_eq!(a.stats().bytes, base);
    assert_eq!(a.stats().entries, 0);
    let loops = vec![vec![q(1., 1.); 510], vec![q(3., 4.); 14]];
    a.insert_above(key, &loops);
    assert_eq!(
        a.stats().bytes,
        base + PAYLOAD_BYTES + 524 * size_of::<Point2>() + 2 * size_of::<Box<[Point2]>>()
    );
    assert_eq!(a.above(&key).unwrap(), loops);
    assert!(b.above(&key).is_none());
    assert_eq!(b.stats().bytes, base);
}

/// Separate the cost of centre samples from the work still done for each
/// candidate. Fix the dexel stock, drop all ordinary view caches between
/// reads and alternate which implementation goes first.
#[test]
#[ignore = "section timing experiment"]
fn sample_cost() {
    use std::time::Instant;
    let first = slot(&blank(), 4., 8.);
    let second = slot(&first, 10., 10.);
    let stock = slot(&second, 15., 6.);
    let pitch = 0.05;
    let band = stock.sampling_error();
    for (kind, z) in [
        ("empty band", 3.),
        ("cut floor", 8.),
        ("dense band", 10.),
        ("above", 9.),
    ] {
        let store = SectionStore::new(1024 * 1024).unwrap();
        let timed = |reuse: bool| {
            let view = stock.fresh_query_view();
            let t = Instant::now();
            let view = if reuse {
                view.with_section_store(&store)
            } else {
                view
            };
            let section = if kind == "above" {
                view.section_above(&xy(z), None, pitch)
            } else {
                view.section_near(&xy(z), None, pitch, band)
            }
            .unwrap();
            (section, t.elapsed().as_secs_f64() * 1000.)
        };
        let (oracle, _) = timed(false);
        let (first, miss) = timed(true);
        assert_eq!(first, oracle);
        let mut times = [Vec::new(), Vec::new()];
        for i in 0..9 {
            for mode in [i % 2, 1 - i % 2] {
                let (section, ms) = timed(mode == 1);
                assert_eq!(section, oracle);
                times[mode].push(ms);
            }
        }
        for t in &mut times {
            t.sort_by(f64::total_cmp);
        }
        let stats = store.stats();
        assert_eq!(stats.hits, 9);
        eprintln!(
            "{kind} fresh {:.3} ms, miss {miss:.3} ms, hit {:.3} ms, {stats:?}",
            times[0][4], times[1][4]
        );
    }
}

#[test]
fn successors_rebind_the_material_key_and_outlive_the_store() {
    let store = SectionStore::new(128 * 1024).unwrap();
    let weak = Arc::downgrade(&store);
    let view = blank().with_section_store(&store);
    let first = slot(&view, 4., 8.);
    let next = slot(&first, 12., 6.);
    let read = |stock: &DexelStock| stock.section_above(&xy(9.), None, 0.25).unwrap();
    let original = read(&first);
    let changed = read(&next);
    assert_ne!(original, changed);
    let oracle = slot(&slot(&blank(), 4., 8.), 12., 6.);
    assert_eq!(changed, read(&oracle));
    assert_eq!(changed, read(&next.fresh_query_view()));
    assert_eq!(
        changed,
        read(&next.with_clearance_cache_from(&next).unwrap())
    );
    assert_eq!(store.stats().entries, 2);
    assert_eq!(store.stats().hits, 2);
    drop(store);
    assert!(weak.upgrade().is_none());
    assert_eq!(changed, read(&next.fresh_query_view()));
}

#[test]
fn concurrent_misses_publish_one_charge() {
    let store = SectionStore::new(65536).unwrap();
    let initial = store.stats().bytes;
    let key = Key {
        material: [2; 32],
        frame: xy(10.),
        grid: Grid2::new(rect(q(0., 0.), q(20., 20.)), [200, 200]).unwrap(),
        band: Some(0.5),
    };
    let values = vec![true; key.len()];
    let ready = std::sync::Barrier::new(2);
    let read = || {
        assert!(store.get(&key).is_none());
        ready.wait();
        store.insert(key, &values);
        assert_eq!(store.get(&key).unwrap(), values);
    };
    std::thread::scope(|scope| {
        scope.spawn(read);
        scope.spawn(read);
    });
    assert_eq!(store.stats().entries, 1);
    assert_eq!(
        store.stats().bytes,
        initial + PAYLOAD_BYTES + key.len().div_ceil(64) * 8
    );
}

#[test]
fn one_lattice_can_serve_two_requested_pitches() {
    let reference = slot(&blank(), 4., 8.);
    let store = SectionStore::new(65536).unwrap();
    let view = reference.clone().with_section_store(&store);
    let clip = Some(rect(q(1., 1.), q(11., 11.)));
    for pitch in [0.25, 0.251] {
        let frame = xy(10.);
        assert_eq!(
            view.section_near(&frame, clip, pitch, 0.5).unwrap(),
            reference.section_near(&frame, clip, pitch, 0.5).unwrap()
        );
        let frame = xy(9.);
        assert_eq!(
            view.section_above(&frame, clip, pitch).unwrap(),
            reference.section_above(&frame, clip, pitch).unwrap()
        );
    }
    assert_eq!(store.stats().hits, 2);
}
