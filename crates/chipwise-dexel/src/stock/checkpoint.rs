//! At an operation boundary the ray solver may resume with exactly its
//! earlier working intervals, skip mask and working-set counter. The new
//! program supplies every sweep and move again: absolute source IDs still
//! refer to the current motion records and their current clocks.

use super::{
    Grid, Interval, Range, RaySweep, RecordedMove, RecordedSweep, StockShape, StockSource, TILE,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

type Tile = [usize; 5]; // axis, low column/row, high column/row (also distinguishes split tiles)
type AxialRows = BTreeMap<[u64; 2], [u32; TILE]>;

/// Immutable intermediate ray work for a single prefix of compiled geometry.
pub struct ReplayCheckpoint {
    tiles: BTreeMap<Tile, TileState>,
    bytes: usize,
}

impl ReplayCheckpoint {
    /// Conservative charge for the store's eviction policy.
    pub fn estimated_bytes(&self) -> usize {
        self.bytes + size_of::<Self>()
    }
}

/// The caller's process-local, bounded store of geometric prefix traces.
/// A lookup must return only a checkpoint previously inserted under that key.
pub trait ReplayCheckpointStore: Sync {
    fn lookup(&self, key: &[u8; 32]) -> Option<Arc<ReplayCheckpoint>>;
    fn insert(&self, key: [u8; 32], checkpoint: Arc<ReplayCheckpoint>);
}

// The tile owns one live and one removed interval buffer. Adjacent entries
// delimit each changed ray, avoiding two small allocations per ray per cut.
struct SavedRay {
    slot: usize,
    live_end: usize,
    removed_end: usize,
    removed_capacity: usize,
    material: Option<Range>,
}

struct TileState {
    rays: Vec<SavedRay>,
    live: Vec<Range>,
    removed: Vec<Interval>,
    axial: Vec<([u64; 2], [u32; TILE])>,
    intervals: usize,
}

struct Stage {
    key: [u8; 32],
    end: usize,
    previous: Option<Arc<ReplayCheckpoint>>,
    // Workers gather disjoint tiles. Each prefix is published only when the
    // sweep has succeeded. A simultaneous replay builds an independent value.
    saving: Mutex<ReplayCheckpoint>,
}

pub(super) struct Run<'a> {
    stages: Vec<Stage>,
    geometry: [u8; 32],
    store: &'a dyn ReplayCheckpointStore,
    working_bytes: AtomicUsize,
}

impl<'a> Run<'a> {
    pub(super) fn new(
        stock: &StockSource<'_>,
        grid: Grid,
        sweeps: &[RecordedSweep],
        moves: &[RecordedMove],
        canceled: &AtomicBool,
        store: &'a dyn ReplayCheckpointStore,
    ) -> Option<Self> {
        let mut hash = Sha256::new();
        match stock {
            StockSource::Shape(StockShape::Box { min, max }) => {
                hash.update(b"box");
                for v in min.into_iter().chain(max) {
                    hash.update(v.to_bits().to_le_bytes());
                }
            }
            StockSource::Shape(StockShape::Cylinder { start, end, radius }) => {
                hash.update(b"cylinder");
                for v in start.into_iter().chain(end).chain([radius]) {
                    hash.update(v.to_bits().to_le_bytes());
                }
            }
            StockSource::Transferred(transfer) => {
                hash.update(b"remount");
                hash.update(transfer.previous.replay_geometry?);
                for (axis, sign) in transfer.axes {
                    hash.update(axis.to_le_bytes());
                    hash.update(sign.to_bits().to_le_bytes());
                }
                for coord in transfer.shift {
                    hash.update(coord.to_bits().to_le_bytes());
                }
            }
            StockSource::Mesh(_) => return None,
        }
        for value in grid.min.into_iter().chain(grid.max).chain(grid.pitch) {
            hash.update(value.to_bits().to_le_bytes());
        }
        for n in grid.dims {
            hash.update(n.to_le_bytes());
        }
        let mut stages = Vec::new();
        let mut end = 0;
        for op in sweeps.chunk_by(|a, b| moves[a.motion].op == moves[b.motion].op) {
            // A program can contain millions of extremely short operations.
            // Bound the in-flight directory as well as the retained ray work.
            if stages.len() == 1024 {
                return None;
            }
            // Bracket each operation by its actual number of slabs; empty
            // motion and renaming an operation do not affect any ray.
            hash.update(op.len().to_le_bytes());
            for batch in op.chunks(512) {
                if canceled.load(Ordering::Relaxed) {
                    return None;
                }
                for record in batch {
                    record.sweep.hash_replay_geometry(&mut hash)?;
                }
            }
            let key = hash.clone().finalize().into();
            end += op.len();
            stages.push(Stage {
                key,
                end,
                previous: store.lookup(&key),
                saving: Mutex::new(ReplayCheckpoint {
                    tiles: BTreeMap::new(),
                    bytes: 0,
                }),
            });
        }
        Some(Self {
            geometry: hash.finalize().into(),
            stages,
            store,
            working_bytes: AtomicUsize::new(0),
        })
    }

    /// Locate the latest matching prefix that retained this tile. Restore
    /// the original Vec capacity because the dense replay's archive budget
    /// charges the allocation retained when the working intervals finish.
    pub(super) fn restore(
        &self,
        tile: Tile,
        sources: &[u32],
        changed: &mut [Option<RaySweep>],
        axial: &mut AxialRows,
        intervals: &mut usize,
    ) -> usize {
        for stage in self.stages.iter().rev() {
            let Some(state) = stage.previous.as_ref().and_then(|p| p.tiles.get(&tile)) else {
                continue;
            };
            let (mut live_start, mut removed_start) = (0, 0);
            for ray in &state.rays {
                let mut removed = Vec::with_capacity(ray.removed_capacity);
                removed.extend_from_slice(&state.removed[removed_start..ray.removed_end]);
                changed[ray.slot] = Some(RaySweep {
                    live: state.live[live_start..ray.live_end].to_vec(),
                    removed,
                    material: ray.material,
                });
                live_start = ray.live_end;
                removed_start = ray.removed_end;
            }
            axial.extend(state.axial.iter().copied());
            *intervals = state.intervals;
            return sources.partition_point(|s| (*s as usize) < stage.end);
        }
        0
    }

    pub(super) fn save_boundary(
        &self,
        tile: Tile,
        sources: &[u32],
        index: usize,
        changed: &[Option<RaySweep>],
        axial: &AxialRows,
        intervals: usize,
    ) {
        let stage = &self.stages[self
            .stages
            .partition_point(|op| op.end <= sources[index] as usize)];
        if sources
            .get(index + 1)
            .is_some_and(|&s| (s as usize) < stage.end)
            || stage.previous.is_some()
        {
            return;
        }
        // Cap scratch across the entire in-flight program independently of
        // the caller's retained store. An omitted tile replays from its last
        // available prefix or from the blank. Never retain a partial tile.
        const MAX_BYTES: usize = 64 << 20;
        if self.working_bytes.load(Ordering::Relaxed) >= MAX_BYTES {
            return;
        }
        // Charge a whole map node to each tile. Its ray and axial arrays have
        // exact capacities and the archived vectors are compact copies.
        let mut count = 0;
        let mut live_count = 0;
        let mut removed_count = 0;
        for ray in changed.iter().flatten() {
            count += 1;
            live_count += ray.live.len();
            removed_count += ray.removed.len();
        }
        let bytes = 12 * (size_of::<(Tile, TileState)>() + size_of::<usize>())
            + axial.len() * size_of::<([u64; 2], [u32; TILE])>()
            + count * size_of::<SavedRay>()
            + live_count * size_of::<Range>()
            + removed_count * size_of::<Interval>();
        if self
            .working_bytes
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                used.checked_add(bytes).filter(|total| *total <= MAX_BYTES)
            })
            .is_err()
        {
            return;
        }
        let mut rays = Vec::with_capacity(count);
        let mut live = Vec::with_capacity(live_count);
        let mut removed = Vec::with_capacity(removed_count);
        for (slot, ray) in changed.iter().enumerate() {
            let Some(ray) = ray else { continue };
            live.extend_from_slice(&ray.live);
            removed.extend_from_slice(&ray.removed);
            rays.push(SavedRay {
                slot,
                live_end: live.len(),
                removed_end: removed.len(),
                removed_capacity: ray.removed.capacity(),
                material: ray.material,
            });
        }
        let mut saving = stage.saving.lock().expect("checkpoint tiles");
        saving.tiles.insert(
            tile,
            TileState {
                rays,
                live,
                removed,
                axial: axial
                    .iter()
                    .map(|(bounds, rows)| (*bounds, *rows))
                    .collect(),
                intervals,
            },
        );
        saving.bytes += bytes;
    }

    pub(super) fn publish(self) -> [u8; 32] {
        for stage in self.stages {
            let saved = stage.saving.into_inner().expect("checkpoint tiles");
            if !saved.tiles.is_empty() {
                self.store.insert(stage.key, Arc::new(saved));
            }
        }
        self.geometry
    }
}
