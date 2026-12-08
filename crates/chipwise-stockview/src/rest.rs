//! Voxel-centre connected components of stock beyond the target surface.
use crate::{MAX_CELLS, Result, StockError, StockModel, nonnegative};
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
        #[cfg(test)]
        false,
    )
}

pub(crate) fn regions_in(
    model: &impl StockModel,
    part: &TriMesh,
    tolerance: f64,
    bounds: Aabb3,
) -> Result<Vec<RestRegion>> {
    regions_with::<true, _>(
        model,
        part,
        tolerance,
        Some(bounds),
        #[cfg(test)]
        false,
    )
}

fn regions_with<const OPTIMIZED: bool, M: StockModel>(
    model: &M,
    part: &TriMesh,
    tolerance: f64,
    clip: Option<Aabb3>,
    #[cfg(test)] report: bool,
) -> Result<Vec<RestRegion>> {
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
            return Ok(Vec::new());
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
    let dims: [usize; 3] = std::array::from_fn(|axis| stop[axis].saturating_sub(origin[axis]));
    let n = dims
        .into_iter()
        .try_fold(1usize, usize::checked_mul)
        .filter(|&n| n <= MAX_CELLS)
        .ok_or(StockError::LimitExceeded(
            "Rest review exceeds the voxel budget",
        ))?;
    if n == 0 {
        return Ok(Vec::new());
    }
    let [nx, ny, nz] = dims;
    let point = |x, y, z| {
        bounds.min
            + pitch
                * Vec3::new(
                    (origin[0] + x) as f64 + 0.5,
                    (origin[1] + y) as f64 + 0.5,
                    (origin[2] + z) as f64 + 0.5,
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
                        pitch,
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
                min: extent.min - pitch * 0.5,
                max: extent.max + pitch * 0.5,
            },
            volume_mm3: count * pitch.x * pitch.y * pitch.z,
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
    Ok(result)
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
        if model.excludes_box(Aabb3 {
            min: a - pad,
            max: b + pad,
        }) {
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
        let optimized = regions_with::<true, _>(&stock, &part, 0.15, None, baseline)?;
        if baseline {
            println!("rest indexed {:.3} s", start.elapsed().as_secs_f64());
            load();
        }
        let start = Instant::now();
        let reference = regions_with::<false, _>(&stock, &part, 0.15, None, baseline)?;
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
        assert_eq!(enclosed, full);
        let mut clip = bounds;
        clip.min.z = 33.0;
        clip.min.x = 20.0;
        let local = super::regions_in(&stock, &part, 0.15, clip).unwrap();
        assert!(!local.is_empty());
        assert!(local.iter().all(|r| clip.contains_point(r.representative)));
        assert!(
            local.iter().map(|r| r.volume_mm3).sum::<f64>()
                < full.iter().map(|r| r.volume_mm3).sum()
        );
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
