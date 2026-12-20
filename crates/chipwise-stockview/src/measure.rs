//! Measurements over immutable stock, including support in a caller-defined
//! partition and sampled fields for inspection.

mod cells;

pub(crate) use cells::analytic_box_support;
pub use cells::{Basis, Cell, CellEvidence, Cells, Support, Truth, cells};

use std::sync::Arc;

use chipwise_cutter::Profile;
use chipwise_geom::{Aabb2, ChartGeometry, TriMesh, Unit3};

use crate::{
    Bitmap, CylinderChart, CylinderSection, DropField, Engagement, EngagementDensity,
    EngagementSummary, Grid2, PlaneFrame, Pose, RestRegion, Result, StockModel, StockView,
    engagement, rest, section, views,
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

/// Occupancy at the cell centres of a chart level in its own coordinates.
/// Rows wrap when the domain spans exactly one Y period. Planners sample
/// individual fibres with [StockView::material_intervals_on].
pub fn section_on(
    model: &impl StockModel,
    chart: &dyn ChartGeometry,
    depth: f64,
    domain: Aabb2,
    pitch: f64,
) -> Result<Arc<Bitmap>> {
    section::chart_bitmap(model, chart, depth, domain, pitch)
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

/// The single-pose and summarised forms of engagement. Planners ask for many
/// poses at once, with [StockView::engagement_batch]; the tests of the
/// engagement model read these.
pub trait Engage: StockView {
    /// Engagement of a cutter at one pose.
    fn engagement(
        &self,
        cutter: &Profile,
        pose: Pose,
        heading: Unit3,
        density: EngagementDensity,
    ) -> Result<Engagement>;

    /// Leading-surface engagement at each pose, summarised. Results keep the
    /// order, density and per-pose errors of the batch query. An empty query
    /// returns an empty result without validating the density.
    fn engagement_summary_batch(
        &self,
        cutter: &Profile,
        queries: &[(Pose, Unit3)],
        density: EngagementDensity,
    ) -> Vec<Result<EngagementSummary>>;
}

impl<M: StockModel> Engage for M {
    fn engagement(
        &self,
        cutter: &Profile,
        pose: Pose,
        heading: Unit3,
        density: EngagementDensity,
    ) -> Result<Engagement> {
        engagement::Prepared::cached(self, cutter, density)?.at(self, pose, heading)
    }

    fn engagement_summary_batch(
        &self,
        cutter: &Profile,
        queries: &[(Pose, Unit3)],
        density: EngagementDensity,
    ) -> Vec<Result<EngagementSummary>> {
        engagement::Prepared::batch(self, cutter, queries, density, |prepared, pose, heading| {
            prepared.summary_at(self, pose, heading)
        })
    }
}

#[cfg(test)]
mod cells_tests;
