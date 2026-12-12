//! Immutable derived tiles. A successor can share a lazy slot if every input
//! to that tile is unchanged. Either snapshot can initialize such a slot
//! concurrently; both would compute the same bits from their own rays.

use super::*;

pub(super) const COLUMN_SIDE: usize = 16;
// Part of the existing material fingerprint format. Changing the chunk
// boundaries would change the hash even on an identical, uncut grid.
const HASH_RAYS: usize = 4096;

/// Lazily built tiles of a derived view. Successors share slots whose complete
/// dependency set is unchanged, including slots first filled after the fork.
pub struct TileStore<T> {
    slots: Vec<Arc<OnceLock<T>>>,
}

impl<T> TileStore<T> {
    pub fn new(count: usize) -> Self {
        Self {
            slots: (0..count).map(|_| Arc::default()).collect(),
        }
    }

    pub fn successor(&self, dirty: impl Fn(usize) -> bool) -> Self {
        Self {
            slots: self
                .slots
                .iter()
                .enumerate()
                .map(|(i, slot)| {
                    if dirty(i) {
                        Arc::default()
                    } else {
                        slot.clone()
                    }
                })
                .collect(),
        }
    }

    pub fn get(&self, index: usize) -> Option<&T> {
        self.slots[index].get()
    }

    /// The slot itself, for whoever outlives this store.
    pub fn slot(&self, index: usize) -> Arc<OnceLock<T>> {
        self.slots[index].clone()
    }

    pub fn get_or_init(&self, index: usize, init: impl FnOnce() -> T) -> &T {
        self.slots[index].get_or_init(init)
    }
}

struct Projection {
    // This projection's axial rays occupy rectangles in its own plane.
    direct: Vec<bool>,
    width: usize,
    // A change to a perpendicular ray affects a stripe of columns.
    u_stripes: Vec<bool>,
    v_stripes: Vec<bool>,
}

impl Projection {
    fn new(grid: Grid, axis: usize) -> Self {
        let (u, v) = axes(axis);
        let width = grid.dims[u].div_ceil(COLUMN_SIDE);
        let height = grid.dims[v].div_ceil(COLUMN_SIDE);
        Self {
            direct: vec![false; width * height],
            width,
            u_stripes: vec![false; width],
            v_stripes: vec![false; height],
        }
    }
}

/// Conservative changed ray projections for the commit that produced them.
pub struct RayChanges {
    grid: Grid,
    chunks: [Vec<bool>; 3],
    columns: [Option<Projection>; 3],
    pub(super) mesh_layers: Vec<bool>,
}

impl RayChanges {
    pub(super) fn between(
        previous: &SweptStock,
        rays: &[ReplayVec<Ray>; 3],
        hash: bool,
        columns: [bool; 3],
        mesh: bool,
    ) -> Self {
        let grid = previous.grid;
        let mut changes = Self {
            grid,
            chunks: std::array::from_fn(|axis| {
                if hash {
                    vec![false; rays[axis].len().div_ceil(HASH_RAYS)]
                } else {
                    Vec::new()
                }
            }),
            columns: std::array::from_fn(|axis| columns[axis].then(|| Projection::new(grid, axis))),
            mesh_layers: if mesh {
                vec![false; grid.dims[2] + 1]
            } else {
                Vec::new()
            },
        };
        for axis in 0..3 {
            let (u, v) = axes(axis);
            rays[axis].visit_changed(
                &previous.rays[axis],
                |a, b| Arc::ptr_eq(&a.0, &b.0),
                |index, before, after| {
                    if hash {
                        changes.chunks[axis][index / HASH_RAYS] = true;
                    }
                    let tu = (index % grid.dims[u]) / COLUMN_SIDE;
                    let tv = (index / grid.dims[u]) / COLUMN_SIDE;
                    if let Some(p) = &mut changes.columns[axis] {
                        p.direct[tu + p.width * tv] = true;
                    }
                    // Axes are cyclic: projection u uses transverse (v, axis),
                    // projection v uses (axis, u).
                    if let Some(p) = &mut changes.columns[u] {
                        p.u_stripes[tv] = true;
                    }
                    if let Some(p) = &mut changes.columns[v] {
                        p.v_stripes[tu] = true;
                    }
                    if mesh {
                        boundary::mark_mesh_layers(
                            &mut changes.mesh_layers,
                            grid,
                            axis,
                            index,
                            before,
                            after,
                        );
                    }
                },
            );
        }
        changes
    }

    /// Could the three projected ray families through this closed region
    /// differ? Infinite axial limits describe a whole column read.
    pub fn intersects(&self, low: Point, high: Point) -> bool {
        let grid = self.grid;
        if (0..3).any(|i| low[i].is_nan() || high[i].is_nan() || low[i] > high[i]) {
            return true;
        }
        if (0..3).any(|i| high[i] < grid.min[i] || low[i] >= grid.max[i]) {
            return false;
        }
        let first = grid.coord_index(low).map(|i| i / COLUMN_SIDE);
        let last = grid.coord_index(high).map(|i| i / COLUMN_SIDE);
        (0..3).any(|axis| {
            let (u, v) = axes(axis);
            self.columns[axis].as_ref().is_none_or(|p| {
                (first[v]..=last[v]).any(|row| {
                    p.direct[row * p.width + first[u]..=row * p.width + last[u]].contains(&true)
                })
            })
        })
    }

    pub(super) fn column_tile_dirty(&self, axis: usize, tu: usize, tv: usize) -> bool {
        let p = self.columns[axis].as_ref().expect("inherited projection");
        p.direct[tu + p.width * tv] || p.u_stripes[tu] || p.v_stripes[tv]
    }
}

pub(super) struct MaterialChunks([TileStore<[u8; 32]>; 3]);

impl MaterialChunks {
    pub(super) fn new(sim: &SweptStock) -> Self {
        Self(std::array::from_fn(|axis| {
            TileStore::new(sim.rays[axis].len().div_ceil(HASH_RAYS))
        }))
    }

    pub(super) fn successor(&self, changes: &RayChanges) -> Self {
        Self(std::array::from_fn(|axis| {
            self.0[axis].successor(|i| changes.chunks[axis][i])
        }))
    }

    pub(super) fn finish(&self, sim: &SweptStock, mut root: Sha256) -> [u8; 32] {
        // Queue only missing leaves across all three axes. The ordered root
        // reduction also includes the short final chunk of each axis.
        let missing: Vec<_> = self
            .0
            .iter()
            .enumerate()
            .flat_map(|(axis, chunks)| {
                chunks
                    .slots
                    .iter()
                    .enumerate()
                    .filter_map(move |(i, slot)| slot.get().is_none().then_some((axis, i)))
            })
            .collect();
        missing.par_iter().for_each(|&(axis, i)| {
            self.0[axis].get_or_init(i, || {
                let mut hash = Sha256::new();
                let rays = &sim.rays[axis];
                for index in i * HASH_RAYS..((i + 1) * HASH_RAYS).min(rays.len()) {
                    hash_ray(&mut hash, &rays[index]);
                }
                hash.finalize().into()
            });
        });
        for chunks in &self.0 {
            for slot in &chunks.slots {
                root.update(slot.get().expect("all chunks hashed"));
            }
        }
        root.finalize().into()
    }
}

#[cfg(test)]
mod tests;
