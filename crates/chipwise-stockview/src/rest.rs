//! Voxel-centre connected components of stock beyond the target surface.
use crate::{MAX_CELLS, Region, Result, StockError, StockModel, nonnegative};

/// Coarsest review cell, in mm, that still resolves rest material for a
/// small finishing cutter.
const MAX_REVIEW_CELL_MM: f64 = 1.0;
use chipwise_dexel::part::{PartMesh, PartSurfaceIndex, SurfaceSeed};
use chipwise_geom::{Aabb3, FaceId, Point3, TriMesh, Vec3};
use rayon::prelude::*;
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RestRegion {
    pub bounds: Aabb3,
    pub volume_mm3: f64,
    pub max_thickness_mm: f64,
    pub mean_thickness_mm: f64,
    pub faces: Vec<FaceId>,
    /// Centre of a voxel with maximal thickness in this region.
    pub representative: Point3,
}

/// Sampled excess relative to the target. A zero estimate does not prove absence.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SampledRest {
    pub regions: Vec<RestRegion>,
    /// The review lattice, including reviews that classify no excess.
    pub grid: Option<ReviewGrid>,
}

/// On each axis, centre i is `stock_min + pitch_mm * (start + (i + 0.5) * stride)`.
/// A counted trailing group has the volume of a whole coarse voxel.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct ReviewGrid {
    pub stock_min: Point3,
    /// Lattice spacing before coarsening, in part-axis order.
    pub pitch_mm: [f64; 3],
    /// First native cell of the clipped range on each axis.
    pub start: [usize; 3],
    /// Number of native cells in a coarse cell on each axis.
    pub stride: usize,
    /// Number of coarse cells along each part axis.
    pub shape: [usize; 3],
}

impl SampledRest {
    pub fn volume_mm3(&self) -> f64 {
        self.regions.iter().map(|region| region.volume_mm3).sum()
    }

    /// Maximum unadjusted nearest-part distance among counted centres.
    pub fn max_thickness_mm(&self) -> f64 {
        self.regions
            .iter()
            .map(|region| region.max_thickness_mm)
            .fold(0.0, f64::max)
    }
}

#[derive(Clone, Copy, Default)]
struct Cell {
    thickness: f64,
    face: u32,
}

pub(crate) fn regions(
    model: &impl StockModel,
    part: &TriMesh,
    tolerance: f64,
) -> Result<Vec<RestRegion>> {
    regions_with::<true, _>(
        model,
        part,
        tolerance,
        None,
        MAX_CELLS,
        #[cfg(test)]
        false,
    )
    .map(|review| review.regions)
}

pub(crate) fn regions_in(
    model: &impl StockModel,
    part: &TriMesh,
    tolerance: f64,
    bounds: Aabb3,
) -> Result<SampledRest> {
    regions_with::<true, _>(
        model,
        part,
        tolerance,
        Some(bounds),
        MAX_CELLS,
        #[cfg(test)]
        false,
    )
}

fn regions_with<const OPTIMIZED: bool, M: StockModel>(
    model: &M,
    part: &TriMesh,
    tolerance: f64,
    clip: Option<Aabb3>,
    max_cells: usize,
    #[cfg(test)] report: bool,
) -> Result<SampledRest> {
    #[cfg(test)]
    let start_time = std::time::Instant::now();
    nonnegative(tolerance, "Rest tolerance must be finite and nonnegative")?;
    let part = PartMesh::with_face_ids(
        part.vertices().iter().map(|v| v.to_array()).collect(),
        part.triangles().to_vec(),
        part.face_of().iter().map(|id| id.0 as usize).collect(),
    )
    .map_err(StockError::Geometry)?;
    let bounds = model.bounds();
    let requested = model.pitch();
    let dims = model.native_dimensions().unwrap_or_else(|| {
        bounds
            .extent()
            .to_array()
            .map(|extent| ((extent / requested).ceil() as usize).max(1))
    });
    let pitch = bounds.extent() / Vec3::from_array(dims.map(|n| n as f64));
    let mut origin = [0; 3];
    let mut stop = dims;
    if let Some(clip) = clip {
        if !clip.min.is_finite() || !clip.max.is_finite() {
            return Err(StockError::InvalidInput(
                "Rest review bounds must be finite",
            ));
        }
        if !clip.intersects(&bounds) {
            return Ok(SampledRest {
                regions: Vec::new(),
                grid: None,
            });
        }
        // Keep the native lattice and include cells whose centre is in the box.
        for axis in 0..3 {
            let grid_index = |coord: f64| {
                (((coord - bounds.min[axis]) / pitch[axis] - 0.5_f64).ceil() as usize)
                    .min(dims[axis])
            };
            origin[axis] = grid_index(clip.min[axis]);
            stop[axis] = grid_index(clip.max[axis].next_up());
        }
    }
    let native: [usize; 3] = std::array::from_fn(|axis| stop[axis].saturating_sub(origin[axis]));
    // A large stock is reviewed on a coarser lattice of whole native cells,
    // each sampled at its centre, rather than refused. Rest material thinner
    // than a coarse cell can then be missed, so the lattice coarsens only
    // as far as it still resolves a small finishing cutter.
    let count = |stride: usize| {
        native
            .into_iter()
            .map(|n| n.div_ceil(stride))
            .try_fold(1usize, usize::checked_mul)
            .filter(|&n| n <= max_cells)
    };
    let stride = (1..=native.into_iter().max().unwrap_or(1).max(1))
        .find(|&stride| count(stride).is_some())
        .unwrap_or(usize::MAX);
    let cell = pitch * stride as f64;
    if stride == usize::MAX || cell.max_element() > MAX_REVIEW_CELL_MM {
        return Err(StockError::LimitExceeded(
            "This stock is too large to check for rest material in detail. Pick the faces or region to finish.",
        ));
    }
    let dims: [usize; 3] = native.map(|n| n.div_ceil(stride));
    let grid = Some(ReviewGrid {
        stock_min: bounds.min,
        pitch_mm: pitch.to_array(),
        start: origin,
        stride,
        shape: dims,
    });
    let n = dims.into_iter().product::<usize>();
    if n == 0 {
        return Ok(SampledRest {
            regions: Vec::new(),
            grid,
        });
    }
    let [nx, ny, nz] = dims;
    let point = |x: usize, y: usize, z: usize| {
        let centre = |origin: usize, i: usize| (origin + i * stride) as f64 + 0.5 * stride as f64;
        bounds.min
            + pitch
                * Vec3::new(
                    centre(origin[0], x),
                    centre(origin[1], y),
                    centre(origin[2], z),
                )
    };
    // Column-major internally so we can share one parity classification per
    // XY column. Scan and accumulate each component in a fixed order.
    let mut cells = vec![Cell::default(); n];
    let nearest = OPTIMIZED.then(|| PartSurfaceIndex::new(&part));
    #[cfg(test)]
    if report {
        println!("  preparation {:.3} s", start_time.elapsed().as_secs_f64());
    }
    #[cfg(test)]
    let phase_time = std::time::Instant::now();
    cells.par_chunks_mut(nz).enumerate().for_each_init(
        SurfaceSeed::default,
        |seed, (i, column)| {
            let [x, y] = [i % nx, i / nx];
            let sample = point(x, y, 0);
            let crossings = part.crossings([sample.x, sample.y]);
            if let Some(nearest) = &nearest {
                // A closed column already determines the sign of every voxel
                // centre between a consecutive pair of crossings.
                let index = |z: f64| {
                    let mut low = 0;
                    let mut high = nz;
                    while low < high {
                        let mid = low + (high - low) / 2;
                        if point(x, y, mid).z < z {
                            low = mid + 1;
                        } else {
                            high = mid;
                        }
                    }
                    low
                };
                let mut classify = |start, stop| {
                    classify_run(
                        &mut column[start..stop],
                        start,
                        &|z| point(x, y, z),
                        &crossings,
                        model,
                        &part,
                        nearest,
                        seed,
                        tolerance,
                        cell,
                    )
                };
                if crossings.len().is_multiple_of(2) {
                    let mut start = 0;
                    for pair in crossings.as_chunks::<2>().0 {
                        let stop = index(pair[0]);
                        classify(start, stop);
                        start = index(pair[1]);
                    }
                    classify(start, nz);
                } else {
                    classify(0, nz);
                }
            } else {
                for (z, cell) in column.iter_mut().enumerate() {
                    let p = point(x, y, z);
                    let array = p.to_array();
                    if part.contains_with_vertical(array, &crossings) == Some(false)
                        && model.contains(p)
                        && let Some(hit) = part.nearest_surface(array)
                        && hit.distance > tolerance
                    {
                        *cell = Cell {
                            thickness: hit.distance,
                            face: hit.face as u32,
                        };
                    }
                }
            }
        },
    );
    #[cfg(test)]
    if report {
        println!(
            "  classification {:.3} s",
            phase_time.elapsed().as_secs_f64()
        );
    }
    #[cfg(test)]
    let phase_time = std::time::Instant::now();
    let mut result = Vec::new();
    let mut queue = Vec::new();
    let mut visited = vec![false; n];
    for seed in 0..n {
        if visited[seed] || cells[seed].thickness <= 0.0 {
            continue;
        }
        visited[seed] = true;
        queue.clear();
        queue.push(seed);
        let mut head = 0;
        let mut extent = Aabb3::empty();
        let mut sum = 0.0;
        let mut maximum = 0.0;
        let mut representative = Point3::ZERO;
        let mut faces = BTreeSet::new();
        while let Some(&index) = queue.get(head) {
            head += 1;
            let [x, y, z] = [(index / nz) % nx, index / (nz * nx), index % nz];
            let p = point(x, y, z);
            extent.include_point(p);
            let cell = cells[index];
            sum += cell.thickness;
            if cell.thickness > maximum {
                maximum = cell.thickness;
                representative = p;
            }
            faces.insert(FaceId(cell.face));
            for neighbor in [
                (x > 0).then(|| index - nz),
                (x + 1 < nx).then_some(index + nz),
                (y > 0).then(|| index - nx * nz),
                (y + 1 < ny).then_some(index + nx * nz),
                (z > 0).then(|| index - 1),
                (z + 1 < nz).then_some(index + 1),
            ]
            .into_iter()
            .flatten()
            {
                if !visited[neighbor] && cells[neighbor].thickness > 0.0 {
                    visited[neighbor] = true;
                    queue.push(neighbor);
                }
            }
        }
        let count = queue.len() as f64;
        result.push(RestRegion {
            bounds: Aabb3 {
                min: extent.min - cell * 0.5,
                max: extent.max + cell * 0.5,
            },
            volume_mm3: count * cell.x * cell.y * cell.z,
            max_thickness_mm: maximum,
            mean_thickness_mm: sum / count,
            faces: faces.into_iter().collect(),
            representative,
        });
    }
    #[cfg(test)]
    if report {
        println!(
            "  connected components {:.3} s",
            phase_time.elapsed().as_secs_f64()
        );
    }
    Ok(SampledRest {
        regions: result,
        grid,
    })
}

// Work on short candidate runs after taking the interior spans out of closed
// columns. Open columns retain the simulator's exact transverse fallback.
#[allow(clippy::too_many_arguments)]
fn classify_run(
    cells: &mut [Cell],
    start: usize,
    point: &impl Fn(usize) -> Point3,
    crossings: &[f64],
    model: &impl StockModel,
    part: &PartMesh,
    nearest: &PartSurfaceIndex<'_>,
    seed: &mut SurfaceSeed,
    tolerance: f64,
    pitch: Vec3,
) {
    const BLOCK: usize = 8;
    for (block, cells) in cells.chunks_mut(BLOCK).enumerate() {
        let start = start + BLOCK * block;
        let a = point(start);
        let b = point(start + cells.len() - 1);
        // The open box contains every queried centre with room for ray rounding.
        let pad = pitch * 0.125;
        let bounds = Aabb3 {
            min: a - pad,
            max: b + pad,
        };
        if model.probe_native(&Region::Box(bounds), 0.0).is_clear() {
            continue;
        }
        let half_length = 0.5 * (b.z - a.z);
        if half_length < tolerance {
            let midpoint = a.midpoint(b);
            let rounding = 64.0 * f64::EPSILON * (1.0 + midpoint.abs().max_element());
            if nearest
                .seed_distance(midpoint.to_array(), seed)
                .is_some_and(|upper| upper + half_length + rounding <= tolerance)
            {
                continue;
            }
        }
        let mut heights = [0.0; BLOCK];
        let mut offsets = [0; BLOCK];
        let mut count = 0;
        for i in 0..cells.len() {
            let p = point(start + i);
            if (crossings.len().is_multiple_of(2)
                || part.contains_with_vertical(p.to_array(), crossings) == Some(false))
                && model.contains(p)
            {
                heights[count] = p.z;
                offsets[count] = i;
                count += 1;
            }
        }
        nearest.nearest_column([a.x, a.y], &heights[..count], seed, |i, distance, face| {
            if distance > tolerance {
                cells[offsets[i]] = Cell {
                    thickness: distance,
                    face: face as u32,
                };
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{StockError, regions_with};
    use crate::StockModel;
    use crate::{DexelStock, StockBlank, fixtures::*};
    use chipwise_geom::Unit3;
    use rayon::ThreadPoolBuilder;
    use std::{process::Command, time::Instant};

    fn comparison(h: f64, baseline: bool) -> Result<(), StockError> {
        let part = mold();
        let blank = DexelStock::new(StockBlank::Box(part.bounds()), settings(h))?;
        let tool = table(&[("flat", flat(1.5, 4.0))]);
        let passes = raster(
            p(-51.0, -30.0, 33.0),
            p(102.0, 0.0, 0.0),
            p(0.0, 60.0, 0.0),
            50,
        );
        let stock = commit(
            &blank,
            &path(
                "mold size operation",
                "flat",
                vec![lines(Unit3::Z, &passes)],
            ),
            &tool,
        );
        let load = || {
            if let Ok(output) = Command::new("uptime").output() {
                println!("{}", String::from_utf8_lossy(&output.stdout).trim());
            }
        };
        if baseline {
            load();
        }
        let start = Instant::now();
        let optimized =
            regions_with::<true, _>(&stock, &part, 0.15, None, super::MAX_CELLS, baseline)?;
        if baseline {
            println!("rest indexed {:.3} s", start.elapsed().as_secs_f64());
            load();
        }
        let start = Instant::now();
        let reference =
            regions_with::<false, _>(&stock, &part, 0.15, None, super::MAX_CELLS, baseline)?;
        if baseline {
            println!("rest baseline {:.3} s", start.elapsed().as_secs_f64());
            load();
        }
        assert_eq!(
            serde_json::to_vec(&optimized).unwrap(),
            serde_json::to_vec(&reference).unwrap()
        );
        Ok(())
    }

    #[test]
    fn rest_index_preserves_all_mold_region_bits() {
        comparison(0.85, false).unwrap();
    }

    #[test]
    fn rest_query_preserves_the_lattice_when_clipped() {
        let part = mold();
        let bounds = part.bounds();
        let stock = DexelStock::new(StockBlank::Box(bounds), settings(0.85)).unwrap();
        let full = super::regions(&stock, &part, 0.15).unwrap();
        let enclosed = super::regions_in(&stock, &part, 0.15, bounds).unwrap();
        assert_eq!(enclosed.regions, full);
        assert_eq!(enclosed.grid.unwrap().stride, 1);
        let mut clip = bounds;
        clip.min.z = 33.0;
        clip.min.x = 20.0;
        let local = super::regions_in(&stock, &part, 0.15, clip).unwrap();
        assert!(!local.regions.is_empty());
        assert!(
            local
                .regions
                .iter()
                .all(|r| clip.contains_point(r.representative))
        );
        assert!(
            local.regions.iter().map(|r| r.volume_mm3).sum::<f64>()
                < full.iter().map(|r| r.volume_mm3).sum()
        );
    }

    #[test]
    fn a_stock_over_the_cell_budget_is_reviewed_on_a_coarser_lattice() {
        let part = mold();
        let stock = DexelStock::new(StockBlank::Box(part.bounds()), settings(0.3)).unwrap();
        let full = super::regions(&stock, &part, 0.15).unwrap();
        let cells =
            |regions: &[super::RestRegion]| regions.iter().map(|r| r.volume_mm3).sum::<f64>();
        // A budget under half the native lattice doubles the cell: the
        // review still finds the rest material, within a coarse cell.
        let native = stock
            .native_dimensions()
            .unwrap()
            .into_iter()
            .product::<usize>();
        let coarse = regions_with::<true, _>(&stock, &part, 0.15, None, native / 4, false).unwrap();
        assert!(!coarse.regions.is_empty());
        let ratio = cells(&coarse.regions) / cells(&full);
        assert!((0.8..1.25).contains(&ratio), "{ratio}");
        for region in &coarse.regions {
            assert!(
                full.iter().any(|r| r.bounds.intersects(&region.bounds)),
                "{region:?}"
            );
        }
        // No budget fits a lattice that resolves a finishing cutter: refuse.
        let refused = regions_with::<true, _>(&stock, &part, 0.15, None, 8, false);
        assert!(matches!(refused, Err(StockError::LimitExceeded(_))));
    }

    #[test]
    fn an_empty_review_retains_its_actual_coarse_lattice() {
        let part = mold();
        let stock = DexelStock::new(StockBlank::Box(part.bounds()), settings(0.3)).unwrap();
        let native = stock.native_dimensions().unwrap();
        let all = native.into_iter().product::<usize>();
        let fine = regions_with::<true, _>(&stock, &part, 1e6, None, all, false).unwrap();
        let coarse = regions_with::<true, _>(&stock, &part, 1e6, None, all / 4, false).unwrap();
        assert!(fine.regions.is_empty() && coarse.regions.is_empty());
        let a = fine.grid.unwrap();
        let b = coarse.grid.unwrap();
        assert_eq!(a.start, [0; 3]);
        assert_eq!(a.shape, native);
        assert_eq!(a.stride, 1);
        assert_eq!(a.pitch_mm, b.pitch_mm);
        assert_eq!(b.stride, 2);
        assert_eq!(b.shape, native.map(|n| n.div_ceil(2)));
        assert!(native.iter().any(|n| n % 2 != 0), "{native:?}");
        assert_eq!(coarse.volume_mm3(), 0.0);
        assert_eq!(coarse.max_thickness_mm(), 0.0);
    }

    #[test]
    #[ignore = "paired release timing of the original and indexed rest classifier"]
    fn mold_rest_paired_timing() {
        ThreadPoolBuilder::new()
            .num_threads(4)
            .build()
            .unwrap()
            .install(|| {
                comparison(0.2, true).unwrap();
            });
    }
}
