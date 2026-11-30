//! Contour the final stock without exceeding the planning memory budget.

use std::ops::Range;

use rayon::prelude::*;

use super::{
    AIR, Grid, MAX_VOXELS, Material, NEVER_CANCELED, Ray, STOCK, Simulation, StockMesh, UNCUT,
    axes, mesh as contour,
};

const MAX_TRIANGLES: usize = 2_000_000;

pub(super) fn mesh(sim: &Simulation) -> Result<StockMesh, String> {
    if sim.summary.remaining_mm3 == 0.0 {
        return Ok(StockMesh::default());
    }
    if let Some(rectangle) = retained_box(sim) {
        return Ok(contour_box(sim.grid, rectangle));
    }

    // The general contour needs one dense byte per native lattice point.
    // Cutting sweeps themselves only use the three ray grids.
    let grid = sim.grid;
    let cells = grid.dims.into_iter().try_fold(1usize, usize::checked_mul);
    if cells.is_none_or(|count| count > MAX_VOXELS) {
        return Err(format!(
            "Incoming stock at the job tolerance exceeds the planning boundary budget of {MAX_VOXELS} lattice points"
        ));
    }
    let classes = (0..grid.count())
        .into_par_iter()
        .map(|index| {
            let indices = grid.xyz(index);
            match sim.material(grid.point(indices), indices) {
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
        planning::{ProfileSlab, SlabRadius, sweep},
    };
    use crate::tool::Component;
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
    fn oversized_non_box_boundary_is_refused() {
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
        assert!(
            swept
                .stock
                .mesh()
                .unwrap_err()
                .contains("planning boundary budget")
        );
    }
}
