//! Planning queries over immutable part-frame stock snapshots.
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate self as chipwise_stockview;

#[cfg(test)]
#[path = "../tests/support/mod.rs"]
mod fixtures;

mod analytic;
mod analytic_shell;
mod clearance;
mod commit;
mod engagement;
mod rest;
mod section;
mod views;

pub use analytic::{AnalyticStock, StockBlank};
pub use clearance::{
    LocalClearanceStats, LocalStockClearance, SourceLog, SourceRead, StockAbove, StockDistance,
    StockScenes, swept_stock_above, swept_stock_clear,
};
pub use commit::{
    CommitOptions, CommitRecord, DexelStock, StockContact, StockTimingSummary, ToolTable,
};
pub use engagement::{
    AngleInterval, BandResolution, Engagement, EngagementBand, EngagementDensity,
    EngagementHeading, EngagementSample, EngagementSeries, EngagementSummary,
    EngagementSummarySample,
};
pub use rest::RestRegion;
pub use section::{CylinderChart, CylinderSection, PeriodicComponent, PeriodicLoop, PlaneSection};
pub use views::{Bitmap, DropField, Grid2, HeightField};

pub use chipwise_cutter::{Assembly, Profile};
pub use chipwise_dexel::stock::Settings as DexelSettings;
pub use chipwise_toolpath::{Pose, ToolId, Toolpath};

use chipwise_contact::ContactBackend;
use chipwise_geom::{Aabb2, Aabb3, Chart, ChartGeometry, Part, Point3, Rigid, TriMesh, Unit3};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fmt,
    sync::{Arc, Mutex, OnceLock},
};

pub type PlaneFrame = Rigid<Chart, Part>;

/// The side of the current material boundary and an optional certified lower
/// bound on distance to it, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Occupancy {
    pub inside: bool,
    pub distance_lower_bound_mm: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum StockError {
    InvalidInput(&'static str),
    LimitExceeded(&'static str),
    Toolpath(Vec<chipwise_toolpath::ValidationError>),
    UnknownTool(ToolId),
    MissingSpindleSpeed,
    UnsupportedProfile { tool: ToolId, detail: String },
    AnalyticCommit,
    Geometry(String),
    Simulation(String),
}

impl fmt::Display for StockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(reason) | Self::LimitExceeded(reason) => f.write_str(reason),
            Self::Toolpath(errors) => {
                write!(f, "Invalid stock toolpath")?;
                for error in errors {
                    write!(f, "\n{error}")?;
                }
                Ok(())
            }
            Self::UnknownTool(tool) => write!(f, "No assembly for tool {}", tool.0),
            Self::MissingSpindleSpeed => f.write_str("Per-revolution feed requires spindle RPM"),
            Self::UnsupportedProfile { tool, detail } => write!(f, "Tool {}: {detail}", tool.0),
            Self::AnalyticCommit => {
                f.write_str("Convert with DexelStock::from_analytic before committing")
            }
            Self::Geometry(reason) | Self::Simulation(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for StockError {}
type Result<T> = std::result::Result<T, StockError>;

pub use chipwise_dexel::stock::planning::{
    CutterColumnAudit, CutterColumnVerdict, FlatCutterSweep,
};

/// Part-frame planning queries. Returned views share immutable cached data.
pub trait StockView: Send + Sync {
    fn occupied(&self, point: Point3) -> Result<Occupancy>;

    /// Classifies independent points in input order, including per-point errors.
    fn occupied_batch(&self, points: &[Point3]) -> Vec<Result<Occupancy>> {
        points.iter().map(|&point| self.occupied(point)).collect()
    }

    fn heightfield(&self, frame: &PlaneFrame, grid: Grid2) -> Result<Arc<HeightField>>;
    fn drop_field(
        &self,
        frame: &PlaneFrame,
        grid: Grid2,
        cutter: &Profile,
        allowance: f64,
    ) -> Result<Arc<DropField>>;
    fn section(
        &self,
        frame: &PlaneFrame,
        clip: Option<Aabb2>,
        pitch: f64,
    ) -> Result<Arc<PlaneSection>>;
    /// Project all material above the chart plane onto it. This includes
    /// overhangs that a cutter at the plane would pass through on approach.
    fn section_above(&self, frame: &PlaneFrame, pitch: f64) -> Result<Arc<PlaneSection>>;
    /// [Self::section_above] inside a chart rectangle. Only the rectangle is
    /// sampled, and material is cut off at its edges as in [Self::section].
    fn section_above_in(
        &self,
        frame: &PlaneFrame,
        clip: Aabb2,
        pitch: f64,
    ) -> Result<Arc<PlaneSection>>;
    /// The farthest a point can lie from the modelled surface and still be
    /// placed on the wrong side of it, in millimetres. Zero for an exact
    /// model.
    ///
    /// A sampled model cannot tell a plane it was cut to from a skin thinner
    /// than this. Read at such a plane, [Self::section] and
    /// [Self::section_above] may report the whole cut floor as standing or
    /// as gone, depending on where the plane falls on the model's grid. To
    /// ask what a cut at a depth left, read this far above the depth.
    fn sampling_error(&self) -> f64;
    fn section_raster(&self, frame: &PlaneFrame, domain: Aabb2, pitch: f64) -> Result<Arc<Bitmap>>;
    fn cylinder_section(
        &self,
        chart: &CylinderChart,
        axial_clip: Option<[f64; 2]>,
        pitch: f64,
    ) -> Result<Arc<CylinderSection>>;
    fn cylinder_section_raster(
        &self,
        chart: &CylinderChart,
        axial_domain: [f64; 2],
        pitch: f64,
    ) -> Result<Arc<Bitmap>>;
    /// Sample stock at the cell centres of a chart level in its own coordinates.
    /// Rows wrap when the domain spans exactly one Y period.
    fn section_on(
        &self,
        chart: &dyn ChartGeometry,
        depth: f64,
        domain: Aabb2,
        pitch: f64,
    ) -> Result<Arc<Bitmap>> {
        section::chart_bitmap(self, chart, depth, domain, pitch)
    }

    /// Sample stock along chart Y at fixed chart X. Adjacent occupied cells form
    /// ordered intervals clipped to the supplied range. The parameter stays
    /// unwrapped across a periodic seam. A feature smaller than the cell pitch
    /// can fall between samples.
    fn material_intervals_on(
        &self,
        chart: &dyn ChartGeometry,
        depth: f64,
        fixed: f64,
        limits: [f64; 2],
        pitch: f64,
    ) -> Result<Vec<[f64; 2]>> {
        section::material_intervals(self, chart, depth, fixed, limits, pitch)
    }

    fn rest_regions(&self, part: &TriMesh, tolerance: f64) -> Result<Vec<RestRegion>>;

    /// Identify excess stock within a part-frame box using the stock's native
    /// sampling pitch. Components can be split at the queried box's boundary.
    fn rest_regions_in(
        &self,
        part: &TriMesh,
        tolerance: f64,
        bounds: Aabb3,
    ) -> Result<Vec<RestRegion>> {
        if bounds.is_empty() {
            return Ok(Vec::new());
        }
        // An external implementation can conservatively return intersecting
        // components if it cannot restrict the underlying classification.
        Ok(self
            .rest_regions(part, tolerance)?
            .into_iter()
            .filter(|region| bounds.intersects(&region.bounds))
            .collect())
    }
    fn engagement(
        &self,
        cutter: &Profile,
        pose: Pose,
        heading: Unit3,
        density: EngagementDensity,
    ) -> Result<Engagement>;

    /// Evaluates independent poses and headings for the same cutter and density.
    fn engagement_batch(
        &self,
        cutter: &Profile,
        queries: &[(Pose, Unit3)],
        density: EngagementDensity,
    ) -> Vec<Result<Engagement>> {
        queries
            .iter()
            .map(|&(pose, heading)| self.engagement(cutter, pose, heading, density))
            .collect()
    }

    /// Return engaged flank bands above `height` for lateral tool travel.
    /// Results retain the sample order and errors of [`Self::engagement_batch`].
    fn engaged_flanks_above(
        &self,
        cutter: &Profile,
        queries: &[(Pose, Unit3)],
        density: EngagementDensity,
        height: f64,
    ) -> Vec<Result<Vec<EngagementBand>>> {
        self.engagement_batch(cutter, queries, density)
            .into_iter()
            .map(|result| {
                result.map(|engagement| {
                    engagement
                        .bands
                        .into_iter()
                        .filter(|band| {
                            engagement.ae_mm.is_some()
                                && band.sample_z_mm > height
                                && band.axial_mm[0] < band.axial_mm[1]
                                && !band.angles.is_empty()
                        })
                        .collect()
                })
            })
            .collect()
    }

    /// A part-frame enclosure for current material. An empty snapshot has
    /// no enclosure. Implementations may return the original blank bounds.
    fn conservative_bounds(&self) -> Result<Option<Aabb3>> {
        use chipwise_contact::DistanceSource;
        self.distance_source().map(|source| source.bounds())
    }

    /// Sample leading-surface engagement independently at each pose on this
    /// snapshot. Headings are part-frame tip travel directions. Results use
    /// the order, density and per-pose errors of [`Self::engagement_batch`].
    /// The optional path step is validated here and only used for path queries.
    /// An empty query returns an empty result without validating the density.
    fn engagement_summary_batch(
        &self,
        cutter: &Profile,
        queries: &[(Pose, Unit3)],
        density: EngagementDensity,
    ) -> Vec<Result<EngagementSummary>> {
        self.engagement_batch(cutter, queries, density)
            .into_iter()
            .map(|result| result.map(|engagement| EngagementSummary::from(&engagement)))
            .collect()
    }

    fn distance_source(&self) -> Result<StockDistance<'_>>;

    /// Prepare clearance scenes over this immutable stock snapshot.
    fn clearance_scenes(&self, backend: ContactBackend) -> Result<Arc<StockScenes<'_>>> {
        StockScenes::new(self.distance_source()?, backend).map(Arc::new)
    }

    /// [Self::distance_source] that records every question it is asked, and
    /// its answer, in `log`.
    fn logged_distance_source(&self, log: SourceLog) -> Result<StockDistance<'_>> {
        self.distance_source().map(|source| source.logged(log))
    }

    /// Fresh clearance scenes whose stock records every question it is asked,
    /// and its answer, in `log`. Unlike [Self::clearance_scenes] they share no
    /// state with other callers, so no answer comes from another query.
    fn logged_clearance_scenes(
        &self,
        backend: ContactBackend,
        log: SourceLog,
    ) -> Result<Arc<StockScenes<'_>>> {
        StockScenes::new(self.logged_distance_source(log)?, backend).map(Arc::new)
    }

    /// Bounds enclosing the current part-frame material, or `None` if empty.
    /// Native snapshots can answer this without constructing a boundary mesh.
    fn clearance_bounds(&self) -> Result<Option<Aabb3>> {
        use chipwise_contact::DistanceSource;
        Ok(self.distance_source()?.bounds())
    }

    /// True when the closed box is certified free of stock. A false result
    /// is inconclusive and also covers snapshots without a local certificate.
    fn excludes_box(&self, _bounds: Aabb3) -> bool {
        false
    }

    /// True when the closed cylinder between two distinct Cartesian-aligned
    /// endpoints is certified free of stock. False leaves clearance unresolved.
    fn excludes_axial_cylinder(&self, _start: Point3, _end: Point3, _radius: f64) -> bool {
        false
    }

    /// An enclosing box available without constructing the sampled boundary.
    /// When unavailable, callers can use the bounds of the distance source.
    fn local_clearance_bounds(&self) -> Option<Aabb3> {
        None
    }

    /// Cheap native occupancy bounds for an entry refusal probe. These must
    /// equal the distance-source bounds, so generated access paths match.
    fn entry_probe_bounds(&self) -> Option<Aabb3> {
        None
    }

    /// Project the initial blank onto this part-frame axis to propose entry
    /// heights. The linker independently checks the resulting motion against
    /// the current stock. An unsupported estimate falls back to the enclosure.
    fn entry_support_height(&self, _axis: Unit3) -> Option<f64> {
        None
    }

    /// Prove that the interior of a box contains no remaining stock.
    /// False leaves the query inconclusive. Callers pad closed swept bounds.
    fn excludes_clearance_box(&self, _bounds: Aabb3) -> bool {
        false
    }

    /// Prove that prior cutting motion removed the entire closed box.
    /// Available independently of dexel sampling for finishing stock checks.
    fn cutting_history_covers_box(&self, _bounds: Aabb3) -> bool {
        false
    }

    /// Replay canonical motion and return a successor without changing this snapshot.
    /// Report replay collisions on the successor through [Self::last_commit]
    /// or return a commit error.
    fn commit(
        &self,
        toolpath: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Result<Arc<dyn StockView>>;

    /// Replay a prepared audit move. Native dexel snapshots update only
    /// pages with changed columns. Other stock models use ordinary replay.
    fn commit_prepared(
        &self,
        toolpath: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Result<Arc<dyn StockView>> {
        self.commit(toolpath, tools, options)
    }

    /// The replay record for the commit that produced this snapshot, if available.
    fn last_commit(&self) -> Option<&CommitRecord> {
        None
    }

    /// Audit cutter contact against the native dexel intervals, when available.
    fn audit_flat_cutter(&self, _motion: FlatCutterSweep) -> CutterColumnAudit {
        CutterColumnAudit::unresolved()
    }
}

const MAX_CELLS: usize = 64_000_000;

trait Model: Sync + Sized {
    fn bounds(&self) -> Aabb3;
    fn entry_probe_bounds(&self) -> Option<Aabb3> {
        None
    }
    fn pitch(&self) -> f64;
    /// A point's vote on each grid is read at the nearest transverse ray, at
    /// most half a cell diagonal away.
    fn sampling_error(&self) -> f64 {
        self.pitch() / 2.0_f64.sqrt()
    }
    fn native_dimensions(&self) -> Option<[usize; 3]> {
        None
    }
    fn occupancy(&self, point: Point3) -> Occupancy;

    fn occupancy_batch(&self, points: &[Point3]) -> Vec<Result<Occupancy>> {
        points
            .iter()
            .map(|&point| checked_occupancy(point, || self.occupancy(point)))
            .collect()
    }

    fn contains(&self, point: Point3) -> bool {
        self.occupancy(point).inside
    }

    fn contains_batch(&self, points: &[Point3], inside: &mut [bool]) {
        for (&point, inside) in points.iter().zip(inside) {
            *inside = point.is_finite() && self.contains(point);
        }
    }

    fn height(&self, point: Point3, direction: Unit3) -> Result<Option<f64>>;

    fn has_material_above(&self, point: Point3, direction: Unit3) -> Result<bool> {
        Ok(self.height(point, direction)?.is_some_and(|z| z >= 0.0))
    }

    fn cache(&self) -> &Cache;

    fn owned_occupancy(&self) -> Arc<dyn clearance::Occupied>;

    fn is_empty(&self) -> bool {
        false
    }

    fn exterior_radius(&self, point: Point3, distance: f64) -> f64;
    fn excludes_box(&self, _bounds: Aabb3) -> bool {
        false
    }

    fn cutting_history_covers_box(&self, _bounds: Aabb3) -> bool {
        false
    }

    fn excludes_axial_cylinder(&self, _start: Point3, _end: Point3, _radius: f64) -> bool {
        false
    }

    fn dexel_blank(&self) -> Option<StockBlank> {
        None
    }

    fn analytic(&self) -> Option<&AnalyticStock> {
        None
    }

    fn mesh(&self) -> Result<Option<TriMesh>>;

    fn commit(
        &self,
        _path: &Toolpath,
        _tools: &ToolTable,
        _options: CommitOptions,
    ) -> Result<Arc<dyn StockView>> {
        Err(StockError::AnalyticCommit)
    }

    fn commit_prepared(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Result<Arc<dyn StockView>> {
        Model::commit(self, path, tools, options)
    }

    fn last_commit(&self) -> Option<&CommitRecord> {
        None
    }

    fn audit_flat_cutter(&self, _motion: FlatCutterSweep) -> CutterColumnAudit {
        CutterColumnAudit::unresolved()
    }
}

#[derive(Default)]
struct Cache {
    heights: Cached<HeightField>,
    drops: Cached<DropField>,
    planes: Cached<PlaneSection>,
    cylinders: Cached<CylinderSection>,
    bitmaps: Cached<Bitmap>,
    engagement: Cached<engagement::Prepared>,
    cutting_history: OnceLock<chipwise_dexel::stock::planning::CuttingReplay>,
    entry_probe_bounds: OnceLock<Option<Aabb3>>,
    clearance: Arc<ClearanceCache>,
}

#[derive(Default)]
struct ClearanceCache {
    mesh: OnceLock<Result<Option<Arc<TriMesh>>>>,
    scalar_clearance: OnceLock<Result<Arc<StockScenes<'static>>>>,
    simd_clearance: OnceLock<Result<Arc<StockScenes<'static>>>>,
}

struct Cached<T>(Mutex<BTreeMap<Key, Arc<T>>>);

impl<T> Default for Cached<T> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<T> Cached<T> {
    fn get(&self, key: Key, build: impl FnOnce() -> Result<T>) -> Result<Arc<T>> {
        let lock = || self.0.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(value) = lock().get(&key).cloned() {
            return Ok(value);
        }
        // Allow independent expensive queries to run concurrently. Equal
        // concurrent keys produce the same value and publish just one Arc.
        let value = Arc::new(build()?);
        let mut values = lock();
        if values.len() >= 16 && !values.contains_key(&key) {
            values.pop_first();
        }
        Ok(values.entry(key).or_insert(value).clone())
    }
}

type Key = Vec<u64>;

fn bits(numbers: impl IntoIterator<Item = f64>) -> impl Iterator<Item = u64> {
    numbers.into_iter().map(f64::to_bits)
}

fn positive(value: f64, message: &'static str) -> Result<()> {
    if value.is_finite() && value > 0.0 {
        Ok(())
    } else {
        Err(StockError::InvalidInput(message))
    }
}

fn nonnegative(value: f64, message: &'static str) -> Result<()> {
    if value.is_finite() && value >= 0.0 {
        Ok(())
    } else {
        Err(StockError::InvalidInput(message))
    }
}

fn checked_occupancy(point: Point3, query: impl FnOnce() -> Occupancy) -> Result<Occupancy> {
    if !point.is_finite() {
        return Err(StockError::InvalidInput("Invalid occupancy point"));
    }
    Ok(query())
}

fn native_point_batches(
    points: &[Point3],
    flags: &mut [bool],
    mut query: impl FnMut(&[[f64; 3]], &mut [bool]),
) {
    assert_eq!(points.len(), flags.len());
    let mut native = [[0.0; 3]; 64];
    for (points, flags) in points.chunks(64).zip(flags.chunks_mut(64)) {
        for (native, point) in native.iter_mut().zip(points) {
            *native = point.to_array();
        }
        query(&native[..points.len()], flags);
    }
}

impl<M: Model + Send> StockView for M {
    fn commit_prepared(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Result<Arc<dyn StockView>> {
        Model::commit_prepared(self, path, tools, options)
    }

    fn audit_flat_cutter(&self, motion: FlatCutterSweep) -> CutterColumnAudit {
        Model::audit_flat_cutter(self, motion)
    }

    fn occupied(&self, point: Point3) -> Result<Occupancy> {
        checked_occupancy(point, || self.occupancy(point))
    }

    fn occupied_batch(&self, points: &[Point3]) -> Vec<Result<Occupancy>> {
        self.occupancy_batch(points)
    }

    fn heightfield(&self, frame: &PlaneFrame, grid: Grid2) -> Result<Arc<HeightField>> {
        views::heightfield(self, frame, grid)
    }

    fn drop_field(
        &self,
        frame: &PlaneFrame,
        grid: Grid2,
        cutter: &Profile,
        allowance: f64,
    ) -> Result<Arc<DropField>> {
        views::drop_field(self, frame, grid, cutter, allowance)
    }

    fn section(
        &self,
        frame: &PlaneFrame,
        clip: Option<Aabb2>,
        pitch: f64,
    ) -> Result<Arc<PlaneSection>> {
        section::plane(self, frame, clip, pitch)
    }

    fn section_above(&self, frame: &PlaneFrame, pitch: f64) -> Result<Arc<PlaneSection>> {
        section::above(self, frame, None, pitch)
    }

    fn section_above_in(
        &self,
        frame: &PlaneFrame,
        clip: Aabb2,
        pitch: f64,
    ) -> Result<Arc<PlaneSection>> {
        section::above(self, frame, Some(clip), pitch)
    }

    fn sampling_error(&self) -> f64 {
        Model::sampling_error(self)
    }

    fn section_raster(&self, frame: &PlaneFrame, domain: Aabb2, pitch: f64) -> Result<Arc<Bitmap>> {
        section::plane_bitmap(self, frame, domain, pitch)
    }

    fn cylinder_section(
        &self,
        chart: &CylinderChart,
        axial_clip: Option<[f64; 2]>,
        pitch: f64,
    ) -> Result<Arc<CylinderSection>> {
        section::cylinder(self, chart, axial_clip, pitch)
    }

    fn cylinder_section_raster(
        &self,
        chart: &CylinderChart,
        axial_domain: [f64; 2],
        pitch: f64,
    ) -> Result<Arc<Bitmap>> {
        section::cylinder_bitmap(self, chart, axial_domain, pitch)
    }

    fn rest_regions(&self, part: &TriMesh, tolerance: f64) -> Result<Vec<RestRegion>> {
        rest::regions(self, part, tolerance)
    }

    fn rest_regions_in(
        &self,
        part: &TriMesh,
        tolerance: f64,
        bounds: Aabb3,
    ) -> Result<Vec<RestRegion>> {
        rest::regions_in(self, part, tolerance, bounds)
    }

    fn engagement(
        &self,
        cutter: &Profile,
        pose: Pose,
        heading: Unit3,
        density: EngagementDensity,
    ) -> Result<Engagement> {
        engagement::Prepared::cached(self, cutter, density)?.at(self, pose, heading)
    }

    fn engagement_batch(
        &self,
        cutter: &Profile,
        queries: &[(Pose, Unit3)],
        density: EngagementDensity,
    ) -> Vec<Result<Engagement>> {
        engagement::Prepared::batch(self, cutter, queries, density, |prepared, pose, heading| {
            prepared.at(self, pose, heading)
        })
    }

    fn engaged_flanks_above(
        &self,
        cutter: &Profile,
        queries: &[(Pose, Unit3)],
        density: EngagementDensity,
        height: f64,
    ) -> Vec<Result<Vec<EngagementBand>>> {
        engagement::Prepared::batch(self, cutter, queries, density, |prepared, pose, heading| {
            prepared.engaged_flanks_above(self, pose, heading, height)
        })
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

    fn conservative_bounds(&self) -> Result<Option<Aabb3>> {
        Ok((!self.is_empty()).then(|| Model::bounds(self)))
    }

    fn distance_source(&self) -> Result<StockDistance<'_>> {
        clearance::source(self)
    }

    fn clearance_scenes(&self, backend: ContactBackend) -> Result<Arc<StockScenes<'_>>> {
        let cache = &self.cache().clearance;
        let scenes = match backend {
            ContactBackend::Scalar => &cache.scalar_clearance,
            ContactBackend::Simd => &cache.simd_clearance,
        };
        scenes
            .get_or_init(|| StockScenes::new(clearance::owned_source(self)?, backend).map(Arc::new))
            .clone()
    }

    fn clearance_bounds(&self) -> Result<Option<Aabb3>> {
        Ok((!self.is_empty()).then(|| self.bounds()))
    }

    fn excludes_box(&self, bounds: Aabb3) -> bool {
        if bounds.is_empty() {
            return false;
        }
        // The native ray predicate certifies open intervals. Expand the
        // query so faces and degenerate boxes are covered too.
        let pad = bounds
            .min
            .abs()
            .max(bounds.max.abs())
            .max_element()
            .max(1.0)
            * (16.0 * f64::EPSILON);
        self.excludes_clearance_box(bounds.expanded(pad))
    }

    fn excludes_axial_cylinder(&self, start: Point3, end: Point3, radius: f64) -> bool {
        Model::excludes_axial_cylinder(self, start, end, radius)
    }

    fn local_clearance_bounds(&self) -> Option<Aabb3> {
        Some(self.bounds())
    }

    fn entry_probe_bounds(&self) -> Option<Aabb3> {
        *self
            .cache()
            .entry_probe_bounds
            .get_or_init(|| Model::entry_probe_bounds(self))
    }

    fn entry_support_height(&self, axis: Unit3) -> Option<f64> {
        if let Some(analytic) = self.analytic() {
            return Some(analytic.blank().support_height(axis));
        }
        // A ray can represent points up to half of a transverse cell diagonal
        // away from its centre. Account for that displacement in the estimate.
        self.dexel_blank()
            .map(|blank| blank.support_height(axis) + self.pitch() / 2.0_f64.sqrt())
    }

    fn excludes_clearance_box(&self, bounds: Aabb3) -> bool {
        if bounds.is_empty() {
            return false;
        }
        if self.is_empty() || !self.bounds().intersects(&bounds) {
            return true;
        }
        // The blank's signed distance is a lower bound throughout the box.
        let center = bounds.center();
        let reach = (bounds.max - center).length();
        let pad = 64.0 * f64::EPSILON * (1.0 + center.abs().max_element() + reach);
        if self.analytic().is_some() {
            self.exterior_radius(center, reach) > reach + pad
        } else {
            // Rays sample a curved blank only at cell centres, so votes near
            // its surface can leave a box outside the blank unproved. Stock
            // never extends beyond the initial blank.
            Model::excludes_box(self, bounds)
                || self
                    .dexel_blank()
                    .is_some_and(|blank| blank.signed_distance(center) > reach + pad)
        }
    }

    fn cutting_history_covers_box(&self, bounds: Aabb3) -> bool {
        Model::cutting_history_covers_box(self, bounds)
    }

    fn commit(
        &self,
        toolpath: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Result<Arc<dyn StockView>> {
        Model::commit(self, toolpath, tools, options)
    }

    fn last_commit(&self) -> Option<&CommitRecord> {
        Model::last_commit(self)
    }
}
