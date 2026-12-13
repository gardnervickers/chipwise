//! The replay host owns the bounded stores of swept stock tiles and of the
//! verdicts on blocks of cells. The kernel names each tile by its blank and
//! the sweeps that reach it, and each block by its three tiles, the part and
//! what removal is authorized. Exact distance samples share the verdict
//! budget, yielding space to complete blocks regardless of recency.

use chipwise_cam::traces::{TraceStats, reuse_enabled};
use chipwise_dexel::stock::{
    Checkpoint, CheckpointStore, CompiledPath, CompiledStore, LiveSweep, ReplayTile,
    ReplayTileStore,
};
use chipwise_sim::verdict::{VerdictBlock, VerdictStore};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
};

/// Bytes of tiles kept across revisions. Kept rays share their storage with
/// the stocks the host holds, so this bounds what the store alone retains.
const TILE_BYTES: usize = 1 << 30;
// One inline weak slot and the four pinned Arc allocations, including
// their inline values. The ray buffers and tile-name tables are released
// with the last replay that owns them.
const LIVE_SWEEP_BYTES: usize = 512;
/// Bytes of judged blocks kept across revisions.
const VERDICT_BYTES: usize = 256 << 20;

pub(super) struct Kept<V>(Mutex<Store<V>>);

pub(super) struct Tiles {
    complete: Kept<ReplayTile>,
    prefixes: Kept<Checkpoint>,
    compiled: Kept<CompiledPath>,
    live: Option<LiveSweep>,
}

impl Tiles {
    pub(super) fn stats(&self) -> TraceStats {
        self.complete.stats()
    }
}
pub(super) type Verdicts = Kept<VerdictBlock>;

// Order by retention priority first, then last use. A recent distance
// sample must never evict an older complete judgement.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Priority {
    Opportunistic,
    Complete,
}

type Age = (Priority, u64);

struct Store<V> {
    enabled: bool,
    max_bytes: usize,
    entries: HashMap<[u8; 32], (Arc<V>, Age, usize)>,
    /// Keys in eviction order.
    order: [BTreeMap<u64, [u8; 32]>; 2],
    clock: u64,
    bytes: usize,
    complete_bytes: usize,
    stats: TraceStats,
}

impl<V> Store<V> {
    fn uncharge(&mut self, age: Age, bytes: usize) {
        self.bytes -= bytes;
        if age.0 == Priority::Complete {
            self.complete_bytes -= bytes;
        }
    }
}

impl<V> Kept<V> {
    fn new(max_bytes: usize) -> Self {
        Self(Mutex::new(Store {
            enabled: reuse_enabled(),
            max_bytes,
            entries: HashMap::new(),
            order: Default::default(),
            clock: 0,
            bytes: 0,
            complete_bytes: 0,
            stats: TraceStats::default(),
        }))
    }

    pub(super) fn stats(&self) -> TraceStats {
        self.0.lock().expect("replay store").stats
    }

    fn lookup(&self, key: &[u8; 32]) -> Option<Arc<V>> {
        let store = &mut *self.0.lock().expect("replay store");
        if !store.enabled {
            return None;
        }
        let Some((value, used, _)) = store.entries.get_mut(key) else {
            store.stats.key_misses += 1;
            return None;
        };
        store.stats.hits += 1;
        let order = &mut store.order[used.0 as usize];
        order.remove(&used.1);
        store.clock += 1;
        used.1 = store.clock;
        order.insert(used.1, *key);
        Some(Arc::clone(value))
    }

    fn insert(&self, key: [u8; 32], value: Arc<V>, bytes: usize, priority: Priority) {
        let store = &mut *self.0.lock().expect("replay store");
        if !store.enabled || bytes > store.max_bytes {
            return;
        }
        // Check capacity before replacing or evicting anything. Even an
        // entry that fits the overall budget can exceed the spare space.
        let remaining = store.max_bytes - bytes;
        if priority == Priority::Opportunistic && store.complete_bytes > remaining {
            return;
        }
        if let Some((_, used, old)) = store.entries.remove(&key) {
            store.order[used.0 as usize].remove(&used.1);
            store.uncharge(used, old);
        }
        while store.bytes > remaining {
            let (_, oldest) = store
                .order
                .iter_mut()
                .find_map(BTreeMap::pop_first)
                .expect("a kept entry");
            let (_, age, old) = store.entries.remove(&oldest).expect("an ordered entry");
            store.uncharge(age, old);
            store.stats.evictions += 1;
        }
        store.clock += 1;
        let age = (priority, store.clock);
        store.order[priority as usize].insert(store.clock, key);
        store.entries.insert(key, (value, age, bytes));
        store.bytes += bytes;
        if priority == Priority::Complete {
            store.complete_bytes += bytes;
        }
    }
}

impl Default for Tiles {
    fn default() -> Self {
        let live = (reuse_enabled()
            && std::env::var("CHIPWISE_LIVE_REPLAY_RAYS").as_deref() == Ok("1"))
        .then(LiveSweep::default);
        Self {
            complete: Kept::new(
                TILE_BYTES - (192 << 20) - LIVE_SWEEP_BYTES * usize::from(live.is_some()),
            ),
            compiled: Kept::new(64 << 20),
            live,
            prefixes: Kept::new(128 << 20),
        }
    }
}

impl Default for Verdicts {
    fn default() -> Self {
        Self::new(VERDICT_BYTES)
    }
}

impl CheckpointStore for Kept<Checkpoint> {
    fn lookup(&self, key: &[u8; 32]) -> Option<Arc<Checkpoint>> {
        Kept::lookup(self, key)
    }
    fn insert(&self, key: [u8; 32], value: Arc<Checkpoint>) {
        let bytes = value.estimated_bytes();
        Kept::insert(self, key, value, bytes, Priority::Complete)
    }
}

impl CompiledStore for Kept<CompiledPath> {
    fn lookup(&self, key: &[u8; 32]) -> Option<Arc<CompiledPath>> {
        Kept::lookup(self, key)
    }
    fn insert(&self, key: [u8; 32], value: Arc<CompiledPath>) {
        let bytes = value.estimated_bytes();
        let priority = if value.is_opportunistic() {
            Priority::Opportunistic
        } else {
            Priority::Complete
        };
        Kept::insert(self, key, value, bytes, priority)
    }
}

impl ReplayTileStore for Tiles {
    fn live_sweep(&self) -> Option<&LiveSweep> {
        self.live.as_ref()
    }

    fn compiled(&self) -> Option<&dyn CompiledStore> {
        self.compiled
            .0
            .lock()
            .expect("compiled store")
            .enabled
            .then_some(&self.compiled)
    }

    fn checkpoints(&self) -> Option<&dyn CheckpointStore> {
        self.prefixes
            .0
            .lock()
            .expect("prefix store")
            .enabled
            .then_some(&self.prefixes)
    }

    fn lookup(&self, key: &[u8; 32]) -> Option<Arc<ReplayTile>> {
        Kept::lookup(&self.complete, key)
    }

    fn insert(&self, key: [u8; 32], tile: Arc<ReplayTile>) {
        let bytes = tile.estimated_bytes();
        Kept::insert(&self.complete, key, tile, bytes, Priority::Complete);
    }
}

impl VerdictStore for Verdicts {
    fn lookup(&self, key: &[u8; 32]) -> Option<Arc<VerdictBlock>> {
        Kept::lookup(self, key)
    }

    fn insert(&self, key: [u8; 32], block: Arc<VerdictBlock>) {
        let bytes = block.estimated_bytes();
        let priority = if block.is_opportunistic() {
            Priority::Opportunistic
        } else {
            Priority::Complete
        };
        Kept::insert(self, key, block, bytes, priority);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Priority::{Complete, Opportunistic};

    mod compiled;

    fn insert(store: &Kept<u8>, key: u8, size: usize, priority: Priority) {
        store.insert([key; 32], Arc::new(key), size, priority);
    }

    #[test]
    fn native_host_evicts_real_distance_samples_before_older_verdicts() {
        use chipwise_dexel::{
            part::PartMesh,
            stock::{NEVER_CANCELED, Settings, StockShape},
        };
        use chipwise_kinematics::{IDENTITY, Xyz};
        use chipwise_sim::verdict::simulate_with_tiles;

        let part = PartMesh::new(
            vec![[0., 0., -1.], [1., 0., -1.], [0., 1., -1.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let verdicts = Verdicts::default();
        simulate_with_tiles(
            &Xyz::new(IDENTITY).unwrap(),
            &[],
            StockShape::Box {
                min: [0.; 3],
                max: [8., 4., 4.],
            },
            &[],
            Some(&part),
            Settings {
                spacing: Some(0.25),
                ..Settings::default()
            },
            None,
            None,
            &NEVER_CANCELED,
            Some(&Tiles::default()),
            Some(&verdicts),
        )
        .unwrap();
        let store = verdicts.0.lock().unwrap();
        if !reuse_enabled() {
            assert!(store.entries.is_empty());
            return;
        }
        let mut full = store
            .entries
            .iter()
            .filter(|(_, (block, _, _))| !block.is_opportunistic());
        let (a, (first, _, size_a)) = full.next().unwrap();
        let (b, (second, _, size_b)) = full.next().unwrap();
        let (k, (sample, _, size_k)) = store
            .entries
            .iter()
            .find(|(_, (block, _, _))| block.is_opportunistic())
            .unwrap();
        let limited = Verdicts::new(*size_a + (*size_b).max(*size_k));
        VerdictStore::insert(&limited, *a, first.clone());
        VerdictStore::insert(&limited, *k, sample.clone());
        assert!(limited.lookup(k).is_some());
        VerdictStore::insert(&limited, *b, second.clone());
        assert!(limited.lookup(k).is_none());
        assert!(limited.lookup(a).is_some() && limited.lookup(b).is_some());
    }

    #[test]
    fn samples_use_only_spare_space_and_reject_oversize_without_eviction() {
        let store = Kept::new(10);
        insert(&store, 1, 6, Complete);
        insert(&store, 2, 2, Opportunistic);
        insert(&store, 3, 2, Opportunistic);
        if !reuse_enabled() {
            assert!(store.lookup(&[1; 32]).is_none());
            return;
        }
        // Both a replacement and a new entry exceed the four spare bytes.
        insert(&store, 2, 5, Opportunistic);
        insert(&store, 4, 5, Opportunistic);
        insert(&store, 1, usize::MAX, Complete);
        assert_eq!(store.stats().evictions, 0);
        assert!(store.lookup(&[2; 32]).is_some());
        insert(&store, 4, 2, Opportunistic);
        assert!(store.lookup(&[3; 32]).is_none());
        assert!(store.lookup(&[2; 32]).is_some());
        insert(&store, 5, 4, Complete);
        assert!(store.lookup(&[2; 32]).is_none());
        assert!(store.lookup(&[4; 32]).is_none());
        assert!(store.lookup(&[1; 32]).is_some());
        // Replacing a complete entry can reopen space for an evicted sample.
        insert(&store, 5, 2, Complete);
        insert(&store, 2, 2, Opportunistic);
        assert!(store.lookup(&[2; 32]).is_some());
        let locked = store.0.lock().unwrap();
        assert_eq!((locked.bytes, locked.complete_bytes), (10, 8));
    }

    #[test]
    fn complete_lru_matches_a_store_without_interleaved_samples() {
        let full = Kept::new(31);
        let mixed = Kept::new(31);
        let retained = |store: &Kept<u8>| {
            let store = store.0.lock().unwrap();
            assert!(store.bytes <= store.max_bytes);
            let order = store.order[Complete as usize]
                .values()
                .map(|key| (key[0], store.entries[key].2))
                .collect::<Vec<_>>();
            assert_eq!(
                store.complete_bytes,
                order.iter().map(|(_, size)| *size).sum::<usize>()
            );
            order
        };
        for i in 0..256usize {
            let key = (i % 11) as u8;
            insert(&mixed, 32 + key, (i * 5) % 23 + 1, Opportunistic);
            mixed.lookup(&[32 + ((i + 7) % 11) as u8; 32]);
            for store in [&full, &mixed] {
                insert(store, key, (i * 3) % 13 + 1, Complete);
                store.lookup(&[((i + 9) % 11) as u8; 32]);
            }
            assert_eq!(retained(&full), retained(&mixed));
        }
    }
}
