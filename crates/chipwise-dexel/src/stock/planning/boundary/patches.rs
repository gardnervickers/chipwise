//! Patches on the native lattice. Fixed consecutive Z layers preserve the
//! contourer's first-encounter order. Each slab includes the sample plane
//! shared with its neighbour. The compressed and coarse lattices have
//! different coordinates and budgets and are rebuilt on their own grids.
use super::super::tiles::TileStore;
use super::{Grid, MAX_TRIANGLES, Ray, StockMesh, SweptStock, UNCUT, contour, sampled_classes};
use contour::ContourError;
use rayon::prelude::*;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicUsize, Ordering},
};

const LAYERS_PER_PATCH: usize = 4;

/// The classifier at a native sample reads the three rays through it. An X
/// or Y ray has one fixed Z. A Z ray can affect several Z planes; compare
/// the three states (absent, removed, uncut) at their exact native centres.
pub(in crate::stock::planning) fn mark_mesh_layers(
    dirty: &mut [bool],
    grid: Grid,
    axis: usize,
    ray: usize,
    before: &Ray,
    after: &Ray,
) {
    if axis != 2 {
        let z = if axis == 0 {
            ray / grid.dims[1]
        } else {
            ray % grid.dims[2]
        };
        dirty[z..=z + 1].fill(true);
        return;
    }
    for z in 0..grid.dims[2] {
        if dirty[z] && dirty[z + 1] {
            continue;
        }
        let centre = grid.coordinate(2, z);
        let vote = |ray: &Ray| ray.at(centre).map(|source| source == UNCUT);
        if vote(before) != vote(after) {
            dirty[z..=z + 1].fill(true);
        }
    }
}

/// Limit the retained geometry across every descendant of one blank, including
/// branches created before anyone requested the first mesh. Passing the limit
/// only declines storage; the native contour was already built and joined.
pub(in crate::stock::planning) struct PatchBudget {
    limit: usize,
    used: AtomicUsize,
}

impl Default for PatchBudget {
    fn default() -> Self {
        Self {
            limit: 64 * 1024 * 1024,
            used: AtomicUsize::new(0),
        }
    }
}

impl PatchBudget {
    fn retain(self: &Arc<Self>, slab: contour::Slab) -> Option<RetainedSlab> {
        let bytes = slab.private_bytes() + size_of::<RetainedSlab>();
        self.used
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                used.checked_add(bytes).filter(|&total| total <= self.limit)
            })
            .ok()?;
        Some(RetainedSlab {
            slab,
            bytes,
            budget: self.clone(),
        })
    }
}

struct RetainedSlab {
    slab: contour::Slab,
    bytes: usize,
    budget: Arc<PatchBudget>,
}

impl Drop for RetainedSlab {
    fn drop(&mut self) {
        self.budget.used.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

pub(in crate::stock::planning) struct NativePatches {
    slabs: TileStore<RetainedSlab>,
    // A completed mesh attempt already counted every native triangle
    // or exhausted the limit. Keep that fact even if no slab was kept.
    meshed: OnceLock<Option<usize>>,
}

impl NativePatches {
    pub(super) fn new(grid: Grid) -> Self {
        Self {
            meshed: OnceLock::new(),
            slabs: TileStore::new((grid.dims[2] + 1).div_ceil(LAYERS_PER_PATCH)),
        }
    }

    pub(in crate::stock::planning) fn successor(&self, dirty_layers: &[bool]) -> Self {
        Self {
            meshed: OnceLock::new(),
            slabs: self.slabs.successor(|index| {
                let start = index * LAYERS_PER_PATCH;
                dirty_layers[start..(start + LAYERS_PER_PATCH).min(dirty_layers.len())]
                    .contains(&true)
            }),
        }
    }

    pub(in crate::stock::planning) fn has_retained(&self, grid: Grid) -> bool {
        (0..(grid.dims[2] + 1).div_ceil(LAYERS_PER_PATCH)).any(|i| self.slabs.get(i).is_some())
    }

    #[cfg(test)]
    pub(super) fn shared_patches(&self, other: &Self, grid: Grid) -> usize {
        let count = (grid.dims[2] + 1).div_ceil(LAYERS_PER_PATCH);
        (0..count)
            .filter(|&i| {
                self.slabs
                    .get(i)
                    .zip(other.slabs.get(i))
                    .is_some_and(|(a, b)| std::ptr::eq(a, b))
            })
            .count()
    }

    #[cfg(test)]
    fn mesh(&self, sim: &SweptStock, budget: &Arc<PatchBudget>) -> Option<StockMesh> {
        self.mesh_until(sim, budget, &|| false).ok()
    }

    pub(super) fn mesh_until(
        &self,
        sim: &SweptStock,
        budget: &Arc<PatchBudget>,
        stopped: &(impl Fn() -> bool + Sync),
    ) -> Result<StockMesh, ContourError> {
        let attempt = self.contour_missing(sim, stopped);
        // A stopped run says nothing about the triangle budget.
        if stopped() || matches!(attempt, Err(ContourError::Stopped)) {
            return Err(ContourError::Stopped);
        }
        let _ = self
            .meshed
            .set(attempt.as_ref().ok().map(|(_, count)| *count));
        let fresh = attempt?.0;
        let slabs = fresh.iter().enumerate().map(|(index, slab)| {
            slab.as_ref()
                .or_else(|| self.slabs.get(index).map(|cached| &cached.slab))
                .expect("each missing slab was built")
        });
        let mesh =
            contour::join(sim.grid, slabs.collect(), MAX_TRIANGLES).ok_or(ContourError::Budget)?;
        self.publish(fresh, budget);
        Ok(mesh)
    }

    /// The uninterrupted triangle count, or `None` when over budget,
    /// without joining the slabs. Missing slabs are kept as [Self::mesh_until]
    /// keeps them, so a later mesh only joins.
    pub(super) fn triangles(&self, sim: &SweptStock, budget: &Arc<PatchBudget>) -> Option<usize> {
        if let Some(count) = self.meshed.get() {
            return *count;
        }
        let (fresh, triangles) = self.contour_missing(sim, &|| false).ok()?;
        self.publish(fresh, budget);
        Some(triangles)
    }

    /// Publish only after the complete native contour fits its budget.
    fn publish(&self, fresh: Vec<Option<contour::Slab>>, budget: &Arc<PatchBudget>) {
        for (index, slab) in fresh.into_iter().enumerate() {
            if let Some(slab) = slab.and_then(|slab| budget.retain(slab)) {
                self.slabs.get_or_init(index, || slab);
            }
        }
    }

    /// The slabs not yet kept, and the triangles of every slab. Budget failure when
    /// they exceed the budget that [contour::join] applies to the same sum.
    fn contour_missing(
        &self,
        sim: &SweptStock,
        stopped: &(impl Fn() -> bool + Sync),
    ) -> Result<(Vec<Option<contour::Slab>>, usize), ContourError> {
        let grid = sim.grid;
        let [nx, ny, nz] = grid.dims;
        let layers = nz + 1;
        let count = layers.div_ceil(LAYERS_PER_PATCH);
        let mut fresh: Vec<Option<contour::Slab>> = (0..count).map(|_| None).collect();
        // Sample each contiguous run of missing patches once, in parallel.
        // An empty plane closes each end of the native grid. The contourer
        // supplies that exterior itself; sample only interior neighbours.
        // The native grid can contain hundreds of slabs. Stop retaining
        // temporary geometry as soon as its sum exceeds the same limit used
        // by join, even if each individual slab fits.
        let remaining = AtomicUsize::new(MAX_TRIANGLES);
        let charge = |slab: &contour::Slab| {
            remaining
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                    left.checked_sub(slab.triangle_count())
                })
                .map_err(|_| ContourError::Budget)
        };
        let mut cursor = 0;
        while cursor < count {
            if stopped() {
                return Err(ContourError::Stopped);
            }
            if let Some(retained) = self.slabs.get(cursor) {
                charge(&retained.slab)?;
                cursor += 1;
                continue;
            }
            let begin = cursor;
            cursor += 1;
            while cursor < count && self.slabs.get(cursor).is_none() {
                cursor += 1;
            }
            let z0 = (begin * LAYERS_PER_PATCH).saturating_sub(1);
            let end = (cursor * LAYERS_PER_PATCH).min(nz);
            let sample = if z0 == 0 && end == nz {
                sampled_classes(sim, grid.dims, None)
            } else {
                let native = [(0..nx).collect(), (0..ny).collect(), (z0..end).collect()];
                sampled_classes(sim, [nx, ny, end - z0], Some(&native))
            };
            if stopped() {
                return Err(ContourError::Stopped);
            }
            let offset = z0 * nx * ny;
            // Reject a run that cannot fit before building its vertex maps.
            // Retain the normal per-slab charge for all runs that do fit.
            let range = begin * LAYERS_PER_PATCH..(cursor * LAYERS_PER_PATCH).min(layers);
            let available = remaining.load(Ordering::Relaxed);
            let class_at = |index: usize| sample[index - offset];
            if !contour::layers_fit(grid, &class_at, range, available) {
                return Err(ContourError::Budget);
            }
            fresh[begin..cursor]
                .par_iter_mut()
                .enumerate()
                .try_for_each(|(i, slot)| {
                    let start = (begin + i) * LAYERS_PER_PATCH;
                    let range = start..(start + LAYERS_PER_PATCH).min(layers);
                    let slab = contour::contour_layers_until(
                        grid,
                        &class_at,
                        stopped,
                        remaining.load(Ordering::Relaxed),
                        range,
                    )?;
                    charge(&slab)?;
                    *slot = Some(slab);
                    Ok(())
                })?;
        }
        Ok((fresh, MAX_TRIANGLES - remaining.into_inner()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupt_inside_a_slab_then_retry_against_fresh_geometry() {
        let stock = super::super::tests::sparse_box(16.0);
        let sim = &stock.stock;
        let patches = NativePatches::new(sim.grid);
        let budget = Arc::<PatchBudget>::default();
        // On a single worker the first two polls bracket sampling.
        // Interrupt on the second layer, after emitting the first.
        let calls = AtomicUsize::new(0);
        let result = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap()
            .install(|| {
                patches.mesh_until(sim, &budget, &|| calls.fetch_add(1, Ordering::Relaxed) == 3)
            });
        assert!(matches!(result, Err(ContourError::Stopped)));
        assert!(patches.meshed.get().is_none());
        assert_eq!(budget.used.load(Ordering::Relaxed), 0);
        let retry = patches.mesh(sim, &budget).unwrap();
        let fresh =
            super::super::sampled_contour(sim, sim.grid, None, super::super::MAX_VOXELS).unwrap();
        assert_eq!(retry, fresh);
        assert_eq!(patches.triangles(sim, &budget), Some(fresh.1.len()));
    }

    #[test]
    fn stop_after_budget_rejection_leaves_no_negative_result() {
        // The six faces alone exceed the native cap. Preflight rejects
        // them before any slab is built. Stop before publishing that fact.
        let stock = super::super::tests::sparse_box(210.0);
        let sim = &stock.stock;
        let patches = NativePatches::new(sim.grid);
        let budget = Arc::<PatchBudget>::default();
        let calls = AtomicUsize::new(0);
        let result =
            patches.mesh_until(sim, &budget, &|| calls.fetch_add(1, Ordering::Relaxed) >= 2);
        assert!(matches!(result, Err(ContourError::Stopped)));
        assert!(patches.meshed.get().is_none());
        assert!(matches!(
            patches.mesh_until(sim, &budget, &|| false),
            Err(ContourError::Budget)
        ));
        assert_eq!(patches.meshed.get(), Some(&None));
        assert_eq!(budget.used.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn patch_budget_releases_on_last_owner_and_keeps_mesh_exact_when_full() {
        let stock = super::super::tests::sparse_box(16.0);
        let sim = &stock.stock;
        let grid = sim.grid;
        let reference =
            super::super::sampled_contour(sim, grid, None, super::super::MAX_VOXELS).unwrap();
        let first_size = {
            let store = NativePatches::new(grid);
            store.mesh(sim, &Arc::default()).unwrap();
            store.slabs.get(0).unwrap().bytes
        };
        let budget = Arc::new(PatchBudget {
            limit: first_size,
            used: AtomicUsize::new(0),
        });
        let parent = NativePatches::new(grid);
        let verify = |patches: &NativePatches| {
            let mesh = patches.mesh(sim, &budget).unwrap();
            assert!(
                mesh.0
                    .iter()
                    .map(|p| p.map(f32::to_bits))
                    .eq(reference.0.iter().map(|p| p.map(f32::to_bits)))
            );
            assert_eq!(mesh.1, reference.1);
            assert_eq!(mesh.2, reference.2);
        };
        verify(&parent);
        assert!(parent.has_retained(grid));
        assert_eq!(budget.used.load(Ordering::Relaxed), first_size);
        let retained = parent.successor(&vec![false; grid.dims[2] + 1]);
        let waiting = parent.successor(&vec![true; grid.dims[2] + 1]);
        verify(&waiting);
        assert!(!waiting.has_retained(grid));
        assert_eq!(waiting.meshed.get(), Some(&Some(reference.1.len())));
        assert!(
            waiting
                .successor(&vec![false; grid.dims[2] + 1])
                .meshed
                .get()
                .is_none()
        );
        drop(parent);
        assert_eq!(budget.used.load(Ordering::Relaxed), first_size);
        drop(retained);
        assert_eq!(budget.used.load(Ordering::Relaxed), 0);
        // Even with space now available, a count after a mesh needs no
        // second contour, so no new slab enters the budget.
        assert_eq!(waiting.triangles(sim, &budget), Some(reference.1.len()));
        assert!(!waiting.has_retained(grid));
        verify(&waiting);
        assert!(waiting.has_retained(grid));
        drop(waiting);
        assert_eq!(budget.used.load(Ordering::Relaxed), 0);
    }
}
