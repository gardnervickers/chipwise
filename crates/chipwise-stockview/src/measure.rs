//! Measurements of a stock model that no planner asks for. The tests of the
//! models and of the chart sections read them, so they are functions over a
//! model and not part of [StockView](crate::StockView).

use std::sync::Arc;

use chipwise_cutter::Profile;
use chipwise_geom::{Aabb2, TriMesh};

use crate::{
    Bitmap, CylinderChart, CylinderSection, DropField, Grid2, PlaneFrame, RestRegion, Result,
    StockModel, rest, section, views,
};

/// How far a cutter can drop onto the stock at each cell of a plane grid.
pub fn drop_field(
    model: &impl StockModel,
    frame: &PlaneFrame,
    grid: Grid2,
    cutter: &Profile,
    allowance: f64,
) -> Result<Arc<DropField>> {
    views::drop_field(model, frame, grid, cutter, allowance)
}

/// Occupancy at the cell centres of a plane rectangle.
pub fn section_raster(
    model: &impl StockModel,
    frame: &PlaneFrame,
    domain: Aabb2,
    pitch: f64,
) -> Result<Arc<Bitmap>> {
    section::plane_bitmap(model, frame, domain, pitch)
}

/// The stock's section on a cylinder, as loops in unrolled coordinates.
pub fn cylinder_section(
    model: &impl StockModel,
    chart: &CylinderChart,
    axial_clip: Option<[f64; 2]>,
    pitch: f64,
) -> Result<Arc<CylinderSection>> {
    section::cylinder(model, chart, axial_clip, pitch)
}

/// Occupancy at the cell centres of a cylinder, one full turn.
pub fn cylinder_section_raster(
    model: &impl StockModel,
    chart: &CylinderChart,
    axial_domain: [f64; 2],
    pitch: f64,
) -> Result<Arc<Bitmap>> {
    section::cylinder_bitmap(model, chart, axial_domain, pitch)
}

/// Excess stock over the whole part. Planners ask for it inside a box, with
/// [StockView::rest_regions_in](crate::StockView::rest_regions_in).
pub fn rest_regions(
    model: &impl StockModel,
    part: &TriMesh,
    tolerance: f64,
) -> Result<Vec<RestRegion>> {
    rest::regions(model, part, tolerance)
}
