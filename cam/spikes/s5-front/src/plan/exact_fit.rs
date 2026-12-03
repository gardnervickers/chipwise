//! Cutter-relative width of enclosed cavities, measured from protected walls.

use clipper2_rust::{EndType, JoinType, PointD, inflate_paths_d};

use crate::{
    section::{Point, Section},
    tolerance::band,
};

use super::{field::Polygon, fronts_pde::area, geometry::sub, pocket::contains};

const OFFSET_PRECISION: i32 = 8;

pub(super) struct ExactFit {
    pub(super) cavity: Polygon,
    pub(super) clearance_in_radii: f64,
}

pub(super) fn enclosed_cavities(section: &Section, radius: f64) -> Vec<ExactFit> {
    let band_in_radii = band(section, radius) / radius;
    let (holes, islands): (Vec<_>, Vec<_>) = section
        .protected_polylines
        .iter()
        .filter_map(|ring| {
            let signed_area = area(ring);
            (signed_area != 0.0).then_some((ring, signed_area))
        })
        .partition(|&(_, signed_area)| signed_area < 0.0);
    let mut cavities: Vec<_> = holes.iter().map(|&(ring, _)| vec![ring]).collect();
    for (island, _) in islands {
        // Only the nearest enclosing hole owns this island. A hole inside the
        // island is a separate cavity with its own width.
        if let Some((parent, _)) = holes
            .iter()
            .enumerate()
            .filter(|&(_, (ring, _))| contains(ring, island[0]))
            .max_by(|(_, (_, a)), (_, (_, b))| a.total_cmp(b))
        {
            cavities[parent].push(island);
        }
    }
    cavities
        .into_iter()
        .filter_map(|rings| {
            let clearance_in_radii = clearance(&rings, radius, band_in_radii)?;
            let rings: Vec<_> = rings.into_iter().cloned().collect();
            Some(ExactFit {
                cavity: Polygon::new(&rings),
                clearance_in_radii,
            })
        })
        .collect()
}

fn clearance(rings: &[&Vec<Point>], radius: f64, band_in_radii: f64) -> Option<f64> {
    let anchor = rings[0][0];
    // Reverse the protected winding to make the cavity the solid being
    // eroded. In cutter-radius units the erosion limits are 1 ± band.
    let paths = rings
        .iter()
        .map(|ring| {
            ring.iter()
                .rev()
                .map(|&p| {
                    let [x, y] = sub(p, anchor);
                    PointD::new(x / radius, y / radius)
                })
                .collect()
        })
        .collect();
    let fits = |inset: f64| {
        !inflate_paths_d(
            &paths,
            -inset,
            JoinType::Round,
            EndType::Polygon,
            2.0,
            OFFSET_PRECISION,
            band_in_radii / 256.0,
        )
        .is_empty()
    };
    let mut low = (1.0 - band_in_radii).max(0.0);
    let mut high = 1.0 + band_in_radii;
    // An inset that collapses to a line has no output polygon. Probe two
    // grid units inside each limit so a collapsed inset at the band edge
    // is treated as outside the strict band.
    let grid_allowance = 2.0 * 10.0_f64.powi(-OFFSET_PRECISION);
    if fits(high - grid_allowance) || !fits(low + grid_allowance) {
        return None;
    }
    // The last nonempty erosion bounds the largest inscribed disk.
    for _ in 0..12 {
        let mid = (low + high) / 2.0;
        if fits(mid) {
            low = mid;
        } else {
            high = mid;
        }
    }
    Some(low + high - 2.0)
}
