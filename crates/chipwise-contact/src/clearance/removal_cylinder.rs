//! Cutter clearance against the finished part with operation-local volumes removed.

use std::borrow::Cow;

use chipwise_cutter::{Assembly, Profile, ProfilePoint, ProfileSegment, SegmentRole};
use chipwise_geom::{Aabb3, Point3, RemovalCylinder, Unit3, Vec3};

use super::{
    narrow::{Distance, Precision, Separation, Witness, query_distance},
    scene::{DistanceSource, Obstacle},
    solid::{MAX_COORDINATE, PlacedTool, Solid, radial_scale},
    support::{ContactError, ToolPose, invalid},
};

const MAX_CELLS: usize = 40_000;
// A cell centre rarely lands inside a thin cut through the part's own
// boundary. After this many cells, look for a witness at the original part's
// deepest contact instead of spending the rest of the budget (#198).
const WITNESS_AFTER: usize = 1024;

// Columns for a scene whose removal was never prepared. Any tolerance gives
// certified air; a fine one leaves a thin unproven slice above each mouth.
const DEFAULT_HEADROOM_TOLERANCE: f64 = 0.01;

/// A cylindrical approach volume independently checked against a part. The
/// finite cutting allowances can overlap material, so they supply positions
/// and reach here, and never certify free space by themselves.
#[derive(Clone)]
pub(super) struct ClearColumn {
    bottom: Point3,
    axis: Vec3,
    radius: f64,
    part_top: f64,
    clearance: f64,
}

pub(super) fn pilot_columns(
    source: &dyn DistanceSource,
    assembly: &Assembly,
    removal: &[RemovalCylinder],
    tolerance: f64,
    simd: bool,
) -> Vec<ClearColumn> {
    let Some(bounds) = source.bounds().filter(|bounds| !bounds.is_empty()) else {
        return Vec::new();
    };
    let bands = assembly.bounding_cylinders();
    let cutter_radius = assembly.cutter().profile().max_radius();
    let guard = 64.0
        * f64::EPSILON
        * (1.0 + bounds.min.abs().max(bounds.max.abs()).max_element() + assembly.reach());
    removal
        .iter()
        .filter_map(|cylinder| {
            let axis = cylinder.axis_out().get();
            let tip = cylinder.mouth() - axis * cylinder.depth_mm();
            let support = Vec3::select(axis.cmpge(Vec3::ZERO), bounds.max, bounds.min);
            let part_top = (support - tip).dot(axis) + guard;
            let intersects_part_height = |band: &&chipwise_cutter::BoundingCylinder| {
                band.role == SegmentRole::NonCutting && band.z_low <= part_top
            };
            let low = bands
                .iter()
                .filter(intersects_part_height)
                .map(|band| band.z_low)
                .min_by(f64::total_cmp)?;
            let body_radius = bands
                .iter()
                .filter(intersects_part_height)
                .map(|band| band.r_max)
                .fold(0.0, f64::max);
            let orbit = (cylinder.radius_mm() - cutter_radius).max(0.0);
            // A small positive enclosure reserve reduces adaptive pose checks on
            // a helix; the full enlarged volume still has to clear the part.
            let reserve = tolerance.min(0.04) / 2.0;
            let radius = body_radius + orbit + reserve;
            checked_column(
                source,
                tip,
                cylinder.axis_out(),
                [low - reserve, part_top + reserve],
                radius,
                tolerance,
                simd,
            )
        })
        .collect()
}

pub(super) fn headroom_columns(
    source: &dyn DistanceSource,
    removal: &[RemovalCylinder],
    tolerance: f64,
    simd: bool,
) -> Vec<ClearColumn> {
    let Some(bounds) = source.bounds().filter(|bounds| !bounds.is_empty()) else {
        return Vec::new();
    };
    removal
        .iter()
        .filter_map(|cylinder| {
            let axis = cylinder.axis_out().get();
            let mouth = cylinder.mouth();
            let support = Vec3::select(axis.cmpge(Vec3::ZERO), bounds.max, bounds.min);
            let top = (support - mouth).dot(axis);
            // Leave a thin slice above the actual permission for the full
            // verifier. This only accelerates the independently clear headroom.
            let low = tolerance.min(0.1) / 8.0;
            if top <= low {
                return None;
            }
            checked_column(
                source,
                mouth,
                cylinder.axis_out(),
                [low, top + low],
                cylinder.radius_mm() + low,
                tolerance,
                simd,
            )
        })
        .collect()
}

fn checked_column(
    source: &dyn DistanceSource,
    origin: Point3,
    axis: Unit3,
    [low, high]: [f64; 2],
    radius: f64,
    tolerance: f64,
    simd: bool,
) -> Option<ClearColumn> {
    let placed = PlacedTool::new(ToolPose { tip: origin, axis });
    let profile = Profile::new(vec![
        ProfileSegment::Line {
            start: ProfilePoint::new(0.0, low),
            end: ProfilePoint::new(radius, low),
            role: SegmentRole::NonCutting,
        },
        ProfileSegment::Line {
            start: ProfilePoint::new(radius, low),
            end: ProfilePoint::new(radius, high),
            role: SegmentRole::NonCutting,
        },
    ])
    .ok()?;
    let enclosure = Solid::full_profile(&profile).ok()?;
    let checked = query_distance(
        source,
        &placed,
        &enclosure,
        None,
        Precision {
            tolerance,
            cutoff: 0.0,
            motion: false,
        },
        Separation {
            canceled: None,
            threshold_only: false,
            stop_below_cutoff: false,
            simd,
            cartesian: true,
            axial: None,
        },
    )
    .ok()?;
    (checked.lower >= 0.0
        && checked
            .witness
            .is_none_or(|(witness, _)| witness.distance >= 0.0))
    .then_some(ClearColumn {
        bottom: origin + axis.get() * low,
        axis: axis.get(),
        radius,
        part_top: high - low,
        clearance: checked.lower,
    })
}

/// Headroom near the tool: the prepared columns, or else default columns
/// limited to those the tool can reach, so that poses away from every mouth
/// keep the plain boundary query.
pub(super) fn headroom<'a>(
    obstacle: &'a Obstacle<'_>,
    removal: &[RemovalCylinder],
    placed: &PlacedTool,
    solid: &Solid,
    simd: bool,
) -> Cow<'a, [ClearColumn]> {
    if !obstacle.headroom_columns.is_empty() {
        return Cow::Borrowed(&obstacle.headroom_columns);
    }
    let tool = placed.bounds(solid);
    let near = |column: &&ClearColumn| {
        let top = column.bottom + column.axis * column.part_top;
        let radial = radial_scale(column.axis) * column.radius;
        Aabb3 {
            min: column.bottom.min(top) - radial,
            max: column.bottom.max(top) + radial,
        }
        .intersects(&tool)
    };
    let columns = obstacle.default_headroom.get_or_init(|| {
        headroom_columns(
            obstacle.source.as_ref(),
            removal,
            DEFAULT_HEADROOM_TOLERANCE,
            simd,
        )
    });
    if columns.iter().any(|column| !near(&column)) {
        Cow::Owned(columns.iter().filter(near).cloned().collect())
    } else {
        Cow::Borrowed(columns)
    }
}

impl ClearColumn {
    fn band_margin(&self, placed: &PlacedTool, low: f64, high: f64, radius: f64) -> f64 {
        let axis = placed.axis();
        let bottom = placed.tip() - self.bottom + axis * low;
        let top = placed.tip() - self.bottom + axis * high;
        let skew = axis.cross(self.axis).length();
        let lower = bottom.dot(self.axis).min(top.dot(self.axis)) - skew * radius;
        let height_clearance = lower - self.part_top;
        let radial = bottom
            .cross(self.axis)
            .length()
            .max(top.cross(self.axis).length())
            + radius;
        let side = self.radius - radial;
        let axial_gap = lower.min(side);
        let approach_clearance = if axial_gap >= 0.0 {
            self.clearance + axial_gap
        } else {
            // A band extending outside the column can use only the portion
            // of the certified clearance that exceeds its extension.
            self.clearance - chipwise_trig::hypot((-lower).max(0.0), (-side).max(0.0))
        };
        height_clearance.max(approach_clearance)
    }
}

pub(super) fn pilot_margin(columns: &[ClearColumn], placed: &PlacedTool, solid: &Solid) -> f64 {
    if columns.is_empty() {
        return f64::NEG_INFINITY;
    }
    solid
        .cylinders
        .iter()
        .map(|band| {
            columns
                .iter()
                .map(|column| {
                    let margin = column.band_margin(placed, band.z_low, band.z_high, band.r_max);
                    let scale = column.bottom.abs().max(placed.tip().abs()).max_element()
                        + band.z_high.abs();
                    margin - solid.roundoff(scale)
                })
                .fold(f64::NEG_INFINITY, f64::max)
        })
        .fold(f64::INFINITY, f64::min)
}

pub(super) fn distance(
    source: &dyn DistanceSource,
    placed: &PlacedTool,
    solid: &Solid,
    precision: Precision,
    separation: Separation<'_>,
    removal: &[RemovalCylinder],
    headroom: &[ClearColumn],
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
    let axis_slab = separation
        .axial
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
    let tool_bounds = placed.bounds(solid);
    let part_box_bound = box_distance_lower(bounds, tool_bounds).max(slab_distance_lower(
        axis_slab,
        solid.z_low,
        solid.z_high,
    )) - pad;
    if part_box_bound >= target {
        result.lower = part_box_bound;
        result.continuous_lower = part_box_bound;
        return Ok(result);
    }
    if headroom.is_empty()
        && removal.iter().all(|cylinder| {
            let axis = cylinder.axis_out().get();
            let mouth = cylinder.mouth();
            let end = mouth - axis * cylinder.depth_mm();
            let radial = radial_scale(axis) * cylinder.radius_mm() + Vec3::splat(pad);
            let allowed = Aabb3 {
                min: mouth.min(end) - radial,
                max: mouth.max(end) + radial,
            };
            !allowed.intersects(&tool_bounds)
        })
    {
        // With no allowed volume near the cutter, reuse the original
        // boundary sweep instead of subdividing correlated permissions.
        return query_distance(source, placed, solid, None, precision, separation);
    }
    let layers = layers(
        placed,
        solid,
        removal,
        headroom,
        axis_slab,
        precision.tolerance,
    );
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
                headroom,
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
                    if cells == MAX_CELLS - WITNESS_AFTER
                        && let Some((witness, local_point)) = part_witness(
                            source, placed, solid, precision, separation, removal, pad,
                        )?
                    {
                        result.witness = Some((witness, solid.feature_at(local_point)));
                        result.lower = f64::NEG_INFINITY;
                        result.continuous_lower = f64::NEG_INFINITY;
                        return Ok(result);
                    }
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
    if result.lower < precision.cutoff
        && cells > MAX_CELLS - WITNESS_AFTER
        && let Some((witness, local_point)) =
            part_witness(source, placed, solid, precision, separation, removal, pad)?
    {
        result.witness = Some((witness, solid.feature_at(local_point)));
        result.lower = f64::NEG_INFINITY;
    }
    result.continuous_lower = result.lower;
    Ok(result)
}

/// A witness of contact with the original part, kept only at a point of the
/// tool that lies deeper than the cutoff inside the part less its removal.
fn part_witness(
    source: &dyn DistanceSource,
    placed: &PlacedTool,
    solid: &Solid,
    precision: Precision,
    separation: Separation<'_>,
    removal: &[RemovalCylinder],
    pad: f64,
) -> Result<Option<(Witness, Point3)>, ContactError> {
    if !source.signed_distance_is_lipschitz() {
        return Ok(None);
    }
    let original = query_distance(source, placed, solid, None, precision, separation)?;
    let Some((witness, _)) = original
        .witness
        .filter(|(witness, _)| witness.distance < 0.0)
    else {
        return Ok(None);
    };
    Ok([witness.tool, witness.tool.midpoint(witness.obstacle)]
        .into_iter()
        .find_map(|point| {
            let local = placed.local(point);
            if solid.distance(local, true).0 > 0.0 || !source.contains(point) {
                return None;
            }
            let nearest = source.nearest_boundary(point)?;
            let depth = removal
                .iter()
                .map(|cylinder| cylinder.signed_distance(point))
                .fold(nearest.point.distance(point), f64::min);
            (-depth + pad < precision.cutoff).then_some((
                Witness {
                    obstacle: nearest.point,
                    tool: point,
                    face_id: nearest.face_id,
                    distance: -depth,
                    buried: true,
                },
                local,
            ))
        }))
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
    headroom: &[ClearColumn],
    axis_slab: Option<[f64; 2]>,
    tolerance: f64,
) -> Vec<Cell> {
    // Layers across a removal's point keep a cutter of the point's own shape
    // within it by a quarter of the tolerance: over a layer of height h its
    // radius grows by h tan a, and the cone's side lies at cos a to the
    // horizontal, a being the half-angle, so h sin a is the overshoot.
    const MAX_POINT_LAYERS: f64 = 512.0;
    let mut levels = Vec::new();
    // Avoid repeatedly subdividing a layer that straddles a cap. The cuts
    // are just partitions for the proof and leave the underlying tool intact.
    for &cylinder in removal {
        let axis = cylinder.axis_out().get();
        let dot = axis.dot(placed.axis());
        if dot.abs() > 0.95 {
            let mouth = (cylinder.mouth() - placed.tip()).dot(axis) / dot;
            let floor = mouth - cylinder.depth_mm() / dot;
            levels.extend([mouth, floor]);
            let point = cylinder.point_mm() / dot.abs();
            if point > 0.0 && tolerance > 0.0 {
                let (radius, length) = (cylinder.radius_mm(), cylinder.point_mm());
                let sin = radius / (radius * radius + length * length).sqrt();
                let step = tolerance / (4.0 * sin);
                let count = (point / step).ceil().clamp(1.0, MAX_POINT_LAYERS);
                let apex = floor - point * dot.signum();
                levels
                    .extend((1..count as usize).map(|k| floor + (apex - floor) * k as f64 / count));
                levels.push(apex);
            }
        }
    }
    for column in headroom {
        let dot = column.axis.dot(placed.axis());
        if dot.abs() > 0.95 {
            levels.push((column.bottom - placed.tip()).dot(column.axis) / dot);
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
            // A layer of a tapered band is no wider than the profile there.
            let r = solid
                .max_radius_between(lo, hi)
                .map_or(band.r_max, |r| r.min(band.r_max));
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
    headroom: &[ClearColumn],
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
            let rho = from.cross(axis).length().max(to.cross(axis).length()) + cell.radius;
            let tilt = placed.axis().cross(axis).length() * cell.radius;
            let enclosure = if cylinder.point_mm() > 0.0 {
                // The disc lies within rho of the axis between these levels.
                // The pointed volume's distance is convex there, so the
                // largest at a corner bounds it over the disc.
                let high = from.dot(axis).max(to.dot(axis)) + tilt;
                let low = from.dot(axis).min(to.dot(axis)) - tilt;
                [(0.0, low), (0.0, high), (rho, low), (rho, high)]
                    .into_iter()
                    .map(|(rho, z)| cylinder.meridian_signed_distance(rho, z))
                    .fold(f64::NEG_INFINITY, f64::max)
            } else {
                let mut radial = rho - cylinder.radius_mm();
                if cylinder.inner_radius_mm() > 0.0 {
                    // Every axis point of the tool slab projects onto this
                    // radial segment. Bound its *least* distance from the
                    // cylinder axis, then pay the full cutting radius.
                    let a = from.cross(axis);
                    let b = to.cross(axis);
                    let least = a.length().max(b.length()) - (b - a).length() - cell.radius;
                    radial = radial.max(cylinder.inner_radius_mm() - least.max(0.));
                }
                let axial = from
                    .dot(axis)
                    .max(to.dot(axis))
                    .max(-cylinder.depth_mm() - from.dot(axis).min(to.dot(axis)))
                    + tilt;
                chipwise_trig::hypot(radial.max(0.0), axial.max(0.0)) + radial.max(axial).min(0.0)
            };
            // The cylinder's signed distance is 1-Lipschitz. The box ball
            // can tighten the concentric disc bound after transverse splitting.
            -enclosure.min(cylinder.signed_distance(center_world) + radius)
        })
        .fold(
            slab_distance_lower(axis_slab, cell.min.z, cell.max.z),
            f64::max,
        )
        - pad;
    for column in headroom {
        let margin = column.band_margin(placed, cell.min.z, cell.max.z, cell.radius);
        if margin >= 0.0 {
            permitted = permitted.max(margin - pad);
        }
    }
    if permitted >= target {
        return Ok(Bound::Proven(permitted));
    }
    let local_center = Point3::ZERO.clamp(cell.min, cell.max);
    if chipwise_trig::hypot(local_center.x, local_center.y) > cell.radius + pad {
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
    let witness_margin = (cutter_distance <= 0.0 && -distance + pad < cutoff).then(|| {
        let to_permission = removal
            .iter()
            .map(|cylinder| cylinder.signed_distance(center_world))
            .fold(f64::INFINITY, f64::min);
        -distance.min(to_permission)
    });
    let can_witness = witness_margin.is_some_and(|margin| margin + pad < cutoff);
    // A nearest boundary point cannot prove an exterior gap until the cell
    // fits within that gap. Avoid winding and open-boundary probes on cells
    // that must split anyway and whose centres cannot witness penetration.
    if distance - radius - pad < target && !can_witness {
        return Ok(Bound::Refine(permitted));
    }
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
    if inside && let Some(margin) = witness_margin {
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
    chipwise_trig::hypot(chipwise_trig::hypot(half.x, half.y), half.z)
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
        ClearanceScene, ContactBackend, LinearMove, SweepOptions, SweepStatus, ToolPose, clearance,
        gouge, swept_gouge,
    };

    use super::super::test_support::{assembly, bore, box_mesh};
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
        scene.set_authorized_removal(chipwise_geom::removal::RemovalVolumes::from_cylinders(
            vec![RemovalCylinder::new(Point3::ZERO, Unit3::Z, 3., 1.).unwrap()],
        ));
        let report = swept_gouge(&scene, &tool, &cut, options).unwrap();
        assert!(matches!(report.status, SweepStatus::Clear), "{report:?}");
        for (x, z) in [(0.3, -2.), (0., -3.25), (3., -2.)] {
            let report = gouge(&scene, &tool, pose(x, z), tol).unwrap();
            assert!(report.gouging && report.depth > tol, "{report:?}");
        }
    }

    #[test]
    fn annular_motion_cannot_cross_the_protected_core() {
        let part = box_mesh(Point3::new(-6., -6., -5.), Point3::new(6., 6., 0.));
        let tool = Cutter::new(CutterShape::Flat { diameter: 1. }, 1.).unwrap();
        let pose = |x| ToolPose {
            tip: Point3::new(x, 0., -2.),
            axis: Unit3::Z,
        };
        let cut = LinearMove::for_gouge(pose(-4.), pose(4.), &tool).unwrap();
        let solid = RemovalCylinder::new(Point3::ZERO, Unit3::Z, 3., 5.).unwrap();
        let mut scene = ClearanceScene::new();
        scene.add_part("target", &part, 0., 0.).unwrap();
        for (permission, allowed) in [(solid, true), (solid.with_inner_radius(3.).unwrap(), false)]
        {
            scene.set_authorized_removal(chipwise_geom::removal::RemovalVolumes::from_cylinders(
                vec![permission],
            ));
            let report = swept_gouge(
                &scene,
                &tool,
                &cut,
                SweepOptions {
                    tolerance: 0.05,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(
                matches!(report.status, SweepStatus::Clear),
                allowed,
                "{report:?}"
            );
            assert_eq!(
                gouge(&scene, &tool, pose(0.), 0.05).unwrap().gouging,
                !allowed
            );
            assert!(!gouge(&scene, &tool, pose(4.), 0.05).unwrap().gouging);
        }
    }

    #[test]
    fn thread_clearance_preserves_proofs_and_fallback_across_backends() {
        let part = bore();
        let tool = Cutter::new(CutterShape::Flat { diameter: 1.4 }, 1.2).unwrap();
        let assembly = assembly(tool.clone(), 12.0, 1.1);
        let permission = RemovalCylinder::new(-Point3::Z, Unit3::Z, 4.0, 1.8).unwrap();
        let pose = |x, z| ToolPose {
            tip: Point3::new(x, 0.0, z),
            axis: Unit3::Z,
        };
        let [scalar, simd] = [ContactBackend::Scalar, ContactBackend::Simd].map(|backend| {
            let mut scene = ClearanceScene::with_backend(backend);
            scene.add_part("target", &part, 0.0, 0.0).unwrap();
            let ordinary = gouge(&scene, &tool, pose(3.0, -4.0), 0.05).unwrap();
            scene.set_authorized_removal(chipwise_geom::removal::RemovalVolumes::from_cylinders(
                vec![permission],
            ));
            let outside = gouge(&scene, &tool, pose(3.0, -4.0), 0.05).unwrap();
            assert!(outside.gouging);
            assert_eq!(
                serde_json::to_vec(&outside).unwrap(),
                serde_json::to_vec(&ordinary).unwrap()
            );

            scene.prepare_removal_clearance(&assembly, 0.05);
            assert_eq!(scene.obstacles[0].pilot_columns.len(), 1);
            assert_eq!(scene.obstacles[0].headroom_columns.len(), 1);
            let pilot = clearance(&scene, &assembly, pose(0.0, -4.0), 0.05).unwrap();
            let headroom = gouge(&scene, &tool, pose(0.0, -1.5), 0.05).unwrap();
            assert!(pilot.ok && !headroom.gouging);
            serde_json::to_vec(&(outside, pilot, headroom)).unwrap()
        });
        assert_eq!(scalar, simd);
    }
}
