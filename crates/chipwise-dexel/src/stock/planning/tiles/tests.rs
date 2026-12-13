use super::*;

/// Independent transcription of the fingerprint format in 96a04a2f. In
/// particular no inherited slot, changed-ray list or candidate root is used.
fn rebuild(s: &PlanningStock) -> [u8; 32] {
    let mut h = Sha256::new();
    let grid = s.stock.grid;
    for n in grid.min.into_iter().chain(grid.max).chain(grid.pitch) {
        h.update(n.to_le_bytes());
    }
    for n in grid.dims {
        h.update((n as u64).to_le_bytes());
    }
    h.update([s.box_blank as u8, s.uncut_box as u8, s.is_empty() as u8]);
    let chunks: Vec<_> = (0..3)
        .flat_map(|a| (0..s.stock.rays[a].len().div_ceil(4096)).map(move |i| (a, i)))
        .collect();
    let digests: Vec<_> = chunks
        .par_iter()
        .map(|&(a, i)| {
            let mut part = Sha256::new();
            let rays = &s.stock.rays[a];
            for k in i * 4096..((i + 1) * 4096).min(rays.len()) {
                hash_ray(&mut part, &rays[k]);
            }
            part.finalize()
        })
        .collect();
    for digest in digests {
        h.update(digest);
    }
    h.finalize().into()
}

#[test]
fn material_tiles_match_original_hash_across_branched_commits() {
    let shape = StockShape::Box {
        min: [0.; 3],
        max: [32.25, 33., 12.25],
    };
    let settings = Settings {
        spacing: Some(0.25),
        ..Default::default()
    };
    let slabs = BTreeMap::from([(
        1,
        vec![ProfileSlab {
            z: [0., 1.25],
            radius: SlabRadius::Linear {
                low: 0.55,
                high: 0.55,
            },
            component: Component::Cutter,
        }],
    )]);
    let mut states = vec![sweep(&[], shape, &slabs, settings, None).unwrap().stock];
    let blank = states[0].material_fingerprint();
    let mut expected = vec![blank];
    let mut seed = 0xfb48_39a1_u32;
    let mut rand = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        f64::from(seed) / f64::from(u32::MAX)
    };
    let mut shared = 0;
    let mut refreshed = 0;
    let mut warm_time = std::time::Duration::ZERO;
    let mut rebuild_time = std::time::Duration::ZERO;
    for i in 0..12 {
        // Branch from warm historical states. Every fourth commit is a no-op.
        let p = if i % 3 == 0 { i / 3 } else { i };
        let parent = &states[p];
        let pose = |tip| Pose {
            tip,
            axis: [0., 0., 1.],
        };
        let x = 1. + rand() * 28.;
        let y = 1. + rand() * 30.;
        let z = if i % 4 == 0 { 15. } else { 9. + rand() * 2.5 };
        let moves = [PoseMove {
            from: pose([x, y, z]),
            to: pose([x + 1., y, z]),
            tool: Some(1),
            rapid: false,
            op: Some(i),
            line: i,
            t0: i as f64,
            t1: (i + 1) as f64,
        }];
        let child = if i % 2 == 0 {
            sweep_prepared_with_cutting_inset(&moves, shape, &slabs, settings, parent, Some(0.))
                .unwrap()
        } else {
            sweep(&moves, shape, &slabs, settings, Some(parent)).unwrap()
        }
        .stock;
        let dirs = child.material_chunks.get().unwrap();
        let before = parent.material_chunks.get().unwrap();
        for (axis, old) in dirs.0.iter().zip(&before.0) {
            for (slot, prior) in axis.slots.iter().zip(&old.slots) {
                if Arc::ptr_eq(slot, prior) {
                    shared += 1;
                } else {
                    refreshed += 1;
                }
            }
        }
        let start = std::time::Instant::now();
        let result = child.material_fingerprint();
        warm_time += start.elapsed();
        let start = std::time::Instant::now();
        assert_eq!(result, rebuild(&child));
        rebuild_time += start.elapsed();
        expected.push(result);
        states.push(child);
    }
    assert!(shared > 0 && refreshed > 0);
    for (stock, digest) in states.iter().zip(expected) {
        assert_eq!(stock.material_fingerprint(), digest);
    }
    eprintln!(
        "material chunks: {shared} reused, {refreshed} refreshed. Hash time {warm_time:?} incremental, {rebuild_time:?} full."
    );
}

#[test]
fn a_late_reader_can_populate_a_shared_tile_after_fork() {
    let parent = TileStore::new(2);
    let child = parent.successor(|i| i == 1);
    let (a, b) = rayon::join(
        || parent.get_or_init(0, || 17),
        || child.get_or_init(0, || 17),
    );
    assert!(std::ptr::eq(a, b));
    assert_eq!(*parent.get_or_init(1, || 42), 42);
    assert_eq!(*child.get_or_init(1, || 27), 27);
}

#[test]
fn warming_derived_tiles_preserves_replay_allocation_charges() {
    // The operation cache retains a replay before readers can warm its views
    // and walks the same allocation graph again on eviction.
    let stock = reach::tests::cut_box();
    let charges = || {
        let mut allocations = BTreeMap::new();
        stock.visit_shared_allocations(&mut |address, bytes| {
            allocations.insert(address, bytes).is_none()
        });
        (stock.grid_storage_bytes(), allocations)
    };
    let initial = charges();
    stock.material_fingerprint();
    stock.has_material_above([0.; 3], [0., 0., 1.]).unwrap();
    stock.mesh().unwrap();
    assert_eq!(charges(), initial);
}

/// Exercise the leaf encoding without carrying a digest over between
/// iterations. Run on both revisions and compare the printed digests.
#[test]
#[ignore = "cold and warm material fingerprint measurements"]
fn material_fingerprint_cost() {
    use std::{hint::black_box, time::Instant};
    let dense = sweep(
        &[],
        StockShape::Box {
            min: [-16., -10., -6.],
            max: [16., 10., 6.],
        },
        &BTreeMap::new(),
        Settings {
            spacing: Some(0.08),
            ..Default::default()
        },
        None,
    )
    .unwrap()
    .stock;
    for (label, stock) in [("dense", dense), ("cut", reach::tests::cut_box())] {
        let expected = stock.material_fingerprint();
        let mut cold = Vec::new();
        let mut warm = Vec::new();
        for _ in 0..31 {
            let t = Instant::now();
            let before = rebuild(black_box(&stock));
            cold.push(t.elapsed());
            assert_eq!(before, expected);
            let t = Instant::now();
            let after = black_box(&stock).material_fingerprint();
            warm.push(t.elapsed());
            assert_eq!(after, expected);
        }
        cold.sort();
        warm.sort();
        eprintln!(
            "{label} {expected:02x?} rebuild {:?} cached {:?}",
            cold[15], warm[15]
        );
    }
}
