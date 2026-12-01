//! Fixed-axis reachability against independently posted and replayed stock.

use std::collections::VecDeque;

use chipwise_camcheck::Case;
use chipwise_contact::{LocateQuery, Locator};
use chipwise_cutter::{Cutter, CutterShape, Profile};
use chipwise_geom::{Bvh, Point3, TriMesh, Unit3, tolerance::ToleranceBudget};
use chipwise_sim::stock::Simulation;
use serde::Serialize;

use crate::{Job, Operation};

use super::{parameter, rough_floor};

#[derive(Serialize)]
pub(in super::super) struct Coverage {
    reachable_volume_mm3: f64,
    reachable_max_mm: f64,
    reachable_location_mm: Option<[f64; 3]>,
    rest_machining_volume_mm3: f64,
    rest_machining_max_mm: f64,
    pitch_mm: [f64; 3],
    floor_mm: f64,
}

pub(in super::super) fn sample_coverage(
    case: &Case,
    operation: &Operation,
    job: &Job,
    simulation: &Simulation,
) -> Coverage {
    let grid = simulation.sampling_grid();
    let radial = parameter(operation, "radial_allowance_mm")
        .unwrap_or(job.prefs.finish_allowance.values().0);
    let floor = rough_floor(operation, job, grid.max[2]);
    let assembly = case.tools[0].assembly().unwrap();
    let cutter = assembly.cutter();
    let CutterShape::Flat { diameter } = cutter.shape() else {
        panic!("planar roughing requires a flat cutter");
    };
    let radius = diameter * 0.5;
    let protected_radius = radius + radial;
    // An enlarged flat tool applies the radial allowance without raising
    // the bottom of the tool as an isotropic offset would.
    let protected = Cutter::new(
        CutterShape::Flat {
            diameter: 2.0 * protected_radius,
        },
        cutter.flute_length(),
    )
    .unwrap();
    let budget = ToleranceBudget::finishing()
        .scaled_to(case.tolerance_mm)
        .unwrap();

    let [nx, ny, _] = grid.dims;
    let pitch = [grid.pitch[0], grid.pitch[1]];
    // A tool whose centre lies outside the blank can still cut its edge.
    let pad = pitch.map(|step| (radius / step).ceil() as usize);
    let width = nx + 2 * pad[0];
    let height = ny + 2 * pad[1];
    let guides: Vec<_> = (0..width * height)
        .map(|i| {
            let x = i % width;
            let y = i / width;
            Point3::new(
                grid.min[0] + (x as f64 - pad[0] as f64 + 0.5) * pitch[0],
                grid.min[1] + (y as f64 - pad[1] as f64 + 0.5) * pitch[1],
                0.0,
            )
        })
        .collect();
    let mut tip_heights = vec![floor; guides.len()];
    raise_to_first_contact(
        &mut tip_heights,
        &guides,
        &case.part,
        protected.profile(),
        floor,
        &budget,
    );
    if assembly
        .bounding_cylinders()
        .iter()
        .any(|band| band.r_max > protected_radius && floor + band.z_low <= case.part.bounds().max.z)
    {
        raise_to_first_contact(
            &mut tip_heights,
            &guides,
            &case.part,
            assembly.profile(),
            floor,
            &budget,
        );
    }
    for fixture in &case.fixtures {
        raise_to_first_contact(
            &mut tip_heights,
            &guides,
            &fixture.mesh,
            assembly.profile(),
            floor,
            &budget,
        );
    }

    // Thresholding this minimum at a voxel height is the union of nominal
    // cutter disks at every sampled centre with a legal vertical approach
    // to that height. It uses replay planes instead of the planned depths.
    let access = disk_minimum(&tip_heights, [nx, ny], pad, pitch, radius);
    let reachable = |point: [f64; 3]| {
        let x = ((point[0] - grid.min[0]) / pitch[0]) as usize;
        let y = ((point[1] - grid.min[1]) / pitch[1]) as usize;
        access[x + y * nx] <= point[2]
    };
    let accessible = simulation.leftover_where(|point, _| point[2] >= floor && reachable(point));
    let inaccessible = simulation.leftover_where(|point, _| point[2] >= floor && !reachable(point));
    let worst = accessible
        .iter()
        .max_by(|a, b| a.max_mm.total_cmp(&b.max_mm));
    Coverage {
        reachable_volume_mm3: accessible.iter().map(|r| r.volume_mm3).sum(),
        reachable_max_mm: worst.map_or(0.0, |r| r.max_mm),
        reachable_location_mm: worst.map(|r| r.location),
        rest_machining_volume_mm3: inaccessible.iter().map(|r| r.volume_mm3).sum(),
        rest_machining_max_mm: inaccessible.iter().map(|r| r.max_mm).fold(0.0, f64::max),
        pitch_mm: grid.pitch,
        floor_mm: floor,
    }
}

fn raise_to_first_contact(
    heights: &mut [f64],
    guides: &[Point3],
    mesh: &TriMesh,
    profile: &Profile,
    floor: f64,
    budget: &ToleranceBudget,
) {
    let top = mesh.bounds().max.z;
    if top < floor {
        return;
    }
    let bvh = Bvh::new(mesh);
    let locator = Locator::from_profile(&bvh, profile, 0.0, budget).unwrap();
    let queries: Vec<_> = guides
        .iter()
        .map(|&guide| LocateQuery::axial(guide, Unit3::Z, floor, top + 1.0))
        .collect();
    for (height, contact) in heights.iter_mut().zip(locator.locate_batch(&queries)) {
        *height = height.max(contact.unwrap().t);
    }
}

fn disk_minimum(
    centres: &[f64],
    [nx, ny]: [usize; 2],
    [pad_x, pad_y]: [usize; 2],
    [pitch_x, pitch_y]: [f64; 2],
    radius: f64,
) -> Vec<f64> {
    let width = nx + 2 * pad_x;
    let radius_sq = radius * radius;
    let mut result = vec![f64::INFINITY; nx * ny];
    let mut window = VecDeque::new();
    for (row, values) in result.chunks_exact_mut(nx).enumerate() {
        let centre_y = row + pad_y;
        for y in row..=row + 2 * pad_y {
            let dy = y.abs_diff(centre_y) as f64 * pitch_y;
            if dy > radius {
                continue;
            }
            let half_width = ((radius_sq - dy * dy).sqrt() / pitch_x) as usize;
            let source = &centres[y * width..(y + 1) * width];
            window.clear();
            let mut next = pad_x - half_width;
            for (x, value) in values.iter_mut().enumerate() {
                let centre_x = x + pad_x;
                while next <= centre_x + half_width {
                    while window
                        .back()
                        .is_some_and(|&last| source[last] >= source[next])
                    {
                        window.pop_back();
                    }
                    window.push_back(next);
                    next += 1;
                }
                if window[0] < centre_x - half_width {
                    window.pop_front();
                }
                *value = value.min(source[window[0]]);
            }
        }
    }
    result
}

#[test]
fn disk_union_uses_physical_pitch_and_centres_outside_the_blank() {
    let dims = [3, 2];
    let pitch = [1.0, 0.75];
    let radius = 1.3;
    let pad = [2, 2];
    let width = dims[0] + 2 * pad[0];
    let height = dims[1] + 2 * pad[1];
    let mut centres = vec![10.0; width * height];
    // The lowest centre lies outside the left wall of the blank.
    centres[2 * width + 1] = 1.0;
    centres[4 * width + 3] = 2.0;
    assert_eq!(
        disk_minimum(&centres, dims, pad, pitch, radius),
        [1.0, 10.0, 10.0, 1.0, 2.0, 2.0],
    );
}
