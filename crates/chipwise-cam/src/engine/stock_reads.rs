//! The stock questions one operation's planner asked, with their answers.
//!
//! A planner reads incoming stock only through the [StockView] it is given.
//! Planning is deterministic, so a planner given the same answers to every
//! question it asked produces the same result. A later plan whose incoming
//! stock answers every recorded question the same way can therefore reuse
//! the result although cuts elsewhere changed the stock. A live view is
//! replayable when every question asked of it is recorded too: distance
//! sources and clearance scenes log theirs, and a trial commit is replayed
//! on the other stock with the questions asked of its successor. Questions
//! whose arguments cannot be kept make the record opaque, and the operation
//! keeps the whole-stock key.

use std::sync::{Arc, Mutex};

use chipwise_contact::ContactBackend;
use chipwise_geom::{Aabb2, Aabb3, ChartGeometry, Point3, TriMesh, Unit3};
use chipwise_stockview::{
    Bitmap, CommitOptions, CommitRecord, CutterColumnAudit, CylinderChart, CylinderSection,
    DropField, Engagement, EngagementBand, EngagementDensity, EngagementSummary, FlatCutterSweep,
    Grid2, HeightField, Occupancy, PlaneFrame, PlaneSection, Pose, Profile, RestRegion, SourceLog,
    StockDistance, StockError, StockScenes, StockView, ToolTable, Toolpath,
};

type Answer<T> = Result<T, StockError>;
type Check = Box<dyn Fn(&dyn StockView) -> bool + Send + Sync>;

/// Questions being recorded while one operation plans.
#[derive(Default)]
pub(crate) struct Reads(Mutex<Option<Vec<Check>>>);

impl Reads {
    pub(crate) fn new() -> Self {
        Self(Mutex::new(Some(Vec::new())))
    }

    /// The planner read stock in a way that cannot be replayed.
    pub(crate) fn opaque(&self) {
        *self.0.lock().expect("stock read log") = None;
    }

    fn push(&self, check: Check) {
        if let Some(checks) = self.0.lock().expect("stock read log").as_mut() {
            checks.push(check);
        }
    }

    /// Whether this stock answers every question recorded so far as before.
    /// An opaque record holds for no stock.
    fn holds(&self, stock: &dyn StockView) -> bool {
        self.0
            .lock()
            .expect("stock read log")
            .as_ref()
            .is_some_and(|checks| checks.iter().all(|check| check(stock)))
    }

    /// The replayable record, or `None` if any read was opaque.
    pub(crate) fn finish(self) -> Option<ReadLog> {
        let checks = self.0.into_inner().expect("stock read log")?;
        Some(ReadLog(checks.into()))
    }
}

/// Every stock question an operation's planner asked, with its answer.
#[derive(Clone)]
pub(crate) struct ReadLog(Arc<[Check]>);

impl ReadLog {
    /// Whether this stock answers every recorded question as before.
    pub(crate) fn holds(&self, stock: &dyn StockView) -> bool {
        self.0.iter().all(|check| check(stock))
    }
}

/// A commit record as its readers see it. Planners read its collisions,
/// with their times, and the volume it removed. A record without collisions
/// is the same answer at any position on the replay clock, so a cut that only
/// lengthens earlier machining does not change it.
fn commit_answer(record: &CommitRecord) -> Option<String> {
    let mut value = serde_json::to_value(record).ok()?;
    if record.collisions.is_empty() {
        value.as_object_mut()?.remove("time_s");
    }
    serde_json::to_string(&value).ok()
}

/// A stock view that records each question and its answer.
pub(crate) struct Recorder<'a> {
    inner: View<'a>,
    reads: Log<'a>,
}

enum View<'a> {
    Borrowed(&'a dyn StockView),
    /// The successor of a recorded commit.
    Owned(Arc<dyn StockView>),
}

enum Log<'a> {
    Borrowed(&'a Reads),
    /// Questions asked of a successor, replayed on the successor of the
    /// same commit to another stock.
    Owned(Arc<Reads>),
}

impl<'a> Recorder<'a> {
    pub(crate) fn new(inner: &'a dyn StockView, reads: &'a Reads) -> Self {
        Self {
            inner: View::Borrowed(inner),
            reads: Log::Borrowed(reads),
        }
    }
}

impl Recorder<'_> {
    fn inner(&self) -> &dyn StockView {
        match &self.inner {
            View::Borrowed(inner) => *inner,
            View::Owned(inner) => inner.as_ref(),
        }
    }

    fn reads(&self) -> &Reads {
        match &self.reads {
            Log::Borrowed(reads) => reads,
            Log::Owned(reads) => reads,
        }
    }

    /// A commit whose successor records the questions asked of it. The
    /// record holds for a stock on which the same commit gives the same
    /// outcome and a successor that answers those questions as before.
    fn record_commit(
        &self,
        commit: impl Fn(&dyn StockView) -> Answer<Arc<dyn StockView>> + Send + Sync + 'static,
    ) -> Answer<Arc<dyn StockView>> {
        let result = commit(self.inner());
        let after = Arc::new(Reads::new());
        let expected = result
            .as_ref()
            .map(|_| ())
            .map_err(|error| format!("{error:?}"));
        let successor = after.clone();
        self.reads()
            .push(Box::new(move |stock| match (commit(stock), &expected) {
                (Ok(next), Ok(())) => successor.holds(next.as_ref()),
                (Err(error), Err(message)) => format!("{error:?}") == *message,
                _ => false,
            }));
        result.map(|next| {
            Arc::new(Recorder {
                inner: View::Owned(next),
                reads: Log::Owned(after),
            }) as Arc<dyn StockView>
        })
    }

    fn ask<T: PartialEq + Send + Sync + 'static>(
        &self,
        question: impl Fn(&dyn StockView) -> T + Send + Sync + 'static,
    ) -> T
    where
        T: Clone,
    {
        let answer = question(self.inner());
        let expected = answer.clone();
        self.reads()
            .push(Box::new(move |stock| question(stock) == expected));
        answer
    }

    fn opaque(&self) -> &dyn StockView {
        self.reads().opaque();
        self.inner()
    }

    /// A log for a live view, kept as one question: whether another
    /// snapshot's distance source answers everything the view was asked.
    fn source_log(&self) -> SourceLog {
        let log = SourceLog::default();
        let replay = log.clone();
        self.reads().push(Box::new(move |stock| {
            stock
                .distance_source()
                .is_ok_and(|source| replay.holds(&source))
        }));
        log
    }
}

impl StockView for Recorder<'_> {
    fn occupied(&self, point: Point3) -> Answer<Occupancy> {
        self.ask(move |stock| stock.occupied(point))
    }

    fn occupied_batch(&self, points: &[Point3]) -> Vec<Answer<Occupancy>> {
        let points = points.to_vec();
        self.ask(move |stock| stock.occupied_batch(&points))
    }

    fn heightfield(&self, frame: &PlaneFrame, grid: Grid2) -> Answer<Arc<HeightField>> {
        let frame = *frame;
        self.ask(move |stock| stock.heightfield(&frame, grid))
    }

    fn drop_field(
        &self,
        frame: &PlaneFrame,
        grid: Grid2,
        cutter: &Profile,
        allowance: f64,
    ) -> Answer<Arc<DropField>> {
        let (frame, cutter) = (*frame, cutter.clone());
        self.ask(move |stock| stock.drop_field(&frame, grid, &cutter, allowance))
    }

    fn section(
        &self,
        frame: &PlaneFrame,
        clip: Option<Aabb2>,
        pitch: f64,
    ) -> Answer<Arc<PlaneSection>> {
        let frame = *frame;
        self.ask(move |stock| stock.section(&frame, clip, pitch))
    }

    fn section_above(&self, frame: &PlaneFrame, pitch: f64) -> Answer<Arc<PlaneSection>> {
        let frame = *frame;
        self.ask(move |stock| stock.section_above(&frame, pitch))
    }

    fn section_above_in(
        &self,
        frame: &PlaneFrame,
        clip: Aabb2,
        pitch: f64,
    ) -> Answer<Arc<PlaneSection>> {
        let frame = *frame;
        self.ask(move |stock| stock.section_above_in(&frame, clip, pitch))
    }

    fn sampling_error(&self) -> f64 {
        self.ask(|stock| stock.sampling_error())
    }

    fn section_raster(&self, frame: &PlaneFrame, domain: Aabb2, pitch: f64) -> Answer<Arc<Bitmap>> {
        let frame = *frame;
        self.ask(move |stock| stock.section_raster(&frame, domain, pitch))
    }

    fn cylinder_section(
        &self,
        chart: &CylinderChart,
        axial_clip: Option<[f64; 2]>,
        pitch: f64,
    ) -> Answer<Arc<CylinderSection>> {
        let chart = *chart;
        self.ask(move |stock| stock.cylinder_section(&chart, axial_clip, pitch))
    }

    fn cylinder_section_raster(
        &self,
        chart: &CylinderChart,
        axial_domain: [f64; 2],
        pitch: f64,
    ) -> Answer<Arc<Bitmap>> {
        let chart = *chart;
        self.ask(move |stock| stock.cylinder_section_raster(&chart, axial_domain, pitch))
    }

    fn section_on(
        &self,
        chart: &dyn ChartGeometry,
        depth: f64,
        domain: Aabb2,
        pitch: f64,
    ) -> Answer<Arc<Bitmap>> {
        self.opaque().section_on(chart, depth, domain, pitch)
    }

    fn material_intervals_on(
        &self,
        chart: &dyn ChartGeometry,
        depth: f64,
        fixed: f64,
        limits: [f64; 2],
        pitch: f64,
    ) -> Answer<Vec<[f64; 2]>> {
        self.opaque()
            .material_intervals_on(chart, depth, fixed, limits, pitch)
    }

    fn rest_regions(&self, part: &TriMesh, tolerance: f64) -> Answer<Vec<RestRegion>> {
        self.opaque().rest_regions(part, tolerance)
    }

    fn rest_regions_in(
        &self,
        part: &TriMesh,
        tolerance: f64,
        bounds: Aabb3,
    ) -> Answer<Vec<RestRegion>> {
        self.opaque().rest_regions_in(part, tolerance, bounds)
    }

    fn engagement(
        &self,
        cutter: &Profile,
        pose: Pose,
        heading: Unit3,
        density: EngagementDensity,
    ) -> Answer<Engagement> {
        let cutter = cutter.clone();
        self.ask(move |stock| stock.engagement(&cutter, pose, heading, density))
    }

    fn engagement_batch(
        &self,
        cutter: &Profile,
        queries: &[(Pose, Unit3)],
        density: EngagementDensity,
    ) -> Vec<Answer<Engagement>> {
        let (cutter, queries) = (cutter.clone(), queries.to_vec());
        self.ask(move |stock| stock.engagement_batch(&cutter, &queries, density))
    }

    fn engaged_flanks_above(
        &self,
        cutter: &Profile,
        queries: &[(Pose, Unit3)],
        density: EngagementDensity,
        height: f64,
    ) -> Vec<Answer<Vec<EngagementBand>>> {
        let (cutter, queries) = (cutter.clone(), queries.to_vec());
        self.ask(move |stock| stock.engaged_flanks_above(&cutter, &queries, density, height))
    }

    fn conservative_bounds(&self) -> Answer<Option<Aabb3>> {
        self.ask(|stock| stock.conservative_bounds())
    }

    fn engagement_summary_batch(
        &self,
        cutter: &Profile,
        queries: &[(Pose, Unit3)],
        density: EngagementDensity,
    ) -> Vec<Answer<EngagementSummary>> {
        let (cutter, queries) = (cutter.clone(), queries.to_vec());
        self.ask(move |stock| stock.engagement_summary_batch(&cutter, &queries, density))
    }

    fn distance_source(&self) -> Answer<StockDistance<'_>> {
        self.inner().logged_distance_source(self.source_log())
    }

    fn clearance_scenes(&self, backend: ContactBackend) -> Answer<Arc<StockScenes<'_>>> {
        self.inner()
            .logged_clearance_scenes(backend, self.source_log())
    }

    fn clearance_bounds(&self) -> Answer<Option<Aabb3>> {
        self.ask(|stock| stock.clearance_bounds())
    }

    fn excludes_box(&self, bounds: Aabb3) -> bool {
        self.ask(move |stock| stock.excludes_box(bounds))
    }

    fn excludes_axial_cylinder(&self, start: Point3, end: Point3, radius: f64) -> bool {
        self.ask(move |stock| stock.excludes_axial_cylinder(start, end, radius))
    }

    fn local_clearance_bounds(&self) -> Option<Aabb3> {
        self.ask(|stock| stock.local_clearance_bounds())
    }

    fn entry_probe_bounds(&self) -> Option<Aabb3> {
        self.ask(|stock| stock.entry_probe_bounds())
    }

    fn entry_support_height(&self, axis: Unit3) -> Option<f64> {
        self.ask(move |stock| stock.entry_support_height(axis))
    }

    fn excludes_clearance_box(&self, bounds: Aabb3) -> bool {
        self.ask(move |stock| stock.excludes_clearance_box(bounds))
    }

    fn cutting_history_covers_box(&self, bounds: Aabb3) -> bool {
        self.ask(move |stock| stock.cutting_history_covers_box(bounds))
    }

    fn commit(
        &self,
        toolpath: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Answer<Arc<dyn StockView>> {
        let (toolpath, tools) = (toolpath.clone(), tools.clone());
        self.record_commit(move |stock| stock.commit(&toolpath, &tools, options))
    }

    fn commit_prepared(
        &self,
        toolpath: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Answer<Arc<dyn StockView>> {
        let (toolpath, tools) = (toolpath.clone(), tools.clone());
        self.record_commit(move |stock| stock.commit_prepared(&toolpath, &tools, options))
    }

    fn last_commit(&self) -> Option<&CommitRecord> {
        let record = self.inner().last_commit();
        let expected = record.map(commit_answer);
        self.reads().push(Box::new(move |stock| {
            stock.last_commit().map(commit_answer) == expected
        }));
        record
    }

    fn audit_flat_cutter(&self, motion: FlatCutterSweep) -> CutterColumnAudit {
        // The audit has no equality; its Debug text keeps every field exactly.
        let audit = self.inner().audit_flat_cutter(motion);
        let expected = format!("{audit:?}");
        self.reads().push(Box::new(move |stock| {
            format!("{:?}", stock.audit_flat_cutter(motion)) == expected
        }));
        audit
    }
}

#[cfg(test)]
mod tests;
