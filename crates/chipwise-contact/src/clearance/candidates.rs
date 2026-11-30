//! Conservative oriented bounds for a mesh scan.
//!
//! The union of the profile's closed axial bands encloses the tool solid.
//! For a point at distance at most `d >= 0` from that solid, a nearest tool
//! point belongs to some band. The obstacle point is within `r + d` of
//! that band's axis segment and inside its world box expanded by `d`.
//! Interior points already satisfy both tests at `d = 0`.
//!
//! For a signed upper bound `-d < 0`, a point can attain it only if it
//! lies inside the solid at depth at least `d`. The two axial end planes
//! and the radial exit at the same height each bound this depth from
//! above. Thus the candidate bands can be clipped inward from the solid's
//! end planes by `d` and their individual radii reduced by `d`.
//! Roundoff widens all tests before either pruning step.
//!
//! A sampled boundary point provides the upper bound, so a discarded
//! triangle cannot improve it or reduce the certified minimum. Burial
//! probes and the interval certificate still use their original checks.

use chipwise_geom::{Aabb3, Bvh, Point3};

use super::{
    scene::BoundaryTriangle,
    solid::{PlacedTool, Solid, radial_scale},
    support::{ContactError, invalid},
};

pub(super) fn visit(
    bvh: &Bvh<'_>,
    placed: &PlacedTool,
    solid: &Solid,
    bounds: &Aabb3,
    upper: f64,
    visitor: &mut dyn FnMut(BoundaryTriangle),
) -> Result<(), ContactError> {
    let tip = placed.tip();
    let radial = radial_scale(placed.axis());
    let scale = bounds.min.abs().max(bounds.max.abs()).max(tip.abs());
    let guard = solid.roundoff(scale.max_element());
    let pad = upper.max(0.0) + guard;
    let depth = (-upper - guard).max(0.0);
    let axial = radial.min_element() == 0.0;
    let mut indices = Vec::new();
    let mut band_indices = Vec::new();
    let mesh = bvh.mesh();
    for (index, band) in solid.cylinders.iter().enumerate() {
        // A radial shoulder or cap is already covered when an adjacent
        // band at the same height reaches at least as far.
        if band.z_low == band.z_high
            && (index.checked_sub(1).and_then(|i| solid.cylinders.get(i)))
                .into_iter()
                .chain(solid.cylinders.get(index + 1))
                .any(|adjacent| {
                    adjacent.z_low != adjacent.z_high
                        && adjacent.z_low <= band.z_low
                        && adjacent.z_high >= band.z_high
                        && adjacent.r_max >= band.r_max
                })
        {
            continue;
        }
        let lo = band.z_low.max(solid.z_low + depth);
        let hi = band.z_high.min(solid.z_high - depth);
        let radius = band.r_max - depth;
        if lo > hi || radius < 0.0 {
            continue;
        }
        let a = placed.part(Point3::Z * lo);
        let b = placed.part(Point3::Z * hi);
        let extent = radial * radius + pad;
        let band_bounds = Aabb3 {
            min: (a.min(b) - extent).max(bounds.min),
            max: (a.max(b) + extent).min(bounds.max),
        };
        if !band_bounds.min.cmple(band_bounds.max).all() {
            continue;
        }
        if axial {
            bvh.triangles_in_aabb(&band_bounds, &mut band_indices)
        } else {
            bvh.triangles_near_segment_cylinder(a, b, radius + pad, &mut band_indices)
        }
        .map_err(|error| invalid(tip, error.to_string()))?;
        if !axial {
            band_indices.retain(|&index| {
                mesh.triangle(index).is_some_and(|[a, b, c]| {
                    band_bounds.min.cmple(a.max(b).max(c)).all()
                        && a.min(b).min(c).cmple(band_bounds.max).all()
                })
            });
        }
        indices.append(&mut band_indices);
    }
    indices.sort_unstable();
    indices.dedup();
    for index in indices {
        if let Some(vertices) = mesh.triangle(index) {
            visitor(BoundaryTriangle {
                vertices,
                face_id: Some(mesh.face_of()[index as usize]),
            });
        }
    }
    Ok(())
}
