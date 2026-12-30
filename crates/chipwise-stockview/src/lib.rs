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
pub mod conformance;
mod engagement;
pub mod measure;
pub mod motion;
mod probe;
mod rest;
mod section;
mod snapshot;
mod views;

pub use analytic::{AnalyticStock, StockBlank};
pub use clearance::{
    BandObservation, CuttingBand, FrozenSourceLog, LocalClearanceStats, LocalStockClearance,
    OwnedSweptQuery, SharedStock, SourceLog, SourceRead, StockAbove, StockDistance, StockScenes,
    SweptAnswer, SweptQuery, SweptSource, SweptStatus, swept_stock_above, swept_stock_clear,
    swept_stock_probe, swept_stock_status, swept_stock_status_until,
};
pub use commit::{
    CommitOptions, CommitRecord, DexelStock, Lowered, LoweredMove, StockContact, StockReadTiles,
    StockTimingSummary, ToolTable, lowered, lowered_with_history,
};
pub use engagement::{
    AngleInterval, BandResolution, Engagement, EngagementBand, EngagementDensity,
    EngagementHeading, EngagementSample, EngagementSeries, EngagementSummary,
    EngagementSummarySample, ReplayBandSample, ReplayEngagement, ReplayEngagementSample,
};
pub use probe::{Presence, ProbeResult, Region};
pub use rest::{RestRegion, ReviewGrid, SampledRest};
pub use section::samples::{SectionStats, SectionStore};
pub use section::{CylinderChart, CylinderSection, PeriodicComponent, PeriodicLoop, PlaneSection};
pub use snapshot::{Built, StockBuilder, StockSnapshot, box_snapshot, stock_refusal};
pub use views::{Bitmap, DropField, Grid2, HeightField};

pub use chipwise_cutter::{Assembly, Profile};
/// Closed triangle surface used to seed a non-analytic stock blank.
pub use chipwise_dexel::part::PartMesh as BlankMesh;
pub use chipwise_dexel::stock::{Settings as DexelSettings, proof};
/// A stock contact reported by a commit, and the part of the tool it names.
pub use chipwise_dexel::{stock::Collision, tool::Component};
pub use chipwise_toolpath::{Pose, ToolId, Toolpath};

use chipwise_contact::ContactBackend;
use chipwise_geom::{
    Aabb2, Aabb3, BoundaryBudget, Chart, ChartGeometry, Part, Point2, Point3, PointIn, Rigid,
    TriMesh, Unit3, UnitIn,
};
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

#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub enum StockError {
    InvalidInput(&'static str),
    LimitExceeded(&'static str),
    /// A stock boundary exceeded its construction budget.
    BoundaryBudget(BoundaryBudget),
    Toolpath(Vec<chipwise_toolpath::ValidationError>),
    UnknownTool(ToolId),
    MissingSpindleSpeed,
    UnsupportedProfile {
        tool: ToolId,
        detail: String,
    },
    UnsupportedEngagement,
    AnalyticCommit,
    Geometry(String),
    Simulation(String),
}

impl fmt::Display for StockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(reason) | Self::LimitExceeded(reason) => f.write_str(reason),
            Self::BoundaryBudget(budget) => budget.fmt(f),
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
            Self::UnsupportedEngagement => {
                f.write_str("This stock snapshot cannot replay chronological cutter engagement")
            }
            Self::AnalyticCommit => {
                f.write_str("Convert with DexelStock::from_analytic before committing")
            }
            Self::Geometry(reason) | Self::Simulation(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for StockError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::BoundaryBudget(budget) => Some(budget),
            _ => None,
        }
    }
}

impl StockError {
    /// The error as a finding a host decides on by its code: `stock.` and
    /// the variant, with a boundary budget named by its unit and limit. The
    /// error's words are the detail.
    pub fn finding(&self) -> chipwise_finding::Finding {
        use chipwise_finding::{Class, Code, Finding, Severity, code};
        let (name, class) = match self {
            Self::InvalidInput(_) => ("invalid_input", Class::Unsupported),
            Self::LimitExceeded(_) => ("limit_exceeded", Class::Inconclusive),
            Self::BoundaryBudget(budget) => {
                return Finding {
                    limit: Some(budget.limit() as f64),
                    detail: Some(self.to_string()),
                    ..Finding::new(
                        Code::scoped(code::STOCK, &format!("boundary_{}", budget.unit())),
                        Class::Inconclusive,
                        Severity::Error,
                    )
                };
            }
            Self::Toolpath(_) => ("invalid_toolpath", Class::Unsupported),
            Self::UnknownTool(_) => ("unknown_tool", Class::Unsupported),
            Self::MissingSpindleSpeed => ("missing_spindle_speed", Class::Unsupported),
            Self::UnsupportedProfile { .. } => ("unsupported_profile", Class::Unsupported),
            Self::UnsupportedEngagement => ("unsupported_engagement", Class::Unsupported),
            Self::AnalyticCommit => ("analytic_commit", Class::Unsupported),
            Self::Geometry(_) => ("geometry", Class::Unsupported),
            Self::Simulation(_) => ("simulation", Class::Inconclusive),
        };
        Finding {
            detail: Some(self.to_string()),
            ..Finding::new(Code::scoped(code::STOCK, name), class, Severity::Error)
        }
    }
}
type Result<T> = std::result::Result<T, StockError>;

pub use chipwise_dexel::stock::planning::{CutTileStats, CutTiles};

/// A round footprint on a height field. The tip rises by `slope` per mm
/// from its centre (zero for a flat end). Exclude the uncertain edge band
/// from the tip contact only, never from the surface used for retraction.
#[derive(Clone, Copy, Debug)]
pub struct RoundFootprint {
    pub center: Point2,
    pub radius: f64,
    pub edge_tolerance: f64,
    pub slope: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct ContactHeights {
    pub surface: Option<f64>,
    pub tip_at_contact: Option<f64>,
}

/// Part-frame planning queries. Returned views share immutable cached data.
pub trait StockView: Send + Sync {
    /// Original part-frame solid and continuous, ordered removal history.
    /// Independent of ray spacing, reconstructed contours and [Self::material_bounds].
    /// Missing evidence cannot certify clearance. A provider may instead
    /// supply a proven outer blank via [Self::enclosing_blank] for exterior
    /// checks only. A consumer retaining answers must bind the complete prefix.
    fn continuous_stock(&self) -> Option<proof::Prefix> {
        None
    }

    /// The same continuous stock restricted to the motion queries. A
    /// recording decorator may attach a [motion::MotionLog] to this source.
    /// Providers supply geometry only through [Self::continuous_stock].
    fn motion_source(&self) -> motion::MotionSource {
        motion::MotionSource::from_stock(self)
    }

    fn occupied(&self, point: Point3) -> Result<Occupancy>;

    /// Classifies independent points in input order, including per-point errors.
    fn occupied_batch(&self, points: &[Point3]) -> Vec<Result<Occupancy>> {
        points.iter().map(|&point| self.occupied(point)).collect()
    }

    fn heightfield(&self, frame: &PlaneFrame, grid: Grid2) -> Result<Arc<HeightField>>;

    /// Highest sampled surface and first tip contact. A planner using only
    /// these two extrema need not depend on every height in the square grid.
    fn contact_heights(
        &self,
        frame: &PlaneFrame,
        grid: Grid2,
        footprint: RoundFootprint,
    ) -> Result<ContactHeights> {
        let heights = self.heightfield(frame, grid)?;
        let RoundFootprint {
            center,
            radius,
            edge_tolerance,
            slope,
        } = footprint;
        let side = grid.dimensions()[0];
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
                if distance <= (radius - edge_tolerance).max(0.0) {
                    let contact = height - distance * slope;
                    tip_at_contact =
                        Some(tip_at_contact.map_or(contact, |top: f64| top.max(contact)));
                }
            }
        }
        Ok(ContactHeights {
            surface,
            tip_at_contact,
        })
    }

    /// The greatest height in [Self::heightfield] over this grid, or `None`
    /// when no sample holds material. Ask this when only the top matters:
    /// unlike the field, the answer changes only when the top does.
    fn top_height(&self, frame: &PlaneFrame, grid: Grid2) -> Result<Option<f64>> {
        let field = self.heightfield(frame, grid)?;
        Ok(field.heights_mm.iter().flatten().copied().reduce(f64::max))
    }

    /// The greatest height in [Self::heightfield] over the cells of `grid`
    /// whose centres lie within `reach` of `center`, or `None` when none of
    /// them holds material. Ask this when only the top under a footprint
    /// matters: the answer changes only when the stock under the footprint
    /// does, wherever else the grid reaches.
    fn top_within(
        &self,
        frame: &PlaneFrame,
        grid: Grid2,
        center: Point2,
        reach: f64,
    ) -> Result<Option<f64>> {
        views::top_within(grid, center, reach, false, |window| {
            self.heightfield(frame, window)
        })
    }

    /// Is the highest sample under the disc strictly below `limit` relative
    /// to `origin`? Subtract the origin before comparing, as rounding at
    /// the limit matters. Empty discs have height negative infinity.
    fn top_below(
        &self,
        frame: &PlaneFrame,
        grid: Grid2,
        center: Point2,
        reach: f64,
        origin: f64,
        limit: f64,
    ) -> Result<bool> {
        let height = self.top_within(frame, grid, center, reach)?;
        Ok(height.unwrap_or(f64::NEG_INFINITY) - origin < limit)
    }

    /// The peak across equally spaced disc queries including both ends
    /// of the run. A lower disc changing height cannot change this answer.
    fn top_along(
        &self,
        frame: &PlaneFrame,
        grid: Grid2,
        from: Point2,
        to: Point2,
        steps: usize,
        reach: f64,
    ) -> Result<Option<f64>> {
        let steps = steps.max(1);
        let mut top = None;
        for i in 0..=steps {
            let center = from.lerp(to, i as f64 / steps as f64);
            if let Some(z) = self.top_within(frame, grid, center, reach)? {
                top = Some(top.map_or(z, |prior: f64| prior.max(z)));
            }
        }
        Ok(top)
    }

    fn section(
        &self,
        frame: &PlaneFrame,
        clip: Option<Aabb2>,
        pitch: f64,
    ) -> Result<Arc<PlaneSection>>;
    /// Project all material standing above the chart plane onto it. This
    /// includes overhangs that a cutter at the plane would pass through on
    /// approach. Stock that only touches the plane does not count.
    ///
    /// The read is exact along each of a dexel stock's rays, not between
    /// them: a surface that is not flat can rise above the plane between
    /// the rays while every ray reads it below. [Self::section_near] finds
    /// where that can happen.
    ///
    /// With a `clip` rectangle of the chart only the rectangle is sampled,
    /// and material is cut off at its edges as in [Self::section].
    fn section_above(
        &self,
        frame: &PlaneFrame,
        clip: Option<Aabb2>,
        pitch: f64,
    ) -> Result<Arc<PlaneSection>>;
    /// Project onto the chart plane where the stock's top lies within
    /// `band` of the plane, below or above it: material above the plane
    /// lowered by `band` and none above it raised by `band`. A shelf thinner
    /// than the band counts as well as a surface. Read with `band` at least
    /// [Self::sampling_error], this is where the true surface may stand
    /// above the plane though the samples put it at or below.
    ///
    /// A column the snapshot's own cutting history proves empty is left
    /// out. Either a flat end mill whose axis is the plane's normal swept
    /// it from the plane up through the band with its tip at or below the
    /// plane, to the posted replay's micrometre: a floor cut flat. Or
    /// (#522) one earlier cut, on any axis, swept the whole prism over the
    /// sample's cell from the plane up through the band and a further
    /// sampling error ([StockModel::hull_cleared]): nothing stands where a
    /// cutter passed, however the samples read. A cusp between two cuts
    /// lies in neither, and stays. Either proof only withdraws a column
    /// this read would add; samples alone never prove one empty.
    ///
    /// The answer depends on the cutting history, not only on the material.
    fn section_near(
        &self,
        frame: &PlaneFrame,
        clip: Option<Aabb2>,
        pitch: f64,
        band: f64,
    ) -> Result<Arc<PlaneSection>>;
    /// The farthest a point can lie from the modelled surface and still be
    /// placed on the wrong side of it, in millimetres. Zero for an exact
    /// model.
    ///
    /// A sampled model cannot tell a plane it was cut to from a skin thinner
    /// than this. Read at such a plane, [Self::section] may report the whole
    /// cut floor as standing or as gone, depending on where the plane falls
    /// on the model's grid; so may [Self::section_above] on a plane tilted
    /// off the model's ray directions. There, to ask what a cut at a depth
    /// left, read this far above the depth.
    fn sampling_error(&self) -> f64;
    /// The cell pitch of a sampled model in millimetres, the largest over
    /// its axes, or `None` for an exact model. Stock thinner or narrower
    /// than this can stand between the model's samples unseen.
    fn sampling_pitch(&self) -> Option<f64> {
        None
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

    /// Sample excess stock within a part-frame box on a clipped review lattice.
    /// Components can be split at the box boundary. Threshold and thickness
    /// use nearest-part distances, in mm.
    fn rest_regions_in(&self, part: &TriMesh, tolerance: f64, bounds: Aabb3)
    -> Result<SampledRest>;

    /// Evaluates independent poses and headings for the same cutter and density.
    fn engagement_batch(
        &self,
        cutter: &Profile,
        queries: &[(Pose, Unit3)],
        density: EngagementDensity,
    ) -> Vec<Result<Engagement>>;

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

    /// A part-frame box enclosing all material of this snapshot, or `None`
    /// when no material is left. It need not be tight: a model may answer
    /// with the box of its blank. The answer is cheap and never builds the
    /// boundary the distance source needs.
    ///
    /// Heights, sections and certificates read material inside this box
    /// only. The distance source's own box is this one when
    /// [Self::boundary_within_bounds] holds; otherwise it can reach past it
    /// by the rounding of the built boundary.
    fn material_bounds(&self) -> Option<Aabb3>;

    /// The least and greatest `direction · p` over this snapshot's material,
    /// or `None` when none is left. It is never narrower than the material
    /// and stays close to the distance source's boundary, so a schedule of
    /// levels can start from it where [Self::material_bounds] may still
    /// reach the blank's faces. A model that can read it without building
    /// the boundary does.
    fn material_extent(&self, direction: Unit3) -> Result<Option<[f64; 2]>> {
        clearance::boundary_extent(&self.distance_source()?, direction)
    }

    /// [Self::material_extent] in chart coordinates: the least and greatest
    /// `direction · q` over the material, where `q` is a point's position in
    /// the chart frame and `direction` a chart-frame direction.
    fn material_extent_in(&self, frame: &PlaneFrame, direction: Unit3) -> Result<Option<[f64; 2]>> {
        let axis = frame.apply_unit(UnitIn::new(direction)).into_inner();
        let origin = frame.apply_point(PointIn::new(Point3::ZERO)).into_inner();
        let offset = axis.get().dot(origin);
        Ok(self
            .material_extent(axis)?
            .map(|[low, high]| [low - offset, high - offset]))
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

    /// Whether the boundary the distance source would build stays inside
    /// [Self::material_bounds], answered without building it. When it does,
    /// the distance source's box is exactly that box, so entries generated
    /// against the cheap occupancy questions match the ones generated
    /// against the distance source. False for a snapshot with no material
    /// and whenever the model cannot say.
    fn boundary_within_bounds(&self) -> bool {
        false
    }

    /// A proven part-frame enclosure for the complete rotating stock.
    /// Models without a tighter analytic bound use the ordinary box.
    /// It must hold every point of every snapshot cut from this one: the
    /// linker keeps rapids out of it, cut down to the stock's box, so a
    /// round blank's corner air is the same air in any part frame.
    fn enclosing_blank(&self) -> Option<StockBlank> {
        None
    }

    /// Project the initial blank relative to the given origin to propose entry
    /// heights. The linker independently checks the resulting motion against
    /// the current stock. An unsupported estimate falls back to the enclosure.
    fn entry_support_height(&self, _origin: Point3, _axis: Unit3) -> Option<f64> {
        None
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

    /// This stock as its model hands it to [StockSnapshot::commit_audited]
    /// on the snapshot an audit cut it from. A view wrapping another hands
    /// on the other's. `None`, the default, for a model that takes nothing
    /// from an audit.
    fn handoff(&self) -> Option<StockHandoff> {
        None
    }

    /// Whether a region is free in this provider's model, as one
    /// three-valued answer. Dexel probes refer to the ray representation.
    /// For approval of motion through the original solid and its bounded
    /// cuts, use [motion::StockMotion].
    /// Anything but [Presence::Clear] leaves clearance unresolved, and a
    /// model without a certificate for a shape answers [Presence::Unknown].
    ///
    /// `tolerance` is how far stock may reach into the region and still be
    /// ignored. Boxes and cylinders are closed and are tested without it,
    /// which is stricter. A cutter sweep needs a positive tolerance.
    /// [Region::CutHistoryBox] specifically requires proof from prior cuts.
    fn probe(&self, region: &Region, tolerance: f64) -> ProbeResult;

    /// Whether [Self::probe] proves `region` clear, for a caller that reads
    /// nothing else of the answer: no witness, depth or column count. Always
    /// the same as `probe(region, tolerance).is_clear()`. A view recording a
    /// planner's questions keeps only the verdict.
    fn proves_clear(&self, region: &Region, tolerance: f64) -> bool {
        self.probe(region, tolerance).is_clear()
    }

    /// Optional continuous support certificate for the product of the three
    /// finite increasing chart intervals, each owning [low, high). The
    /// certificate must agree with this snapshot's material and cutting history,
    /// including under concurrent reads. `Ok(None)` declines the query.
    fn cell_support(
        &self,
        _frame: &PlaneFrame,
        _local: [[f64; 2]; 3],
    ) -> Result<Option<(measure::Basis, measure::Support)>> {
        Ok(None)
    }

    /// True only when this snapshot's cutting history proves the entire
    /// convex hull empty. Testing the corners independently is insufficient.
    fn cutting_history_covers(&self, _corners: &[Point3; 8]) -> bool {
        false
    }

    /// A swept question answered whole, or `None` to have [SweptQuery::ask_same_snapshot]
    /// read it from this view's material and cutting history certificates.
    /// The answer must agree either way. A view recording a planner's questions can keep
    /// the question and its final answer instead of every box asked on the
    /// way, which can change while the answer does not.
    fn swept(&self, _query: &SweptQuery<'_>) -> Option<SweptAnswer> {
        None
    }
}

const MAX_CELLS: usize = 64_000_000;

/// What a stock model supplies: one immutable snapshot of the material left,
/// in the part frame and in millimetres. Every model is a [StockView]; the
/// planning queries are derived from these methods.
///
/// A model owes its callers four things, which [conformance::check] tests:
///
/// - **Sound certificates.** A region reported free of stock holds no point
///   for which [Self::contains] is true deeper inside it than
///   [Self::sampling_error]. Every certificate defaults to "not proved", and
///   callers treat that as not clear.
/// - **Conservative commits.** A successor never contains a point its
///   predecessor did not, and keeps every point farther than the commit
///   tolerance plus [Self::sampling_error] from the swept cutter.
/// - **Immutable snapshots.** A commit changes no answer of the snapshot it
///   started from.
/// - **Determinism.** The same question returns the same bits, whatever the
///   thread count and whatever was asked before.
pub trait StockModel: Send + Sync + Sized {
    /// Supply [StockView::continuous_stock]. Only a preserved original solid
    /// and its ordered, conservatively bounded history qualify. Model bounds,
    /// even on an empty snapshot, need not enclose unresolved original stock.
    /// See [lowered_with_history] to maintain this alongside a sampled model.
    fn continuous_stock_native(&self) -> Option<proof::Prefix> {
        None
    }

    /// A box enclosing all material this snapshot could hold.
    fn bounds(&self) -> Aabb3;

    /// True when no material is left.
    fn is_empty(&self) -> bool {
        false
    }

    /// The model's native sampling distance. Features thinner than this may
    /// be missed. An exact model returns the pitch at which derived views
    /// should sample it.
    fn pitch(&self) -> f64;

    /// The farthest a point can lie from the modelled surface and still be
    /// placed on the wrong side of it. The default is half the diagonal of a
    /// square cell of [Self::pitch].
    fn sampling_error(&self) -> f64 {
        self.pitch() / 2.0_f64.sqrt()
    }

    /// Whether the point is in material.
    fn contains(&self, point: Point3) -> bool;

    fn contains_batch(&self, points: &[Point3], inside: &mut [bool]) {
        for (&point, inside) in points.iter().zip(inside) {
            *inside = point.is_finite() && self.contains(point);
        }
    }

    /// [Self::contains] with a certified lower bound on the distance to the
    /// surface, when the model has one.
    fn occupancy(&self, point: Point3) -> Occupancy {
        Occupancy {
            inside: self.contains(point),
            distance_lower_bound_mm: None,
        }
    }

    fn occupancy_batch(&self, points: &[Point3]) -> Vec<Result<Occupancy>> {
        points
            .iter()
            .map(|&point| checked_occupancy(point, || self.occupancy(point)))
            .collect()
    }

    /// The signed distance from `point` along `direction` to the farthest
    /// material on that line, or `None` when the line meets none.
    fn height(&self, point: Point3, direction: Unit3) -> Result<Option<f64>>;

    fn has_material_above(&self, point: Point3, direction: Unit3) -> Result<bool> {
        Ok(self.height(point, direction)?.is_some_and(|z| z >= 0.0))
    }

    /// Whether this snapshot's own cutting history proves the segment from
    /// `point` up `height` along `up` empty: one earlier cut, its tool axis
    /// `up`, swept it with its flat end at or below `point`. Samples prove
    /// nothing here. The default proves nothing.
    fn floor_cleared(&self, _point: Point3, _up: Unit3, _height: f64) -> bool {
        false
    }

    /// Model-specific evidence for [StockView::cell_support].
    fn cell_support_native(
        &self,
        _frame: &PlaneFrame,
        _local: [[f64; 2]; 3],
    ) -> Result<Option<(measure::Basis, measure::Support)>> {
        Ok(None)
    }

    /// Whether this snapshot's own cutting history proves the convex hull
    /// of `corners` empty: one earlier cut, on any axis, swept all of it.
    /// Samples prove nothing here. The default proves nothing.
    fn hull_cleared(&self, _corners: &[Point3; 8]) -> bool {
        false
    }

    /// Certify an entire sampled rectangle has no material beyond its chart
    /// plane. Models without a proof use the ordinary point queries.
    fn empty_section_above(&self, _frame: &PlaneFrame, _domain: Aabb2, _samples: usize) -> bool {
        false
    }

    /// A radius up to `distance` around `point` certified free of material.
    /// Zero claims nothing. The default uses the gap to [Self::bounds] and,
    /// inside them, the largest cube [Self::probe_native] proves empty. The
    /// clearance checks need a positive radius to certify a move beside
    /// stock without meeting it.
    fn exterior_radius(&self, point: Point3, distance: f64) -> f64 {
        let bounds = self.bounds();
        let lower = (bounds.min - point)
            .max(point - bounds.max)
            .max(Point3::ZERO)
            .length();
        if lower >= distance {
            return distance;
        }
        let pad = (point.abs().max_element() + distance) * 16.0 * f64::EPSILON;
        let mut radius = distance;
        for _ in 0..10 {
            let extent = Point3::splat(radius + pad);
            let cube = Aabb3 {
                min: point - extent,
                max: point + extent,
            };
            if self.probe_native(&Region::Box(cube), 0.0).is_clear() {
                return radius.max(lower);
            }
            radius *= 0.5;
        }
        lower
    }

    /// Native evidence for [StockView::probe]. [Region::Box] tests the
    /// open interior here. The view expands closed queries before calling
    /// this method. [Region::CutHistoryBox] is always closed and must be
    /// proved by prior cutting motion alone. Unsupported queries remain
    /// unresolved, so they cannot certify travel.
    fn probe_native(&self, _region: &Region, _tolerance: f64) -> ProbeResult {
        ProbeResult::certificate(false)
    }

    /// The surface of the material, for nearest-point and contact queries.
    /// `None` when the snapshot is empty.
    fn mesh(&self) -> Result<Option<TriMesh>>;

    /// Build the same surface as [Self::mesh], stopping cooperatively.
    /// Break means interruption, never an empty surface or a failed build.
    /// Only a completed answer may be shared. The caller sets the flag
    /// once and leaves it set for the lifetime of the request.
    fn mesh_until(
        &self,
        canceled: &std::sync::atomic::AtomicBool,
    ) -> std::ops::ControlFlow<(), Result<Option<TriMesh>>> {
        use std::{ops::ControlFlow, sync::atomic::Ordering};
        if canceled.load(Ordering::Relaxed) {
            return ControlFlow::Break(());
        }
        let answer = self.mesh();
        if canceled.load(Ordering::Relaxed) {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(answer)
        }
    }

    /// [StockView::material_extent] of a snapshot with material, when the
    /// model can read it without building [Self::mesh]. `None` reads it
    /// from the mesh.
    fn extent_along(&self, _direction: Unit3) -> Option<[f64; 2]> {
        None
    }

    /// Remove what the toolpath cuts and return the successor. Report a
    /// non-cutting part of the tool meeting material as a collision in the
    /// successor's [Self::last_commit]. [lowered] turns the toolpath into
    /// timed straight moves. [lowered_with_history] also prepares a
    /// continuous successor for [Self::continuous_stock_native].
    fn commit(
        &self,
        _path: &Toolpath,
        _tools: &ToolTable,
        _options: CommitOptions,
    ) -> Result<Arc<dyn StockView>> {
        Err(StockError::AnalyticCommit)
    }

    /// [Self::commit] for one prepared audit move, for models that can
    /// update less than the whole snapshot. The result must be the same.
    fn commit_prepared(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Result<Arc<dyn StockView>> {
        StockModel::commit(self, path, tools, options)
    }

    /// The record of the commit that produced this snapshot.
    fn last_commit(&self) -> Option<&CommitRecord> {
        None
    }

    /// [StockView::handoff].
    fn handoff(&self) -> Option<StockHandoff> {
        None
    }

    /// Whether the boundary [Self::mesh] would build stays inside
    /// [Self::bounds], answered without building it.
    fn mesh_within_bounds(&self) -> bool {
        false
    }

    /// Where derived views of this snapshot are kept. A model that returns a
    /// cache holds one [StockCache] per snapshot and hands out a reference;
    /// without one every query is computed afresh.
    fn cache(&self) -> Option<&StockCache> {
        None
    }

    /// The same material without this snapshot's cache, for clearance scenes
    /// that the cache keeps. A model that returns a cache implements this
    /// with a copy holding a fresh one, so the cache does not own itself.
    fn shared(&self) -> Option<SharedStock> {
        None
    }

    #[doc(hidden)]
    fn native_dimensions(&self) -> Option<[usize; 3]> {
        None
    }

    #[doc(hidden)]
    fn dexel_blank(&self) -> Option<StockBlank> {
        None
    }

    #[doc(hidden)]
    fn analytic(&self) -> Option<&AnalyticStock> {
        None
    }
}

/// Derived views kept with one snapshot. See [StockModel::cache].
#[derive(Default)]
pub struct StockCache {
    // Only a native seed with one uncut interval spanning every ray.
    uncut_box: bool,
    sections: Option<commit::NativeSections>,
    plane_tiles: Option<section::tiles::Charts>,
    heights: Cached<HeightField>,
    drops: Cached<DropField>,
    planes: Cached<PlaneSection>,
    cylinders: Cached<CylinderSection>,
    bitmaps: Cached<Bitmap>,
    engagement: Cached<engagement::Prepared>,
    cutting_history: OnceLock<chipwise_dexel::stock::planning::CuttingReplay>,
    mesh_within_bounds: OnceLock<bool>,
    clearance: Arc<ClearanceCache>,
    // Indexed plans own their material. The mesh is borrowed for the
    // lifetime of a distance source, even if the planner evicts its view.
    borrowed_mesh: Option<commit::ProgramBoundary>,
}

#[derive(Default)]
struct BoundaryMesh {
    ready: OnceLock<Result<Option<Arc<TriMesh>>>>,
    ordinary: OnceLock<()>,
    building: Mutex<()>,
}

impl BoundaryMesh {
    fn get(&self) -> Option<&Result<Option<Arc<TriMesh>>>> {
        self.ready.get()
    }
}

#[derive(Default)]
pub(crate) struct ClearanceCache {
    // Cached scenes own distance sources. A source may hold this lazy mesh,
    // but holding the enclosing cache would keep its own scene alive.
    pub(crate) mesh: Arc<BoundaryMesh>,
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

fn cached<T>(
    slot: Option<&Cached<T>>,
    key: Key,
    build: impl FnOnce() -> Result<T>,
) -> Result<Arc<T>> {
    match slot {
        Some(slot) => slot.get(key, build),
        None => build().map(Arc::new),
    }
}

/// Prove that the interior of a box contains no remaining stock. False
/// leaves the question open.
fn clearance_box_is_empty<M: StockModel>(model: &M, bounds: Aabb3) -> bool {
    if bounds.is_empty() {
        return false;
    }
    if model.is_empty() || !model.bounds().intersects(&bounds) {
        return true;
    }
    // The blank's signed distance is a lower bound throughout the box.
    let center = bounds.center();
    let reach = (bounds.max - center).length();
    let pad = 64.0 * f64::EPSILON * (1.0 + center.abs().max_element() + reach);
    if model.analytic().is_some() {
        model.exterior_radius(center, reach) > reach + pad
    } else {
        // Rays sample a curved blank only at cell centres, so votes near
        // its surface can leave a box outside the blank unproved. Stock
        // never extends beyond the initial blank.
        model.probe_native(&Region::Box(bounds), 0.0).is_clear()
            || model
                .dexel_blank()
                .is_some_and(|blank| blank.signed_distance(center) > reach + pad)
    }
}

impl<M: StockModel> StockView for M {
    fn continuous_stock(&self) -> Option<proof::Prefix> {
        self.continuous_stock_native()
    }

    fn cell_support(
        &self,
        frame: &PlaneFrame,
        local: [[f64; 2]; 3],
    ) -> Result<Option<(measure::Basis, measure::Support)>> {
        self.cell_support_native(frame, local)
    }

    fn cutting_history_covers(&self, corners: &[Point3; 8]) -> bool {
        self.hull_cleared(corners)
    }

    fn commit_prepared(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Result<Arc<dyn StockView>> {
        StockModel::commit_prepared(self, path, tools, options)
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

    fn top_within(
        &self,
        frame: &PlaneFrame,
        grid: Grid2,
        center: Point2,
        reach: f64,
    ) -> Result<Option<f64>> {
        // A snapshot that keeps its fields reads whole tiles, which nearby
        // footprints then share.
        views::top_within(grid, center, reach, self.cache().is_some(), |window| {
            views::heightfield(self, frame, window)
        })
    }

    fn section(
        &self,
        frame: &PlaneFrame,
        clip: Option<Aabb2>,
        pitch: f64,
    ) -> Result<Arc<PlaneSection>> {
        section::plane(self, frame, clip, pitch)
    }

    fn section_above(
        &self,
        frame: &PlaneFrame,
        clip: Option<Aabb2>,
        pitch: f64,
    ) -> Result<Arc<PlaneSection>> {
        section::above(self, frame, clip, pitch)
    }

    fn section_near(
        &self,
        frame: &PlaneFrame,
        clip: Option<Aabb2>,
        pitch: f64,
        band: f64,
    ) -> Result<Arc<PlaneSection>> {
        section::near(self, frame, clip, pitch, band)
    }

    fn sampling_error(&self) -> f64 {
        StockModel::sampling_error(self)
    }

    fn sampling_pitch(&self) -> Option<f64> {
        (StockModel::sampling_error(self) > 0.0).then(|| StockModel::pitch(self))
    }

    fn rest_regions_in(
        &self,
        part: &TriMesh,
        tolerance: f64,
        bounds: Aabb3,
    ) -> Result<SampledRest> {
        rest::regions_in(self, part, tolerance, bounds)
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

    fn material_bounds(&self) -> Option<Aabb3> {
        (!self.is_empty()).then(|| self.bounds())
    }

    fn material_extent(&self, direction: Unit3) -> Result<Option<[f64; 2]>> {
        if self.is_empty() {
            return Ok(None);
        }
        match self.extent_along(direction) {
            Some(extent) => Ok(Some(extent)),
            None => clearance::boundary_extent(&self.distance_source()?, direction),
        }
    }

    fn distance_source(&self) -> Result<StockDistance<'_>> {
        clearance::source(self)
    }

    fn clearance_scenes(&self, backend: ContactBackend) -> Result<Arc<StockScenes<'_>>> {
        if let Some(cache) = self.cache().filter(|c| c.borrowed_mesh.is_none()) {
            let scenes = match backend {
                ContactBackend::Scalar => &cache.clearance.scalar_clearance,
                ContactBackend::Simd => &cache.clearance.simd_clearance,
            };
            if let Some(scenes) = scenes.get() {
                return scenes.clone();
            }
            if let Some(shared) = self.shared() {
                return scenes
                    .get_or_init(|| {
                        StockScenes::new(clearance::owned_source(self, shared)?, backend)
                            .map(Arc::new)
                    })
                    .clone();
            }
        }
        StockScenes::new(clearance::source(self)?, backend).map(Arc::new)
    }

    fn probe(&self, region: &Region, tolerance: f64) -> ProbeResult {
        match *region {
            Region::Box(bounds) => ProbeResult::certificate(
                !bounds.is_empty()
                    && clearance_box_is_empty(self, probe::closed_box_bounds(bounds)),
            ),
            Region::FlatCutterSweep {
                from,
                to,
                axis,
                radius,
                flute,
            } => self.probe_native(
                &Region::FlatCutterSweep {
                    from,
                    to,
                    axis: probe::sweep_axis(axis),
                    radius,
                    flute,
                },
                tolerance,
            ),
            _ => self.probe_native(region, tolerance),
        }
    }

    fn boundary_within_bounds(&self) -> bool {
        !self.is_empty()
            && match self.cache() {
                Some(cache) => *cache
                    .mesh_within_bounds
                    .get_or_init(|| self.mesh_within_bounds()),
                None => self.mesh_within_bounds(),
            }
    }

    fn enclosing_blank(&self) -> Option<StockBlank> {
        if let Some(analytic) = self.analytic() {
            return Some(analytic.blank());
        }
        let blank @ StockBlank::Cylinder { start, end, radius } = self.dexel_blank()? else {
            return None;
        };
        // Every material vote comes from an interval on an original ray.
        // Removal can only shorten or split those intervals. Allow for the
        // transverse cell of each ray and for the native contour, whose
        // vertices can be a half *space* diagonal from an occupied centre.
        // The latter is rounded to f32. Apply the reserve at both end caps
        // as well as around the circumference. Mesh seeds have no such proof.
        let cell = StockModel::pitch(self) * (3.0_f64.sqrt() / 2.0);
        let scale = start.abs().max(end.abs()).max_element() + radius + cell;
        let pad = cell.max(StockModel::sampling_error(self)) + scale * (2.0 * f32::EPSILON as f64);
        match blank.expanded(pad) {
            bound @ StockBlank::Cylinder { start, end, radius }
                if start.is_finite() && end.is_finite() && radius.is_finite() =>
            {
                Some(bound)
            }
            _ => None,
        }
    }

    fn entry_support_height(&self, origin: Point3, axis: Unit3) -> Option<f64> {
        if let Some(analytic) = self.analytic() {
            return Some(analytic.blank().support_from(origin, axis));
        }
        // A ray can represent points up to half of a transverse cell diagonal
        // away from its centre. Account for that displacement in the estimate.
        self.dexel_blank()
            .map(|blank| blank.support_from(origin, axis) + self.pitch() / 2.0_f64.sqrt())
    }

    fn commit(
        &self,
        toolpath: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Result<Arc<dyn StockView>> {
        StockModel::commit(self, toolpath, tools, options)
    }

    fn last_commit(&self) -> Option<&CommitRecord> {
        StockModel::last_commit(self)
    }

    fn handoff(&self) -> Option<StockHandoff> {
        StockModel::handoff(self)
    }
}

/// A stock an audit cut, as its model hands it to the commit of the motion
/// it audited (see [StockSnapshot::commit_audited]). Only the model that
/// made it can read it.
#[derive(Clone)]
pub struct StockHandoff(Arc<dyn std::any::Any + Send + Sync>);

impl StockHandoff {
    pub(crate) fn new(stock: impl std::any::Any + Send + Sync) -> Self {
        Self(Arc::new(stock))
    }

    pub(crate) fn get<T: std::any::Any>(&self) -> Option<&T> {
        self.0.downcast_ref()
    }
}

impl std::fmt::Debug for StockHandoff {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StockHandoff")
    }
}
