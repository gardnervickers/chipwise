//! The replay host owns the bounded stores of swept stock tiles and of the
//! verdicts on blocks of cells. The kernel names each tile by its blank and
//! the sweeps that reach it, and each block by its three tiles, the part and
//! what removal is authorized.

use chipwise_cam::traces::{TraceStats, reuse_enabled};
use chipwise_dexel::stock::{
    Checkpoint, CheckpointStore, CompiledPath, CompiledStore, ReplayTile, ReplayTileStore,
};
use chipwise_sim::verdict::{VerdictBlock, VerdictStore};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
};

/// Bytes of tiles kept across revisions. Kept rays share their storage with
/// the stocks the host holds, so this bounds what the store alone retains.
const TILE_BYTES: usize = 1 << 30;
/// Bytes of judged blocks kept across revisions.
const VERDICT_BYTES: usize = 256 << 20;

pub(super) struct Kept<V>(Mutex<Store<V>>);

pub(super) struct Tiles {
    complete: Kept<ReplayTile>,
    prefixes: Kept<Checkpoint>,
    compiled: Kept<CompiledPath>,
}

impl Tiles {
    pub(super) fn stats(&self) -> TraceStats {
        self.complete.stats()
    }
}
pub(super) type Verdicts = Kept<VerdictBlock>;

struct Store<V> {
    enabled: bool,
    max_bytes: usize,
    entries: HashMap<[u8; 32], (Arc<V>, u64, usize)>,
    /// Keys by last use, oldest first.
    order: BTreeMap<u64, [u8; 32]>,
    clock: u64,
    bytes: usize,
    stats: TraceStats,
}

impl<V> Kept<V> {
    fn new(max_bytes: usize) -> Self {
        Self(Mutex::new(Store {
            enabled: reuse_enabled(),
            max_bytes,
            entries: HashMap::new(),
            order: BTreeMap::new(),
            clock: 0,
            bytes: 0,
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
        store.order.remove(used);
        store.clock += 1;
        *used = store.clock;
        store.order.insert(store.clock, *key);
        Some(Arc::clone(value))
    }

    fn insert(&self, key: [u8; 32], value: Arc<V>, bytes: usize) {
        let store = &mut *self.0.lock().expect("replay store");
        if !store.enabled || bytes > store.max_bytes {
            return;
        }
        if let Some((_, used, old)) = store.entries.remove(&key) {
            store.order.remove(&used);
            store.bytes -= old;
        }
        while store.bytes + bytes > store.max_bytes {
            let (_, oldest) = store.order.pop_first().expect("a kept entry");
            let (_, _, old) = store.entries.remove(&oldest).expect("an ordered entry");
            store.bytes -= old;
            store.stats.evictions += 1;
        }
        store.clock += 1;
        store.order.insert(store.clock, key);
        store.entries.insert(key, (value, store.clock, bytes));
        store.bytes += bytes;
    }
}

impl Default for Tiles {
    fn default() -> Self {
        Self {
            complete: Kept::new(TILE_BYTES - (192 << 20)),
            compiled: Kept::new(64 << 20),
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
        Kept::insert(self, key, value, bytes)
    }
}

impl CompiledStore for Kept<CompiledPath> {
    fn lookup(&self, key: &[u8; 32]) -> Option<Arc<CompiledPath>> {
        Kept::lookup(self, key)
    }
    fn insert(&self, key: [u8; 32], value: Arc<CompiledPath>) {
        let bytes = value.estimated_bytes();
        Kept::insert(self, key, value, bytes)
    }
}

impl ReplayTileStore for Tiles {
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
        Kept::insert(&self.complete, key, tile, bytes);
    }
}

impl VerdictStore for Verdicts {
    fn lookup(&self, key: &[u8; 32]) -> Option<Arc<VerdictBlock>> {
        Kept::lookup(self, key)
    }

    fn insert(&self, key: [u8; 32], block: Arc<VerdictBlock>) {
        let bytes = block.estimated_bytes();
        Kept::insert(self, key, block, bytes);
    }
}
