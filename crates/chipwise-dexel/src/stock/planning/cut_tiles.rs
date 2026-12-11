//! Planning commits reused tile by tile.
//!
//! The ray solver sweeps each 16 by 16 tile of rays on its own: what a tile
//! becomes depends only on the complete list of compiled sweeps and on the
//! live material of the tile's rays, meaning each ray's cached envelope and
//! its uncut runs. Earlier removals are copied through unread, with their
//! sources. A tile whose live material and sweep list match a recorded cut
//! therefore gains the same removed runs, the same live runs and the same
//! envelope, only numbered from a different first source. Rebuilding its rays
//! from that record, around their own earlier removals, gives the bits the
//! solver gives. Everything a commit reports (removed volume, collisions,
//! the material and cutting fingerprints) is computed from those rays as for
//! a fresh commit.
//!
//! A record is found by a hash and then compared in full with the tile it
//! is offered for: the sweep list by its digest, the rays by their bits.

use super::*;
use std::{
    collections::HashMap,
    hash::BuildHasher,
    sync::{Mutex, atomic::AtomicU64},
};

type Key = [u8; 32];
type Slot = u64;

/// A process-local, bounded record of planning cuts by tile. Entries are
/// immutable once inserted, and any entry can be evicted at any time.
pub struct CutTiles {
    store: Mutex<Store>,
    max_bytes: usize,
    verify: AtomicBool,
    hits: AtomicU64,
    misses: AtomicU64,
}

#[derive(Default)]
struct Store {
    entries: HashMap<Slot, (Arc<TileCut>, u64)>,
    /// Entries by last use, oldest first.
    order: BTreeMap<u64, Slot>,
    clock: u64,
    bytes: usize,
}

/// Tiles found and not found since the store was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CutTileStats {
    pub hits: u64,
    pub misses: u64,
}

impl CutTiles {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            store: Mutex::default(),
            max_bytes,
            verify: AtomicBool::new(false),
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
        }
    }

    /// Sweep every tile again whenever one is reused, and panic unless the
    /// rays are the same. For tests that prove the reuse.
    pub fn set_verify(&self, verify: bool) {
        self.verify.store(verify, Ordering::Relaxed);
    }

    pub fn stats(&self) -> CutTileStats {
        CutTileStats {
            hits: self.hits.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
        }
    }

    /// Bytes charged for the entries held now.
    pub fn bytes(&self) -> usize {
        self.store.lock().expect("cut tiles").bytes
    }

    fn get(&self, key: &Slot) -> Option<Arc<TileCut>> {
        let mut store = self.store.lock().expect("cut tiles");
        let store = &mut *store;
        store.clock += 1;
        let (cut, used) = store.entries.get_mut(key)?;
        store.order.remove(used);
        *used = store.clock;
        store.order.insert(store.clock, *key);
        Some(cut.clone())
    }

    fn insert(&self, cuts: Vec<(Slot, TileCut)>) {
        let mut store = self.store.lock().expect("cut tiles");
        let store = &mut *store;
        for (key, cut) in cuts {
            let bytes = cut.bytes();
            if bytes > self.max_bytes || store.entries.contains_key(&key) {
                continue;
            }
            store.clock += 1;
            store.order.insert(store.clock, key);
            store.entries.insert(key, (Arc::new(cut), store.clock));
            store.bytes += bytes;
        }
        while store.bytes > self.max_bytes {
            let (_, key) = store.order.pop_first().expect("charged entries");
            let (cut, _) = store.entries.remove(&key).expect("ordered entry");
            store.bytes -= cut.bytes();
        }
    }
}

/// What one commit did to one tile: the tile's rays before it, and the
/// rays it changed, whose sources from `offset` on are the commit's own.
/// The rays are shared with the stocks the commits made.
struct TileCut {
    commit: Key,
    axis: usize,
    bin: usize,
    offset: u32,
    inputs: Vec<Ray>,
    changes: Vec<(usize, Ray)>,
}

impl TileCut {
    fn bytes(&self) -> usize {
        // The entry, its place in the order and its key, the pointers, and
        // the changed rays, which outlive their stock while kept here.
        size_of::<Self>()
            + 4 * size_of::<u64>()
            + self.inputs.capacity() * size_of::<Ray>()
            + self.changes.capacity() * size_of::<(usize, Ray)>()
            + self
                .changes
                .iter()
                .map(|(_, ray)| ray.bytes())
                .sum::<usize>()
    }

    /// Whether this record is of the same cut on the same live material.
    fn matches(&self, commit: &Key, axis: usize, bin: usize, tile: &[Ray]) -> bool {
        self.commit == *commit
            && self.axis == axis
            && self.bin == bin
            && self.inputs.len() == tile.len()
            && self
                .inputs
                .iter()
                .zip(tile)
                .all(|(recorded, ray)| same_live(recorded, ray))
    }

    /// The tile's changed rays after the same cut numbered from `offset`,
    /// each keeping the earlier removals of its own ray in `previous`.
    fn rebuild(
        &self,
        grid: Grid,
        previous: &ReplayVec<Ray>,
        offset: u32,
        changes: &mut Vec<(usize, Ray)>,
    ) {
        let (u, _) = axes(self.axis);
        let ntu = grid.dims[u].div_ceil(TILE);
        let [a0, b0] = [self.bin % ntu * TILE, self.bin / ntu * TILE];
        let width = (a0 + TILE).min(grid.dims[u]) - a0;
        // The same sharing the solver gives the rays of one tile.
        let mut shared = HashSet::with_hasher(ahash::RandomState::with_seeds(0, 1, 2, 3));
        let mut shifted = HashMap::with_hasher(ahash::RandomState::with_seeds(0, 1, 2, 3));
        for (index, after) in &self.changes {
            let input = &previous[*index];
            let (a, b) = (index % grid.dims[u], index / grid.dims[u]);
            let recorded = &self.inputs[a - a0 + (b - b0) * width];
            if Arc::ptr_eq(&input.0, &recorded.0) {
                // This input includes exactly the same earlier removals. The
                // cut can move along the program without changing any slot
                // or endpoint. Renumber only its own sources, once per shared
                // output. The record owns every Arc for this local map's life.
                let ray = if offset == self.offset {
                    after
                } else {
                    shifted.entry(Arc::as_ptr(&after.0)).or_insert_with(|| {
                        let intervals = after.intervals.map_sources(|source| {
                            if source < self.offset {
                                source
                            } else {
                                source - self.offset + offset
                            }
                        });
                        Ray::new(intervals, after.material, after.live_check)
                    })
                };
                changes.push((*index, ray.clone()));
                continue;
            }
            let mut intervals: Vec<_> =
                input.intervals.filtered(|source| source != UNCUT).collect();
            let mut live = None::<Range>;
            let mut live_count = 0;
            intervals.extend(after.intervals.iter().filter_map(|run| {
                if run.source == UNCUT {
                    live = Some(run.range);
                    live_count += 1;
                    Some(run)
                } else {
                    (run.source >= self.offset).then_some(Interval {
                        range: run.range,
                        source: run.source - self.offset + offset,
                    })
                }
            }));
            // The solver's order: earlier removals, then the new runs, by
            // place, keeping ties in that order.
            intervals.sort_by(compare_intervals);
            let exact_envelope = live_count == 1
                && live.zip(after.material).is_some_and(|(live, bounds)| {
                    bounds.low == live.low && bounds.high == live.high
                });
            let live_check = LiveCheck::new(&intervals, live_count, exact_envelope);
            let mut ray = Ray::new(Archive::new(intervals, true), after.material, live_check);
            if let Some(existing) = shared.get(&ray) {
                ray = Ray::clone(existing);
            } else {
                shared.insert(ray.clone());
            }
            changes.push((*index, ray));
        }
    }
}

/// Whether two rays have the same envelope and live runs, the part of a ray
/// the solver reads.
fn same_live(a: &Ray, b: &Ray) -> bool {
    let bits = |range: Range| (range.low.to_bits(), range.high.to_bits());
    Arc::ptr_eq(&a.0, &b.0)
        || (a.material_key() == b.material_key()
            && live_runs(a).map(bits).eq(live_runs(b).map(bits)))
}

/// A ray's live runs in order, read through its live slots where it keeps
/// them rather than past its whole history of removals.
fn live_runs(ray: &Ray) -> impl Iterator<Item = Range> + '_ {
    let (envelope, slots, search) = match ray.live_check {
        // The one live run is the envelope.
        LiveCheck::Envelope => (ray.material, None, None),
        LiveCheck::Slots([first, middle, last]) => {
            // Fewer live runs repeat a slot.
            let mut slots = [Some(first), None, None];
            if middle != first {
                slots[1] = Some(middle);
            }
            if last != middle {
                slots[2] = Some(last);
            }
            (None, Some(slots), None)
        }
        LiveCheck::Search => (
            None,
            None,
            Some(ray.intervals.filtered(|source| source == UNCUT)),
        ),
    };
    envelope
        .into_iter()
        .chain(slots.into_iter().flatten().flatten().map(|slot| {
            ray.intervals
                .get(usize::from(slot))
                .expect("live slot")
                .range
        }))
        .chain(search.into_iter().flatten().map(|interval| interval.range))
}

/// Names the complete sweep list of one commit on one grid. `None` when a
/// sweep has no exact geometry key, and the commit is swept whole.
pub(super) fn sweeps_key(grid: Grid, sweeps: &[RecordedSweep]) -> Option<Key> {
    let mut hash = Sha256::new();
    hash.update(b"chipwise planning cut tiles 1");
    for value in grid.min.into_iter().chain(grid.max).chain(grid.pitch) {
        hash.update(value.to_bits().to_le_bytes());
    }
    for dim in grid.dims {
        hash.update((dim as u64).to_le_bytes());
    }
    hash.update((sweeps.len() as u64).to_le_bytes());
    for record in sweeps {
        record.sweep.hash_replay_geometry(&mut hash)?;
    }
    Some(hash.finalize().into())
}

/// The tile's rays in storage order.
fn tile_rays(grid: Grid, axis: usize, bin: usize, previous: &ReplayVec<Ray>) -> Vec<Ray> {
    let (u, v) = axes(axis);
    let ntu = grid.dims[u].div_ceil(TILE);
    let [a0, b0] = [bin % ntu * TILE, bin / ntu * TILE];
    let [a1, b1] = [(a0 + TILE).min(grid.dims[u]), (b0 + TILE).min(grid.dims[v])];
    (b0..b1)
        .flat_map(|b| (a0..a1).map(move |a| previous[a + b * grid.dims[u]].clone()))
        .collect()
}

/// Where to look a tile up: a hash of the commit, the tile and the live
/// material of its rays. A record found under it is compared in full.
fn tile_key(commit: &Key, axis: usize, bin: usize, tile: &[Ray]) -> u64 {
    let mut hash = ahash::RandomState::with_seeds(5, 6, 7, 8).build_hasher();
    hash.write(commit);
    hash.write_usize(axis);
    hash.write_usize(bin);
    // Uncut and fully cut rays are mostly shared: read each once.
    let mut last = None;
    let mut words = Vec::new();
    for ray in tile {
        if last != Some(Arc::as_ptr(&ray.0)) {
            last = Some(Arc::as_ptr(&ray.0));
            words.clear();
            match ray.material_key() {
                Some((low, high)) => words.extend([1, low, high]),
                None => words.push(0),
            }
            for range in live_runs(ray) {
                words.extend([range.low.to_bits(), range.high.to_bits()]);
            }
            words.push(2);
        }
        for &word in &words {
            hash.write_u64(word);
        }
    }
    hash.finish()
}

/// Every tile a sweep can reach: the solver bins a sweep in these tiles or
/// fewer.
fn reached_bins(grid: Grid, axis: usize, sweeps: &[RecordedSweep]) -> Vec<usize> {
    let (u, v) = axes(axis);
    let ntu = grid.dims[u].div_ceil(TILE);
    let ntv = grid.dims[v].div_ceil(TILE);
    let mut reached = vec![false; ntu * ntv];
    for record in sweeps {
        let min = grid.coord_index(record.sweep.min);
        let max = grid.coord_index(record.sweep.max);
        for b in min[v] / TILE..=max[v] / TILE {
            let row = &mut reached[b * ntu..(b + 1) * ntu];
            row[min[u] / TILE..=max[u] / TILE].fill(true);
        }
    }
    reached
        .into_iter()
        .enumerate()
        .filter_map(|(bin, reached)| reached.then_some(bin))
        .collect()
}

/// [super::sparse::changed_rays], taking the tiles kept in `tiles` and
/// sweeping only the others.
pub(super) fn changed_rays(
    tiles: &CutTiles,
    commit: &Key,
    grid: Grid,
    axis: usize,
    previous: &ReplayVec<Ray>,
    sweeps: &[RecordedSweep],
    offset: u32,
) -> Result<Vec<(usize, Ray)>, String> {
    let (u, v) = axes(axis);
    let ntu = grid.dims[u].div_ceil(TILE);
    let bin_of = |index: usize| {
        let (a, b) = (index % grid.dims[u], index / grid.dims[u]);
        a / TILE + b / TILE * ntu
    };
    let found: Vec<_> = reached_bins(grid, axis, sweeps)
        .into_par_iter()
        .map(|bin| {
            let tile = tile_rays(grid, axis, bin, previous);
            let key = tile_key(commit, axis, bin, &tile);
            let cut = tiles
                .get(&key)
                .filter(|cut| cut.matches(commit, axis, bin, &tile));
            (bin, key, cut, tile)
        })
        .collect();
    let hits = found.iter().filter(|(_, _, cut, _)| cut.is_some()).count();
    tiles.hits.fetch_add(hits as u64, Ordering::Relaxed);
    tiles
        .misses
        .fetch_add((found.len() - hits) as u64, Ordering::Relaxed);
    let reused: Vec<_> = found
        .iter()
        .filter_map(|(_, _, cut, _)| cut.clone())
        .collect();
    let mut changes = Vec::new();
    if hits < found.len() {
        let mut skip = Vec::new();
        if hits > 0 {
            skip.resize(ntu * grid.dims[v].div_ceil(TILE), false);
            for cut in &reused {
                skip[cut.bin] = true;
            }
        }
        let swept = sparse::changed_rays(grid, axis, previous, sweeps, offset, &skip)?;
        let mut by_bin = HashMap::<usize, Vec<(usize, Ray)>>::new();
        for (index, ray) in &swept {
            by_bin
                .entry(bin_of(*index))
                .or_default()
                .push((*index, ray.clone()));
        }
        let recorded = found
            .into_iter()
            .filter(|(_, _, cut, _)| cut.is_none())
            .map(|(bin, key, _, inputs)| {
                let cut = TileCut {
                    commit: *commit,
                    axis,
                    bin,
                    offset,
                    inputs,
                    changes: by_bin.remove(&bin).unwrap_or_default(),
                };
                (key, cut)
            })
            .collect();
        tiles.insert(recorded);
        changes = swept;
    }
    let rebuilt: Vec<_> = reused
        .par_iter()
        .map(|cut| {
            let mut rays = Vec::with_capacity(cut.changes.len());
            cut.rebuild(grid, previous, offset, &mut rays);
            rays
        })
        .collect();
    changes.extend(rebuilt.into_iter().flatten());
    changes.sort_unstable_by_key(|(index, _)| *index);
    if hits > 0 && tiles.verify.load(Ordering::Relaxed) {
        let fresh = sparse::changed_rays(grid, axis, previous, sweeps, offset, &[])?;
        assert!(
            fresh.len() == changes.len()
                && fresh
                    .iter()
                    .zip(&changes)
                    .all(|((i, a), (j, b))| i == j && a == b),
            "a planning cut reused by tile differs from a fresh sweep"
        );
    }
    Ok(changes)
}

#[cfg(test)]
mod tests;
