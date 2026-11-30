//! Local cutter-footprint height queries against the incoming snapshot.

use chipwise_geom::{Aabb2, Point2, Vec2};
use chipwise_stockview::{Grid2, PlaneFrame, StockError, StockView};

pub(super) struct StockLevels {
    pub(super) surface: Option<f64>,
    pub(super) tip_at_contact: Option<f64>,
}

pub(super) fn levels(
    stock: &dyn StockView,
    frame: &PlaneFrame,
    center: Point2,
    radius: f64,
    point_angle: Option<f64>,
    edge_tolerance: f64,
) -> Result<StockLevels, StockError> {
    sample_levels(stock, frame, center, radius, point_angle, edge_tolerance, 9)
}

pub(super) fn pilot_levels(
    stock: &dyn StockView,
    frame: &PlaneFrame,
    center: Point2,
    radius: f64,
    tolerance: f64,
) -> Result<Option<StockLevels>, StockError> {
    // Inspect the pilot at the transverse planning tolerance. Odd grids
    // retain the centre ray.
    let side = ((2.0 * radius / tolerance).ceil() as usize | 1).max(9);
    if side > 257 {
        return Ok(None);
    }
    sample_levels(stock, frame, center, radius, None, 0.0, side).map(Some)
}

fn sample_levels(
    stock: &dyn StockView,
    frame: &PlaneFrame,
    center: Point2,
    radius: f64,
    point_angle: Option<f64>,
    edge_tolerance: f64,
    side: usize,
) -> Result<StockLevels, StockError> {
    // Cover both the centre and the annulus, which may still need machining
    // when a pilot has opened the centre. The outer ring of cell centres lies
    // just inside the wall. The exact swept clearance check follows this query.
    let half_width = Vec2::splat(radius);
    let grid = Grid2::new(
        Aabb2 {
            min: center - half_width,
            max: center + half_width,
        },
        [side, side],
    )?;
    let heights = stock.heightfield(frame, grid)?;
    let slope = match point_angle {
        Some(angle) if angle < std::f64::consts::PI => 1.0 / (angle / 2.0).tan(),
        _ => 0.0,
    };
    let mut surface = None;
    let mut tip_at_contact = None;
    for (index, height) in heights.heights_mm.iter().copied().enumerate() {
        let Some(height) = height else { continue };
        let Some(at) = grid.center(index % side, index / side) else {
            continue;
        };
        let distance = at.distance(center);
        if distance <= radius {
            surface = Some(surface.map_or(height, |top: f64| top.max(height)));
            // A ray too close to the nominal wall can include material
            // outside it in the reconstructed stock. Ignore that tolerance
            // band when deciding that a previous pass finished this hole.
            if distance <= (radius - edge_tolerance).max(0.0) {
                let contact = height - distance * slope;
                tip_at_contact = Some(tip_at_contact.map_or(contact, |top: f64| top.max(contact)));
            }
        }
    }
    Ok(StockLevels {
        surface,
        tip_at_contact,
    })
}
