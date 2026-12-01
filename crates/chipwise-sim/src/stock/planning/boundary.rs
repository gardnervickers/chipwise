//! Contour the final stock without exceeding the planning memory budget.

use std::ops::Range;

use rayon::prelude::*;

use super::{
    AIR, Grid, MAX_VOXELS, Material, NEVER_CANCELED, Ray, STOCK, Simulation, StockMesh, UNCUT,
    axes, mesh as contour,
};

const MAX_TRIANGLES: usize = 2_000_000;

pub(super) fn mesh(sim: &Simulation, box_blank: bool) -> Result<StockMesh, String> {
    if sim.summary.remaining_mm3 == 0.0 {
        return Ok(StockMesh::default());
    }
    if let Some(rectangle) = retained_box(sim) {
        return Ok(contour_box(sim.grid, rectangle));
    }

    let exact = sampled_contour(sim, sim.grid, |index| index).or_else(|error| {
        if !box_blank {
            return Err(error);
        }
        let retained = retained_samples(sim);
        if (0..3).all(|axis| retained[axis].len() == sim.grid.dims[axis]) {
            return Err(error);
        }
        compressed_contour(sim, &retained)
    });
    if exact.is_err() && !fits_lattice_budget(sim.grid.dims) {
        return coarse_bound(sim);
    }
    exact
}

fn fits_lattice_budget(dims: [usize; 3]) -> bool {
    dims.into_iter()
        .try_fold(1usize, usize::checked_mul)
        .is_some_and(|count| count <= MAX_VOXELS)
}

fn sampled_contour(
    sim: &Simulation,
    grid: Grid,
    native_index: impl Fn([usize; 3]) -> [usize; 3] + Sync,
) -> Result<StockMesh, String> {
    // The general contour needs one dense byte per retained lattice point.
    // Cutting sweeps themselves only use the three ray grids.
    if !fits_lattice_budget(grid.dims) {
        return Err(format!(
            "Incoming stock at the job tolerance exceeds the planning boundary budget of {MAX_VOXELS} lattice points"
        ));
    }
    let classes = (0..grid.count())
        .into_par_iter()
        .map(|index| {
            let indices = native_index(grid.xyz(index));
            match sim.material(sim.grid.point(indices), indices) {
                Material::Stock => STOCK,
                Material::Air | Material::Removed { .. } => AIR,
            }
        })
        .collect::<Vec<_>>();
    contour::contour_bounded(grid, &classes, &NEVER_CANCELED, MAX_TRIANGLES).ok_or_else(|| {
        format!(
            "Incoming stock at the job tolerance exceeds the planning boundary budget of {MAX_TRIANGLES} triangles"
        )
    })
}

/// All native centres in a box slab remain stock if no ray votes for removal
/// anywhere on that slab. Retain every potentially changed slice, and the
/// two endpoints of each run of unchanged slices. The longitudinal interval
/// bounds are inclusive here so a tie between adjacent archives is harmless.
fn retained_samples(sim: &Simulation) -> [Vec<usize>; 3] {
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
                for (transverse, sample) in [(u, index % grid.dims[u]), (v, index / grid.dims[u])] {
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

fn compressed_contour(sim: &Simulation, retained: &[Vec<usize>; 3]) -> Result<StockMesh, String> {
    let dims = std::array::from_fn(|axis| retained[axis].len());
    let compact = Grid {
        min: [0.0; 3],
        max: dims.map(|n| n as f64),
        dims,
        pitch: [1.0; 3],
    };
    let (mut vertices, triangles, colors) = sampled_contour(sim, compact, |index| {
        std::array::from_fn(|axis| retained[axis][index[axis]])
    })?;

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
fn coarse_bound(sim: &Simulation) -> Result<StockMesh, String> {
    let native = sim.grid;
    let coarse_dims = |factor: usize| native.dims.map(|n| n.div_ceil(factor));
    let mut factor = 2;
    while !fits_lattice_budget(coarse_dims(factor)) {
        factor += 1;
    }
    for factor in factor..factor + 8 {
        let dims = coarse_dims(factor);
        let pitch = std::array::from_fn(|i| (native.max[i] - native.min[i]) / dims[i] as f64);
        let coarse = Grid {
            min: native.min,
            max: native.max,
            dims,
            pitch,
        };
        let classes = coarse_classes(sim, coarse);
        if let Some(mesh) =
            contour::contour_bounded(coarse, &classes, &NEVER_CANCELED, MAX_TRIANGLES)
        {
            return Ok(mesh);
        }
    }
    Err(format!(
        "Incoming stock exceeds the planning boundary budget of {MAX_TRIANGLES} triangles even on a coarsened lattice"
    ))
}

fn coarse_classes(sim: &Simulation, coarse: Grid) -> Vec<u8> {
    let native = sim.grid;
    let reach: [f64; 3] = std::array::from_fn(|i| coarse.pitch[i] + native.pitch[i]);
    let words = |n: usize| n.div_ceil(64);
    // For each axis: per native ray, the coarse samples along the ray that
    // lie within reach of uncut material. Then OR native rays into each
    // coarse transverse sample within reach.
    let per_axis: Vec<Vec<u64>> = (0..3)
        .map(|axis| {
            let (u, v) = axes(axis);
            let along = coarse.dims[axis];
            let stride = words(along);
            let rays: Vec<Vec<u64>> = sim.rays[axis]
                .par_iter()
                .map(|ray| {
                    let mut bits = vec![0u64; stride];
                    for interval in ray.intervals.iter().filter(|i| i.source == UNCUT) {
                        let low = interval.range.low - reach[axis];
                        let high = interval.range.high + reach[axis];
                        let first = ((low - coarse.min[axis]) / coarse.pitch[axis] - 0.5)
                            .ceil()
                            .max(0.0) as usize;
                        let last = ((high - coarse.min[axis]) / coarse.pitch[axis] - 0.5)
                            .floor()
                            .min((along - 1) as f64);
                        if last < 0.0 {
                            continue;
                        }
                        for index in first..=last as usize {
                            bits[index / 64] |= 1 << (index % 64);
                        }
                    }
                    bits
                })
                .collect();
            let native_range = |axis: usize, index: usize| {
                let centre = coarse.coordinate(axis, index);
                let low = ((centre - reach[axis] - native.min[axis]) / native.pitch[axis] - 0.5)
                    .ceil()
                    .max(0.0) as usize;
                let high = ((centre + reach[axis] - native.min[axis]) / native.pitch[axis] - 0.5)
                    .floor()
                    .min((native.dims[axis] - 1) as f64);
                (high >= 0.0 && high as usize >= low).then(|| low..=high as usize)
            };
            (0..coarse.dims[u] * coarse.dims[v])
                .into_par_iter()
                .flat_map_iter(|transverse| {
                    let (a, b) = (transverse % coarse.dims[u], transverse / coarse.dims[u]);
                    let mut bits = vec![0u64; stride];
                    if let (Some(us), Some(vs)) = (native_range(u, a), native_range(v, b)) {
                        for nv in vs {
                            for nu in us.clone() {
                                for (word, ray) in
                                    bits.iter_mut().zip(&rays[nu + native.dims[u] * nv])
                                {
                                    *word |= ray;
                                }
                            }
                        }
                    }
                    bits
                })
                .collect()
        })
        .collect();
    (0..coarse.count())
        .into_par_iter()
        .map(|index| {
            let xyz = coarse.xyz(index);
            let stock = (0..3).any(|axis| {
                let (u, v) = axes(axis);
                let stride = words(coarse.dims[axis]);
                let ray = xyz[u] + coarse.dims[u] * xyz[v];
                per_axis[axis][ray * stride + xyz[axis] / 64] >> (xyz[axis] % 64) & 1 == 1
            });
            if stock { STOCK } else { AIR }
        })
        .collect()
}

/// If all three ray grids agree on one cuboid of uncut sample centres, the
/// majority classifier is exactly that cuboid. Check the rays directly.
fn retained_box(sim: &Simulation) -> Option<[Range<usize>; 3]> {
    let x = box_along(sim, 0)?;
    (box_along(sim, 1)? == x && box_along(sim, 2)? == x).then_some(x)
}

fn box_along(sim: &Simulation, axis: usize) -> Option<[Range<usize>; 3]> {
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
    use crate::stock::{
        PoseMove, Settings, StockShape,
        planning::{PlanningStock, ProfileSlab, SlabRadius, sweep},
    };
    use crate::{part::PartMesh, tool::Component};
    use chipwise_kinematics::{Pose, cross, norm, sub};
    use std::collections::BTreeMap;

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

    #[test]
    fn sparse_box_compression_preserves_native_hole_and_box_boundaries() {
        let stock = sparse_box(16.0);
        let sim = &stock.stock;
        let retained = retained_samples(sim);
        assert!(retained.iter().all(|indices| indices.len() < 16));
        let full = sampled_contour(sim, sim.grid, |index| index).unwrap();
        assert_eq!(stock.mesh().unwrap(), full);
        let compact = compressed_contour(sim, &retained).unwrap();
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

    fn sparse_box(size: f64) -> PlanningStock {
        let moves = [[2.5, 3.5], [size - 2.5, size - 3.5]]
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
