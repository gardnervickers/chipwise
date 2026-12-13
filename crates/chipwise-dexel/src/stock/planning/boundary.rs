//! Contour the final stock without exceeding the planning memory budget.

use std::{
    ops::{Range, RangeInclusive},
    sync::atomic::{AtomicBool, Ordering},
};

use chipwise_geom::BoundaryBudget;
use rayon::prelude::*;

use super::{
    AIR, Grid, MAX_VOXELS, NEVER_CANCELED, Ray, STOCK, StockMesh, SweptStock, UNCUT, axes,
    mesh as contour,
};

mod patches;
pub(super) use patches::{NativePatches, PatchBudget, mark_mesh_layers};

const MAX_TRIANGLES: usize = 2_000_000;

/// `uncompressible` is set once this stock, or a snapshot it was cut from,
/// had too many changed slices to compress within the lattice budget.
/// Removed stock never becomes uncut again, so a later snapshot's changed
/// slices include an earlier one's, and it has too many as well.
pub(super) fn mesh_until(
    stock: &super::PlanningStock,
    stopped: &(impl Fn() -> bool + Sync),
) -> Option<Result<StockMesh, BoundaryBudget>> {
    let sim = &stock.stock;
    if let Some(rectangle) = retained_box(sim) {
        return Some(Ok(contour_box(sim.grid, rectangle)));
    }
    let result = if fits_lattice_budget(sim.grid.dims, MAX_VOXELS) {
        match stock
            .native_patches
            .get_or_init(|| NativePatches::new(sim.grid))
            .mesh_until(sim, &stock.native_patch_budget, stopped)
        {
            Ok(mesh) => Ok(mesh),
            Err(contour::ContourError::Stopped) => return None,
            Err(contour::ContourError::Budget) => Err(BoundaryBudget::Triangles {
                limit: MAX_TRIANGLES,
            }),
        }
    } else {
        sampled_contour(sim, sim.grid, None, MAX_VOXELS)
    };
    if stopped() {
        return None;
    }
    Some(with_fallback(
        sim,
        stock.box_blank,
        &stock.uncompressible,
        MAX_VOXELS,
        result,
    ))
}

/// The triangle count when [super::PlanningStock::mesh] produces the
/// native contour. Empty, faced box, compressed and coarse meshes and
/// failed builds have no native count. Follow [mesh_until] in order.
///
/// That contour is one pass through the cells in a fixed order. Each cell's
/// triangles, their vertex coordinates and their order are fixed by the
/// classes of its eight corner samples, and each sample's class by the three
/// rays through it. Two native contours therefore agree on the triangles
/// near equal rays, and in their relative order, wherever else they differ.
pub(super) fn native_triangles(stock: &super::PlanningStock) -> Option<usize> {
    let sim = &stock.stock;
    if stock.is_empty()
        || retained_box(sim).is_some()
        || !fits_lattice_budget(sim.grid.dims, MAX_VOXELS)
    {
        return None;
    }
    stock
        .native_patches
        .get_or_init(|| NativePatches::new(sim.grid))
        .triangles(sim, &stock.native_patch_budget)
        .filter(|&count| count > 0)
}

fn with_fallback(
    sim: &SweptStock,
    box_blank: bool,
    uncompressible: &AtomicBool,
    budget: usize,
    native_mesh: Result<StockMesh, BoundaryBudget>,
) -> Result<StockMesh, BoundaryBudget> {
    native_mesh
        .or_else(|error| {
            if !box_blank || uncompressible.load(Ordering::Relaxed) {
                return Err(error);
            }
            let retained = retained_samples(sim);
            let dims = retained.each_ref().map(Vec::len);
            if dims == sim.grid.dims || !fits_lattice_budget(dims, budget) {
                uncompressible.store(true, Ordering::Relaxed);
                return Err(error);
            }
            compressed_contour(sim, &retained, budget)
        })
        // A lattice that fits in memory can still generate too many triangles.
        // Retry either budget failure with the same conservative boundary. The
        // underlying stock and its machining sections keep their original pitch.
        .or_else(|_| coarse_bound(sim, MAX_TRIANGLES))
}

fn fits_lattice_budget(dims: [usize; 3], budget: usize) -> bool {
    dims.into_iter()
        .try_fold(1usize, usize::checked_mul)
        .is_some_and(|count| count <= budget)
}

// Match the outer midpoint arithmetic used by marching tetrahedra. The
// f32 export can move a boundary outside the original sampling grid.
pub(super) fn boundary_within_grid(sim: &SweptStock, box_blank: bool) -> bool {
    let grid = sim.grid;
    let within = |axis: usize, low: f64, high: f64| {
        f64::from(low as f32) >= grid.min[axis] && f64::from(high as f32) <= grid.max[axis]
    };
    if let Some(rectangle) = retained_box(sim) {
        return rectangle.iter().enumerate().all(|(axis, range)| {
            let first = grid.coordinate(axis, range.start);
            let pitch = grid.pitch[axis];
            within(
                axis,
                first - 0.5 * pitch,
                first + (range.len() as f64 - 0.5) * pitch,
            )
        });
    }
    let direct = |candidate: Grid| {
        (0..3).all(|axis| {
            let end = candidate.dims[axis];
            within(
                axis,
                0.5 * ((candidate.min[axis] - 0.5 * candidate.pitch[axis])
                    + candidate.coordinate(axis, 0)),
                0.5 * (candidate.coordinate(axis, end - 1) + candidate.coordinate(axis, end)),
            )
        })
    };
    let fits = fits_lattice_budget(grid.dims, MAX_VOXELS);
    if fits && !direct(grid) {
        return false;
    }
    if !box_blank {
        return fits && coarse_grids(grid).all(direct);
    }
    // Compressed contour retains the first and last centres even if all
    // intervening slices can be omitted.
    let compressed = (0..3).all(|axis| {
        let end = grid.dims[axis];
        within(
            axis,
            (grid.min[axis] - 0.5 * grid.pitch[axis]).midpoint(grid.coordinate(axis, 0)),
            grid.coordinate(axis, end - 1)
                .midpoint(grid.coordinate(axis, end)),
        )
    });
    compressed && coarse_grids(grid).all(direct)
}

fn sampled_contour(
    sim: &SweptStock,
    grid: Grid,
    retained: Option<&[Vec<usize>; 3]>,
    budget: usize,
) -> Result<StockMesh, BoundaryBudget> {
    // The general contour needs one dense byte per retained lattice point.
    // Cutting sweeps themselves only use the three ray grids.
    if !fits_lattice_budget(grid.dims, budget) {
        return Err(BoundaryBudget::LatticePoints { limit: budget });
    }
    let classes = sampled_classes(sim, grid.dims, retained);
    contour::contour_bounded(grid, &classes, &NEVER_CANCELED, MAX_TRIANGLES).ok_or(
        BoundaryBudget::Triangles {
            limit: MAX_TRIANGLES,
        },
    )
}

// Store two bits per centre on each ray: 0 outside the blank, 1 uncut,
// 2 removed. Plan clearance only needs the final majority vote, so rasterize
// each archived interval once and keep the original contour traversal.
const VOTES_PER_WORD: usize = u64::BITS as usize / 2;

fn sampled_classes(
    sim: &SweptStock,
    dims: [usize; 3],
    retained: Option<&[Vec<usize>; 3]>,
) -> Vec<u8> {
    let native = |axis: usize, index: usize| retained.map_or(index, |map| map[axis][index]);
    let strides = dims.map(|len| len.div_ceil(VOTES_PER_WORD));
    let mut votes: [Vec<u64>; 3] = std::array::from_fn(|axis| {
        let (u, v) = axes(axis);
        vec![0; dims[u] * dims[v] * strides[axis]]
    });
    for (axis, votes) in votes.iter_mut().enumerate() {
        let (u, v) = axes(axis);
        let centres: Vec<_> = (0..dims[axis])
            .map(|index| sim.grid.coordinate(axis, native(axis, index)))
            .collect();
        votes
            .par_chunks_mut(strides[axis])
            .enumerate()
            .for_each(|(index, words)| {
                let ray =
                    native(u, index % dims[u]) + sim.grid.dims[u] * native(v, index / dims[u]);
                fill_votes(&sim.rays[axis][ray], &centres, words);
            });
    }
    let vote = |axis: usize, ray: usize, cell: usize| {
        let word = votes[axis][ray * strides[axis] + cell / VOTES_PER_WORD];
        (word >> (2 * (cell % VOTES_PER_WORD))) & 3
    };
    let [nx, ny, nz] = dims;
    let mut classes = vec![AIR; nx * ny * nz];
    classes
        .par_chunks_mut(nx)
        .enumerate()
        .for_each(|(row, classes)| {
            let (y, z) = (row % ny, row / ny);
            for (x, class) in classes.iter_mut().enumerate() {
                let a = vote(0, y + ny * z, x);
                let b = vote(1, z + nz * x, y);
                let c = vote(2, x + nx * y, z);
                let present = (a != 0) as u8 + (b != 0) as u8 + (c != 0) as u8;
                let removed = (a + b + c - u64::from(present)) as u8;
                if present >= 2 && removed < 2 {
                    *class = STOCK;
                }
            }
        });
    classes
}

fn fill_votes(ray: &Ray, centres: &[f64], words: &mut [u64]) {
    let mut covered = 0;
    for interval in ray.intervals.iter() {
        // Ray::at chooses the earlier interval at a shared endpoint.
        let start = covered + centres[covered..].partition_point(|&p| p < interval.range.low);
        let end = start + centres[start..].partition_point(|&p| p <= interval.range.high);
        covered = end;
        if start == end {
            continue;
        }
        let pattern = if interval.source == UNCUT {
            0x5555_5555_5555_5555
        } else {
            0xaaaa_aaaa_aaaa_aaaa
        };
        let first = start / VOTES_PER_WORD;
        let last = (end - 1) / VOTES_PER_WORD;
        let from = u64::MAX << (2 * (start % VOTES_PER_WORD));
        let through = u64::MAX >> (2 * (VOTES_PER_WORD - 1 - (end - 1) % VOTES_PER_WORD));
        if first == last {
            words[first] |= pattern & from & through;
        } else {
            words[first] |= pattern & from;
            words[first + 1..last].fill(pattern);
            words[last] |= pattern & through;
        }
        if covered == centres.len() {
            break;
        }
    }
}

/// All native centres in a box slab remain stock if no ray votes for removal
/// anywhere on that slab. Retain every potentially changed slice, and the
/// two endpoints of each run of unchanged slices. The longitudinal interval
/// bounds are inclusive here so a tie between adjacent archives is harmless.
fn retained_samples(sim: &SweptStock) -> [Vec<usize>; 3] {
    let grid = sim.grid;
    let centres: [Vec<_>; 3] = std::array::from_fn(|axis| {
        (0..grid.dims[axis])
            .map(|index| grid.coordinate(axis, index))
            .collect()
    });
    // Counts add in any order, so the rays are scanned in parallel.
    let none = || -> [Vec<i64>; 3] { std::array::from_fn(|axis| vec![0; grid.dims[axis] + 1]) };
    let add = |mut sum: [Vec<i64>; 3], other: [Vec<i64>; 3]| {
        for (sum, other) in sum.iter_mut().zip(other) {
            for (sum, other) in sum.iter_mut().zip(other) {
                *sum += other;
            }
        }
        sum
    };
    let changes = (0..3)
        .into_par_iter()
        .flat_map(|axis| {
            (0..sim.rays[axis].len())
                .into_par_iter()
                .map(move |index| (axis, index))
        })
        .fold(none, |mut changes, (axis, index)| {
            let (u, v) = axes(axis);
            let ray = &sim.rays[axis][index];
            let mut changed = false;
            for removed in ray.intervals.iter().filter(|run| run.source != UNCUT) {
                let first = centres[axis].partition_point(|&p| p < removed.range.low);
                let end = centres[axis].partition_point(|&p| p <= removed.range.high);
                if first < end {
                    changes[axis][first] += 1;
                    changes[axis][end] -= 1;
                    changed = true;
                }
            }
            if changed {
                for (transverse, sample) in [(u, index % grid.dims[u]), (v, index / grid.dims[u])] {
                    changes[transverse][sample] += 1;
                    changes[transverse][sample + 1] -= 1;
                }
            }
            changes
        })
        .reduce(none, add);
    std::array::from_fn(|axis| {
        let active: Vec<_> = (0..grid.dims[axis])
            .scan(0, |count, i| {
                *count += changes[axis][i];
                Some(*count > 0)
            })
            .collect();
        (0..active.len())
            .filter(|&i| {
                i == 0 || i + 1 == active.len() || active[i - 1] || active[i] || active[i + 1]
            })
            .collect()
    })
}

fn compressed_contour(
    sim: &SweptStock,
    retained: &[Vec<usize>; 3],
    budget: usize,
) -> Result<StockMesh, BoundaryBudget> {
    let dims = std::array::from_fn(|axis| retained[axis].len());
    let compact = Grid {
        min: [0.0; 3],
        max: dims.map(|n| n as f64),
        dims,
        pitch: [1.0; 3],
    };
    let (mut vertices, triangles, colors) = sampled_contour(sim, compact, Some(retained), budget)?;

    // A stretched cell spans identical stock slices along its changed axis.
    // Projecting its tetrahedra onto either end gives the same triangulation
    // at every intervening native slice, so the local contour is an extrusion.
    // Adjacent retained centres and the outer air layer keep their native pitch.
    let grid = sim.grid;
    let coordinates: [Vec<_>; 3] = std::array::from_fn(|axis| {
        std::iter::once(grid.min[axis] - 0.5 * grid.pitch[axis])
            .chain(retained[axis].iter().map(|&i| grid.coordinate(axis, i)))
            .chain(std::iter::once(grid.coordinate(axis, grid.dims[axis])))
            .collect()
    });
    for vertex in &mut vertices {
        for (axis, q) in vertex.iter_mut().enumerate() {
            let padded = f64::from(*q) + 0.5;
            let start = padded as usize;
            let a = coordinates[axis][start];
            let value = if padded == start as f64 {
                a
            } else {
                a.midpoint(coordinates[axis][start + 1])
            };
            *q = value as f32;
        }
    }
    Ok((vertices, triangles, colors))
}

/// Clearance needs an outer bound of the stock, not its exact boundary.
/// Contour a coarser lattice whose samples are stock when uncut material on
/// any native ray lies within one coarse pitch plus one native pitch of
/// them. Every corner of a coarse cell that holds native stock, or the half
/// native cell around it, is then stock, so the mesh encloses the native
/// contour. Coarsen further if the triangle budget is exceeded.
fn coarse_bound(sim: &SweptStock, triangle_limit: usize) -> Result<StockMesh, BoundaryBudget> {
    for coarse in coarse_grids(sim.grid) {
        let classes = coarse_classes(sim, coarse);
        if let Some(mesh) =
            contour::contour_bounded(coarse, &classes, &NEVER_CANCELED, triangle_limit)
        {
            return Ok(mesh);
        }
    }
    Err(BoundaryBudget::Triangles {
        limit: triangle_limit,
    })
}

fn coarse_grids(native: Grid) -> impl Iterator<Item = Grid> {
    let coarse_dims = move |factor: usize| native.dims.map(|n| n.div_ceil(factor));
    let mut factor = 2;
    while !fits_lattice_budget(coarse_dims(factor), MAX_VOXELS) {
        factor += 1;
    }
    (factor..factor + 8).map(move |factor| {
        let dims = coarse_dims(factor);
        let pitch = std::array::from_fn(|i| (native.max[i] - native.min[i]) / dims[i] as f64);
        Grid {
            min: native.min,
            max: native.max,
            dims,
            pitch,
        }
    })
}

fn coarse_classes(sim: &SweptStock, coarse: Grid) -> Vec<u8> {
    let native = sim.grid;
    let reach: [f64; 3] = std::array::from_fn(|i| coarse.pitch[i] + native.pitch[i]);
    let strides = coarse.dims.map(|n| n.div_ceil(64));
    let transverse_ranges: [Vec<Option<RangeInclusive<usize>>>; 3] = std::array::from_fn(|axis| {
        (0..coarse.dims[axis])
            .map(|index| {
                let centre = coarse.coordinate(axis, index);
                let low = ((centre - reach[axis] - native.min[axis]) / native.pitch[axis] - 0.5)
                    .ceil()
                    .max(0.0) as usize;
                let high = ((centre + reach[axis] - native.min[axis]) / native.pitch[axis] - 0.5)
                    .floor()
                    .min((native.dims[axis] - 1) as f64);
                (high >= 0.0 && high as usize >= low).then(|| low..=high as usize)
            })
            .collect()
    });
    // For each axis: per native ray, the coarse samples along the ray that
    // lie within reach of uncut material. Then OR native rays into each
    // coarse transverse sample within reach.
    let per_axis: [Vec<u64>; 3] = std::array::from_fn(|axis| {
        let (u, v) = axes(axis);
        let along = coarse.dims[axis];
        let stride = strides[axis];
        let mut rays = vec![0; sim.rays[axis].len() * stride];
        rays.par_chunks_mut(stride)
            .zip(0..sim.rays[axis].len())
            .for_each(|(bits, index)| {
                let ray = &sim.rays[axis][index];
                for interval in ray.intervals.iter().filter(|i| i.source == UNCUT) {
                    let low = interval.range.low - reach[axis];
                    let high = interval.range.high + reach[axis];
                    let first = ((low - coarse.min[axis]) / coarse.pitch[axis] - 0.5)
                        .ceil()
                        .max(0.0) as usize;
                    let last = ((high - coarse.min[axis]) / coarse.pitch[axis] - 0.5)
                        .floor()
                        .min((along - 1) as f64);
                    if last < 0.0 || first > last as usize {
                        continue;
                    }
                    set_span(bits, first, last as usize);
                }
            });
        let mut projected = vec![0; coarse.dims[u] * coarse.dims[v] * stride];
        projected
            .par_chunks_mut(stride)
            .enumerate()
            .for_each(|(transverse, bits)| {
                let (a, b) = (transverse % coarse.dims[u], transverse / coarse.dims[u]);
                if let (Some(us), Some(vs)) = (&transverse_ranges[u][a], &transverse_ranges[v][b]) {
                    for nv in vs.clone() {
                        for nu in us.clone() {
                            let start = (nu + native.dims[u] * nv) * stride;
                            for (word, ray) in bits.iter_mut().zip(&rays[start..start + stride]) {
                                *word |= ray;
                            }
                        }
                    }
                }
            });
        projected
    });
    let vote = |axis: usize, ray: usize, cell: usize| {
        per_axis[axis][ray * strides[axis] + cell / 64] & (1 << (cell % 64)) != 0
    };
    let [nx, ny, nz] = coarse.dims;
    let mut classes = vec![AIR; coarse.count()];
    classes
        .par_chunks_mut(nx)
        .enumerate()
        .for_each(|(row, classes)| {
            let (y, z) = (row % ny, row / ny);
            for (x, class) in classes.iter_mut().enumerate() {
                if vote(0, row, x) || vote(1, z + nz * x, y) || vote(2, x + nx * y, z) {
                    *class = STOCK;
                }
            }
        });
    classes
}

/// Mark an inclusive range of samples on a coarse ray.
fn set_span(bits: &mut [u64], first: usize, last: usize) {
    let (start, end) = (first / 64, last / 64);
    let from = u64::MAX << (first % 64);
    let through = u64::MAX >> (63 - last % 64);
    if start == end {
        bits[start] |= from & through;
    } else {
        bits[start] |= from;
        bits[start + 1..end].fill(u64::MAX);
        bits[end] |= through;
    }
}

/// If all three ray grids agree on one cuboid of uncut sample centres, the
/// majority classifier is exactly that cuboid. Check the rays directly.
fn retained_box(sim: &SweptStock) -> Option<[Range<usize>; 3]> {
    let x = box_along(sim, 0)?;
    (box_along(sim, 1)? == x && box_along(sim, 2)? == x).then_some(x)
}

fn box_along(sim: &SweptStock, axis: usize) -> Option<[Range<usize>; 3]> {
    let grid = sim.grid;
    let (u, v) = axes(axis);
    let centres: Vec<_> = (0..grid.dims[axis])
        .map(|index| grid.coordinate(axis, index))
        .collect();
    let mut min = [usize::MAX; 3];
    let mut max = [0; 3];
    let mut live_rays = 0;
    for (index, ray) in sim.rays[axis].iter().enumerate() {
        let cells = uncut_centres(ray, &centres)?;
        if cells.is_empty() {
            continue;
        }
        if live_rays == 0 {
            min[axis] = cells.start;
            max[axis] = cells.end;
        } else if cells != (min[axis]..max[axis]) {
            return None;
        }
        live_rays += 1;
        for (transverse, sample) in [(u, index % grid.dims[u]), (v, index / grid.dims[u])] {
            min[transverse] = min[transverse].min(sample);
            max[transverse] = max[transverse].max(sample + 1);
        }
    }
    let filled = live_rays > 0 && live_rays == (max[u] - min[u]) * (max[v] - min[v]);
    filled.then(|| std::array::from_fn(|i| min[i]..max[i]))
}

/// A ray can be empty or have a single run of adjacent uncut centres.
fn uncut_centres(ray: &Ray, centres: &[f64]) -> Option<Range<usize>> {
    let mut run = 0..0;
    for interval in ray
        .intervals
        .iter()
        .filter(|interval| interval.source == UNCUT)
    {
        let low = interval.range.low;
        let first = if low < centres[0] {
            0
        } else {
            let include_low = ray.at(low) == Some(UNCUT);
            centres.partition_point(|&p| p < low || p == low && !include_low)
        };
        let high = interval.range.high;
        let end = if high >= centres[centres.len() - 1] {
            centres.len()
        } else {
            centres.partition_point(|&p| p <= high)
        };
        if first == end {
            continue;
        }
        if run.is_empty() {
            run.start = first;
        } else if run.end != first {
            return None;
        }
        run.end = end;
    }
    Some(run)
}

fn contour_box(grid: Grid, rectangle: [Range<usize>; 3]) -> StockMesh {
    // Use the original tetrahedra at each edge and corner. Interior runs
    // with equal sample values extrude that contour along the run direction,
    // so their length can be restored after meshing just the end samples.
    let dims = std::array::from_fn(|axis| rectangle[axis].len().min(2));
    let compact = Grid {
        min: [0.0; 3],
        max: dims.map(|n| n as f64),
        dims,
        pitch: [1.0; 3],
    };
    let solid = [STOCK; 8];
    let (mut vertices, triangles, colors) =
        contour::contour(compact, &solid[..compact.count()], &NEVER_CANCELED)
            .expect("the compact stock contour cannot be canceled");
    for vertex in &mut vertices {
        for (axis, q) in vertex.iter_mut().enumerate() {
            let q0 = f64::from(*q) - 0.5;
            let run = (rectangle[axis].len() - 1) as f64;
            let stretched = if q0 < 0.0 {
                q0
            } else if q0 > (dims[axis] - 1) as f64 {
                run + q0 - (dims[axis] - 1) as f64
            } else {
                q0 * run
            };
            let first = grid.coordinate(axis, rectangle[axis].start);
            *q = (first + stretched * grid.pitch[axis]) as f32;
        }
    }
    (vertices, triangles, colors)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mesh_within(
        sim: &SweptStock,
        box_blank: bool,
        uncompressible: &AtomicBool,
        budget: usize,
    ) -> Result<StockMesh, BoundaryBudget> {
        if let Some(rectangle) = retained_box(sim) {
            return Ok(contour_box(sim.grid, rectangle));
        }
        with_fallback(
            sim,
            box_blank,
            uncompressible,
            budget,
            sampled_contour(sim, sim.grid, None, budget),
        )
    }

    use crate::stock::{Archive, Interval, Material};
    use crate::stock::{
        PoseMove, Settings, StockShape,
        planning::{PlanningStock, ProfileSlab, SlabRadius, sweep},
    };
    use crate::{part::PartMesh, tool::Component};
    use chipwise_geom::array::{Pose, cross, norm, sub};
    use std::collections::BTreeMap;

    #[test]
    fn coarse_ray_masks_match_individual_sample_writes() {
        let spans = [(0, 0), (1, 63), (63, 65), (65, 64 * 3), (128, 140)];
        for (first, last) in spans {
            let mut words = [0; 4];
            let mut reference = [0; 4];
            set_span(&mut words, first, last);
            for index in first..=last {
                reference[index / 64] |= 1 << (index % 64);
            }
            assert_eq!(words, reference, "samples {first}..={last}");
        }
    }

    #[test]
    fn sampled_votes_match_ray_queries_at_shared_endpoints_and_word_boundaries() {
        let intervals = vec![
            Interval {
                range: super::super::Range::new(1.0, 8.0),
                source: 0,
            },
            Interval {
                range: super::super::Range::new(8.0, 32.0),
                source: UNCUT,
            },
            Interval {
                range: super::super::Range::new(32.0, 64.0),
                source: 1,
            },
            Interval {
                range: super::super::Range::new(64.0, 66.5),
                source: UNCUT,
            },
        ];
        let centres: Vec<_> = (0..69).map(f64::from).collect();
        for compact in [false, true] {
            let ray = Ray::new(
                Archive::new(intervals.clone(), compact),
                None,
                Default::default(),
            );
            let mut words = vec![0; centres.len().div_ceil(VOTES_PER_WORD)];
            fill_votes(&ray, &centres, &mut words);
            for (index, &coordinate) in centres.iter().enumerate() {
                let actual = (words[index / VOTES_PER_WORD] >> (2 * (index % VOTES_PER_WORD))) & 3;
                let expected = match ray.at(coordinate) {
                    None => 0,
                    Some(UNCUT) => 1,
                    Some(_) => 2,
                };
                assert_eq!(actual, expected, "sample {index}, compact {compact}");
            }
        }
    }

    #[test]
    fn faced_box_matches_the_contour_on_the_full_native_lattice() {
        let from = Pose {
            tip: [-4.0, 2.5, 1.3],
            axis: [0.0, 0.0, 1.0],
        };
        let to = Pose {
            tip: [10.0, 2.5, 1.3],
            ..from
        };
        let swept = sweep(
            &[PoseMove {
                from,
                to,
                rapid: false,
                tool: Some(1),
                op: Some(0),
                line: 1,
                t0: 0.0,
                t1: 1.0,
            }],
            StockShape::Box {
                min: [0.0; 3],
                max: [6.0, 5.0, 3.0],
            },
            &BTreeMap::from([(
                1,
                vec![ProfileSlab {
                    z: [0.0, 2.0],
                    radius: SlabRadius::Linear {
                        low: 3.0,
                        high: 3.0,
                    },
                    component: Component::Cutter,
                }],
            )]),
            Settings {
                spacing: Some(0.5),
                ..Settings::default()
            },
            None,
        )
        .unwrap();
        let sim = &swept.stock.stock;
        let grid = sim.grid;
        assert_eq!(retained_box(sim), Some([0..12, 0..10, 0..3]));
        let native: Vec<_> = (0..grid.count())
            .map(|i| {
                let q = grid.xyz(i);
                if matches!(sim.material(grid.point(q), q), Material::Stock) {
                    STOCK
                } else {
                    AIR
                }
            })
            .collect();
        let full = contour::contour(grid, &native, &NEVER_CANCELED).unwrap();
        let compact = swept.stock.mesh().unwrap();
        let area = |mesh: &StockMesh| {
            mesh.1
                .iter()
                .map(|triangle| {
                    let [a, b, c] = triangle.map(|i| mesh.0[i as usize].map(f64::from));
                    norm(cross(sub(b, a), sub(c, a))) * 0.5
                })
                .sum::<f64>()
        };
        assert!((area(&full) - area(&compact)).abs() < 1e-9);
        assert!(compact.1.len() < full.1.len() / 4);
        for axis in 0..3 {
            let extent = |mesh: &StockMesh| {
                mesh.0
                    .iter()
                    .map(|p| p[axis])
                    .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), q| {
                        (lo.min(q), hi.max(q))
                    })
            };
            assert_eq!(extent(&compact), extent(&full));
        }
        assert_eq!(compact.0.iter().map(|p| p[2]).fold(0.0, f32::max), 1.5);
    }

    /// The slices a single pass over the rays retains, for comparison.
    fn retained_in_one_pass(sim: &SweptStock) -> [Vec<usize>; 3] {
        let grid = sim.grid;
        let centres: [Vec<_>; 3] = std::array::from_fn(|axis| {
            (0..grid.dims[axis])
                .map(|index| grid.coordinate(axis, index))
                .collect()
        });
        let mut changes: [Vec<i64>; 3] = std::array::from_fn(|axis| vec![0; grid.dims[axis] + 1]);
        for (axis, rays) in sim.rays.iter().enumerate() {
            let (u, v) = axes(axis);
            for (index, ray) in rays.iter().enumerate() {
                let mut changed = false;
                for removed in ray.intervals.iter().filter(|run| run.source != UNCUT) {
                    let first = centres[axis].partition_point(|&p| p < removed.range.low);
                    let end = centres[axis].partition_point(|&p| p <= removed.range.high);
                    if first < end {
                        changes[axis][first] += 1;
                        changes[axis][end] -= 1;
                        changed = true;
                    }
                }
                if changed {
                    for (transverse, sample) in
                        [(u, index % grid.dims[u]), (v, index / grid.dims[u])]
                    {
                        changes[transverse][sample] += 1;
                        changes[transverse][sample + 1] -= 1;
                    }
                }
            }
        }
        std::array::from_fn(|axis| {
            let active: Vec<_> = (0..grid.dims[axis])
                .scan(0, |count, i| {
                    *count += changes[axis][i];
                    Some(*count > 0)
                })
                .collect();
            (0..active.len())
                .filter(|&i| {
                    i == 0 || i + 1 == active.len() || active[i - 1] || active[i] || active[i + 1]
                })
                .collect()
        })
    }

    /// [sparse_box] with a slot cut along X at a third of its height.
    fn slotted(stock: &PlanningStock, size: f64) -> PlanningStock {
        let pose = |x: f64| Pose {
            tip: [x, size / 2.0, size / 3.0],
            axis: [0.0, 0.0, 1.0],
        };
        let moves = [PoseMove {
            from: pose(-1.0),
            to: pose(size + 1.0),
            rapid: false,
            tool: Some(1),
            op: Some(1),
            line: 3,
            t0: 2.0,
            t1: 3.0,
        }];
        sweep(
            &moves,
            StockShape::Box {
                min: [0.; 3],
                max: [size; 3],
            },
            &BTreeMap::from([(
                1,
                vec![ProfileSlab {
                    z: [0.0, 2.0],
                    radius: SlabRadius::Linear {
                        low: 0.5,
                        high: 1.25,
                    },
                    component: Component::Cutter,
                }],
            )]),
            Settings {
                spacing: Some(1.0),
                ..Settings::default()
            },
            Some(stock),
        )
        .unwrap()
        .stock
    }

    #[test]
    fn a_stock_cut_from_one_too_changed_to_compress_is_meshed_without_trying() {
        let size = 16.0;
        let first = sparse_box(size);
        let second = slotted(&first, size);
        let count =
            |sim: &SweptStock| -> usize { retained_samples(sim).iter().map(Vec::len).product() };
        // Later cuts only add changed slices.
        let (before, after) = (count(&first.stock), count(&second.stock));
        assert!(before > 0 && after >= before, "{before} then {after}");
        let mut previous = retained_samples(&first.stock).into_iter();
        for (axis, later) in retained_samples(&second.stock).into_iter().enumerate() {
            let earlier = previous.next().unwrap();
            assert!(
                earlier.iter().all(|slice| later.contains(slice)),
                "axis {axis}: {earlier:?} then {later:?}"
            );
        }

        // A budget below the native lattice and the first stock's slices.
        let budget = before - 1;
        let fresh = || AtomicBool::new(false);
        let flag = fresh();
        let first_mesh = mesh_within(&first.stock, true, &flag, budget).unwrap();
        assert!(flag.load(Ordering::Relaxed), "too many slices to compress");
        assert_eq!(
            first_mesh,
            coarse_bound(&first.stock, MAX_TRIANGLES).unwrap()
        );
        // The flag skips the attempt and gives the mesh trying would give.
        let tried = mesh_within(&second.stock, true, &fresh(), budget).unwrap();
        let skipped = mesh_within(&second.stock, true, &flag, budget).unwrap();
        assert_eq!(skipped, tried);
        // A snapshot cut from a flagged one starts flagged.
        assert!(!first.uncompressible.load(Ordering::Relaxed));
        first.uncompressible.store(true, Ordering::Relaxed);
        assert!(slotted(&first, size).uncompressible.load(Ordering::Relaxed));
        // Within budget the compressed mesh is still made.
        let roomy = fresh();
        let compressed = mesh_within(&second.stock, true, &roomy, after).unwrap();
        assert!(!roomy.load(Ordering::Relaxed));
        assert_ne!(compressed, tried);
    }

    #[test]
    fn equal_box_material_selects_the_same_fallback_across_cut_orders_and_hints() {
        let size = 16.;
        let a = sparse_box(size);
        let b = drilled_box(size, [[size - 2.5, size - 3.5], [2.5, 3.5]]);
        assert_eq!(a.material_fingerprint(), b.material_fingerprint());
        let retained = retained_samples(&a.stock);
        let threshold: usize = retained.iter().map(Vec::len).product();
        assert!(threshold < a.stock.grid.count());
        let contour = |stock: &PlanningStock, budget| {
            mesh_within(&stock.stock, true, &stock.uncompressible, budget).unwrap()
        };
        // At the exact lattice limit both histories compress. One sample
        // below it only the first has learned to skip compression.
        let compact = contour(&a, threshold);
        assert_eq!(compact, contour(&b, threshold));
        assert_eq!(
            compact,
            compressed_contour(&a.stock, &retained, threshold).unwrap()
        );
        let coarse = contour(&a, threshold - 1);
        assert_ne!(compact, coarse);
        assert_eq!(coarse, coarse_bound(&a.stock, MAX_TRIANGLES).unwrap());
        assert!(a.uncompressible.load(Ordering::Relaxed));
        assert!(!b.uncompressible.load(Ordering::Relaxed));
        let left = slotted(&a, size);
        let right = slotted(&b, size);
        assert!(left.uncompressible.load(Ordering::Relaxed));
        assert!(!right.uncompressible.load(Ordering::Relaxed));
        assert_eq!(left.material_fingerprint(), right.material_fingerprint());
        assert_eq!(
            contour(&left, threshold - 1),
            contour(&right, threshold - 1)
        );
    }

    #[test]
    fn retained_slices_do_not_depend_on_the_order_rays_are_scanned() {
        for size in [9.0, 16.0, 23.0] {
            let sim = &sparse_box(size).stock;
            let retained = retained_samples(sim);
            assert_eq!(retained, retained_in_one_pass(sim));
            assert!(
                retained
                    .iter()
                    .any(|indices| indices.len() < sim.grid.dims[0])
            );
        }
    }

    #[test]
    fn sparse_box_compression_preserves_native_hole_and_box_boundaries() {
        let stock = sparse_box(16.0);
        let sim = &stock.stock;
        let retained = retained_samples(sim);
        assert!(retained.iter().all(|indices| indices.len() < 16));
        let reference: Vec<_> = (0..sim.grid.count())
            .map(|index| {
                let at = sim.grid.xyz(index);
                if matches!(sim.material(sim.grid.point(at), at), Material::Stock) {
                    STOCK
                } else {
                    AIR
                }
            })
            .collect();
        assert_eq!(sampled_classes(sim, sim.grid.dims, None), reference);
        let full = contour::contour(sim.grid, &reference, &NEVER_CANCELED).unwrap();
        assert_eq!(stock.mesh().unwrap(), full);
        let compact = compressed_contour(sim, &retained, MAX_VOXELS).unwrap();
        assert!(compact.1.len() < full.1.len() / 2);
        let full = part(full);
        let compact = part(compact);
        for x in [-0.2, 0.4, 2.5, 3.65, 5.7, 8.25, 13.5, 15.8, 16.3] {
            for y in [0.35, 3.5, 4.7, 8.2, 12.5, 16.4] {
                for z in [-0.2, 4.05, 13.13, 14.66, 15.75, 17.23] {
                    let a = full.signed_distance([x, y, z]);
                    let b = compact.signed_distance([x, y, z]);
                    assert!((a - b).abs() < 1e-6, "{x}, {y}, {z}: {a} vs {b}");
                }
            }
        }
    }

    #[test]
    fn oversized_box_with_sparse_holes_preserves_stock_boundary() {
        let stock = sparse_box(401.0);
        assert!(stock.stock.grid.count() > MAX_VOXELS);
        let mesh = stock.mesh().unwrap();
        assert!(mesh.1.len() < 10_000, "{} triangles", mesh.1.len());
        let contour = part(mesh);
        assert!(contour.signed_distance([2.5, 3.5, 400.5]) > 0.0);
        assert!(contour.signed_distance([398.5, 397.5, 400.5]) > 0.0);
        assert!(contour.signed_distance([2.5, 3.5, 397.5]) < 0.0);
        assert!(contour.signed_distance([200.5, 200.5, 400.5]) < 0.0);
        assert!(contour.signed_distance([200.5, 200.5, 401.5]) > 0.0);
    }

    #[test]
    fn the_native_triangle_count_is_given_only_for_the_native_contour() {
        let size = 16.0;
        let holes = sparse_box(size);
        // Counting keeps the slabs, so the mesh afterwards only joins them.
        let count = holes.native_boundary_triangles();
        assert!(
            holes
                .native_patches
                .get()
                .unwrap()
                .has_retained(holes.stock.grid)
        );
        let full = sampled_contour(&holes.stock, holes.stock.grid, None, MAX_VOXELS).unwrap();
        assert_eq!(count, Some(full.1.len()));
        assert_eq!(holes.mesh().unwrap(), full);
        // A cut successor shares untouched slabs and counts its own mesh.
        let slot = slotted(&holes, size);
        assert_eq!(
            slot.native_boundary_triangles(),
            Some(slot.mesh().unwrap().1.len())
        );
        // An uncut box is meshed as the faced box, not the native contour.
        let above = Pose {
            tip: [size / 2.0, size / 2.0, 3.0 * size],
            axis: [0.0, 0.0, 1.0],
        };
        let uncut = sweep(
            &[PoseMove {
                from: above,
                to: above,
                rapid: true,
                tool: Some(1),
                op: Some(0),
                line: 1,
                t0: 0.0,
                t1: 1.0,
            }],
            StockShape::Box {
                min: [0.; 3],
                max: [size; 3],
            },
            &BTreeMap::from([(
                1,
                vec![ProfileSlab {
                    z: [0.0, 2.0],
                    radius: SlabRadius::Linear {
                        low: 0.5,
                        high: 0.5,
                    },
                    component: Component::Cutter,
                }],
            )]),
            Settings {
                spacing: Some(1.0),
                ..Settings::default()
            },
            None,
        )
        .unwrap()
        .stock;
        assert!(retained_box(&uncut.stock).is_some());
        assert!(!uncut.mesh().unwrap().1.is_empty());
        assert_eq!(uncut.native_boundary_triangles(), None);
        // A store holding no slabs counts the same contour.
        let patches = NativePatches::new(holes.stock.grid);
        assert_eq!(patches.triangles(&holes.stock, &Default::default()), count);
    }

    pub(super) fn sparse_box(size: f64) -> PlanningStock {
        drilled_box(size, [[2.5, 3.5], [size - 2.5, size - 3.5]])
    }

    fn drilled_box(size: f64, holes: [[f64; 2]; 2]) -> PlanningStock {
        let moves = holes
            .into_iter()
            .enumerate()
            .map(|(index, [x, y])| PoseMove {
                from: Pose {
                    tip: [x, y, size + 1.0],
                    axis: [0.0, 0.0, 1.0],
                },
                to: Pose {
                    tip: [x, y, size - 2.5],
                    axis: [0.0, 0.0, 1.0],
                },
                rapid: false,
                tool: Some(1),
                op: Some(0),
                line: index + 1,
                t0: index as f64,
                t1: index as f64 + 1.0,
            })
            .collect::<Vec<_>>();
        sweep(
            &moves,
            StockShape::Box {
                min: [0.; 3],
                max: [size; 3],
            },
            &BTreeMap::from([(
                1,
                vec![ProfileSlab {
                    z: [0.0, 2.0],
                    radius: SlabRadius::Linear {
                        low: 0.5,
                        high: 1.25,
                    },
                    component: Component::Cutter,
                }],
            )]),
            Settings {
                spacing: Some(1.0),
                ..Settings::default()
            },
            None,
        )
        .unwrap()
        .stock
    }

    #[test]
    fn native_patches_match_rebuilt_mesh_after_dense_and_sparse_cuts() {
        let size = 16.0;
        let shape = StockShape::Box {
            min: [0.; 3],
            max: [size; 3],
        };
        let settings = Settings {
            spacing: Some(1.0),
            ..Default::default()
        };
        let slabs = BTreeMap::from([(
            1,
            vec![ProfileSlab {
                z: [0.0, 1.0],
                radius: SlabRadius::Linear {
                    low: 0.7,
                    high: 0.7,
                },
                component: Component::Cutter,
            }],
        )]);
        let check = |stock: &PlanningStock| {
            let fresh =
                mesh_within(&stock.stock, true, &AtomicBool::new(false), MAX_VOXELS).unwrap();
            let cached = stock.mesh().unwrap();
            assert!(
                cached
                    .0
                    .iter()
                    .map(|p| p.map(f32::to_bits))
                    .eq(fresh.0.iter().map(|p| p.map(f32::to_bits)))
            );
            assert_eq!(cached.1, fresh.1);
            assert_eq!(cached.2, fresh.2);
        };
        let root = sparse_box(size);
        check(&root);
        let mut state = 0x8ecb_1e37_u32;
        let mut successors = Vec::new();
        let mut shared_some = false;
        let mut replaced_some = false;
        for i in 0usize..12 {
            // Fork twice from the initial snapshot, then continue each branch.
            let parent = i.checked_sub(2).map_or(&root, |p| &successors[p]);
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let y = f64::from((state >> 8) % 14) + 0.5;
            let z = f64::from((state >> 16) % 12) + 0.5;
            let axis = if i % 3 == 0 {
                [0., 0.6, 0.8]
            } else {
                [0., 0., 1.]
            };
            let pose = |x| Pose {
                tip: [x, y, z],
                axis,
            };
            let motion = [PoseMove {
                from: pose(-1.0),
                to: pose(17.0),
                rapid: false,
                tool: Some(1),
                op: Some(i),
                line: i,
                t0: (2 + i) as f64,
                t1: (3 + i) as f64,
            }];
            let cut = if i % 3 == 0 {
                sweep(&motion, shape, &slabs, settings, Some(parent))
            } else {
                super::super::sweep_prepared_with_cutting_inset(
                    &motion,
                    shape,
                    &slabs,
                    settings,
                    parent,
                    Some(0.0),
                )
            }
            .unwrap()
            .stock;
            check(&cut);
            let shared = cut
                .native_patches
                .get()
                .unwrap()
                .shared_patches(parent.native_patches.get().unwrap(), cut.stock.grid);
            shared_some |= shared > 0;
            replaced_some |= cut
                .native_patches
                .get()
                .unwrap()
                .shared_patches(cut.native_patches.get().unwrap(), cut.stock.grid)
                > shared;
            successors.push(cut);
        }
        // The original and earlier branches are still queryable after descendants ran.
        check(&root);
        check(&successors[0]);
        assert!(shared_some && replaced_some);
    }

    fn part((positions, triangles, _): StockMesh) -> PartMesh {
        PartMesh::new(
            positions
                .into_iter()
                .map(|point| point.map(f64::from))
                .collect(),
            triangles,
        )
        .unwrap()
    }

    #[test]
    fn exhausted_stock_boundary_budgets_keep_the_limit_and_unit() {
        let stock = sparse_box(16.0);
        let native = &stock.stock;
        let lattice = sampled_contour(native, native.grid, None, 1).unwrap_err();
        assert_eq!(lattice, BoundaryBudget::LatticePoints { limit: 1 });
        assert_eq!((lattice.limit(), lattice.unit()), (1, "lattice_points"));

        let coarse = coarse_bound(native, 0).unwrap_err();
        assert_eq!(coarse, BoundaryBudget::Triangles { limit: 0 });
        assert_eq!((coarse.limit(), coarse.unit()), (0, "triangles"));
        assert!(!coarse_bound(native, MAX_TRIANGLES).unwrap().1.is_empty());
    }

    #[test]
    fn oversized_non_box_boundary_uses_a_coarse_outer_bound() {
        let swept = sweep(
            &[],
            StockShape::Cylinder {
                start: [0.0; 3],
                end: [401.0, 0.0, 0.0],
                radius: 200.5,
            },
            &BTreeMap::new(),
            Settings {
                spacing: Some(1.0),
                ..Settings::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(swept.stock.sampling_grid().dims, [401; 3]);
        let (vertices, triangles, _) = swept.stock.mesh().unwrap();
        assert!(!triangles.is_empty());
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for vertex in &vertices {
            for axis in 0..3 {
                min[axis] = min[axis].min(vertex[axis]);
                max[axis] = max[axis].max(vertex[axis]);
            }
        }
        // The bound covers the cylinder and stays within a few coarse cells of it.
        for (axis, (low, high)) in [(0.0, 401.0), (-200.5, 200.5), (-200.5, 200.5)]
            .into_iter()
            .enumerate()
        {
            assert!(f64::from(min[axis]) <= low + 0.5 && f64::from(max[axis]) >= high - 0.5);
            assert!(f64::from(min[axis]) >= low - 8.0 && f64::from(max[axis]) <= high + 8.0);
        }
    }

    #[test]
    fn coarse_classes_cover_every_cell_holding_native_stock() {
        let swept = sweep(
            &[],
            StockShape::Cylinder {
                start: [0.0; 3],
                end: [41.0, 0.0, 0.0],
                radius: 17.3,
            },
            &BTreeMap::new(),
            Settings {
                spacing: Some(1.0),
                ..Settings::default()
            },
            None,
        )
        .unwrap();
        let sim = &swept.stock.stock;
        let native = sim.grid;
        let factor = 3;
        let dims = native.dims.map(|n| n.div_ceil(factor));
        let coarse = Grid {
            min: native.min,
            max: native.max,
            dims,
            pitch: std::array::from_fn(|i| (native.max[i] - native.min[i]) / dims[i] as f64),
        };
        let classes = coarse_classes(sim, coarse);
        let mut checked = 0;
        for index in 0..native.count() {
            let xyz = native.xyz(index);
            let point = native.point(xyz);
            if !matches!(sim.material(point, xyz), Material::Stock) {
                continue;
            }
            checked += 1;
            // Every coarse sample within one coarse pitch is stock, so the
            // coarse cell around this native sample is inside the contour.
            let cell: [usize; 3] = std::array::from_fn(|i| {
                (((point[i] - coarse.min[i]) / coarse.pitch[i] - 0.5)
                    .floor()
                    .max(0.0) as usize)
                    .min(dims[i] - 1)
            });
            for corner in 0..8 {
                let at: [usize; 3] =
                    std::array::from_fn(|i| (cell[i] + (corner >> i & 1)).min(dims[i] - 1));
                assert_eq!(
                    classes[coarse.index(at)],
                    STOCK,
                    "native {xyz:?} corner {at:?}"
                );
            }
        }
        assert!(checked > 0);
    }
}
