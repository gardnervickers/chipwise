//! Cutter clearance against the finished part with operation-local volumes removed.

use chipwise_geom::{Aabb3, Point3, RemovalCylinder, Vec3};

use super::{
    axial::AxialBounds,
    narrow::{Distance, Precision, Witness},
    scene::DistanceSource,
    solid::{MAX_COORDINATE, PlacedTool, Solid, radial_scale},
    support::{ContactError, invalid},
};

const MAX_CELLS: usize = 40_000;

pub(super) fn distance(
    source: &dyn DistanceSource,
    placed: &PlacedTool,
    solid: &Solid,
    precision: Precision,
    axial: Option<&AxialBounds>,
    removal: &[RemovalCylinder],
) -> Result<Distance, ContactError> {
    let mut result = Distance {
        witness: None,
        lower: f64::INFINITY,
        continuous_lower: f64::INFINITY,
        open_probe: None,
        legacy_lower_range: None,
    };
    let Some(bounds) = source.bounds() else {
        return Ok(result);
    };
    if bounds.is_empty() || bounds.min.abs().max(bounds.max.abs()).max_element() > MAX_COORDINATE {
        return Err(invalid(
            placed.tip(),
            "Part clearance bounds exceed the supported coordinate range",
        ));
    }
    let target = if precision.motion {
        precision.cutoff + precision.tolerance / 2.0
    } else {
        precision.cutoff
    };
    let scale = bounds
        .min
        .abs()
        .max(bounds.max.abs())
        .max(placed.tip().abs());
    let pad = solid.roundoff(scale.max_element());
    let axis_slab = axial
        .map(|axis| axis.local_range(placed, solid))
        .or_else(|| {
            let axis = placed.cartesian_axis()?;
            let mut limits = [bounds.min[axis], bounds.max[axis]]
                .map(|z| (z - placed.tip()[axis]) / placed.axis()[axis]);
            if limits[0] > limits[1] {
                limits.swap(0, 1);
            }
            Some(limits)
        });
    let part_box_bound = box_distance_lower(bounds, placed.bounds(solid)).max(slab_distance_lower(
        axis_slab,
        solid.z_low,
        solid.z_high,
    )) - pad;
    if part_box_bound >= target {
        result.lower = part_box_bound;
        result.continuous_lower = part_box_bound;
        return Ok(result);
    }
    let layers = layers(placed, solid, removal, axis_slab);
    let mut cells = MAX_CELLS;
    let mut todo = Vec::new();
    for local in layers {
        todo.push(local);
        while let Some(cell) = todo.pop() {
            let lower = cell_bound(
                cell,
                source,
                bounds,
                placed,
                solid,
                removal,
                axis_slab,
                pad,
                target,
                precision.cutoff,
            )?;
            match lower {
                Bound::Outside => continue,
                Bound::Proven(margin) => result.lower = result.lower.min(margin),
                Bound::Gouge(witness, local_point) => {
                    result.witness = Some((witness, solid.feature_at(local_point)));
                    result.lower = f64::NEG_INFINITY;
                    result.continuous_lower = f64::NEG_INFINITY;
                    return Ok(result);
                }
                Bound::Refine(margin) => {
                    let delta = cell.max - cell.min;
                    let dim = delta.max_position();
                    if cells == 0 || delta[dim] <= precision.tolerance / 64.0 {
                        result.lower = result.lower.min(margin);
                        continue;
                    }
                    cells -= 1;
                    let mid = cell.min[dim].midpoint(cell.max[dim]);
                    let mut left = cell;
                    let mut right = cell;
                    left.max[dim] = mid;
                    right.min[dim] = mid;
                    todo.extend([right, left]);
                }
            }
        }
    }
    result.continuous_lower = result.lower;
    Ok(result)
}

#[derive(Clone, Copy)]
struct Cell {
    min: Point3,
    max: Point3,
    // The entire layer is enclosed in this local radial disc.
    radius: f64,
}

enum Bound {
    Outside,
    Proven(f64),
    Gouge(Witness, Point3),
    Refine(f64),
}

fn layers(
    placed: &PlacedTool,
    solid: &Solid,
    removal: &[RemovalCylinder],
    axis_slab: Option<[f64; 2]>,
) -> Vec<Cell> {
    let mut levels = Vec::new();
    // Avoid repeatedly subdividing a layer that straddles a cap. The cuts
    // are just partitions for the proof and leave the underlying tool intact.
    for &cylinder in removal {
        let axis = cylinder.axis_out().get();
        let dot = axis.dot(placed.axis());
        if dot.abs() > 0.95 {
            let mouth = (cylinder.mouth() - placed.tip()).dot(axis) / dot;
            levels.extend([mouth, mouth - cylinder.depth_mm() / dot]);
        }
    }
    levels.extend(axis_slab.into_iter().flatten());
    levels.sort_by(f64::total_cmp);
    levels.dedup();
    let mut result = Vec::new();
    for band in &solid.cylinders {
        let cuts = levels
            .iter()
            .copied()
            .filter(|z| band.z_low < *z && *z < band.z_high);
        let mut lo = band.z_low;
        for hi in cuts.chain(std::iter::once(band.z_high)) {
            let r = band.r_max;
            result.push(Cell {
                min: Point3::new(-r, -r, lo),
                max: Point3::new(r, r, hi),
                radius: r,
            });
            lo = hi;
        }
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn cell_bound(
    cell: Cell,
    source: &dyn DistanceSource,
    bounds: Aabb3,
    placed: &PlacedTool,
    solid: &Solid,
    removal: &[RemovalCylinder],
    axis_slab: Option<[f64; 2]>,
    pad: f64,
    target: f64,
    cutoff: f64,
) -> Result<Bound, ContactError> {
    let center = cell.min * 0.5 + cell.max * 0.5;
    let half = (cell.max - cell.min) * 0.5;
    let radius = full_radius(half);
    let center_world = placed.part(center);
    let disk_center_min = placed.part(Vec3::Z * cell.min.z);
    let disk_center_max = placed.part(Vec3::Z * cell.max.z);
    let radial_bounds = radial_scale(placed.axis()) * cell.radius;
    let disk_bounds = Aabb3 {
        min: disk_center_min.min(disk_center_max) - radial_bounds,
        max: disk_center_min.max(disk_center_max) + radial_bounds,
    };
    let mut permitted = removal
        .iter()
        .map(|&cylinder| {
            let axis = cylinder.axis_out().get();
            let from = disk_center_min - cylinder.mouth();
            let to = disk_center_max - cylinder.mouth();
            let radial = from.cross(axis).length().max(to.cross(axis).length()) + cell.radius
                - cylinder.radius_mm();
            let axial = from
                .dot(axis)
                .max(to.dot(axis))
                .max(-cylinder.depth_mm() - from.dot(axis).min(to.dot(axis)))
                + placed.axis().cross(axis).length() * cell.radius;
            let enclosure = radial.max(0.0).hypot(axial.max(0.0)) + radial.max(axial).min(0.0);
            // The cylinder's signed distance is 1-Lipschitz. The box ball
            // can tighten the concentric disc bound after transverse splitting.
            -enclosure.min(cylinder.signed_distance(center_world) + radius)
        })
        .fold(
            slab_distance_lower(axis_slab, cell.min.z, cell.max.z),
            f64::max,
        )
        - pad;
    if permitted >= target {
        return Ok(Bound::Proven(permitted));
    }
    let local_center = Point3::ZERO.clamp(cell.min, cell.max);
    if local_center.x.hypot(local_center.y) > cell.radius + pad {
        return Ok(Bound::Outside);
    }
    let (cutter_distance, _) = solid.distance(center, true);
    if cutter_distance > radius + pad {
        return Ok(Bound::Outside);
    }
    let sphere = Aabb3 {
        min: center_world - Vec3::splat(radius),
        max: center_world + Vec3::splat(radius),
    };
    let cell_bounds = Aabb3 {
        min: disk_bounds.min.max(sphere.min),
        max: disk_bounds.max.min(sphere.max),
    };
    permitted = permitted.max(box_distance_lower(bounds, cell_bounds) - pad);
    if permitted >= target {
        return Ok(Bound::Proven(permitted));
    }

    let nearest = source
        .nearest_boundary(center_world)
        .ok_or_else(|| invalid(center_world, "The obstacle has no usable boundary point"))?;
    let distance = nearest.point.distance(center_world);
    let closed = source.signed_distance_is_lipschitz();
    let (inside, exterior) = if closed {
        let inside = distance > pad && source.contains(center_world);
        (inside, if inside { -distance } else { distance })
    } else {
        let (inside, exterior) = source.open_probe(center_world, (distance - pad).max(0.0));
        // For an open tessellation, an exterior ball proves a lower bound
        // on signed distance to the occupied set, even on its far side.
        (
            inside,
            if inside || exterior <= 0.0 {
                f64::NEG_INFINITY
            } else {
                exterior
            },
        )
    };
    let lower = permitted.max(exterior - radius - pad);
    if lower >= target {
        return Ok(Bound::Proven(lower));
    }
    if inside && cutter_distance <= 0.0 {
        let to_permission = removal
            .iter()
            .map(|cylinder| cylinder.signed_distance(center_world))
            .fold(f64::INFINITY, f64::min);
        let margin = -distance.min(to_permission);
        // Use the actual pose cutoff for a witnessed violation. The wider
        // refinement target only reserves margin for the continuous sweep.
        if margin + pad < cutoff {
            return Ok(Bound::Gouge(
                Witness {
                    obstacle: nearest.point,
                    tool: center_world,
                    face_id: nearest.face_id,
                    distance: margin,
                    buried: true,
                },
                center,
            ));
        }
    }
    Ok(Bound::Refine(lower))
}

fn full_radius(half: Vec3) -> f64 {
    half.x.hypot(half.y).hypot(half.z)
}

// Each coordinate slab contains the entire part. Minimise signed distance
// to each slab over the tool box, then keep the best of those lower bounds.
fn box_distance_lower(part: Aabb3, tool: Aabb3) -> f64 {
    let mid = part.center().clamp(tool.min, tool.max);
    (part.min - mid).max(mid - part.max).max_element()
}

fn slab_distance_lower(slab: Option<[f64; 2]>, lo: f64, hi: f64) -> f64 {
    slab.map_or(f64::NEG_INFINITY, |[min, max]| {
        let mid = min.midpoint(max).clamp(lo, hi);
        (min - mid).max(mid - max)
    })
}

#[cfg(test)]
mod tests {
    use chipwise_cutter::{Cutter, CutterShape};
    use chipwise_geom::Unit3;

    use crate::{
        ClearanceScene, LinearMove, SweepOptions, SweepStatus, ToolPose, gouge, swept_gouge,
    };

    use super::super::test_support::box_mesh;
    use super::*;

    #[test]
    fn cutter_clearance_retains_the_finite_side_and_floor() {
        let part = box_mesh(Point3::new(-5., -5., -5.), Point3::new(5., 5., 0.));
        let mut scene = ClearanceScene::new();
        scene.add_part("target", &part, 0., 0.).unwrap();
        let tool = Cutter::new(CutterShape::Flat { diameter: 2. }, 3.).unwrap();
        let pose = |x, z| ToolPose {
            tip: Point3::new(x, 0., z),
            axis: Unit3::Z,
        };
        let tol = 0.05;
        let cut = LinearMove::for_gouge(pose(0., 1.), pose(0., -3.), &tool).unwrap();
        let options = SweepOptions {
            tolerance: tol,
            ..Default::default()
        };
        assert!(matches!(
            swept_gouge(&scene, &tool, &cut, options).unwrap().status,
            SweepStatus::Violation { .. }
        ));
        scene.set_permitted_removal(&[
            RemovalCylinder::new(Point3::ZERO, Unit3::Z, 3., 1.).unwrap()
        ]);
        let report = swept_gouge(&scene, &tool, &cut, options).unwrap();
        assert!(matches!(report.status, SweepStatus::Clear), "{report:?}");
        for (x, z) in [(0.3, -2.), (0., -3.25), (3., -2.)] {
            let report = gouge(&scene, &tool, pose(x, z), tol).unwrap();
            assert!(report.gouging && report.depth > tol, "{report:?}");
        }
    }
}
