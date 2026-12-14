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
fn clipped_oblique_slice_requires_the_same_frame() {
    let store = SectionStore::new(128 * 1024).unwrap();
    let stock = slot(&blank(), 4., 8.);
    let clip = Some(rect(q(2., -2.), q(18., 6.)));
    // Only the rising chart leaves the top of the box inside this clip.
    let tilted = |dz| plane(p(0., 4., 9.), Unit3::X, axis(Vec3::new(0., 1., dz)));
    let rising = tilted(0.35);
    let falling = tilted(-0.35);
    let a = stock.section(&rising, clip, 0.25).unwrap();
    let b = stock.section(&falling, clip, 0.25).unwrap();
    assert_ne!(a, b);
    let read = |frame: &PlaneFrame| {
        stock
            .clone()
            .with_section_store(&store)
            .section(frame, clip, 0.25)
            .unwrap()
    };
    assert_eq!(read(&rising), a);
    assert_eq!(read(&rising), a);
    assert_eq!(store.stats().hits, 1);
    assert_eq!(read(&falling), b);
    assert_eq!(store.stats().hits, 1);
    assert_eq!(read(&falling), b);
    assert_eq!(store.stats().hits, 2);
}

#[test]
fn plane_slice_is_distinct_from_projection_and_follows_trial_material() {
    // Looking along -Y through a slot, the slice has a notch. Stock
    // behind it fills the same columns in the above-plane projection.
    let frame = plane(p(0., 4., 0.), Unit3::X, Unit3::Z);
    let cut = slot(&blank(), 4., 8.);
    let slice = cut.section(&frame, None, 0.25).unwrap();
    let projection = cut.section_above(&frame, None, 0.25).unwrap();
    assert_ne!(slice, projection);
    for slice_first in [false, true] {
        let store = SectionStore::new(128 * 1024).unwrap();
        let stock = slot(&blank().with_section_store(&store), 4., 8.);
        let read = |above: bool| {
            if above {
                assert_eq!(stock.section_above(&frame, None, 0.25).unwrap(), projection);
            } else {
                assert_eq!(stock.section(&frame, None, 0.25).unwrap(), slice);
            }
        };
        read(!slice_first);
        read(slice_first);
        assert_eq!(store.stats().hits, 0);
        assert_eq!(store.stats().entries, 2);
        // A skim adds history but leaves the slice unchanged.
        let skim = slot(&stock, 10., 10.);
        assert_ne!(skim.cutting_fingerprint(), stock.cutting_fingerprint());
        assert_eq!(skim.section(&frame, None, 0.25).unwrap(), slice);
        assert_eq!(store.stats().hits, 1);
        let deeper = slot(&stock, 4., 6.);
        let fresh = slot(&cut, 4., 6.).section(&frame, None, 0.25).unwrap();
        assert_ne!(fresh, slice);
        assert_eq!(deeper.section(&frame, None, 0.25).unwrap(), fresh);
        assert_eq!(store.stats().hits, 1);
    }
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
        kind: Kind::Near(0.5),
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
    other.kind = Kind::Near(0.1);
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
        kind: Kind::Above,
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

#[test]
fn slice_charges_vertices_and_retries_after_invalid_or_oversize_payloads() {
    let budget = 16384;
    let store = SectionStore::new(budget).unwrap();
    let key = Key {
        material: [2; 32],
        frame: xy(0.),
        grid: Grid2::new(rect(q(0., 0.), q(2., 2.)), [16, 16]).unwrap(),
        kind: Kind::Slice(1e-8),
    };
    let start = store.stats().bytes;
    assert!(
        store
            .slice(key, || vec![Box::new([[f64::NAN, 0., 0.]; 3])])
            .is_err()
    );
    let square = || vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]].into_boxed_slice();
    let count = budget / size_of::<[f64; 3]>() / 4 + 1;
    assert_eq!(
        store.slice(key, || vec![square(); count]).unwrap().len(),
        count
    );
    assert_eq!(store.stats().bytes, start);
    assert_eq!(store.stats().entries, 0);
    store.slice(key, || vec![square()]).unwrap();
    assert_eq!(
        store.stats().bytes,
        start + PAYLOAD_BYTES + size_of::<Box<[[f64; 3]]>>() + 4 * size_of::<[f64; 3]>()
    );
    assert_eq!(
        store
            .slice(key, || panic!("missed exact slice"))
            .unwrap()
            .len(),
        1
    );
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
        kind: Kind::Near(0.5),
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
            view.section(&frame, clip, pitch).unwrap(),
            reference.section(&frame, clip, pitch).unwrap()
        );
        assert_eq!(
            view.section_above(&frame, clip, pitch).unwrap(),
            reference.section_above(&frame, clip, pitch).unwrap()
        );
    }
    // The slice cleanup tolerance changes even on an identical lattice.
    assert_eq!(store.stats().hits, 2);
    assert_eq!(store.stats().entries, 4);
}

fn boundary(stock: &DexelStock) -> Arc<TriMesh> {
    use crate::StockModel;
    use chipwise_contact::{ContactBackend, DistanceSource};
    let scenes = stock.clearance_scenes(ContactBackend::Scalar).unwrap();
    scenes.source.nearest_boundary(p(10., 4., 9.)).unwrap();
    stock
        .cache()
        .unwrap()
        .clearance
        .mesh
        .get()
        .unwrap()
        .clone()
        .unwrap()
        .unwrap()
}

#[test]
fn native_boundary_shares_only_live_geometry_across_different_histories() {
    use crate::StockModel;
    let store = SectionStore::new(128 * 1024).unwrap();
    let empty = store.stats().bytes;
    let first = slot(&blank().with_section_store(&store), 4., 8.);
    let skim = slot(&slot(&blank().with_section_store(&store), 4., 8.), 10., 10.);
    assert_eq!(first.material_fingerprint(), skim.material_fingerprint());
    assert_ne!(first.cutting_fingerprint(), skim.cutting_fingerprint());
    let mesh = boundary(&first);
    assert_eq!(store.stats().entries, 1);
    assert!(store.stats().bytes > empty);
    let other = boundary(&skim);
    assert!(Arc::ptr_eq(&mesh, &other));
    assert_eq!(store.stats().hits, 1);
    assert!(!Arc::ptr_eq(
        &first.cache().unwrap().clearance,
        &skim.cache().unwrap().clearance
    ));
    let independent = slot(&slot(&blank(), 4., 8.), 10., 10.);
    let fresh = independent.mesh().unwrap().unwrap();
    assert_eq!(other.triangles(), fresh.triangles());
    assert!(
        other
            .vertices()
            .iter()
            .map(|p| p.to_array().map(f64::to_bits))
            .eq(fresh
                .vertices()
                .iter()
                .map(|p| p.to_array().map(f64::to_bits)))
    );
    let read = |stock: &DexelStock| stock.section_near(&xy(10.), None, 0.1, 0.5).unwrap();
    assert_eq!(read(&skim), read(&independent));
    assert_ne!(read(&first), read(&skim));
    let weak = Arc::downgrade(&mesh);
    drop((first, skim, mesh, other));
    assert!(weak.upgrade().is_none());
    let hits = store.stats().hits;
    let rebound = independent.with_section_store(&store);
    let replacement = boundary(&rebound);
    assert_eq!(store.stats().hits, hits);
    assert!(Arc::ptr_eq(
        &replacement,
        &boundary(&rebound.fresh_query_view())
    ));
}

#[test]
fn changed_slot_and_second_owner_cannot_supply_a_boundary_hit() {
    let a = SectionStore::new(128 * 1024).unwrap();
    let b = SectionStore::new(128 * 1024).unwrap();
    let stock = blank().with_section_store(&a);
    let box_mesh = boundary(&stock);
    assert_eq!(a.stats().entries, 1);
    let first = slot(&stock, 4., 8.);
    let original = boundary(&first);
    let moved = boundary(&slot(&stock, 12., 8.));
    assert_ne!(box_mesh.vertices(), original.vertices());
    assert_ne!(original.vertices(), moved.vertices());
    assert_eq!(a.stats().hits, 0);
    let separate = boundary(&first.clone().with_section_store(&b));
    assert!(!Arc::ptr_eq(&original, &separate));
    assert_eq!(b.stats().hits, 0);
    assert_eq!(a.stats().entries, 3);
    assert_eq!(b.stats().entries, 1);
}

#[test]
fn interrupted_native_section_build_preserves_retry_and_racing_publication() {
    use crate::{SourceLog, StockModel};
    use chipwise_contact::{ContactError, DistanceSource};
    use std::sync::{Barrier, atomic::AtomicBool};
    let oracle = slot(&blank(), 5., 7.).mesh().unwrap().unwrap();
    let point = p(10., 4., 9.);
    for race in [false, true] {
        let store = SectionStore::new(128 * 1024).unwrap();
        let stock = slot(&blank(), 5., 7.).with_section_store(&store);
        let cache = stock.cache().unwrap();
        let native = cache.sections.as_ref().unwrap();
        let canceled = AtomicBool::new(false);
        // Pause after the shared lookup misses. The hit path must not mask
        // cancellation, even if another snapshot publishes while we stop.
        let gate = Barrier::new(2);
        let published = std::thread::scope(|scope| {
            let interrupted = scope.spawn(|| {
                native.boundary(|| {
                    gate.wait();
                    gate.wait();
                    stock.mesh_until(&canceled)
                })
            });
            gate.wait();
            let mesh = race.then(|| boundary(&slot(&blank(), 5., 7.).with_section_store(&store)));
            canceled.store(true, std::sync::atomic::Ordering::Relaxed);
            gate.wait();
            assert!(interrupted.join().unwrap().is_break());
            mesh
        });
        assert!(cache.clearance.mesh.get().is_none());
        assert_eq!(store.stats().entries, usize::from(race));
        let log = SourceLog::default();
        let reader = stock.logged_distance_source(log.clone()).unwrap();
        assert!(matches!(
            reader.nearest_boundary_until(point, &canceled),
            Err(ContactError::Stopped { .. })
        ));
        assert!(log.freeze().is_none());
        assert!(cache.clearance.mesh.get().is_none());
        let retry = stock.logged_distance_source(SourceLog::default()).unwrap();
        assert!(
            retry
                .nearest_boundary_until(point, &AtomicBool::new(false))
                .unwrap()
                .is_some()
        );
        let complete = boundary(&stock);
        assert_eq!(*complete, oracle);
        if let Some(published) = published {
            assert!(Arc::ptr_eq(&published, &complete));
        }
        assert_eq!(store.stats().entries, 1);
        assert_eq!(store.stats().hits, u64::from(race));
    }
}

#[test]
fn boundary_failure_is_local_and_concurrent_readers_agree_with_fresh() {
    use crate::{StockError, StockModel};
    use chipwise_geom::BoundaryBudget;
    let store = SectionStore::new(128 * 1024).unwrap();
    let stock = slot(&blank(), 5., 7.).with_section_store(&store);
    let source = stock.cache().unwrap().sections.as_ref().unwrap();
    let failure = StockError::BoundaryBudget(BoundaryBudget::Triangles { limit: 1 });
    assert_eq!(
        source
            .boundary(|| std::ops::ControlFlow::Continue(Err(failure.clone())))
            .continue_value()
            .unwrap(),
        Err(failure)
    );
    assert_eq!(store.stats().entries, 0);

    let oracle = slot(&blank(), 5., 7.).mesh().unwrap().unwrap();
    let barrier = std::sync::Barrier::new(2);
    let build = |threads| {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let local = slot(&blank(), 5., 7.).with_section_store(&store);
        barrier.wait();
        pool.install(|| boundary(&local))
    };
    let (a, b) = std::thread::scope(|s| {
        let a = s.spawn(|| build(1));
        let b = build(4);
        (a.join().unwrap(), b)
    });
    assert_eq!(*a, oracle);
    assert_eq!(*b, oracle);
    assert_eq!(store.stats().entries, 1);
    let other = boundary(&stock);
    assert!(Arc::ptr_eq(&a, &other) || Arc::ptr_eq(&b, &other));
    drop((store, a, b, other));
    assert_eq!(*boundary(&stock.fresh_query_view()), oracle);
}

/// Measure one lazy boundary request with a known live owner, an expired
/// owner or a fresh query view without a store. No planning or posting.
#[test]
#[ignore = "native boundary timing experiment"]
fn boundary_cost() {
    use std::time::Instant;
    let first = slot(&blank(), 4., 8.);
    let second = slot(&slot(&blank(), 4., 8.), 10., 10.);
    let active = SectionStore::new(128 * 1024).unwrap();
    let expired = SectionStore::new(128 * 1024).unwrap();
    let held = boundary(&first.with_section_store(&active));
    let mut times = [Vec::new(), Vec::new(), Vec::new()];
    for round in 0..6 {
        for pos in 0..3 {
            let mode = (pos + round) % 3;
            let view = match mode {
                0 => second.fresh_query_view(),
                1 => second.clone().with_section_store(&expired),
                _ => second.clone().with_section_store(&active),
            };
            let start = Instant::now();
            let mesh = boundary(&view);
            times[mode].push(start.elapsed().as_secs_f64() * 1e3);
            assert_eq!(*mesh, *held);
            assert_eq!(Arc::ptr_eq(&mesh, &held), mode == 2);
        }
    }
    assert_eq!(active.stats().hits, 6);
    assert_eq!(expired.stats().hits, 0);
    assert_eq!(expired.stats().entries, 1);
    for (mode, t) in ["fresh", "unavailable", "live"].into_iter().zip(&mut times) {
        t.sort_by(f64::total_cmp);
        eprintln!("{mode} median {:.4} ms", (t[2] + t[3]) / 2.);
    }
}

#[test]
fn mesh_seed_and_round_blank_bypass_boundary_sharing() {
    let store = SectionStore::new(128 * 1024).unwrap();
    let mesh = crate::BlankMesh::new(
        vec![[0., 0., 0.], [6., 0., 0.], [0., 6., 0.], [0., 0., 6.]],
        vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
    )
    .unwrap();
    let seeded = DexelStock::from_blank(
        StockBlank::Box(bounds(p(0., 0., 0.), p(6., 6., 6.))),
        Some(&mesh),
        settings(0.25),
    )
    .unwrap();
    let round = DexelStock::new(
        StockBlank::Cylinder {
            start: p(0., 0., 0.),
            end: p(0., 0., 6.),
            radius: 3.,
        },
        settings(0.25),
    )
    .unwrap();
    let empty = store.stats();
    for stock in [seeded, round] {
        // A box grid does not imply a full box of material. Both seeds
        // leave the upper-right corner empty at this level.
        let view = stock.fresh_query_view();
        let slice = view.section(&xy(1.), None, 0.1).unwrap();
        assert!(slice.region.signed_clearance(q(1., 1.)) > 0.);
        let corner = crate::StockModel::bounds(&view).max.truncate() - q(0.25, 0.25);
        assert!(slice.region.signed_clearance(corner) < 0.);
        let first = stock.with_section_store(&store);
        let a = boundary(&first);
        let b = boundary(&first.fresh_query_view());
        assert_eq!(a, b);
        assert!(!Arc::ptr_eq(&a, &b));
        assert_eq!(store.stats(), empty);
    }
}

#[test]
#[ignore = "dense fallback contour with independent fresh mesh"]
fn fallback_geometry_can_be_shared_but_cannot_certify_native_tiles() {
    use crate::{StockModel, StockReadTiles};
    let store = SectionStore::new(128 * 1024).unwrap();
    let dense = || {
        DexelStock::new(
            StockBlank::Box(bounds(p(0., 0., 0.), p(20., 20., 10.))),
            settings(0.065),
        )
        .unwrap()
    };
    let first = slot(&dense(), 4., 8.).with_section_store(&store);
    let second = slot(&slot(&dense(), 4., 8.), 10., 10.).with_section_store(&store);
    assert_eq!(first.material_fingerprint(), second.material_fingerprint());
    assert_ne!(first.cutting_fingerprint(), second.cutting_fingerprint());
    let mesh = boundary(&first);
    let mut tiles = StockReadTiles::for_snapshot(&first).unwrap();
    assert!(tiles.boundary(bounds(p(9., 3., 7.), p(11., 5., 9.))));
    assert!(!tiles.holds(&first), "expected a non-native contour");
    let hit = boundary(&second);
    assert!(Arc::ptr_eq(&mesh, &hit));
    assert_eq!(store.stats().hits, 1);
    assert!(!tiles.holds(&second));
    let fresh = slot(&slot(&dense(), 4., 8.), 10., 10.)
        .mesh()
        .unwrap()
        .unwrap();
    assert_eq!(hit.triangles(), fresh.triangles());
    assert!(
        hit.vertices()
            .iter()
            .map(|v| v.to_array().map(f64::to_bits))
            .eq(fresh
                .vertices()
                .iter()
                .map(|v| v.to_array().map(f64::to_bits)))
    );
}
